mod common;

use pale_blue_dot_rs::boinc::ensure_workload_bundle;
use pale_blue_dot_rs::canonical::sha256_hex;
use pale_blue_dot_rs::project;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone)]
struct Release {
    manifest: Vec<u8>,
    bundle: Vec<u8>,
}

fn spawn_release(state: Arc<Mutex<Release>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let req = String::from_utf8_lossy(&buf);
            let release = state.lock().unwrap().clone();
            let (ctype, body) = if req.contains("boinc-manifest.json") {
                ("application/json", release.manifest)
            } else {
                ("application/zip", release.bundle)
            };
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    format!("http://{addr}")
}

fn rewrite_bundle(src_zip: &std::path::Path, dest_dir: &std::path::Path, slice_id: &str) -> (Vec<u8>, Vec<u8>) {
    fs::create_dir_all(dest_dir).unwrap();
    let script = r#"
import hashlib, json, sys, zipfile
from pathlib import Path
src, dest, slice_id = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
with zipfile.ZipFile(src) as archive:
    files = {name: archive.read(name) for name in archive.namelist()}
project = json.loads(files["project.json"])
project["catalogs"]["lung-cancer"]["tiers"]["1"]["offlineSlices"][0]["id"] = slice_id
files["project.json"] = json.dumps(project).encode()
bundle = dest / "pale-blue-dot-workloads.zip"
with zipfile.ZipFile(bundle, "w") as archive:
    for name, data in files.items():
        archive.writestr(name, data)
digest = hashlib.sha256(bundle.read_bytes()).hexdigest()
(dest / "boinc-manifest.json").write_text(json.dumps({
    "project": "pale-blue-dot",
    "bundle": "pale-blue-dot-workloads.zip",
    "sha256": digest,
}))
"#;
    let status = Command::new("python3")
        .args([
            "-c",
            script,
            src_zip.to_str().unwrap(),
            dest_dir.to_str().unwrap(),
            slice_id,
        ])
        .status()
        .unwrap();
    assert!(status.success());
    (
        fs::read(dest_dir.join("pale-blue-dot-workloads.zip")).unwrap(),
        fs::read(dest_dir.join("boinc-manifest.json")).unwrap(),
    )
}

#[test]
fn runner_reloads_bundle_when_manifest_sha_changes() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let original_zip_path = dir.path().join("boinc-cache/pale-blue-dot-workloads.zip");
    let original_zip = fs::read(&original_zip_path).unwrap();
    let original_sha = sha256_hex(&original_zip);
    let original_manifest =
        fs::read(dir.path().join("projects/pale-blue-dot/boinc-manifest.json")).unwrap();

    let state = Arc::new(Mutex::new(Release {
        manifest: original_manifest,
        bundle: original_zip,
    }));
    let base = spawn_release(state.clone());
    std::env::remove_var("PBD_OFFLINE");
    std::env::set_var("PBD_BOINC_SERVER_URL", &base);
    std::env::set_var(
        "PBD_BOINC_MANIFEST_URL",
        format!("{base}/boinc-manifest.json"),
    );

    let first = ensure_workload_bundle(dir.path()).unwrap();
    assert_eq!(first.manifest["sha256"].as_str().unwrap(), original_sha);

    let (next_zip, next_manifest) = rewrite_bundle(
        &original_zip_path,
        &dir.path().join("next-release"),
        "runner-refresh-slice",
    );
    let next_sha = sha256_hex(&next_zip);
    assert_ne!(next_sha, original_sha);
    {
        let mut release = state.lock().unwrap();
        release.bundle = next_zip;
        release.manifest = next_manifest;
    }

    let started = std::time::Instant::now();
    let second = loop {
        match ensure_workload_bundle(dir.path()) {
            Ok(ready) if ready.manifest["sha256"].as_str() == Some(next_sha.as_str()) => break ready,
            Ok(_) | Err(_) if started.elapsed() < Duration::from_secs(8) => {
                thread::sleep(Duration::from_millis(50));
            }
            Ok(ready) => panic!("runner kept stale bundle {}", ready.manifest),
            Err(err) => panic!("runner failed to reload bundle: {err}"),
        }
    };
    assert_eq!(second.source, "coordinator");
    let project =
        project::load_project_file(&dir.path().join("projects/pale-blue-dot/project.json")).unwrap();
    assert_eq!(
        project.catalogs["lung-cancer"]["tiers"]["1"]["offlineSlices"][0]["id"],
        "runner-refresh-slice"
    );

    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_BOINC_SERVER_URL");
}
