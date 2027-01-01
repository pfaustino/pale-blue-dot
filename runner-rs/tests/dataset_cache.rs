#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::dataset_cache::{
    self, cache_dir, cleanup_finished_causes, config, maintain, maintain_after_unit, parse_gb,
    pin_file, protect_units, release_process_pins,
};
use pale_blue_dot_rs::datasets::get_dataset;
use serde_json::json;
use std::fs;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct EnvGuard {
    keys: Vec<(&'static str, Option<String>)>,
}

impl EnvGuard {
    fn set(pairs: &[(&'static str, Option<&str>)]) -> Self {
        let mut keys = Vec::new();
        for (key, value) in pairs {
            keys.push((*key, std::env::var(key).ok()));
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        Self { keys }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.keys.drain(..) {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        release_process_pins();
    }
}

fn write_cached(data_dir: &std::path::Path, cause: &str, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = cache_dir(data_dir).join(cause);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn parse_cache_gb_accepts_plain_and_suffixed_values() {
    assert_eq!(parse_gb("20"), Some(20.0));
    assert_eq!(parse_gb("20GB"), Some(20.0));
    assert_eq!(parse_gb(" 5.5 gb "), Some(5.5));
    assert_eq!(parse_gb(""), None);
    assert_eq!(parse_gb("nope"), None);
    assert_eq!(parse_gb("-1"), None);
}

#[test]
fn default_cache_dir_stays_under_data_dir_and_env_overrides() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", None),
        ("PBD_DATASET_MIN_FREE_GB", None),
    ]);
    assert_eq!(cache_dir(dir.path()), dir.path().join("datasets"));
    let cfg = config(dir.path());
    assert_eq!(cfg.cap_bytes, 20 * 1024 * 1024 * 1024);
    assert_eq!(cfg.min_free_bytes, 5 * 1024 * 1024 * 1024);

    let shared = dir.path().join("shared-cache");
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", Some(shared.to_str().unwrap())),
        ("PBD_DATASET_CACHE_GB", Some("2")),
        ("PBD_DATASET_MIN_FREE_GB", Some("1")),
    ]);
    let cfg = config(dir.path());
    assert_eq!(cfg.dir, shared);
    assert_eq!(cfg.cap_bytes, 2 * 1024 * 1024 * 1024);
    assert_eq!(cfg.min_free_bytes, 1024 * 1024 * 1024);
}

#[test]
fn lru_eviction_drops_oldest_unused_files_until_under_cap() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("0.00001")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let old = write_cached(dir.path(), "epilepsy", "old.edf", &[1u8; 8000]);
    thread::sleep(Duration::from_millis(20));
    let mid = write_cached(dir.path(), "epilepsy", "mid.edf", &[2u8; 8000]);
    thread::sleep(Duration::from_millis(20));
    let newest = write_cached(dir.path(), "epilepsy", "new.edf", &[3u8; 8000]);
    let report = maintain(dir.path(), 0).unwrap();
    assert!(!report.removed.is_empty());
    assert!(!old.exists(), "oldest file should be evicted first");
    assert!(newest.exists() || mid.exists());
    let used: u64 = dataset_cache::status_json(dir.path())["usedBytes"].as_u64().unwrap();
    assert!(used <= config(dir.path()).cap_bytes);
}

#[test]
fn eviction_never_removes_pinned_or_queued_unit_files() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("0.000001")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let pinned = write_cached(dir.path(), "epilepsy", "keep-active.edf", &[9u8; 4000]);
    let queued = write_cached(
        dir.path(),
        "epilepsy",
        "chbmit__chb01__chb01_03.edf",
        &[8u8; 4000],
    );
    let unused = write_cached(dir.path(), "epilepsy", "unused.edf", &[7u8; 4000]);
    pin_file(&pinned);
    protect_units(
        dir.path(),
        &[json!({
            "status": "queued",
            "researchCause": "epilepsy",
            "slice": {"file": "chb01/chb01_03.edf", "id": "chb01_03.edf"}
        })],
    );
    maintain(dir.path(), 0).unwrap();
    assert!(pinned.exists(), "active pinned file must stay");
    assert!(queued.exists(), "queued unit file must stay");
    assert!(!unused.exists(), "unused file should be evicted");
}

#[test]
fn oversized_required_file_is_kept_and_other_files_are_evicted() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("0.000002")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let huge = write_cached(dir.path(), "epilepsy", "huge.edf", &[1u8; 20_000]);
    let other = write_cached(dir.path(), "epilepsy", "other.edf", &[2u8; 1000]);
    pin_file(&huge);
    maintain(dir.path(), 0).unwrap();
    assert!(huge.exists(), "a required file larger than the cap must be kept");
    assert!(!other.exists(), "everything else evictable should go");
}

#[test]
fn shared_cache_downloads_once_and_survives_concurrent_gets() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let shared = dir.path().join("shared");
    let fixture_root = common::repo_root().join("runner").join("fixtures");
    let _env = EnvGuard::set(&[
        ("PBD_OFFLINE", Some("1")),
        ("PBD_FIXTURE_DIR", Some(fixture_root.to_str().unwrap())),
        ("PBD_DATASET_CACHE_DIR", Some(shared.to_str().unwrap())),
        ("PBD_DATASET_CACHE_GB", Some("20")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let data_a = dir.path().join("runner-a");
    let data_b = dir.path().join("runner-b");
    fs::create_dir_all(&data_a).unwrap();
    fs::create_dir_all(&data_b).unwrap();
    let fixture = fixture_root.join("epilepsy").join("chb01_03.edf");
    let first = get_dataset(
        &data_a,
        "epilepsy",
        "chb01_03.edf",
        None,
        None,
        true,
        Some(&fixture),
    )
    .unwrap();
    let second = get_dataset(
        &data_b,
        "epilepsy",
        "chb01_03.edf",
        None,
        None,
        true,
        Some(&fixture),
    )
    .unwrap();
    assert_eq!(first.path, second.path);
    assert!(first.path.starts_with(&shared));
    assert!(!data_a.join("datasets").join("epilepsy").join("chb01_03.edf").exists());

    let fixture_clone = fixture.clone();
    let data_a_clone = data_a.clone();
    let data_b_clone = data_b.clone();
    let t1 = thread::spawn(move || {
        get_dataset(
            &data_a_clone,
            "parkinsons",
            "parkinsons.data",
            None,
            None,
            true,
            Some(&fixture_clone),
        )
    });
    let fixture_b = fixture.clone();
    let t2 = thread::spawn(move || {
        get_dataset(
            &data_b_clone,
            "parkinsons",
            "parkinsons.data",
            None,
            None,
            true,
            Some(&fixture_b),
        )
    });
    let a = t1.join().unwrap().unwrap();
    let b = t2.join().unwrap().unwrap();
    assert_eq!(a.path, b.path);
    assert_eq!(a.sha256, b.sha256);
}

#[test]
fn in_use_marker_from_another_pid_blocks_eviction() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("0.000001")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let kept = write_cached(dir.path(), "climate-oceans", "held.txt.gz", &[4u8; 3000]);
    let dropped = write_cached(dir.path(), "climate-oceans", "free.txt.gz", &[5u8; 3000]);
    let pins = cache_dir(dir.path()).join(".pins");
    fs::create_dir_all(&pins).unwrap();
    fs::write(
        pins.join(format!("{}.json", std::process::id())),
        serde_json::to_vec(&json!({"pid": std::process::id(), "files": ["climate-oceans/held.txt.gz"]})).unwrap(),
    )
    .unwrap();
    maintain(dir.path(), 0).unwrap();
    assert!(kept.exists());
    assert!(!dropped.exists());
}

#[test]
fn status_json_reports_cap_and_cache_dir() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("20")),
        ("PBD_DATASET_MIN_FREE_GB", Some("5")),
    ]);
    write_cached(dir.path(), "lung-cancer", "1M17.pdb", b"pdb");
    let status = dataset_cache::status_json(dir.path());
    assert_eq!(status["capGb"], 20.0);
    assert_eq!(status["fileCount"], 1);
    assert!(status["dir"].as_str().unwrap().ends_with("datasets"));
    assert!(status["freeBytes"].as_u64().unwrap() > 0);
}

#[test]
fn status_json_shows_symlink_target_and_free_space() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let real = dir.path().join("real-datasets");
    let link = dir.path().join("datasets");
    fs::create_dir_all(&real).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link.to_string_lossy(), &real.to_string_lossy()])
            .status()
            .unwrap();
        assert!(status.success(), "could not create dataset junction");
    }
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", Some(link.to_str().unwrap())),
        ("PBD_DATASET_CACHE_GB", Some("20")),
        ("PBD_DATASET_MIN_FREE_GB", Some("5")),
    ]);
    let status = dataset_cache::status_json(dir.path());
    assert_eq!(status["dir"].as_str().unwrap(), link.to_str().unwrap());
    let resolved = status["resolvedDir"].as_str().unwrap();
    assert!(resolved.ends_with("real-datasets"), "{resolved}");
    assert!(status["freeBytes"].as_u64().unwrap() > 0);
    assert_eq!(
        dataset_cache::resolve_access_path(&link),
        dataset_cache::resolve_access_path(&real)
    );
}

#[test]
fn maintain_after_unit_releases_process_pins() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("0.000001")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let path = write_cached(dir.path(), "epilepsy", "done.edf", &[1u8; 5000]);
    pin_file(&path);
    protect_units(dir.path(), &[]);
    maintain(dir.path(), 0).unwrap();
    assert!(path.exists());
    maintain_after_unit(dir.path()).unwrap();
    assert!(!path.exists());
}

#[test]
fn finished_cause_cleanup_keeps_active_cause_and_open_unit_files() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("20")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let active = write_cached(dir.path(), "epilepsy", "still-needed.edf", &[1u8; 2000]);
    let finished = write_cached(dir.path(), "parkinsons", "parkinsons.data", &[2u8; 2000]);
    let finished_extra = write_cached(dir.path(), "parkinsons", "park1.ts", &[3u8; 2000]);
    let open_unit = write_cached(
        dir.path(),
        "lung-cancer",
        "chembl-egfr-ic50.json",
        &[4u8; 2000],
    );
    protect_units(
        dir.path(),
        &[json!({
            "status": "awaiting_quorum",
            "researchCause": "lung-cancer",
            "slice": {"file": "chembl-egfr-ic50.json", "id": "egfr"}
        })],
    );
    let report = cleanup_finished_causes(
        dir.path(),
        &["parkinsons".into(), "lung-cancer".into()],
    )
    .unwrap();
    assert!(active.exists(), "the active unfinished cause must keep its datasets");
    assert!(!finished.exists(), "an exhausted cause should drop unused downloads");
    assert!(!finished_extra.exists(), "an exhausted cause folder should be cleared");
    assert!(
        open_unit.exists(),
        "files still needed by an open unit must stay even if that cause is listed"
    );
    assert!(report.removed.iter().any(|path| path.ends_with("parkinsons.data")));
    assert!(!cache_dir(dir.path()).join("parkinsons").exists());
}

#[test]
fn finished_cause_cleanup_respects_pins_and_shared_runner_path() {
    let _lock = env_lock();
    let dir = common::temp_data();
    let _env = EnvGuard::set(&[
        ("PBD_DATASET_CACHE_DIR", None),
        ("PBD_DATASET_CACHE_GB", Some("20")),
        ("PBD_DATASET_MIN_FREE_GB", Some("0")),
    ]);
    let pinned = write_cached(dir.path(), "alzheimers", "participants.tsv", &[5u8; 1500]);
    let unused = write_cached(dir.path(), "alzheimers", "old-subject.set", &[6u8; 1500]);
    pin_file(&pinned);
    cleanup_finished_causes(dir.path(), &["alzheimers".into()]).unwrap();
    assert!(pinned.exists(), "pinned files stay until the unit releases them");
    assert!(!unused.exists(), "unpinned exhausted-cause files are removed");
    release_process_pins();
    protect_units(dir.path(), &[]);
    cleanup_finished_causes(dir.path(), &["alzheimers".into()]).unwrap();
    assert!(!pinned.exists(), "after pins drop, leftover exhausted-cause files go too");
}
