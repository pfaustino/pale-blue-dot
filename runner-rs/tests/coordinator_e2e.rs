mod common;

use pale_blue_dot_rs::canonical::hash_result;
use pale_blue_dot_rs::jobs::run_cpu_job;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

static E2E_LOCK: Mutex<()> = Mutex::new(());

fn e2e_guard() -> MutexGuard<'static, ()> {
    E2E_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn python_bin() -> &'static str {
    if Command::new("python3")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        "python3"
    } else {
        "python"
    }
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

fn spawn_logged(mut cmd: Command, log_path: &Path) -> ChildGuard {
    let log = fs::File::create(log_path).unwrap();
    let err = log.try_clone().unwrap();
    cmd.stdout(Stdio::from(log)).stderr(Stdio::from(err));
    ChildGuard(cmd.spawn().expect("spawn process"))
}

#[test]
fn two_runners_compute_identical_leased_inputs() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let slice = json!({
        "index": 0,
        "total": 2,
        "id": "ligands-0",
        "label": "EGFR ligands 1–4",
        "progress": "Slice 1 of 2 · EGFR ligands 1–4",
        "ligandIndex": 0,
        "ligandStart": 0,
        "ligandCount": 4
    });
    let unit = json!({
        "unitId": "lung-cancer-t1-0000",
        "researchCause": "lung-cancer",
        "slice": slice,
        "unitIndex": 1,
        "seed": 1017
    });
    let a = run_cpu_job("lung-cancer", &unit, dir.path()).unwrap();
    let b = run_cpu_job("lung-cancer", &unit, dir.path()).unwrap();
    assert_eq!(hash_result(&a), hash_result(&b));
    assert_eq!(a.get("sha256"), b.get("sha256"));
}

#[test]
fn two_rust_runners_reach_coordinator_quorum() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner_a = common::temp_data();
    let runner_b = common::temp_data();
    let coord_port = free_port();
    let port_a = free_port();
    let port_b = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .env("PBD_LEASE_TTL_SEC", "120")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(
        wait_http(&format!("{coord_url}/health"), Duration::from_secs(20)),
        "coordinator did not start: {}",
        fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default()
    );

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let spawn_runner = |data: &Path, port: u16, device: &str, log_name: &str| {
        let mut cmd = Command::new(bin);
        cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
            .env("PBD_DATA_DIR", data)
            .env("PBD_BOINC_SERVER_URL", &coord_url)
            .env("PBD_DEVICE_ID", device)
            .env("PBD_CONTRIBUTOR_ID", format!("contrib-{device}"))
            .env("PBD_OFFLINE", "1")
            .env("PBD_FIXTURE_DIR", repo.join("runner").join("fixtures"))
            .env("PBD_RESEARCH_CAUSE", "lung-cancer")
            .env("PBD_COMPUTE_LANE", "cpu")
            .env("PBD_CONTINUOUS", "1")
            .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
        spawn_logged(cmd, &data.join(log_name))
    };
    let _runner_a = spawn_runner(runner_a.path(), port_a, "device-a", "runner.log");
    let _runner_b = spawn_runner(runner_b.path(), port_b, "device-b", "runner.log");

    assert!(
        wait_http(
            &format!("http://127.0.0.1:{port_a}/api/status"),
            Duration::from_secs(20)
        ),
        "runner a did not start: {}",
        fs::read_to_string(runner_a.path().join("runner.log")).unwrap_or_default()
    );
    assert!(
        wait_http(
            &format!("http://127.0.0.1:{port_b}/api/status"),
            Duration::from_secs(20)
        ),
        "runner b did not start: {}",
        fs::read_to_string(runner_b.path().join("runner.log")).unwrap_or_default()
    );

    let client = reqwest::blocking::Client::new();
    let start = Instant::now();
    let mut verified = None;
    while start.elapsed() < Duration::from_secs(90) {
        if let Ok(resp) = client.get(format!("{coord_url}/api/boinc/stats")).send() {
            if let Ok(stats) = resp.json::<Value>() {
                if stats
                    .get("verified_work_units")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    >= 1
                {
                    verified = Some(stats);
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
    let stats = verified.unwrap_or_else(|| {
        panic!(
            "no verified quorum\ncoord:\n{}\nrunner a:\n{}\nrunner b:\n{}\nstatus a:{}\nstatus b:{}",
            fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default(),
            fs::read_to_string(runner_a.path().join("runner.log")).unwrap_or_default(),
            fs::read_to_string(runner_b.path().join("runner.log")).unwrap_or_default(),
            client
                .get(format!("http://127.0.0.1:{port_a}/api/status"))
                .send()
                .ok()
                .and_then(|r| r.text().ok())
                .unwrap_or_default(),
            client
                .get(format!("http://127.0.0.1:{port_b}/api/status"))
                .send()
                .ok()
                .and_then(|r| r.text().ok())
                .unwrap_or_default(),
        )
    });
    let record = &stats["recent_verified"][0];
    let devices: Vec<_> = record["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row.get("device_id").and_then(|v| v.as_str()))
        .collect();
    assert!(devices.contains(&"device-a"), "{record}");
    assert!(devices.contains(&"device-b"), "{record}");
    let hashes: Vec<_> = record["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row.get("result_sha256").and_then(|v| v.as_str()))
        .collect();
    assert_eq!(hashes.len(), 2);
    assert_eq!(hashes[0], hashes[1]);
    assert_eq!(record["result_sha256"].as_str(), Some(hashes[0]));

    let start = Instant::now();
    let mut status_a = Value::Null;
    while start.elapsed() < Duration::from_secs(20) {
        if let Ok(resp) = client
            .get(format!("http://127.0.0.1:{port_a}/api/status"))
            .send()
        {
            if let Ok(status) = resp.json::<Value>() {
                if status["coordinatorConnected"] == true {
                    status_a = status;
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(status_a["coordinatorConnected"], true, "{status_a}");
    assert_eq!(status_a["deviceId"], "device-a");
    assert!(status_a["coordinatorStatus"]
        .as_str()
        .unwrap()
        .contains("Connected"));
}

#[test]
fn leftover_local_unit_confirms_coordinator_lease_before_submit() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner = common::temp_data();
    let coord_port = free_port();
    let port = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .env("PBD_LEASE_TTL_SEC", "120")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(
        wait_http(&format!("{coord_url}/health"), Duration::from_secs(20)),
        "coordinator did not start: {}",
        fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default()
    );

    let client = reqwest::blocking::Client::new();
    let stats: Value = client
        .get(format!("{coord_url}/api/boinc/stats"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let leftover: Value = client
        .get(format!("{coord_url}/api/boinc/unit/lung-cancer-t1-0001"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let state = json!({
        "units": [{
            "unitId": "lung-cancer-t1-0001",
            "experimentId": "lung-cancer",
            "researchCause": "lung-cancer",
            "status": "queued",
            "seed": leftover["payload"]["seed"],
            "slice": leftover["payload"]["slice"],
            "remote": true,
            "bundleSha256": stats["bundle_sha256"],
            "bundleGeneration": stats["bundle_generation"],
            "leaseTtlSec": 120
        }],
        "researchCause": "lung-cancer",
        "continuous": true,
        "preference": "cpu",
        "bundleSha256": stats["bundle_sha256"],
        "bundleGeneration": stats["bundle_generation"]
    });
    fs::write(
        runner.path().join("state.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let mut cmd = Command::new(bin);
    cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", runner.path())
        .env("PBD_BOINC_SERVER_URL", &coord_url)
        .env("PBD_DEVICE_ID", "leftover-device")
        .env("PBD_CONTRIBUTOR_ID", "contrib-leftover")
        .env("PBD_OFFLINE", "1")
        .env("PBD_FIXTURE_DIR", repo.join("runner").join("fixtures"))
        .env("PBD_RESEARCH_CAUSE", "lung-cancer")
        .env("PBD_COMPUTE_LANE", "cpu")
        .env("PBD_CONTINUOUS", "1")
        .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
    let _runner = spawn_logged(cmd, &runner.path().join("runner.log"));
    assert!(wait_http(
        &format!("http://127.0.0.1:{port}/api/status"),
        Duration::from_secs(20)
    ));

    let start = Instant::now();
    let mut submitted = false;
    let mut status = Value::Null;
    while start.elapsed() < Duration::from_secs(30) {
        if let Ok(resp) = client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
        {
            if let Ok(body) = resp.json::<Value>() {
                status = body;
                let logs = status["coordinatorLogs"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let dropped = logs.iter().any(|row| {
                    row.as_str()
                        .unwrap_or("")
                        .contains("dropped after bundle change")
                });
                assert!(!dropped, "leftover unit was dropped after a 409: {status}");
            }
        }
        if let Ok(unit) = client
            .get(format!("{coord_url}/api/boinc/unit/lung-cancer-t1-0000"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            let replicas = unit["replicas"].as_array().cloned().unwrap_or_default();
            if replicas.iter().any(|row| {
                row["device_id"] == "leftover-device" && row["status"] == "submitted"
            }) {
                submitted = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    assert!(
        submitted,
        "runner computed a leftover local unit without taking the coordinator lease: {status}\n{}",
        fs::read_to_string(runner.path().join("runner.log")).unwrap_or_default()
    );
}

#[test]
fn two_rust_runners_reach_epilepsy_quorum_on_live_catalog() {
    if std::env::var("PBD_LIVE_CATALOG").ok().as_deref() != Some("1") {
        eprintln!("skipping live epilepsy catalog test; set PBD_LIVE_CATALOG=1 to run");
        return;
    }
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner_a = common::temp_data();
    let runner_b = common::temp_data();
    let coord_port = free_port();
    let port_a = free_port();
    let port_b = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env_remove("PBD_OFFLINE")
        .env("PBD_LEASE_TTL_SEC", "120")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(
        wait_http(&format!("{coord_url}/health"), Duration::from_secs(180)),
        "live coordinator did not start: {}",
        fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default()
    );

    let client = reqwest::blocking::Client::new();
    let stats: Value = client
        .get(format!("{coord_url}/api/boinc/stats"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let epilepsy_total = stats["causes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["cause_id"] == "epilepsy")
        .and_then(|row| row["total"].as_u64())
        .unwrap_or(0);
    let start = Instant::now();
    let mut epilepsy_total = epilepsy_total;
    while epilepsy_total <= 831 && start.elapsed() < Duration::from_secs(180) {
        thread::sleep(Duration::from_secs(1));
        if let Ok(stats) = client
            .get(format!("{coord_url}/api/boinc/stats"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            epilepsy_total = stats["causes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["cause_id"] == "epilepsy")
                .and_then(|row| row["total"].as_u64())
                .unwrap_or(0);
        }
    }
    let final_stats: Value = client
        .get(format!("{coord_url}/api/boinc/stats"))
        .send()
        .ok()
        .and_then(|r| r.json().ok())
        .unwrap_or(Value::Null);
    assert!(
        epilepsy_total > 831,
        "live epilepsy catalog was not expanded: {epilepsy_total}; catalog_error={:?}; catalog_ready={:?}; coordinator.log={}",
        final_stats.get("catalog_error"),
        final_stats.get("catalog_ready"),
        fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default()
    );

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let spawn_runner = |data: &Path, port: u16, device: &str| {
        let mut cmd = Command::new(bin);
        cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
            .env("PBD_DATA_DIR", data)
            .env("PBD_BOINC_SERVER_URL", &coord_url)
            .env("PBD_DEVICE_ID", device)
            .env("PBD_CONTRIBUTOR_ID", format!("contrib-{device}"))
            .env("PBD_OFFLINE", "1")
            .env("PBD_FIXTURE_DIR", repo.join("runner").join("fixtures"))
            .env("PBD_RESEARCH_CAUSE", "epilepsy")
            .env("PBD_COMPUTE_LANE", "cpu")
            .env("PBD_CONTINUOUS", "1")
            .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
        spawn_logged(cmd, &data.join("runner.log"))
    };
    let _runner_a = spawn_runner(runner_a.path(), port_a, "epi-a");
    let _runner_b = spawn_runner(runner_b.path(), port_b, "epi-b");
    assert!(
        wait_http(
            &format!("http://127.0.0.1:{port_a}/api/status"),
            Duration::from_secs(90)
        ),
        "epilepsy runner a did not start: {}",
        fs::read_to_string(runner_a.path().join("runner.log")).unwrap_or_default()
    );
    assert!(
        wait_http(
            &format!("http://127.0.0.1:{port_b}/api/status"),
            Duration::from_secs(90)
        ),
        "epilepsy runner b did not start: {}",
        fs::read_to_string(runner_b.path().join("runner.log")).unwrap_or_default()
    );

    let start = Instant::now();
    let mut verified = None;
    while start.elapsed() < Duration::from_secs(90) {
        if let Ok(resp) = client.get(format!("{coord_url}/api/boinc/stats")).send() {
            if let Ok(stats) = resp.json::<Value>() {
                if stats["verified_work_units"].as_u64().unwrap_or(0) >= 1 {
                    verified = Some(stats);
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
    let stats = verified.expect("epilepsy quorum");
    assert_eq!(stats["recent_verified"][0]["cause_id"], "epilepsy");
}

#[test]
fn single_volunteer_keeps_computing_while_waiting_for_quorum() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner = common::temp_data();
    let coord_port = free_port();
    let port = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(wait_http(
        &format!("{coord_url}/health"),
        Duration::from_secs(20)
    ));

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let mut cmd = Command::new(bin);
    cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", runner.path())
        .env("PBD_BOINC_SERVER_URL", &coord_url)
        .env("PBD_DEVICE_ID", "solo-device")
        .env("PBD_OFFLINE", "1")
        .env("PBD_FIXTURE_DIR", repo.join("runner").join("fixtures"))
        .env("PBD_RESEARCH_CAUSE", "lung-cancer")
        .env("PBD_COMPUTE_LANE", "cpu")
        .env("PBD_CONTINUOUS", "1")
        .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
    let _runner = spawn_logged(cmd, &runner.path().join("runner.log"));
    assert!(wait_http(
        &format!("http://127.0.0.1:{port}/api/status"),
        Duration::from_secs(20)
    ));

    let client = reqwest::blocking::Client::new();
    let start = Instant::now();
    let mut saw_waiting = false;
    let mut submitted = 0u64;
    while start.elapsed() < Duration::from_secs(60) {
        if let Ok(status) = client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            let waiting = status["units"]
                .as_array()
                .unwrap_or(&vec![])
                .iter()
                .filter(|unit| unit["status"] == "awaiting_quorum")
                .count();
            submitted = waiting as u64;
            let text = status["verificationStatus"].as_str().unwrap_or("");
            if waiting >= 2 && text.contains("waiting for a second") {
                saw_waiting = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
    assert!(
        saw_waiting,
        "single volunteer did not keep computing while waiting: submitted={submitted} status={}",
        client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .ok()
            .and_then(|r| r.text().ok())
            .unwrap_or_default()
    );
}

#[test]
fn restart_with_expired_download_retry_leases_and_submits() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner = common::temp_data();
    let coord_port = free_port();
    let port = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .env("PBD_LEASE_TTL_SEC", "120")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(
        wait_http(&format!("{coord_url}/health"), Duration::from_secs(20)),
        "coordinator did not start: {}",
        fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default()
    );

    let client = reqwest::blocking::Client::new();
    let stats: Value = client
        .get(format!("{coord_url}/api/boinc/stats"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let queued: Value = client
        .get(format!("{coord_url}/api/boinc/unit/lung-cancer-t1-0000"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let quarantined: Value = client
        .get(format!("{coord_url}/api/boinc/unit/lung-cancer-t1-0001"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let past = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        - 1_000;
    let state = json!({
        "units": [
            {
                "unitId": "lung-cancer-t1-0000",
                "experimentId": "lung-cancer",
                "researchCause": "lung-cancer",
                "status": "queued",
                "remote": true,
                "seed": queued["payload"]["seed"],
                "slice": queued["payload"]["slice"],
                "bundleSha256": stats["bundle_sha256"],
                "bundleGeneration": stats["bundle_generation"],
                "leaseTtlSec": 120,
                "downloadFailures": 1,
                "retryAfterMs": past,
                "downloadError": "error decoding response body"
            },
            {
                "unitId": "lung-cancer-t1-0001",
                "experimentId": "lung-cancer",
                "researchCause": "lung-cancer",
                "status": "quarantined",
                "remote": true,
                "seed": quarantined["payload"]["seed"],
                "slice": quarantined["payload"]["slice"],
                "bundleSha256": stats["bundle_sha256"],
                "bundleGeneration": stats["bundle_generation"],
                "quarantineReason": "execution_error",
                "quarantineError": "error decoding response body"
            }
        ],
        "researchCause": "lung-cancer",
        "continuous": true,
        "preference": "cpu",
        "bundleSha256": stats["bundle_sha256"],
        "bundleGeneration": stats["bundle_generation"]
    });
    fs::write(
        runner.path().join("state.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let mut cmd = Command::new(bin);
    cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", runner.path())
        .env("PBD_BOINC_SERVER_URL", &coord_url)
        .env("PBD_DEVICE_ID", "restart-device")
        .env("PBD_CONTRIBUTOR_ID", "contrib-restart")
        .env("PBD_OFFLINE", "1")
        .env("PBD_FIXTURE_DIR", repo.join("runner").join("fixtures"))
        .env("PBD_RESEARCH_CAUSE", "lung-cancer")
        .env("PBD_COMPUTE_LANE", "cpu")
        .env("PBD_CONTINUOUS", "1")
        .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
    let _runner = spawn_logged(cmd, &runner.path().join("runner.log"));
    assert!(wait_http(
        &format!("http://127.0.0.1:{port}/api/status"),
        Duration::from_secs(20)
    ));

    let start = Instant::now();
    let mut submitted = false;
    let mut status = Value::Null;
    while start.elapsed() < Duration::from_secs(30) {
        if let Ok(body) = client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            status = body;
            let retry = &status["downloadRetry"];
            let stuck = retry["active"] == true
                && retry["waiting"] == false
                && status["active"].is_null()
                && retry["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("retry automatically in 0s");
            assert!(
                !stuck || start.elapsed() < Duration::from_secs(3),
                "restart stayed stuck on an expired download retry: {status}"
            );
        }
        if let Ok(unit) = client
            .get(format!("{coord_url}/api/boinc/unit/lung-cancer-t1-0000"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            let replicas = unit["replicas"].as_array().cloned().unwrap_or_default();
            if replicas.iter().any(|row| {
                row["device_id"] == "restart-device" && row["status"] == "submitted"
            }) {
                submitted = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    assert!(
        submitted,
        "runner did not resume after restart with an expired download retry: {status}\n{}",
        fs::read_to_string(runner.path().join("runner.log")).unwrap_or_default()
    );
}

#[test]
fn second_runner_pairs_onto_waiting_replica() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner_a = common::temp_data();
    let runner_b = common::temp_data();
    let coord_port = free_port();
    let port_a = free_port();
    let port_b = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(wait_http(
        &format!("{coord_url}/health"),
        Duration::from_secs(20)
    ));

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let spawn_runner = |data: &Path, port: u16, device: &str, continuous: &str| {
        let mut cmd = Command::new(bin);
        cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
            .env("PBD_DATA_DIR", data)
            .env("PBD_BOINC_SERVER_URL", &coord_url)
            .env("PBD_DEVICE_ID", device)
            .env("PBD_CONTRIBUTOR_ID", format!("contrib-{device}"))
            .env("PBD_OFFLINE", "1")
            .env("PBD_FIXTURE_DIR", repo.join("runner").join("fixtures"))
            .env("PBD_RESEARCH_CAUSE", "lung-cancer")
            .env("PBD_COMPUTE_LANE", "cpu")
            .env("PBD_CONTINUOUS", continuous)
            .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
        spawn_logged(cmd, &data.join("runner.log"))
    };

    let _runner_a = spawn_runner(runner_a.path(), port_a, "pair-a", "0");
    assert!(wait_http(
        &format!("http://127.0.0.1:{port_a}/api/status"),
        Duration::from_secs(20)
    ));

    let client = reqwest::blocking::Client::new();
    let start = Instant::now();
    let mut waiting_unit = None;
    while start.elapsed() < Duration::from_secs(30) {
        if let Ok(status) = client
            .get(format!("http://127.0.0.1:{port_a}/api/status"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            if let Some(unit) = status["units"].as_array().and_then(|units| {
                units.iter().find(|unit| unit["status"] == "awaiting_quorum")
            }) {
                waiting_unit = unit["unitId"].as_str().map(|id| id.to_string());
                if waiting_unit.is_some() {
                    break;
                }
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    let waiting_unit = waiting_unit.expect("first runner did not submit a waiting replica");

    let _runner_b = spawn_runner(runner_b.path(), port_b, "pair-b", "1");
    assert!(wait_http(
        &format!("http://127.0.0.1:{port_b}/api/status"),
        Duration::from_secs(20)
    ));

    let start = Instant::now();
    let mut verified = None;
    while start.elapsed() < Duration::from_secs(30) {
        if let Ok(stats) = client
            .get(format!("{coord_url}/api/boinc/stats"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            if stats["verified_work_units"].as_u64().unwrap_or(0) >= 1 {
                verified = Some(stats);
                break;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    let stats = verified.unwrap_or_else(|| {
        panic!(
            "second runner did not pair onto the waiting replica {waiting_unit}\n{}",
            fs::read_to_string(runner_b.path().join("runner.log")).unwrap_or_default()
        )
    });
    let record = &stats["recent_verified"][0];
    assert_eq!(record["work_unit_id"], waiting_unit, "{record}");
    let devices: Vec<_> = record["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row.get("device_id").and_then(|v| v.as_str()))
        .collect();
    assert!(devices.contains(&"pair-a"), "{record}");
    assert!(devices.contains(&"pair-b"), "{record}");
}

#[test]
fn lease_survives_dataset_download_longer_than_ttl() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner = common::temp_data();
    let coord_port = free_port();
    let port = free_port();
    let file_port = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let fixture = repo.join("runner/fixtures/epilepsy/chb01_03.edf");
    let payload = fs::read(&fixture).unwrap();
    let listener = TcpListener::bind(format!("127.0.0.1:{file_port}")).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(header.as_bytes());
            for chunk in payload.chunks(256) {
                if stream.write_all(chunk).is_err() {
                    break;
                }
                let _ = stream.flush();
                thread::sleep(Duration::from_millis(700));
            }
        }
    });

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .env("PBD_LEASE_TTL_SEC", "6")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(wait_http(
        &format!("{coord_url}/health"),
        Duration::from_secs(20)
    ));

    let db = coord_dir.path().join("coordinator.sqlite");
    let patch = format!(
        "import json, sqlite3\n\
         con = sqlite3.connect(r'{db}')\n\
         rows = con.execute(\"SELECT work_unit_id, payload_json FROM work_units WHERE cause_id='epilepsy'\").fetchall()\n\
         for uid, payload in rows:\n\
         \tp = json.loads(payload)\n\
         \tsl = p.get('slice') or {{}}\n\
         \tsl['url'] = 'http://127.0.0.1:{file_port}/slow.edf'\n\
         \tsl['file'] = 'chb01/chb01_99.edf'\n\
         \tsl['id'] = 'chb01/chb01_99.edf'\n\
         \tp['slice'] = sl\n\
         \tcon.execute('UPDATE work_units SET payload_json=? WHERE work_unit_id=?', (json.dumps(p), uid))\n\
         con.commit()\n",
        db = db.display(),
        file_port = file_port
    );
    let patched = Command::new(python_bin())
        .args(["-c", &patch])
        .status()
        .unwrap();
    assert!(patched.success(), "failed to point epilepsy slices at the local slow file");

    let summary_dir = runner.path().join("datasets").join("epilepsy");
    fs::create_dir_all(&summary_dir).unwrap();
    fs::copy(
        repo.join("runner/fixtures/epilepsy/chb01-summary.txt"),
        summary_dir.join("chbmit__chb01-summary.txt"),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let mut cmd = Command::new(bin);
    cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", runner.path())
        .env("PBD_BOINC_SERVER_URL", &coord_url)
        .env("PBD_DEVICE_ID", "slow-download-device")
        .env("PBD_CONTRIBUTOR_ID", "contrib-slow")
        .env_remove("PBD_OFFLINE")
        .env("PBD_RESEARCH_CAUSE", "epilepsy")
        .env("PBD_COMPUTE_LANE", "cpu")
        .env("PBD_CONTINUOUS", "0")
        .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
    let _runner = spawn_logged(cmd, &runner.path().join("runner.log"));
    assert!(
        wait_http(
            &format!("http://127.0.0.1:{port}/api/status"),
            Duration::from_secs(30)
        ),
        "slow download runner did not start: {}",
        fs::read_to_string(runner.path().join("runner.log")).unwrap_or_default()
    );

    let client = reqwest::blocking::Client::new();
    let start = Instant::now();
    let mut saw_active_download = false;
    let mut lease_lost_while_active = false;
    let mut finished = false;
    while start.elapsed() < Duration::from_secs(40) {
        let health: Value = client
            .get(format!("{coord_url}/health"))
            .send()
            .unwrap()
            .json()
            .unwrap();
        let status: Value = client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .unwrap()
            .json()
            .unwrap();
        let active = status["active"]["unitId"].as_str().unwrap_or("");
        let leases = health["live_leases"].as_u64().unwrap_or(0);
        let unit = client
            .get(format!("{coord_url}/api/boinc/unit/epilepsy-t1-0000"))
            .send()
            .and_then(|r| r.json::<Value>())
            .unwrap_or(Value::Null);
        let replicas = unit["replicas"].as_array().cloned().unwrap_or_default();
        if replicas.iter().any(|row| {
            row["device_id"] == "slow-download-device" && row["status"] == "submitted"
        }) {
            finished = true;
            break;
        }
        let still_leased = replicas.iter().any(|row| {
            row["device_id"] == "slow-download-device" && row["status"] == "leased"
        });
        if !active.is_empty() && start.elapsed() > Duration::from_secs(8) {
            saw_active_download = true;
            if leases == 0 && !still_leased {
                lease_lost_while_active = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(400));
    }
    assert!(
        saw_active_download,
        "download did not stay active past the lease TTL: {}",
        fs::read_to_string(runner.path().join("runner.log")).unwrap_or_default()
    );
    assert!(
        !lease_lost_while_active,
        "coordinator lease expired while the runner was still downloading: {}",
        client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .ok()
            .and_then(|r| r.text().ok())
            .unwrap_or_default()
    );
    assert!(
        finished,
        "runner did not submit after the slow download: {}",
        client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .ok()
            .and_then(|r| r.text().ok())
            .unwrap_or_default()
    );
}

#[test]
fn timed_out_download_releases_the_lease_and_heartbeats_continue() {
    let _guard = e2e_guard();
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let runner = common::temp_data();
    let coord_port = free_port();
    let port = free_port();
    let file_port = free_port();
    let coord_url = format!("http://127.0.0.1:{coord_port}");

    let fixture = repo.join("runner/fixtures/epilepsy/chb01_03.edf");
    let payload = fs::read(&fixture).unwrap();
    let listener = TcpListener::bind(format!("127.0.0.1:{file_port}")).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            let _ = stream.write_all(header.as_bytes());
            for chunk in payload.chunks(128) {
                if stream.write_all(chunk).is_err() {
                    break;
                }
                let _ = stream.flush();
                thread::sleep(Duration::from_millis(250));
            }
        }
    });

    let mut coord_cmd = Command::new(python_bin());
    coord_cmd
        .current_dir(&boinc_pilot)
        .env("PYTHONPATH", &boinc_pilot)
        .env("PBD_DATA_DIR", coord_dir.path())
        .env("PORT", coord_port.to_string())
        .env("PBD_BIND", "127.0.0.1")
        .env("PBD_OFFLINE", "1")
        .env("PBD_LEASE_TTL_SEC", "30")
        .args(["-m", "coordinator"]);
    let _coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(wait_http(
        &format!("{coord_url}/health"),
        Duration::from_secs(20)
    ));

    let db = coord_dir.path().join("coordinator.sqlite");
    let patch = format!(
        "import json, sqlite3\n\
         con = sqlite3.connect(r'{db}')\n\
         rows = con.execute(\"SELECT work_unit_id, payload_json FROM work_units WHERE cause_id='epilepsy'\").fetchall()\n\
         for uid, payload in rows:\n\
         \tp = json.loads(payload)\n\
         \tsl = p.get('slice') or {{}}\n\
         \tsl['url'] = 'http://127.0.0.1:{file_port}/slow.edf'\n\
         \tsl['file'] = 'chb01/chb01_99.edf'\n\
         \tsl['id'] = 'chb01/chb01_99.edf'\n\
         \tp['slice'] = sl\n\
         \tcon.execute('UPDATE work_units SET payload_json=? WHERE work_unit_id=?', (json.dumps(p), uid))\n\
         con.commit()\n",
        db = db.display(),
        file_port = file_port
    );
    assert!(Command::new(python_bin())
        .args(["-c", &patch])
        .status()
        .unwrap()
        .success());

    let summary_dir = runner.path().join("datasets").join("epilepsy");
    fs::create_dir_all(&summary_dir).unwrap();
    fs::copy(
        repo.join("runner/fixtures/epilepsy/chb01-summary.txt"),
        summary_dir.join("chbmit__chb01-summary.txt"),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let mut cmd = Command::new(bin);
    cmd.args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", runner.path())
        .env("PBD_BOINC_SERVER_URL", &coord_url)
        .env("PBD_DEVICE_ID", "timeout-device")
        .env("PBD_CONTRIBUTOR_ID", "contrib-timeout")
        .env_remove("PBD_OFFLINE")
        .env("PBD_RESEARCH_CAUSE", "epilepsy")
        .env("PBD_COMPUTE_LANE", "cpu")
        .env("PBD_CONTINUOUS", "1")
        .env("PBD_UNIT_TIMEOUT_SEC", "4")
        .env("PBD_DASHBOARD_DIR", repo.join("runner-rs").join("public"));
    let _runner = spawn_logged(cmd, &runner.path().join("runner.log"));
    assert!(wait_http(
        &format!("http://127.0.0.1:{port}/api/status"),
        Duration::from_secs(30)
    ));

    let client = reqwest::blocking::Client::new();
    let start = Instant::now();
    let mut timed_out = false;
    let mut status = Value::Null;
    while start.elapsed() < Duration::from_secs(25) {
        if let Ok(body) = client
            .get(format!("http://127.0.0.1:{port}/api/status"))
            .send()
            .and_then(|r| r.json::<Value>())
        {
            status = body;
            let logs = status["coordinatorLogs"].as_array().cloned().unwrap_or_default();
            timed_out = logs.iter().any(|row| {
                row["line"]
                    .as_str()
                    .unwrap_or("")
                    .contains("timed out; released the lease")
            });
            if timed_out {
                break;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    assert!(timed_out, "runner did not abandon the timed-out unit: {status}");

    let seen_before: f64 = {
        let output = Command::new(python_bin())
            .args([
                "-c",
                &format!(
                    "import sqlite3; con=sqlite3.connect(r'{}'); print(con.execute(\"SELECT last_seen FROM volunteers WHERE device_id='timeout-device'\").fetchone()[0])",
                    db.display()
                ),
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().parse().unwrap()
    };
    thread::sleep(Duration::from_secs(16));
    let seen_after: f64 = {
        let output = Command::new(python_bin())
            .args([
                "-c",
                &format!(
                    "import sqlite3; con=sqlite3.connect(r'{}'); print(con.execute(\"SELECT last_seen FROM volunteers WHERE device_id='timeout-device'\").fetchone()[0])",
                    db.display()
                ),
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().parse().unwrap()
    };
    assert!(
        seen_after > seen_before,
        "heartbeat did not advance last_seen while the runner kept working: {seen_before} -> {seen_after}"
    );

    let unit: Value = client
        .get(format!("{coord_url}/api/boinc/unit/epilepsy-t1-0000"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    let still_held = unit["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["device_id"] == "timeout-device" && row["status"] == "leased");
    assert!(
        !still_held,
        "timed-out unit stayed leased by the runner: {unit}"
    );
}

#[allow(dead_code)]
fn _read_lines(path: &PathBuf) -> String {
    fs::File::open(path)
        .ok()
        .map(|file| {
            BufReader::new(file)
                .lines()
                .map(|l| l.unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}
