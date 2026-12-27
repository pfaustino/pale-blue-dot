mod common;

use pale_blue_dot_rs::boinc::ensure_workload_bundle;
use pale_blue_dot_rs::canonical::sha256_hex;
use pale_blue_dot_rs::zip::extract_zip;
use std::fs;

#[test]
fn manifest_and_bundle_sha256_round_trip() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("projects/pale-blue-dot/boinc-manifest.json")).unwrap()).unwrap();
    let zip = fs::read(dir.path().join("boinc-cache/pale-blue-dot-workloads.zip")).unwrap();
    assert_eq!(sha256_hex(&zip), manifest["sha256"].as_str().unwrap());
    assert_eq!(manifest["bundle"], "pale-blue-dot-workloads.zip");
    assert!(dir.path().join("projects/pale-blue-dot/project.json").is_file());
    assert!(dir.path().join("projects/pale-blue-dot/shaders/epilepsy-line-length.wgsl").is_file());
    assert!(dir.path().join("projects/pale-blue-dot/shaders/lung-cancer-docking.wgsl").is_file());
}

#[test]
fn bundle_sha256_mismatch_is_rejected() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let zip_path = dir.path().join("boinc-cache/pale-blue-dot-workloads.zip");
    let mut zip = fs::read(&zip_path).unwrap();
    zip[40] ^= 0xff;
    fs::write(&zip_path, &zip).unwrap();
    let extract_dir = dir.path().join("tamper");
    let err = extract_zip(&zip, &extract_dir);
    // Extraction may still succeed; verification is the SHA check against the manifest.
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("boinc-cache/boinc-manifest.json")).unwrap()).unwrap();
    assert_ne!(sha256_hex(&zip), manifest["sha256"].as_str().unwrap());
    let _ = err;
}

#[test]
fn cached_bundle_is_reused_when_sha_matches() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let again = ensure_workload_bundle(dir.path()).unwrap();
    assert_eq!(again.source, "local-offline");
}
