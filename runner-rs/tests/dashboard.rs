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
    assert!(html.contains("Pale Blue Dot Runner"));
    assert!(html.contains("Volunteer Open-Science Pilot — No Real Payouts Yet"));
    assert!(html.contains("/app.js"));
    assert!(html.contains("id=\"researchBanner\""));
    assert!(html.contains("id=\"gpuReadout\""));
    assert!(html.contains("id=\"progressDash\""));
    assert!(html.contains("id=\"nowWorking\""));
    assert!(html.contains("Now working on"));
    assert!(html.contains("Lend My Device"));
    assert!(html.contains("id=\"activityLog\""));
    assert!(html.contains("id=\"coordinator\""));
    assert!(html.contains("Waiting for confirmation"));
    assert!(html.contains("Recent compute times"));
    assert!(html.contains("id=\"sliceLegend\""));
    assert!(html.contains("id=\"updateCard\""));
    assert!(html.contains("id=\"storageCard\""));
    assert!(html.contains("id=\"powerCard\""));
    assert!(html.contains("Keep this computer awake while work is running"));
    assert!(html.contains("Pause while I'm using this computer"));
    assert!(html.contains("Keep working on battery"));
    assert!(html.contains("id=\"updateBanner\""));
    assert!(html.contains("id=\"bannerUpdateBtn\""));
    assert!(html.contains("Check for a newer version"));
    assert!(html.contains(">Update</button>"));
    assert!(html.contains("A newer version is ready"));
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
    ] {
        assert!(css_text.contains(token), "missing slice palette token {token}");
    }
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
    assert!(app_js.contains("/api/progress"));
    assert!(app_js.contains("/api/research-cause"));
    assert!(app_js.contains("/api/power-settings"));
    assert!(app_js.contains("renderPowerSettings"));
    assert!(app_js.contains("/api/storage/change"));
    assert!(html.contains("Change folder"));
    assert!(html.contains("Storage location"));
    assert!(app_js.contains("renderLiveProgress"));
    assert!(app_js.contains("Phase 1 Simulated Credits"));
    assert!(app_js.contains("coordinatorStatus"));
    assert!(app_js.contains("sliceLegend"));
    assert!(app_js.contains("u.dataset"));
    assert!(app_js.contains("Waiting for confirmation") || html.contains("Waiting for confirmation"));

    let status: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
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
        "ledger",
        "update",
        "storage",
        "liveProgress",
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
