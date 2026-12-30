mod common;

use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::http;
use pale_blue_dot_rs::progress::{self, Phase};
use serde_json::Value;
use std::time::Duration;

#[test]
fn progress_snapshot_tracks_download_and_compute() {
    progress::reset_for_tests();
    progress::begin_unit(
        "wu-progress",
        "epilepsy",
        "Epilepsy",
        "EEG study",
        "Slice 3 of 10",
        "compute",
        "local-cpu",
        None,
    );
    progress::begin_download("chb01_03.edf", Some(8000));
    progress::add_download_bytes(2000);
    let downloading = progress::snapshot();
    assert_eq!(downloading["phase"], "downloading");
    assert_eq!(downloading["download"]["bytesDone"], 2000);
    assert_eq!(downloading["percent"], 25);

    progress::begin_compute("local-cpu", 20);
    progress::set_compute_done(5);
    let computing = progress::snapshot();
    assert_eq!(computing["phase"], "computing");
    assert_eq!(computing["compute"]["done"], 5);
    assert_eq!(computing["compute"]["total"], 20);
    assert_eq!(computing["laneLabel"], "CPU");

    progress::complete_unit("wu-progress", "Slice 3 of 10", 2400, true);
    let done = progress::snapshot();
    assert_eq!(done["phase"], "waiting_quorum");
    assert_eq!(done["lastCompleted"]["unitId"], "wu-progress");
    progress::reset_for_tests();
}

#[tokio::test]
async fn progress_endpoint_stays_available_while_status_is_served() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    std::env::set_var("PBD_DATA_DIR", dir.path());
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    coordinator.tick().unwrap();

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
            .get(format!("{base}/api/progress"))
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
    assert!(ready, "progress endpoint did not start");

    progress::set_phase_detail(Phase::Downloading, "Downloading sample.edf");
    progress::begin_download("sample.edf", Some(4096));
    progress::add_download_bytes(1024);

    let first: Value = client
        .get(format!("{base}/api/progress"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    progress::pulse();
    let second: Value = client
        .get(format!("{base}/api/progress"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(second["pulse"].as_u64().unwrap() > first["pulse"].as_u64().unwrap());
    assert_eq!(second["phase"], "downloading");
    assert_eq!(second["download"]["bytesDone"], 1024);
    assert!(second["phaseLabel"].as_str().unwrap().len() > 0);
    assert!(second.get("download").is_some());
    assert!(second.get("compute").is_some());
    assert!(second.get("events").is_some());

    let status: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status.get("liveProgress").is_some());
    progress::reset_for_tests();
}
