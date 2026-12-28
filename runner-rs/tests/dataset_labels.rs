#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::catalog::{expansion_slices, unit_labels};
use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::ledger::Ledger;
use serde_json::json;
use std::fs;

#[test]
fn unit_labels_follow_the_slice_tier_instead_of_the_cause_default() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");

    let stale_tier3 = json!({
        "unitId": "epilepsy-t3-0000",
        "researchCause": "epilepsy",
        "dataset": "PhysioNet CHB-MIT",
        "license": "ODC-BY 1.0",
        "studyTitle": "CHB-MIT scalp EEG seizure detection",
        "slice": {
            "id": "ds005873/sub-001_eeg.edf",
            "datasetId": "ds005873",
            "tier": 3
        }
    });
    let labels = unit_labels("epilepsy", &stale_tier3);
    assert_eq!(labels["dataset"], "OpenNeuro ds005873");
    assert_eq!(labels["license"], "CC0");
    assert!(labels["studyTitle"].as_str().unwrap().contains("SeizeIT2"));

    let tier3 = expansion_slices("epilepsy", 3, "");
    assert_eq!(tier3[0]["source"], "OpenNeuro ds005873");
    let packed = unit_labels(
        "epilepsy",
        &json!({"dataset": "PhysioNet CHB-MIT", "slice": tier3[0]}),
    );
    assert_eq!(packed["dataset"], "OpenNeuro ds005873");

    let ad_tier2 = expansion_slices("alzheimers", 2, "");
    assert_eq!(ad_tier2[0]["source"], "OpenNeuro ds004504 raw");
    let ad_labels = unit_labels(
        "alzheimers",
        &json!({
            "unitId": "alzheimers-t2-0000",
            "dataset": "OpenNeuro ds004504",
            "slice": {"subject": "sub-001", "subset": "raw", "tier": 2}
        }),
    );
    assert_eq!(ad_labels["dataset"], "OpenNeuro ds004504 raw");
}

#[test]
fn dashboard_status_normalizes_stale_tier_dataset_labels_without_rewriting_the_ledger() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_RESEARCH_CAUSE", "epilepsy");
    let ledger_path = dir.path().join("ledger.jsonl");
    let mut ledger = Ledger::open(&ledger_path).unwrap();
    ledger
        .append(
            "unit_queued",
            json!({
                "unitId": "epilepsy-t3-0000",
                "researchCause": "epilepsy",
                "dataset": "PhysioNet CHB-MIT"
            }),
        )
        .unwrap();
    let before = fs::read_to_string(&ledger_path).unwrap();
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_string_pretty(&json!({
            "units": [{
                "unitId": "epilepsy-t3-0000",
                "researchCause": "epilepsy",
                "researchLabel": "Epilepsy",
                "studyTitle": "CHB-MIT scalp EEG seizure detection",
                "dataset": "PhysioNet CHB-MIT",
                "license": "ODC-BY 1.0",
                "status": "queued",
                "slice": {
                    "id": "ds005873/sub-001_eeg.edf",
                    "datasetId": "ds005873",
                    "source": "OpenNeuro ds005873",
                    "license": "CC0",
                    "tier": 3,
                    "progress": "Slice 1 of 2 · sub-001_eeg.edf"
                }
            }],
            "researchCause": "epilepsy",
            "causeTiers": {"epilepsy": 3}
        }))
        .unwrap(),
    )
    .unwrap();

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    let status = coordinator.status();
    let unit = status["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["unitId"] == "epilepsy-t3-0000")
        .expect("tier 3 unit");
    assert_eq!(unit["dataset"], "OpenNeuro ds005873");
    assert_eq!(unit["license"], "CC0");
    assert!(unit["studyTitle"].as_str().unwrap().contains("SeizeIT2"));
    assert_eq!(status["mission"]["dataset"], "OpenNeuro ds005873");

    let after = fs::read_to_string(&ledger_path).unwrap();
    assert!(after.starts_with(before.trim_end()) || after.contains(before.trim_end()));
    let reopened = Ledger::open(&ledger_path).unwrap();
    assert_eq!(reopened.last_hash(), coordinator.status()["ledgerTip"].as_str().unwrap());
}

#[test]
fn newly_queued_local_units_carry_the_active_tier_dataset() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_RESEARCH_CAUSE", "epilepsy");
    std::env::set_var("PBD_CONTINUOUS", "0");
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_string_pretty(&json!({
            "units": [],
            "researchCause": "epilepsy",
            "continuous": false,
            "causeTiers": {"epilepsy": 3},
            "expandedSlices": {
                "epilepsy": expansion_slices("epilepsy", 3, "")
            },
            "causeCursors": {"epilepsy": 0}
        }))
        .unwrap(),
    )
    .unwrap();
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    coordinator.queue_units(1).unwrap();
    let status = coordinator.status();
    let unit = status["units"].as_array().unwrap().last().expect("queued unit");
    assert_eq!(unit["dataset"], "OpenNeuro ds005873");
    assert_eq!(unit["researchCause"], "epilepsy");
}
