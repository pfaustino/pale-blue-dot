use crate::boinc::{ensure_workload_bundle, read_shader, WAITING};
use crate::canonical::hash_result;
use crate::catalog::{
    expansion_slices, max_tier, records_spec, slice_at, slices_for, tier_label, tier_mission,
    unit_labels,
};
use crate::dataset_cache;
use crate::gpu::{bytes_from_i32, global_gpu, gpu_snapshot, i32_from_bytes};
use crate::hardware::{detect_gpus, hardware_profile};
use crate::jobs::{finish_job, prepare_job};
use crate::kernels;
use crate::ledger::Ledger;
use crate::paths::{offline, resolve_data_dir};
use crate::power::{self, ActivityOverride, PowerSettings};
use crate::progress;
use crate::project::{self, cause_by_id, default_cause_id, normalize_cause, rollover_order};
use crate::remote::{coordinator_base, LeaseGuard, RemoteClient, RemoteError};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

const POSTED_USD_PER_HOUR: f64 = 0.2;
const CRUNCHER_SHARE: f64 = 0.85;
const CREDIT_USD: f64 = 0.001;
/// Recent units kept in `/api/status`. Open work is always included.
const STATUS_UNIT_LIMIT: usize = 80;
const STATUS_LEDGER_LIMIT: usize = 100;
const UNITS_PAGE_MAX: usize = 200;

#[derive(Clone)]
pub struct Coordinator {
    inner: Arc<Mutex<Inner>>,
    status_cache: Arc<RwLock<Value>>,
    paused: Arc<AtomicBool>,
    benchmark_hold: Arc<AtomicBool>,
    backfill_cursor: Arc<AtomicUsize>,
    backfill_backoff_until_ms: Arc<AtomicUsize>,
}

struct Inner {
    data_dir: PathBuf,
    ledger: Ledger,
    units: Vec<Value>,
    research_cause: String,
    continuous: bool,
    paused: bool,
    preference: String,
    cause_cursors: HashMap<String, usize>,
    catalog_complete: HashMap<String, bool>,
    cause_tiers: HashMap<String, u32>,
    expanded_slices: HashMap<String, Vec<Value>>,
    logs: Vec<Value>,
    project_dir: Option<PathBuf>,
    boinc_waiting: bool,
    boinc_error: Option<String>,
    active: Option<Value>,
    hardware: Value,
    remote: Option<RemoteClient>,
    coordinator_url: Option<String>,
    coordinator_connected: bool,
    coordinator_status: String,
    verification_status: String,
    registered_cause: Option<String>,
    allow_cause_switch: bool,
    bundle_sha256: String,
    bundle_generation: u64,
    coordinator_stats: Option<Value>,
    quorum_cursor: usize,
    consecutive_download_failures: u32,
    update_hold: bool,
    storage_hold: bool,
    last_heartbeat_ms: u64,
    leased_unit_id: Option<String>,
    power_settings: PowerSettings,
}

impl Coordinator {
    pub fn new(data_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&data_dir)?;
        fs::create_dir_all(data_dir.join("results"))?;
        let ledger = Ledger::open(&data_dir.join("ledger.jsonl"))?;
        let mut inner = Inner {
            data_dir,
            ledger,
            units: Vec::new(),
            research_cause: std::env::var("PBD_RESEARCH_CAUSE").unwrap_or_default(),
            continuous: std::env::var("PBD_CONTINUOUS").ok().as_deref() != Some("0"),
            paused: false,
            preference: std::env::var("PBD_COMPUTE_LANE").unwrap_or_else(|_| "auto".into()),
            cause_cursors: HashMap::new(),
            catalog_complete: HashMap::new(),
            cause_tiers: HashMap::new(),
            expanded_slices: HashMap::new(),
            logs: Vec::new(),
            project_dir: None,
            boinc_waiting: true,
            boinc_error: None,
            active: None,
            hardware: hardware_profile(),
            remote: None,
            coordinator_url: None,
            coordinator_connected: false,
            coordinator_status: "Looking for a coordinator.".into(),
            verification_status:
                "Results are checked on this machine until a coordinator is configured.".into(),
            registered_cause: None,
            allow_cause_switch: false,
            bundle_sha256: String::new(),
            bundle_generation: 0,
            coordinator_stats: None,
            quorum_cursor: 0,
            consecutive_download_failures: 0,
            update_hold: false,
            storage_hold: false,
            last_heartbeat_ms: 0,
            leased_unit_id: None,
            power_settings: PowerSettings::from_json(&json!({})),
        };
        inner.load_state();
        power::apply_settings(inner.power_settings.clone());
        inner.remember_configured_coordinator();
        if inner.ledger.entries.is_empty() {
            inner.ledger.append(
                "ledger_opened",
                json!({"coordinator": "local-pilot-rs", "experimentId": "heat-diffusion-sweep"}),
            )?;
        }
        let paused = inner.paused;
        crate::device_bench::bind_data_dir(&inner.data_dir);
        let coordinator = Self {
            inner: Arc::new(Mutex::new(inner)),
            status_cache: Arc::new(RwLock::new(json!({}))),
            paused: Arc::new(AtomicBool::new(paused)),
            benchmark_hold: Arc::new(AtomicBool::new(false)),
            backfill_cursor: Arc::new(AtomicUsize::new(0)),
            backfill_backoff_until_ms: Arc::new(AtomicUsize::new(0)),
        };
        coordinator.note_supervisor_restart();
        {
            let inner = coordinator.lock_inner();
            dataset_cache::protect_units(&inner.data_dir, &inner.units);
            let _ = dataset_cache::maintain(&inner.data_dir, 0);
            inner.cleanup_finished_cause_datasets();
        }
        let _ = coordinator.status();
        Ok(coordinator)
    }

    pub fn from_env() -> Result<Self> {
        Self::new(resolve_data_dir())
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn note_supervisor_restart(&self) {
        let data_dir = self.lock_inner().data_dir.clone();
        if let Some(notice) = read_supervisor_notice(&data_dir) {
            if let Some(message) = notice.get("message").and_then(|v| v.as_str()) {
                let mut inner = self.lock_inner();
                inner.push_log(message);
                inner.coordinator_status = message.to_string();
            }
        }
    }

    pub fn status(&self) -> Value {
        let (wgpu_ready, adapter) = gpu_snapshot();
        let (gpu, gpus) = detect_gpus(adapter.as_deref());
        let mut value = match self.inner.try_lock() {
            Ok(inner) => {
                let value = inner.status(wgpu_ready, gpu, gpus);
                if let Ok(mut cache) = self.status_cache.write() {
                    *cache = value.clone();
                }
                value
            }
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                let inner = poisoned.into_inner();
                let value = inner.status(wgpu_ready, gpu, gpus);
                if let Ok(mut cache) = self.status_cache.write() {
                    *cache = value.clone();
                }
                value
            }
            Err(std::sync::TryLockError::WouldBlock) => self
                .status_cache
                .read()
                .map(|cached| cached.clone())
                .unwrap_or_else(|_| json!({})),
        };
        self.overlay_live_controls(&mut value);
        value
    }

    /// Fast snapshot for Pause / Unpause / Stop lending. Avoids GPU probing and
    /// does not wait for the compute lock.
    pub fn control_status(&self) -> Value {
        let cached = self
            .status_cache
            .read()
            .map(|cached| cached.clone())
            .unwrap_or_else(|_| json!({}));
        let mut value = if cached.as_object().map(|map| map.is_empty()).unwrap_or(true) {
            self.status()
        } else {
            cached
        };
        self.overlay_live_controls(&mut value);
        value
    }

    fn overlay_live_controls(&self, value: &mut Value) {
        let Some(map) = value.as_object_mut() else {
            return;
        };
        map.insert("paused".into(), json!(self.paused.load(Ordering::Relaxed)));
        map.insert("power".into(), power::status_json());
        map.insert("deviceBenchmark".into(), crate::device_bench::snapshot());
    }

    fn patch_status_cache_controls(&self) {
        if let Ok(mut cache) = self.status_cache.write() {
            self.overlay_live_controls(&mut cache);
        }
    }

    fn apply_activity_progress(&self) {
        if self.paused.load(Ordering::Relaxed) {
            progress::set_paused(true);
            return;
        }
        let decision = power::refresh();
        if decision.work_allowed() {
            progress::clear_activity_hold();
        } else {
            power::set_useful_work(false);
            progress::set_activity_hold(decision.hold.message());
        }
    }

    fn try_lock_inner(&self) -> Option<std::sync::MutexGuard<'_, Inner>> {
        match self.inner.try_lock() {
            Ok(inner) => Some(inner),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    /// Hold the coordinator mutex so tests can prove control endpoints stay fast.
    #[doc(hidden)]
    pub fn hold_inner_for_tests(&self, started: Arc<AtomicBool>, release: Arc<AtomicBool>) {
        let _guard = self.lock_inner();
        started.store(true, Ordering::SeqCst);
        while !release.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub fn heartbeat_tick(&self) {
        let snapshot = {
            let inner = self.lock_inner();
            inner.remote.clone().map(|client| {
                (
                    client,
                    inner.research_cause.clone(),
                    inner.leased_unit_id.clone(),
                    inner.last_heartbeat_ms,
                    inner.preference.clone(),
                    inner.coordinator_connected,
                )
            })
        };
        if let Some((client, cause, leased, last_heartbeat_ms, preference, connected)) = snapshot {
            let now = now_ms();
            if connected
                && (last_heartbeat_ms == 0 || now.saturating_sub(last_heartbeat_ms) >= 30_000)
            {
                let (lane, gpu_name) = crate::remote::compute_lane_for_preference(&preference);
                if client
                    .register_with_compute(&cause, false, Some(&lane), gpu_name.as_deref())
                    .is_ok()
                {
                    if let Ok(mut inner) = self.inner.lock() {
                        inner.last_heartbeat_ms = now;
                    }
                }
            }
            if let Some(unit_id) = leased {
                let _ = client.renew(&unit_id);
            }
        }
        self.renew_active_remote_lease();
    }

    pub fn backfill_results(&self) -> Result<()> {
        let now = now_ms();
        if now < self.backfill_backoff_until_ms.load(Ordering::Relaxed) as u64 {
            return Ok(());
        }
        let snapshot = {
            let inner = self.lock_inner();
            if inner.paused || inner.update_hold || inner.storage_hold {
                return Ok(());
            }
            match inner.remote.clone() {
                Some(client) if inner.coordinator_connected => {
                    Some((client, inner.data_dir.clone()))
                }
                _ => None,
            }
        };
        let Some((client, data_dir)) = snapshot else {
            return Ok(());
        };
        let local = crate::result_upload::list_local_results(&data_dir);
        if local.is_empty() {
            return Ok(());
        }
        if self.backfill_cursor.load(Ordering::Relaxed) == 0 {
            let saved = crate::result_upload::load_backfill_cursor(&data_dir);
            if saved > 0 {
                self.backfill_cursor.store(saved, Ordering::Relaxed);
            }
        }
        let start = self.backfill_cursor.load(Ordering::Relaxed) % local.len();
        let batch_len = local.len().min(200);
        let mut batch = Vec::new();
        for offset in 0..batch_len {
            batch.push(local[(start + offset) % local.len()].0.clone());
        }
        let needed = match client.results_needed(&batch) {
            Ok(value) => value,
            Err(err) => {
                self.note_backfill_backoff(&err.to_string());
                let message = err.to_string();
                if message.contains("HTTP 404") {
                    return Ok(());
                }
                return Err(anyhow!(message));
            }
        };
        let wanted = needed
            .get("needed")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut uploaded = 0usize;
        let mut bytes_sent = 0usize;
        let budget = 256 * 1024;
        for row in wanted {
            if uploaded >= 8 || bytes_sent >= budget {
                break;
            }
            let Some(unit_id) = row.get("work_unit_id").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(expected) = row.get("verified_sha256").and_then(|v| v.as_str()) else {
                continue;
            };
            let path = data_dir.join("results").join(format!("{unit_id}.json"));
            let Ok(value) = crate::result_upload::load_result_file(&path) else {
                continue;
            };
            let Ok((digest, bytes)) =
                crate::result_upload::prepare_upload_matching(&value, expected)
            else {
                continue;
            };
            match client.upload_result(unit_id, &digest, &bytes) {
                Ok(_) => {
                    uploaded += 1;
                    bytes_sent += bytes.len();
                }
                Err(err) => {
                    let message = err.to_string();
                    self.note_backfill_backoff(&message);
                    let mut inner = self.lock_inner();
                    inner.push_log(&format!("{unit_id} result backfill failed: {message}"));
                    break;
                }
            }
        }
        let next = start + batch_len;
        self.backfill_cursor.store(next, Ordering::Relaxed);
        let _ = crate::result_upload::save_backfill_cursor(&data_dir, next % local.len().max(1));
        Ok(())
    }

    fn note_backfill_backoff(&self, message: &str) {
        if message.contains("HTTP 429")
            || message.contains("HTTP 500")
            || message.contains("HTTP 502")
            || message.contains("HTTP 503")
            || message.contains("HTTP 504")
        {
            let until = now_ms().saturating_add(15_000);
            self.backfill_backoff_until_ms
                .store(until as usize, Ordering::Relaxed);
        }
    }

    pub fn refresh_quorum(&self) -> Result<()> {
        self.refresh_quorum_batch(24)
    }

    pub fn refresh_quorum_batch(&self, limit: usize) -> Result<()> {
        let snapshot = {
            let mut inner = self.lock_inner();
            inner.quorum_snapshot(limit)
        };
        let Some((client, pending)) = snapshot else {
            return Ok(());
        };
        let mut updates = Vec::new();
        for (index, unit_id, sha, generation) in pending {
            match client.unit_status(&unit_id) {
                Ok(status) => updates.push((index, unit_id, sha, generation, Ok(status))),
                Err(err) => updates.push((index, unit_id, sha, generation, Err(err.to_string()))),
            }
        }
        let mut inner = self.lock_inner();
        inner.apply_quorum_updates(updates)?;
        inner.cleanup_finished_cause_datasets();
        drop(inner);
        // tick() is blocked inside a long download or compute, so the quorum
        // thread is what keeps the coordinator lease and last_seen fresh.
        self.renew_active_remote_lease();
        Ok(())
    }

    fn renew_active_remote_lease(&self) {
        let snapshot = {
            let Ok(inner) = self.inner.try_lock() else {
                return;
            };
            let Some(active) = inner.active.as_ref() else {
                return;
            };
            if active.get("role").and_then(|v| v.as_str()) != Some("compute") {
                return;
            }
            let Some(unit_id) = active
                .get("unitId")
                .and_then(|v| v.as_str())
                .map(|id| id.to_string())
            else {
                return;
            };
            inner.remote.clone().map(|client| (client, unit_id))
        };
        if let Some((client, unit_id)) = snapshot {
            let _ = client.renew(&unit_id);
        }
    }

    pub fn set_research_cause(&self, cause_id: &str) -> Result<Value> {
        let mut inner = self.lock_inner();
        inner.research_cause = normalize_cause(cause_id);
        inner.allow_cause_switch = true;
        inner.registered_cause = None;
        inner.save()?;
        let cause = cause_by_id(&inner.research_cause);
        let research_cause = inner.research_cause.clone();
        inner.ledger.append(
            "research_cause_updated",
            json!({
                "researchCause": research_cause,
                "researchLabel": cause.as_ref().map(|c| c.cause.clone()).unwrap_or_default(),
                "studyTitle": cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or_default(),
            }),
        )?;
        inner.push_log(&format!(
            "Research cause set to {}",
            cause.map(|c| c.cause).unwrap_or(research_cause)
        ));
        Ok(inner.status_now())
    }

    pub fn data_dir(&self) -> PathBuf {
        self.lock_inner().data_dir.clone()
    }

    pub fn has_active_unit(&self) -> bool {
        self.lock_inner().active.is_some()
    }

    pub fn start_device_benchmark(&self) -> Result<Value> {
        if self
            .benchmark_hold
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(anyhow!("A device test is already running."));
        }
        let data_dir = self.data_dir();
        let waiter = self.clone();
        let hold = self.benchmark_hold.clone();
        match crate::device_bench::start(
            data_dir,
            move || !waiter.has_active_unit(),
            move || hold.store(false, Ordering::SeqCst),
        ) {
            Ok(status) => Ok(status),
            Err(err) => {
                self.benchmark_hold.store(false, Ordering::SeqCst);
                Err(err)
            }
        }
    }

    pub fn cancel_device_benchmark(&self) -> Value {
        crate::device_bench::request_cancel()
    }

    pub fn device_benchmark_status(&self) -> Value {
        crate::device_bench::snapshot()
    }

    #[doc(hidden)]
    pub fn debug_set_active_unit(&self, active: bool) {
        let mut inner = self.lock_inner();
        inner.active = if active {
            Some(json!({"unitId": "update-wait-test"}))
        } else {
            None
        };
    }

    pub fn set_update_hold(&self, hold: bool) {
        self.lock_inner().update_hold = hold;
    }

    pub fn update_hold(&self) -> bool {
        self.lock_inner().update_hold
    }

    pub fn set_storage_hold(&self, hold: bool) {
        self.lock_inner().storage_hold = hold;
    }

    pub fn storage_hold(&self) -> bool {
        self.lock_inner().storage_hold
    }

    pub fn pause(&self) -> Value {
        self.paused.store(true, Ordering::Relaxed);
        power::set_user_paused(true);
        power::set_useful_work(false);
        progress::set_paused(true);
        if let Some(mut inner) = self.try_lock_inner() {
            inner.paused = true;
        }
        self.patch_status_cache_controls();
        self.control_status()
    }

    pub fn resume(&self) -> Value {
        self.paused.store(false, Ordering::Relaxed);
        power::set_user_paused(false);
        if let Some(mut inner) = self.try_lock_inner() {
            inner.paused = false;
        }
        self.apply_activity_progress();
        self.patch_status_cache_controls();
        self.control_status()
    }

    pub fn set_power_settings(&self, patch: &Value) -> Result<Value> {
        let mut inner = self.lock_inner();
        inner.power_settings.apply_patch(patch);
        inner.save()?;
        power::apply_settings(inner.power_settings.clone());
        inner.push_log("Power and comfort settings updated");
        Ok(inner.status_now())
    }

    /// Session-only Unpause/Pause. Does not change saved Power and comfort settings.
    pub fn set_activity_override(&self, mode: &str) -> Result<Value> {
        let Some(activity) = ActivityOverride::parse(mode) else {
            return Err(anyhow!("Choose Unpause, Pause, or automatic pause."));
        };
        power::set_activity_override(activity);
        self.apply_activity_progress();
        let log_line = match activity {
            ActivityOverride::Run => "Keeping work running while you use this computer",
            ActivityOverride::Hold => "Paused",
            ActivityOverride::Auto => "Automatic pause while using this computer is back on",
        };
        if let Some(mut inner) = self.try_lock_inner() {
            inner.push_log(log_line);
            if !self.paused.load(Ordering::Relaxed) {
                let decision = power::refresh();
                if !decision.work_allowed() {
                    inner.coordinator_status = decision.hold.message().to_string();
                }
            }
        } else {
            progress::push_event(log_line);
        }
        self.patch_status_cache_controls();
        Ok(self.control_status())
    }

    pub fn set_continuous(&self, enabled: bool) -> Result<Value> {
        let mut inner = self.lock_inner();
        inner.continuous = enabled;
        inner.save()?;
        inner
            .ledger
            .append("continuous_updated", json!({"continuous": enabled}))?;
        Ok(inner.status_now())
    }

    pub fn set_preference(&self, preference: &str) -> Result<Value> {
        let mut inner = self.lock_inner();
        inner.preference = match preference {
            "gpu" | "gpu-only" | "gpu_only" => "gpu".into(),
            "cpu" | "cpu-only" | "cpu_only" => "cpu".into(),
            _ => "auto".into(),
        };
        inner.save()?;
        Ok(inner.status_now())
    }

    pub fn queue_units(&self, count: usize) -> Result<Value> {
        let mut inner = self.lock_inner();
        let queued = inner.queue_units(count)?;
        Ok(json!({"queued": queued, "status": inner.status_now()}))
    }

    pub fn ledger_json(&self) -> Value {
        self.lock_inner().ledger.to_json()
    }

    pub fn units_page(&self, offset: usize, limit: usize) -> Value {
        let inner = self.lock_inner();
        inner.units_page(offset, limit)
    }

    pub fn ledger_csv(&self) -> String {
        self.lock_inner().ledger.to_csv()
    }

    pub fn read_result(&self, unit_id: &str) -> Option<Value> {
        let path = self
            .inner
            .lock()
            .unwrap()
            .data_dir
            .join("results")
            .join(format!("{unit_id}.json"));
        fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
    }

    pub fn read_shader_source(&self, id: &str) -> Option<String> {
        let inner = self.lock_inner();
        let dir = inner.project_dir.as_ref()?;
        read_shader(dir, id).ok().map(|(src, _)| src)
    }

    /// Load the workload bundle, register with the coordinator, and refresh
    /// catalog stats. Does not lease or compute. Returns false when workloads
    /// are not ready yet.
    fn sync_presence(&self, data_dir: &Path) -> Result<bool> {
        let bundle = ensure_workload_bundle(data_dir);
        let mut inner = self.lock_inner();
        match bundle {
            Ok(ready) => {
                inner.project_dir = Some(ready.project_dir.clone());
                inner.boinc_waiting = false;
                inner.boinc_error = None;
                inner.adopt_bundle_if_changed(&ready)?;
                inner.recover_interrupted_units();
                inner.requeue_download_failures()?;
                if ready.source.contains("coordinator-unavailable") {
                    inner.coordinator_status =
                        "The coordinator is temporarily unavailable, possibly during a deploy. Cached workloads are still loaded.".into();
                }
                if inner.research_cause.is_empty() {
                    inner.research_cause = normalize_cause(&default_cause_id());
                } else {
                    inner.research_cause = normalize_cause(&inner.research_cause);
                }
                inner.sync_remote()?;
                inner.heartbeat_remote();
                inner.sync_generation_from_coordinator();
                inner.drop_stale_remote_units();
                Ok(true)
            }
            Err(err) => {
                inner.boinc_waiting = true;
                inner.boinc_error = Some(err.to_string());
                inner.coordinator_connected = false;
                if coordinator_base().is_some() {
                    inner.coordinator_status =
                        "The coordinator is temporarily unavailable, possibly during a deploy. The runner will keep retrying.".into();
                    inner.verification_status =
                        "Cross-checking is paused until the coordinator is reachable again.".into();
                }
                inner.push_log(&format!("{WAITING}: {err}"));
                Ok(false)
            }
        }
    }

    pub fn tick(&self) -> Result<()> {
        let paused = self.paused.load(Ordering::Relaxed);
        power::set_user_paused(paused);
        let (update_hold, storage_hold, data_dir) = {
            let mut inner = self.lock_inner();
            inner.paused = paused;
            (
                inner.update_hold,
                inner.storage_hold,
                inner.data_dir.clone(),
            )
        };
        // Pause, activity hold, and Stop lending only block leasing and compute.
        // Registration, catalog/manifest fetch, and heartbeats still run so the
        // dashboard stays populated and the coordinator sees this device online.
        let workloads_ready = self.sync_presence(&data_dir)?;
        if paused {
            power::set_useful_work(false);
            progress::set_paused(true);
            return Ok(());
        }
        if update_hold {
            power::set_useful_work(false);
            progress::waiting_for_work("Waiting to install an update after this unit finishes.");
            return Ok(());
        }
        if storage_hold {
            power::set_useful_work(false);
            progress::waiting_for_work(
                "Waiting to change the download folder after this unit finishes.",
            );
            return Ok(());
        }
        if self.benchmark_hold.load(Ordering::Relaxed) {
            power::set_useful_work(false);
            progress::waiting_for_work("Waiting for the device test to finish.");
            return Ok(());
        }
        let decision = power::refresh();
        if !decision.work_allowed() {
            power::set_useful_work(false);
            progress::set_activity_hold(decision.hold.message());
            let mut inner = self.lock_inner();
            inner.renew_pending_remote_lease();
            inner.coordinator_status = decision.hold.message().to_string();
            return Ok(());
        }
        if !workloads_ready {
            return Ok(());
        }
        progress::clear_activity_hold();
        progress::set_paused(false);
        {
            let mut inner = self.lock_inner();
            inner.paused = self.paused.load(Ordering::Relaxed);
            if inner.paused
                || inner.update_hold
                || inner.storage_hold
                || self.benchmark_hold.load(Ordering::Relaxed)
            {
                return Ok(());
            }
            if inner.remote.is_none() && inner.units.is_empty() {
                let count = std::env::var("PBD_QUEUE")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(3);
                inner.queue_units(count)?;
            }
        }
        self.refresh_quorum_batch(8)?;
        let mut inner = self.lock_inner();
        inner.paused = self.paused.load(Ordering::Relaxed);
        if inner.paused
            || inner.update_hold
            || inner.storage_hold
            || self.benchmark_hold.load(Ordering::Relaxed)
        {
            return Ok(());
        }
        let decision = power::refresh();
        if !decision.work_allowed() {
            power::set_useful_work(false);
            progress::set_activity_hold(decision.hold.message());
            inner.renew_pending_remote_lease();
            inner.coordinator_status = decision.hold.message().to_string();
            return Ok(());
        }
        if inner.download_retry_waiting() {
            inner.renew_pending_remote_lease();
            inner.coordinator_status = inner.download_retry_message();
            progress::waiting_for_work(&inner.download_retry_message());
            return Ok(());
        }
        if inner.remote.is_some() {
            inner.align_remote_assignment()?;
        } else if inner.next_assignment().is_none() && inner.continuous {
            inner.advance_continuous()?;
        }
        let Some((index, role)) = inner.next_assignment() else {
            power::set_useful_work(false);
            inner.cleanup_finished_cause_datasets();
            inner.note_live_idle();
            return Ok(());
        };
        power::set_useful_work(true);
        dataset_cache::protect_units(&inner.data_dir, &inner.units);
        let _ = dataset_cache::prepare_for_download(&inner.data_dir, 0);
        let mut job = inner.begin_execute(index, &role)?;
        let lease_guard = job.take_lease_guard();
        drop(inner);
        power::reset_throttled_wait();
        let computed = Self::run_assigned_job_with_timeout(&job);
        let mut inner = self.lock_inner();
        if computed
            .as_ref()
            .err()
            .map(|err| err.to_string().contains("unit timed out"))
            .unwrap_or(false)
        {
            inner.abandon_timed_out_unit(&job)?;
            inner.evict_dataset_cache();
            drop(inner);
            drop(lease_guard);
            return Ok(());
        }
        inner.finish_execute(index, &role, job, computed)?;
        inner.evict_dataset_cache();
        drop(inner);
        drop(lease_guard);
        Ok(())
    }

    fn run_assigned_job_with_timeout(job: &AssignedJob) -> Result<Value> {
        let timeout = unit_timeout_for(&job.cause);
        let job_for_thread = job.clone_for_worker();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Self::run_assigned_job(&job_for_thread)
            }))
            .unwrap_or_else(|_| Err(anyhow!("compute panicked")));
            let _ = tx.send(result);
        });
        let started = std::time::Instant::now();
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(250)) {
                Ok(result) => return result,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(anyhow!("compute worker stopped before returning a result"));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let held = power::throttled_wait();
                    if started.elapsed().saturating_sub(held) >= timeout {
                        return Err(anyhow!("unit timed out after {}s", timeout.as_secs()));
                    }
                }
            }
        }
    }

    fn run_assigned_job(job: &AssignedJob) -> Result<Value> {
        if crate::vina::is_vina_cause(&job.cause) {
            return crate::vina::run_vina_job(&job.unit, &job.data_dir);
        }
        progress::begin_prepare("Preparing the research data");
        let prepared = prepare_job(&job.cause, &job.unit, &job.data_dir)?;
        let total = prepared.workgroup_count.max(1) as u64;
        progress::begin_compute(&job.lane, total);
        let output_vals = if job.use_gpu {
            match Self::run_gpu_job(job, &prepared) {
                Ok(values) => values,
                Err(err) => {
                    eprintln!(
                        "GPU compute failed for {}; falling back to CPU: {err}",
                        job.unit_id
                    );
                    kernels::run_kernel(&prepared.shader_id, &prepared.input, &prepared.params)?
                }
            }
        } else {
            kernels::run_kernel(&prepared.shader_id, &prepared.input, &prepared.params)?
        };
        if output_vals.len() != prepared.output_length {
            return Err(anyhow!("kernel output size mismatch"));
        }
        progress::begin_hashing_result();
        finish_job(&job.cause, &prepared.prepared, &output_vals)
    }

    fn run_gpu_job(job: &AssignedJob, prepared: &crate::jobs::PreparedJob) -> Result<Vec<i32>> {
        let project_dir = job
            .project_dir
            .clone()
            .ok_or_else(|| anyhow!("project dir missing"))?;
        let (source, _) = read_shader(&project_dir, &prepared.shader_id)?;
        let input = bytes_from_i32(&prepared.input);
        let output_bytes = prepared.output_length * 4;
        let dispatch = [prepared.workgroup_count, 1, 1];
        let uniform = params_bytes(&prepared.params);
        let resident_key = prepared.resident_key.clone();
        let shader_id = prepared.shader_id.clone();
        crate::power::wait_while_throttled();
        let gpu_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut gpu = global_gpu();
            let gpu = gpu.as_mut().ok_or_else(|| anyhow!("GPU missing"))?;
            gpu.run(
                &shader_id,
                &source,
                &input,
                output_bytes,
                dispatch,
                Some(&uniform),
                Some(&resident_key),
            )
        }));
        match gpu_result {
            Ok(Ok(bytes)) => Ok(i32_from_bytes(&bytes)),
            Ok(Err(err)) => Err(err),
            Err(_) => {
                crate::gpu::disable_gpu("GPU compute panicked");
                Err(anyhow!("GPU compute panicked"))
            }
        }
    }
}

impl Inner {
    fn unit_sha(unit: &Value) -> &str {
        unit.get("bundleSha256")
            .and_then(|v| v.as_str())
            .or_else(|| unit.get("bundle_sha256").and_then(|v| v.as_str()))
            .unwrap_or("")
    }

    fn unit_generation(unit: &Value) -> Option<u64> {
        unit.get("bundleGeneration")
            .and_then(|v| v.as_u64())
            .or_else(|| unit.get("bundle_generation").and_then(|v| v.as_u64()))
    }

    fn is_remote(unit: &Value) -> bool {
        unit.get("remote").and_then(|v| v.as_bool()) == Some(true)
    }

    fn current_generation_unit(&self, unit: &Value) -> bool {
        if !Self::is_remote(unit) {
            return true;
        }
        let sha = Self::unit_sha(unit);
        let generation = Self::unit_generation(unit);
        !self.bundle_sha256.is_empty()
            && sha == self.bundle_sha256
            && generation == Some(self.bundle_generation)
    }

    fn drop_stale_remote_units(&mut self) {
        let sha = self.bundle_sha256.clone();
        let generation = self.bundle_generation;
        self.units.retain(|unit| {
            if !Self::is_remote(unit) {
                return true;
            }
            let unit_sha = Self::unit_sha(unit);
            let unit_generation = Self::unit_generation(unit);
            !sha.is_empty() && unit_sha == sha && unit_generation == Some(generation)
        });
    }

    fn recover_interrupted_units(&mut self) {
        let mut changed = false;
        for unit in &mut self.units {
            let status = unit.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if Self::is_remote(unit) {
                if status == "assigned" || status == "verifying" {
                    unit["status"] = json!("queued");
                    changed = true;
                }
                continue;
            }
            // Node requeues interrupted local work on load. Keep that so a leftover
            // assigned unit cannot stall Continuous Mode after the upgrade.
            if status == "assigned" {
                unit["status"] = json!("queued");
                changed = true;
            } else if status == "verifying" {
                unit["status"] = json!("unverified");
                changed = true;
            }
        }
        if changed {
            let _ = self.save();
        }
    }

    fn coordinator_configured(&self) -> bool {
        if crate::paths::offline() && crate::remote::env_coordinator_url().is_none() {
            return false;
        }
        self.remote.is_some()
            || self.coordinator_url.is_some()
            || coordinator_base().is_some()
            || crate::remote::env_coordinator_url().is_some()
    }

    fn remember_configured_coordinator(&mut self) {
        if crate::paths::offline() && crate::remote::env_coordinator_url().is_none() {
            self.coordinator_url = None;
            return;
        }
        if let Some(url) = crate::remote::env_coordinator_url().or_else(|| {
            fs::read_to_string(self.data_dir.join("coordinator-url.txt"))
                .ok()
                .and_then(|text| {
                    let trimmed = text.trim().trim_end_matches('/').to_string();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed)
                    }
                })
        }) {
            self.coordinator_url = Some(url);
        }
    }

    fn coordinator_schedules(&self, unit: &Value) -> bool {
        if self.coordinator_configured() {
            Self::is_remote(unit) && self.current_generation_unit(unit)
        } else {
            self.current_generation_unit(unit)
        }
    }

    fn dashboard_unit(&self, unit: &Value) -> bool {
        if self.coordinator_configured() {
            if !Self::is_remote(unit) {
                return false;
            }
            if self.bundle_sha256.is_empty() {
                return true;
            }
            self.current_generation_unit(unit)
        } else {
            !Self::is_remote(unit)
        }
    }

    fn dashboard_units(&self) -> Vec<&Value> {
        self.units
            .iter()
            .filter(|unit| self.dashboard_unit(unit))
            .collect()
    }

    fn status_units<'a>(&self, units: &[&'a Value]) -> Vec<&'a Value> {
        let mut verified_seen = 0usize;
        let mut keep_verified = vec![false; units.len()];
        for (index, unit) in units.iter().enumerate().rev() {
            if unit.get("status").and_then(|v| v.as_str()) == Some("verified") {
                if verified_seen < STATUS_UNIT_LIMIT {
                    keep_verified[index] = true;
                    verified_seen += 1;
                }
            }
        }
        units
            .iter()
            .enumerate()
            .filter(|(index, unit)| {
                let status = unit.get("status").and_then(|v| v.as_str()).unwrap_or("");
                status != "verified" || keep_verified[*index]
            })
            .map(|(_, unit)| *unit)
            .collect()
    }

    fn slice_unit_index(&self, cause: &str) -> HashMap<(u64, u64), &Value> {
        let mut index = HashMap::new();
        for unit in self.dashboard_units() {
            if unit.get("researchCause").and_then(|v| v.as_str()) != Some(cause) {
                continue;
            }
            let slice_index = unit
                .get("slice")
                .and_then(|slice| slice.get("index"))
                .and_then(|v| v.as_u64())
                .or_else(|| {
                    unit.get("unitIndex")
                        .and_then(|v| v.as_u64())
                        .map(|n| n.saturating_sub(1))
                });
            let Some(slice_index) = slice_index else {
                continue;
            };
            let tier = unit_tier(unit).unwrap_or(1) as u64;
            index.insert((tier, slice_index), unit);
        }
        index
    }

    fn units_page(&self, offset: usize, limit: usize) -> Value {
        let units = self.dashboard_units();
        let total = units.len();
        let limit = limit.clamp(1, UNITS_PAGE_MAX);
        let offset = offset.min(total);
        let page: Vec<Value> = units
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(slim_dashboard_unit)
            .collect();
        json!({
            "offset": offset,
            "limit": limit,
            "total": total,
            "units": page,
        })
    }

    fn sync_generation_from_coordinator(&mut self) {
        let Some(client) = self.remote.clone() else {
            return;
        };
        let Ok(stats) = client.stats() else {
            return;
        };
        self.coordinator_stats = Some(stats.clone());
        let stats_sha = stats
            .get("bundle_sha256")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !stats_sha.is_empty()
            && !self.bundle_sha256.is_empty()
            && stats_sha != self.bundle_sha256
        {
            return;
        }
        if let Some(generation) = stats.get("bundle_generation").and_then(|v| v.as_u64()) {
            if self.bundle_generation != 0 && generation != self.bundle_generation {
                self.bundle_generation = generation;
                self.drop_stale_remote_units();
            } else {
                self.bundle_generation = generation;
            }
        }
        if !stats_sha.is_empty() && self.bundle_sha256.is_empty() {
            self.bundle_sha256 = stats_sha.to_string();
        }
    }

    fn adopt_bundle_if_changed(&mut self, ready: &crate::boinc::BundleReady) -> Result<()> {
        let next = ready
            .manifest
            .get("sha256")
            .and_then(|v| v.as_str())
            .or_else(|| {
                ready
                    .manifest
                    .get("workload_sha256")
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("")
            .to_string();
        let next_generation = ready
            .manifest
            .get("bundle_generation")
            .and_then(|v| v.as_u64())
            .unwrap_or(self.bundle_generation);
        let previous = self.bundle_sha256.clone();
        let previous_generation = self.bundle_generation;
        if !next.is_empty() {
            self.bundle_sha256 = next.clone();
        }
        if next_generation != 0 {
            self.bundle_generation = next_generation;
        }
        self.drop_stale_remote_units();
        let changed = (!previous.is_empty() && previous != self.bundle_sha256)
            || (previous_generation != 0 && previous_generation != self.bundle_generation);
        if changed {
            self.expanded_slices.clear();
            self.cause_tiers.clear();
            self.catalog_complete.clear();
            self.push_log(&format!(
                "Reloaded workload bundle {} generation {}",
                &self.bundle_sha256[..self.bundle_sha256.len().min(12)],
                self.bundle_generation
            ));
            self.ledger.append(
                "bundle_reloaded",
                json!({
                    "previousSha256": previous,
                    "sha256": self.bundle_sha256,
                    "previousGeneration": previous_generation,
                    "generation": self.bundle_generation,
                    "source": ready.source
                }),
            )?;
        }
        if changed || previous.is_empty() || previous_generation == 0 {
            self.save()?;
        }
        Ok(())
    }

    fn heartbeat_remote(&mut self) {
        let Some(client) = self.remote.clone() else {
            return;
        };
        if !self.coordinator_connected {
            return;
        }
        let now = now_ms();
        if self.last_heartbeat_ms == 0 || now.saturating_sub(self.last_heartbeat_ms) >= 30_000 {
            let cause = self.research_cause.clone();
            let (lane, gpu_name) = crate::remote::compute_lane_for_preference(&self.preference);
            if client
                .register_with_compute(&cause, false, Some(&lane), gpu_name.as_deref())
                .is_ok()
            {
                self.last_heartbeat_ms = now;
            }
        }
        // Register is throttled, but a held lease still has to be renewed on
        // every heartbeat. Returning early used to skip that renew.
        if let Some(unit_id) = self.leased_unit_id.clone() {
            let _ = client.renew(&unit_id);
        }
    }

    fn renew_pending_remote_lease(&mut self) {
        let Some(client) = self.remote.clone() else {
            return;
        };
        let Some(unit_id) = self.units.iter().find_map(|unit| {
            if unit.get("researchCause").and_then(|v| v.as_str())
                != Some(self.research_cause.as_str())
            {
                return None;
            }
            if unit.get("status").and_then(|v| v.as_str()) != Some("queued") {
                return None;
            }
            if unit.get("retryAfterMs").and_then(|v| v.as_u64()).is_none() {
                return None;
            }
            unit.get("unitId")
                .and_then(|v| v.as_str())
                .map(|id| id.to_string())
        }) else {
            return;
        };
        let _ = client.renew(&unit_id);
    }

    fn align_remote_assignment(&mut self) -> Result<()> {
        if !self.coordinator_connected {
            return Ok(());
        }
        if self.download_retry_waiting() {
            self.renew_pending_remote_lease();
            return Ok(());
        }
        if self
            .next_assignment()
            .is_some_and(|(_, role)| role == "verify")
        {
            return Ok(());
        }
        // Always confirm the coordinator lease before computing a remote unit.
        // Local leftovers from an earlier stacked lease must not be submitted
        // without an active lease.
        self.lease_remote_unit()
    }

    fn sync_remote(&mut self) -> Result<()> {
        let Some(url) = coordinator_base() else {
            self.remote = None;
            self.coordinator_url = None;
            self.coordinator_connected = false;
            self.coordinator_status =
                "No coordinator is configured. Workloads load from the pilot-latest GitHub release.".into();
            self.verification_status =
                "This machine computes each unit and checks the same result a second time locally."
                    .into();
            return Ok(());
        };
        self.coordinator_url = Some(url.clone());
        if self.remote.as_ref().map(|c| c.base.as_str()) != Some(url.as_str()) {
            self.remote = Some(RemoteClient::new(url.clone(), &self.data_dir)?);
        }
        let client = self.remote.clone().unwrap();
        match client.health() {
            Ok(()) => {
                self.coordinator_connected = true;
            }
            Err(err) => {
                self.coordinator_connected = false;
                self.coordinator_status =
                    format!("Could not reach the coordinator at {url}: {err}");
                self.verification_status =
                    "Waiting to reconnect before results can be cross-checked.".into();
                return Ok(());
            }
        }
        let cause = self.research_cause.clone();
        let needs_register = self.registered_cause.as_deref() != Some(cause.as_str());
        if needs_register {
            let allow_switch = self.allow_cause_switch || self.registered_cause.is_none();
            let (lane, gpu_name) = crate::remote::compute_lane_for_preference(&self.preference);
            match client.register_with_compute(
                &cause,
                allow_switch,
                Some(&lane),
                gpu_name.as_deref(),
            ) {
                Ok(_) => {
                    self.registered_cause = Some(cause.clone());
                    self.allow_cause_switch = false;
                    self.coordinator_status = format!(
                        "Connected to the coordinator. This device is registered as {}.",
                        client.identity.device_id
                    );
                    self.verification_status =
                        "Waiting for a leased work unit. A second independent device must return the same SHA-256.".into();
                }
                Err(RemoteError::Http {
                    status: 409,
                    message,
                }) => {
                    self.coordinator_status = format!("Stay-on-cause: {message}");
                    self.verification_status =
                        "This device stays on its current cause until that catalog is exhausted."
                            .into();
                }
                Err(err) => {
                    self.coordinator_connected = false;
                    self.coordinator_status = format!("Coordinator registration failed: {err}");
                }
            }
        } else {
            self.coordinator_status = format!(
                "Connected to the coordinator. This device is registered as {}.",
                client.identity.device_id
            );
        }
        Ok(())
    }

    fn quorum_snapshot(
        &mut self,
        limit: usize,
    ) -> Option<(RemoteClient, Vec<(usize, String, String, u64)>)> {
        let client = self.remote.clone()?;
        let pending: Vec<(usize, String, String, u64)> = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, unit)| {
                unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum")
                    && self.current_generation_unit(unit)
            })
            .filter_map(|(i, unit)| {
                unit.get("unitId").and_then(|v| v.as_str()).map(|id| {
                    (
                        i,
                        id.to_string(),
                        Self::unit_sha(unit).to_string(),
                        Self::unit_generation(unit).unwrap_or(0),
                    )
                })
            })
            .collect();
        if pending.is_empty() {
            self.quorum_cursor = 0;
            return Some((client, pending));
        }
        let start = self.quorum_cursor % pending.len();
        let take = limit.max(1).min(pending.len());
        let mut batch = Vec::with_capacity(take);
        for offset in 0..take {
            batch.push(pending[(start + offset) % pending.len()].clone());
        }
        self.quorum_cursor = (start + take) % pending.len();
        Some((client, batch))
    }

    fn apply_quorum_updates(
        &mut self,
        updates: Vec<(usize, String, String, u64, Result<Value, String>)>,
    ) -> Result<()> {
        for (index, unit_id, sha, generation, result) in updates {
            let Some(unit) = self.units.get(index) else {
                continue;
            };
            if unit.get("unitId").and_then(|v| v.as_str()) != Some(unit_id.as_str()) {
                continue;
            }
            if unit.get("status").and_then(|v| v.as_str()) != Some("awaiting_quorum") {
                continue;
            }
            match result {
                Ok(status) => {
                    let remote_sha = status
                        .get("bundle_sha256")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let remote_generation = status
                        .get("bundle_generation")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    if remote_sha != sha || remote_generation != generation {
                        continue;
                    }
                    let state = status.get("status").and_then(|v| v.as_str()).unwrap_or("");
                    if state == "verified" {
                        let digest = status
                            .get("verified_sha256")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        self.mark_remote_verified(index, &digest)?;
                    } else if state == "quarantine" {
                        self.quarantine(
                            index,
                            "quorum_mismatch",
                            "coordinator quarantined this work unit",
                        )?;
                    } else if state == "tiebreak" {
                        self.verification_status =
                            "Two devices disagreed. The coordinator asked a third device to break the tie.".into();
                    } else {
                        self.verification_status =
                            "This result is waiting for a second independent device to compute the same work unit.".into();
                    }
                }
                Err(err) => {
                    self.push_log(&format!("Could not refresh verification status: {err}"));
                }
            }
        }
        Ok(())
    }

    fn lease_remote_unit(&mut self) -> Result<()> {
        let Some(client) = self.remote.clone() else {
            return Ok(());
        };
        if !self.coordinator_connected {
            return Ok(());
        }
        if self.download_retry_waiting() {
            return Ok(());
        }
        // Keep working a remote unit that failed locally instead of abandoning
        // the coordinator lease and asking for a different unit.
        if let Some(index) = self.units.iter().position(|u| {
            Self::is_remote(u)
                && self.current_generation_unit(u)
                && u.get("researchCause").and_then(|v| v.as_str())
                    == Some(self.research_cause.as_str())
                && u.get("status").and_then(|v| v.as_str()) == Some("quarantined")
                && u.get("compute").map(|v| v.is_null()).unwrap_or(true)
        }) {
            self.units[index]["status"] = json!("queued");
            self.save()?;
        }
        let cause = self.research_cause.clone();
        progress::set_phase_detail(progress::Phase::Leasing, "Asking for the next work unit");
        match client.lease(&cause, &self.bundle_sha256, self.bundle_generation) {
            Ok(lease) => {
                self.leased_unit_id = Some(lease.work_unit_id.clone());
                if (!lease.bundle_sha256.is_empty()
                    && !self.bundle_sha256.is_empty()
                    && lease.bundle_sha256 != self.bundle_sha256)
                    || (lease.bundle_generation != 0
                        && self.bundle_generation != 0
                        && lease.bundle_generation != self.bundle_generation)
                {
                    self.coordinator_status =
                        "The coordinator leased work for a different workload bundle. Reloading before computing.".into();
                    self.push_log(
                        "Dropped lease whose bundle generation did not match the loaded bundle",
                    );
                    return Ok(());
                }
                if let Some(index) = self.units.iter().position(|u| {
                    u.get("unitId").and_then(|v| v.as_str()) == Some(lease.work_unit_id.as_str())
                        && self.current_generation_unit(u)
                }) {
                    let status = self.units[index]
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if status != "verified" && status != "awaiting_quorum" {
                        self.units[index]["status"] = json!("queued");
                        self.units[index]["replicaSlot"] = json!(lease.replica_slot);
                        self.units[index]["leaseTtlSec"] = json!(lease.lease_ttl_sec);
                        self.save()?;
                    }
                    return Ok(());
                }
                let mut slice = lease.payload.get("slice").cloned().unwrap_or(Value::Null);
                if slice.get("index").is_none() {
                    if let Some(index) = lease.payload.get("slice_index").cloned() {
                        slice["index"] = index;
                    }
                }
                if slice.get("id").is_none() {
                    if let Some(id) = lease.payload.get("slice_id").cloned() {
                        slice["id"] = id;
                    }
                }
                if slice.get("tier").is_none() {
                    if let Some(tier) = lease.payload.get("tier").cloned() {
                        slice["tier"] = tier;
                    }
                }
                let cause_meta = cause_by_id(&lease.cause_id);
                let labels = unit_labels(
                    &lease.cause_id,
                    &json!({
                        "unitId": lease.work_unit_id,
                        "tier": lease.payload.get("tier"),
                        "dataset": lease.payload.get("dataset"),
                        "license": lease.payload.get("license"),
                        "studyTitle": lease.payload.get("studyTitle"),
                        "slice": slice.clone(),
                    }),
                );
                let study_title = labels
                    .get("studyTitle")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .or_else(|| cause_meta.as_ref().map(|c| c.study_title().to_string()))
                    .unwrap_or_default();
                let unit = json!({
                    "unitId": lease.work_unit_id,
                    "experimentId": lease.cause_id,
                    "experimentName": study_title,
                    "unitIndex": lease.payload.get("slice_index").and_then(|v| v.as_u64()).unwrap_or(0) + 1,
                    "workload": study_title,
                    "dataset": labels.get("dataset").cloned().unwrap_or(Value::Null),
                    "license": labels.get("license").cloned().unwrap_or(Value::Null),
                    "researchCause": lease.cause_id,
                    "researchLabel": cause_meta.as_ref().map(|c| c.cause.clone()).unwrap_or_default(),
                    "studyTitle": study_title,
                    "lab": cause_meta.as_ref().map(|c| c.lab.clone()).unwrap_or_default(),
                    "status": "queued",
                    "seed": lease.payload.get("seed").cloned().unwrap_or(json!(0)),
                    "slice": slice,
                    "inputLabel": slice.get("progress").cloned().unwrap_or(Value::Null),
                    "compute": Value::Null,
                    "verify": Value::Null,
                    "sha256": Value::Null,
                    "replicaSlot": lease.replica_slot,
                    "leaseTtlSec": lease.lease_ttl_sec,
                    "bundleSha256": if lease.bundle_sha256.is_empty() {
                        self.bundle_sha256.clone()
                    } else {
                        lease.bundle_sha256.clone()
                    },
                    "bundleGeneration": if lease.bundle_generation == 0 {
                        self.bundle_generation
                    } else {
                        lease.bundle_generation
                    },
                    "remote": true,
                });
                if !self.units.iter().any(|u| {
                    u.get("unitId") == unit.get("unitId")
                        && self.current_generation_unit(u)
                        && u.get("status").and_then(|v| v.as_str()) != Some("verified")
                }) {
                    self.units.push(unit.clone());
                    self.ledger.append(
                        "unit_leased",
                        json!({
                            "unitId": unit.get("unitId"),
                            "researchCause": unit.get("researchCause"),
                            "replicaSlot": lease.replica_slot,
                            "slice": unit.get("slice"),
                        }),
                    )?;
                    self.coordinator_status = format!(
                        "Connected. Leased work unit {} for {}.",
                        lease.work_unit_id,
                        cause_meta.map(|c| c.cause).unwrap_or(cause)
                    );
                    self.save()?;
                }
            }
            Err(RemoteError::NoWork(message)) => {
                self.leased_unit_id = None;
                self.coordinator_status =
                    format!("Connected. No work is available right now for this cause. {message}");
                self.verification_status =
                    "The runner is staying on the selected cause and will retry when the coordinator has work.".into();
                if self.continuous && self.remote_cause_exhausted(&cause) {
                    self.allow_cause_switch = true;
                    self.advance_remote_cause()?;
                }
            }
            Err(err) => {
                self.coordinator_connected = false;
                self.coordinator_status = format!("Lease failed: {err}");
            }
        }
        Ok(())
    }

    fn remote_cause_exhausted(&self, cause: &str) -> bool {
        let Some(client) = self.remote.as_ref() else {
            return false;
        };
        let Ok(stats) = client.stats() else {
            return false;
        };
        cause_exhausted_from_stats(&stats, cause)
    }

    fn cause_ready_for_dataset_cleanup(&self, cause: &str) -> bool {
        if !dataset_cache::valid_cause_id(cause) {
            return false;
        }
        if self.has_open_work(cause) || self.has_retryable_quarantine(cause) {
            return false;
        }
        if self.coordinator_configured() {
            let Some(stats) = self.coordinator_stats.as_ref() else {
                return false;
            };
            return cause_exhausted_from_stats(stats, cause);
        }
        self.local_cause_fully_exhausted(cause)
    }

    fn local_cause_fully_exhausted(&self, cause: &str) -> bool {
        let catalog = self.active_slices(cause);
        if catalog.is_empty() {
            return false;
        }
        if self.cause_tiers.get(cause).copied().unwrap_or(1) < max_tier(cause) {
            return false;
        }
        self.catalog_finished(cause) || self.tier_exhausted(cause)
    }

    fn finished_causes_for_dataset_cleanup(&self) -> Vec<String> {
        dataset_cache::cached_cause_ids(&self.data_dir)
            .into_iter()
            .filter(|cause| self.cause_ready_for_dataset_cleanup(cause))
            .collect()
    }

    fn cleanup_finished_cause_datasets(&self) {
        dataset_cache::protect_units(&self.data_dir, &self.units);
        let causes = self.finished_causes_for_dataset_cleanup();
        if causes.is_empty() {
            return;
        }
        let _ = dataset_cache::cleanup_finished_causes(&self.data_dir, &causes);
    }

    fn advance_remote_cause(&mut self) -> Result<()> {
        let cause = self.research_cause.clone();
        let causes = rollover_order();
        let start = causes.iter().position(|c| c == &cause).unwrap_or(0);
        for step in 1..=causes.len() {
            let next = &causes[(start + step) % causes.len()];
            if next == &cause || self.remote_cause_exhausted(next) {
                continue;
            }
            let previous = self.research_cause.clone();
            self.research_cause = next.clone();
            self.registered_cause = None;
            self.allow_cause_switch = true;
            self.ledger.append(
                "cause_auto_advanced",
                json!({"from": previous, "to": next, "researchCause": next}),
            )?;
            self.save()?;
            self.sync_remote()?;
            return Ok(());
        }
        Ok(())
    }

    fn mark_remote_verified(&mut self, index: usize, digest: &str) -> Result<()> {
        if self.units[index].get("status").and_then(|v| v.as_str()) == Some("verified") {
            return Ok(());
        }
        let unit_id = self.units[index]
            .get("unitId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cause = self.units[index]
            .get("researchCause")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.units[index]["status"] = json!("verified");
        if !digest.is_empty() {
            self.units[index]["sha256"] = json!(digest);
        }
        self.ledger.append(
            "unit_verified",
            json!({"unitId": unit_id, "sha256": digest, "researchCause": cause, "quorum": "2-of-2"}),
        )?;
        let compute_ms = self.units[index]["compute"]
            .get("elapsedMs")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let pay = credits_for(compute_ms);
        self.ledger.append(
            "credit_granted",
            json!({
                "unitId": unit_id,
                "role": "compute",
                "credits": pay.0,
                "usd": pay.1,
                "sha256": digest,
                "simulated": true,
                "realUsd": 0,
                "phase": 1,
            }),
        )?;
        self.verification_status =
            "Two independent devices returned the same SHA-256. This work unit is verified.".into();
        self.save()?;
        Ok(())
    }

    fn load_state(&mut self) {
        let path = self.data_dir.join("state.json");
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(state) = serde_json::from_str::<Value>(&text) {
                self.units = state
                    .get("units")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if let Some(cause) = state.get("researchCause").and_then(|v| v.as_str()) {
                    self.research_cause = cause.to_string();
                }
                if let Some(sha) = state.get("bundleSha256").and_then(|v| v.as_str()) {
                    self.bundle_sha256 = sha.to_string();
                }
                if let Some(generation) = state.get("bundleGeneration").and_then(|v| v.as_u64()) {
                    self.bundle_generation = generation;
                }
                if let Some(c) = state.get("continuous").and_then(|v| v.as_bool()) {
                    self.continuous = c;
                }
                if let Some(p) = state.get("preference").and_then(|v| v.as_str()) {
                    self.preference = p.to_string();
                }
                if let Some(power) = state.get("powerSettings") {
                    self.power_settings = PowerSettings::from_json(power);
                }
                if let Some(map) = state.get("causeCursors").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.cause_cursors
                            .insert(k.clone(), v.as_u64().unwrap_or(0) as usize);
                    }
                }
                if let Some(map) = state.get("causeTiers").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.cause_tiers
                            .insert(k.clone(), v.as_u64().unwrap_or(1) as u32);
                    }
                }
                if let Some(map) = state.get("expandedSlices").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.expanded_slices
                            .insert(k.clone(), v.as_array().cloned().unwrap_or_default());
                    }
                }
                if let Some(map) = state.get("catalogComplete").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.catalog_complete
                            .insert(k.clone(), v.as_bool().unwrap_or(false));
                    }
                }
            }
        }
        self.recover_interrupted_units();
        self.clear_expired_download_retries();
        let _ = self.requeue_download_failures();
    }

    fn clear_expired_download_retries(&mut self) {
        let now = now_ms();
        let mut changed = false;
        for unit in &mut self.units {
            let Some(when) = unit.get("retryAfterMs").and_then(|v| v.as_u64()) else {
                continue;
            };
            if when <= now {
                unit["retryAfterMs"] = Value::Null;
                changed = true;
            }
        }
        if changed {
            let _ = self.save();
        }
    }

    fn save(&self) -> Result<()> {
        let path = self.data_dir.join("state.json");
        let tmp = self.data_dir.join("state.json.tmp");
        let state = json!({
            "units": self.units,
            "researchCause": self.research_cause,
            "continuous": self.continuous,
            "preference": self.preference,
            "powerSettings": self.power_settings.to_json(),
            "causeCursors": self.cause_cursors,
            "catalogComplete": self.catalog_complete,
            "causeTiers": self.cause_tiers,
            "expandedSlices": self.expanded_slices,
            "bundleSha256": self.bundle_sha256,
            "bundleGeneration": self.bundle_generation,
        });
        fs::write(&tmp, serde_json::to_string_pretty(&state)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    fn push_log(&mut self, line: &str) {
        self.logs.push(json!({"t": now_ms(), "line": line}));
        if self.logs.len() > 200 {
            self.logs.remove(0);
        }
        progress::push_event(line);
    }

    fn note_live_idle(&self) {
        if self.paused {
            progress::set_paused(true);
            return;
        }
        let hold = power::hold_reason_now();
        if hold != crate::power::HoldReason::None {
            progress::set_activity_hold(hold.message());
            return;
        }
        if self.download_retry_waiting() {
            progress::waiting_for_work(&self.download_retry_message());
            return;
        }
        let pending = self
            .units
            .iter()
            .any(|unit| unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum"));
        if pending {
            progress::waiting_for_confirmation();
        } else if self.boinc_waiting {
            progress::waiting_for_work("Waiting for research workloads to load.");
        } else {
            progress::waiting_for_work("Waiting for the next work unit.");
        }
    }

    fn active_slices(&self, cause: &str) -> Vec<Value> {
        if self.coordinator_configured() {
            return self.coordinator_catalog_slices(cause);
        }
        if let Some(slices) = self.expanded_slices.get(cause) {
            if !slices.is_empty() {
                return slices.clone();
            }
        }
        slices_for(cause)
    }

    fn coordinator_cause_stats(&self, cause: &str) -> Option<&Value> {
        self.coordinator_stats
            .as_ref()
            .and_then(|stats| stats.get("causes"))
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .find(|row| row.get("cause_id").and_then(|v| v.as_str()) == Some(cause))
    }

    fn coordinator_catalog_slices(&self, cause: &str) -> Vec<Value> {
        self.coordinator_tier_slices(cause, self.current_coordinator_tier(cause))
    }

    fn current_coordinator_tier(&self, cause: &str) -> u32 {
        if let Some(tier) = self
            .dashboard_units()
            .iter()
            .rev()
            .find(|unit| unit.get("researchCause").and_then(|v| v.as_str()) == Some(cause))
            .and_then(|unit| unit_tier(unit))
        {
            return tier;
        }
        self.inferred_tier_from_progress(cause)
    }

    fn inferred_tier_from_progress(&self, cause: &str) -> u32 {
        let verified = self.dashboard_verified_count(cause);
        let mut completed = 0usize;
        let max = max_tier(cause);
        for tier in 1..=max {
            let size = known_tier_size(cause, tier);
            if size == 0 {
                return tier;
            }
            if verified < completed + size {
                return tier;
            }
            completed += size;
        }
        max
    }

    fn current_tier_size(&self, cause: &str, tier: u32) -> usize {
        if let Some(total) = self
            .dashboard_units()
            .iter()
            .rev()
            .find(|unit| {
                unit.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                    && unit_tier(unit) == Some(tier)
            })
            .and_then(|unit| unit.get("slice"))
            .and_then(|slice| slice.get("total"))
            .and_then(|v| v.as_u64())
        {
            if total > 0 {
                return total as usize;
            }
        }
        let known = if tier <= 1 {
            slices_for(cause)
        } else {
            expansion_slices(cause, tier, "")
        };
        known.len()
    }

    fn coordinator_tier_slices(&self, cause: &str, tier: u32) -> Vec<Value> {
        self.coordinator_tier_map(cause, tier).0
    }

    fn coordinator_map_label(&self, cause: &str, tier: u32) -> String {
        self.coordinator_tier_map(cause, tier).1
    }

    fn coordinator_tier_map(&self, cause: &str, tier: u32) -> (Vec<Value>, String) {
        const MAP_TILE_CAP: usize = 2048;
        let mut by_index: HashMap<usize, Value> = HashMap::new();
        let known = if tier <= 1 {
            slices_for(cause)
        } else {
            expansion_slices(cause, tier, "")
        };
        for (fallback, mut slice) in known.into_iter().enumerate() {
            let index = slice
                .get("index")
                .and_then(|v| v.as_u64())
                .unwrap_or(fallback as u64) as usize;
            slice["index"] = json!(index);
            slice["tier"] = json!(tier);
            by_index.entry(index).or_insert(slice);
        }
        let mut focus = 0usize;
        let mut max_index = by_index.keys().copied().max().unwrap_or(0);
        for unit in self.dashboard_units() {
            if unit.get("researchCause").and_then(|v| v.as_str()) != Some(cause) {
                continue;
            }
            if unit_tier(unit) != Some(tier) {
                continue;
            }
            let Some(mut slice) = unit.get("slice").cloned() else {
                continue;
            };
            let index = slice
                .get("index")
                .and_then(|v| v.as_u64())
                .or_else(|| {
                    unit.get("unitId")
                        .and_then(|v| v.as_str())
                        .and_then(|id| id.rsplit('-').next())
                        .and_then(|n| n.parse::<u64>().ok())
                })
                .unwrap_or(0) as usize;
            slice["index"] = json!(index);
            slice["tier"] = json!(tier);
            by_index.insert(index, slice);
            max_index = max_index.max(index);
            focus = focus.max(index);
        }
        if let Some(active_id) = self
            .active
            .as_ref()
            .and_then(|active| active.get("unitId"))
            .and_then(|v| v.as_str())
        {
            if let Some(unit) = self
                .dashboard_units()
                .into_iter()
                .find(|unit| unit.get("unitId").and_then(|v| v.as_str()) == Some(active_id))
            {
                if unit_tier(unit) == Some(tier) {
                    if let Some(index) = unit
                        .get("slice")
                        .and_then(|slice| slice.get("index"))
                        .and_then(|v| v.as_u64())
                    {
                        focus = index as usize;
                    }
                }
            }
        }
        let tier_size = self.current_tier_size(cause, tier).max(max_index + 1);
        let (start, end) = if tier_size <= MAP_TILE_CAP {
            (0, tier_size)
        } else {
            let half = MAP_TILE_CAP / 2;
            let mut start = focus.saturating_sub(half);
            let end = (start + MAP_TILE_CAP).min(tier_size);
            if end - start < MAP_TILE_CAP {
                start = end.saturating_sub(MAP_TILE_CAP);
            }
            (start, end)
        };
        let mut slices = Vec::with_capacity(end.saturating_sub(start));
        for index in start..end {
            let slice = by_index.remove(&index).unwrap_or_else(|| {
                json!({
                    "index": index,
                    "id": format!("{cause}-t{tier}-{index:04}"),
                    "label": format!("Slice {}", index + 1),
                    "progress": format!("Slice {} of {}", index + 1, tier_size),
                    "tier": tier,
                })
            });
            slices.push(slice);
        }
        let label = if start == 0 && end == tier_size {
            format!(
                "This device · current tier slice map · {} · slices 1–{} of {}",
                tier_label(cause, tier),
                tier_size,
                tier_size
            )
        } else {
            format!(
                "This device · current tier slice map · {} · slices {}–{} of {}",
                tier_label(cause, tier),
                start + 1,
                end,
                tier_size
            )
        };
        (slices, label)
    }

    fn dashboard_verified_count(&self, cause: &str) -> usize {
        if let Some(verified) = self
            .coordinator_cause_stats(cause)
            .and_then(|row| row.get("verified").and_then(|v| v.as_u64()))
        {
            return verified as usize;
        }
        self.dashboard_units()
            .iter()
            .filter(|unit| {
                unit.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                    && unit.get("status").and_then(|v| v.as_str()) == Some("verified")
            })
            .count()
    }

    fn dashboard_pending_count(&self, cause: &str) -> usize {
        self.dashboard_units()
            .iter()
            .filter(|unit| {
                unit.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                    && unit.get("status").and_then(|v| v.as_str()) == Some("awaiting_quorum")
            })
            .count()
    }

    fn verified_slice_ids(&self, cause: &str) -> HashSet<String> {
        self.units
            .iter()
            .filter(|u| {
                self.dashboard_unit(u)
                    && u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                    && u.get("status").and_then(|v| v.as_str()) == Some("verified")
            })
            .filter_map(|u| {
                u.get("slice")
                    .and_then(|s| s.get("id"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .filter(|id| {
                self.units.iter().any(|u| {
                    u.get("slice")
                        .and_then(|s| s.get("id"))
                        .and_then(|v| v.as_str())
                        == Some(id)
                        && self
                            .data_dir
                            .join("results")
                            .join(format!(
                                "{}.json",
                                u.get("unitId").and_then(|v| v.as_str()).unwrap_or("")
                            ))
                            .is_file()
                })
            })
            .collect()
    }

    fn verified_count(&self, cause: &str) -> usize {
        let verified = self.verified_slice_ids(cause);
        self.active_slices(cause)
            .iter()
            .filter(|s| {
                s.get("id")
                    .and_then(|v| v.as_str())
                    .map(|id| verified.contains(id))
                    .unwrap_or(false)
            })
            .count()
    }

    fn catalog_finished(&self, cause: &str) -> bool {
        let catalog = self.active_slices(cause);
        !catalog.is_empty() && self.verified_count(cause) >= catalog.len()
    }

    fn has_open_work(&self, cause: &str) -> bool {
        self.units.iter().any(|u| {
            self.dashboard_unit(u)
                && u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                && matches!(
                    u.get("status").and_then(|v| v.as_str()),
                    Some("queued" | "assigned" | "unverified" | "verifying" | "awaiting_quorum")
                )
        })
    }

    fn has_retryable_quarantine(&self, cause: &str) -> bool {
        self.units.iter().any(|u| {
            self.dashboard_unit(u)
                && u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                && u.get("status").and_then(|v| v.as_str()) == Some("quarantined")
                && u.get("retryCount").and_then(|v| v.as_u64()).unwrap_or(0) < 2
        })
    }

    fn permanently_quarantined(&self, cause: &str) -> HashSet<String> {
        self.units
            .iter()
            .filter(|u| {
                u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                    && u.get("status").and_then(|v| v.as_str()) == Some("quarantined")
                    && u.get("retryCount").and_then(|v| v.as_u64()).unwrap_or(0) >= 2
            })
            .filter_map(|u| {
                u.get("slice")
                    .and_then(|s| s.get("id"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect()
    }

    fn tier_exhausted(&self, cause: &str) -> bool {
        if self.has_open_work(cause) || self.has_retryable_quarantine(cause) {
            return false;
        }
        let catalog = self.active_slices(cause);
        if catalog.is_empty() {
            return false;
        }
        let verified = self.verified_slice_ids(cause);
        let quarantined = self.permanently_quarantined(cause);
        catalog.iter().all(|slice| {
            slice
                .get("id")
                .and_then(|v| v.as_str())
                .map(|id| verified.contains(id) || quarantined.contains(id))
                .unwrap_or(false)
        })
    }

    fn next_slice_peek(&self, cause: &str) -> Option<Value> {
        let used: HashSet<String> = self
            .units
            .iter()
            .filter(|u| u.get("researchCause").and_then(|v| v.as_str()) == Some(cause))
            .filter_map(|u| {
                u.get("slice")
                    .and_then(|s| s.get("id"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
            .collect();
        self.active_slices(cause).into_iter().find(|slice| {
            slice
                .get("id")
                .and_then(|v| v.as_str())
                .map(|id| !used.contains(id))
                .unwrap_or(false)
        })
    }

    fn next_slice(&mut self, cause: &str) -> Option<Value> {
        let slice = self.next_slice_peek(cause)?;
        let catalog = self.active_slices(cause);
        if let Some(id) = slice.get("id").and_then(|v| v.as_str()) {
            if let Some(idx) = catalog
                .iter()
                .position(|s| s.get("id").and_then(|v| v.as_str()) == Some(id))
            {
                self.cause_cursors.insert(cause.to_string(), idx + 1);
            }
        }
        Some(slice)
    }

    fn cause_has_work(&self, cause: &str) -> bool {
        if self.has_open_work(cause) || self.has_retryable_quarantine(cause) {
            return true;
        }
        if self.next_slice_peek(cause).is_some() {
            return true;
        }
        (self.catalog_finished(cause) || self.tier_exhausted(cause))
            && self.cause_tiers.get(cause).copied().unwrap_or(1) < max_tier(cause)
    }

    fn expand_cause(&mut self, cause: &str) -> Result<bool> {
        let tier = self.cause_tiers.get(cause).copied().unwrap_or(1);
        if tier >= max_tier(cause) {
            return Ok(false);
        }
        let next = tier + 1;
        let records = records_spec(cause, next);
        let mut records_text = String::new();
        if offline() {
            if let Some(spec) = &records {
                let fixture = spec
                    .get("fixture")
                    .and_then(|v| v.as_str())
                    .unwrap_or("epilepsy/RECORDS");
                if let Some(root) = crate::paths::fixture_root() {
                    let path = root.join(fixture);
                    if path.is_file() {
                        records_text = fs::read_to_string(path).unwrap_or_default();
                    }
                }
            }
        }
        let slices = expansion_slices(cause, next, &records_text);
        if slices.is_empty() {
            return Ok(false);
        }
        self.cause_tiers.insert(cause.to_string(), next);
        self.expanded_slices
            .insert(cause.to_string(), slices.clone());
        self.catalog_complete.insert(cause.to_string(), false);
        self.ledger.append(
            "catalog_expanded",
            json!({"researchCause": cause, "tier": next, "slices": slices.len(), "label": tier_label(cause, next)}),
        )?;
        self.save()?;
        Ok(true)
    }

    fn advance_continuous(&mut self) -> Result<bool> {
        if self.next_assignment().is_some() {
            return Ok(true);
        }
        if self.has_open_work(&self.research_cause.clone()) {
            return Ok(false);
        }
        let cause = self.research_cause.clone();
        if self.next_slice_peek(&cause).is_some() {
            self.queue_units(1)?;
            return Ok(self.next_assignment().is_some());
        }
        if !(self.catalog_finished(&cause) || self.tier_exhausted(&cause)) {
            return Ok(false);
        }
        if self.cause_tiers.get(&cause).copied().unwrap_or(1) < max_tier(&cause) {
            if self.expand_cause(&cause)? {
                self.queue_units(1)?;
                return Ok(self.next_assignment().is_some());
            }
            return Ok(false);
        }
        let causes = rollover_order();
        let start = causes.iter().position(|c| c == &cause).unwrap_or(0);
        for step in 1..=causes.len() {
            let next = &causes[(start + step) % causes.len()];
            if next == &cause || !self.cause_has_work(next) {
                continue;
            }
            let previous = self.research_cause.clone();
            self.research_cause = next.clone();
            self.ledger.append(
                "cause_auto_advanced",
                json!({"from": previous, "to": next, "researchCause": next}),
            )?;
            self.save()?;
            if self.next_slice_peek(next).is_none() {
                let _ = self.expand_cause(next);
            }
            self.queue_units(1)?;
            return Ok(self.next_assignment().is_some());
        }
        Ok(false)
    }

    fn queue_units(&mut self, count: usize) -> Result<Vec<Value>> {
        if self.remote.is_some() {
            self.lease_remote_unit()?;
            return Ok(self
                .units
                .iter()
                .filter(|u| u.get("status").and_then(|v| v.as_str()) == Some("queued"))
                .cloned()
                .collect());
        }
        let n = count.clamp(1, 50);
        let mut fresh = Vec::new();
        for _ in 0..n {
            let Some(slice) = self.next_slice(&self.research_cause.clone()) else {
                break;
            };
            let index = next_unit_index(&self.units) + fresh.len();
            let cause = cause_by_id(&self.research_cause);
            let labels = unit_labels(
                &self.research_cause,
                &json!({
                    "unitId": format!("wu-{index:04}"),
                    "slice": slice.clone(),
                }),
            );
            let study_title = labels
                .get("studyTitle")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| cause.as_ref().map(|c| c.study_title().to_string()))
                .unwrap_or_default();
            let unit = json!({
                "unitId": format!("wu-{index:04}"),
                "experimentId": self.research_cause,
                "experimentName": study_title,
                "unitIndex": index,
                "workload": study_title,
                "dataset": labels.get("dataset").cloned().unwrap_or(Value::Null),
                "license": labels.get("license").cloned().unwrap_or(Value::Null),
                "researchCause": self.research_cause,
                "researchLabel": cause.as_ref().map(|c| c.cause.clone()).unwrap_or_default(),
                "studyTitle": study_title,
                "lab": cause.as_ref().map(|c| c.lab.clone()).unwrap_or_default(),
                "status": "queued",
                "seed": 1000 + index as i64 * 17 + cause.as_ref().map(|c| c.seed_offset).unwrap_or(0),
                "slice": slice,
                "inputLabel": slice.get("progress").cloned().unwrap_or(Value::Null),
                "compute": Value::Null,
                "verify": Value::Null,
                "sha256": Value::Null,
            });
            fresh.push(unit);
        }
        for unit in &fresh {
            self.units.push(unit.clone());
            self.ledger.append(
                "unit_queued",
                json!({
                    "unitId": unit.get("unitId"),
                    "experimentId": unit.get("experimentId"),
                    "seed": unit.get("seed"),
                    "researchCause": unit.get("researchCause"),
                    "researchLabel": unit.get("researchLabel"),
                    "studyTitle": unit.get("studyTitle"),
                    "slice": unit.get("slice"),
                }),
            )?;
        }
        self.save()?;
        Ok(fresh)
    }

    fn next_assignment(&self) -> Option<(usize, String)> {
        if let Some(i) = self.units.iter().position(|u| {
            self.coordinator_schedules(u)
                && u.get("status").and_then(|v| v.as_str()) == Some("unverified")
        }) {
            return Some((i, "verify".into()));
        }
        if let Some(i) = self.units.iter().position(|u| {
            self.coordinator_schedules(u)
                && u.get("status").and_then(|v| v.as_str()) == Some("queued")
                && !unit_retry_waiting(u)
                && self.remote_unit_is_leased(u)
        }) {
            return Some((i, "compute".into()));
        }
        None
    }

    fn remote_unit_is_leased(&self, unit: &Value) -> bool {
        if self.remote.is_none() || !Self::is_remote(unit) {
            return true;
        }
        match (
            self.leased_unit_id.as_deref(),
            unit.get("unitId").and_then(|v| v.as_str()),
        ) {
            (Some(leased), Some(unit_id)) => leased == unit_id,
            _ => false,
        }
    }

    fn begin_execute(&mut self, index: usize, role: &str) -> Result<AssignedJob> {
        let unit = self.units[index].clone();
        let cause = unit
            .get("researchCause")
            .and_then(|v| v.as_str())
            .unwrap_or("lung-cancer")
            .to_string();
        let unit_id = unit
            .get("unitId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let started = now_ms();
        if Self::is_remote(&unit) && !self.current_generation_unit(&unit) {
            return Err(anyhow!(
                "refusing to execute a remote unit from an older bundle generation"
            ));
        }
        self.units[index]["status"] = json!(if role == "verify" {
            "verifying"
        } else {
            "assigned"
        });
        // The retry delay has elapsed and this attempt is starting. Leaving
        // retryAfterMs set would keep downloadRetry active after a restart.
        if role == "compute" {
            self.units[index]["retryAfterMs"] = Value::Null;
        }
        let gpu_guard = global_gpu();
        let gpu_available = gpu_guard.as_ref().map(|g| g.available).unwrap_or(false);
        let gpu_name = gpu_guard.as_ref().map(|g| g.adapter_name.clone());
        drop(gpu_guard);
        let use_gpu = role == "compute"
            && self.preference != "cpu"
            && gpu_available
            && !crate::vina::is_vina_cause(&cause);
        let lane = if use_gpu { "wgpu" } else { "local-cpu" }.to_string();
        self.active = Some(json!({
            "unitId": unit_id,
            "role": role,
            "computeLane": lane,
            "gpuName": if use_gpu { gpu_name.clone() } else { None },
            "startedAt": started,
        }));
        let labels = unit_labels(&cause, &unit);
        let slice_label = unit
            .get("slice")
            .and_then(|s| s.get("progress"))
            .and_then(|v| v.as_str())
            .or_else(|| unit.get("inputLabel").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        progress::begin_unit(
            &unit_id,
            &cause,
            unit.get("researchLabel")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            labels
                .get("studyTitle")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            &slice_label,
            role,
            &lane,
            if use_gpu { gpu_name.as_deref() } else { None },
        );
        self.ledger.append(
            "unit_assigned",
            json!({
                "unitId": unit_id,
                "role": role,
                "clientId": if role == "verify" { "local-verifier" } else { "local-runner" },
                "computeLane": lane,
                "gpuName": if use_gpu { gpu_name.clone() } else { None },
                "researchCause": cause,
                "researchLabel": unit.get("researchLabel"),
            }),
        )?;
        self.save()?;
        let lease_ttl = self.units[index]
            .get("leaseTtlSec")
            .and_then(|v| v.as_u64())
            .unwrap_or(120);
        let lease_guard = if role == "compute" {
            self.remote
                .clone()
                .map(|client| LeaseGuard::start(client, unit_id.clone(), lease_ttl))
        } else {
            None
        };
        Ok(AssignedJob {
            cause,
            unit_id,
            bundle_generation: Self::unit_generation(&unit).unwrap_or(self.bundle_generation),
            unit,
            data_dir: self.data_dir.clone(),
            project_dir: self.project_dir.clone(),
            use_gpu,
            lane,
            gpu_name: if use_gpu { gpu_name } else { None },
            started,
            lease_guard,
        })
    }

    fn evict_dataset_cache(&self) {
        self.cleanup_finished_cause_datasets();
        dataset_cache::protect_units(&self.data_dir, &self.units);
        let _ = dataset_cache::maintain_after_unit(&self.data_dir);
    }

    fn abandon_timed_out_unit(&mut self, job: &AssignedJob) -> Result<()> {
        let unit_id = job.unit_id.clone();
        if let Some(index) = self
            .units
            .iter()
            .position(|unit| unit.get("unitId").and_then(|v| v.as_str()) == Some(unit_id.as_str()))
        {
            self.units[index]["status"] = json!("abandoned");
            self.units[index]["abandonReason"] = json!("timeout");
        }
        if let Some(client) = self.remote.clone() {
            if let Err(err) = client.fail(&unit_id, "timeout") {
                self.push_log(&format!("{unit_id} timeout could not be reported: {err}"));
            }
        }
        self.leased_unit_id = None;
        self.active = None;
        progress::fail_unit(&format!("{unit_id} timed out and was released."));
        self.coordinator_status =
            format!("{unit_id} timed out and was released so this device can take other work.");
        self.push_log(&format!(
            "{unit_id} timed out; released the lease and moved on"
        ));
        self.save()?;
        Ok(())
    }

    fn finish_execute(
        &mut self,
        index: usize,
        role: &str,
        job: AssignedJob,
        result: Result<Value>,
    ) -> Result<()> {
        let unit_id = job.unit_id.clone();
        let cause = job.cause.clone();
        let lane = job.lane.clone();
        let elapsed = now_ms().saturating_sub(job.started);
        let index = self
            .units
            .iter()
            .position(|unit| {
                unit.get("unitId").and_then(|v| v.as_str()) == Some(unit_id.as_str())
                    && Self::unit_generation(unit).unwrap_or(0) == job.bundle_generation
            })
            .unwrap_or(index);
        let remote_lease = job.lease_guard;
        let succeeded = result.is_ok();
        match result {
            Ok(output) => {
                progress::begin_hashing_result();
                let digest = hash_result(&output);
                let claimed = output.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
                if digest != claimed {
                    progress::fail_unit("The result check failed, so this unit was set aside.");
                    self.quarantine(index, "hash_or_exit_failure", "result hash mismatch")?;
                    return Ok(());
                }
                let record = json!({
                    "clientId": if role == "verify" { "local-verifier" } else { "local-runner" },
                    "role": role,
                    "elapsedMs": elapsed,
                    "computeLane": lane,
                    "gpuName": job.gpu_name,
                    "sha256": digest,
                    "claimedSha256": claimed,
                    "hashOk": true,
                });
                if role == "compute" {
                    self.consecutive_download_failures = 0;
                    self.units[index]["downloadFailures"] = json!(0);
                    self.units[index]["retryAfterMs"] = Value::Null;
                    self.units[index]["compute"] = record;
                    self.units[index]["sha256"] = json!(digest);
                    if let Some(client) = self.remote.clone() {
                        drop(remote_lease);
                        let summary = output.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                        fs::write(
                            self.data_dir
                                .join("results")
                                .join(format!("{unit_id}.json")),
                            serde_json::to_string_pretty(&output)?,
                        )?;
                        progress::begin_submit();
                        let result_bytes = crate::result_upload::canonical_result_bytes(&output);
                        let upload = if result_bytes.len() > crate::result_upload::RESULT_MAX_BYTES
                        {
                            self.push_log(&format!(
                                "{unit_id} result is {} bytes; submitting the hash only (limit {})",
                                result_bytes.len(),
                                crate::result_upload::RESULT_MAX_BYTES
                            ));
                            None
                        } else {
                            Some(result_bytes)
                        };
                        match client.submit_with_result(
                            &unit_id,
                            &digest,
                            &lane,
                            elapsed,
                            summary,
                            &self.bundle_sha256,
                            job.bundle_generation,
                            upload.as_deref(),
                        ) {
                            Ok(outcome) => {
                                self.ledger.append(
                                    "unit_returned",
                                    json!({"unitId": unit_id, "role": role, "status": outcome.status, "sha256": digest, "elapsedMs": elapsed, "computeLane": lane}),
                                )?;
                                fs::write(
                                    self.data_dir
                                        .join("results")
                                        .join(format!("{unit_id}.json")),
                                    serde_json::to_string_pretty(&output)?,
                                )?;
                                self.units[index]["resultSummary"] =
                                    output.get("summary").cloned().unwrap_or(Value::Null);
                                if outcome.status == "verified" {
                                    self.units[index]["status"] = json!("unverified");
                                    self.mark_remote_verified(
                                        index,
                                        outcome.result_sha256.as_deref().unwrap_or(&digest),
                                    )?;
                                } else if outcome.status == "tiebreak" {
                                    self.units[index]["status"] = json!("awaiting_quorum");
                                    self.verification_status =
                                        "Two devices disagreed. The coordinator asked a third device to break the tie.".into();
                                } else if outcome.status == "quarantine" {
                                    self.quarantine(
                                        index,
                                        "quorum_mismatch",
                                        "coordinator quarantined this work unit",
                                    )?;
                                } else {
                                    self.units[index]["status"] = json!("awaiting_quorum");
                                    self.verification_status =
                                        "This result is waiting for a second independent device to compute the same work unit.".into();
                                }
                                self.leased_unit_id = None;
                            }
                            Err(err) => {
                                let message = err.to_string();
                                if message.contains("bundle changed")
                                    || message.contains("bundle mismatch")
                                    || message.contains("bundle_sha256 is required")
                                {
                                    self.units.remove(index);
                                    self.leased_unit_id = None;
                                    self.coordinator_status =
                                        "The coordinator published a new workload bundle. This device will reload it and lease fresh work.".into();
                                    self.push_log(&format!(
                                        "{unit_id} dropped after bundle change: {message}"
                                    ));
                                    self.save()?;
                                } else if message.contains("no active lease") {
                                    self.recover_submit_without_lease(
                                        index,
                                        &unit_id,
                                        &digest,
                                        &lane,
                                        elapsed,
                                        summary,
                                        job.bundle_generation,
                                    )?;
                                } else {
                                    self.units[index]["status"] = json!("queued");
                                    self.coordinator_status =
                                        format!("Could not submit the result: {err}");
                                    self.push_log(&format!("{unit_id} submit failed: {err}"));
                                }
                            }
                        }
                    } else {
                        self.units[index]["status"] = json!("unverified");
                        self.ledger.append(
                            "unit_returned",
                            json!({"unitId": unit_id, "role": role, "status": "unverified", "sha256": digest, "elapsedMs": elapsed, "computeLane": lane}),
                        )?;
                    }
                } else {
                    self.units[index]["verify"] = record;
                    let compute_hash = self.units[index]["compute"]
                        .get("sha256")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if compute_hash != digest {
                        progress::fail_unit(
                            "The second check did not match, so this unit was set aside.",
                        );
                        self.quarantine(
                            index,
                            "duplicate_mismatch",
                            "compute/verify SHA-256 mismatch",
                        )?;
                        return Ok(());
                    }
                    self.units[index]["status"] = json!("verified");
                    self.units[index]["sha256"] = json!(digest);
                    self.ledger.append(
                        "unit_verified",
                        json!({"unitId": unit_id, "sha256": digest, "computeLane": self.units[index]["compute"].get("computeLane"), "verifyLane": lane, "researchCause": cause}),
                    )?;
                    let compute_ms = self.units[index]["compute"]
                        .get("elapsedMs")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let pay = credits_for(compute_ms);
                    self.ledger.append(
                        "credit_granted",
                        json!({
                            "unitId": unit_id,
                            "role": "compute",
                            "credits": pay.0,
                            "usd": pay.1,
                            "sha256": digest,
                            "computeLane": self.units[index]["compute"].get("computeLane"),
                            "simulated": true,
                            "realUsd": 0,
                            "phase": 1,
                        }),
                    )?;
                    fs::write(
                        self.data_dir
                            .join("results")
                            .join(format!("{unit_id}.json")),
                        serde_json::to_string_pretty(&output)?,
                    )?;
                    self.units[index]["resultSummary"] =
                        output.get("summary").cloned().unwrap_or(Value::Null);
                }
            }
            Err(err) => {
                let message = err.to_string();
                if is_download_failure(&message) {
                    self.handle_download_failure(index, &message)?;
                } else if Self::is_remote(&self.units[index]) {
                    // Keep the coordinator lease and retry the same unit.
                    self.handle_download_failure(index, &message)?;
                    self.units[index]["quarantineReason"] = json!("execution_error");
                } else {
                    self.quarantine(index, "execution_error", &message)?;
                }
            }
        }
        let unit = self
            .units
            .iter()
            .find(|unit| unit.get("unitId").and_then(|v| v.as_str()) == Some(unit_id.as_str()));
        let slice_label = unit
            .and_then(|unit| {
                unit.get("slice")
                    .and_then(|s| s.get("progress"))
                    .and_then(|v| v.as_str())
                    .or_else(|| unit.get("inputLabel").and_then(|v| v.as_str()))
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| unit_id.clone());
        let awaiting =
            unit.and_then(|u| u.get("status")).and_then(|v| v.as_str()) == Some("awaiting_quorum");
        if succeeded {
            progress::complete_unit(&unit_id, &slice_label, elapsed, awaiting);
        } else {
            progress::fail_unit("This work unit did not finish. The runner will retry or move on.");
        }
        self.active = None;
        self.save()?;
        Ok(())
    }

    fn recover_submit_without_lease(
        &mut self,
        index: usize,
        unit_id: &str,
        digest: &str,
        lane: &str,
        elapsed: u64,
        summary: &str,
        bundle_generation: u64,
    ) -> Result<()> {
        let Some(client) = self.remote.clone() else {
            self.units[index]["status"] = json!("queued");
            return Ok(());
        };
        self.push_log(&format!(
            "{unit_id} submit lost its lease; requesting the coordinator lease again"
        ));
        match client.lease(
            &self.research_cause,
            &self.bundle_sha256,
            self.bundle_generation,
        ) {
            Ok(lease) if lease.work_unit_id == unit_id => {
                self.leased_unit_id = Some(unit_id.to_string());
                let result_path = self
                    .data_dir
                    .join("results")
                    .join(format!("{unit_id}.json"));
                let upload = crate::result_upload::load_result_file(&result_path)
                    .ok()
                    .and_then(|value| crate::result_upload::prepare_upload(&value).ok())
                    .map(|(_, bytes)| bytes);
                match client.submit_with_result(
                    unit_id,
                    digest,
                    lane,
                    elapsed,
                    summary,
                    &self.bundle_sha256,
                    bundle_generation,
                    upload.as_deref(),
                ) {
                    Ok(outcome) => {
                        self.leased_unit_id = None;
                        if outcome.status == "verified" {
                            self.units[index]["status"] = json!("unverified");
                            self.mark_remote_verified(
                                index,
                                outcome.result_sha256.as_deref().unwrap_or(digest),
                            )?;
                        } else {
                            self.units[index]["status"] = json!("awaiting_quorum");
                            self.verification_status =
                                "This result is waiting for a second independent device to compute the same work unit.".into();
                        }
                    }
                    Err(err) => {
                        self.units[index]["status"] = json!("queued");
                        self.coordinator_status = format!("Could not submit the result: {err}");
                        self.push_log(&format!("{unit_id} submit failed after re-lease: {err}"));
                    }
                }
            }
            Ok(lease) => {
                self.leased_unit_id = Some(lease.work_unit_id.clone());
                if let Ok(status) = client.unit_status(unit_id) {
                    if status.get("status").and_then(|v| v.as_str()) == Some("verified") {
                        let verified = status
                            .get("verified_sha256")
                            .and_then(|v| v.as_str())
                            .unwrap_or(digest);
                        self.mark_remote_verified(index, verified)?;
                        return Ok(());
                    }
                }
                self.units[index]["status"] = json!("queued");
                self.coordinator_status = format!(
                    "The coordinator leased {} instead of {unit_id}. This device will compute the leased unit.",
                    lease.work_unit_id
                );
            }
            Err(err) => {
                self.units[index]["status"] = json!("queued");
                self.coordinator_status = format!("Could not renew the lease for {unit_id}: {err}");
            }
        }
        Ok(())
    }

    fn quarantine(&mut self, index: usize, reason: &str, error: &str) -> Result<()> {
        self.units[index]["status"] = json!("quarantined");
        self.units[index]["quarantineReason"] = json!(reason);
        self.units[index]["quarantineError"] = json!(error);
        let unit_id = self.units[index]
            .get("unitId")
            .cloned()
            .unwrap_or(Value::Null);
        self.ledger.append(
            "unit_quarantined",
            json!({"unitId": unit_id, "reason": reason, "error": error}),
        )?;
        self.push_log(&format!(
            "{} quarantined: {error}",
            unit_id.as_str().unwrap_or("unit")
        ));
        Ok(())
    }

    fn handle_download_failure(&mut self, index: usize, error: &str) -> Result<()> {
        self.consecutive_download_failures = self.consecutive_download_failures.saturating_add(1);
        let unit_id = self.units[index]
            .get("unitId")
            .and_then(|v| v.as_str())
            .unwrap_or("unit")
            .to_string();
        let failures = self.units[index]
            .get("downloadFailures")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            .saturating_add(1);
        let delay = download_retry_delay_ms(failures as u32);
        let retry_after = now_ms().saturating_add(delay);
        self.units[index]["status"] = json!("queued");
        self.units[index]["downloadError"] = json!(error);
        self.units[index]["downloadFailures"] = json!(failures);
        self.units[index]["retryAfterMs"] = json!(retry_after);
        self.ledger.append(
            "unit_download_failed",
            json!({
                "unitId": unit_id,
                "error": error,
                "consecutive": self.consecutive_download_failures,
                "retryAfterMs": retry_after,
                "retryDelayMs": delay
            }),
        )?;
        self.coordinator_status = self.download_retry_message();
        self.push_log(&format!(
            "{unit_id} download failed; retrying the same unit in {}s: {error}",
            delay / 1000
        ));
        Ok(())
    }

    fn download_retry_pending(&self) -> bool {
        self.download_retry_waiting()
    }

    fn download_retry_waiting(&self) -> bool {
        self.units.iter().any(|unit| {
            unit.get("researchCause").and_then(|v| v.as_str()) == Some(self.research_cause.as_str())
                && unit.get("status").and_then(|v| v.as_str()) == Some("queued")
                && unit_retry_waiting(unit)
        })
    }

    fn download_retry_message(&self) -> String {
        let waiting = self.units.iter().find(|unit| {
            unit.get("researchCause").and_then(|v| v.as_str()) == Some(self.research_cause.as_str())
                && unit.get("status").and_then(|v| v.as_str()) == Some("queued")
                && unit.get("retryAfterMs").and_then(|v| v.as_u64()).is_some()
        });
        let delay_s = waiting
            .and_then(|unit| unit.get("retryAfterMs").and_then(|v| v.as_u64()))
            .map(|when| when.saturating_sub(now_ms()).div_ceil(1000))
            .unwrap_or(0);
        if self.consecutive_download_failures >= 3 {
            format!(
                "Dataset downloads are failing. This device will retry the same unit in {delay_s}s and will not lease a new unit until a download succeeds."
            )
        } else {
            format!("Dataset downloads are failing. This device will retry automatically in {delay_s}s.")
        }
    }

    fn last_quarantine_error(&self, unit_id: &str) -> Option<(String, String)> {
        self.ledger.entries.iter().rev().find_map(|entry| {
            if entry.kind != "unit_quarantined" {
                return None;
            }
            if entry.payload.get("unitId").and_then(|v| v.as_str()) != Some(unit_id) {
                return None;
            }
            Some((
                entry
                    .payload
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                entry
                    .payload
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            ))
        })
    }

    fn requeue_download_failures(&mut self) -> Result<()> {
        let mut changed = false;
        let mut keep = Vec::new();
        let mut restored_ids = Vec::new();
        let units = std::mem::take(&mut self.units);
        for unit in units {
            let status = unit.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if status != "quarantined" {
                keep.push(unit);
                continue;
            }
            let unit_id = unit
                .get("unitId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let stored_reason = unit
                .get("quarantineReason")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let stored_error = unit
                .get("quarantineError")
                .and_then(|v| v.as_str())
                .or_else(|| unit.get("downloadError").and_then(|v| v.as_str()))
                .unwrap_or("")
                .to_string();
            let (reason, error) = if !stored_error.is_empty() || !stored_reason.is_empty() {
                (stored_reason, stored_error)
            } else {
                self.last_quarantine_error(&unit_id).unwrap_or_default()
            };
            let mismatch = matches!(
                reason.as_str(),
                "hash_or_exit_failure" | "duplicate_mismatch" | "quorum_mismatch"
            );
            if mismatch || !is_download_failure(&error) {
                keep.push(unit);
                continue;
            }
            self.ledger.append(
                "unit_requeued",
                json!({
                    "unitId": unit_id,
                    "reason": "download_failure",
                    "error": error,
                    "researchCause": unit.get("researchCause"),
                }),
            )?;
            changed = true;
            restored_ids.push(unit_id);
            // Keep the local copy. Dropping the whole remote queue on startup
            // left nothing to retry, and an expired retryAfterMs then blocked
            // the next coordinator lease.
            let mut restored = unit;
            restored["status"] = json!("queued");
            restored["retryAfterMs"] = Value::Null;
            restored["quarantineReason"] = Value::Null;
            restored["quarantineError"] = Value::Null;
            keep.push(restored);
        }
        self.units = keep;
        if changed {
            if restored_ids.len() == 1 {
                self.push_log(&format!(
                    "{} restored after download failure; the next lease will retry it",
                    restored_ids[0]
                ));
            } else {
                self.push_log(&format!(
                    "{} units restored after download failure; downloads will be retried after the coordinator lease",
                    restored_ids.len()
                ));
            }
            self.save()?;
        }
        Ok(())
    }

    fn status_now(&self) -> Value {
        let (wgpu_ready, adapter) = gpu_snapshot();
        let (gpu, gpus) = detect_gpus(adapter.as_deref());
        self.status(wgpu_ready, gpu, gpus)
    }

    fn status(&self, wgpu_ready: bool, gpu: Option<Value>, gpus: Vec<Value>) -> Value {
        let cause = cause_by_id(&self.research_cause);
        let catalogs: Vec<Value> = project::causes()
            .iter()
            .map(|c| self.dashboard_catalog(&c.id, &c.cause, c.id == self.research_cause))
            .collect();
        let dashboard_units = self.dashboard_units();
        let units_total = dashboard_units.len();
        let units: Vec<Value> = self
            .status_units(&dashboard_units)
            .into_iter()
            .map(slim_dashboard_unit)
            .collect();
        let units_truncated = units_total > units.len();
        let catalog_complete = catalogs
            .iter()
            .map(|catalog| {
                let size = catalog.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                let verified = catalog
                    .get("verified")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                (
                    catalog
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    json!(size > 0 && verified >= size),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        let active_catalog = catalogs.iter().find(|catalog| {
            catalog.get("id").and_then(|v| v.as_str()) == Some(self.research_cause.as_str())
        });
        let catalog_tier = active_catalog
            .and_then(|catalog| catalog.get("tierLabel").and_then(|v| v.as_str()))
            .unwrap_or("Tier 1")
            .to_string();
        let catalog_progress = catalog_progress_text(active_catalog, self.coordinator_configured());
        let current_tier = active_catalog
            .and_then(|catalog| catalog.get("tier").and_then(|v| v.as_u64()))
            .unwrap_or(1) as u32;
        let mission = tier_mission(&self.research_cause, current_tier);
        json!({
            "experiment": {
                "id": "heat-diffusion-sweep",
                "name": "2D Heat Diffusion Parameter Sweep",
            },
            "hardware": self.hardware,
            "gpu": gpu,
            "gpus": gpus,
            "sandbox": {"mode": "native", "label": "Native Rust runner", "docker": false, "dockerGpu": false},
            "limits": {"cpus": rayon::current_num_threads(), "memoryMb": 512, "pidsLimit": 64},
            "paused": self.paused,
            "power": power::status_json(),
            "continuous": self.continuous,
            "queueDrained": false,
            "preset": std::env::var("PBD_PRESET").unwrap_or_else(|_| "demo".into()),
            "computeLane": {
                "preference": self.preference,
                "active": self.active.as_ref().and_then(|a| a.get("computeLane")).cloned().unwrap_or(json!(if wgpu_ready && self.preference != "cpu" { "wgpu" } else { "local-cpu" })),
                "selected": {"preference": self.preference, "lane": if wgpu_ready && self.preference != "cpu" { "wgpu" } else { "local-cpu" }, "gpu": wgpu_ready, "waiting": false, "reason": if wgpu_ready { "Native wgpu Universal Loader" } else { "CPU fallback" }},
                "webgpu": false,
                "wgpu": wgpu_ready,
                "dockerGpu": false,
            },
            "balances": self.balances(),
            "throughput": crate::throughput::snapshot(&self.ledger.entries, &self.units),
            "deviceBenchmark": crate::device_bench::snapshot(),
            "active": self.active.as_ref().map(|active| {
                let unit = self.units.iter().find(|u| u.get("unitId") == active.get("unitId"));
                let started = active.get("startedAt").and_then(|v| v.as_u64()).unwrap_or(0);
                let labels = unit
                    .map(|u| {
                        unit_labels(
                            u.get("researchCause").and_then(|v| v.as_str()).unwrap_or(&self.research_cause),
                            u,
                        )
                    })
                    .unwrap_or(Value::Null);
                json!({
                    "unitId": active.get("unitId"),
                    "experimentName": labels.get("studyTitle").cloned().or_else(|| unit.and_then(|u| u.get("experimentName")).cloned()).unwrap_or(Value::Null),
                    "researchCause": unit.and_then(|u| u.get("researchCause")).cloned().unwrap_or(json!(self.research_cause)),
                    "researchLabel": unit.and_then(|u| u.get("researchLabel")).cloned().unwrap_or(Value::Null),
                    "studyTitle": labels.get("studyTitle").cloned().or_else(|| unit.and_then(|u| u.get("studyTitle")).cloned()).unwrap_or(Value::Null),
                    "workload": labels.get("studyTitle").cloned().or_else(|| unit.and_then(|u| u.get("workload")).cloned()).unwrap_or(Value::Null),
                    "dataset": labels.get("dataset").cloned().or_else(|| unit.and_then(|u| u.get("dataset")).cloned()).unwrap_or(Value::Null),
                    "license": labels.get("license").cloned().or_else(|| unit.and_then(|u| u.get("license")).cloned()).unwrap_or(Value::Null),
                    "inputLabel": unit.and_then(|u| u.get("inputLabel")).cloned().unwrap_or(Value::Null),
                    "sliceProgress": unit.and_then(|u| u.get("slice")).and_then(|s| s.get("progress")).cloned().unwrap_or(Value::Null),
                    "resultSummary": unit.and_then(|u| u.get("resultSummary")).cloned().unwrap_or(Value::Null),
                    "role": active.get("role"),
                    "clientId": if active.get("role").and_then(|v| v.as_str()) == Some("verify") { "local-verifier" } else { "local-runner" },
                    "computeLane": active.get("computeLane"),
                    "gpuName": active.get("gpuName"),
                    "pid": std::process::id(),
                    "containerName": Value::Null,
                    "elapsedMs": now_ms().saturating_sub(started),
                    "paused": self.paused,
                    "progress": {"percent": 0, "completedSteps": 0, "totalSteps": 0, "paused": self.paused},
                    "logs": self.logs.iter().rev().take(80).cloned().collect::<Vec<_>>(),
                })
            }),
            "researchCause": self.research_cause,
            "researchCauses": project::causes(),
            "boincWaiting": self.boinc_waiting,
            "boincStatus": if self.boinc_waiting { WAITING } else { "BOINC workloads ready" },
            "boincError": self.boinc_error,
            "coordinatorUrl": self.coordinator_url,
            "coordinatorConnected": self.coordinator_connected,
            "coordinatorStatus": self.coordinator_status,
            "verificationStatus": self.verification_status,
            "downloadRetry": {
                "active": self.download_retry_pending(),
                "waiting": self.download_retry_waiting(),
                "message": if self.download_retry_pending() { self.download_retry_message() } else { String::new() },
                "consecutiveFailures": self.consecutive_download_failures,
            },
            "deviceId": self.remote.as_ref().map(|c| c.identity.device_id.clone()),
            "contributorId": self.remote.as_ref().map(|c| c.identity.contributor_id.clone()),
            "defaultShader": project::current_project().map(|p| p.default_shader),
            "shaders": project::shaders(),
            "webgpuLoader": project::current_project().map(|p| p.loader).unwrap_or(json!({"id":"universal-loader","name":"Universal Loader"})),
            "causeCursors": self.cause_cursors,
            "catalogComplete": catalog_complete,
            "catalogTier": catalog_tier,
            "catalogProgress": catalog_progress,
            "coordinatorCatalog": self.coordinator_configured(),
            "catalogs": catalogs,
            "units": units,
            "unitsTotal": units_total,
            "unitsTruncated": units_truncated,
            "legacyLocalUnits": if self.coordinator_configured() {
                json!(self.units.iter().filter(|unit| !Self::is_remote(unit)).count())
            } else {
                json!(0)
            },
            "ledger": self
                .ledger
                .entries
                .iter()
                .rev()
                .take(STATUS_LEDGER_LIMIT)
                .map(slim_dashboard_ledger_entry)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>(),
            "ledgerTruncated": self.ledger.entries.len() > STATUS_LEDGER_LIMIT,
            "ledgerLength": self.ledger.entries.len(),
            "ledgerTip": self.ledger.last_hash(),
            "coordinatorLogs": self.logs.iter().rev().take(40).cloned().collect::<Vec<_>>(),
            "datasetCache": dataset_cache::status_json(&self.data_dir),
            "datasetCacheWarning": dataset_cache::warning_text(&self.data_dir),
            "researchLabel": cause.as_ref().map(|c| c.cause.clone()),
            "liveProgress": progress::snapshot(),
            "recoveryNotice": read_supervisor_notice(&self.data_dir).unwrap_or(Value::Null),
            "mission": {
                "studyTitle": mission.get("studyTitle").cloned().unwrap_or(Value::Null),
                "dataset": mission.get("dataset").cloned().unwrap_or(Value::Null),
                "license": mission.get("license").cloned().unwrap_or(Value::Null),
                "tier": current_tier,
            },
        })
    }

    fn dashboard_catalog(&self, cause_id: &str, cause_name: &str, include_slices: bool) -> Value {
        let slices = if include_slices || !self.coordinator_configured() {
            self.active_slices(cause_id)
        } else {
            Vec::new()
        };
        let size = if self.coordinator_configured() {
            self.coordinator_cause_stats(cause_id)
                .and_then(|row| row.get("total").and_then(|v| v.as_u64()))
                .filter(|total| *total > 0)
                .map(|total| total as usize)
                .unwrap_or_else(|| {
                    if slices.is_empty() {
                        self.active_slices(cause_id).len()
                    } else {
                        slices.len()
                    }
                })
        } else {
            slices.len()
        };
        let verified = if self.coordinator_configured() {
            self.dashboard_verified_count(cause_id)
        } else if include_slices {
            verified_slice_count(&slices, &self.dashboard_units(), cause_id)
        } else {
            verified_slice_count(
                &self.active_slices(cause_id),
                &self.dashboard_units(),
                cause_id,
            )
        };
        let tier = if self.coordinator_configured() {
            self.current_coordinator_tier(cause_id)
        } else {
            self.cause_tiers.get(cause_id).copied().unwrap_or(1)
        };
        let tier_size = if self.coordinator_configured() {
            self.current_tier_size(cause_id, tier)
        } else {
            slices.len()
        };
        json!({
            "id": cause_id,
            "cause": cause_name,
            "tier": tier,
            "tierLabel": tier_label(cause_id, tier),
            "tierSize": tier_size,
            "size": size,
            "verified": verified,
            "pending": self.dashboard_pending_count(cause_id),
            "verifiedScope": if self.coordinator_configured() { "coordinator" } else { "local" },
            "pendingScope": if self.coordinator_configured() { "device" } else { "local" },
            "mapLabel": if self.coordinator_configured() {
                self.coordinator_map_label(cause_id, tier)
            } else {
                "Slice map".into()
            },
            "mapScope": if self.coordinator_configured() { "device" } else { "local" },
            "slices": if include_slices {
                let unit_index = self.slice_unit_index(cause_id);
                slices.iter().enumerate().map(|(index, s)| {
                    let slice_index = s.get("index").and_then(|v| v.as_u64()).unwrap_or(index as u64);
                    let slice_tier = s.get("tier").and_then(|v| v.as_u64()).unwrap_or(tier as u64);
                    let unit = unit_index.get(&(slice_tier, slice_index)).copied();
                    json!({
                        "index": slice_index,
                        "id": s.get("id"),
                        "label": s.get("label"),
                        "progress": s.get("progress"),
                        "tier": slice_tier,
                        "unitId": unit.and_then(|u| u.get("unitId")).cloned().unwrap_or(Value::Null),
                        "status": unit.and_then(|u| u.get("status")).cloned().unwrap_or(Value::Null),
                        "displayStatus": unit
                            .and_then(|u| u.get("status"))
                            .and_then(|v| v.as_str())
                            .map(display_status)
                            .unwrap_or(""),
                        "resultSummary": unit.and_then(|u| u.get("resultSummary")).cloned().unwrap_or(Value::Null),
                        "elapsedMs": unit
                            .and_then(|u| u.get("compute"))
                            .and_then(|c| c.get("elapsedMs"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    })
                }).collect::<Vec<_>>()
            } else {
                Vec::<Value>::new()
            },
        })
    }

    fn balances(&self) -> Value {
        let mut compute_ms = 0u64;
        let mut unique = 0u64;
        for unit in &self.units {
            if unit.get("status").and_then(|v| v.as_str()) != Some("verified") {
                continue;
            }
            // Node local-pilot units were never coordinator 2-of-2 verified.
            if self.coordinator_configured() && !Self::is_remote(unit) {
                continue;
            }
            unique += 1;
            compute_ms += unit
                .get("compute")
                .and_then(|c| c.get("elapsedMs"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
        }
        let pay = credits_for(compute_ms);
        json!({
            "credits": pay.0,
            "usd": pay.1,
            "estimatedPaidTierUsd": pay.1,
            "realUsd": 0,
            "verifiedUniqueSlices": unique,
            "verifiedComputeMs": compute_ms,
            "verifiedToday": self.verified_today(),
            "postedUsdPerHour": POSTED_USD_PER_HOUR,
            "cruncherShare": CRUNCHER_SHARE,
            "simulated": true,
        })
    }

    fn verified_today(&self) -> u64 {
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        self.ledger
            .entries
            .iter()
            .filter(|entry| entry.kind == "unit_verified" && entry.ts.starts_with(&today))
            .count() as u64
    }
}

fn catalog_progress_text(catalog: Option<&Value>, coordinator: bool) -> String {
    let Some(catalog) = catalog else {
        return "0 of 0 verified".into();
    };
    let verified = catalog
        .get("verified")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let total = catalog.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let pending = catalog.get("pending").and_then(|v| v.as_u64()).unwrap_or(0);
    let tier = catalog
        .get("tierLabel")
        .and_then(|v| v.as_str())
        .unwrap_or("Tier 1");
    if total > 0 && verified >= total {
        format!("Catalog complete: {verified}/{total} slices processed")
    } else if coordinator {
        let tier_size = catalog
            .get("tierSize")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mut text = format!(
            "All tiers · {verified} of {total} verified by the coordinator · current tier: {tier}"
        );
        if tier_size > 0 && !tier.contains(&tier_size.to_string()) {
            text.push_str(&format!(" ({tier_size} slices)"));
        }
        if pending > 0 {
            text.push_str(&format!(
                " · this device: {pending} waiting for confirmation"
            ));
        }
        text
    } else {
        format!("{tier} · {verified} of {total} verified")
    }
}

fn unit_tier(unit: &Value) -> Option<u32> {
    if let Some(tier) = unit
        .get("slice")
        .and_then(|slice| slice.get("tier"))
        .and_then(|v| v.as_u64())
    {
        return Some(tier as u32);
    }
    let unit_id = unit.get("unitId").and_then(|v| v.as_str())?;
    let rest = unit_id.rsplit_once("-t")?.1;
    rest.split('-').next()?.parse().ok()
}

fn verified_slice_count(slices: &[Value], units: &[&Value], cause: &str) -> usize {
    let verified: HashSet<String> = units
        .iter()
        .filter(|unit| {
            unit.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                && unit.get("status").and_then(|v| v.as_str()) == Some("verified")
        })
        .filter_map(|unit| {
            unit.get("slice")
                .and_then(|slice| slice.get("id"))
                .and_then(|v| v.as_str())
                .map(|id| id.to_string())
        })
        .collect();
    slices
        .iter()
        .filter(|slice| {
            slice
                .get("id")
                .and_then(|v| v.as_str())
                .map(|id| verified.contains(id))
                .unwrap_or(false)
        })
        .count()
}

pub fn is_download_failure(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    let http_fetch = lower.contains("http ")
        && lower.contains(" for http")
        && ["404", "403", "401", "429", "500", "502", "503", "504"]
            .iter()
            .any(|code| lower.contains(&format!("http {code}")));
    http_fetch
        || lower.contains("failed to fetch")
        || lower.contains("dataset url missing")
        || lower.contains("error sending request")
        || lower.contains("error decoding response body")
        || lower.contains("operation timed out")
        || lower.contains("request timed out")
        || lower.contains("deadline has elapsed")
        || lower.contains("missing a download url")
        || lower.contains("not enough space on the disk")
        || lower.contains("no space left")
        || lower.contains("os error 112")
        || lower.contains("os error 28")
        || (lower.contains("physionet.org/files/chbmit")
            && (lower.contains("ds00") || lower.contains("nm00") || lower.contains("siena")))
}

fn download_retry_delay_ms(failures: u32) -> u64 {
    if let Ok(raw) = std::env::var("PBD_DOWNLOAD_RETRY_MS") {
        if let Ok(value) = raw.parse::<u64>() {
            return value;
        }
    }
    match failures {
        0 | 1 => 5_000,
        2 => 15_000,
        3 => 30_000,
        _ => 60_000,
    }
}

fn unit_retry_waiting(unit: &Value) -> bool {
    unit.get("retryAfterMs")
        .and_then(|v| v.as_u64())
        .map(|when| when > now_ms())
        .unwrap_or(false)
}

fn known_tier_size(cause: &str, tier: u32) -> usize {
    if tier <= 1 {
        return slices_for(cause).len();
    }
    let packed = expansion_slices(cause, tier, "");
    if !packed.is_empty() {
        return packed.len();
    }
    0
}

fn display_status(status: &str) -> &'static str {
    match status {
        "assigned" | "verifying" | "unverified" => "running",
        "awaiting_quorum" => "waiting for confirmation",
        "verified" => "verified",
        "quarantined" => "quarantined",
        "queued" => "queued",
        _ => "unknown",
    }
}

fn slim_dashboard_ledger_entry(entry: &crate::ledger::LedgerEntry) -> Value {
    let payload = &entry.payload;
    json!({
        "seq": entry.seq,
        "ts": entry.ts,
        "type": entry.kind,
        "payload": {
            "unitId": payload.get("unitId").cloned().unwrap_or(Value::Null),
            "role": payload.get("role").cloned().unwrap_or(Value::Null),
            "sha256": payload.get("sha256").cloned().unwrap_or(Value::Null),
            "credits": payload.get("credits").cloned().unwrap_or(Value::Null),
            "usd": payload.get("usd").cloned().unwrap_or(Value::Null),
            "reason": payload.get("reason").cloned().unwrap_or(Value::Null),
            "researchCause": payload.get("researchCause").cloned().unwrap_or(Value::Null),
        },
        "prevHash": entry.prev_hash,
        "hash": entry.hash,
    })
}

fn slim_dashboard_unit(unit: &Value) -> Value {
    let status = unit.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let mut slice = unit.get("slice").cloned().unwrap_or(Value::Null);
    if slice.get("index").is_none() {
        if let Some(index) = unit.get("unitIndex").and_then(|v| v.as_u64()) {
            slice["index"] = json!(index.saturating_sub(1));
        }
    }
    if slice.get("tier").is_none() {
        if let Some(tier) = unit_tier(unit) {
            slice["tier"] = json!(tier);
        }
    }
    let cause_id = unit
        .get("researchCause")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let labels = unit_labels(cause_id, unit);
    json!({
        "unitId": unit.get("unitId"),
        "experimentName": labels.get("studyTitle").cloned().or_else(|| unit.get("experimentName").cloned()).unwrap_or(Value::Null),
        "researchCause": unit.get("researchCause"),
        "researchLabel": unit.get("researchLabel"),
        "studyTitle": labels.get("studyTitle").cloned().or_else(|| unit.get("studyTitle").cloned()).unwrap_or(Value::Null),
        "dataset": labels.get("dataset").cloned().or_else(|| unit.get("dataset").cloned()).unwrap_or(Value::Null),
        "license": labels.get("license").cloned().or_else(|| unit.get("license").cloned()).unwrap_or(Value::Null),
        "inputLabel": unit.get("inputLabel"),
        "slice": slice,
        "sliceProgress": unit.get("slice").and_then(|s| s.get("progress")).cloned()
            .or_else(|| unit.get("inputLabel").cloned())
            .unwrap_or(Value::Null),
        "sliceIndex": slice.get("index").cloned().unwrap_or(Value::Null),
        "resultSummary": unit.get("resultSummary"),
        "status": status,
        "displayStatus": display_status(status),
        "sha256": unit.get("sha256"),
        "compute": unit.get("compute"),
        "verify": unit.get("verify"),
        "remote": unit.get("remote").cloned().unwrap_or(json!(false)),
        "unitIndex": unit.get("unitIndex"),
        "bundleSha256": unit.get("bundleSha256").cloned().or_else(|| unit.get("bundle_sha256").cloned()).unwrap_or(Value::Null),
        "bundleGeneration": unit.get("bundleGeneration").cloned().or_else(|| unit.get("bundle_generation").cloned()).unwrap_or(Value::Null),
    })
}

fn next_unit_index(units: &[Value]) -> usize {
    units
        .iter()
        .filter_map(|u| u.get("unitId").and_then(|v| v.as_str()))
        .filter_map(|id| id.rsplit('-').next()?.parse::<usize>().ok())
        .max()
        .unwrap_or(0)
        + 1
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn credits_for(elapsed_ms: u64) -> (f64, f64) {
    let hours = elapsed_ms as f64 / 3_600_000.0;
    let researcher = POSTED_USD_PER_HOUR * hours;
    let cruncher = researcher * CRUNCHER_SHARE;
    let credits = cruncher / CREDIT_USD;
    (
        (credits * 1e6).round() / 1e6,
        (cruncher * 1e6).round() / 1e6,
    )
}

struct AssignedJob {
    unit: Value,
    cause: String,
    unit_id: String,
    bundle_generation: u64,
    data_dir: PathBuf,
    project_dir: Option<PathBuf>,
    use_gpu: bool,
    lane: String,
    gpu_name: Option<String>,
    started: u64,
    lease_guard: Option<LeaseGuard>,
}

impl AssignedJob {
    fn take_lease_guard(&mut self) -> Option<LeaseGuard> {
        self.lease_guard.take()
    }

    fn clone_for_worker(&self) -> Self {
        Self {
            unit: self.unit.clone(),
            cause: self.cause.clone(),
            unit_id: self.unit_id.clone(),
            bundle_generation: self.bundle_generation,
            data_dir: self.data_dir.clone(),
            project_dir: self.project_dir.clone(),
            use_gpu: self.use_gpu,
            lane: self.lane.clone(),
            gpu_name: self.gpu_name.clone(),
            started: self.started,
            lease_guard: None,
        }
    }
}

fn read_supervisor_notice(data_dir: &Path) -> Option<Value> {
    let path = data_dir.join("runner-supervisor.json");
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let message = value.get("message").and_then(|v| v.as_str()).unwrap_or("");
    if message.is_empty() {
        return None;
    }
    Some(json!({
        "message": message,
        "restarts": value.get("restarts").cloned().unwrap_or(json!(0)),
        "lastExitCode": value.get("lastExitCode").cloned().unwrap_or(Value::Null),
        "updatedAt": value.get("updatedAt").cloned().unwrap_or(Value::Null),
    }))
}

fn unit_timeout() -> std::time::Duration {
    let secs = std::env::var("PBD_UNIT_TIMEOUT_SEC")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(45 * 60);
    std::time::Duration::from_secs(secs)
}

fn unit_timeout_for(cause: &str) -> std::time::Duration {
    if crate::vina::is_vina_cause(cause) {
        let secs = std::env::var("PBD_UNIT_TIMEOUT_SEC")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(90 * 60);
        return std::time::Duration::from_secs(secs);
    }
    unit_timeout()
}

fn params_bytes(params: &[u32; 8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    for p in params {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

pub fn cause_exhausted_from_stats(stats: &Value, cause: &str) -> bool {
    if stats.get("catalog_ready").and_then(|v| v.as_bool()) == Some(false)
        || stats.get("catalog_expanding").and_then(|v| v.as_bool()) == Some(true)
    {
        return false;
    }
    stats
        .get("causes")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .find(|row| row.get("cause_id").and_then(|v| v.as_str()) == Some(cause))
        .map(|row| {
            if row.get("catalog_complete").and_then(|v| v.as_bool()) == Some(false) {
                return false;
            }
            let total = row.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
            let verified = row.get("verified").and_then(|v| v.as_u64()).unwrap_or(0);
            total > 0 && verified >= total
        })
        .unwrap_or(false)
}

pub fn stay_on_cause_until_exhausted(
    current: &str,
    catalog_complete: bool,
    tier: u32,
    max: u32,
    has_open_work: bool,
) -> bool {
    if has_open_work {
        return true;
    }
    if !catalog_complete {
        return true;
    }
    tier < max || current.is_empty()
}

#[allow(dead_code)]
fn _slice_at(cause: &str, index: usize) -> Option<Value> {
    slice_at(cause, index)
}

pub fn data_dir_from(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(test)]
mod finished_cause_cleanup_tests {
    use super::*;
    use crate::dataset_cache::{self, cache_dir};

    fn write_cached(data_dir: &Path, cause: &str, name: &str) -> PathBuf {
        let dir = cache_dir(data_dir).join(cause);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, b"dataset").unwrap();
        path
    }

    #[test]
    fn coordinator_cleanup_drops_exhausted_cause_and_keeps_active_or_open_files() {
        let dir = tempfile::tempdir().unwrap();
        let previous_url = std::env::var("PBD_BOINC_SERVER_URL").ok();
        std::env::set_var("PBD_BOINC_SERVER_URL", "http://127.0.0.1:9");
        std::env::set_var("PBD_DATASET_CACHE_GB", "20");
        std::env::set_var("PBD_DATASET_MIN_FREE_GB", "0");

        let epilepsy = write_cached(dir.path(), "epilepsy", "chb01_03.edf");
        let parkinsons = write_cached(dir.path(), "parkinsons", "parkinsons.data");
        let lung = write_cached(dir.path(), "lung-cancer", "chembl-egfr-ic50.json");

        let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
        {
            let mut inner = coordinator.lock_inner();
            inner.coordinator_url = Some("http://127.0.0.1:9".into());
            inner.research_cause = "epilepsy".into();
            inner.coordinator_stats = Some(json!({
                "catalog_ready": true,
                "catalog_expanding": false,
                "causes": [
                    {"cause_id": "epilepsy", "total": 10, "verified": 4, "catalog_complete": true},
                    {"cause_id": "parkinsons", "total": 6, "verified": 6, "catalog_complete": true},
                    {"cause_id": "lung-cancer", "total": 5, "verified": 5, "catalog_complete": true}
                ]
            }));
            inner.units = vec![json!({
                "unitId": "lung-open",
                "remote": true,
                "status": "awaiting_quorum",
                "researchCause": "lung-cancer",
                "slice": {"file": "chembl-egfr-ic50.json", "id": "egfr"}
            })];
            inner.cleanup_finished_cause_datasets();
        }

        assert!(epilepsy.exists(), "active unfinished cause datasets stay");
        assert!(!parkinsons.exists(), "exhausted cause datasets are deleted");
        assert!(
            lung.exists(),
            "open-unit files stay even after the cause catalog is done"
        );

        match previous_url {
            Some(value) => std::env::set_var("PBD_BOINC_SERVER_URL", value),
            None => std::env::remove_var("PBD_BOINC_SERVER_URL"),
        }
        let _ = dataset_cache::status_json(dir.path());
    }
}
