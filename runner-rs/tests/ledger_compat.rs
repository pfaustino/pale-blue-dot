#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::canonical::{canonical_stringify, canonical_stringify_js, sha256_text};
use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::ledger::Ledger;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn copy_fixture(name: &str, dest: &Path) {
    fs::copy(fixture(name), dest).unwrap();
}

#[test]
fn node_written_ledger_opens_and_keeps_history() {
    let dir = common::temp_data();
    let path = dir.path().join("ledger.jsonl");
    copy_fixture("node-ledger.jsonl", &path);
    let ledger = Ledger::open(&path).expect("Node-written ledger must verify");
    assert_eq!(ledger.entries.len(), 3);
    assert_eq!(ledger.entries[2].kind, "credit_granted");
    assert_eq!(ledger.entries[2].payload["usd"], json!(0.000009));
    assert_eq!(
        ledger.entries[2].hash,
        "17545e117f5ac997ebd846aa72a1c97fc213da52e79c3b958a6b1ba6d18032ba"
    );
}

#[test]
fn tampered_node_ledger_entry_is_rejected() {
    let dir = common::temp_data();
    let path = dir.path().join("ledger.jsonl");
    copy_fixture("node-ledger.jsonl", &path);
    let mut lines: Vec<String> = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(|line| line.to_string())
        .collect();
    let mut entry: Value = serde_json::from_str(&lines[2]).unwrap();
    entry["payload"]["credits"] = json!(9.999);
    lines[2] = serde_json::to_string(&entry).unwrap();
    fs::write(&path, lines.join("\n") + "\n").unwrap();
    match Ledger::open(&path) {
        Ok(_) => panic!("tampered ledger must be rejected"),
        Err(err) => {
            let message = err.to_string();
            assert!(
                message.contains("ledger entry hash mismatch at seq 3"),
                "unexpected error: {message}"
            );
        }
    }
}

#[test]
fn append_after_node_ledger_reloads() {
    let dir = common::temp_data();
    let path = dir.path().join("ledger.jsonl");
    copy_fixture("node-ledger.jsonl", &path);
    let mut ledger = Ledger::open(&path).unwrap();
    let appended = ledger
        .append(
            "research_cause_updated",
            json!({"researchCause": "epilepsy", "researchLabel": "Epilepsy"}),
        )
        .unwrap();
    assert_eq!(appended.seq, 4);
    let reloaded = Ledger::open(&path).expect("ledger must reload after a Rust append");
    assert_eq!(reloaded.entries.len(), 4);
    assert_eq!(reloaded.last_hash(), appended.hash);
    reloaded.assert_valid().unwrap();
}

#[test]
fn rust_legacy_number_hashes_still_verify() {
    let dir = common::temp_data();
    let path = dir.path().join("ledger.jsonl");
    let payload = json!({
        "unitId": "wu-0001",
        "credits": 0.008878,
        "usd": 0.000009,
        "platformUsd": 0.000002,
        "simulated": true,
        "realUsd": 0,
        "phase": 1
    });
    let unsigned = json!({
        "seq": 1,
        "ts": "2026-12-26T21:38:48.100Z",
        "type": "credit_granted",
        "payload": payload,
        "prevHash": "0000000000000000000000000000000000000000000000000000000000000000",
    });
    let legacy_hash = sha256_text(&canonical_stringify(&unsigned));
    let js_hash = sha256_text(&canonical_stringify_js(&unsigned));
    assert_ne!(legacy_hash, js_hash, "fixture must exercise the number-format split");
    let mut entry = unsigned;
    entry["hash"] = json!(legacy_hash);
    fs::write(&path, serde_json::to_string(&entry).unwrap() + "\n").unwrap();
    let ledger = Ledger::open(&path).expect("legacy Rust ledger hashes must still verify");
    assert_eq!(ledger.entries.len(), 1);
}

#[test]
fn node_state_loads_without_dropping_history() {
    let dir = common::temp_data();
    copy_fixture("node-ledger.jsonl", &dir.path().join("ledger.jsonl"));
    copy_fixture("node-state.json", &dir.path().join("state.json"));
    std::env::remove_var("PBD_BOINC_SERVER_URL");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).expect("Node data dir must load");
    let status = coordinator.status();
    assert_eq!(status["researchCause"], "epilepsy");
    assert_eq!(status["ledgerLength"], 3);
    let units = status["units"].as_array().unwrap();
    assert_eq!(units.len(), 2);
    assert_eq!(units[0]["unitId"], "wu-0001");
    assert_eq!(units[0]["status"], "verified");
    assert_eq!(units[1]["unitId"], "wu-0002");
    assert_eq!(units[1]["status"], "queued");
}
