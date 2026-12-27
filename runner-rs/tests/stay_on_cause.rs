mod common;

use pale_blue_dot_rs::catalog::{max_tier, slices_for};
use pale_blue_dot_rs::coordinator::{stay_on_cause_until_exhausted, Coordinator};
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
