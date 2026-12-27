mod common;

use pale_blue_dot_rs::canonical::hash_result;
use pale_blue_dot_rs::jobs::run_cpu_job;
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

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

    let status_a: Value = client
        .get(format!("http://127.0.0.1:{port_a}/api/status"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(status_a["coordinatorConnected"], true);
    assert_eq!(status_a["deviceId"], "device-a");
    assert!(status_a["coordinatorStatus"]
        .as_str()
        .unwrap()
        .contains("Connected"));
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
