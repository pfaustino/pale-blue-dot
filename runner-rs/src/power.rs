//! Keep the machine awake while useful work is running, and back off while
//! the volunteer is using the computer.
//!
//! Windows uses `SetThreadExecutionState` (system required, display may sleep)
//! and `GetLastInputInfo`. Other platforms compile as no-ops for the OS calls;
//! tests inject a mock idle/power source.

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const RELAXED: Ordering = Ordering::Relaxed;
static EXPLICIT_WORK: AtomicBool = AtomicBool::new(false);

/// Device tests are started by the volunteer, so they may run while the
/// computer is in use. Real leased work still follows the usual pause rules.
pub fn set_explicit_work(on: bool) {
    EXPLICIT_WORK.store(on, RELAXED);
}

pub fn explicit_work() -> bool {
    EXPLICIT_WORK.load(RELAXED)
}
pub const DEFAULT_IDLE_RESUME_SECS: u64 = 120;
const MIN_IDLE_RESUME_SECS: u64 = 30;
const MAX_IDLE_RESUME_SECS: u64 = 30 * 60;
const POLL_MS: u64 = 250;

/// User-facing power and comfort settings. Saved in `state.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerSettings {
    /// Keep the system from idle-sleeping while work is running and the
    /// computer is plugged in. Display may still turn off.
    pub keep_awake_plugged_in: bool,
    /// Same wake lock while on battery. Off by default so a laptop can sleep.
    pub keep_awake_on_battery: bool,
    /// Pause heavy CPU/GPU work while the mouse or keyboard was used recently.
    pub pause_while_in_use: bool,
    /// Seconds of no input before full-speed work resumes.
    pub idle_resume_secs: u64,
    /// Run heavy compute on battery. Off by default.
    pub run_on_battery: bool,
}

impl Default for PowerSettings {
    fn default() -> Self {
        Self {
            keep_awake_plugged_in: true,
            keep_awake_on_battery: false,
            pause_while_in_use: true,
            idle_resume_secs: DEFAULT_IDLE_RESUME_SECS,
            run_on_battery: false,
        }
    }
}

impl PowerSettings {
    pub fn from_json(value: &Value) -> Self {
        let mut settings = Self::default();
        if let Some(v) = value.get("keepAwakePluggedIn").and_then(|v| v.as_bool()) {
            settings.keep_awake_plugged_in = v;
        }
        if let Some(v) = value.get("keepAwakeOnBattery").and_then(|v| v.as_bool()) {
            settings.keep_awake_on_battery = v;
        }
        if let Some(v) = value.get("pauseWhileInUse").and_then(|v| v.as_bool()) {
            settings.pause_while_in_use = v;
        }
        if let Some(v) = value.get("idleResumeSeconds").and_then(|v| v.as_u64()) {
            settings.idle_resume_secs = clamp_idle_resume(v);
        }
        if let Some(v) = value.get("runOnBattery").and_then(|v| v.as_bool()) {
            settings.run_on_battery = v;
        }
        settings.apply_env_overrides()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "keepAwakePluggedIn": self.keep_awake_plugged_in,
            "keepAwakeOnBattery": self.keep_awake_on_battery,
            "pauseWhileInUse": self.pause_while_in_use,
            "idleResumeSeconds": self.idle_resume_secs,
            "runOnBattery": self.run_on_battery,
        })
    }

    pub fn apply_patch(&mut self, patch: &Value) {
        if let Some(v) = patch
            .get("keepAwakePluggedIn")
            .or_else(|| patch.get("keepAwakeWhileWorking"))
            .and_then(|v| v.as_bool())
        {
            self.keep_awake_plugged_in = v;
        }
        if let Some(v) = patch.get("keepAwakeOnBattery").and_then(|v| v.as_bool()) {
            self.keep_awake_on_battery = v;
        }
        if let Some(v) = patch.get("pauseWhileInUse").and_then(|v| v.as_bool()) {
            self.pause_while_in_use = v;
        }
        if let Some(v) = patch
            .get("idleResumeSeconds")
            .and_then(|v| v.as_u64())
            .or_else(|| {
                patch
                    .get("idleResumeMinutes")
                    .and_then(|v| v.as_f64())
                    .map(|m| (m * 60.0).round() as u64)
            })
        {
            self.idle_resume_secs = clamp_idle_resume(v);
        }
        if let Some(v) = patch.get("runOnBattery").and_then(|v| v.as_bool()) {
            self.run_on_battery = v;
        }
    }

    fn apply_env_overrides(mut self) -> Self {
        if let Some(v) = env_bool("PBD_KEEP_AWAKE") {
            self.keep_awake_plugged_in = v;
        }
        if let Some(v) = env_bool("PBD_KEEP_AWAKE_BATTERY") {
            self.keep_awake_on_battery = v;
        }
        if let Some(v) = env_bool("PBD_PAUSE_WHILE_IN_USE") {
            self.pause_while_in_use = v;
        }
        if let Some(v) = env_bool("PBD_RUN_ON_BATTERY") {
            self.run_on_battery = v;
        }
        if let Ok(raw) = std::env::var("PBD_IDLE_RESUME_SECS") {
            if let Ok(secs) = raw.parse::<u64>() {
                self.idle_resume_secs = clamp_idle_resume(secs);
            }
        }
        self
    }
}

fn clamp_idle_resume(secs: u64) -> u64 {
    secs.clamp(MIN_IDLE_RESUME_SECS, MAX_IDLE_RESUME_SECS)
}

fn env_bool(name: &str) -> Option<bool> {
    match std::env::var(name).ok().as_deref() {
        Some("0") | Some("false") | Some("off") | Some("no") => Some(false),
        Some("1") | Some("true") | Some("on") | Some("yes") => Some(true),
        _ => None,
    }
}

/// Idle time and battery state. Tests supply a mock.
pub trait MachineSignals: Send + Sync {
    fn millis_since_input(&self) -> Option<u64>;
    fn on_battery(&self) -> bool;
}

pub struct SystemSignals;

impl MachineSignals for SystemSignals {
    fn millis_since_input(&self) -> Option<u64> {
        system_millis_since_input()
    }

    fn on_battery(&self) -> bool {
        system_on_battery()
    }
}

/// Why heavy work is being held, if it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldReason {
    None,
    UserActive,
    OnBattery,
    Manual,
}

impl HoldReason {
    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::UserActive => "user_active",
            Self::OnBattery => "on_battery",
            Self::Manual => "manual",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::None => "",
            Self::UserActive => "Paused while you're using your computer",
            Self::OnBattery => "Paused while this computer is on battery",
            Self::Manual => "Paused",
        }
    }
}

/// Session-only choice that overrides automatic pause-while-in-use.
/// Not saved in `state.json`; a restart returns to automatic pause.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityOverride {
    /// Pause while the computer is in use, using saved Power and comfort settings.
    #[default]
    Auto,
    /// Keep computing even while the mouse or keyboard is active.
    Run,
    /// Hold computing the same way an activity pause does, even if the machine is idle.
    Hold,
}

impl ActivityOverride {
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Run => "run",
            Self::Hold => "hold",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Auto => "",
            Self::Run => "Keeping work running while you use this computer",
            Self::Hold => "Paused",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Some(Self::Auto),
            "run" | "unpause" | "unpaused" => Some(Self::Run),
            "hold" | "pause" | "paused" => Some(Self::Hold),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerDecision {
    pub hold: HoldReason,
    pub keep_awake: bool,
    pub on_battery: bool,
    pub millis_since_input: Option<u64>,
}

impl PowerDecision {
    pub fn work_allowed(&self) -> bool {
        self.hold == HoldReason::None
    }
}

/// Pure policy used by the runner and by unit tests.
pub fn decide(
    settings: &PowerSettings,
    signals: &dyn MachineSignals,
    useful_work: bool,
    user_paused: bool,
) -> PowerDecision {
    decide_with_override(
        settings,
        signals,
        useful_work,
        user_paused,
        ActivityOverride::Auto,
    )
}

/// Same policy as [`decide`], with a session Unpause/Pause override.
pub fn decide_with_override(
    settings: &PowerSettings,
    signals: &dyn MachineSignals,
    useful_work: bool,
    user_paused: bool,
    activity: ActivityOverride,
) -> PowerDecision {
    let on_battery = signals.on_battery();
    let millis_since_input = signals.millis_since_input();
    let hold = hold_reason(settings, on_battery, millis_since_input, activity);
    let keep_awake = useful_work
        && !user_paused
        && hold == HoldReason::None
        && if on_battery {
            settings.keep_awake_on_battery
        } else {
            settings.keep_awake_plugged_in
        };
    PowerDecision {
        hold,
        keep_awake,
        on_battery,
        millis_since_input,
    }
}

fn hold_reason(
    settings: &PowerSettings,
    on_battery: bool,
    millis_since_input: Option<u64>,
    activity: ActivityOverride,
) -> HoldReason {
    if activity == ActivityOverride::Hold {
        return HoldReason::Manual;
    }
    if on_battery && !settings.run_on_battery {
        return HoldReason::OnBattery;
    }
    if activity == ActivityOverride::Run {
        return HoldReason::None;
    }
    if settings.pause_while_in_use {
        if let Some(idle_ms) = millis_since_input {
            let resume_ms = settings.idle_resume_secs.saturating_mul(1000);
            if idle_ms < resume_ms {
                return HoldReason::UserActive;
            }
        }
    }
    HoldReason::None
}

struct Runtime {
    settings: PowerSettings,
    signals: Arc<dyn MachineSignals>,
    useful_work: bool,
    user_paused: bool,
    activity: ActivityOverride,
    last: PowerDecision,
    wake_held: bool,
}

fn runtime() -> &'static Mutex<Runtime> {
    static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        let settings = PowerSettings::default().apply_env_overrides();
        let signals: Arc<dyn MachineSignals> = Arc::new(SystemSignals);
        let last = decide(&settings, signals.as_ref(), false, false);
        Mutex::new(Runtime {
            settings,
            signals,
            useful_work: false,
            user_paused: false,
            activity: ActivityOverride::Auto,
            last,
            wake_held: false,
        })
    })
}

fn lock_runtime() -> std::sync::MutexGuard<'static, Runtime> {
    runtime()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

static THROTTLED_WAIT_MS: AtomicU64 = AtomicU64::new(0);
static BACKGROUND_STARTED: AtomicBool = AtomicBool::new(false);
static BACKGROUND_STOP: AtomicBool = AtomicBool::new(false);

pub fn apply_settings(settings: PowerSettings) {
    let mut rt = lock_runtime();
    rt.settings = settings;
    refresh_locked(&mut rt);
    drop(rt);
    notify_power_waiters();
}

pub fn settings() -> PowerSettings {
    lock_runtime().settings.clone()
}

pub fn set_useful_work(active: bool) {
    let mut rt = lock_runtime();
    rt.useful_work = active;
    refresh_locked(&mut rt);
    drop(rt);
    notify_power_waiters();
}

pub fn set_user_paused(paused: bool) {
    let mut rt = lock_runtime();
    rt.user_paused = paused;
    refresh_locked(&mut rt);
    drop(rt);
    notify_power_waiters();
}

pub fn set_activity_override(activity: ActivityOverride) {
    let mut rt = lock_runtime();
    rt.activity = activity;
    refresh_locked(&mut rt);
    drop(rt);
    notify_power_waiters();
}

pub fn user_paused() -> bool {
    lock_runtime().user_paused
}

pub fn activity_override() -> ActivityOverride {
    lock_runtime().activity
}

pub fn refresh() -> PowerDecision {
    let mut rt = lock_runtime();
    refresh_locked(&mut rt);
    rt.last.clone()
}

pub fn snapshot() -> PowerDecision {
    refresh()
}

pub fn work_allowed() -> bool {
    snapshot().work_allowed()
}

pub fn hold_reason_now() -> HoldReason {
    snapshot().hold
}

pub fn status_json() -> Value {
    let rt = lock_runtime();
    let decision = rt.last.clone();
    let settings = rt.settings.clone();
    let activity = rt.activity;
    drop(rt);
    json!({
        "settings": settings.to_json(),
        "onBattery": decision.on_battery,
        "millisSinceInput": decision.millis_since_input,
        "hold": decision.hold.id(),
        "holdMessage": decision.hold.message(),
        "holdingWork": !decision.work_allowed(),
        "keepAwake": decision.keep_awake,
        "wakeLockHeld": wake_lock_held(),
        "idleResumeSeconds": settings.idle_resume_secs,
        "activityOverride": activity.id(),
        "activityOverrideMessage": activity.message(),
    })
}

pub fn wake_lock_held() -> bool {
    lock_runtime().wake_held
}

pub fn reset_throttled_wait() {
    THROTTLED_WAIT_MS.store(0, RELAXED);
}

pub fn throttled_wait() -> Duration {
    Duration::from_millis(THROTTLED_WAIT_MS.load(RELAXED))
}

fn throttle_wake() -> &'static (Mutex<u64>, Condvar) {
    static WAKE: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
    WAKE.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

fn notify_power_waiters() {
    let (lock, cv) = throttle_wake();
    let mut generation = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *generation = generation.wrapping_add(1);
    cv.notify_all();
}

fn wait_for_power_change(timeout: Duration) {
    let (lock, cv) = throttle_wake();
    let generation = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = *generation;
    let _ = cv.wait_timeout_while(generation, timeout, |seen| *seen == current);
}

/// Block the current compute thread while work is held. Does not discard
/// partial results; the caller resumes the same unit afterwards.
pub fn wait_while_throttled() {
    loop {
        if explicit_work() {
            return;
        }
        let decision = refresh();
        if decision.work_allowed() {
            crate::progress::clear_activity_hold();
            return;
        }
        crate::progress::set_activity_hold(decision.hold.message());
        let started = Instant::now();
        wait_for_power_change(Duration::from_millis(POLL_MS));
        THROTTLED_WAIT_MS.fetch_add(started.elapsed().as_millis() as u64, RELAXED);
    }
}

pub fn start_background() {
    if BACKGROUND_STARTED.swap(true, RELAXED) {
        return;
    }
    BACKGROUND_STOP.store(false, RELAXED);
    thread::Builder::new()
        .name("pbd-power".into())
        .spawn(|| {
            while !BACKGROUND_STOP.load(RELAXED) {
                let decision = refresh();
                apply_wake_lock(decision.keep_awake);
                thread::sleep(Duration::from_millis(500));
            }
            apply_wake_lock(false);
        })
        .ok();
}

pub fn shutdown() {
    BACKGROUND_STOP.store(true, RELAXED);
    set_useful_work(false);
    apply_wake_lock(false);
}

fn refresh_locked(rt: &mut Runtime) {
    rt.last = decide_with_override(
        &rt.settings,
        rt.signals.as_ref(),
        rt.useful_work,
        rt.user_paused,
        rt.activity,
    );
}

fn apply_wake_lock(hold: bool) {
    let mut rt = lock_runtime();
    if rt.wake_held == hold {
        if hold {
            // Re-assert; Windows can clear thread state across sleep/resume.
            set_system_awake(true);
        }
        return;
    }
    set_system_awake(hold);
    rt.wake_held = hold;
}

#[doc(hidden)]
pub fn set_signals_for_tests(signals: Arc<dyn MachineSignals>) {
    let mut rt = lock_runtime();
    rt.signals = signals;
    refresh_locked(&mut rt);
}

#[doc(hidden)]
pub fn reset_for_tests() {
    let mut rt = lock_runtime();
    rt.settings = PowerSettings {
        // Keep tests from pausing just because the CI agent moved a mouse.
        pause_while_in_use: false,
        run_on_battery: true,
        keep_awake_plugged_in: true,
        keep_awake_on_battery: false,
        idle_resume_secs: DEFAULT_IDLE_RESUME_SECS,
    };
    rt.signals = Arc::new(AlwaysIdlePluggedIn);
    rt.useful_work = false;
    rt.user_paused = false;
    rt.activity = ActivityOverride::Auto;
    refresh_locked(&mut rt);
    drop(rt);
    set_explicit_work(false);
    apply_wake_lock(false);
    reset_throttled_wait();
    crate::progress::clear_activity_hold();
}

struct AlwaysIdlePluggedIn;

impl MachineSignals for AlwaysIdlePluggedIn {
    fn millis_since_input(&self) -> Option<u64> {
        Some(60 * 60 * 1000)
    }
    fn on_battery(&self) -> bool {
        false
    }
}

/// Mock idle/power source for unit tests.
#[doc(hidden)]
#[derive(Clone)]
pub struct MockSignals {
    idle_ms: Arc<AtomicU64>,
    on_battery: Arc<AtomicBool>,
    input_known: Arc<AtomicBool>,
}

impl MockSignals {
    pub fn new(idle_ms: u64, on_battery: bool) -> Self {
        Self {
            idle_ms: Arc::new(AtomicU64::new(idle_ms)),
            on_battery: Arc::new(AtomicBool::new(on_battery)),
            input_known: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn set_idle_ms(&self, idle_ms: u64) {
        self.idle_ms.store(idle_ms, RELAXED);
        self.input_known.store(true, RELAXED);
    }

    pub fn set_on_battery(&self, on_battery: bool) {
        self.on_battery.store(on_battery, RELAXED);
    }

    pub fn set_input_unknown(&self) {
        self.input_known.store(false, RELAXED);
    }
}

impl MachineSignals for MockSignals {
    fn millis_since_input(&self) -> Option<u64> {
        if self.input_known.load(RELAXED) {
            Some(self.idle_ms.load(RELAXED))
        } else {
            None
        }
    }

    fn on_battery(&self) -> bool {
        self.on_battery.load(RELAXED)
    }
}

fn system_millis_since_input() -> Option<u64> {
    #[cfg(windows)]
    {
        windows_millis_since_input()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn system_on_battery() -> bool {
    #[cfg(windows)]
    {
        windows_on_battery()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn set_system_awake(hold: bool) {
    #[cfg(windows)]
    {
        windows_set_system_awake(hold);
    }
    #[cfg(not(windows))]
    {
        let _ = hold;
    }
}

#[cfg(windows)]
fn windows_millis_since_input() -> Option<u64> {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    extern "system" {
        fn GetLastInputInfo(info: *mut LastInputInfo) -> i32;
        fn GetTickCount() -> u32;
    }
    unsafe {
        let mut info = LastInputInfo {
            cb_size: std::mem::size_of::<LastInputInfo>() as u32,
            dw_time: 0,
        };
        if GetLastInputInfo(&mut info) == 0 {
            return None;
        }
        let now = GetTickCount();
        Some(now.wrapping_sub(info.dw_time) as u64)
    }
}

#[cfg(windows)]
fn windows_on_battery() -> bool {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        reserved: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    unsafe {
        let mut status = SystemPowerStatus {
            ac_line_status: 255,
            battery_flag: 255,
            battery_life_percent: 255,
            reserved: 0,
            battery_life_time: 0,
            battery_full_life_time: 0,
        };
        if GetSystemPowerStatus(&mut status) == 0 {
            return false;
        }
        // 0 = on battery, 1 = plugged in, 255 = unknown (treat as plugged in).
        status.ac_line_status == 0
    }
}

#[cfg(windows)]
fn windows_set_system_awake(hold: bool) {
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    // Intentionally omit ES_DISPLAY_REQUIRED so the screen can turn off.
    let flags = if hold {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        SetThreadExecutionState(flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn default_settings() -> PowerSettings {
        PowerSettings::default()
    }

    #[test]
    fn recent_input_holds_work_until_idle_resume() {
        let settings = default_settings();
        let signals = MockSignals::new(5_000, false);
        let busy = decide(&settings, &signals, true, false);
        assert_eq!(busy.hold, HoldReason::UserActive);
        assert!(!busy.work_allowed());
        assert!(!busy.keep_awake);

        signals.set_idle_ms(settings.idle_resume_secs * 1000);
        let idle = decide(&settings, &signals, true, false);
        assert_eq!(idle.hold, HoldReason::None);
        assert!(idle.work_allowed());
        assert!(idle.keep_awake);
    }

    #[test]
    fn pause_while_in_use_can_be_turned_off() {
        let mut settings = default_settings();
        settings.pause_while_in_use = false;
        let signals = MockSignals::new(100, false);
        let decision = decide(&settings, &signals, true, false);
        assert_eq!(decision.hold, HoldReason::None);
        assert!(decision.keep_awake);
    }

    #[test]
    fn unknown_input_does_not_hold_work() {
        let settings = default_settings();
        let signals = MockSignals::new(0, false);
        signals.set_input_unknown();
        let decision = decide(&settings, &signals, true, false);
        assert_eq!(decision.hold, HoldReason::None);
        assert!(decision.work_allowed());
    }

    #[test]
    fn battery_defaults_pause_work_and_allow_sleep() {
        let settings = default_settings();
        let signals = MockSignals::new(10 * 60 * 1000, true);
        let decision = decide(&settings, &signals, true, false);
        assert_eq!(decision.hold, HoldReason::OnBattery);
        assert!(!decision.work_allowed());
        assert!(!decision.keep_awake);
    }

    #[test]
    fn battery_opt_in_can_compute_without_keeping_awake() {
        let mut settings = default_settings();
        settings.run_on_battery = true;
        let signals = MockSignals::new(10 * 60 * 1000, true);
        let decision = decide(&settings, &signals, true, false);
        assert_eq!(decision.hold, HoldReason::None);
        assert!(decision.work_allowed());
        assert!(!decision.keep_awake);

        settings.keep_awake_on_battery = true;
        let awake = decide(&settings, &signals, true, false);
        assert!(awake.keep_awake);
    }

    #[test]
    fn wake_lock_releases_when_paused_or_idle() {
        let settings = default_settings();
        let signals = MockSignals::new(10 * 60 * 1000, false);
        assert!(decide(&settings, &signals, true, false).keep_awake);
        assert!(!decide(&settings, &signals, true, true).keep_awake);
        assert!(!decide(&settings, &signals, false, false).keep_awake);
    }

    #[test]
    fn keep_awake_plugged_in_can_be_turned_off() {
        let mut settings = default_settings();
        settings.keep_awake_plugged_in = false;
        let signals = MockSignals::new(10 * 60 * 1000, false);
        let decision = decide(&settings, &signals, true, false);
        assert!(decision.work_allowed());
        assert!(!decision.keep_awake);
    }

    #[test]
    fn settings_round_trip_and_clamp_idle_resume() {
        let parsed = PowerSettings::from_json(&json!({
            "keepAwakePluggedIn": false,
            "keepAwakeOnBattery": true,
            "pauseWhileInUse": false,
            "idleResumeSeconds": 5,
            "runOnBattery": true,
        }));
        assert!(!parsed.keep_awake_plugged_in);
        assert!(parsed.keep_awake_on_battery);
        assert!(!parsed.pause_while_in_use);
        assert_eq!(parsed.idle_resume_secs, MIN_IDLE_RESUME_SECS);
        assert!(parsed.run_on_battery);

        let mut patched = PowerSettings::default();
        patched.apply_patch(&json!({"idleResumeMinutes": 3, "pauseWhileInUse": false}));
        assert_eq!(patched.idle_resume_secs, 180);
        assert!(!patched.pause_while_in_use);
    }

    #[test]
    fn wait_while_throttled_unblocks_after_idle() {
        let _g = guard();
        let _progress = crate::progress::lock_for_tests();
        reset_for_tests();
        let signals = MockSignals::new(0, false);
        set_signals_for_tests(Arc::new(signals.clone()));
        apply_settings(PowerSettings {
            pause_while_in_use: true,
            run_on_battery: true,
            ..PowerSettings::default()
        });
        let waiter = thread::spawn(|| {
            wait_while_throttled();
        });
        thread::sleep(Duration::from_millis(80));
        assert!(!waiter.is_finished());
        signals.set_idle_ms(DEFAULT_IDLE_RESUME_SECS * 1000);
        waiter.join().unwrap();
        reset_for_tests();
    }

    #[test]
    fn hold_messages_are_friendly() {
        assert_eq!(
            HoldReason::UserActive.message(),
            "Paused while you're using your computer"
        );
        assert!(HoldReason::OnBattery.message().contains("battery"));
        assert_eq!(HoldReason::Manual.message(), "Paused");
    }

    #[test]
    fn unpause_override_allows_work_while_the_computer_is_in_use() {
        let settings = default_settings();
        let signals = MockSignals::new(100, false);
        let held = decide(&settings, &signals, true, false);
        assert_eq!(held.hold, HoldReason::UserActive);

        let running = decide_with_override(&settings, &signals, true, false, ActivityOverride::Run);
        assert_eq!(running.hold, HoldReason::None);
        assert!(running.work_allowed());
        assert!(running.keep_awake);
    }

    #[test]
    fn unpause_override_does_not_skip_battery_hold() {
        let settings = default_settings();
        let signals = MockSignals::new(100, true);
        let decision =
            decide_with_override(&settings, &signals, true, false, ActivityOverride::Run);
        assert_eq!(decision.hold, HoldReason::OnBattery);
        assert!(!decision.work_allowed());
    }

    #[test]
    fn manual_pause_holds_work_even_when_idle() {
        let settings = default_settings();
        let signals = MockSignals::new(10 * 60 * 1000, false);
        let idle = decide(&settings, &signals, true, false);
        assert_eq!(idle.hold, HoldReason::None);

        let paused = decide_with_override(&settings, &signals, true, false, ActivityOverride::Hold);
        assert_eq!(paused.hold, HoldReason::Manual);
        assert!(!paused.work_allowed());
        assert!(!paused.keep_awake);
    }

    #[test]
    fn clearing_override_restores_pause_while_in_use() {
        let settings = default_settings();
        let signals = MockSignals::new(100, false);
        let auto = decide_with_override(&settings, &signals, true, false, ActivityOverride::Auto);
        assert_eq!(auto.hold, HoldReason::UserActive);
        assert_eq!(
            ActivityOverride::parse("unpause"),
            Some(ActivityOverride::Run)
        );
        assert_eq!(
            ActivityOverride::parse("pause"),
            Some(ActivityOverride::Hold)
        );
        assert_eq!(
            ActivityOverride::parse("auto"),
            Some(ActivityOverride::Auto)
        );
    }

    #[test]
    fn wait_while_throttled_unblocks_after_unpause() {
        let _g = guard();
        let _progress = crate::progress::lock_for_tests();
        reset_for_tests();
        let signals = MockSignals::new(0, false);
        set_signals_for_tests(Arc::new(signals.clone()));
        apply_settings(PowerSettings {
            pause_while_in_use: true,
            run_on_battery: true,
            ..PowerSettings::default()
        });
        let waiter = thread::spawn(|| {
            wait_while_throttled();
        });
        thread::sleep(Duration::from_millis(80));
        assert!(!waiter.is_finished());
        let started = Instant::now();
        set_activity_override(ActivityOverride::Run);
        waiter.join().unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "unpause should wake held compute promptly, waited {:?}",
            started.elapsed()
        );
        reset_for_tests();
    }
}
