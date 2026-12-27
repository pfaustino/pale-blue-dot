#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn python_bin() -> &'static str {
    "python3"
}

fn wait_http(url: &str, timeout: Duration) -> bool {
    let start = Instant::now();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    while start.elapsed() < timeout {
        if client
            .get(url)
            .send()
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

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

fn rewrite_bundle(src_zip: &Path, dest_dir: &Path, slice_id: &str) -> (Vec<u8>, Vec<u8>, String) {
    fs::create_dir_all(dest_dir).unwrap();
    let script = r#"
import hashlib, json, sys, zipfile
from pathlib import Path
src, dest, slice_id = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
with zipfile.ZipFile(src) as archive:
    files = {name: archive.read(name) for name in archive.namelist()}
project = json.loads(files["project.json"])
project["catalogs"]["lung-cancer"]["tiers"]["1"]["offlineSlices"][0]["id"] = slice_id
project["catalogs"]["lung-cancer"]["tiers"]["1"]["slices"][0]["id"] = slice_id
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
print(digest)
"#;
    let output = Command::new("python3")
        .args([
            "-c",
            script,
            src_zip.to_str().unwrap(),
            dest_dir.to_str().unwrap(),
            slice_id,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let digest = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (
        fs::read(dest_dir.join("pale-blue-dot-workloads.zip")).unwrap(),
        fs::read(dest_dir.join("boinc-manifest.json")).unwrap(),
        digest,
    )
}

fn start_coordinator(coord_dir: &Path, port: u16, release_base: &str) -> ChildGuard {
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let log = fs::File::create(coord_dir.join("coordinator.log")).unwrap();
    let err = log.try_clone().unwrap();
    let mut cmd = Command::new(python_bin());
    cmd.current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir)
        .env("PORT", port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .env("PBD_LEASE_TTL_SEC", "120")
        .env("PBD_RELEASE_MANIFEST_URL", format!("{release_base}/boinc-manifest.json"))
        .env("PBD_RELEASE_BUNDLE_URL", format!("{release_base}/pale-blue-dot-workloads.zip"))
        .env("PBD_BUNDLE_REFRESH_SEC", "1")
        .env("PBD_DOWNLOAD_ATTEMPTS", "1")
        .args(["-m", "coordinator"])
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err));
    ChildGuard(cmd.spawn().expect("spawn coordinator"))
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn stats(base: &str) -> Value {
    http()
        .get(format!("{base}/api/boinc/stats"))
        .send()
        .unwrap()
        .json()
        .unwrap()
}

fn wait_sha(base: &str, sha: &str, timeout: Duration) {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if stats(base).get("bundle_sha256").and_then(|v| v.as_str()) == Some(sha) {
            return;
        }
        thread::sleep(Duration::from_millis(200));
    }
    panic!("coordinator did not adopt {sha}: {}", stats(base));
}

fn register_and_finish(base: &str, device: &str, cause: &str, digest: &str) {
    let client = http();
    let current = stats(base);
    let sha = current["bundle_sha256"].as_str().unwrap().to_string();
    let generation = current["bundle_generation"].as_u64().unwrap();
    client
        .post(format!("{base}/api/boinc/register"))
        .json(&json!({
            "device_id": device,
            "contributor_id": format!("contrib-{device}"),
            "cause_id": cause,
            "capabilities": {"cpu": true}
        }))
        .send()
        .unwrap();
    let lease: Value = client
        .post(format!("{base}/api/boinc/lease"))
        .json(&json!({
            "device_id": device,
            "causeId": cause,
            "bundle_sha256": sha,
            "bundle_generation": generation
        }))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let unit = lease["work_unit_id"].as_str().expect("lease unit");
    let submit = client
        .post(format!("{base}/api/boinc/submit"))
        .json(&json!({
            "work_unit_id": unit,
            "device_id": device,
            "contributor_id": format!("contrib-{device}"),
            "result_sha256": digest,
            "bundle_sha256": sha,
            "bundle_generation": generation
        }))
        .send()
        .unwrap();
    assert!(submit.status().is_success(), "{}", submit.text().unwrap_or_default());
}

fn runner_digest(data: &Path) -> String {
    read_state(data)["units"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|unit| unit.get("sha256").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .expect("runner digest")
}

fn configure_runner(data: &Path, coord: &str, device: &str) {
    std::env::set_var("PBD_DATA_DIR", data);
    std::env::set_var("PBD_BOINC_SERVER_URL", coord);
    std::env::set_var("PBD_DEVICE_ID", device);
    std::env::set_var("PBD_CONTRIBUTOR_ID", format!("contrib-{device}"));
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_FIXTURE_DIR", common::repo_root().join("runner").join("fixtures"));
    std::env::set_var("PBD_RESEARCH_CAUSE", "lung-cancer");
    std::env::set_var("PBD_COMPUTE_LANE", "cpu");
    std::env::set_var("PBD_CONTINUOUS", "1");
}

fn tick_until<F>(coord: &Coordinator, timeout: Duration, mut done: F)
where
    F: FnMut(&Value) -> bool,
{
    let start = Instant::now();
    while start.elapsed() < timeout {
        coord.tick().unwrap();
        if done(&coord.status()) {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    panic!("runner did not reach expected state: {}", coord.status());
}

fn read_state(data: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(data.join("state.json")).unwrap()).unwrap()
}

#[test]
fn runner_computes_reused_unit_id_after_bundle_change() {
    let _guard = guard();
    let coord_dir = common::temp_data();
    let runner_dir = common::temp_data();
    let release = Arc::new(Mutex::new(Release {
        manifest: b"{}".to_vec(),
        bundle: Vec::new(),
    }));
    let release_base = spawn_release(release.clone());
    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let _coord = start_coordinator(coord_dir.path(), port, &release_base);
    assert!(wait_http(&format!("{base}/health"), Duration::from_secs(20)));
    let original_zip = coord_dir.path().join("pale-blue-dot-workloads.zip");
    let (bundle_a, manifest_a, sha_a) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-a"), "gen-a");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_a;
        next.manifest = manifest_a;
    }
    wait_sha(&base, &sha_a, Duration::from_secs(20));

    configure_runner(runner_dir.path(), &base, "device-a");
    let runner = Coordinator::new(runner_dir.path().to_path_buf()).unwrap();
    tick_until(&runner, Duration::from_secs(40), |status| {
        status["units"]
            .as_array()
            .map(|units| {
                units.iter().any(|unit| {
                    matches!(
                        unit.get("status").and_then(|v| v.as_str()),
                        Some("awaiting_quorum" | "verified")
                    )
                })
            })
            .unwrap_or(false)
    });
    register_and_finish(&base, "device-b", "lung-cancer", &runner_digest(runner_dir.path()));
    tick_until(&runner, Duration::from_secs(20), |status| {
        status["units"]
            .as_array()
            .map(|units| {
                units.iter().any(|unit| unit.get("status").and_then(|v| v.as_str()) == Some("verified"))
            })
            .unwrap_or(false)
    });
    let verified_id = read_state(runner_dir.path())["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit.get("status").and_then(|v| v.as_str()) == Some("verified"))
        .unwrap()["unitId"]
        .as_str()
        .unwrap()
        .to_string();

    let (bundle_b, manifest_b, sha_b) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-b"), "gen-b");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_b;
        next.manifest = manifest_b;
    }
    wait_sha(&base, &sha_b, Duration::from_secs(20));

    tick_until(&runner, Duration::from_secs(40), |status| {
        let units = status["units"].as_array().cloned().unwrap_or_default();
        let reused = units.iter().any(|unit| {
            unit.get("unitId").and_then(|v| v.as_str()) == Some(verified_id.as_str())
                && unit.get("bundleSha256").and_then(|v| v.as_str()) == Some(sha_b.as_str())
                && matches!(
                    unit.get("status").and_then(|v| v.as_str()),
                    Some("awaiting_quorum" | "verified")
                )
        });
        let stalled_assigned = units.iter().any(|unit| {
            unit.get("unitId").and_then(|v| v.as_str()) == Some(verified_id.as_str())
                && unit.get("status").and_then(|v| v.as_str()) == Some("assigned")
                && unit.get("bundleSha256").and_then(|v| v.as_str()) == Some(sha_b.as_str())
        });
        reused && !stalled_assigned
    });
}

#[test]
fn runner_restart_does_not_credit_old_generation_or_stall_on_assigned() {
    let _guard = guard();
    let coord_dir = common::temp_data();
    let runner_dir = common::temp_data();
    let release = Arc::new(Mutex::new(Release {
        manifest: b"{}".to_vec(),
        bundle: Vec::new(),
    }));
    let release_base = spawn_release(release.clone());
    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let _coord = start_coordinator(coord_dir.path(), port, &release_base);
    assert!(wait_http(&format!("{base}/health"), Duration::from_secs(20)));
    let original_zip = coord_dir.path().join("pale-blue-dot-workloads.zip");
    let (bundle_a, manifest_a, sha_a) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-a"), "restart-a");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_a;
        next.manifest = manifest_a;
    }
    wait_sha(&base, &sha_a, Duration::from_secs(20));

    configure_runner(runner_dir.path(), &base, "device-a");
    {
        let runner = Coordinator::new(runner_dir.path().to_path_buf()).unwrap();
        tick_until(&runner, Duration::from_secs(40), |status| {
            status["units"]
                .as_array()
                .map(|units| {
                    units.iter().any(|unit| {
                        unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum")
                    })
                })
                .unwrap_or(false)
        });
    }

    let mut state = read_state(runner_dir.path());
    if let Some(units) = state.get_mut("units").and_then(|v| v.as_array_mut()) {
        for unit in units {
            if unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum") {
                unit["status"] = json!("assigned");
                unit.as_object_mut().unwrap().remove("bundleSha256");
                unit.as_object_mut().unwrap().remove("bundleGeneration");
            }
        }
    }
    state.as_object_mut().unwrap().remove("bundleSha256");
    state.as_object_mut().unwrap().remove("bundleGeneration");
    fs::write(
        runner_dir.path().join("state.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();

    let (bundle_b, manifest_b, sha_b) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-b"), "restart-b");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_b;
        next.manifest = manifest_b;
    }
    wait_sha(&base, &sha_b, Duration::from_secs(20));
    register_and_finish(&base, "device-b", "lung-cancer", &"22".repeat(32));
    register_and_finish(&base, "device-c", "lung-cancer", &"22".repeat(32));

    let runner = Coordinator::new(runner_dir.path().to_path_buf()).unwrap();
    tick_until(&runner, Duration::from_secs(40), |status| {
        let units = status["units"].as_array().cloned().unwrap_or_default();
        let credited_legacy = units.iter().any(|unit| {
            unit.get("status").and_then(|v| v.as_str()) == Some("verified")
                && unit.get("bundleSha256").and_then(|v| v.as_str()) != Some(sha_b.as_str())
        });
        let leased_new = units.iter().any(|unit| {
            unit.get("bundleSha256").and_then(|v| v.as_str()) == Some(sha_b.as_str())
                && matches!(
                    unit.get("status").and_then(|v| v.as_str()),
                    Some("awaiting_quorum" | "verified")
                )
        });
        !credited_legacy && leased_new
    });
}

#[test]
fn runner_same_generation_restart_resubmits_recovered_unit() {
    let _guard = guard();
    let coord_dir = common::temp_data();
    let runner_dir = common::temp_data();
    let release = Arc::new(Mutex::new(Release {
        manifest: b"{}".to_vec(),
        bundle: Vec::new(),
    }));
    let release_base = spawn_release(release.clone());
    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let _coord = start_coordinator(coord_dir.path(), port, &release_base);
    assert!(wait_http(&format!("{base}/health"), Duration::from_secs(20)));
    let original_zip = coord_dir.path().join("pale-blue-dot-workloads.zip");
    let (bundle_a, manifest_a, sha_a) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-a"), "same-a");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_a;
        next.manifest = manifest_a;
    }
    wait_sha(&base, &sha_a, Duration::from_secs(20));
    configure_runner(runner_dir.path(), &base, "device-a");
    {
        let runner = Coordinator::new(runner_dir.path().to_path_buf()).unwrap();
        tick_until(&runner, Duration::from_secs(40), |status| {
            status["units"]
                .as_array()
                .map(|units| {
                    units.iter().any(|unit| {
                        unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum")
                    })
                })
                .unwrap_or(false)
        });
    }
    let mut state = read_state(runner_dir.path());
    if let Some(units) = state.get_mut("units").and_then(|v| v.as_array_mut()) {
        for unit in units {
            if unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum") {
                unit["status"] = json!("assigned");
            }
        }
    }
    fs::write(
        runner_dir.path().join("state.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();
    let runner = Coordinator::new(runner_dir.path().to_path_buf()).unwrap();
    tick_until(&runner, Duration::from_secs(40), |status| {
        status["units"]
            .as_array()
            .map(|units| {
                units.iter().any(|unit| {
                    unit.get("bundleSha256").and_then(|v| v.as_str()) == Some(sha_a.as_str())
                        && matches!(
                            unit.get("status").and_then(|v| v.as_str()),
                            Some("awaiting_quorum" | "verified")
                        )
                })
            })
            .unwrap_or(false)
    });
}

#[test]
fn runner_treats_a_b_a_as_a_new_generation() {
    let _guard = guard();
    let coord_dir = common::temp_data();
    let runner_dir = common::temp_data();
    let release = Arc::new(Mutex::new(Release {
        manifest: b"{}".to_vec(),
        bundle: Vec::new(),
    }));
    let release_base = spawn_release(release.clone());
    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let _coord = start_coordinator(coord_dir.path(), port, &release_base);
    assert!(wait_http(&format!("{base}/health"), Duration::from_secs(20)));
    let original_zip = coord_dir.path().join("pale-blue-dot-workloads.zip");
    let (bundle_a, manifest_a, sha_a) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-a"), "aba-a");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_a.clone();
        next.manifest = manifest_a.clone();
    }
    wait_sha(&base, &sha_a, Duration::from_secs(20));
    let generation_a = stats(&base)["bundle_generation"].as_u64().unwrap();
    configure_runner(runner_dir.path(), &base, "device-a");
    let runner = Coordinator::new(runner_dir.path().to_path_buf()).unwrap();
    tick_until(&runner, Duration::from_secs(40), |status| {
        status["units"]
            .as_array()
            .map(|units| {
                units.iter().any(|unit| {
                    unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum")
                })
            })
            .unwrap_or(false)
    });
    let (bundle_b, manifest_b, sha_b) =
        rewrite_bundle(&original_zip, &coord_dir.path().join("rel-b"), "aba-b");
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_b;
        next.manifest = manifest_b;
    }
    wait_sha(&base, &sha_b, Duration::from_secs(20));
    {
        let mut next = release.lock().unwrap();
        next.bundle = bundle_a;
        next.manifest = manifest_a;
    }
    wait_sha(&base, &sha_a, Duration::from_secs(20));
    let generation_back = stats(&base)["bundle_generation"].as_u64().unwrap();
    assert!(generation_back > generation_a);
    tick_until(&runner, Duration::from_secs(40), |status| {
        status["units"]
            .as_array()
            .map(|units| {
                units.iter().any(|unit| {
                    unit.get("bundleSha256").and_then(|v| v.as_str()) == Some(sha_a.as_str())
                        && unit.get("bundleGeneration").and_then(|v| v.as_u64()) == Some(generation_back)
                        && matches!(
                            unit.get("status").and_then(|v| v.as_str()),
                            Some("awaiting_quorum" | "verified")
                        )
                })
            })
            .unwrap_or(false)
    });
}
