mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::datasets::is_retryable_http_status;
use pale_blue_dot_rs::http;
use serde_json::Value;
use std::time::Duration;

#[test]
fn retryable_http_statuses_include_5xx_and_429() {
    assert!(is_retryable_http_status(504));
    assert!(is_retryable_http_status(503));
    assert!(is_retryable_http_status(429));
    assert!(!is_retryable_http_status(404));
    assert!(!is_retryable_http_status(200));
}

#[tokio::test]
async fn dashboard_ui_and_status_endpoints_match_the_desktop_app() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_DATA_DIR", dir.path());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.tick().unwrap();

    let port = 18000 + (std::process::id() % 1000) as u16;
    let serve = coordinator.clone();
    tokio::spawn(async move {
        let _ = http::serve(serve, "127.0.0.1", port).await;
    });

    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");
    let mut ready = false;
    for _ in 0..40 {
        if client
            .get(format!("{base}/api/status"))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "dashboard server did not start");

    let html = client
        .get(format!("{base}/"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("Pale Blue Dot"));
    assert!(html.contains("Volunteer Open-Science Pilot — No Real Payouts Yet"));
    assert!(html.contains("/app.js"));
    assert!(html.contains("id=\"researchBanner\""));
    assert!(html.contains("id=\"gpuReadout\""));
    assert!(html.contains("id=\"progressDash\""));
    assert!(html.contains("id=\"nowWorking\""));
    assert!(html.contains("id=\"glanceLabel\""));
    assert!(html.contains("id=\"glanceSentence\""));
    assert!(html.contains("Current batch"));
    assert!(html.contains("This batch of research work, not progress toward a cure."));
    assert!(!html.contains("% complete"));
    assert!(html.contains("id=\"contribToday\""));
    assert!(html.contains("id=\"contribTotal\""));
    assert!(html.contains("id=\"shareBtn\""));
    assert!(html.contains("id=\"sharePanel\""));
    assert!(html.contains("Tell a researcher"));
    assert!(html.contains("/share.js"));
    assert!(html.contains("Lend My Device"));
    assert!(html.contains("id=\"activityLog\""));
    assert!(html.contains("id=\"coordinator\""));
    assert!(html.contains("Waiting for confirmation"));
    assert!(html.contains("Recent compute times"));
    assert!(html.contains("id=\"sliceLegend\""));
    assert!(html.contains("id=\"updateCard\""));
    assert!(html.contains("id=\"storageCard\""));
    assert!(html.contains("id=\"deviceStats\""));
    assert!(html.contains("Verified work pace"));
    assert!(html.contains("Test my device"));
    assert!(html.contains("id=\"deviceBenchmarkBtn\""));
    assert!(html.contains("id=\"throughputHour\""));
    assert!(html.contains("id=\"throughputDay\""));
    assert!(html.contains("id=\"throughputAvg\""));
    assert!(html.contains("id=\"powerCard\""));
    assert!(html.contains("id=\"detailsPanel\""));
    assert!(html.contains("Keep this computer awake while work is running"));
    assert!(html.contains("Pause while I'm using this computer"));
    assert!(html.contains("Keep working on battery"));
    assert!(html.contains("id=\"activityOverrideBtn\""));
    assert!(html.contains("id=\"activityAutoBtn\""));
    assert!(html.contains("Use automatic pause"));
    assert!(html.contains("id=\"updateBanner\""));
    assert!(html.contains("id=\"bannerUpdateBtn\""));
    assert!(html.contains("Check for a newer version"));
    assert!(html.contains(">Update</button>"));
    assert!(html.contains("A newer version is ready"));
    assert!(html.contains("id=\"pauseBtn\""));
    assert!(html.contains("Stop lending"));
    assert!(html.contains("id=\"continuousBtn\""));
    assert!(!html.contains("Queue +3 Units"));
    assert!(!html.contains("id=\"queueBtn\""));
    let header = html.split("id=\"nowWorking\"").next().unwrap_or("");
    assert!(!header.contains("Stop lending"));
    assert!(!header.contains(">Pause</button>"));
    assert!(!header.contains("Queue +3"));
    assert!(html.contains("id=\"causeSelect\""));
    assert!(html.contains("id=\"laneSelect\""));
    assert!(html.contains("id=\"settingsGrid\""));
    assert!(html.contains("id=\"currentTask\""));
    assert!(!html.contains("causeSelectBanner"));
    assert!(!html.contains("Active work unit"));
    assert!(!html.contains("Cruncher"));
    assert!(!html.contains("Researcher"));
    assert_eq!(html.matches("id=\"causeSelect\"").count(), 1);
    let status_start = html.find("id=\"nowWorking\"").expect("status area");
    let status_end = html.find("id=\"detailsPanel\"").expect("details panel");
    let status_area = &html[status_start..status_end];
    assert!(status_area.contains("id=\"nowWorkingPulse\""));
    assert!(status_area.contains("id=\"nowWorkingBar\""));
    assert!(status_area.contains("id=\"activityOverrideBtn\""));
    assert!(status_area.contains("id=\"pauseBtn\""));
    assert!(status_area.contains("Stop lending"));
    assert!(status_area.contains("id=\"causeSelect\""));
    assert!(status_area.contains("id=\"shareBtn\""));
    assert!(!status_area.contains("id=\"shareXBtn\""));
    assert!(status_area.contains("Unpause") || status_area.contains(">Pause</button>"));
    assert!(!status_area.contains("id=\"gpuReadout\""));
    assert!(!status_area.contains("id=\"activityLog\""));
    assert!(!status_area.contains("id=\"liveLog\""));
    let details = html.split("id=\"detailsPanel\"").nth(1).unwrap_or("");
    assert!(details.contains("id=\"gpuReadout\""));
    assert!(details.contains("id=\"activityLog\""));
    assert!(details.contains("id=\"currentTask\""));
    assert!(details.contains("id=\"liveLog\""));
    let update_card = html.split("id=\"updateCard\"").nth(1).unwrap_or("");
    assert!(!update_card.contains("SHA-256"));
    assert!(!update_card.contains("PaleBlueDot-Setup.exe"));

    let css = client
        .get(format!("{base}/styles.css"))
        .send()
        .await
        .unwrap();
    assert!(css.status().is_success());
    let css_text = css.text().await.unwrap();
    for token in [
        "--slice-verified: #1dff6a",
        "--slice-running: #2ea8ff",
        "--slice-pending: #ff9f1a",
        "--slice-queued: #9aa3ad",
        "--slice-idle: #141a20",
        "--slice-failed: #ff2a2a",
        ".slice-tile.pending",
        ".slice-tile.failed",
        "repeating-linear-gradient",
        "prefers-reduced-motion",
        "now-working",
        "status-area",
        "step-pulse",
        "step-shimmer",
        ".phase-steps li.current",
    ] {
        assert!(
            css_text.contains(token),
            "missing slice palette token {token}"
        );
    }
    assert!(
        !css_text.contains("animation: pulse 1.1s"),
        "slice tiles must not pulse outside the status area"
    );
    assert!(
        css_text.contains("pulse-beat"),
        "status area keeps the per-second pulse"
    );
    assert!(
        !css_text.contains(".slice-tile.verified { background: var(--cause)"),
        "slice tiles must not use the cause accent"
    );
    let app_js = client
        .get(format!("{base}/app.js"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(app_js.contains("/api/status"));
    assert!(html.contains("unitsHistoryHint"));
    assert!(app_js.contains("/api/progress"));
    assert!(app_js.contains("/api/research-cause"));
    assert!(app_js.contains("/api/power-settings"));
    assert!(app_js.contains("/api/activity-override"));
    assert!(app_js.contains("renderPowerSettings"));
    assert!(app_js.contains("renderActivityOverride"));
    assert!(app_js.contains("activityHold"));
    assert!(app_js.contains("holdMessage"));
    assert!(app_js.contains("Unpause"));
    assert!(app_js.contains("Stop lending"));
    assert!(app_js.contains("Resume lending"));
    assert!(app_js.contains("applyOptimisticOverride"));
    assert!(app_js.contains("runHeroControl"));
    assert!(app_js.contains("controlPending"));
    assert!(app_js.contains("statusEpoch"));
    assert!(app_js.contains("renderPhaseSteps"));
    assert!(app_js.contains("Paused because you're using this computer."));
    assert!(app_js.contains("Idle, waiting for work."));
    assert!(app_js.contains("verifiedToday"));
    assert!(app_js.contains("data analysis:"));
    assert!(app_js.contains("not progress toward a cure"));
    assert!(!app_js.contains("% complete"));
    assert!(!app_js.contains("is \" + Math.round(pct)"));
    assert!(app_js.contains("Turn Continuous Mode on to keep lending compute."));
    assert!(!app_js.contains("queueBtn"));
    assert!(!app_js.contains("Queue +3 Units"));
    assert!(app_js.contains("/api/storage/change"));
    assert!(app_js.contains("/api/device-benchmark/start"));
    assert!(app_js.contains("renderDeviceStats"));
    assert!(app_js.contains("verifiedLastHour"));
    assert!(!app_js.contains("Cruncher"));
    assert!(html.contains("Change folder"));
    assert!(html.contains("Storage location"));
    assert!(app_js.contains("renderLiveProgress"));
    assert!(app_js.contains("Phase 1 Simulated Credits"));
    assert!(app_js.contains("coordinatorStatus"));
    assert!(app_js.contains("sliceLegend"));
    assert!(app_js.contains("u.dataset"));
    assert!(
        app_js.contains("Waiting for confirmation") || html.contains("Waiting for confirmation")
    );
    assert!(app_js.contains("tickLiveClock"));
    assert!(app_js.contains("renderShare"));
    assert!(app_js.contains("openSharePanel"));
    assert!(!app_js.contains("causeSelectBanner"));
    assert!(!app_js.contains("progressBar"));

    let share_js = client
        .get(format!("{base}/share.js"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(share_js.contains("My PC has analyzed"));
    assert!(share_js.contains("Lend your device & earn"));
    assert!(share_js.contains("https://pfaustino.github.io/pale-blue-dot/"));
    assert!(share_js.contains("view=researcher"));
    assert!(share_js.contains("mailto:"));
    assert!(share_js.contains("x.com/intent/post"));
    assert!(!share_js.contains("deviceId"));
    let share_test = std::process::Command::new("node")
        .arg(common::repo_root().join("runner-rs/tests/share_copy.js"))
        .output()
        .expect("node share copy test");
    assert!(
        share_test.status.success(),
        "share copy test failed: {}",
        String::from_utf8_lossy(&share_test.stderr)
    );
    let desktop_host = std::fs::read_to_string(
        common::repo_root().join("runner/installer/windows/desktop-host/MainForm.cs"),
    )
    .unwrap();
    assert!(desktop_host.contains("NavigationStarting"));
    assert!(desktop_host.contains("NewWindowRequested"));
    assert!(desktop_host.contains("openExternal"));
    assert!(desktop_host.contains("UseShellExecute = true"));

    let status: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let units_page: Value = client
        .get(format!("{base}/api/units?offset=0&limit=10"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(units_page["units"].as_array().is_some());
    assert!(units_page["total"].as_u64().is_some());
    for key in [
        "hardware",
        "gpu",
        "sandbox",
        "limits",
        "paused",
        "power",
        "continuous",
        "computeLane",
        "balances",
        "researchCause",
        "researchCauses",
        "coordinatorStatus",
        "verificationStatus",
        "catalogs",
        "catalogProgress",
        "units",
        "unitsTotal",
        "ledger",
        "update",
        "storage",
        "liveProgress",
        "throughput",
        "deviceBenchmark",
    ] {
        assert!(status.get(key).is_some(), "missing status.{key}");
    }
    assert!(status["storage"]["freeBytes"].as_u64().is_some());
    assert!(app_js.contains("resolvedDir"));
    assert!(app_js.contains("Free space on that drive"));
    assert!(status["liveProgress"]["phase"].as_str().unwrap().len() > 0);
    assert!(status["liveProgress"]["pulse"].as_u64().is_some());

    let progress: Value = client
        .get(format!("{base}/api/progress"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(progress["phase"].as_str().unwrap().len() > 0);
    assert!(progress["steps"].as_array().unwrap().len() >= 6);
    assert!(status["update"]["phase"].as_str().unwrap().len() > 0);
    assert_eq!(status["balances"]["realUsd"], 0);
    assert_eq!(status["balances"]["simulated"], true);
    assert!(status["balances"]["verifiedToday"].as_u64().is_some());
    assert!(status["researchCauses"].as_array().unwrap().len() >= 7);
    assert!(status["hardware"]["cpuModel"].as_str().unwrap().len() > 0);

    let switched: Value = client
        .post(format!("{base}/api/research-cause"))
        .json(&serde_json::json!({"causeId": "epilepsy"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(switched["researchCause"], "epilepsy");

    let paused: Value = client
        .post(format!("{base}/api/pause"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(paused["paused"], true);
    let resumed: Value = client
        .post(format!("{base}/api/resume"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["paused"], false);

    let override_started = std::time::Instant::now();
    let unpaused: Value = client
        .post(format!("{base}/api/activity-override"))
        .json(&serde_json::json!({"override": "unpause"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        override_started.elapsed() < Duration::from_millis(500),
        "activity override took {:?}",
        override_started.elapsed()
    );
    assert_eq!(unpaused["power"]["activityOverride"], "run");
    assert_eq!(unpaused["paused"], false);
    assert!(unpaused.get("liveProgress").is_some());

    let held: Value = client
        .post(format!("{base}/api/activity-override"))
        .json(&serde_json::json!({"override": "pause"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(held["power"]["activityOverride"], "hold");
    assert_eq!(held["power"]["hold"], "manual");
    assert_eq!(held["power"]["holdingWork"], true);

    let automatic: Value = client
        .post(format!("{base}/api/activity-override"))
        .json(&serde_json::json!({"override": "auto"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(automatic["power"]["activityOverride"], "auto");
    let saved = std::fs::read_to_string(dir.path().join("state.json")).unwrap_or_default();
    assert!(!saved.contains("activityOverride"));

    let continuous: Value = client
        .post(format!("{base}/api/continuous"))
        .json(&serde_json::json!({"continuous": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(continuous["continuous"], false);

    let power: Value = client
        .post(format!("{base}/api/power-settings"))
        .json(&serde_json::json!({
            "keepAwakePluggedIn": true,
            "pauseWhileInUse": false,
            "idleResumeSeconds": 180,
            "runOnBattery": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(power["power"]["settings"]["pauseWhileInUse"], false);
    assert_eq!(power["power"]["settings"]["idleResumeSeconds"], 180);
    assert_eq!(power["power"]["settings"]["runOnBattery"], true);
    assert_eq!(power["researchCause"], switched["researchCause"]);
}
