use pale_blue_dot_rs::lock::{process_is_runner, LockError, RunnerLock};
use serde_json::json;
use std::fs;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn write_lock(dir: &std::path::Path, value: serde_json::Value) {
    fs::write(dir.join("runner.lock"), serde_json::to_string_pretty(&value).unwrap()).unwrap();
}

fn unused_pid() -> u32 {
    let mut pid = 900_000u32;
    while process_is_runner(pid) || pid_exists(pid) {
        pid += 1;
        if pid > 1_000_000 {
            break;
        }
    }
    pid
}

fn pid_exists(pid: u32) -> bool {
    #[cfg(unix)]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(windows)]
    {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}")])
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()))
            .unwrap_or(false)
    }
}

fn spawn_unrelated() -> std::process::Child {
    #[cfg(unix)]
    {
        Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }
    #[cfg(windows)]
    {
        Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }
}

#[test]
fn stale_lock_with_dead_pid_is_reclaimed() {
    let dir = TempDir::new().unwrap();
    write_lock(
        dir.path(),
        json!({"pid": unused_pid(), "port": 4180, "started_at": "2026-12-27T17:28:04.440452300+00:00"}),
    );
    let lock = RunnerLock::acquire(dir.path(), 4180).expect("dead pid lock should be reclaimed");
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("runner.lock")).unwrap()).unwrap();
    assert_eq!(saved["pid"], std::process::id());
    drop(lock);
}

#[test]
fn node_format_lock_with_dead_pid_is_reclaimed() {
    let dir = TempDir::new().unwrap();
    write_lock(
        dir.path(),
        json!({"pid": unused_pid(), "port": 4180, "startedAt": "2026-12-27T17:28:04.440Z"}),
    );
    let lock = RunnerLock::acquire(dir.path(), 4181).expect("Node-format stale lock should be reclaimed");
    drop(lock);
}

#[test]
fn lock_from_unrelated_reused_pid_is_reclaimed() {
    let dir = TempDir::new().unwrap();
    let mut child = spawn_unrelated();
    write_lock(
        dir.path(),
        json!({"pid": child.id(), "port": 4180, "startedAt": "2026-12-27T17:28:04.440Z"}),
    );
    assert!(!process_is_runner(child.id()));
    let lock = RunnerLock::acquire(dir.path(), 4180).expect("unrelated pid must not keep the lock");
    drop(lock);
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn live_runner_lock_is_respected() {
    let dir = TempDir::new().unwrap();
    let bin = env!("CARGO_BIN_EXE_pale-blue-dot-rs");
    let port = 19000 + (std::process::id() % 500) as u16;
    let mut child = Command::new(bin)
        .args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", dir.path())
        .env("PBD_OFFLINE", "1")
        .env(
            "PBD_FIXTURE_DIR",
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("runner")
                .join("fixtures"),
        )
        .env(
            "PBD_DASHBOARD_DIR",
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("public"),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let start = Instant::now();
    let mut ready = false;
    while start.elapsed() < Duration::from_secs(20) {
        if dir.path().join("runner.lock").is_file() && process_is_runner(child.id()) {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "runner did not take the lock");

    match RunnerLock::acquire(dir.path(), port) {
        Err(LockError::Locked { pid, .. }) => assert_eq!(pid, child.id()),
        Ok(_) => panic!("second runner must not steal a live lock"),
        Err(err) => panic!("unexpected lock error: {err}"),
    }

    let output = Command::new(bin)
        .args(["run", "--port", &port.to_string(), "--host", "127.0.0.1"])
        .env("PBD_DATA_DIR", dir.path())
        .env("PBD_OFFLINE", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("already running"),
        "second launch should refuse: {stdout}"
    );

    let _ = child.kill();
    let _ = child.wait();
}
