use crate::dataset_cache::{self, atomic_write, finish_atomic, temp_download_path, FileLock};
use crate::paths::{ensure_dir, fixture_path};
use crate::progress;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct DatasetFile {
    pub path: PathBuf,
    pub sha256: String,
    pub url: Option<String>,
}

fn fetch_client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent("PaleBlueDotRunner/0.1")
        .connect_timeout(Duration::from_secs(30))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()?)
}

pub fn fetch_buffer(url: &str) -> Result<Vec<u8>> {
    let client = fetch_client(Duration::from_secs(120))?;
    let mut last_err = None;
    for attempt in 0..5 {
        match client.get(url).send() {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    return match response.bytes() {
                        Ok(bytes) => Ok(bytes.to_vec()),
                        Err(err) => Err(anyhow!("error decoding response body for {url}: {err}")),
                    };
                }
                let retryable = status.is_server_error() || status.as_u16() == 429;
                last_err = Some(anyhow!("HTTP {} for {url}", status));
                if !retryable || attempt == 4 {
                    break;
                }
            }
            Err(err) => {
                last_err = Some(anyhow!("error sending request for {url}: {err}"));
                if attempt == 4 {
                    break;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(400 * 2u64.pow(attempt)));
    }
    Err(last_err.unwrap_or_else(|| anyhow!("failed to fetch {url}")))
}

pub fn fetch_to_path(url: &str, dest: &Path) -> Result<String> {
    // Dataset files can be multi-gigabyte EEG recordings. Stream them to disk
    // and allow a long transfer window instead of buffering the whole body.
    let client = fetch_client(Duration::from_secs(30 * 60))?;
    let mut last_err = None;
    for attempt in 0..5 {
        match client.get(url).send() {
            Ok(mut response) => {
                let status = response.status();
                if status.is_success() {
                    let file_name = dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("research data");
                    if dest.is_file() {
                        return sha256_file(dest, file_name);
                    }
                    let tmp = temp_download_path(dest);
                    let mut file = File::create(&tmp)?;
                    let mut hasher = Sha256::new();
                    let mut buf = [0u8; 64 * 1024];
                    progress::begin_download(file_name, response.content_length());
                    loop {
                        let n = match response.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => n,
                            Err(err) => {
                                let _ = fs::remove_file(&tmp);
                                return Err(anyhow!(
                                    "error decoding response body for {url}: {err}"
                                ));
                            }
                        };
                        hasher.update(&buf[..n]);
                        if let Err(err) = file.write_all(&buf[..n]) {
                            let _ = fs::remove_file(&tmp);
                            if dataset_cache::not_enough_space(&err) {
                                return Err(anyhow!(
                                    "There is not enough space on the disk while downloading {url}"
                                ));
                            }
                            return Err(err.into());
                        }
                        progress::add_download_bytes(n as u64);
                    }
                    file.flush()?;
                    drop(file);
                    finish_atomic(&tmp, dest)?;
                    return Ok(hex::encode(hasher.finalize()));
                }
                let retryable = status.is_server_error() || status.as_u16() == 429;
                last_err = Some(anyhow!("HTTP {} for {url}", status));
                if !retryable || attempt == 4 {
                    break;
                }
            }
            Err(err) => {
                last_err = Some(anyhow!("error sending request for {url}: {err}"));
                if attempt == 4 {
                    break;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(400 * 2u64.pow(attempt)));
    }
    Err(last_err.unwrap_or_else(|| anyhow!("failed to fetch {url}")))
}

fn sha256_file(path: &Path, file_name: &str) -> Result<String> {
    let total = fs::metadata(path)?.len();
    progress::begin_hash(file_name, total);
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        progress::set_hash_bytes(done, total);
    }
    Ok(hex::encode(hasher.finalize()))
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
    let cache_root = dataset_cache::resolve_access_path(&dataset_cache::cache_dir(data_dir));
    let cause_dir = cache_root.join(cause_id);
    ensure_dir(&cause_dir)?;
    let dest = cause_dir.join(file_name);
    let _file_lock = FileLock::acquire(&dest)?;
    if dest.is_file() {
        let digest = sha256_file(&dest, file_name)?;
        if expected_sha256.map(|e| e == digest).unwrap_or(true) {
            dataset_cache::touch(&dest);
            dataset_cache::pin_file(&dest);
            let stored = read_manifest_url(&cause_dir, file_name);
            return Ok(DatasetFile {
                path: dest,
                sha256: digest,
                url: stored.or_else(|| url.map(|s| s.to_string())),
            });
        }
        let _ = fs::remove_file(&dest);
    }
    dataset_cache::prepare_for_download(data_dir, 0)?;
    if offline {
        let fixture = fixture
            .map(|p| p.to_path_buf())
            .or_else(|| fixture_path(cause_id, file_name))
            .ok_or_else(|| anyhow!("offline fixture missing for {cause_id} {file_name}"))?;
        if !fixture.is_file() {
            return Err(anyhow!("offline fixture missing for {cause_id} {file_name}"));
        }
        progress::begin_prepare(&format!("Loading {file_name}"));
        let bytes = fs::read(&fixture)?;
        dataset_cache::prepare_for_download(data_dir, bytes.len() as u64)?;
        atomic_write(&dest, &bytes)?;
        let digest = sha256_file(&dest, file_name)?;
        let fixture_url = format!("fixture:{}", fixture.file_name().unwrap().to_string_lossy());
        write_manifest(&cause_dir, file_name, &fixture_url, &digest)?;
        dataset_cache::touch(&dest);
        dataset_cache::pin_file(&dest);
        return Ok(DatasetFile {
            path: dest,
            sha256: digest,
            url: Some(fixture_url),
        });
    }
    let url = url.ok_or_else(|| anyhow!("dataset URL missing for {file_name}"))?;
    let digest = fetch_to_path(url, &dest)?;
    progress::begin_hash(file_name, fs::metadata(&dest).map(|m| m.len()).unwrap_or(0));
    progress::set_hash_bytes(
        fs::metadata(&dest).map(|m| m.len()).unwrap_or(0),
        fs::metadata(&dest).map(|m| m.len()).unwrap_or(0),
    );
    if let Some(expected) = expected_sha256 {
        if digest != expected {
            let _ = fs::remove_file(&dest);
            return Err(anyhow!("SHA-256 mismatch for {file_name}: got {digest}"));
        }
    }
    write_manifest(&cause_dir, file_name, url, &digest)?;
    dataset_cache::touch(&dest);
    dataset_cache::pin_file(&dest);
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
    let tmp = cause_dir.join(format!("manifest.json.tmp.{}", std::process::id()));
    fs::write(&tmp, serde_json::to_string_pretty(&manifest)?)?;
    if path.is_file() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)?;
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
