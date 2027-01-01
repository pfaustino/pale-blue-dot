use crate::coordinator::Coordinator;
use crate::dataset_cache::{self, free_bytes};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SETTINGS_NAME: &str = "dataset-storage.json";
const MOVE_NAME: &str = "dataset-storage-move.json";
const MIN_FREE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StorageSettings {
    #[serde(default)]
    cache_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveState {
    source: PathBuf,
    dest: PathBuf,
    mode: String,
    phase: String,
    copied_bytes: u64,
    total_bytes: u64,
    copied_files: u64,
    total_files: u64,
    error: Option<String>,
}

#[derive(Clone)]
pub struct StorageController {
    inner: Arc<Mutex<StorageInner>>,
}

struct StorageInner {
    data_dir: PathBuf,
    coordinator: Coordinator,
    phase: String,
    message: String,
    running: bool,
}

impl StorageController {
    pub fn new(data_dir: PathBuf, coordinator: Coordinator) -> Self {
        let controller = Self {
            inner: Arc::new(Mutex::new(StorageInner {
                data_dir: data_dir.clone(),
                coordinator,
                phase: "idle".into(),
                message: "Downloaded research data stays in this folder.".into(),
                running: false,
            })),
        };
        controller.resume_if_needed();
        controller
    }

    pub fn status(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        status_json(&inner)
    }

    pub fn validate(&self, path: &str) -> Value {
        let data_dir = self.inner.lock().unwrap().data_dir.clone();
        match validate_destination(&data_dir, path, true) {
            Ok(info) => info,
            Err(err) => json!({ "ok": false, "error": err.to_string() }),
        }
    }

    pub fn request_change(&self, path: &str, mode: &str) -> Value {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.running {
                return status_json(&inner);
            }
            inner.running = true;
            inner.phase = "waitingForUnit".into();
            inner.message =
                "Pale Blue Dot will finish the current work, then change the folder.".into();
        }
        let controller = self.clone();
        let path = path.to_string();
        let mode = if mode == "fresh" { "fresh" } else { "move" }.to_string();
        thread::spawn(move || {
            if let Err(err) = controller.change_inner(&path, &mode) {
                controller.fail(&err.to_string());
            }
            let mut inner = controller.inner.lock().unwrap();
            inner.running = false;
            inner.coordinator.set_storage_hold(false);
        });
        self.status()
    }

    fn resume_if_needed(&self) {
        let data_dir = self.inner.lock().unwrap().data_dir.clone();
        let Some(state) = load_move_state(&data_dir) else {
            return;
        };
        if state.phase == "done" {
            let _ = fs::remove_file(move_path(&data_dir));
            return;
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.running = true;
            inner.phase = "moving".into();
            inner.message = "Finishing a folder change that was interrupted.".into();
        }
        let controller = self.clone();
        thread::spawn(move || {
            if let Err(err) = controller.change_inner(&state.dest.to_string_lossy(), &state.mode) {
                controller.fail(&err.to_string());
            }
            let mut inner = controller.inner.lock().unwrap();
            inner.running = false;
            inner.coordinator.set_storage_hold(false);
        });
    }

    fn change_inner(&self, path: &str, mode: &str) -> Result<()> {
        let data_dir = self.inner.lock().unwrap().data_dir.clone();
        let dest = normalize_destination(path)?;
        validate_destination(&data_dir, &dest.to_string_lossy(), mode != "fresh")?;
        let source = dataset_cache::cache_dir(&data_dir);
        if same_path(&source, &dest) {
            save_settings(&data_dir, Some(&dest))?;
            let mut inner = self.inner.lock().unwrap();
            inner.phase = "idle".into();
            inner.message = "Downloaded research data stays in this folder.".into();
            return Ok(());
        }
        self.inner
            .lock()
            .unwrap()
            .coordinator
            .set_storage_hold(true);
        wait_for_idle(&self.inner.lock().unwrap().coordinator)?;
        if mode == "fresh" {
            fs::create_dir_all(&dest)?;
            save_settings(&data_dir, Some(&dest))?;
            clear_move_state(&data_dir);
            let mut inner = self.inner.lock().unwrap();
            inner.phase = "idle".into();
            inner.message = "New downloads will use the folder you chose. Older downloads were left in the previous folder.".into();
            return Ok(());
        }
        move_cache(&data_dir, &source, &dest, |progress| {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = "moving".into();
            inner.message = format!(
                "Moving downloaded research data ({:.0}%).",
                progress.percent()
            );
        })?;
        let mut inner = self.inner.lock().unwrap();
        inner.phase = "idle".into();
        inner.message = "Downloaded research data is now in the folder you chose.".into();
        Ok(())
    }

    fn fail(&self, error: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.coordinator.set_storage_hold(false);
        inner.phase = "error".into();
        inner.message = format!("The folder could not be changed: {error}");
    }
}

fn status_json(inner: &StorageInner) -> Value {
    let cache = dataset_cache::status_json(&inner.data_dir);
    let move_state = load_move_state(&inner.data_dir);
    json!({
        "phase": inner.phase,
        "message": inner.message,
        "running": inner.running,
        "dir": cache.get("dir").cloned().unwrap_or(Value::Null),
        "resolvedDir": cache.get("resolvedDir").cloned().unwrap_or(Value::Null),
        "usedBytes": cache.get("usedBytes").cloned().unwrap_or(json!(0)),
        "usedGb": cache.get("usedGb").cloned().unwrap_or(json!(0)),
        "freeBytes": cache.get("freeBytes").cloned().unwrap_or(Value::Null),
        "fileCount": cache.get("fileCount").cloned().unwrap_or(json!(0)),
        "capGb": cache.get("capGb").cloned().unwrap_or(json!(20)),
        "warning": cache.get("warning").cloned().unwrap_or(Value::Null),
        "move": move_state.map(|state| json!({
            "phase": state.phase,
            "copiedBytes": state.copied_bytes,
            "totalBytes": state.total_bytes,
            "copiedFiles": state.copied_files,
            "totalFiles": state.total_files,
            "percent": if state.total_bytes == 0 { 100.0 } else { (state.copied_bytes as f64 / state.total_bytes as f64) * 100.0 },
            "error": state.error,
        })),
        "nativePicker": cfg!(windows),
    })
}

pub fn persisted_cache_dir(data_dir: &Path) -> Option<PathBuf> {
    let settings = load_settings(data_dir);
    settings
        .cache_dir
        .map(|dir| dir.trim().to_string())
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SETTINGS_NAME)
}

fn move_path(data_dir: &Path) -> PathBuf {
    data_dir.join(MOVE_NAME)
}

fn load_settings(data_dir: &Path) -> StorageSettings {
    fs::read_to_string(settings_path(data_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_settings(data_dir: &Path, cache_dir: Option<&Path>) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let payload = StorageSettings {
        cache_dir: cache_dir.map(|path| path.to_string_lossy().to_string()),
    };
    let tmp = data_dir.join("dataset-storage.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&payload)?)?;
    fs::rename(tmp, settings_path(data_dir))?;
    Ok(())
}

fn load_move_state(data_dir: &Path) -> Option<MoveState> {
    fs::read_to_string(move_path(data_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
}

fn save_move_state(data_dir: &Path, state: &MoveState) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let tmp = data_dir.join("dataset-storage-move.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
    fs::rename(tmp, move_path(data_dir))?;
    Ok(())
}

fn clear_move_state(data_dir: &Path) {
    let _ = fs::remove_file(move_path(data_dir));
}

fn normalize_destination(path: &str) -> Result<PathBuf> {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(anyhow!("Choose a folder for downloaded research data."));
    }
    let dest = PathBuf::from(trimmed);
    if !dest.is_absolute() {
        return Err(anyhow!(
            "Choose a full folder path, such as a folder on another drive."
        ));
    }
    if dest
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(anyhow!("That folder path is not allowed."));
    }
    Ok(dest)
}

pub fn validate_destination(data_dir: &Path, path: &str, moving: bool) -> Result<Value> {
    let dest = normalize_destination(path)?;
    if dest == data_dir {
        return Err(anyhow!(
            "Choose a folder just for downloaded research data, not the app's main data folder."
        ));
    }
    fs::create_dir_all(&dest).map_err(|_| anyhow!("Pale Blue Dot cannot use that folder."))?;
    let probe = dest.join(format!(".pbd-write-test-{}", std::process::id()));
    fs::write(&probe, b"ok").map_err(|_| anyhow!("That folder is not writable."))?;
    let _ = fs::remove_file(&probe);
    let source = dataset_cache::cache_dir(data_dir);
    if is_within(&dest, &source) || is_within(&source, &dest) {
        if !same_path(&source, &dest) {
            return Err(anyhow!(
                "Choose a folder that is not inside the current download folder."
            ));
        }
    }
    let used = dataset_cache::status_json(data_dir)
        .get("usedBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let free = free_bytes(&dest).unwrap_or(0);
    let needed = if moving {
        used.saturating_add(MIN_FREE_BYTES)
    } else {
        MIN_FREE_BYTES
    };
    if free > 0 && free < needed {
        return Err(anyhow!(
            "That drive does not have enough free space for the downloaded research data."
        ));
    }
    Ok(json!({
        "ok": true,
        "path": dest,
        "freeBytes": free,
        "neededBytes": needed,
        "usedBytes": used,
    }))
}

struct CopyProgress {
    copied_bytes: u64,
    total_bytes: u64,
}

impl CopyProgress {
    fn percent(&self) -> f64 {
        if self.total_bytes == 0 {
            100.0
        } else {
            (self.copied_bytes as f64 / self.total_bytes as f64) * 100.0
        }
    }
}

fn move_cache<F>(data_dir: &Path, source: &Path, dest: &Path, mut on_progress: F) -> Result<()>
where
    F: FnMut(&CopyProgress),
{
    fs::create_dir_all(dest)?;
    let files = list_files(source);
    let total_bytes: u64 = files.iter().map(|(_, bytes)| *bytes).sum();
    let mut state = load_move_state(data_dir).unwrap_or(MoveState {
        source: source.to_path_buf(),
        dest: dest.to_path_buf(),
        mode: "move".into(),
        phase: "copying".into(),
        copied_bytes: 0,
        total_bytes,
        copied_files: 0,
        total_files: files.len() as u64,
        error: None,
    });
    state.source = source.to_path_buf();
    state.dest = dest.to_path_buf();
    state.phase = "copying".into();
    state.total_bytes = total_bytes;
    state.total_files = files.len() as u64;
    save_move_state(data_dir, &state)?;

    let mut copied_bytes = 0u64;
    let mut copied_files = 0u64;
    for (rel, bytes) in &files {
        let from = source.join(rel);
        let to = dest.join(rel);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        if !(to.is_file() && fs::metadata(&to).map(|m| m.len()).unwrap_or(0) == *bytes) {
            copy_file(&from, &to)?;
        }
        copied_bytes = copied_bytes.saturating_add(*bytes);
        copied_files += 1;
        state.copied_bytes = copied_bytes;
        state.copied_files = copied_files;
        save_move_state(data_dir, &state)?;
        on_progress(&CopyProgress {
            copied_bytes,
            total_bytes,
        });
    }

    state.phase = "verifying".into();
    save_move_state(data_dir, &state)?;
    verify_copy(source, dest, &files)?;
    save_settings(data_dir, Some(dest))?;
    state.phase = "removingOld".into();
    save_move_state(data_dir, &state)?;
    if source.exists() && !same_path(source, dest) {
        remove_dir_retry(source)?;
    }
    state.phase = "done".into();
    save_move_state(data_dir, &state)?;
    clear_move_state(data_dir);
    Ok(())
}

fn remove_dir_retry(path: &Path) -> Result<()> {
    let mut last_err = None;
    for _ in 0..20 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(_) if !path.exists() => return Ok(()),
            Err(err) => {
                last_err = Some(err);
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Err(last_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow!("could not remove {}", path.display())))
}

fn copy_file(from: &Path, to: &Path) -> Result<()> {
    let tmp = to.with_file_name(format!(
        "{}.moving.{}",
        to.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    {
        let mut input = File::open(from)?;
        let mut output = File::create(&tmp)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
        }
        output.sync_all()?;
    }
    fs::rename(&tmp, to)?;
    Ok(())
}

fn verify_copy(source: &Path, dest: &Path, files: &[(PathBuf, u64)]) -> Result<()> {
    for (rel, bytes) in files {
        let to = dest.join(rel);
        let meta = fs::metadata(&to).map_err(|_| {
            anyhow!(
                "The copy is incomplete, so the original folder was left in place: {}",
                rel.display()
            )
        })?;
        if meta.len() != *bytes {
            return Err(anyhow!(
                "The copy did not match the original, so the original folder was left in place."
            ));
        }
        let from = source.join(rel);
        if from.is_file() && sha256_file(&from)? != sha256_file(&to)? {
            return Err(anyhow!(
                "The copy did not match the original, so the original folder was left in place."
            ));
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn list_files(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return out;
    }
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ".cache.lock" || name.ends_with(".tmp") {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(root) {
                    let bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    out.push((rel.to_path_buf(), bytes));
                }
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn wait_for_idle(coordinator: &Coordinator) -> Result<()> {
    let started = SystemTime::now();
    loop {
        if !coordinator.has_active_unit() {
            return Ok(());
        }
        if started.elapsed().unwrap_or(Duration::from_secs(0)) >= Duration::from_secs(2 * 60 * 60) {
            return Err(anyhow!(
                "timed out waiting for the current work to finish before changing the folder"
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    normalize_cmp(a) == normalize_cmp(b)
}

fn is_within(path: &Path, root: &Path) -> bool {
    let path = normalize_cmp(path);
    let root = normalize_cmp(root);
    path == root
        || path.starts_with(&(root.clone() + std::path::MAIN_SEPARATOR_STR))
        || path.starts_with(&(root + "/"))
}

fn normalize_cmp(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

#[allow(dead_code)]
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
