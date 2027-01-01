use crate::paths::ensure_dir;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_CAP_GB: f64 = 20.0;
const DEFAULT_MIN_FREE_GB: f64 = 5.0;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;
const LOCK_WAIT: Duration = Duration::from_millis(50);
const LOCK_TRIES: usize = 600;

#[derive(Debug, Clone)]
pub struct CacheConfig {
    pub dir: PathBuf,
    pub cap_bytes: u64,
    pub min_free_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct EvictReport {
    pub removed: Vec<PathBuf>,
    pub freed_bytes: u64,
    pub used_bytes: u64,
    pub warning: Option<String>,
}

fn pin_state() -> &'static Mutex<HashSet<PathBuf>> {
    static PINS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    PINS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn unit_protect_state() -> &'static Mutex<HashSet<PathBuf>> {
    static PROTECT: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    PROTECT.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn parse_gb(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let number = lower
        .strip_suffix("gib")
        .or_else(|| lower.strip_suffix("gb"))
        .or_else(|| lower.strip_suffix('g'))
        .unwrap_or(&lower)
        .trim();
    let value: f64 = number.parse().ok()?;
    if value.is_finite() && value >= 0.0 {
        Some(value)
    } else {
        None
    }
}

fn env_gb(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|raw| parse_gb(&raw))
        .unwrap_or(default)
}

fn gb_to_bytes(gb: f64) -> u64 {
    if gb <= 0.0 {
        0
    } else {
        (gb * GB).round() as u64
    }
}

pub fn cache_dir(data_dir: &Path) -> PathBuf {
    if let Ok(dir) = std::env::var("PBD_DATASET_CACHE_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(dir) = crate::storage::persisted_cache_dir(data_dir) {
        return dir;
    }
    data_dir.join("datasets")
}

/// Follow a junction or symlink by reading the link itself, then use the real
/// folder. A process that inherited Redirection Guard cannot traverse a
/// user-created junction, but it can still open the target path directly.
pub fn resolve_access_path(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..8 {
        let Ok(meta) = fs::symlink_metadata(&current) else {
            break;
        };
        if !is_link_or_reparse(&meta) {
            break;
        }
        let Ok(target) = fs::read_link(&current) else {
            break;
        };
        current = if target.is_absolute() {
            target
        } else {
            current
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(target)
        };
    }
    strip_verbatim_prefix(&current)
}

fn is_link_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        return meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

pub fn config(data_dir: &Path) -> CacheConfig {
    CacheConfig {
        dir: resolve_access_path(&cache_dir(data_dir)),
        cap_bytes: gb_to_bytes(env_gb("PBD_DATASET_CACHE_GB", DEFAULT_CAP_GB)),
        min_free_bytes: gb_to_bytes(env_gb("PBD_DATASET_MIN_FREE_GB", DEFAULT_MIN_FREE_GB)),
    }
}

pub fn pin_file(path: &Path) {
    if let Ok(mut pins) = pin_state().lock() {
        pins.insert(path.to_path_buf());
    }
    let _ = write_pin_file(path);
}

pub fn release_process_pins() {
    if let Ok(mut pins) = pin_state().lock() {
        pins.clear();
    }
}

pub fn protect_units(data_dir: &Path, units: &[Value]) {
    let cfg = config(data_dir);
    let mut protected = HashSet::new();
    let open: Vec<&Value> = units.iter().filter(|unit| unit_is_open(unit)).collect();
    if !open.is_empty() {
        for file in list_cache_files(&cfg.dir) {
            if open.iter().any(|unit| unit_needs_file(unit, &file.path, &cfg.dir)) {
                protected.insert(file.path);
            }
        }
    }
    if let Ok(mut state) = unit_protect_state().lock() {
        *state = protected;
    }
    let _ = write_all_pins(&cfg.dir);
}

fn unit_is_open(unit: &Value) -> bool {
    matches!(
        unit.get("status").and_then(|v| v.as_str()),
        Some("queued" | "assigned" | "verifying" | "unverified" | "awaiting_quorum")
    )
}

fn unit_needs_file(unit: &Value, path: &Path, cache_root: &Path) -> bool {
    let cause = unit
        .get("researchCause")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let rel = path
        .strip_prefix(cache_root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if !cause.is_empty() && !rel.starts_with(&format!("{cause}/")) {
        return false;
    }
    let blob = unit.to_string();
    if blob.contains(&file_name) {
        return true;
    }
    let restored = file_name.replace("__", "/");
    if blob.contains(&restored) {
        return true;
    }
    if let Some(original) = restored.rsplit('/').next() {
        if original.len() >= 4 && blob.contains(original) {
            return true;
        }
    }
    if let Some(stem) = Path::new(&file_name).file_stem().and_then(|s| s.to_str()) {
        if stem.len() >= 4 && blob.contains(stem) {
            return true;
        }
    }
    shared_cause_file(cause, &file_name)
}

fn shared_cause_file(cause: &str, file_name: &str) -> bool {
    match cause {
        "parkinsons" => file_name == "parkinsons.data",
        "alzheimers" => file_name == "participants.tsv",
        "lung-cancer" => file_name.ends_with(".pdb") || file_name.starts_with("chembl-"),
        "epilepsy" => file_name.contains("summary"),
        "antimicrobial-resistance" => file_name.ends_with(".json"),
        "clean-energy" => file_name.ends_with(".zip") || file_name.ends_with(".json"),
        _ => false,
    }
}

pub fn maintain(data_dir: &Path, extra_needed: u64) -> Result<EvictReport> {
    let cfg = config(data_dir);
    ensure_dir(&cfg.dir)?;
    let _guard = CacheLock::acquire(&cfg.dir)?;
    evict_locked(&cfg, extra_needed, false)
}

pub fn maintain_after_unit(data_dir: &Path) -> Result<EvictReport> {
    release_process_pins();
    let cfg = config(data_dir);
    let _ = write_all_pins(&cfg.dir);
    maintain(data_dir, 0)
}

/// Cause ids are a single path segment under the dataset cache (`datasets/<cause>/`).
pub fn valid_cause_id(cause: &str) -> bool {
    let trimmed = cause.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with('.')
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
        && !trimmed.contains("..")
}

pub fn cached_cause_ids(data_dir: &Path) -> Vec<String> {
    let cfg = config(data_dir);
    let mut causes = Vec::new();
    let Ok(entries) = fs::read_dir(&cfg.dir) else {
        return causes;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if valid_cause_id(&name) {
            causes.push(name);
        }
    }
    causes.sort();
    causes
}

/// Delete cached downloads for causes the coordinator (or local catalog) has
/// marked exhausted. Pin and open-unit protection still apply, so files needed
/// by queued/assigned/verifying/awaiting-quorum work stay on disk.
pub fn cleanup_finished_causes(data_dir: &Path, causes: &[String]) -> Result<EvictReport> {
    let cfg = config(data_dir);
    ensure_dir(&cfg.dir)?;
    let _guard = CacheLock::acquire(&cfg.dir)?;
    cleanup_finished_locked(&cfg, causes)
}

pub fn prepare_for_download(data_dir: &Path, extra_needed: u64) -> Result<EvictReport> {
    let cfg = config(data_dir);
    ensure_dir(&cfg.dir)?;
    let _guard = CacheLock::acquire(&cfg.dir)?;
    let mut report = evict_locked(&cfg, extra_needed, false)?;
    if free_bytes(&cfg.dir).unwrap_or(u64::MAX) < cfg.min_free_bytes.saturating_add(extra_needed) {
        report = evict_locked(&cfg, extra_needed, true)?;
    }
    Ok(report)
}

pub fn status_json(data_dir: &Path) -> Value {
    let configured = cache_dir(data_dir);
    let cfg = config(data_dir);
    let files = list_cache_files(&cfg.dir);
    let used: u64 = files.iter().map(|f| f.bytes).sum();
    let free = free_bytes(&cfg.dir);
    let mut warning = None;
    if let Some(free) = free {
        if free < cfg.min_free_bytes {
            warning = Some(format!(
                "Low disk space where downloaded research data is stored: {:.1} GB free. Pale Blue Dot is deleting unused downloads to keep working. Free some space, or use Change folder to pick a drive with more room.",
                free as f64 / GB
            ));
        }
    }
    if warning.is_none() && cfg.cap_bytes > 0 && used > cfg.cap_bytes {
        warning = Some(format!(
            "Dataset cache is {:.1} GB, above the {:.1} GB cap. Unused downloads will be removed after the current unit finishes.",
            used as f64 / GB,
            cfg.cap_bytes as f64 / GB
        ));
    }
    json!({
        "dir": configured,
        "resolvedDir": cfg.dir,
        "capGb": cfg.cap_bytes as f64 / GB,
        "capBytes": cfg.cap_bytes,
        "minFreeGb": cfg.min_free_bytes as f64 / GB,
        "minFreeBytes": cfg.min_free_bytes,
        "usedBytes": used,
        "usedGb": used as f64 / GB,
        "fileCount": files.len(),
        "freeBytes": free,
        "warning": warning,
    })
}

pub fn warning_text(data_dir: &Path) -> Option<String> {
    status_json(data_dir)
        .get("warning")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

struct CacheEntry {
    path: PathBuf,
    bytes: u64,
    last_used: SystemTime,
}

fn list_cache_files(root: &Path) -> Vec<CacheEntry> {
    let mut out = Vec::new();
    let Ok(causes) = fs::read_dir(root) else {
        return out;
    };
    for cause in causes.flatten() {
        let cause_path = cause.path();
        if !cause_path.is_dir() {
            continue;
        }
        let name = cause.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(files) = fs::read_dir(&cause_path) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if !path.is_file() {
                continue;
            }
            let file_name = file.file_name().to_string_lossy().to_string();
            if skip_cache_name(&file_name) {
                continue;
            }
            let meta = match fs::metadata(&path) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            out.push(CacheEntry {
                path,
                bytes: meta.len(),
                last_used: meta.modified().unwrap_or(UNIX_EPOCH),
            });
        }
    }
    out
}

fn skip_cache_name(name: &str) -> bool {
    name == "manifest.json"
        || name.ends_with(".part")
        || name.contains(".part.")
        || name.ends_with(".lock")
        || name.contains(".inuse.")
        || name.starts_with('.')
}

pub fn touch(path: &Path) {
    let now = filetime_now();
    let _ = set_mtime(path, now);
}

fn filetime_now() -> SystemTime {
    SystemTime::now()
}

fn set_mtime(path: &Path, time: SystemTime) -> std::io::Result<()> {
    let file = File::options().write(true).open(path)?;
    file.set_modified(time)
}

fn protected_paths(root: &Path) -> HashSet<PathBuf> {
    let mut protected = HashSet::new();
    if let Ok(pins) = pin_state().lock() {
        protected.extend(pins.iter().cloned());
    }
    if let Ok(units) = unit_protect_state().lock() {
        protected.extend(units.iter().cloned());
    }
    let pins_dir = root.join(".pins");
    if let Ok(entries) = fs::read_dir(&pins_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(pid) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if pid != std::process::id() && !pid_running(pid) {
                let _ = fs::remove_file(&path);
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path) {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    if let Some(files) = value.get("files").and_then(|v| v.as_array()) {
                        for file in files {
                            if let Some(rel) = file.as_str() {
                                protected.insert(root.join(rel));
                            }
                        }
                    }
                }
            }
        }
    }
    protected
}

fn cause_id_for_path(path: &Path, cache_root: &Path) -> Option<String> {
    let rel = path.strip_prefix(cache_root).ok()?;
    let mut parts = rel.iter();
    let cause = parts.next()?.to_string_lossy().to_string();
    if valid_cause_id(&cause) {
        Some(cause)
    } else {
        None
    }
}

fn cleanup_finished_locked(cfg: &CacheConfig, causes: &[String]) -> Result<EvictReport> {
    let allowed: HashSet<String> = causes
        .iter()
        .filter(|cause| valid_cause_id(cause))
        .cloned()
        .collect();
    let files = list_cache_files(&cfg.dir);
    let protected = protected_paths(&cfg.dir);
    let mut used: u64 = files.iter().map(|f| f.bytes).sum();
    let mut report = EvictReport {
        used_bytes: used,
        ..EvictReport::default()
    };
    if allowed.is_empty() {
        return Ok(report);
    }
    for entry in files {
        let Some(cause) = cause_id_for_path(&entry.path, &cfg.dir) else {
            continue;
        };
        if !allowed.contains(&cause) {
            continue;
        }
        if protected.contains(&entry.path) {
            continue;
        }
        match fs::remove_file(&entry.path) {
            Ok(()) => {
                used = used.saturating_sub(entry.bytes);
                report.freed_bytes = report.freed_bytes.saturating_add(entry.bytes);
                report.removed.push(entry.path);
            }
            Err(_) => continue,
        }
    }
    for cause in &allowed {
        let cause_dir = cfg.dir.join(cause);
        let Ok(entries) = fs::read_dir(&cause_dir) else {
            continue;
        };
        let leftover: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        let keep_protected = leftover.iter().any(|path| protected.contains(path));
        if keep_protected {
            continue;
        }
        for path in leftover {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if path.is_file() && name == "manifest.json" {
                let _ = fs::remove_file(&path);
            }
        }
        let _ = fs::remove_dir(&cause_dir);
    }
    report.used_bytes = used;
    let _ = write_all_pins(&cfg.dir);
    Ok(report)
}

fn evict_locked(cfg: &CacheConfig, extra_needed: u64, _aggressive: bool) -> Result<EvictReport> {
    let mut files = list_cache_files(&cfg.dir);
    files.sort_by_key(|f| f.last_used);
    let protected = protected_paths(&cfg.dir);
    let mut used: u64 = files.iter().map(|f| f.bytes).sum();
    let mut report = EvictReport {
        used_bytes: used,
        ..EvictReport::default()
    };
    let mut queue: VecDeque<CacheEntry> = files.into();
    while let Some(entry) = queue.pop_front() {
        let over_cap = cfg.cap_bytes > 0 && used.saturating_add(extra_needed) > cfg.cap_bytes;
        let low_disk = free_bytes(&cfg.dir)
            .map(|free| free < cfg.min_free_bytes.saturating_add(extra_needed))
            .unwrap_or(false);
        if low_disk {
            // Keep deleting unused cache files until the volume is back above the free-space floor.
        } else if over_cap {
            // LRU until the size cap has room for the next download.
        } else {
            break;
        }
        if protected.contains(&entry.path) {
            continue;
        }
        match fs::remove_file(&entry.path) {
            Ok(()) => {
                used = used.saturating_sub(entry.bytes);
                report.freed_bytes = report.freed_bytes.saturating_add(entry.bytes);
                report.removed.push(entry.path);
            }
            Err(_) => continue,
        }
    }
    report.used_bytes = used;
    if let Some(free) = free_bytes(&cfg.dir) {
        if free < cfg.min_free_bytes {
            report.warning = Some(format!(
                "Low disk space on the dataset cache volume: {:.1} GB free after cleanup. Work units will retry instead of filling the disk.",
                free as f64 / GB
            ));
        }
    }
    let _ = write_all_pins(&cfg.dir);
    Ok(report)
}

pub fn free_bytes(path: &Path) -> Option<u64> {
    let probe = if path.exists() || fs::symlink_metadata(path).is_ok() {
        resolve_access_path(path)
    } else {
        resolve_access_path(path.parent().unwrap_or(path))
    };
    #[cfg(windows)]
    if let Some(bytes) = windows_free_bytes(&probe) {
        return Some(bytes);
    }
    let probe_text = normalize_mount_text(&probe);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut best: Option<(usize, u64)> = None;
    for disk in disks.list() {
        let mount = normalize_mount_text(disk.mount_point());
        if probe_text.starts_with(&mount) {
            if best.map(|(best_len, _)| mount.len() > best_len).unwrap_or(true) {
                best = Some((mount.len(), disk.available_space()));
            }
        }
    }
    best.map(|(_, bytes)| bytes)
}

fn normalize_mount_text(path: &Path) -> String {
    let text = strip_verbatim_prefix(path).to_string_lossy().replace('/', "\\");
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text
    }
}

#[cfg(windows)]
fn windows_free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free_to_caller = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_to_caller,
            &mut total,
            &mut total_free,
        )
    };
    if ok != 0 {
        Some(free_to_caller)
    } else {
        None
    }
}

fn pid_running(pid: u32) -> bool {
    crate::lock::pid_is_running(pid)
}

fn write_pin_file(path: &Path) -> Result<()> {
    let root = cache_root_for(path)?;
    write_all_pins(&root)
}

fn cache_root_for(path: &Path) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("dataset path has no parent"))?;
    Ok(parent
        .parent()
        .unwrap_or(parent)
        .to_path_buf())
}

fn write_all_pins(root: &Path) -> Result<()> {
    let pins_dir = root.join(".pins");
    ensure_dir(&pins_dir)?;
    let mut files = Vec::new();
    if let Ok(pins) = pin_state().lock() {
        for path in pins.iter() {
            if let Ok(rel) = path.strip_prefix(root) {
                files.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    if let Ok(units) = unit_protect_state().lock() {
        for path in units.iter() {
            if let Ok(rel) = path.strip_prefix(root) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if !files.contains(&rel) {
                    files.push(rel);
                }
            }
        }
    }
    let payload = json!({
        "pid": std::process::id(),
        "files": files,
        "updatedAt": chrono::Utc::now().to_rfc3339(),
    });
    let dest = pins_dir.join(format!("{}.json", std::process::id()));
    let tmp = pins_dir.join(format!("{}.json.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_string_pretty(&payload)?)?;
    fs::rename(&tmp, &dest)?;
    Ok(())
}

pub struct CacheLock {
    path: PathBuf,
}

impl CacheLock {
    pub fn acquire(root: &Path) -> Result<Self> {
        ensure_dir(root)?;
        let path = root.join(".cache.lock");
        for _ in 0..LOCK_TRIES {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    let _ = file.sync_all();
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if lock_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    thread::sleep(LOCK_WAIT);
                }
                Err(err) => return Err(err.into()),
            }
        }
        Err(anyhow!("timed out waiting for dataset cache lock"))
    }
}

impl Drop for CacheLock {
    fn drop(&mut self) {
        if let Ok(text) = fs::read_to_string(&self.path) {
            if text.trim() == std::process::id().to_string() {
                let _ = fs::remove_file(&self.path);
            }
        } else {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn lock_stale(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return lock_unreadable_is_stale(path);
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        // The lock file is created empty and the pid is written immediately after.
        // Treat a fresh unreadable lock as held so a concurrent waiter cannot delete it.
        return lock_unreadable_is_stale(path);
    };
    if pid == std::process::id() {
        return false;
    }
    if !pid_running(pid) {
        return true;
    }
    if let Ok(meta) = fs::metadata(path) {
        if let Ok(modified) = meta.modified() {
            if modified.elapsed().unwrap_or_default() > Duration::from_secs(120) {
                return true;
            }
        }
    }
    false
}

fn lock_unreadable_is_stale(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return true;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    modified.elapsed().unwrap_or_default() > Duration::from_secs(2)
}

pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    pub fn acquire(dest: &Path) -> Result<Self> {
        let path = dest.with_extension(format!(
            "{}.lock",
            dest.extension()
                .and_then(|s| s.to_str())
                .unwrap_or("dataset")
        ));
        if let Some(parent) = path.parent() {
            ensure_dir(parent)?;
        }
        for _ in 0..LOCK_TRIES {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if lock_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    thread::sleep(LOCK_WAIT);
                }
                Err(err) => return Err(err.into()),
            }
        }
        Err(anyhow!("timed out waiting for dataset file lock {}", dest.display()))
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn atomic_write(dest: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = dest.parent() {
        ensure_dir(parent)?;
    }
    let tmp = dest.with_file_name(format!(
        "{}.part.{}.{}",
        dest.file_name().unwrap().to_string_lossy(),
        std::process::id(),
        now_nanos()
    ));
    fs::write(&tmp, bytes)?;
    finish_atomic(&tmp, dest)
}

pub fn finish_atomic(tmp: &Path, dest: &Path) -> Result<()> {
    if dest.is_file() {
        let _ = fs::remove_file(tmp);
        return Ok(());
    }
    match fs::rename(tmp, dest) {
        Ok(()) => Ok(()),
        Err(_) if dest.is_file() => {
            let _ = fs::remove_file(tmp);
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_file(tmp);
            Err(err.into())
        }
    }
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub fn temp_download_path(dest: &Path) -> PathBuf {
    dest.with_file_name(format!(
        "{}.part.{}.{}",
        dest.file_name().unwrap().to_string_lossy(),
        std::process::id(),
        now_nanos()
    ))
}

pub fn not_enough_space(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(112) || err.raw_os_error() == Some(28) || {
        let text = err.to_string().to_ascii_lowercase();
        text.contains("not enough space") || text.contains("no space left")
    }
}
