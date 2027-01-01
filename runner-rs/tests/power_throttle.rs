mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::power::{
    self, ActivityOverride, HoldReason, MockSignals, PowerSettings, DEFAULT_IDLE_RESUME_SECS,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn progress_guard() -> std::sync::MutexGuard<'static, ()> {
    pale_blue_dot_rs::progress::lock_for_tests()
}

#[test]
fn activity_hold_does_not_switch_research_cause() {
    let _g = guard();
    let _progress = progress_guard();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    coordinator
        .set_power_settings(&serde_json::json!({
            "pauseWhileInUse": true,
            "runOnBattery": true,
            "idleResumeSeconds": DEFAULT_IDLE_RESUME_SECS
        }))
        .unwrap();

    let signals = MockSignals::new(1_000, false);
    power::set_signals_for_tests(Arc::new(signals.clone()));
    coordinator.tick().unwrap();
    let held = coordinator.status();
    assert_eq!(held["researchCause"], "epilepsy");
    assert_eq!(held["power"]["hold"], "user_active");
    assert_eq!(
        held["power"]["holdMessage"],
        "Paused while you're using your computer"
    );
    assert_eq!(held["paused"], false);
    let live = pale_blue_dot_rs::progress::snapshot();
    assert_eq!(live["activityHold"], true);
    assert!(live["phaseLabel"]
        .as_str()
        .unwrap()
        .contains("using your computer"));

    signals.set_idle_ms(DEFAULT_IDLE_RESUME_SECS * 1000 + 1);
    coordinator.tick().unwrap();
    let resumed = coordinator.status();
    assert_eq!(resumed["researchCause"], "epilepsy");
    assert_eq!(resumed["power"]["hold"], "none");
}

#[test]
fn unpause_override_keeps_work_running_while_the_computer_is_in_use() {
    let _g = guard();
    let _progress = progress_guard();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("epilepsy").unwrap();
    coordinator
        .set_power_settings(&serde_json::json!({
            "pauseWhileInUse": true,
            "runOnBattery": true,
            "idleResumeSeconds": DEFAULT_IDLE_RESUME_SECS
        }))
        .unwrap();

    let signals = MockSignals::new(1_000, false);
    power::set_signals_for_tests(Arc::new(signals.clone()));
    coordinator.tick().unwrap();
    let held = coordinator.status();
    assert_eq!(held["power"]["hold"], "user_active");
    assert_eq!(held["power"]["activityOverride"], "auto");

    let unpaused = coordinator.set_activity_override("unpause").unwrap();
    assert_eq!(unpaused["researchCause"], "epilepsy");
    assert_eq!(unpaused["power"]["activityOverride"], "run");
    assert_eq!(unpaused["power"]["hold"], "none");
    assert_eq!(unpaused["paused"], false);
    coordinator.tick().unwrap();
    let running = coordinator.status();
    assert_eq!(running["power"]["hold"], "none");
    assert_eq!(running["researchCause"], "epilepsy");
    let live = pale_blue_dot_rs::progress::snapshot();
    assert_eq!(live["activityHold"], false);

    let paused = coordinator.set_activity_override("pause").unwrap();
    assert_eq!(paused["power"]["activityOverride"], "hold");
    assert_eq!(paused["power"]["hold"], "manual");
    coordinator.tick().unwrap();
    let still_held = coordinator.status();
    assert_eq!(still_held["power"]["hold"], "manual");
    assert_eq!(still_held["researchCause"], "epilepsy");

    signals.set_idle_ms(DEFAULT_IDLE_RESUME_SECS * 1000 + 1);
    let automatic = coordinator.set_activity_override("auto").unwrap();
    assert_eq!(automatic["power"]["activityOverride"], "auto");
    coordinator.tick().unwrap();
    let restored = coordinator.status();
    assert_eq!(restored["power"]["hold"], "none");
    assert_eq!(power::activity_override(), ActivityOverride::Auto);

    let saved = std::fs::read_to_string(dir.path().join("state.json")).unwrap();
    assert!(!saved.contains("activityOverride"));
}

#[test]
fn battery_hold_is_reported_without_changing_cause() {
    let _g = guard();
    let _progress = progress_guard();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.set_research_cause("parkinsons").unwrap();
    coordinator
        .set_power_settings(&serde_json::json!({
            "pauseWhileInUse": false,
            "runOnBattery": false
        }))
        .unwrap();
    let signals = MockSignals::new(10 * 60 * 1000, true);
    power::set_signals_for_tests(Arc::new(signals));
    coordinator.tick().unwrap();
    let status = coordinator.status();
    assert_eq!(status["researchCause"], "parkinsons");
    assert_eq!(status["power"]["hold"], HoldReason::OnBattery.id());
    assert_eq!(status["paused"], false);
}

#[test]
fn saved_power_settings_reload_from_state() {
    let _g = guard();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator
        .set_power_settings(&serde_json::json!({
            "keepAwakePluggedIn": false,
            "keepAwakeOnBattery": true,
            "pauseWhileInUse": false,
            "idleResumeSeconds": 90,
            "runOnBattery": true
        }))
        .unwrap();
    drop(coordinator);
    let reloaded = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let settings = reloaded.status()["power"]["settings"].clone();
    assert_eq!(settings["keepAwakePluggedIn"], false);
    assert_eq!(settings["keepAwakeOnBattery"], true);
    assert_eq!(settings["pauseWhileInUse"], false);
    assert_eq!(settings["idleResumeSeconds"], 90);
    assert_eq!(settings["runOnBattery"], true);
}

#[test]
fn default_settings_keep_awake_when_plugged_in() {
    let settings = PowerSettings::default();
    assert!(settings.keep_awake_plugged_in);
    assert!(!settings.keep_awake_on_battery);
    assert!(settings.pause_while_in_use);
    assert!(!settings.run_on_battery);
    assert_eq!(settings.idle_resume_secs, 120);
}

#[test]
fn wait_helper_is_available_for_compute_threads() {
    let _g = guard();
    // Compute threads call this between chunks; with the test idle mock it returns immediately.
    let started = std::time::Instant::now();
    power::reset_for_tests();
    power::wait_while_throttled();
    assert!(started.elapsed() < Duration::from_secs(2));
}
