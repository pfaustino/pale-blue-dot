mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::power::{self, MockSignals, DEFAULT_IDLE_RESUME_SECS};
use serde_json::Value;
use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn progress_guard() -> std::sync::MutexGuard<'static, ()> {
    pale_blue_dot_rs::progress::lock_for_tests()
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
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

fn spawn_logged(mut cmd: Command, log_path: &Path) -> ChildGuard {
    let log = fs::File::create(log_path).unwrap();
    let err = log.try_clone().unwrap();
    cmd.stdout(Stdio::from(log)).stderr(Stdio::from(err));
    ChildGuard(cmd.spawn().expect("spawn process"))
}

fn start_local_coordinator() -> (tempfile::TempDir, ChildGuard, String) {
    let repo = common::repo_root();
    let boinc_pilot = repo.join("boinc-pilot");
    let coord_dir = common::temp_data();
    let coord_port = free_port();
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
    let coord = spawn_logged(coord_cmd, &coord_dir.path().join("coordinator.log"));
    assert!(
        wait_http(&format!("{coord_url}/health"), Duration::from_secs(30)),
        "coordinator did not start: {}",
        fs::read_to_string(coord_dir.path().join("coordinator.log")).unwrap_or_default()
    );
    (coord_dir, coord, coord_url)
}

fn coordinator_stats(url: &str) -> Value {
    reqwest::blocking::Client::new()
        .get(format!("{url}/api/boinc/stats"))
        .send()
        .unwrap()
        .json()
        .unwrap()
}

fn assert_dashboard_populated(status: &Value) {
    assert_eq!(status["coordinatorConnected"], true, "{status}");
    assert_eq!(status["deviceId"], "held-device", "{status}");
    assert_eq!(status["coordinatorCatalog"], true, "{status}");
    assert_eq!(status["boincWaiting"], false, "{status}");
    let causes = status["researchCauses"].as_array().expect("researchCauses");
    assert!(
        causes.len() >= 7,
        "cause list should stay populated while held: {status}"
    );
    assert!(
        causes
            .iter()
            .any(|cause| cause["id"] == "neglected-diseases"),
        "cause list should include neglected-diseases: {status}"
    );
    let catalogs = status["catalogs"].as_array().expect("catalogs");
    assert!(
        !catalogs.is_empty(),
        "catalogs should stay populated: {status}"
    );
    let progress = status["catalogProgress"].as_str().unwrap_or("");
    assert_ne!(progress, "0 of 0 verified", "{status}");
    assert!(
        status["units"].as_array().unwrap().is_empty(),
        "held start must not lease work: {status}"
    );
}

#[test]
fn start_while_activity_hold_still_registers_and_loads_causes() {
    let _g = guard();
    let _progress = progress_guard();
    let (_coord_dir, _coord, coord_url) = start_local_coordinator();
    let dir = common::temp_data();
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var(
        "PBD_FIXTURE_DIR",
        common::repo_root().join("runner").join("fixtures"),
    );
    std::env::set_var("PBD_BOINC_SERVER_URL", &coord_url);
    std::env::set_var("PBD_DEVICE_ID", "held-device");
    std::env::set_var("PBD_CONTRIBUTOR_ID", "contrib-held-device");
    std::env::set_var("PBD_RESEARCH_CAUSE", "epilepsy");
    std::env::set_var("PBD_COMPUTE_LANE", "cpu");

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator
        .set_power_settings(&serde_json::json!({
            "pauseWhileInUse": true,
            "runOnBattery": true,
            "idleResumeSeconds": DEFAULT_IDLE_RESUME_SECS
        }))
        .unwrap();
    let signals = MockSignals::new(1_000, false);
    power::set_signals_for_tests(std::sync::Arc::new(signals.clone()));

    let start = Instant::now();
    let mut status = coordinator.status();
    while start.elapsed() < Duration::from_secs(25) {
        coordinator.tick().unwrap();
        status = coordinator.status();
        if status["coordinatorConnected"] == true
            && status["researchCauses"]
                .as_array()
                .map(|c| c.len())
                .unwrap_or(0)
                >= 7
        {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    std::env::remove_var("PBD_BOINC_SERVER_URL");

    assert_eq!(status["power"]["hold"], "user_active", "{status}");
    assert_eq!(status["power"]["activityOverride"], "auto", "{status}");
    assert_eq!(status["paused"], false, "{status}");
    assert_eq!(
        status["coordinatorStatus"], "Paused while you're using your computer",
        "{status}"
    );
    assert_dashboard_populated(&status);

    let stats = coordinator_stats(&coord_url);
    assert_eq!(stats["live_leases"], 0, "{stats}");
    assert!(
        stats["registered_volunteers"].as_u64().unwrap_or(0) >= 1
            || stats["active_volunteers"].as_u64().unwrap_or(0) >= 1,
        "coordinator should see the held device as registered: {stats}"
    );

    signals.set_idle_ms(DEFAULT_IDLE_RESUME_SECS * 1000 + 1);
    coordinator.tick().unwrap();
    let resumed = coordinator.status();
    assert_eq!(resumed["power"]["hold"], "none", "{resumed}");
    assert_eq!(resumed["researchCause"], "epilepsy", "{resumed}");
}

#[test]
fn start_while_stopped_lending_still_registers_and_loads_causes() {
    let _g = guard();
    let _progress = progress_guard();
    let (_coord_dir, _coord, coord_url) = start_local_coordinator();
    let dir = common::temp_data();
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var(
        "PBD_FIXTURE_DIR",
        common::repo_root().join("runner").join("fixtures"),
    );
    std::env::set_var("PBD_BOINC_SERVER_URL", &coord_url);
    std::env::set_var("PBD_DEVICE_ID", "held-device");
    std::env::set_var("PBD_CONTRIBUTOR_ID", "contrib-held-device");
    std::env::set_var("PBD_RESEARCH_CAUSE", "lung-cancer");
    std::env::set_var("PBD_COMPUTE_LANE", "cpu");

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.pause();

    let start = Instant::now();
    let mut status = coordinator.status();
    while start.elapsed() < Duration::from_secs(25) {
        coordinator.tick().unwrap();
        status = coordinator.status();
        if status["coordinatorConnected"] == true
            && status["researchCauses"]
                .as_array()
                .map(|c| c.len())
                .unwrap_or(0)
                >= 7
        {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    std::env::remove_var("PBD_BOINC_SERVER_URL");

    assert_eq!(status["paused"], true, "{status}");
    assert_dashboard_populated(&status);
    let stats = coordinator_stats(&coord_url);
    assert_eq!(stats["live_leases"], 0, "{stats}");
}
