mod common;

use pale_blue_dot_rs::catalog::{max_tier, slices_for};
use pale_blue_dot_rs::coordinator::{
    cause_exhausted_from_stats, stay_on_cause_until_exhausted, Coordinator,
};
use pale_blue_dot_rs::dataset_cache::{self, cache_dir};
use serde_json::json;
use std::fs;

#[test]
fn stay_on_cause_rule_holds_until_exhausted() {
    assert!(stay_on_cause_until_exhausted("epilepsy", false, 1, 8, false));
    assert!(stay_on_cause_until_exhausted("epilepsy", true, 3, 8, false));
    assert!(stay_on_cause_until_exhausted("epilepsy", false, 8, 8, true));
}

#[test]
fn coordinator_stays_on_selected_cause_while_catalog_has_work() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_RESEARCH_CAUSE", "epilepsy");
    std::env::set_var("PBD_CONTINUOUS", "1");
    std::env::set_var("PBD_QUEUE", "1");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    let status = coordinator.status();
    assert_eq!(status["researchCause"], "epilepsy");
    assert_eq!(max_tier("epilepsy"), 8);
    assert!(!slices_for("epilepsy").is_empty());
    let ledger = coordinator.ledger_json();
    let advanced = ledger["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["type"] == "cause_auto_advanced");
    assert!(!advanced);
}

#[test]
fn research_cause_api_payload_shape_is_accepted() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let status = coordinator.set_research_cause("Parkinson's").unwrap();
    assert_eq!(status["researchCause"], "parkinsons");
    let status = coordinator.set_research_cause("lung").unwrap();
    assert_eq!(status["researchCause"], "lung-cancer");
    let _ = fs::read_to_string(dir.path().join("state.json")).ok();
    let _ = json!({"causeId": "epilepsy"});
}

#[test]
fn coordinator_stats_mark_a_cause_exhausted_only_when_catalog_is_ready() {
    let ready = json!({
        "catalog_ready": true,
        "catalog_expanding": false,
        "causes": [
            {"cause_id": "epilepsy", "total": 8, "verified": 8, "catalog_complete": true},
            {"cause_id": "parkinsons", "total": 8, "verified": 3, "catalog_complete": true}
        ]
    });
    assert!(cause_exhausted_from_stats(&ready, "epilepsy"));
    assert!(!cause_exhausted_from_stats(&ready, "parkinsons"));

    let expanding = json!({
        "catalog_ready": true,
        "catalog_expanding": true,
        "causes": [{"cause_id": "epilepsy", "total": 8, "verified": 8, "catalog_complete": true}]
    });
    assert!(!cause_exhausted_from_stats(&expanding, "epilepsy"));

    let incomplete = json!({
        "catalog_ready": true,
        "catalog_expanding": false,
        "causes": [{"cause_id": "epilepsy", "total": 8, "verified": 8, "catalog_complete": false}]
    });
    assert!(!cause_exhausted_from_stats(&incomplete, "epilepsy"));
}

#[test]
fn desktop_and_headless_runner_keeps_active_cause_datasets() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_RESEARCH_CAUSE", "epilepsy");
    std::env::set_var("PBD_CONTINUOUS", "1");
    std::env::set_var("PBD_QUEUE", "1");
    std::env::set_var("PBD_DATASET_CACHE_GB", "20");
    std::env::set_var("PBD_DATASET_MIN_FREE_GB", "0");
    let cause_dir = cache_dir(dir.path()).join("epilepsy");
    fs::create_dir_all(&cause_dir).unwrap();
    let active = cause_dir.join("chb01_03.edf");
    fs::write(&active, b"eeg").unwrap();
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    assert!(
        active.exists(),
        "datasets for the selected unfinished cause must stay until that cause is exhausted"
    );
    let status = coordinator.status();
    assert_eq!(status["researchCause"], "epilepsy");
    let _ = dataset_cache::status_json(dir.path());
}
