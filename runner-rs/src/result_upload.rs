//! Upload verified result documents to the coordinator.

use crate::canonical::{
    canonical_stringify, canonical_stringify_js, hash_result, hash_result_js, sha256_hex,
};
use anyhow::{anyhow, Result};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const RESULT_MAX_BYTES: usize = 2 * 1024 * 1024;

pub fn canonical_result_bytes(output: &Value) -> Vec<u8> {
    let mut clone = output.clone();
    if let Some(obj) = clone.as_object_mut() {
        obj.remove("sha256");
    }
    canonical_stringify(&clone).into_bytes()
}

pub fn canonical_result_bytes_js(output: &Value) -> Vec<u8> {
    let mut clone = output.clone();
    if let Some(obj) = clone.as_object_mut() {
        obj.remove("sha256");
    }
    canonical_stringify_js(&clone).into_bytes()
}

pub fn gzip_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

pub fn encode_b64(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    match data.len() - i {
        1 => {
            let n = (data[i] as u32) << 16;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

pub fn prepare_upload(output: &Value) -> Result<(String, Vec<u8>)> {
    let digest = hash_result(output);
    let bytes = canonical_result_bytes(output);
    finish_prepare(digest, bytes)
}

pub fn prepare_upload_matching(output: &Value, expected: &str) -> Result<(String, Vec<u8>)> {
    let rust_bytes = canonical_result_bytes(output);
    let rust_digest = hash_result(output);
    if rust_digest == expected && sha256_hex(&rust_bytes) == expected {
        return finish_prepare(rust_digest, rust_bytes);
    }
    let js_bytes = canonical_result_bytes_js(output);
    let js_digest = hash_result_js(output);
    if js_digest == expected && sha256_hex(&js_bytes) == expected {
        return finish_prepare(js_digest, js_bytes);
    }
    Err(anyhow!(
        "local result hash does not match verified_sha256 {expected}"
    ))
}

fn finish_prepare(digest: String, bytes: Vec<u8>) -> Result<(String, Vec<u8>)> {
    if sha256_hex(&bytes) != digest {
        return Err(anyhow!("canonical result bytes do not match the result SHA-256"));
    }
    if bytes.len() > RESULT_MAX_BYTES {
        return Err(anyhow!(
            "result document is {} bytes; the coordinator limit is {} bytes",
            bytes.len(),
            RESULT_MAX_BYTES
        ));
    }
    Ok((digest, bytes))
}

pub fn load_backfill_cursor(data_dir: &Path) -> usize {
    let path = data_dir.join("results-backfill.json");
    let Ok(text) = fs::read_to_string(path) else {
        return 0;
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.get("cursor").and_then(|v| v.as_u64()))
        .unwrap_or(0) as usize
}

pub fn save_backfill_cursor(data_dir: &Path, cursor: usize) -> Result<()> {
    let path = data_dir.join("results-backfill.json");
    fs::write(
        path,
        serde_json::to_string(&serde_json::json!({ "cursor": cursor }))?,
    )?;
    Ok(())
}

pub fn load_result_file(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path)?;
    Ok(serde_json::from_str(&text)?)
}

pub fn list_local_results(data_dir: &Path) -> Vec<(String, PathBuf)> {
    let dir = data_dir.join("results");
    let mut rows = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return rows;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if stem.is_empty() {
            continue;
        }
        rows.push((stem.to_string(), path));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

pub fn upload_fields(bytes: &[u8]) -> Result<(String, String)> {
    let gz = gzip_bytes(bytes)?;
    Ok((encode_b64(&gz), "gzip+base64".into()))
}

pub fn attach_result_fields(body: &mut Value, result_bytes: Option<&[u8]>) -> Result<()> {
    let Some(bytes) = result_bytes else {
        return Ok(());
    };
    let (b64, encoding) = upload_fields(bytes)?;
    body["result_gzip_b64"] = serde_json::json!(b64);
    body["result_encoding"] = serde_json::json!(encoding);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_bytes_match_hash_result() {
        let output = json!({
            "summary": "0/0 seizures detected (spec 0.994)",
            "researchCause": "epilepsy",
            "sha256": "ignored"
        });
        let (digest, bytes) = prepare_upload(&output).unwrap();
        assert_eq!(digest, hash_result(&output));
        assert_eq!(sha256_hex(&bytes), digest);
        assert!(!String::from_utf8(bytes).unwrap().contains("sha256"));
    }

    #[test]
    fn oversize_result_is_rejected() {
        let big = "x".repeat(RESULT_MAX_BYTES + 8);
        let output = json!({ "summary": big });
        let err = prepare_upload(&output).unwrap_err().to_string();
        assert!(err.contains("limit"), "{err}");
    }

    #[test]
    fn backfill_scan_lists_json_results() {
        let dir = tempfile::tempdir().unwrap();
        let results = dir.path().join("results");
        fs::create_dir_all(&results).unwrap();
        fs::write(results.join("epilepsy-t1-0001.json"), "{\"summary\":\"a\"}").unwrap();
        fs::write(results.join("notes.txt"), "skip").unwrap();
        let listed = list_local_results(dir.path());
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, "epilepsy-t1-0001");
    }

    #[test]
    fn js_canonical_bytes_match_node_number_form() {
        let output = json!({"stepSec": 2.0, "tiny": 0.000009, "sha256": "ignored"});
        let bytes = canonical_result_bytes_js(&output);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("0.000009"), "{text}");
        assert_eq!(hash_result_js(&output), sha256_hex(text.as_bytes()));
    }

    #[test]
    fn matching_upload_accepts_js_or_rust_canonical_form() {
        let output = json!({"stepSec": 2.0, "summary": "ok"});
        let rust = hash_result(&output);
        let js = hash_result_js(&output);
        let (digest, _) = prepare_upload_matching(&output, &rust).unwrap();
        assert_eq!(digest, rust);
        if js != rust {
            let (digest, _) = prepare_upload_matching(&output, &js).unwrap();
            assert_eq!(digest, js);
        }
        assert!(prepare_upload_matching(&output, &("ab".repeat(32))).is_err());
    }

    #[test]
    fn backfill_cursor_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        save_backfill_cursor(dir.path(), 17).unwrap();
        assert_eq!(load_backfill_cursor(dir.path()), 17);
    }

    #[test]
    fn gzip_payload_roundtrip_fields() {
        let output = json!({"summary": "ok", "value": 3});
        let (_digest, bytes) = prepare_upload(&output).unwrap();
        let (b64, encoding) = upload_fields(&bytes).unwrap();
        assert_eq!(encoding, "gzip+base64");
        assert!(!b64.is_empty());
    }
}
