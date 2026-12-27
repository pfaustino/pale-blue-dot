use crate::canonical::sha256_hex;
use crate::paths::{ensure_dir, fixture_path};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct DatasetFile {
    pub path: PathBuf,
    pub sha256: String,
    pub url: Option<String>,
}

pub fn fetch_buffer(url: &str) -> Result<Vec<u8>> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("PaleBlueDotRunner/0.1")
        .timeout(std::time::Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()?;
    let mut last_err = None;
    for attempt in 0..5 {
        match client.get(url).send() {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    return Ok(response.bytes()?.to_vec());
                }
                let retryable = status.is_server_error() || status.as_u16() == 429;
                last_err = Some(anyhow!("HTTP {} for {url}", status));
                if !retryable || attempt == 4 {
                    break;
                }
            }
            Err(err) => {
                last_err = Some(anyhow!(err));
                if attempt == 4 {
                    break;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(400 * 2u64.pow(attempt)));
    }
    Err(last_err.unwrap_or_else(|| anyhow!("failed to fetch {url}")))
}

pub fn is_retryable_http_status(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

pub fn get_dataset(
    data_dir: &Path,
    cause_id: &str,
    file_name: &str,
    url: Option<&str>,
    expected_sha256: Option<&str>,
    offline: bool,
    fixture: Option<&Path>,
) -> Result<DatasetFile> {
    let cause_dir = data_dir.join("datasets").join(cause_id);
    ensure_dir(&cause_dir)?;
    let dest = cause_dir.join(file_name);
    if dest.is_file() {
        let digest = sha256_hex(&fs::read(&dest)?);
        if expected_sha256.map(|e| e == digest).unwrap_or(true) {
            let stored = read_manifest_url(&cause_dir, file_name);
            return Ok(DatasetFile {
                path: dest,
                sha256: digest,
                url: stored.or_else(|| url.map(|s| s.to_string())),
            });
        }
    }
    if offline {
        let fixture = fixture
            .map(|p| p.to_path_buf())
            .or_else(|| fixture_path(cause_id, file_name))
            .ok_or_else(|| anyhow!("offline fixture missing for {cause_id} {file_name}"))?;
        if !fixture.is_file() {
            return Err(anyhow!("offline fixture missing for {cause_id} {file_name}"));
        }
        fs::copy(&fixture, &dest)?;
        let digest = sha256_hex(&fs::read(&dest)?);
        let fixture_url = format!("fixture:{}", fixture.file_name().unwrap().to_string_lossy());
        write_manifest(&cause_dir, file_name, &fixture_url, &digest)?;
        return Ok(DatasetFile {
            path: dest,
            sha256: digest,
            url: Some(fixture_url),
        });
    }
    let url = url.ok_or_else(|| anyhow!("dataset URL missing for {file_name}"))?;
    let buf = fetch_buffer(url)?;
    let digest = sha256_hex(&buf);
    if let Some(expected) = expected_sha256 {
        if digest != expected {
            return Err(anyhow!("SHA-256 mismatch for {file_name}: got {digest}"));
        }
    }
    fs::write(&dest, &buf)?;
    write_manifest(&cause_dir, file_name, url, &digest)?;
    Ok(DatasetFile {
        path: dest,
        sha256: digest,
        url: Some(url.to_string()),
    })
}

fn read_manifest_url(cause_dir: &Path, file_name: &str) -> Option<String> {
    let path = cause_dir.join("manifest.json");
    let text = fs::read_to_string(path).ok()?;
    let manifest: Value = serde_json::from_str(&text).ok()?;
    manifest
        .get("files")
        .and_then(|f| f.get(file_name))
        .and_then(|e| e.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
}

fn write_manifest(cause_dir: &Path, file_name: &str, url: &str, sha256: &str) -> Result<()> {
    let path = cause_dir.join("manifest.json");
    let mut manifest: Value = if path.is_file() {
        serde_json::from_str(&fs::read_to_string(&path).unwrap_or_else(|_| "{}".into())).unwrap_or(json!({"files":{}}))
    } else {
        json!({"files":{}})
    };
    if manifest.get("files").is_none() {
        manifest["files"] = json!({});
    }
    manifest["files"][file_name] = json!({
        "url": url,
        "sha256": sha256,
        "downloadedAt": chrono::Utc::now().to_rfc3339(),
    });
    fs::write(path, serde_json::to_string_pretty(&manifest)?)?;
    Ok(())
}

pub fn gunzip_file(path: &Path) -> Result<Vec<u8>> {
    use flate2::read::GzDecoder;
    use std::io::Read;
    let file = fs::File::open(path)?;
    let mut decoder = GzDecoder::new(file);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}
