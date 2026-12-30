use crate::canonical::sha256_hex;
use crate::coordinator::Coordinator;
use crate::paths::{installed, offline, resolve_data_dir};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/client-update.json";
pub const INSTALLER_NAME: &str = "PaleBlueDot-Setup.exe";
pub const DESKTOP_QUIT_EVENT: &str = "PaleBlueDotDesktopQuit";
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
const DEFAULT_WAIT_SECS: u64 = 2 * 60 * 60;
const STARTUP_DELAY_MS: u64 = 8_000;
const CHECK_INTERVAL_MS: u64 = 60 * 60 * 1000;
const UPDATER_LOG_MAX_BYTES: u64 = 256 * 1024;
const DOWNLOAD_ATTEMPTS: u32 = 8;
const DOWNLOAD_RETRY_MS: u64 = 2_000;
pub const DEFAULT_RUNNER_PORT: u16 = 4180;
pub const UPDATER_HELPER_STEM: &str = "pale-blue-dot-updater";

/// Windows creation flags that detach the updater from the runner console and process group.
pub const WINDOWS_DETACHED_PROCESS: u32 = 0x0000_0008;
pub const WINDOWS_CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
pub const WINDOWS_CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
pub const WINDOWS_CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateManifest {
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub version: String,
    pub commit: String,
    #[serde(default = "default_installer_name")]
    pub installer: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

fn default_schema() -> u32 {
    1
}

fn default_installer_name() -> String {
    INSTALLER_NAME.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LocalIdentity {
    pub version: String,
    pub commit: String,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateState {
    #[serde(default = "default_true")]
    auto_update: bool,
    #[serde(default)]
    applied_sha256: Option<String>,
    #[serde(default)]
    applied_commit: Option<String>,
    #[serde(default)]
    consecutive_failures: u32,
    #[serde(default)]
    backoff_until_ms: u64,
    #[serde(default)]
    last_error: Option<String>,
    #[serde(default)]
    last_check_at: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            auto_update: true,
            applied_sha256: None,
            applied_commit: None,
            consecutive_failures: 0,
            backoff_until_ms: 0,
            last_error: None,
            last_check_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    WaitingForUnit,
    Installing,
    Error,
    Disabled,
    Offline,
    NotInstalled,
}

impl UpdatePhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Checking => "checking",
            Self::UpToDate => "upToDate",
            Self::Available => "available",
            Self::Downloading => "downloading",
            Self::WaitingForUnit => "waitingForUnit",
            Self::Installing => "installing",
            Self::Error => "error",
            Self::Disabled => "disabled",
            Self::Offline => "offline",
            Self::NotInstalled => "notInstalled",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Idle => "Ready",
            Self::Checking => "Checking for a newer version",
            Self::UpToDate => "This device is up to date",
            Self::Available => "A newer version is ready",
            Self::Downloading => "Downloading the update",
            Self::WaitingForUnit => "Waiting for the current work to finish",
            Self::Installing => "Installing the update",
            Self::Error => "The update could not finish",
            Self::Disabled => "Automatic updates are off",
            Self::Offline => "Offline",
            Self::NotInstalled => "Updates work in the installed app",
        }
    }
}

#[derive(Clone)]
pub struct UpdateController {
    inner: Arc<Mutex<UpdateInner>>,
}

struct UpdateInner {
    data_dir: PathBuf,
    coordinator: Coordinator,
    identity: LocalIdentity,
    state: UpdateState,
    phase: UpdatePhase,
    message: String,
    remote: Option<UpdateManifest>,
    cancel_requested: bool,
    apply_running: bool,
}

impl UpdateController {
    pub fn new(data_dir: PathBuf, coordinator: Coordinator) -> Self {
        let identity = read_local_identity();
        let state = load_state(&data_dir);
        let phase = initial_phase(&state);
        let message = phase.label().to_string();
        Self {
            inner: Arc::new(Mutex::new(UpdateInner {
                data_dir,
                coordinator,
                identity,
                state,
                phase,
                message,
                remote: None,
                cancel_requested: false,
                apply_running: false,
            })),
        }
    }

    pub fn from_env(coordinator: Coordinator) -> Self {
        Self::new(resolve_data_dir(), coordinator)
    }

    pub fn status(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        inner.status_json()
    }

    pub fn set_auto_update(&self, enabled: bool) -> Value {
        let mut inner = self.inner.lock().unwrap();
        inner.state.auto_update = enabled;
        let _ = save_state(&inner.data_dir, &inner.state);
        if !enabled
            && matches!(
                inner.phase,
                UpdatePhase::Idle | UpdatePhase::UpToDate | UpdatePhase::Available
            )
        {
            inner.phase = if auto_update_env_blocked() {
                blocked_phase()
            } else {
                inner.phase
            };
        }
        inner.status_json()
    }

    pub fn check(&self) -> Value {
        if let Err(err) = self.check_inner(false) {
            self.record_failure(&err.to_string());
        }
        self.status()
    }

    pub fn request_apply(&self) -> Value {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.apply_running {
                return inner.status_json();
            }
            if let Some(reason) = apply_block_reason() {
                inner.phase = blocked_phase();
                inner.message = reason;
                return inner.status_json();
            }
            inner.cancel_requested = false;
            inner.apply_running = true;
        }
        let controller = self.clone();
        thread::spawn(move || {
            if let Err(err) = controller.apply_inner() {
                controller.record_failure(&err.to_string());
                controller.coordinator_hold(false);
            }
            let mut inner = controller.inner.lock().unwrap();
            inner.apply_running = false;
        });
        self.status()
    }

    pub fn cancel(&self) -> Value {
        let mut inner = self.inner.lock().unwrap();
        inner.cancel_requested = true;
        if matches!(
            inner.phase,
            UpdatePhase::WaitingForUnit | UpdatePhase::Downloading | UpdatePhase::Available
        ) {
            inner.coordinator.set_update_hold(false);
            inner.phase = if inner.remote.is_some() {
                UpdatePhase::Available
            } else {
                UpdatePhase::Idle
            };
            inner.message = "Update cancelled. This device is working again.".into();
        }
        inner.status_json()
    }

    pub fn spawn_background(&self) {
        let controller = self.clone();
        thread::spawn(move || controller.run_background());
    }

    fn run_background(&self) {
        thread::sleep(Duration::from_millis(startup_delay_ms()));
        loop {
            if self.should_check() {
                if let Err(err) = self.check_inner(false) {
                    self.record_failure(&err.to_string());
                } else if self.should_auto_apply() {
                    let available = {
                        let inner = self.inner.lock().unwrap();
                        inner.phase == UpdatePhase::Available && !inner.apply_running
                    };
                    if available {
                        {
                            let mut inner = self.inner.lock().unwrap();
                            inner.apply_running = true;
                            inner.cancel_requested = false;
                        }
                        if let Err(err) = self.apply_inner() {
                            self.record_failure(&err.to_string());
                            self.coordinator_hold(false);
                        }
                        self.inner.lock().unwrap().apply_running = false;
                    }
                }
            }
            thread::sleep(Duration::from_millis(check_interval_ms()));
        }
    }

    fn should_check(&self) -> bool {
        if !installed() || offline() {
            return false;
        }
        let inner = self.inner.lock().unwrap();
        !inner.apply_running
    }

    fn should_auto_apply(&self) -> bool {
        if auto_update_env_blocked() || !installed() {
            return false;
        }
        let inner = self.inner.lock().unwrap();
        if !inner.state.auto_update || inner.apply_running {
            return false;
        }
        now_ms() >= inner.state.backoff_until_ms
    }

    fn check_inner(&self, automatic: bool) -> Result<()> {
        if offline() {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = UpdatePhase::Offline;
            inner.message = "This device is offline, so it cannot check for a newer version.".into();
            return Ok(());
        }
        if automatic && (auto_update_env_blocked() || !installed()) {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = blocked_phase();
            inner.message =
                apply_block_reason().unwrap_or_else(|| "Automatic updates are off.".into());
            return Ok(());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = UpdatePhase::Checking;
            inner.message = "Checking for a newer version.".into();
        }
        let manifest = fetch_manifest_with_retry(&manifest_url())?;
        let mut inner = self.inner.lock().unwrap();
        inner.state.last_check_at = Some(chrono::Utc::now().to_rfc3339());
        inner.remote = Some(manifest.clone());
        if update_available(
            &inner.identity,
            inner.state.applied_sha256.as_deref(),
            &manifest,
        ) {
            inner.phase = UpdatePhase::Available;
            inner.message = "A newer version is ready. Click Update to install it.".into();
        } else {
            inner.state.applied_sha256 = Some(manifest.sha256.clone());
            inner.state.applied_commit = Some(manifest.commit.clone());
            inner.phase = UpdatePhase::UpToDate;
            inner.message = "This device is up to date.".into();
            inner.state.consecutive_failures = 0;
            inner.state.backoff_until_ms = 0;
            inner.state.last_error = None;
        }
        save_state(&inner.data_dir, &inner.state)?;
        Ok(())
    }

    fn apply_inner(&self) -> Result<()> {
        if let Some(reason) = apply_block_reason() {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = blocked_phase();
            inner.message = reason.clone();
            return Err(anyhow!(reason));
        }
        if self.inner.lock().unwrap().remote.is_none()
            || self.inner.lock().unwrap().phase != UpdatePhase::Available
        {
            self.check_inner(false)?;
        }
        {
            let inner = self.inner.lock().unwrap();
            if inner.phase == UpdatePhase::UpToDate {
                return Ok(());
            }
            if inner.remote.is_none() {
                return Err(anyhow!("no update manifest is available"));
            }
        }
        if self.cancelled() {
            return Ok(());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = UpdatePhase::Downloading;
            inner.message = "Downloading the update.".into();
        }
        let data_dir = self.inner.lock().unwrap().data_dir.clone();
        let downloaded = download_verified_update(&data_dir, || self.cancelled());
        if self.cancelled() {
            if let Ok((_, installer_path)) = downloaded {
                let _ = fs::remove_file(installer_path);
            }
            return Ok(());
        }
        let (manifest, installer_path) = downloaded?;
        self.coordinator_hold(true);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = UpdatePhase::WaitingForUnit;
            inner.message = "Waiting for the current work to finish.".into();
        }
        if let Err(err) = wait_for_idle(
            || self.inner.lock().unwrap().coordinator.has_active_unit(),
            || self.cancelled(),
            Duration::from_secs(wait_timeout_secs()),
        ) {
            self.coordinator_hold(false);
            if self.cancelled() {
                return Ok(());
            }
            return Err(err);
        }
        if self.cancelled() {
            self.coordinator_hold(false);
            return Ok(());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.phase = UpdatePhase::Installing;
            inner.message = "Installing the update. Pale Blue Dot will reopen when this finishes.".into();
        }
        if dry_run() {
            let mut inner = self.inner.lock().unwrap();
            inner.state.applied_sha256 = Some(manifest.sha256.clone());
            inner.state.applied_commit = Some(manifest.commit.clone());
            inner.state.consecutive_failures = 0;
            inner.state.last_error = None;
            save_state(&inner.data_dir, &inner.state)?;
            inner.coordinator.set_update_hold(false);
            inner.phase = UpdatePhase::Installing;
            inner.message = "Dry-run install ready.".into();
            return Ok(());
        }
        spawn_detached_updater(&installer_path, &manifest, &data_dir)?;
        append_updater_log(
            &data_dir,
            "signaled desktop quit; runner exiting so the updater can install",
        );
        signal_desktop_quit();
        thread::sleep(Duration::from_millis(400));
        std::process::exit(0);
    }

    fn cancelled(&self) -> bool {
        self.inner.lock().unwrap().cancel_requested
    }

    fn coordinator_hold(&self, hold: bool) {
        self.inner.lock().unwrap().coordinator.set_update_hold(hold);
    }

    fn record_failure(&self, error: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.coordinator.set_update_hold(false);
        inner.state.consecutive_failures = inner.state.consecutive_failures.saturating_add(1);
        let delay = backoff_delay(inner.state.consecutive_failures);
        inner.state.backoff_until_ms = now_ms().saturating_add(delay.as_millis() as u64);
        inner.state.last_error = Some(error.to_string());
        inner.phase = UpdatePhase::Error;
        inner.message = format!("Update failed: {error}");
        let _ = save_state(&inner.data_dir, &inner.state);
        eprintln!("client update error: {error}");
    }
}

impl UpdateInner {
    fn status_json(&self) -> Value {
        json!({
            "phase": self.phase.as_str(),
            "label": self.phase.label(),
            "message": self.message,
            "currentVersion": self.identity.version,
            "currentCommit": self.identity.commit,
            "currentSha256": self.state.applied_sha256,
            "availableVersion": self.remote.as_ref().map(|m| m.version.clone()),
            "availableCommit": self.remote.as_ref().map(|m| m.commit.clone()),
            "availableSha256": self.remote.as_ref().map(|m| m.sha256.clone()),
            "autoUpdate": self.state.auto_update && !auto_update_env_blocked(),
            "autoUpdateConfigured": self.state.auto_update,
            "installed": installed(),
            "offline": offline(),
            "error": self.state.last_error,
            "lastCheckAt": self.state.last_check_at,
            "backoffUntilMs": self.state.backoff_until_ms,
            "consecutiveFailures": self.state.consecutive_failures,
        })
    }
}

pub fn parse_manifest(bytes: &[u8]) -> Result<UpdateManifest> {
    let manifest: UpdateManifest = serde_json::from_slice(bytes)?;
    if manifest.version.trim().is_empty() {
        return Err(anyhow!("update manifest is missing version"));
    }
    if manifest.commit.trim().is_empty() {
        return Err(anyhow!("update manifest is missing commit"));
    }
    if manifest.url.trim().is_empty() {
        return Err(anyhow!("update manifest is missing url"));
    }
    if manifest.sha256.len() != 64 || !manifest.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(anyhow!("update manifest sha256 is invalid"));
    }
    if manifest.size == 0 || manifest.size > MAX_INSTALLER_BYTES {
        return Err(anyhow!("update manifest size is invalid"));
    }
    if !is_allowed_update_url(&manifest.url) {
        return Err(anyhow!(
            "update manifest url is not an allowed HTTPS GitHub release URL"
        ));
    }
    Ok(manifest)
}

pub fn is_allowed_update_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let local = host == "127.0.0.1" || host == "localhost";
    if local {
        return parsed.scheme() == "http" || parsed.scheme() == "https";
    }
    if parsed.scheme() != "https" {
        return false;
    }
    if host == "github.com" {
        return parsed
            .path()
            .to_ascii_lowercase()
            .starts_with("/pfaustino/pale-blue-dot/releases/");
    }
    allowed_github_asset_host(&host)
}

fn allowed_github_asset_host(host: &str) -> bool {
    host == "objects.githubusercontent.com"
        || host == "release-assets.githubusercontent.com"
        || host.ends_with(".githubusercontent.com")
}

pub fn verify_sha256(bytes: &[u8], expected: &str) -> Result<()> {
    let actual = sha256_hex(bytes);
    if actual.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err(anyhow!(
            "SHA-256 mismatch: expected {expected}, got {actual}"
        ))
    }
}

pub fn update_available(
    local: &LocalIdentity,
    applied_sha256: Option<&str>,
    remote: &UpdateManifest,
) -> bool {
    // A manual or silent reinstall updates client-identity.json immediately, while
    // client-update-state.json can still hold the previous applied SHA/commit.
    // Matching installed commits mean this build is already current.
    if local_commit_known(&local.commit)
        && local_commit_known(&remote.commit)
        && commits_match(&local.commit, &remote.commit)
    {
        return false;
    }
    if applied_sha256
        .map(|applied| applied.eq_ignore_ascii_case(&remote.sha256))
        .unwrap_or(false)
        && (commits_match(&local.commit, &remote.commit) || !local_commit_known(&local.commit))
    {
        return false;
    }
    if local_commit_known(&local.commit) && local_commit_known(&remote.commit) {
        return !commits_match(&local.commit, &remote.commit);
    }
    applied_sha256
        .map(|applied| !applied.eq_ignore_ascii_case(&remote.sha256))
        .unwrap_or(true)
}

pub fn backoff_delay(consecutive_failures: u32) -> Duration {
    let shift = consecutive_failures.saturating_sub(1).min(6);
    let secs = 60u64.saturating_mul(1u64 << shift).min(60 * 60);
    Duration::from_secs(secs.max(60))
}

pub fn wait_for_idle<F, C>(mut is_busy: F, mut cancelled: C, timeout: Duration) -> Result<()>
where
    F: FnMut() -> bool,
    C: FnMut() -> bool,
{
    let started = SystemTime::now();
    loop {
        if cancelled() {
            return Err(anyhow!("update cancelled"));
        }
        if !is_busy() {
            return Ok(());
        }
        if started.elapsed().unwrap_or(timeout) >= timeout {
            return Err(anyhow!(
                "timed out waiting for the active unit to finish before updating"
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn auto_update_allowed() -> bool {
    installed() && !offline() && !no_auto_update_env()
}

pub fn apply_block_reason() -> Option<String> {
    if !installed() {
        Some("Updates work in the installed Pale Blue Dot app.".into())
    } else if offline() {
        Some("This device is offline, so it cannot install an update.".into())
    } else {
        None
    }
}

fn auto_update_env_blocked() -> bool {
    !installed() || offline() || no_auto_update_env()
}

fn blocked_phase() -> UpdatePhase {
    if !installed() {
        UpdatePhase::NotInstalled
    } else if offline() {
        UpdatePhase::Offline
    } else {
        UpdatePhase::Disabled
    }
}

fn initial_phase(state: &UpdateState) -> UpdatePhase {
    if !installed() {
        UpdatePhase::NotInstalled
    } else if offline() {
        UpdatePhase::Offline
    } else if !state.auto_update || no_auto_update_env() {
        UpdatePhase::Disabled
    } else {
        UpdatePhase::Idle
    }
}

fn no_auto_update_env() -> bool {
    env_flag("PBD_NO_AUTO_UPDATE")
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).ok().as_deref() == Some("1")
}

fn dry_run() -> bool {
    env_flag("PBD_UPDATE_DRY_RUN")
}

fn manifest_url() -> String {
    std::env::var("PBD_UPDATE_MANIFEST_URL").unwrap_or_else(|_| DEFAULT_MANIFEST_URL.to_string())
}

fn startup_delay_ms() -> u64 {
    std::env::var("PBD_UPDATE_STARTUP_DELAY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(STARTUP_DELAY_MS)
}

fn check_interval_ms() -> u64 {
    std::env::var("PBD_UPDATE_INTERVAL_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(CHECK_INTERVAL_MS)
}

fn wait_timeout_secs() -> u64 {
    std::env::var("PBD_UPDATE_WAIT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_WAIT_SECS)
}

pub fn fetch_manifest(url: &str) -> Result<UpdateManifest> {
    if !is_allowed_update_url(url) {
        return Err(anyhow!("refusing to fetch update manifest from {url}"));
    }
    let (bytes, final_url) = http_get(url)?;
    if !is_allowed_update_url(&final_url) {
        return Err(anyhow!(
            "update manifest redirected to a disallowed URL: {final_url}"
        ));
    }
    parse_manifest(&bytes)
}

pub fn fetch_manifest_with_retry(url: &str) -> Result<UpdateManifest> {
    retry_update_step(|| fetch_manifest(url), || false)
}

pub fn download_and_verify(manifest: &UpdateManifest, data_dir: &Path) -> Result<PathBuf> {
    if !is_allowed_update_url(&manifest.url) {
        return Err(anyhow!(
            "refusing to download installer from {}",
            manifest.url
        ));
    }
    let (bytes, final_url) = http_get(&manifest.url)?;
    if !is_allowed_update_url(&final_url) {
        return Err(anyhow!(
            "installer download redirected to a disallowed URL: {final_url}"
        ));
    }
    if bytes.len() as u64 != manifest.size {
        return Err(anyhow!(
            "installer size mismatch: expected {}, got {}",
            manifest.size,
            bytes.len()
        ));
    }
    verify_sha256(&bytes, &manifest.sha256)?;
    let dir = data_dir.join("updates");
    fs::create_dir_all(&dir)?;
    let path = dir.join(INSTALLER_NAME);
    fs::write(&path, &bytes)?;
    verify_sha256(&fs::read(&path)?, &manifest.sha256)?;
    Ok(path)
}

pub fn download_verified_update<C>(data_dir: &Path, mut cancelled: C) -> Result<(UpdateManifest, PathBuf)>
where
    C: FnMut() -> bool,
{
    retry_update_step(
        || {
            let manifest = fetch_manifest(&manifest_url())?;
            let path = download_and_verify(&manifest, data_dir)?;
            Ok((manifest, path))
        },
        &mut cancelled,
    )
}

pub fn is_retryable_update_error(error: &str) -> bool {
    let text = error.to_ascii_lowercase();
    text.contains("http 404")
        || text.contains("http 408")
        || text.contains("http 409")
        || text.contains("http 425")
        || text.contains("http 429")
        || text.contains("http 500")
        || text.contains("http 502")
        || text.contains("http 503")
        || text.contains("http 504")
        || text.contains("sha-256 mismatch")
        || text.contains("size mismatch")
        || text.contains("timed out")
        || text.contains("timeout")
        || text.contains("connection")
        || text.contains("error sending request")
}

fn retry_update_step<T, F, C>(mut op: F, mut cancelled: C) -> Result<T>
where
    F: FnMut() -> Result<T>,
    C: FnMut() -> bool,
{
    let attempts = download_attempts();
    let mut last_error = None;
    for attempt in 1..=attempts {
        if cancelled() {
            return Err(anyhow!("update cancelled"));
        }
        match op() {
            Ok(value) => return Ok(value),
            Err(err) => {
                let message = err.to_string();
                let retry = attempt < attempts && is_retryable_update_error(&message);
                last_error = Some(err);
                if !retry {
                    break;
                }
                thread::sleep(download_retry_delay(attempt));
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow!("update download failed")))
}

fn download_attempts() -> u32 {
    std::env::var("PBD_UPDATE_DOWNLOAD_ATTEMPTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DOWNLOAD_ATTEMPTS)
}

fn download_retry_delay(attempt: u32) -> Duration {
    let base = std::env::var("PBD_UPDATE_DOWNLOAD_RETRY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DOWNLOAD_RETRY_MS);
    let shift = attempt.saturating_sub(1).min(3);
    Duration::from_millis(base.saturating_mul(1u64 << shift).min(base.saturating_mul(8)))
}

fn http_get(url: &str) -> Result<(Vec<u8>, String)> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("PaleBlueDotRunner/0.1")
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()?;
    let response = client.get(url).send()?;
    let final_url = response.url().to_string();
    if !response.status().is_success() {
        return Err(anyhow!("HTTP {} for {url}", response.status()));
    }
    let bytes = response.bytes()?.to_vec();
    if bytes.len() as u64 > MAX_INSTALLER_BYTES {
        return Err(anyhow!("download exceeded the maximum installer size"));
    }
    Ok((bytes, final_url))
}

pub fn read_local_identity() -> LocalIdentity {
    if let Ok(commit) = std::env::var("PBD_CLIENT_COMMIT") {
        if !commit.trim().is_empty() {
            return LocalIdentity {
                version: env!("CARGO_PKG_VERSION").into(),
                commit,
                sha256: std::env::var("PBD_CLIENT_SHA256").ok(),
            };
        }
    }
    if let Some(identity) = read_identity_file() {
        return identity;
    }
    LocalIdentity {
        version: env!("CARGO_PKG_VERSION").into(),
        commit: option_env!("PBD_GIT_SHA").unwrap_or("unknown").to_string(),
        sha256: None,
    }
}

fn read_identity_file() -> Option<LocalIdentity> {
    for dir in identity_dirs() {
        let path = dir.join("client-identity.json");
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(identity) = serde_json::from_str::<LocalIdentity>(&text) {
                if !identity.commit.trim().is_empty() {
                    return Some(identity);
                }
            }
        }
    }
    None
}

fn identity_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dir) = std::env::var("PBD_INSTALL_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
        }
    }
    dirs
}

fn load_state(data_dir: &Path) -> UpdateState {
    let path = data_dir.join("client-update-state.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_state(data_dir: &Path, state: &UpdateState) -> Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = data_dir.join("client-update-state.json");
    let tmp = data_dir.join("client-update-state.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

pub fn record_applied_update(data_dir: &Path, sha256: &str, commit: &str) -> Result<()> {
    let mut state = load_state(data_dir);
    state.applied_sha256 = Some(sha256.to_ascii_lowercase());
    state.applied_commit = Some(commit.to_string());
    state.consecutive_failures = 0;
    state.backoff_until_ms = 0;
    state.last_error = None;
    save_state(data_dir, &state)
}

fn commits_match(local: &str, remote: &str) -> bool {
    let local = local.trim();
    let remote = remote.trim();
    if local.is_empty() || remote.is_empty() {
        return false;
    }
    local.eq_ignore_ascii_case(remote) || local.starts_with(remote) || remote.starts_with(local)
}

fn local_commit_known(commit: &str) -> bool {
    let commit = commit.trim();
    !commit.is_empty() && commit != "unknown"
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn windows_updater_creation_flags(breakaway_from_job: bool) -> u32 {
    let mut flags =
        WINDOWS_DETACHED_PROCESS | WINDOWS_CREATE_NEW_PROCESS_GROUP | WINDOWS_CREATE_NO_WINDOW;
    if breakaway_from_job {
        flags |= WINDOWS_CREATE_BREAKAWAY_FROM_JOB;
    }
    flags
}

pub fn updater_log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("updates").join("updater.log")
}

pub fn append_updater_log(data_dir: &Path, message: &str) {
    let dir = data_dir.join("updates");
    let _ = fs::create_dir_all(&dir);
    let path = updater_log_path(data_dir);
    if fs::metadata(&path)
        .map(|meta| meta.len() >= UPDATER_LOG_MAX_BYTES)
        .unwrap_or(false)
    {
        let rotated = dir.join("updater.log.1");
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(&path, rotated);
    }
    let line = format!("{} {}\n", chrono::Utc::now().to_rfc3339(), message);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn data_dir_for_update(installer: &Path) -> PathBuf {
    if let Ok(dir) = std::env::var("PBD_DATA_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(parent) = installer.parent() {
        if parent.file_name().and_then(|name| name.to_str()) == Some("updates") {
            if let Some(data_dir) = parent.parent() {
                return data_dir.to_path_buf();
            }
        }
    }
    resolve_data_dir()
}

fn helper_source_exe() -> Result<PathBuf> {
    if let Ok(path) = std::env::var("PBD_RUNNER_EXE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
    }
    let current = std::env::current_exe()?;
    if is_runner_or_updater_exe(&current) {
        return Ok(current);
    }
    if let Some(dir) = current.parent() {
        for name in ["pale-blue-dot-rs.exe", "pale-blue-dot-rs"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        if let Some(parent) = dir.parent() {
            for name in ["pale-blue-dot-rs.exe", "pale-blue-dot-rs"] {
                let candidate = parent.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Ok(current)
}

fn is_runner_or_updater_exe(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.contains("pale-blue-dot-rs") || name.contains(UPDATER_HELPER_STEM)
}

fn is_updater_process_name(value: &str) -> bool {
    value.to_ascii_lowercase().contains(UPDATER_HELPER_STEM)
}

pub fn configure_detached_command(cmd: &mut Command) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                if libc_setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_updater_creation_flags(true));
    }
}

pub fn spawn_detached_command(cmd: &mut Command) -> Result<Child> {
    configure_detached_command(cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        match cmd.spawn() {
            Ok(child) => Ok(child),
            Err(_) => {
                cmd.creation_flags(windows_updater_creation_flags(false));
                Ok(cmd.spawn()?)
            }
        }
    }
    #[cfg(not(windows))]
    {
        Ok(cmd.spawn()?)
    }
}

#[cfg(unix)]
fn libc_setsid() -> i32 {
    extern "C" {
        fn setsid() -> i32;
    }
    unsafe { setsid() }
}

fn find_desktop_pid() -> Option<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Never),
    );
    sys.processes().iter().find_map(|(pid, process)| {
        let name = process.name().to_string_lossy().to_ascii_lowercase();
        let exe = process
            .exe()
            .map(|path| path.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if name == "palebluedot.exe" || name == "palebluedot" || exe.ends_with("/palebluedot.exe") {
            Some(pid.as_u32())
        } else {
            None
        }
    })
}

pub fn spawn_detached_updater(
    installer: &Path,
    manifest: &UpdateManifest,
    data_dir: &Path,
) -> Result<()> {
    let source = helper_source_exe()?;
    let helper_dir = installer
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    fs::create_dir_all(&helper_dir)?;
    let helper_name = if cfg!(windows) {
        "pale-blue-dot-updater.exe"
    } else {
        "pale-blue-dot-updater"
    };
    let helper = helper_dir.join(helper_name);
    fs::copy(&source, &helper)?;
    let install_dir = detect_install_dir();
    let relaunch = install_dir.join("PaleBlueDot.exe");
    let runner_pid = std::process::id();
    let desktop_pid = find_desktop_pid();
    append_updater_log(
        data_dir,
        &format!(
            "spawn updater helper={} source={} installer={} runner_pid={} desktop_pid={:?} flags=0x{:08x}",
            helper.display(),
            source.display(),
            installer.display(),
            runner_pid,
            desktop_pid,
            windows_updater_creation_flags(true)
        ),
    );
    let mut cmd = Command::new(&helper);
    cmd.arg("apply-update")
        .arg("--installer")
        .arg(installer)
        .arg("--sha256")
        .arg(&manifest.sha256)
        .arg("--commit")
        .arg(&manifest.commit)
        .arg("--install-dir")
        .arg(&install_dir)
        .arg("--relaunch")
        .arg(&relaunch)
        .arg("--runner-pid")
        .arg(runner_pid.to_string())
        .arg("--data-dir")
        .arg(data_dir);
    if let Some(pid) = desktop_pid {
        cmd.arg("--desktop-pid").arg(pid.to_string());
    }
    match spawn_detached_command(&mut cmd) {
        Ok(child) => {
            append_updater_log(
                data_dir,
                &format!(
                    "spawned updater pid={} installer={}",
                    child.id(),
                    installer.display()
                ),
            );
            Ok(())
        }
        Err(err) => {
            append_updater_log(data_dir, &format!("error: failed to spawn updater: {err}"));
            Err(err)
        }
    }
}

pub fn detect_install_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("PBD_INSTALL_DIR") {
        return PathBuf::from(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("PaleBlueDot.exe").is_file() || dir.join("client-identity.json").is_file() {
                return dir.to_path_buf();
            }
        }
    }
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(base).join("Programs").join("PaleBlueDot");
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn apply_update(
    installer: &Path,
    sha256: &str,
    commit: &str,
    install_dir: &Path,
    relaunch: &Path,
    runner_pid: Option<u32>,
    desktop_pid: Option<u32>,
) -> Result<()> {
    let data_dir = data_dir_for_update(installer);
    append_updater_log(
        &data_dir,
        &format!(
            "updater start pid={} installer={} sha256={} commit={} install_dir={} relaunch={} runner_pid={:?} desktop_pid={:?}",
            std::process::id(),
            installer.display(),
            sha256,
            commit,
            install_dir.display(),
            relaunch.display(),
            runner_pid,
            desktop_pid
        ),
    );
    match apply_update_inner(
        installer,
        sha256,
        commit,
        install_dir,
        relaunch,
        runner_pid,
        desktop_pid,
        &data_dir,
    ) {
        Ok(()) => {
            append_updater_log(&data_dir, "updater finished successfully");
            Ok(())
        }
        Err(err) => {
            append_updater_log(&data_dir, &format!("error: {err}"));
            Err(err)
        }
    }
}

fn apply_update_inner(
    installer: &Path,
    sha256: &str,
    commit: &str,
    install_dir: &Path,
    relaunch: &Path,
    runner_pid: Option<u32>,
    desktop_pid: Option<u32>,
    data_dir: &Path,
) -> Result<()> {
    let bytes = fs::read(installer)?;
    verify_sha256(&bytes, sha256)?;
    append_updater_log(
        data_dir,
        &format!(
            "waiting for parent/desktop exit runner_pid={runner_pid:?} desktop_pid={desktop_pid:?}"
        ),
    );
    wait_for_runner_exit(runner_pid, Duration::from_secs(20), data_dir);
    wait_for_desktop_exit(desktop_pid, install_dir, Duration::from_secs(20), data_dir);
    stop_install_dir_processes(install_dir, data_dir);
    wait_until_install_dir_unlocked(install_dir, Duration::from_secs(20));
    let inno_log = data_dir.join("updates").join("inno-setup.log");
    append_updater_log(
        data_dir,
        &format!(
            "invoking installer {} /VERYSILENT /SUPPRESSMSGBOXES /NORESTART log={}",
            installer.display(),
            inno_log.display()
        ),
    );
    let status = run_installer(installer, &inno_log)?;
    append_updater_log(
        data_dir,
        &format!("installer exit code {}", status.code().unwrap_or(-1)),
    );
    if !status.success() {
        append_updater_log(data_dir, "installer failed; attempting relaunch");
        let _ = relaunch_app(relaunch, data_dir);
        return Err(anyhow!(
            "installer exited with status {}",
            status.code().unwrap_or(-1)
        ));
    }
    record_applied_update(data_dir, sha256, commit)?;
    relaunch_app(relaunch, data_dir)?;
    Ok(())
}

fn run_installer(installer: &Path, inno_log: &Path) -> Result<std::process::ExitStatus> {
    let ext = installer
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    let mut cmd =
        if cfg!(windows) && (ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat")) {
            let mut cmd = Command::new("cmd");
            cmd.arg("/C").arg(installer);
            cmd
        } else {
            Command::new(installer)
        };
    if ext.eq_ignore_ascii_case("exe") {
        cmd.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
        cmd.arg(format!("/LOG={}", inno_log.display()));
    }
    Ok(cmd.status()?)
}

pub fn desktop_already_running() -> bool {
    find_desktop_pid().is_some()
}

fn relaunch_app(relaunch: &Path, data_dir: &Path) -> Result<()> {
    append_updater_log(
        data_dir,
        &format!("relaunch attempt path={}", relaunch.display()),
    );
    if !relaunch.is_file() {
        append_updater_log(
            data_dir,
            &format!("relaunch skipped; {} is not present", relaunch.display()),
        );
        return Ok(());
    }
    if desktop_already_running() {
        append_updater_log(
            data_dir,
            "relaunch skipped; PaleBlueDot.exe is already running",
        );
        return Ok(());
    }
    let mut cmd = Command::new(relaunch);
    match spawn_detached_command(&mut cmd) {
        Ok(child) => {
            append_updater_log(
                data_dir,
                &format!(
                    "relaunch spawned pid={} path={}",
                    child.id(),
                    relaunch.display()
                ),
            );
            Ok(())
        }
        Err(err) => {
            append_updater_log(data_dir, &format!("error: relaunch failed: {err}"));
            Err(err)
        }
    }
}

fn wait_for_runner_exit(pid: Option<u32>, timeout: Duration, data_dir: &Path) {
    let Some(pid) = pid else {
        append_updater_log(data_dir, "no runner pid supplied; skipping runner wait");
        return;
    };
    append_updater_log(data_dir, &format!("waiting for runner pid {pid} to exit"));
    let started = SystemTime::now();
    while crate::lock::process_is_runner(pid) {
        if started.elapsed().unwrap_or(timeout) >= timeout {
            append_updater_log(
                data_dir,
                &format!("timed out waiting for runner pid {pid} to exit"),
            );
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    append_updater_log(data_dir, &format!("runner pid {pid} wait complete"));
}

fn wait_for_desktop_exit(
    desktop_pid: Option<u32>,
    install_dir: &Path,
    timeout: Duration,
    data_dir: &Path,
) {
    append_updater_log(
        data_dir,
        &format!(
            "waiting for desktop exit desktop_pid={desktop_pid:?} install_dir={}",
            install_dir.display()
        ),
    );
    let started = SystemTime::now();
    loop {
        let desktop_pid_alive = desktop_pid.map(pid_is_desktop).unwrap_or(false);
        let desktop_running = desktop_process_running(install_dir);
        if !desktop_pid_alive && !desktop_running {
            break;
        }
        if started.elapsed().unwrap_or(timeout) >= timeout {
            append_updater_log(data_dir, "timed out waiting for PaleBlueDot.exe to exit");
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    append_updater_log(data_dir, "desktop wait complete");
}

fn pid_is_desktop(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
        ProcessRefreshKind::new().with_exe(UpdateKind::Always),
    );
    let Some(process) = sys.process(Pid::from_u32(pid)) else {
        return false;
    };
    let name = process.name().to_string_lossy().to_ascii_lowercase();
    let exe = process
        .exe()
        .map(|path| path.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    name.contains("palebluedot") || exe.contains("palebluedot")
}

fn desktop_process_running(install_dir: &Path) -> bool {
    processes_in_install_dir(install_dir)
        .into_iter()
        .any(|(_, name, exe, _)| name.contains("palebluedot") || exe.contains("palebluedot.exe"))
}

fn wait_until_install_dir_unlocked(install_dir: &Path, timeout: Duration) {
    let started = SystemTime::now();
    while install_dir_busy(install_dir) {
        if started.elapsed().unwrap_or(timeout) >= timeout {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn processes_in_install_dir(install_dir: &Path) -> Vec<(u32, String, String, String)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        ProcessRefreshKind::new()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    let install = normalize_path(install_dir);
    sys.processes()
        .iter()
        .filter_map(|(pid, process)| {
            let exe = process.exe()?;
            let path = normalize_path(exe);
            if path.starts_with(&install) {
                let name = process.name().to_string_lossy().to_ascii_lowercase();
                let cmd = process
                    .cmd()
                    .iter()
                    .map(|part| part.to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                Some((pid.as_u32(), name, path, cmd))
            } else {
                None
            }
        })
        .collect()
}

pub fn is_non_default_runner_cmd(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    if let Some(port) = runner_port_from_cmd(&lower) {
        return port != DEFAULT_RUNNER_PORT;
    }
    false
}

fn runner_port_from_cmd(cmd: &str) -> Option<u16> {
    let markers = ["--port ", "--port=", "-p "];
    for marker in markers {
        if let Some(index) = cmd.find(marker) {
            let rest = cmd[index + marker.len()..].trim_start();
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(port) = digits.parse::<u16>() {
                return Some(port);
            }
        }
    }
    None
}

fn install_dir_busy(install_dir: &Path) -> bool {
    processes_in_install_dir(install_dir)
        .into_iter()
        .any(|(pid, name, exe, cmd)| {
            pid != std::process::id()
                && !is_updater_process_name(&name)
                && !is_updater_process_name(&exe)
                && !is_non_default_runner_cmd(&cmd)
        })
}

fn stop_install_dir_processes(install_dir: &Path, data_dir: &Path) {
    for (pid, name, exe, cmd) in processes_in_install_dir(install_dir) {
        if pid == std::process::id()
            || is_updater_process_name(&name)
            || is_updater_process_name(&exe)
        {
            continue;
        }
        if is_non_default_runner_cmd(&cmd) {
            append_updater_log(
                data_dir,
                &format!(
                    "leaving non-default runner pid={pid} name={name} for its own scheduler"
                ),
            );
            continue;
        }
        append_updater_log(
            data_dir,
            &format!("stopping leftover install-dir process pid={pid} name={name}"),
        );
        let _ = Command::new(if cfg!(windows) { "taskkill" } else { "kill" })
            .args(if cfg!(windows) {
                vec!["/PID".into(), pid.to_string(), "/F".into()]
            } else {
                vec!["-TERM".into(), pid.to_string()]
            })
            .status();
    }
    let lock_path = data_dir.join("runner.lock");
    if lock_path.is_file() {
        if let Ok(text) = fs::read_to_string(&lock_path) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if let Some(pid) = value.get("pid").and_then(|v| v.as_u64()) {
                    if !crate::lock::process_is_runner(pid as u32) {
                        let _ = fs::remove_file(&lock_path);
                    }
                }
            }
        }
    }
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

pub fn signal_desktop_quit() {
    #[cfg(windows)]
    {
        windows_set_event(DESKTOP_QUIT_EVENT);
    }
}

#[cfg(windows)]
fn windows_set_event(name: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    type Handle = *mut std::ffi::c_void;
    extern "system" {
        fn CreateEventW(
            attrs: *mut std::ffi::c_void,
            manual_reset: i32,
            initial: i32,
            name: *const u16,
        ) -> Handle;
        fn SetEvent(handle: Handle) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }
    let wide: Vec<u16> = OsStr::new(name).encode_wide().chain(Some(0)).collect();
    unsafe {
        let handle = CreateEventW(std::ptr::null_mut(), 0, 0, wide.as_ptr());
        if !handle.is_null() {
            SetEvent(handle);
            CloseHandle(handle);
        }
    }
}
