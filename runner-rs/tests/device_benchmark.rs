mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::device_bench::{score_result, synthetic_input, synthetic_shader};
use pale_blue_dot_rs::http;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

fn bench_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let guard = LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    pale_blue_dot_rs::device_bench::reset_for_tests();
    guard
}

fn ensure_vina_path() {
    if std::env::var("PBD_VINA_PATH")
        .ok()
        .filter(|v| !v.is_empty())
        .is_some()
    {
        return;
    }
    let local = PathBuf::from("/tmp/vina-prep/vina_1.2.5_linux_x86_64");
    if local.is_file() {
        std::env::set_var("PBD_VINA_PATH", local);
    }
}

fn validate_wgsl(source: &str) {
    let module = naga::front::wgsl::parse_str(source).expect("benchmark shader parse");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .expect("benchmark shader validate");
}

#[test]
fn synthetic_shader_stays_out_of_wgsl_files() {
    let source = synthetic_shader();
    validate_wgsl(&source);
    assert!(source.contains("fn main"));
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let hits: Vec<_> = std::fs::read_dir(&manifest)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("wgsl"))
        .collect();
    assert!(hits.is_empty(), "runner-rs must not ship .wgsl files");
}

#[test]
fn score_estimates_verified_slices_from_docking_time() {
    let scored = score_result(
        &json!({"skipped": true}),
        &json!({"elapsedMs": 36900, "exhaustiveness": 6}),
    );
    assert_eq!(scored["gpuSkipped"], true);
    assert!(scored["estimatedVerifiedSlicesPerHour"].as_f64().unwrap() > 2.0);
}

#[test]
fn synthetic_inputs_are_stable() {
    assert_eq!(synthetic_input(16), synthetic_input(16));
}

#[tokio::test]
async fn device_benchmark_starts_only_when_asked_and_reports_progress() {
    let _guard = bench_lock();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_BENCHMARK_SHORT", "1");
    std::env::set_var("PBD_DATA_DIR", dir.path());
    ensure_vina_path();
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();

    let idle = coordinator.device_benchmark_status();
    assert_eq!(idle["running"], false);
    assert_eq!(idle["phase"], "idle");

    let port = 19000 + (std::process::id() % 1000) as u16;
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

    let started: Value = client
        .post(format!("{base}/api/device-benchmark/start"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(started.get("error").is_none(), "{started}");
    assert_eq!(started["running"], true);

    let mut last = started;
    for _ in 0..180 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        last = client
            .get(format!("{base}/api/device-benchmark"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if last["running"] == false {
            break;
        }
    }
    assert_eq!(last["running"], false, "{last}");
    if last["phase"] == "done" {
        let score = last["last"]["score"].as_u64().unwrap();
        assert!(score > 0);
        assert!(last["last"]["cpuScore"].as_u64().unwrap() > 0);
        assert!(last["last"]["estimatedVerifiedSlicesPerHour"].as_f64().unwrap() > 0.0);
        let status: Value = client
            .get(format!("{base}/api/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(status["throughput"]["verifiedLastHour"].as_u64().is_some());
        assert_eq!(status["deviceBenchmark"]["phase"], "done");
    } else {
        let message = last["message"].as_str().unwrap_or("");
        assert!(
            message.contains("Vina")
                || message.contains("docking")
                || message.contains("cancelled")
                || message.contains("could not finish"),
            "unexpected benchmark end: {last}"
        );
    }
}

#[tokio::test]
async fn device_benchmark_can_be_cancelled() {
    let _guard = bench_lock();
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_BENCHMARK_SHORT", "1");
    std::env::set_var("PBD_DATA_DIR", dir.path());
    ensure_vina_path();
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let started = coordinator.start_device_benchmark().unwrap();
    assert_eq!(started["running"], true);
    let cancelled = coordinator.cancel_device_benchmark();
    assert_eq!(cancelled["running"], true);
    for _ in 0..80 {
        if !pale_blue_dot_rs::device_bench::is_running() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let status = coordinator.device_benchmark_status();
    assert_eq!(status["running"], false, "{status}");
    assert!(
        status["phase"] == "cancelled" || status["phase"] == "done" || status["phase"] == "error",
        "{status}"
    );
}
