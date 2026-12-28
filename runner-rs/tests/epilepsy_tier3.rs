#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::catalog::tier_mission;
use pale_blue_dot_rs::coordinator::{is_download_failure, Coordinator};
use pale_blue_dot_rs::jobs::{epilepsy_edf_url, is_chbmit_slice};
use pale_blue_dot_rs::ledger::Ledger;
use serde_json::json;
use std::fs;

#[test]
fn tier3_slice_url_uses_openneuro_instead_of_chbmit() {
    let slice = json!({
        "file": "ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
        "caseId": "ds005873",
        "datasetId": "ds005873",
        "source": "OpenNeuro ds005873",
        "url": "https://s3.amazonaws.com/openneuro.org/ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf"
    });
    assert!(!is_chbmit_slice(&slice));
    assert_eq!(
        epilepsy_edf_url(&slice).unwrap(),
        "https://s3.amazonaws.com/openneuro.org/ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf"
    );

    let missing_url = json!({
        "file": "ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
        "caseId": "ds005873",
        "datasetId": "ds005873"
    });
    let url = epilepsy_edf_url(&missing_url).unwrap();
    assert!(url.contains("openneuro.org/ds005873/"));
    assert!(!url.contains("physionet.org/files/chbmit"));
}

#[test]
fn later_epilepsy_tiers_do_not_fall_back_to_chbmit() {
    let siena = json!({"file": "PN00/PN00-1.edf", "datasetId": "siena", "caseId": "PN00"});
    assert_eq!(
        epilepsy_edf_url(&siena).unwrap(),
        "https://physionet.org/files/siena-scalp-eeg/1.0.0/PN00/PN00-1.edf"
    );
    let rns = json!({
        "file": "ds007095/sub-01/ses-01/ieeg/sub-01_ses-01_task-seizure_run-01_ieeg.edf",
        "datasetId": "ds007095"
    });
    assert!(epilepsy_edf_url(&rns).unwrap().starts_with("https://s3.amazonaws.com/openneuro.org/ds007095/"));
    let penn = json!({"file": "sub-PID02_ieeg.edf", "datasetId": "nm000454"});
    assert!(epilepsy_edf_url(&penn).is_err());
}

#[test]
fn download_failures_are_detected_and_mismatches_are_not() {
    assert!(is_download_failure(
        "HTTP 404 Not Found for https://physionet.org/files/chbmit/1.0.0/ds005873/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf"
    ));
    assert!(is_download_failure("dataset URL missing for recording.edf"));
    assert!(!is_download_failure("compute/verify SHA-256 mismatch"));
    assert!(!is_download_failure("result hash mismatch"));
}

#[test]
fn quarantined_download_failures_are_requeued_without_rewriting_the_ledger() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_RESEARCH_CAUSE", "epilepsy");
    let ledger_path = dir.path().join("ledger.jsonl");
    let mut ledger = Ledger::open(&ledger_path).unwrap();
    ledger
        .append(
            "unit_quarantined",
            json!({
                "unitId": "wu-tier3",
                "reason": "execution_error",
                "error": "HTTP 404 Not Found for https://physionet.org/files/chbmit/1.0.0/ds005873/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf"
            }),
        )
        .unwrap();
    ledger
        .append(
            "unit_quarantined",
            json!({
                "unitId": "wu-mismatch",
                "reason": "duplicate_mismatch",
                "error": "compute/verify SHA-256 mismatch"
            }),
        )
        .unwrap();
    let before = fs::read_to_string(&ledger_path).unwrap();
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_string_pretty(&json!({
            "units": [
                {
                    "unitId": "wu-tier3",
                    "researchCause": "epilepsy",
                    "status": "quarantined",
                    "slice": {
                        "id": "ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
                        "file": "ds005873/sub-005/ses-01/eeg/sub-005_ses-01_task-szMonitoring_run-24_eeg.edf",
                        "datasetId": "ds005873",
                        "tier": 3
                    }
                },
                {
                    "unitId": "wu-mismatch",
                    "researchCause": "epilepsy",
                    "status": "quarantined",
                    "quarantineReason": "duplicate_mismatch",
                    "quarantineError": "compute/verify SHA-256 mismatch",
                    "slice": {"id": "chb01/chb01_03.edf", "file": "chb01/chb01_03.edf", "datasetId": "chbmit"}
                }
            ],
            "researchCause": "epilepsy",
            "continuous": false,
            "causeTiers": {"epilepsy": 3}
        }))
        .unwrap(),
    )
    .unwrap();

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let status = coordinator.status();
    let units = status["units"].as_array().cloned().unwrap_or_default();
    let tier3 = units.iter().find(|u| u["unitId"] == "wu-tier3").expect("requeued unit");
    assert_eq!(tier3["status"], "queued");
    let mismatch = units.iter().find(|u| u["unitId"] == "wu-mismatch").expect("mismatch stays");
    assert_eq!(mismatch["status"], "quarantined");

    let after = fs::read_to_string(dir.path().join("ledger.jsonl")).unwrap();
    assert!(after.starts_with(&before) || after.contains(before.trim_end()));
    assert!(after.contains("unit_requeued"));
    assert!(after.contains("unit_quarantined"));
}

#[test]
fn mission_card_uses_current_tier_catalog_metadata() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    fs::write(
        dir.path().join("state.json"),
        serde_json::to_string_pretty(&json!({
            "units": [{
                "unitId": "wu-tier3",
                "researchCause": "epilepsy",
                "status": "queued",
                "slice": {"id": "tier3", "tier": 3, "total": 2, "progress": "Slice 1 of 2"}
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
    assert_eq!(status["mission"]["dataset"], "OpenNeuro ds005873");
    assert_eq!(status["mission"]["license"], "CC0");
    assert!(status["mission"]["studyTitle"].as_str().unwrap().contains("SeizeIT2"));
    let mission = tier_mission("epilepsy", 3);
    assert_eq!(mission["dataset"], "OpenNeuro ds005873");
}
