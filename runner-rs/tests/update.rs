mod common;

use pale_blue_dot_rs::canonical::sha256_hex;
use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::update::{
    append_updater_log, apply_block_reason, apply_update, auto_update_allowed, backoff_delay,
    download_and_verify, download_verified_update, fetch_manifest, is_allowed_update_url,
    is_non_default_runner_cmd, is_retryable_update_error, parse_manifest, spawn_detached_command,
    spawn_detached_updater, update_available, updater_log_path, verify_sha256, wait_for_idle,
    windows_updater_creation_flags, LocalIdentity, UpdateController, UpdateManifest,
    WINDOWS_CREATE_BREAKAWAY_FROM_JOB, WINDOWS_CREATE_NEW_PROCESS_GROUP, WINDOWS_CREATE_NO_WINDOW,
    WINDOWS_DETACHED_PROCESS,
};
use serde_json::json;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn manifest_json(url: &str, bytes: &[u8], commit: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": 1,
        "version": "0.1.0",
        "commit": commit,
        "installer": "PaleBlueDot-Setup.exe",
        "url": url,
        "size": bytes.len(),
        "sha256": sha256_hex(bytes),
    }))
    .unwrap()
}

fn write_fake_installer(dir: &std::path::Path, marker: Option<&std::path::Path>) -> PathBuf {
    #[cfg(windows)]
    {
        let path = dir.join("fake-setup.cmd");
        let body = if let Some(marker) = marker {
            format!("@echo off\r\necho ran> \"{}\"\r\n", marker.display())
        } else {
            "@echo off\r\necho ran> \"%~dp0ran.txt\"\r\n".to_string()
        };
        fs::write(&path, body).unwrap();
        path
    }
    #[cfg(not(windows))]
    {
        let path = dir.join("fake-setup.sh");
        let body = if let Some(marker) = marker {
            format!("#!/bin/sh\necho ran > \"{}\"\n", marker.display())
        } else {
            "#!/bin/sh\necho ran > \"$(dirname \"$0\")/ran.txt\"\n".to_string()
        };
        fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&path, perms).unwrap();
        }
        path
    }
}

fn spawn_update_server(manifest: Vec<u8>, installer: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let req = String::from_utf8_lossy(&buf);
            let (ctype, body) = if req.contains("client-update.json") {
                ("application/json", manifest.clone())
            } else {
                ("application/octet-stream", installer.clone())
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

#[test]
fn version_and_sha_comparison_detects_updates_without_looping() {
    let local = LocalIdentity {
        version: "0.1.0".into(),
        commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        sha256: None,
    };
    let remote_same = UpdateManifest {
        schema: 1,
        version: "0.1.0".into(),
        commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        installer: "PaleBlueDot-Setup.exe".into(),
        url: "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/PaleBlueDot-Setup.exe".into(),
        size: 12,
        sha256: "11".repeat(32),
    };
    let mut remote_new = remote_same.clone();
    remote_new.commit = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into();
    remote_new.sha256 = "22".repeat(32);

    assert!(!update_available(&local, None, &remote_same));
    assert!(update_available(&local, None, &remote_new));
    assert!(!update_available(
        &local,
        Some(&remote_same.sha256),
        &remote_same
    ));
    assert!(update_available(
        &local,
        Some(&remote_same.sha256),
        &remote_new
    ));
    assert!(
        !update_available(&local, Some(&"33".repeat(32)), &remote_same),
        "matching installed commit must win over a stale applied SHA after a manual reinstall"
    );
}

#[test]
fn manual_reinstall_syncs_stale_update_state_when_identity_commit_matches() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    let install_dir = dir.path().join("install");
    fs::create_dir_all(&install_dir).unwrap();
    let installer = b"already-installed-setup".to_vec();
    let commit = "62b94159aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    fs::write(
        install_dir.join("client-identity.json"),
        serde_json::to_vec(&json!({
            "version": "0.1.0",
            "commit": commit,
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        dir.path().join("client-update-state.json"),
        serde_json::to_vec_pretty(&json!({
            "autoUpdate": true,
            "appliedSha256": "11".repeat(32),
            "appliedCommit": "34dee4c0bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        }))
        .unwrap(),
    )
    .unwrap();

    let base = spawn_update_server(Vec::new(), installer.clone());
    let manifest = manifest_json(&format!("{base}/PaleBlueDot-Setup.exe"), &installer, commit);
    let base = spawn_update_server(manifest, installer.clone());

    std::env::set_var("PBD_DATA_DIR", dir.path());
    std::env::set_var("PBD_INSTALL_DIR", &install_dir);
    std::env::set_var("PBD_INSTALLED", "1");
    std::env::remove_var("PBD_OFFLINE");
    std::env::remove_var("PBD_CLIENT_COMMIT");
    std::env::set_var(
        "PBD_UPDATE_MANIFEST_URL",
        format!("{base}/client-update.json"),
    );

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let updater = UpdateController::new(dir.path().to_path_buf(), coordinator);
    let status = updater.check();
    assert_eq!(status["phase"], "upToDate");
    assert_eq!(status["currentCommit"], commit);

    let state: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("client-update-state.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(state["appliedCommit"], commit);
    assert_eq!(state["appliedSha256"], sha256_hex(&installer));

    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_INSTALLED");
    std::env::remove_var("PBD_INSTALL_DIR");
    std::env::remove_var("PBD_UPDATE_MANIFEST_URL");
}

#[test]
fn sha256_verification_accepts_match_and_rejects_mismatch() {
    let bytes = b"PaleBlueDot-Setup-bytes";
    let digest = sha256_hex(bytes);
    verify_sha256(bytes, &digest).unwrap();
    let err = verify_sha256(bytes, &"00".repeat(32)).unwrap_err();
    assert!(err.to_string().contains("SHA-256 mismatch"));
}

#[test]
fn update_urls_must_be_https_github_or_local_mock() {
    assert!(is_allowed_update_url(
        "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/PaleBlueDot-Setup.exe"
    ));
    assert!(is_allowed_update_url(
        "https://objects.githubusercontent.com/github-production-release-asset/setup.exe"
    ));
    assert!(is_allowed_update_url(
        "http://127.0.0.1:9/client-update.json"
    ));
    assert!(is_allowed_update_url(
        "https://github.com/PFaustino/Pale-Blue-Dot/releases/download/pilot-latest/client-update.json"
    ));
    assert!(!is_allowed_update_url(
        "http://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/PaleBlueDot-Setup.exe"
    ));
    assert!(!is_allowed_update_url(
        "https://github.com/other/repo/releases/download/pilot-latest/PaleBlueDot-Setup.exe"
    ));
    assert!(!is_allowed_update_url(
        "https://github.com/pfaustino/pale-blue-dot/archive/refs/heads/main.zip"
    ));
    assert!(!is_allowed_update_url(
        "https://evil.example/PaleBlueDot-Setup.exe"
    ));
}

#[test]
fn github_com_urls_must_stay_under_this_repository_releases() {
    assert!(is_allowed_update_url(
        "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/PaleBlueDot-Setup.exe"
    ));
    assert!(!is_allowed_update_url(
        "https://github.com/other/repo/releases/download/pilot-latest/PaleBlueDot-Setup.exe"
    ));
}

#[test]
fn parse_manifest_rejects_bad_checksum_and_origin() {
    let good = manifest_json(
        "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/PaleBlueDot-Setup.exe",
        b"abc",
        "abc123",
    );
    parse_manifest(&good).unwrap();
    let bad_url = manifest_json("https://evil.example/setup.exe", b"abc", "abc123");
    assert!(parse_manifest(&bad_url).is_err());
}

#[test]
fn download_verifies_sha256_and_rejects_mismatch() {
    let installer = b"installer-bytes-v2".to_vec();
    let listener_base = spawn_update_server(b"{}".to_vec(), installer.clone());
    let url = format!("{listener_base}/PaleBlueDot-Setup.exe");
    let dir = common::temp_data();
    let good = UpdateManifest {
        schema: 1,
        version: "0.1.0".into(),
        commit: "bbbb".into(),
        installer: "PaleBlueDot-Setup.exe".into(),
        url: url.clone(),
        size: installer.len() as u64,
        sha256: sha256_hex(&installer),
    };
    let path = download_and_verify(&good, dir.path()).unwrap();
    assert_eq!(fs::read(path).unwrap(), installer);

    let mut bad = good.clone();
    bad.sha256 = "ff".repeat(32);
    let err = download_and_verify(&bad, dir.path()).unwrap_err();
    assert!(err.to_string().contains("SHA-256 mismatch"));
}

#[test]
fn fetch_manifest_from_local_mock_server() {
    let installer = b"setup".to_vec();
    let base = spawn_update_server(Vec::new(), installer.clone());
    let body = manifest_json(
        &format!("{base}/PaleBlueDot-Setup.exe"),
        &installer,
        "commit-1",
    );
    let base = spawn_update_server(body, installer);
    let manifest = fetch_manifest(&format!("{base}/client-update.json")).unwrap();
    assert_eq!(manifest.commit, "commit-1");
}

#[test]
fn wait_for_idle_blocks_until_active_unit_finishes() {
    let busy = Arc::new(AtomicBool::new(true));
    let flag = busy.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        flag.store(false, Ordering::SeqCst);
    });
    let started = Instant::now();
    wait_for_idle(
        || busy.load(Ordering::SeqCst),
        || false,
        Duration::from_secs(2),
    )
    .unwrap();
    assert!(started.elapsed() >= Duration::from_millis(100));
}

#[test]
fn wait_for_idle_times_out_and_honors_cancel() {
    let err = wait_for_idle(|| true, || false, Duration::from_millis(80)).unwrap_err();
    assert!(err.to_string().contains("timed out"));
    let err = wait_for_idle(|| true, || true, Duration::from_secs(1)).unwrap_err();
    assert!(err.to_string().contains("cancelled"));
}

#[test]
fn backoff_grows_and_caps_instead_of_tight_looping() {
    assert_eq!(backoff_delay(1), Duration::from_secs(60));
    assert_eq!(backoff_delay(2), Duration::from_secs(120));
    assert_eq!(backoff_delay(3), Duration::from_secs(240));
    assert_eq!(backoff_delay(20), Duration::from_secs(3600));
}

#[test]
fn offline_and_non_installed_guards_block_auto_update() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    std::env::remove_var("PBD_INSTALLED");
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_NO_AUTO_UPDATE");
    assert!(!auto_update_allowed());
    assert!(apply_block_reason()
        .unwrap()
        .contains("installed Pale Blue Dot app"));

    std::env::set_var("PBD_INSTALLED", "1");
    std::env::set_var("PBD_OFFLINE", "1");
    assert!(!auto_update_allowed());
    assert!(apply_block_reason().unwrap().to_ascii_lowercase().contains("offline"));

    std::env::set_var("PBD_OFFLINE", "0");
    std::env::set_var("PBD_NO_AUTO_UPDATE", "1");
    assert!(!auto_update_allowed());

    std::env::remove_var("PBD_INSTALLED");
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_NO_AUTO_UPDATE");
}

#[test]
fn controller_reports_offline_and_resumes_after_failed_apply() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_DATA_DIR", dir.path());
    std::env::remove_var("PBD_INSTALLED");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let updater = UpdateController::new(dir.path().to_path_buf(), coordinator.clone());
    let status = updater.check();
    assert_eq!(status["phase"], "offline");
    let applied = updater.request_apply();
    assert_eq!(applied["phase"], "notInstalled");
    assert!(!coordinator.update_hold());
    std::env::set_var("PBD_OFFLINE", "1");
}

#[test]
fn apply_waits_for_active_unit_before_dry_run_install() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    let installer = b"new-setup".to_vec();
    let base = spawn_update_server(Vec::new(), installer.clone());
    let manifest = manifest_json(
        &format!("{base}/PaleBlueDot-Setup.exe"),
        &installer,
        "new-commit",
    );
    let base = spawn_update_server(manifest, installer);

    std::env::set_var("PBD_DATA_DIR", dir.path());
    std::env::set_var("PBD_INSTALLED", "1");
    std::env::remove_var("PBD_OFFLINE");
    std::env::set_var("PBD_UPDATE_DRY_RUN", "1");
    std::env::set_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS", "1");
    std::env::set_var(
        "PBD_UPDATE_MANIFEST_URL",
        format!("{base}/client-update.json"),
    );
    std::env::set_var("PBD_CLIENT_COMMIT", "old-commit");
    std::env::set_var("PBD_UPDATE_WAIT_SECS", "5");

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.debug_set_active_unit(true);
    let updater = UpdateController::new(dir.path().to_path_buf(), coordinator.clone());
    let checked = updater.check();
    assert_eq!(checked["phase"], "available");

    updater.request_apply();
    let mut saw_wait = false;
    for _ in 0..40 {
        let status = updater.status();
        if status["phase"] == "waitingForUnit" {
            saw_wait = true;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(saw_wait, "updater should wait while a unit is active");
    assert!(coordinator.update_hold());
    coordinator.debug_set_active_unit(false);

    let mut phase = String::new();
    for _ in 0..50 {
        let status = updater.status();
        phase = status["phase"].as_str().unwrap_or("").to_string();
        if phase == "installing" || phase == "error" {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        phase, "installing",
        "dry-run apply should finish after the hold lifts"
    );

    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_INSTALLED");
    std::env::remove_var("PBD_UPDATE_DRY_RUN");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS");
    std::env::remove_var("PBD_UPDATE_MANIFEST_URL");
    std::env::remove_var("PBD_CLIENT_COMMIT");
    std::env::remove_var("PBD_UPDATE_WAIT_SECS");
}

#[test]
fn checksum_mismatch_records_error_and_releases_update_hold() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    let installer = b"tampered-setup".to_vec();
    let base = spawn_update_server(Vec::new(), installer.clone());
    let mut manifest: serde_json::Value = serde_json::from_slice(&manifest_json(
        &format!("{base}/PaleBlueDot-Setup.exe"),
        &installer,
        "new-commit",
    ))
    .unwrap();
    manifest["sha256"] = json!("ab".repeat(32));
    let base = spawn_update_server(serde_json::to_vec(&manifest).unwrap(), installer);

    std::env::set_var("PBD_DATA_DIR", dir.path());
    std::env::set_var("PBD_INSTALLED", "1");
    std::env::remove_var("PBD_OFFLINE");
    std::env::set_var("PBD_UPDATE_DRY_RUN", "1");
    std::env::set_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS", "1");
    std::env::set_var(
        "PBD_UPDATE_MANIFEST_URL",
        format!("{base}/client-update.json"),
    );
    std::env::set_var("PBD_CLIENT_COMMIT", "old-commit");

    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let updater = UpdateController::new(dir.path().to_path_buf(), coordinator.clone());
    updater.request_apply();
    let mut phase = String::new();
    for _ in 0..50 {
        phase = updater.status()["phase"].as_str().unwrap_or("").to_string();
        if phase == "error" {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let status = updater.status();
    assert_eq!(phase, "error");
    assert!(status["error"]
        .as_str()
        .unwrap_or("")
        .contains("SHA-256 mismatch"));
    assert!(status["consecutiveFailures"].as_u64().unwrap_or(0) >= 1);
    assert!(!coordinator.update_hold());

    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_INSTALLED");
    std::env::remove_var("PBD_UPDATE_DRY_RUN");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS");
    std::env::remove_var("PBD_UPDATE_MANIFEST_URL");
    std::env::remove_var("PBD_CLIENT_COMMIT");
}

#[test]
fn apply_update_rejects_checksum_mismatch_before_running_installer() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    let installer = write_fake_installer(dir.path(), None);
    let err = apply_update(
        &installer,
        &"00".repeat(32),
        "commit",
        dir.path(),
        &PathBuf::from("/nonexistent/PaleBlueDot.exe"),
        None,
        None,
    )
    .unwrap_err();
    assert!(err.to_string().contains("SHA-256 mismatch"));
    assert!(!dir.path().join("ran.txt").exists());
}

#[test]
fn apply_update_runs_verified_installer() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    std::env::set_var("PBD_DATA_DIR", dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let marker = dir.path().join("ran.txt");
    let installer = write_fake_installer(dir.path(), Some(&marker));
    let bytes = fs::read(&installer).unwrap();
    apply_update(
        &installer,
        &sha256_hex(&bytes),
        "commit-ok",
        dir.path(),
        &PathBuf::from("/nonexistent/PaleBlueDot.exe"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(marker).unwrap().trim(), "ran");
    let state: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("client-update-state.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(state["appliedCommit"], "commit-ok");
    let log = fs::read_to_string(updater_log_path(dir.path())).unwrap();
    assert!(log.contains("updater start"));
    assert!(log.contains("waiting for parent/desktop exit"));
    assert!(log.contains("invoking installer"));
    assert!(log.contains("installer exit code"));
    assert!(log.contains("relaunch attempt"));
    assert!(log.contains("updater finished successfully"));
}

#[test]
fn windows_updater_spawn_flags_detach_and_break_away_from_job() {
    let with_breakaway = windows_updater_creation_flags(true);
    let without_breakaway = windows_updater_creation_flags(false);
    assert_eq!(
        with_breakaway,
        WINDOWS_DETACHED_PROCESS
            | WINDOWS_CREATE_NEW_PROCESS_GROUP
            | WINDOWS_CREATE_NO_WINDOW
            | WINDOWS_CREATE_BREAKAWAY_FROM_JOB
    );
    assert_eq!(
        without_breakaway,
        WINDOWS_DETACHED_PROCESS | WINDOWS_CREATE_NEW_PROCESS_GROUP | WINDOWS_CREATE_NO_WINDOW
    );
    assert_eq!(
        with_breakaway & WINDOWS_CREATE_BREAKAWAY_FROM_JOB,
        WINDOWS_CREATE_BREAKAWAY_FROM_JOB
    );
    assert_eq!(without_breakaway & WINDOWS_CREATE_BREAKAWAY_FROM_JOB, 0);
}

#[test]
fn updater_log_rotates_when_it_exceeds_the_size_bound() {
    let dir = common::temp_data();
    let path = updater_log_path(dir.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, vec![b'x'; 256 * 1024]).unwrap();
    append_updater_log(dir.path(), "rotated line");
    let rotated = dir.path().join("updates").join("updater.log.1");
    assert!(rotated.is_file());
    let current = fs::read_to_string(&path).unwrap();
    assert!(current.contains("rotated line"));
    assert!(current.len() < 1024);
}

#[test]
fn desktop_update_handoff_waits_and_does_not_kill_the_updater_tree() {
    let source = fs::read_to_string(
        common::repo_root()
            .join("runner")
            .join("installer")
            .join("windows")
            .join("desktop-host")
            .join("MainForm.cs"),
    )
    .unwrap();
    assert!(source.contains("QuitForUpdate"));
    assert!(source.contains("StopRunnerForUpdate"));
    assert!(source.contains("BeginInvoke(QuitForUpdate)"));
    assert!(source.contains("WaitForRunnerExit"));
    assert!(source.contains("runner.Kill(entireProcessTree: false)"));
    assert!(source.contains("pale-blue-dot-updater"));
    let handoff = source
        .split("private void StopRunnerForUpdate()")
        .nth(1)
        .unwrap()
        .split("private void WaitForRunnerExit")
        .next()
        .unwrap();
    assert!(handoff.contains("WaitForRunnerExit"));
    assert!(handoff.contains("entireProcessTree: false"));
    assert!(!handoff.contains("entireProcessTree: true"));
}

#[test]
fn detached_spawn_starts_a_child_outside_the_parent_session() {
    let dir = common::temp_data();
    let marker = dir.path().join("detached.txt");
    let mut cmd = detached_stub_command(dir.path(), &marker);
    let mut child = spawn_detached_command(&mut cmd).unwrap();
    let pid = child.id();
    assert!(pid > 0);
    #[cfg(unix)]
    {
        let pgid = unix_pgid(pid);
        assert_eq!(
            pgid, pid,
            "detached updater child should lead its own process group"
        );
        assert_ne!(pgid, unix_pgid(std::process::id()));
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if marker.is_file() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.wait();
    assert_eq!(fs::read_to_string(&marker).unwrap().trim(), "detached");
}

#[test]
fn spawn_detached_updater_logs_pids_and_runs_the_helper() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let dir = common::temp_data();
    let updates = dir.path().join("updates");
    fs::create_dir_all(&updates).unwrap();
    let marker = dir.path().join("helper-ran.txt");
    let installer = write_fake_installer(&updates, Some(&marker));
    let bytes = fs::read(&installer).unwrap();
    let manifest = UpdateManifest {
        schema: 1,
        version: "0.1.0".into(),
        commit: "helper-commit".into(),
        installer: "PaleBlueDot-Setup.exe".into(),
        url: "http://127.0.0.1:9/PaleBlueDot-Setup.exe".into(),
        size: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
    };
    std::env::set_var("PBD_DATA_DIR", dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_INSTALL_DIR", dir.path());
    std::env::set_var("PBD_RUNNER_EXE", env!("CARGO_BIN_EXE_pale-blue-dot-rs"));
    spawn_detached_updater(&installer, &manifest, dir.path()).unwrap();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        if marker.is_file() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let log = fs::read_to_string(updater_log_path(dir.path())).unwrap_or_default();
    assert!(
        marker.is_file(),
        "helper should run the installer after waiting for the parent; log:\n{log}"
    );
    assert_eq!(fs::read_to_string(&marker).unwrap().trim(), "ran");
    assert!(log.contains("spawn updater"));
    assert!(log.contains("spawned updater pid="));
    assert!(log.contains(&format!("runner_pid={}", std::process::id())));
    assert!(log.contains("updater start"));
    std::env::remove_var("PBD_INSTALL_DIR");
    std::env::remove_var("PBD_RUNNER_EXE");
}

fn detached_stub_command(dir: &std::path::Path, marker: &std::path::Path) -> Command {
    #[cfg(windows)]
    {
        let stub = dir.join("detached-stub.cmd");
        fs::write(
            &stub,
            format!("@echo off\r\necho detached> \"{}\"\r\n", marker.display()),
        )
        .unwrap();
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(stub);
        cmd.stdin(Stdio::null());
        cmd
    }
    #[cfg(not(windows))]
    {
        let stub = dir.join("detached-stub.sh");
        fs::write(
            &stub,
            format!("#!/bin/sh\necho detached > \"{}\"\n", marker.display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&stub).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&stub, perms).unwrap();
        }
        let mut cmd = Command::new(&stub);
        cmd.stdin(Stdio::null());
        cmd
    }
}

#[cfg(unix)]
fn unix_pgid(pid: u32) -> u32 {
    extern "C" {
        fn getpgid(pid: i32) -> i32;
    }
    let pgid = unsafe { getpgid(pid as i32) };
    assert!(pgid > 0, "getpgid failed for {pid}");
    pgid as u32
}

fn spawn_scripted_update_server(
    installer: Vec<u8>,
    commit: &str,
    installer_failures: usize,
    failure_status: u16,
    mismatch_bytes: Option<Vec<u8>>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let manifest = manifest_json(&format!("{base}/PaleBlueDot-Setup.exe"), &installer, commit);
    let remaining = Arc::new(std::sync::atomic::AtomicUsize::new(installer_failures));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let req = String::from_utf8_lossy(&buf);
            if req.contains("client-update.json") {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    manifest.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&manifest);
                continue;
            }
            let left = remaining.load(Ordering::SeqCst);
            if left > 0 {
                remaining.store(left - 1, Ordering::SeqCst);
                if let Some(bytes) = mismatch_bytes.as_ref() {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bytes.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(bytes);
                } else {
                    let body = b"missing";
                    let header = format!(
                        "HTTP/1.1 {failure_status} Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                }
                continue;
            }
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                installer.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&installer);
        }
    });
    base
}

#[test]
fn retryable_update_errors_include_missing_assets_and_hash_mismatch() {
    assert!(is_retryable_update_error("HTTP 404 Not Found for http://127.0.0.1/PaleBlueDot-Setup.exe"));
    assert!(is_retryable_update_error("SHA-256 mismatch: expected aa, got bb"));
    assert!(is_retryable_update_error("installer size mismatch: expected 4, got 3"));
    assert!(!is_retryable_update_error("update manifest url is not an allowed HTTPS GitHub release URL"));
}

#[test]
fn download_retries_a_temporary_404_then_verifies_the_installer() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let installer = b"installer-after-publish".to_vec();
    let base = spawn_scripted_update_server(installer.clone(), "retry-commit", 2, 404, None);
    let dir = common::temp_data();
    std::env::set_var("PBD_UPDATE_MANIFEST_URL", format!("{base}/client-update.json"));
    std::env::set_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS", "5");
    std::env::set_var("PBD_UPDATE_DOWNLOAD_RETRY_MS", "10");
    let (_manifest, path) = download_verified_update(dir.path(), || false).unwrap();
    assert_eq!(fs::read(path).unwrap(), installer);
    std::env::remove_var("PBD_UPDATE_MANIFEST_URL");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_RETRY_MS");
}

#[test]
fn download_retries_a_temporary_hash_mismatch_and_never_keeps_a_bad_file() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let installer = b"good-installer-bytes".to_vec();
    let base = spawn_scripted_update_server(
        installer.clone(),
        "retry-commit",
        1,
        200,
        Some(b"stale-or-partial-setup".to_vec()),
    );
    let dir = common::temp_data();
    std::env::set_var("PBD_UPDATE_MANIFEST_URL", format!("{base}/client-update.json"));
    std::env::set_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS", "4");
    std::env::set_var("PBD_UPDATE_DOWNLOAD_RETRY_MS", "10");
    let (_manifest, path) = download_verified_update(dir.path(), || false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), installer);
    std::env::remove_var("PBD_UPDATE_MANIFEST_URL");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_RETRY_MS");
}

#[test]
fn download_gives_up_without_installing_when_the_hash_never_matches() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let installer = b"expected-installer".to_vec();
    let base = spawn_scripted_update_server(
        installer,
        "bad-commit",
        8,
        200,
        Some(b"never-matching-bytes".to_vec()),
    );
    let dir = common::temp_data();
    std::env::set_var("PBD_UPDATE_MANIFEST_URL", format!("{base}/client-update.json"));
    std::env::set_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS", "3");
    std::env::set_var("PBD_UPDATE_DOWNLOAD_RETRY_MS", "10");
    let err = download_verified_update(dir.path(), || false).unwrap_err();
    assert!(
        err.to_string().contains("SHA-256 mismatch") || err.to_string().contains("size mismatch"),
        "{err}"
    );
    assert!(!dir.path().join("updates").join("PaleBlueDot-Setup.exe").exists());
    std::env::remove_var("PBD_UPDATE_MANIFEST_URL");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_ATTEMPTS");
    std::env::remove_var("PBD_UPDATE_DOWNLOAD_RETRY_MS");
}

#[test]
fn non_default_runner_ports_are_left_for_their_own_scheduler() {
    assert!(!is_non_default_runner_cmd(
        "pale-blue-dot-rs.exe run --port 4180 --host 127.0.0.1"
    ));
    assert!(is_non_default_runner_cmd(
        "pale-blue-dot-rs.exe run --port 4181 --host 127.0.0.1"
    ));
    assert!(is_non_default_runner_cmd(
        "pale-blue-dot-rs.exe run --port=4181"
    ));
}

#[test]
fn silent_installer_relaunches_the_desktop_app_and_publish_is_atomic() {
    let iss = fs::read_to_string(
        common::repo_root()
            .join("runner")
            .join("installer")
            .join("windows")
            .join("pale-blue-dot.iss"),
    )
    .unwrap();
    assert!(iss.contains("Launch-PaleBlueDot.ps1"));
    assert!(iss.contains("PrivilegesRequired=lowest"));
    assert!(!iss.contains("skipifsilent"));
    let launch = fs::read_to_string(
        common::repo_root()
            .join("runner")
            .join("installer")
            .join("windows")
            .join("Launch-PaleBlueDot.ps1"),
    )
    .unwrap();
    assert!(launch.contains("schtasks.exe"));
    assert!(launch.contains("explorer.exe"));
    assert!(!launch.contains("Win32_Process"));
    assert!(launch.contains("GetProcessMitigationPolicy"));
    let program = fs::read_to_string(
        common::repo_root()
            .join("runner")
            .join("installer")
            .join("windows")
            .join("desktop-host")
            .join("Program.cs"),
    )
    .unwrap();
    assert!(program.contains("RelaunchCurrentProcessIfGuarded"));
    let host = fs::read_to_string(
        common::repo_root()
            .join("runner")
            .join("installer")
            .join("windows")
            .join("desktop-host")
            .join("Program.cs"),
    )
    .unwrap();
    assert!(host.contains("PaleBlueDotDesktopHost"));
    let workflow = fs::read_to_string(
        common::repo_root()
            .join(".github")
            .join("workflows")
            .join("build-windows-installer.yml"),
    )
    .unwrap();
    let commit_upload = workflow
        .find("gh release upload pilot-latest \"$COMMIT_EXE\" --clobber")
        .unwrap();
    let manifest_upload = workflow
        .rfind("gh release upload pilot-latest \"$UPDATE\" --clobber")
        .unwrap();
    assert!(commit_upload < manifest_upload);
    assert!(workflow.contains("PaleBlueDot-Setup-${GITHUB_SHA}.exe"));
    let update_src = fs::read_to_string(
        common::repo_root()
            .join("runner-rs")
            .join("src")
            .join("update.rs"),
    )
    .unwrap();
    assert!(update_src.contains("relaunch skipped; PaleBlueDot.exe is already running"));
    assert!(update_src.contains("relaunch spawned independently"));
    assert!(update_src.contains("leaving non-default runner"));
}
