mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::http;
use pale_blue_dot_rs::power::{self, MockSignals};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::test]
async fn activity_override_stays_fast_while_the_compute_lock_is_held() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_DATA_DIR", dir.path());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.tick().unwrap();
    let _ = coordinator.status();

    let signals = MockSignals::new(1_000, false);
    power::set_signals_for_tests(Arc::new(signals));
    coordinator
        .set_power_settings(&serde_json::json!({
            "pauseWhileInUse": true,
            "runOnBattery": true,
            "idleResumeSeconds": 120
        }))
        .unwrap();

    let port = 19000 + (std::process::id() % 1000) as u16;
    let serve = coordinator.clone();
    tokio::spawn(async move {
        let _ = http::serve(serve, "127.0.0.1", port).await;
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let mut ready = false;
    for _ in 0..40 {
        if client
            .get(format!("{base}/api/progress"))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(ready, "dashboard server did not start");

    let started = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let holder = coordinator.clone();
    let started_flag = started.clone();
    let release_flag = release.clone();
    let hold_thread = std::thread::spawn(move || {
        holder.hold_inner_for_tests(started_flag, release_flag);
    });
    let wait_started = Instant::now();
    while !started.load(Ordering::SeqCst) {
        assert!(
            wait_started.elapsed() < Duration::from_secs(2),
            "test lock holder did not start"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let t0 = Instant::now();
    let unpaused: Value = client
        .post(format!("{base}/api/activity-override"))
        .json(&serde_json::json!({"override": "run"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let override_ms = t0.elapsed();
    assert!(
        override_ms < Duration::from_millis(250),
        "Unpause waited on the compute lock: {override_ms:?}"
    );
    assert_eq!(unpaused["power"]["activityOverride"], "run");
    assert_eq!(unpaused["power"]["hold"], "none");
    assert_eq!(unpaused["paused"], false);

    let t1 = Instant::now();
    let status: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        t1.elapsed() < Duration::from_millis(500),
        "status waited on the compute lock: {:?}",
        t1.elapsed()
    );
    assert_eq!(status["power"]["activityOverride"], "run");
    assert_eq!(status["power"]["hold"], "none");

    let paused: Value = client
        .post(format!("{base}/api/pause"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(paused["paused"], true);

    release.store(true, Ordering::SeqCst);
    hold_thread.join().unwrap();
}
