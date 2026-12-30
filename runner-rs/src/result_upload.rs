//! Upload verified result documents to the coordinator.

use crate::canonical::{canonical_stringify, hash_result, sha256_hex};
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
    fn gzip_payload_roundtrip_fields() {
        let output = json!({"summary": "ok", "value": 3});
        let (_digest, bytes) = prepare_upload(&output).unwrap();
        let (b64, encoding) = upload_fields(&bytes).unwrap();
        assert_eq!(encoding, "gzip+base64");
        assert!(!b64.is_empty());
    }
}
