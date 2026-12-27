use crate::canonical::sha256_hex;
use crate::datasets::fetch_buffer;
use crate::paths::{offline, repo_root};
use crate::project::{self, Project};
use crate::zip::extract_zip;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/boinc-manifest.json";
pub const WAITING: &str = "Waiting for BOINC scheduling server";

#[derive(Debug, Clone)]
pub struct BundleReady {
    pub project_dir: PathBuf,
    pub manifest: Value,
    pub source: String,
}

fn server_base() -> Option<String> {
    std::env::var("PBD_BOINC_SERVER_URL")
        .ok()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
}

pub fn manifest_url() -> String {
    if let Some(base) = server_base() {
        return format!("{base}/api/boinc/manifest");
    }
    std::env::var("PBD_BOINC_MANIFEST_URL").unwrap_or_else(|_| DEFAULT_MANIFEST_URL.to_string())
}

fn pack_local(out_dir: &Path) -> Result<(PathBuf, Value)> {
    let root = repo_root().ok_or_else(|| anyhow!("local BOINC packer is unavailable"))?;
    let pack_js = root.join("boinc-server").join("pack.js");
    if !pack_js.is_file() {
        return Err(anyhow!("local BOINC packer is unavailable"));
    }
    fs::create_dir_all(out_dir)?;
    let status = Command::new("node")
        .arg(&pack_js)
        .arg(out_dir)
        .status()
        .map_err(|e| anyhow!("failed to run local BOINC packer: {e}"))?;
    if !status.success() {
        return Err(anyhow!("local BOINC packer failed"));
    }
    let bundle = out_dir.join("pale-blue-dot-workloads.zip");
    let manifest: Value = serde_json::from_str(&fs::read_to_string(out_dir.join("boinc-manifest.json"))?)?;
    Ok((bundle, manifest))
}

pub fn ensure_workload_bundle(data_dir: &Path) -> Result<BundleReady> {
    let project_dir = data_dir.join("projects").join("pale-blue-dot");
    let marker = project_dir.join("boinc-manifest.json");
    let project_json = project_dir.join("project.json");

    if offline() && server_base().is_none() && repo_root().is_some() {
        let packed_dir = data_dir.join("boinc-cache");
        let (bundle_path, manifest) = pack_local(&packed_dir)?;
        let zip = fs::read(&bundle_path)?;
        let digest = sha256_hex(&zip);
        let expected = manifest.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
        if digest != expected {
            return Err(anyhow!("BOINC workload bundle SHA-256 mismatch"));
        }
        let _ = fs::remove_dir_all(&project_dir);
        fs::create_dir_all(&project_dir)?;
        extract_zip(&zip, &project_dir)?;
        fs::write(&marker, serde_json::to_string_pretty(&manifest)?)?;
        project::load_project_file(&project_json)?;
        return Ok(BundleReady {
            project_dir,
            manifest,
            source: "local-offline".into(),
        });
    }

    let manifest: Value = serde_json::from_slice(&fetch_buffer(&manifest_url())?)?;
    let expected = manifest
        .get("sha256")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("BOINC manifest is missing bundle metadata"))?;
    if manifest.get("bundle").and_then(|v| v.as_str()).is_none() {
        return Err(anyhow!("BOINC manifest is missing bundle metadata"));
    }
    if marker.is_file() && project_json.is_file() {
        let cached: Value = serde_json::from_str(&fs::read_to_string(&marker)?)?;
        if cached.get("sha256").and_then(|v| v.as_str()) == Some(expected) {
            project::load_project_file(&project_json)?;
            return Ok(BundleReady {
                project_dir,
                manifest,
                source: "cache".into(),
            });
        }
    }

    let bundle_name = manifest.get("bundle").and_then(|v| v.as_str()).unwrap();
    let bundle_url = if let Some(url) = manifest.get("url").and_then(|v| v.as_str()) {
        url.to_string()
    } else if let Some(base) = server_base() {
        let path = manifest
            .get("downloadPath")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("/api/boinc/download/{bundle_name}"));
        format!("{base}{path}")
    } else {
        let base = manifest_url();
        reqwest::Url::parse(&base)?
            .join(bundle_name)?
            .to_string()
    };
    let zip = fetch_buffer(&bundle_url)?;
    let digest = sha256_hex(&zip);
    if digest != expected {
        return Err(anyhow!("BOINC workload bundle SHA-256 mismatch"));
    }
    fs::create_dir_all(data_dir.join("boinc-cache"))?;
    fs::write(data_dir.join("boinc-cache").join(bundle_name), &zip)?;
    let _ = fs::remove_dir_all(&project_dir);
    fs::create_dir_all(&project_dir)?;
    extract_zip(&zip, &project_dir)?;
    fs::write(&marker, serde_json::to_string_pretty(&manifest)?)?;
    project::load_project_file(&project_json)?;
    Ok(BundleReady {
        project_dir,
        manifest,
        source: if server_base().is_some() {
            "server".into()
        } else {
            "release".into()
        },
    })
}

pub fn read_shader(project_dir: &Path, shader_id: &str) -> Result<(String, String)> {
    let meta = project::shader_by_id(shader_id)
        .ok_or_else(|| anyhow!("shader {shader_id} is not in the BOINC manifest"))?;
    let path = project_dir.join(&meta.file);
    let bytes = fs::read(&path)?;
    let digest = sha256_hex(&bytes);
    if digest != meta.sha256 {
        return Err(anyhow!("shader {shader_id} SHA-256 mismatch"));
    }
    Ok((String::from_utf8(bytes)?, digest))
}

pub fn load_cached_project(data_dir: &Path) -> Result<Option<Project>> {
    let path = data_dir
        .join("projects")
        .join("pale-blue-dot")
        .join("project.json");
    if path.is_file() {
        Ok(Some(project::load_project_file(&path)?))
    } else {
        Ok(None)
    }
}
