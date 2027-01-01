#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::dataset_cache::cache_dir;
use pale_blue_dot_rs::storage::{persisted_cache_dir, validate_destination, StorageController};
use std::fs;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_cache_file(data_dir: &std::path::Path, rel: &str, bytes: &[u8]) {
    let path = cache_dir(data_dir).join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn wait_until<F: Fn() -> bool>(timeout: Duration, check: F) {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if check() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for storage change");
}

#[test]
fn persisted_cache_dir_is_used_and_env_still_overrides() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let chosen = dir.path().join("chosen-cache");
    fs::create_dir_all(&chosen).unwrap();
    fs::write(
        dir.path().join("dataset-storage.json"),
        format!(
            "{{\"cacheDir\":{}}}",
            serde_json::to_string(&chosen.to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
    std::env::remove_var("PBD_DATASET_CACHE_DIR");
    assert_eq!(persisted_cache_dir(dir.path()).unwrap(), chosen);
    assert_eq!(cache_dir(dir.path()), chosen);

    let env_dir = dir.path().join("env-cache");
    std::env::set_var("PBD_DATASET_CACHE_DIR", &env_dir);
    assert_eq!(cache_dir(dir.path()), env_dir);
    std::env::remove_var("PBD_DATASET_CACHE_DIR");
}

#[test]
fn separate_data_dirs_keep_their_own_storage_setting() {
    let _lock = env_lock();
    let a = common::temp_data();
    let b = common::temp_data();
    let cache_a = a.path().join("cache-a");
    let cache_b = b.path().join("cache-b");
    fs::write(
        a.path().join("dataset-storage.json"),
        format!(
            "{{\"cacheDir\":{}}}",
            serde_json::to_string(&cache_a.to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
    fs::write(
        b.path().join("dataset-storage.json"),
        format!(
            "{{\"cacheDir\":{}}}",
            serde_json::to_string(&cache_b.to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
    std::env::remove_var("PBD_DATASET_CACHE_DIR");
    assert_eq!(cache_dir(a.path()), cache_a);
    assert_eq!(cache_dir(b.path()), cache_b);
}

#[test]
fn validate_rejects_relative_and_unwritable_looking_paths() {
    let dir = common::temp_data();
    let err = validate_destination(dir.path(), "relative-folder", true).unwrap_err();
    assert!(err.to_string().contains("full folder path"));
    let dest = dir.path().join("ok-cache");
    let ok = validate_destination(dir.path(), dest.to_str().unwrap(), false).unwrap();
    assert_eq!(ok["ok"], true);
}

#[test]
fn moving_the_cache_keeps_identity_ledger_and_research_cause() {
    let _lock = env_lock();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::remove_var("PBD_DATASET_CACHE_DIR");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    fs::write(
        dir.path().join("device-identity.json"),
        "{\"id\":\"keep-me\"}",
    )
    .unwrap();
    write_cache_file(dir.path(), "epilepsy/sample.edf", b"dataset-bytes");
    let dest = dir.path().join("moved-cache");
    let storage = StorageController::new(dir.path().to_path_buf(), coordinator.clone());
    storage.request_change(dest.to_str().unwrap(), "move");
    wait_until(Duration::from_secs(10), || {
        dest.join("epilepsy/sample.edf").is_file()
    });
    wait_until(Duration::from_secs(10), || {
        persisted_cache_dir(dir.path()).as_deref() == Some(dest.as_path())
    });
    wait_until(Duration::from_secs(10), || {
        !dir.path().join("datasets").exists()
    });
    assert_eq!(
        fs::read(dest.join("epilepsy/sample.edf")).unwrap(),
        b"dataset-bytes"
    );
    assert!(!dir.path().join("datasets").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("device-identity.json")).unwrap(),
        "{\"id\":\"keep-me\"}"
    );
    assert!(dir.path().join("ledger.jsonl").is_file());
    assert_eq!(coordinator.status()["researchCause"], "epilepsy");
    assert_eq!(cache_dir(dir.path()), dest);
}

#[test]
fn interrupted_move_resumes_and_keeps_the_old_copy_until_verified() {
    let _lock = env_lock();
    let dir = common::temp_data();
    std::env::remove_var("PBD_DATASET_CACHE_DIR");
    write_cache_file(dir.path(), "epilepsy/a.bin", b"aaaa");
    write_cache_file(dir.path(), "epilepsy/b.bin", b"bbbb");
    let dest = dir.path().join("resume-cache");
    fs::create_dir_all(dest.join("epilepsy")).unwrap();
    fs::write(dest.join("epilepsy/a.bin"), b"aaaa").unwrap();
    let state = serde_json::json!({
        "source": dir.path().join("datasets"),
        "dest": dest,
        "mode": "move",
        "phase": "copying",
        "copiedBytes": 4,
        "totalBytes": 8,
        "copiedFiles": 1,
        "totalFiles": 2
    });
    fs::write(
        dir.path().join("dataset-storage-move.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();
    assert!(dir.path().join("datasets/epilepsy/b.bin").is_file());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let _storage = StorageController::new(dir.path().to_path_buf(), coordinator);
    wait_until(Duration::from_secs(10), || {
        dest.join("epilepsy/b.bin").is_file()
    });
    wait_until(Duration::from_secs(10), || {
        !dir.path().join("datasets").exists()
    });
    assert_eq!(fs::read(dest.join("epilepsy/a.bin")).unwrap(), b"aaaa");
    assert_eq!(fs::read(dest.join("epilepsy/b.bin")).unwrap(), b"bbbb");
}

#[test]
fn start_fresh_leaves_the_old_downloads_in_place() {
    let _lock = env_lock();
    let dir = common::temp_data();
    std::env::remove_var("PBD_DATASET_CACHE_DIR");
    write_cache_file(dir.path(), "epilepsy/old.bin", b"old");
    let dest = dir.path().join("fresh-cache");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let storage = StorageController::new(dir.path().to_path_buf(), coordinator);
    storage.request_change(dest.to_str().unwrap(), "fresh");
    wait_until(Duration::from_secs(10), || {
        persisted_cache_dir(dir.path()).as_deref() == Some(dest.as_path())
    });
    assert!(dir.path().join("datasets/epilepsy/old.bin").is_file());
    assert!(dest.is_dir());
    assert_eq!(cache_dir(dir.path()), dest);
}

#[test]
fn storage_hold_pauses_new_leases_without_changing_cause() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("parkinsons").unwrap();
    coordinator.set_storage_hold(true);
    coordinator.tick().unwrap();
    assert!(coordinator.storage_hold());
    assert_eq!(coordinator.status()["researchCause"], "parkinsons");
    coordinator.set_storage_hold(false);
}
