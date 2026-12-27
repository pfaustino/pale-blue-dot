#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::catalog::slices_for;
use pale_blue_dot_rs::coordinator::Coordinator;
use serde_json::{json, Value};
use std::fs;
use std::sync::Mutex;
use std::time::Instant;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn write_state(dir: &std::path::Path, state: Value) {
    fs::write(dir.join("state.json"), serde_json::to_string_pretty(&state).unwrap()).unwrap();
}

fn leftover_local_state(slice: &Value) -> Value {
    json!({
        "units": [
            {
                "unitId": "wu-0001",
                "researchCause": "epilepsy",
                "researchLabel": "Epilepsy",
                "status": "verified",
                "slice": slice,
                "compute": {"elapsedMs": 24000, "computeLane": "local-cpu", "sha256": "abc"},
                "resultSummary": "legacy local result",
                "sha256": "abc",
                "sweep": [{"diffusivityMilli": 70}],
                "hotspots": [{"x": 1, "y": 2, "r": 3, "temp": 4}]
            },
            {
                "unitId": "wu-0002",
                "researchCause": "lung-cancer",
                "researchLabel": "Lung Cancer",
                "status": "verified",
                "slice": {"index": 0, "id": "ligand-0", "label": "ligand-0"},
                "compute": {"elapsedMs": 180, "computeLane": "local-cpu"},
                "resultSummary": "legacy lung result"
            }
        ],
        "researchCause": "epilepsy",
        "continuous": true,
        "preference": "cpu",
        "causeCursors": {"epilepsy": 2048, "lung-cancer": 5},
        "causeTiers": {"epilepsy": 3, "lung-cancer": 2},
        "expandedSlices": {
            "epilepsy": (0..2850).map(|i| json!({
                "index": i,
                "id": format!("legacy-epi-{i}"),
                "label": format!("legacy-{i}"),
                "progress": format!("Slice {} of 2850", i + 1)
            })).collect::<Vec<_>>(),
            "lung-cancer": (0..16).map(|i| json!({
                "index": i,
                "id": format!("ligands-{}", i * 32),
                "label": format!("batch-{i}")
            })).collect::<Vec<_>>()
        }
    })
}

#[test]
fn offline_dashboard_still_reports_local_progress() {
    let _guard = guard();
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let slice = slices_for("epilepsy")
        .into_iter()
        .next()
        .expect("offline epilepsy catalog");
    write_state(dir.path(), leftover_local_state(&slice));
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let status = coordinator.status();
    assert_eq!(status["researchCause"], "epilepsy");
    assert_eq!(status["coordinatorCatalog"], false);
    let units = status["units"].as_array().unwrap();
    assert_eq!(units.len(), 2);
    assert_eq!(units[0]["unitId"], "wu-0001");
    assert_eq!(units[0]["displayStatus"], "verified");
    assert!(units[0].get("sweep").is_none());
    let epilepsy = status["catalogs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|catalog| catalog["id"] == "epilepsy")
        .unwrap();
    assert_eq!(epilepsy["size"], 2850);
    assert_eq!(epilepsy["verified"], 0);
    assert!(status["balances"]["verifiedUniqueSlices"].as_u64().unwrap() >= 1);
}

#[test]
fn coordinator_dashboard_ignores_legacy_local_history() {
    let _guard = guard();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let slice = slices_for("epilepsy")
        .into_iter()
        .next()
        .expect("offline epilepsy catalog");
    let slice_id = slice["id"].as_str().unwrap().to_string();
    let mut state = leftover_local_state(&slice);
    state["units"].as_array_mut().unwrap().push(json!({
        "unitId": "epilepsy-t1-0048",
        "researchCause": "epilepsy",
        "researchLabel": "Epilepsy",
        "status": "awaiting_quorum",
        "remote": true,
        "slice": {
            "index": 48,
            "id": slice_id,
            "label": slice["label"],
            "progress": "Slice 49 of 141 · chb10_38.edf",
            "tier": 1
        },
        "compute": {"elapsedMs": 2400, "computeLane": "wgpu", "sha256": "def"},
        "resultSummary": "0/1 seizures detected (spec 0.996)",
        "sha256": "def",
        "bundleSha256": "",
        "bundleGeneration": 0
    }));
    write_state(dir.path(), state);
    std::env::set_var("PBD_BOINC_SERVER_URL", "http://127.0.0.1:9");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let started = Instant::now();
    let status = coordinator.status();
    let elapsed = started.elapsed();
    std::env::remove_var("PBD_BOINC_SERVER_URL");

    assert_eq!(status["coordinatorCatalog"], true);
    assert_eq!(status["legacyLocalUnits"], 2);
    let units = status["units"].as_array().unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0]["unitId"], "epilepsy-t1-0048");
    assert_eq!(units[0]["status"], "awaiting_quorum");
    assert_eq!(units[0]["displayStatus"], "waiting for confirmation");
    assert_eq!(units[0]["compute"]["elapsedMs"], 2400);
    assert!(units.iter().all(|unit| unit["unitId"] != "wu-0001"));

    let epilepsy = status["catalogs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|catalog| catalog["id"] == "epilepsy")
        .unwrap();
    assert_ne!(epilepsy["size"], 2850);
    assert_eq!(epilepsy["verified"], 0);
    assert_eq!(epilepsy["pending"], 1);
    let progress = status["catalogProgress"].as_str().unwrap();
    assert!(progress.contains("All tiers"));
    assert!(progress.contains("verified by the coordinator"));
    assert!(progress.contains("current tier:"));
    assert!(progress.contains("this device: 1 waiting for confirmation"));
    assert!(!progress.contains("2048"));
    assert!(!progress.contains("map shows"));
    assert_eq!(units[0]["slice"]["tier"], 1);
    assert!(epilepsy["mapLabel"]
        .as_str()
        .unwrap()
        .contains("Current tier slice map"));
    let map_slices = epilepsy["slices"].as_array().unwrap();
    assert!(!map_slices.is_empty());
    assert!(map_slices.iter().all(|slice| slice["id"] != "legacy-epi-0"));
    assert!(map_slices
        .iter()
        .all(|slice| slice.get("tier").and_then(|v| v.as_u64()).unwrap_or(1) == 1));
    assert_eq!(status["balances"]["verifiedUniqueSlices"], 0);
    assert_eq!(status["balances"]["simulated"], true);
    assert_eq!(status["balances"]["realUsd"], 0);

    let saved: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("state.json")).unwrap()).unwrap();
    assert_eq!(saved["units"].as_array().unwrap().len(), 3);
    assert!(elapsed.as_millis() < 1500, "status took {elapsed:?}");
}

#[test]
fn large_legacy_state_status_stays_responsive() {
    let _guard = guard();
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let units: Vec<Value> = (0..2000)
        .map(|i| {
            json!({
                "unitId": format!("wu-{i:04}"),
                "researchCause": "epilepsy",
                "researchLabel": "Epilepsy",
                "status": "verified",
                "slice": {"index": i, "id": format!("legacy-{i}"), "progress": format!("Slice {i}")},
                "compute": {"elapsedMs": 2100 + (i % 7), "computeLane": "wgpu"},
                "sweep": [{"diffusivityMilli": 70}, {"diffusivityMilli": 110}],
                "hotspots": [{"x": 28, "y": 36, "r": 5, "temp": 92000}],
                "resultSummary": "legacy"
            })
        })
        .collect();
    write_state(
        dir.path(),
        json!({
            "units": units,
            "researchCause": "epilepsy",
            "causeTiers": {"epilepsy": 3},
            "expandedSlices": {
                "epilepsy": (0..2850).map(|i| json!({"index": i, "id": format!("legacy-{i}")})).collect::<Vec<_>>()
            }
        }),
    );
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let _ = coordinator.status();
    let started = Instant::now();
    let status = coordinator.status();
    let elapsed = started.elapsed();
    assert_eq!(status["units"].as_array().unwrap().len(), 2000);
    assert!(status["units"][0].get("sweep").is_none());
    assert!(
        elapsed.as_millis() < 800,
        "large local status took {elapsed:?}"
    );

    std::env::set_var("PBD_BOINC_SERVER_URL", "http://127.0.0.1:9");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let _ = coordinator.status();
    let started = Instant::now();
    let status = coordinator.status();
    let elapsed = started.elapsed();
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    assert_eq!(status["units"].as_array().unwrap().len(), 0);
    assert_eq!(status["legacyLocalUnits"], 2000);
    assert_ne!(
        status["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|catalog| catalog["id"] == "epilepsy")
            .unwrap()["size"],
        2850
    );
    assert!(
        elapsed.as_millis() < 800,
        "large coordinator status took {elapsed:?}"
    );
}

#[test]
fn offline_mode_ignores_saved_coordinator_url() {
    let _guard = guard();
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    std::env::set_var("PBD_OFFLINE", "1");
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    fs::write(
        dir.path().join("coordinator-url.txt"),
        "http://127.0.0.1:9\n",
    )
    .unwrap();
    let slice = slices_for("epilepsy")
        .into_iter()
        .next()
        .expect("offline epilepsy catalog");
    write_state(dir.path(), leftover_local_state(&slice));
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let status = coordinator.status();
    assert_eq!(status["coordinatorCatalog"], false);
    let units = status["units"].as_array().unwrap();
    assert_eq!(units.len(), 2);
    assert_eq!(units[0]["unitId"], "wu-0001");
    let epilepsy = status["catalogs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|catalog| catalog["id"] == "epilepsy")
        .unwrap();
    assert_eq!(epilepsy["size"], 2850);
}

#[test]
fn coordinator_units_without_slice_tier_use_the_unit_id() {
    let _guard = guard();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let mut state = leftover_local_state(&json!({"id": "legacy", "index": 0}));
    state["units"].as_array_mut().unwrap().push(json!({
        "unitId": "epilepsy-t2-0007",
        "researchCause": "epilepsy",
        "researchLabel": "Epilepsy",
        "status": "awaiting_quorum",
        "remote": true,
        "slice": {
            "index": 7,
            "id": "chb01/chb01_03.edf",
            "label": "chb01_03.edf",
            "progress": "Slice 8 of 686 · chb01_03.edf",
            "total": 686
        },
        "compute": {"elapsedMs": 1800, "computeLane": "cpu"},
        "resultSummary": "pending",
        "bundleSha256": "",
        "bundleGeneration": 0
    }));
    write_state(dir.path(), state);
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_BOINC_SERVER_URL", "http://127.0.0.1:9");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let status = coordinator.status();
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    assert_eq!(status["units"][0]["slice"]["tier"], 2);
    assert_eq!(status["catalogs"].as_array().unwrap().iter().find(|c| c["id"] == "epilepsy").unwrap()["tier"], 2);
    assert!(status["catalogProgress"]
        .as_str()
        .unwrap()
        .contains("current tier:"));
    assert!(status["catalogProgress"]
        .as_str()
        .unwrap()
        .contains("686"));
}
