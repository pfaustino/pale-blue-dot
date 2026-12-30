use pale_blue_dot_rs::canonical::{hash_result, hash_result_js};
use pale_blue_dot_rs::result_upload::{
    attach_result_fields, canonical_result_bytes, list_local_results, load_backfill_cursor,
    prepare_upload, prepare_upload_matching, save_backfill_cursor, RESULT_MAX_BYTES,
};
use serde_json::json;
use std::fs;

#[test]
fn upload_payload_includes_gzip_bytes_that_match_the_hash() {
    let output = json!({
        "summary": "0/0 seizures detected (spec 0.994)",
        "researchCause": "epilepsy",
        "sha256": "deadbeef"
    });
    let (digest, bytes) = prepare_upload(&output).unwrap();
    assert_eq!(digest, hash_result(&output));
    let mut body = json!({
        "work_unit_id": "epilepsy-t1-0000",
        "result_sha256": digest,
    });
    attach_result_fields(&mut body, Some(&bytes)).unwrap();
    assert_eq!(body["result_encoding"], "gzip+base64");
    assert!(body["result_gzip_b64"].as_str().unwrap().len() > 8);
    assert_eq!(canonical_result_bytes(&output), bytes);
}

#[test]
fn old_runner_submit_body_omits_result_document() {
    let mut body = json!({
        "work_unit_id": "epilepsy-t1-0000",
        "result_sha256": "aa",
        "compute_lane": "cpu"
    });
    attach_result_fields(&mut body, None).unwrap();
    assert!(body.get("result_gzip_b64").is_none());
    assert!(body.get("result_encoding").is_none());
}

#[test]
fn backfill_scan_finds_local_result_files() {
    let dir = tempfile::tempdir().unwrap();
    let results = dir.path().join("results");
    fs::create_dir_all(&results).unwrap();
    fs::write(
        results.join("epilepsy-t8-10850.json"),
        "{\"summary\":\"ok\",\"sha256\":\"abc\"}",
    )
    .unwrap();
    let listed = list_local_results(dir.path());
    assert_eq!(listed[0].0, "epilepsy-t8-10850");
}

#[test]
fn oversize_local_result_is_skipped_with_clear_error() {
    let output = json!({ "blob": "x".repeat(RESULT_MAX_BYTES + 32) });
    let err = prepare_upload(&output).unwrap_err().to_string();
    assert!(err.contains("limit"), "{err}");
}

#[test]
fn backfill_matches_js_or_rust_canonical_hash() {
    let output = json!({"stepSec": 2.0, "tiny": 0.000009, "summary": "ok"});
    let rust = hash_result(&output);
    let js = hash_result_js(&output);
    assert_eq!(prepare_upload_matching(&output, &rust).unwrap().0, rust);
    assert_eq!(prepare_upload_matching(&output, &js).unwrap().0, js);
}

#[test]
fn persisted_backfill_cursor_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    save_backfill_cursor(dir.path(), 42).unwrap();
    assert_eq!(load_backfill_cursor(dir.path()), 42);
}
