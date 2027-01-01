use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const EVENT_CAP: usize = 24;
const RELAXED: Ordering = Ordering::Relaxed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Idle = 0,
    Leasing = 1,
    Downloading = 2,
    VerifyingHash = 3,
    Preparing = 4,
    Computing = 5,
    Hashing = 6,
    Submitting = 7,
    WaitingQuorum = 8,
    WaitingWork = 9,
    Paused = 10,
}

impl Phase {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Leasing,
            2 => Self::Downloading,
            3 => Self::VerifyingHash,
            4 => Self::Preparing,
            5 => Self::Computing,
            6 => Self::Hashing,
            7 => Self::Submitting,
            8 => Self::WaitingQuorum,
            9 => Self::WaitingWork,
            10 => Self::Paused,
            _ => Self::Idle,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Leasing => "leasing",
            Self::Downloading => "downloading",
            Self::VerifyingHash => "verifying_hash",
            Self::Preparing => "preparing",
            Self::Computing => "computing",
            Self::Hashing => "hashing",
            Self::Submitting => "submitting",
            Self::WaitingQuorum => "waiting_quorum",
            Self::WaitingWork => "waiting_work",
            Self::Paused => "paused",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Leasing => "Asking for the next work unit",
            Self::Downloading => "Downloading research data",
            Self::VerifyingHash => "Checking the download",
            Self::Preparing => "Preparing the data",
            Self::Computing => "Computing on this device",
            Self::Hashing => "Sealing the result",
            Self::Submitting => "Sending the result",
            Self::WaitingQuorum => "Waiting for a second device to confirm",
            Self::WaitingWork => "Waiting for work",
            Self::Paused => "Paused",
        }
    }

    fn determinate(self) -> bool {
        matches!(
            self,
            Self::Downloading | Self::VerifyingHash | Self::Preparing | Self::Computing
        )
    }
}

struct Meta {
    unit_id: String,
    cause: String,
    cause_label: String,
    study_title: String,
    slice_label: String,
    file_name: String,
    lane: String,
    gpu_name: String,
    role: String,
    detail: String,
    last_completed_unit: String,
    last_completed_label: String,
    last_completed_at_ms: u64,
    last_completed_ms: u64,
    hold_detail: String,
    events: VecDeque<Value>,
}

struct Tracker {
    phase: AtomicU8,
    paused: AtomicBool,
    activity_hold: AtomicBool,
    pulse: AtomicU64,
    unit_started_ms: AtomicU64,
    phase_started_ms: AtomicU64,
    bytes_done: AtomicU64,
    bytes_total: AtomicU64,
    hash_done: AtomicU64,
    hash_total: AtomicU64,
    prepare_done: AtomicU64,
    prepare_total: AtomicU64,
    compute_done: AtomicU64,
    compute_total: AtomicU64,
    dispatches: AtomicU64,
    download_started_ms: AtomicU64,
    compute_started_ms: AtomicU64,
    meta: Mutex<Meta>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn tracker() -> &'static Tracker {
    static TRACKER: OnceLock<Tracker> = OnceLock::new();
    TRACKER.get_or_init(|| Tracker {
        phase: AtomicU8::new(Phase::WaitingWork as u8),
        paused: AtomicBool::new(false),
        activity_hold: AtomicBool::new(false),
        pulse: AtomicU64::new(0),
        unit_started_ms: AtomicU64::new(0),
        phase_started_ms: AtomicU64::new(now_ms()),
        bytes_done: AtomicU64::new(0),
        bytes_total: AtomicU64::new(0),
        hash_done: AtomicU64::new(0),
        hash_total: AtomicU64::new(0),
        prepare_done: AtomicU64::new(0),
        prepare_total: AtomicU64::new(0),
        compute_done: AtomicU64::new(0),
        compute_total: AtomicU64::new(0),
        dispatches: AtomicU64::new(0),
        download_started_ms: AtomicU64::new(0),
        compute_started_ms: AtomicU64::new(0),
        meta: Mutex::new(Meta {
            unit_id: String::new(),
            cause: String::new(),
            cause_label: String::new(),
            study_title: String::new(),
            slice_label: String::new(),
            file_name: String::new(),
            lane: String::new(),
            gpu_name: String::new(),
            role: String::new(),
            detail: String::new(),
            last_completed_unit: String::new(),
            last_completed_label: String::new(),
            last_completed_at_ms: 0,
            last_completed_ms: 0,
            hold_detail: String::new(),
            events: VecDeque::new(),
        }),
    })
}

fn lock_meta() -> std::sync::MutexGuard<'static, Meta> {
    tracker()
        .meta
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn bump_pulse() {
    tracker().pulse.fetch_add(1, RELAXED);
}

pub fn pulse() {
    bump_pulse();
}

fn set_phase_inner(phase: Phase, detail: Option<&str>, log: bool) {
    let t = tracker();
    let previous = Phase::from_u8(t.phase.swap(phase as u8, RELAXED));
    if previous != phase {
        t.phase_started_ms.store(now_ms(), RELAXED);
    }
    if let Some(text) = detail {
        lock_meta().detail = text.to_string();
    } else if previous != phase {
        lock_meta().detail.clear();
    }
    bump_pulse();
    if log && previous != phase {
        push_event(phase.label());
    }
}

pub fn set_phase(phase: Phase) {
    set_phase_inner(phase, None, true);
}

pub fn set_phase_detail(phase: Phase, detail: &str) {
    set_phase_inner(phase, Some(detail), true);
}

pub fn set_paused(paused: bool) {
    tracker().paused.store(paused, RELAXED);
    if paused {
        tracker().activity_hold.store(false, RELAXED);
        set_phase_inner(Phase::Paused, Some("Lending is paused."), true);
    }
}

pub fn set_activity_hold(detail: &str) {
    if tracker().paused.load(RELAXED) {
        return;
    }
    let already = tracker().activity_hold.swap(true, RELAXED);
    {
        let mut meta = lock_meta();
        meta.hold_detail = detail.to_string();
        meta.detail = detail.to_string();
    }
    if !already {
        set_phase_inner(Phase::Paused, Some(detail), true);
    } else {
        bump_pulse();
    }
}

pub fn clear_activity_hold() {
    if !tracker().activity_hold.swap(false, RELAXED) {
        return;
    }
    lock_meta().hold_detail.clear();
    bump_pulse();
}

pub fn activity_hold() -> bool {
    tracker().activity_hold.load(RELAXED)
}

pub fn begin_unit(
    unit_id: &str,
    cause: &str,
    cause_label: &str,
    study_title: &str,
    slice_label: &str,
    role: &str,
    lane: &str,
    gpu_name: Option<&str>,
) {
    let t = tracker();
    t.paused.store(false, RELAXED);
    t.activity_hold.store(false, RELAXED);
    t.unit_started_ms.store(now_ms(), RELAXED);
    t.bytes_done.store(0, RELAXED);
    t.bytes_total.store(0, RELAXED);
    t.hash_done.store(0, RELAXED);
    t.hash_total.store(0, RELAXED);
    t.prepare_done.store(0, RELAXED);
    t.prepare_total.store(0, RELAXED);
    t.compute_done.store(0, RELAXED);
    t.compute_total.store(0, RELAXED);
    t.dispatches.store(0, RELAXED);
    t.download_started_ms.store(0, RELAXED);
    t.compute_started_ms.store(0, RELAXED);
    {
        let mut meta = lock_meta();
        meta.unit_id = unit_id.to_string();
        meta.cause = cause.to_string();
        meta.cause_label = cause_label.to_string();
        meta.study_title = study_title.to_string();
        meta.slice_label = slice_label.to_string();
        meta.file_name.clear();
        meta.lane = lane.to_string();
        meta.gpu_name = gpu_name.unwrap_or("").to_string();
        meta.role = role.to_string();
        meta.detail.clear();
    }
    set_phase_inner(Phase::Preparing, None, false);
    let verb = if role == "verify" {
        "Started checking"
    } else {
        "Started work on"
    };
    let label = if slice_label.is_empty() {
        unit_id.to_string()
    } else {
        slice_label.to_string()
    };
    push_event(&format!("{verb} {label}"));
}

pub fn set_file_name(name: &str) {
    lock_meta().file_name = name.to_string();
}

pub fn begin_download(file_name: &str, total: Option<u64>) {
    let t = tracker();
    t.bytes_done.store(0, RELAXED);
    t.bytes_total.store(total.unwrap_or(0), RELAXED);
    t.download_started_ms.store(now_ms(), RELAXED);
    set_file_name(file_name);
    let detail = if file_name.is_empty() {
        "Downloading research data".to_string()
    } else {
        format!("Downloading {file_name}")
    };
    set_phase_inner(Phase::Downloading, Some(&detail), true);
}

pub fn add_download_bytes(n: u64) {
    if n == 0 {
        return;
    }
    tracker().bytes_done.fetch_add(n, RELAXED);
    bump_pulse();
}

pub fn set_download_total(total: u64) {
    tracker().bytes_total.store(total, RELAXED);
}

pub fn begin_hash(file_name: &str, total: u64) {
    let t = tracker();
    t.hash_done.store(0, RELAXED);
    t.hash_total.store(total, RELAXED);
    if !file_name.is_empty() {
        set_file_name(file_name);
    }
    let detail = if file_name.is_empty() {
        "Checking the download".to_string()
    } else {
        format!("Checking {file_name}")
    };
    set_phase_inner(Phase::VerifyingHash, Some(&detail), true);
}

pub fn set_hash_bytes(done: u64, total: u64) {
    let t = tracker();
    t.hash_done.store(done, RELAXED);
    if total > 0 {
        t.hash_total.store(total, RELAXED);
    }
    bump_pulse();
}

pub fn begin_prepare(detail: &str) {
    tracker().prepare_done.store(0, RELAXED);
    set_phase_inner(Phase::Preparing, Some(detail), true);
}

pub fn set_prepare_progress(done: u64, total: u64) {
    let t = tracker();
    t.prepare_done.store(done, RELAXED);
    t.prepare_total.store(total, RELAXED);
    bump_pulse();
}

pub fn begin_compute(lane: &str, total: u64) {
    let t = tracker();
    t.compute_done.store(0, RELAXED);
    t.compute_total.store(total, RELAXED);
    t.compute_started_ms.store(now_ms(), RELAXED);
    if !lane.is_empty() {
        lock_meta().lane = lane.to_string();
    }
    let detail = if lane == "wgpu" || lane == "gpu" {
        "Computing on the GPU"
    } else {
        "Computing on the CPU"
    };
    set_phase_inner(Phase::Computing, Some(detail), true);
}

pub fn set_compute_total(total: u64) {
    tracker().compute_total.store(total, RELAXED);
}

pub fn set_compute_done(done: u64) {
    tracker().compute_done.store(done, RELAXED);
    bump_pulse();
}

pub fn add_compute_done(n: u64) {
    if n == 0 {
        return;
    }
    tracker().compute_done.fetch_add(n, RELAXED);
    bump_pulse();
}

pub fn note_dispatch() {
    tracker().dispatches.fetch_add(1, RELAXED);
    bump_pulse();
}

pub fn begin_hashing_result() {
    set_phase_inner(Phase::Hashing, Some("Sealing the result"), true);
}

pub fn begin_submit() {
    set_phase_inner(Phase::Submitting, Some("Sending the result"), true);
}

pub fn waiting_for_confirmation() {
    set_phase_inner(
        Phase::WaitingQuorum,
        Some("Waiting for a second device to confirm this result"),
        true,
    );
}

pub fn waiting_for_work(detail: &str) {
    let mut meta = lock_meta();
    meta.unit_id.clear();
    meta.slice_label.clear();
    meta.file_name.clear();
    meta.role.clear();
    drop(meta);
    tracker().unit_started_ms.store(0, RELAXED);
    set_phase_inner(Phase::WaitingWork, Some(detail), false);
}

pub fn complete_unit(unit_id: &str, label: &str, elapsed_ms: u64, awaiting_confirmation: bool) {
    {
        let mut meta = lock_meta();
        meta.last_completed_unit = unit_id.to_string();
        meta.last_completed_label = if label.is_empty() {
            unit_id.to_string()
        } else {
            label.to_string()
        };
        meta.last_completed_at_ms = now_ms();
        meta.last_completed_ms = elapsed_ms;
    }
    push_event(&format!(
        "Finished {} in {}",
        if label.is_empty() { unit_id } else { label },
        format_duration(elapsed_ms)
    ));
    if awaiting_confirmation {
        waiting_for_confirmation();
    } else {
        waiting_for_work("Ready for the next work unit");
    }
}

pub fn fail_unit(message: &str) {
    push_event(message);
    waiting_for_work(message);
}

pub fn push_event(line: &str) {
    let mut meta = lock_meta();
    meta.events.push_back(json!({
        "t": now_ms(),
        "line": line,
    }));
    while meta.events.len() > EVENT_CAP {
        meta.events.pop_front();
    }
}

fn format_duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let secs = ms / 1000;
    if secs < 60 {
        return format!("{secs}s");
    }
    format!("{}m {:02}s", secs / 60, secs % 60)
}

fn percent(done: u64, total: u64) -> Option<u64> {
    if total == 0 {
        None
    } else {
        Some(((done.min(total) as f64 / total as f64) * 100.0).round() as u64)
    }
}

fn eta_ms(done: u64, total: u64, elapsed_ms: u64) -> Option<u64> {
    if done == 0 || total <= done || elapsed_ms == 0 {
        None
    } else {
        Some(elapsed_ms.saturating_mul(total - done) / done)
    }
}

fn lane_label(lane: &str) -> &'static str {
    match lane {
        "wgpu" | "gpu" | "webgpu" => "GPU",
        "local-cpu" | "cpu" => "CPU",
        _ => "",
    }
}

pub fn snapshot() -> Value {
    let t = tracker();
    let now = now_ms();
    let user_paused = t.paused.load(RELAXED);
    let activity_hold = t.activity_hold.load(RELAXED);
    let paused = user_paused || activity_hold;
    let phase = if paused {
        Phase::Paused
    } else {
        Phase::from_u8(t.phase.load(RELAXED))
    };
    let unit_started = t.unit_started_ms.load(RELAXED);
    let phase_started = t.phase_started_ms.load(RELAXED);
    let elapsed_ms = if unit_started == 0 {
        now.saturating_sub(phase_started)
    } else {
        now.saturating_sub(unit_started)
    };
    let phase_elapsed_ms = now.saturating_sub(phase_started);
    let bytes_done = t.bytes_done.load(RELAXED);
    let bytes_total = t.bytes_total.load(RELAXED);
    let hash_done = t.hash_done.load(RELAXED);
    let hash_total = t.hash_total.load(RELAXED);
    let prepare_done = t.prepare_done.load(RELAXED);
    let prepare_total = t.prepare_total.load(RELAXED);
    let compute_done = t.compute_done.load(RELAXED);
    let compute_total = t.compute_total.load(RELAXED);
    let download_started = t.download_started_ms.load(RELAXED);
    let compute_started = t.compute_started_ms.load(RELAXED);
    let download_elapsed = if download_started == 0 {
        0
    } else {
        now.saturating_sub(download_started)
    };
    let compute_elapsed = if compute_started == 0 {
        phase_elapsed_ms
    } else {
        now.saturating_sub(compute_started)
    };
    let bytes_per_sec = if download_elapsed > 0 {
        bytes_done.saturating_mul(1000) / download_elapsed
    } else {
        0
    };
    let download_eta = if bytes_per_sec > 0 && bytes_total > bytes_done {
        Some((bytes_total - bytes_done).saturating_mul(1000) / bytes_per_sec)
    } else {
        None
    };
    let (step_done, step_total) = match phase {
        Phase::Downloading => (bytes_done, bytes_total),
        Phase::VerifyingHash => (hash_done, hash_total),
        Phase::Preparing => (prepare_done, prepare_total),
        Phase::Computing => (compute_done, compute_total),
        _ => (0, 0),
    };
    let determinate = phase.determinate() && step_total > 0;
    let pct = if determinate {
        percent(step_done, step_total)
    } else {
        None
    };
    let eta = match phase {
        Phase::Downloading => download_eta,
        Phase::VerifyingHash => eta_ms(hash_done, hash_total, phase_elapsed_ms),
        Phase::Preparing => eta_ms(prepare_done, prepare_total, phase_elapsed_ms),
        Phase::Computing => eta_ms(compute_done, compute_total, compute_elapsed),
        _ => None,
    };
    let meta = lock_meta();
    let lane = meta.lane.clone();
    let phase_label = if activity_hold && !user_paused && !meta.hold_detail.is_empty() {
        meta.hold_detail.clone()
    } else {
        phase.label().to_string()
    };
    let detail = if activity_hold && !user_paused && !meta.hold_detail.is_empty() {
        meta.hold_detail.clone()
    } else {
        meta.detail.clone()
    };
    json!({
        "nowMs": now,
        "pulse": t.pulse.load(RELAXED),
        "paused": paused,
        "userPaused": user_paused,
        "activityHold": activity_hold,
        "phase": phase.id(),
        "phaseLabel": phase_label,
        "detail": detail,
        "determinate": determinate,
        "percent": pct,
        "unitId": if meta.unit_id.is_empty() { Value::Null } else { json!(meta.unit_id) },
        "researchCause": meta.cause,
        "researchLabel": meta.cause_label,
        "studyTitle": meta.study_title,
        "sliceLabel": meta.slice_label,
        "fileName": meta.file_name,
        "role": meta.role,
        "computeLane": lane,
        "laneLabel": lane_label(&lane),
        "gpuName": if meta.gpu_name.is_empty() { Value::Null } else { json!(meta.gpu_name) },
        "elapsedMs": elapsed_ms,
        "phaseElapsedMs": phase_elapsed_ms,
        "etaMs": eta,
        "download": {
            "bytesDone": bytes_done,
            "bytesTotal": if bytes_total == 0 { Value::Null } else { json!(bytes_total) },
            "bytesPerSec": bytes_per_sec,
            "etaMs": download_eta,
            "elapsedMs": download_elapsed,
        },
        "hash": {
            "bytesDone": hash_done,
            "bytesTotal": if hash_total == 0 { Value::Null } else { json!(hash_total) },
        },
        "prepare": {
            "done": prepare_done,
            "total": if prepare_total == 0 { Value::Null } else { json!(prepare_total) },
        },
        "compute": {
            "done": compute_done,
            "total": if compute_total == 0 { Value::Null } else { json!(compute_total) },
            "dispatches": t.dispatches.load(RELAXED),
            "elapsedMs": compute_elapsed,
            "etaMs": eta_ms(compute_done, compute_total, compute_elapsed),
        },
        "lastCompleted": if meta.last_completed_unit.is_empty() {
            Value::Null
        } else {
            json!({
                "unitId": meta.last_completed_unit,
                "label": meta.last_completed_label,
                "atMs": meta.last_completed_at_ms,
                "elapsedMs": meta.last_completed_ms,
            })
        },
        "events": meta.events.iter().cloned().collect::<Vec<_>>(),
        "steps": [
            {"id": "leasing", "label": "Get work"},
            {"id": "downloading", "label": "Download"},
            {"id": "verifying_hash", "label": "Check file"},
            {"id": "preparing", "label": "Prepare"},
            {"id": "computing", "label": "Compute"},
            {"id": "hashing", "label": "Seal"},
            {"id": "submitting", "label": "Send"},
            {"id": "waiting_quorum", "label": "Confirm"},
        ],
    })
}

#[doc(hidden)]
pub fn lock_for_tests() -> std::sync::MutexGuard<'static, ()> {
    static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    TEST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner())
}

#[doc(hidden)]
pub fn reset_for_tests() {
    let t = tracker();
    t.phase.store(Phase::WaitingWork as u8, RELAXED);
    t.paused.store(false, RELAXED);
    t.activity_hold.store(false, RELAXED);
    t.pulse.store(0, RELAXED);
    t.unit_started_ms.store(0, RELAXED);
    t.phase_started_ms.store(now_ms(), RELAXED);
    t.bytes_done.store(0, RELAXED);
    t.bytes_total.store(0, RELAXED);
    t.hash_done.store(0, RELAXED);
    t.hash_total.store(0, RELAXED);
    t.prepare_done.store(0, RELAXED);
    t.prepare_total.store(0, RELAXED);
    t.compute_done.store(0, RELAXED);
    t.compute_total.store(0, RELAXED);
    t.dispatches.store(0, RELAXED);
    t.download_started_ms.store(0, RELAXED);
    t.compute_started_ms.store(0, RELAXED);
    let mut meta = lock_meta();
    *meta = Meta {
        unit_id: String::new(),
        cause: String::new(),
        cause_label: String::new(),
        study_title: String::new(),
        slice_label: String::new(),
        file_name: String::new(),
        lane: String::new(),
        gpu_name: String::new(),
        role: String::new(),
        detail: String::new(),
        last_completed_unit: String::new(),
        last_completed_label: String::new(),
        last_completed_at_ms: 0,
        last_completed_ms: 0,
        hold_detail: String::new(),
        events: VecDeque::new(),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        lock_for_tests()
    }

    #[test]
    fn download_snapshot_reports_speed_percent_and_eta() {
        let _g = guard();
        reset_for_tests();
        begin_unit("wu-1", "epilepsy", "Epilepsy", "EEG study", "Slice 1", "compute", "local-cpu", None);
        begin_download("sample.edf", Some(1_000_000));
        add_download_bytes(250_000);
        thread::sleep(Duration::from_millis(40));
        add_download_bytes(250_000);
        let snap = snapshot();
        assert_eq!(snap["phase"], "downloading");
        assert_eq!(snap["download"]["bytesDone"], 500_000);
        assert_eq!(snap["download"]["bytesTotal"], 1_000_000);
        assert_eq!(snap["percent"], 50);
        assert_eq!(snap["determinate"], true);
        assert!(snap["download"]["bytesPerSec"].as_u64().unwrap() > 0);
        assert!(snap["etaMs"].as_u64().is_some());
        assert!(snap["pulse"].as_u64().unwrap() > 0);
    }

    #[test]
    fn compute_progress_and_last_completed_are_exposed() {
        let _g = guard();
        reset_for_tests();
        begin_unit("wu-2", "epilepsy", "Epilepsy", "EEG study", "Slice 2", "compute", "wgpu", Some("Test GPU"));
        begin_compute("wgpu", 10);
        set_compute_done(4);
        note_dispatch();
        let snap = snapshot();
        assert_eq!(snap["phase"], "computing");
        assert_eq!(snap["compute"]["done"], 4);
        assert_eq!(snap["compute"]["total"], 10);
        assert_eq!(snap["compute"]["dispatches"], 1);
        assert_eq!(snap["laneLabel"], "GPU");
        complete_unit("wu-2", "Slice 2", 1500, true);
        let done = snapshot();
        assert_eq!(done["phase"], "waiting_quorum");
        assert_eq!(done["lastCompleted"]["unitId"], "wu-2");
        assert_eq!(done["lastCompleted"]["elapsedMs"], 1500);
        assert!(done["events"].as_array().unwrap().len() >= 2);
    }

    #[test]
    fn unknown_totals_stay_indeterminate() {
        let _g = guard();
        reset_for_tests();
        begin_download("big.edf", None);
        add_download_bytes(4096);
        let snap = snapshot();
        assert_eq!(snap["determinate"], false);
        assert!(snap["percent"].is_null());
        pulse();
        let later = snapshot();
        assert!(later["pulse"].as_u64().unwrap() > snap["pulse"].as_u64().unwrap());
    }
}
