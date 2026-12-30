#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::catalog::slice_at;
use pale_blue_dot_rs::coordinator::Coordinator;
use pale_blue_dot_rs::jobs::{finish_job, prepare_job};
use pale_blue_dot_rs::kernels;
use serde_json::json;
use std::fs;
use std::io::Write;

fn pad(text: &str, width: usize) -> String {
    format!("{text:<width$}")[..width].to_string()
}

fn write_edf(path: &std::path::Path, labels: &[&str], samples_per_channel: usize) {
    let ns = labels.len();
    let header_bytes = 256 + ns * 256;
    let mut header = vec![b' '; header_bytes];
    let write = |buf: &mut [u8], offset: usize, text: &str| {
        let bytes = text.as_bytes();
        buf[offset..offset + bytes.len()].copy_from_slice(bytes);
    };
    write(&mut header, 0, &pad("0", 8));
    write(&mut header, 8, &pad("pale-blue-dot", 80));
    write(&mut header, 88, &pad("test", 80));
    write(&mut header, 168, &pad("01.01.01", 8));
    write(&mut header, 176, &pad("00.00.00", 8));
    write(&mut header, 184, &pad(&header_bytes.to_string(), 8));
    write(&mut header, 236, &pad("1", 8));
    write(&mut header, 244, &pad("4", 8));
    write(&mut header, 252, &pad(&ns.to_string(), 4));
    let mut offset = 256;
    for label in labels {
        write(&mut header, offset, &pad(label, 16));
        offset += 16;
    }
    offset = 256 + ns * 16 + ns * 80 + ns * 8;
    for _ in 0..ns {
        write(&mut header, offset, &pad("-100", 8));
        offset += 8;
    }
    for _ in 0..ns {
        write(&mut header, offset, &pad("100", 8));
        offset += 8;
    }
    for _ in 0..ns {
        write(&mut header, offset, &pad("-32768", 8));
        offset += 8;
    }
    for _ in 0..ns {
        write(&mut header, offset, &pad("32767", 8));
        offset += 8;
    }
    offset += ns * 80;
    for _ in 0..ns {
        write(&mut header, offset, &pad(&samples_per_channel.to_string(), 8));
        offset += 8;
    }
    let mut file = fs::File::create(path).unwrap();
    file.write_all(&header).unwrap();
    for channel in 0..ns {
        for i in 0..samples_per_channel {
            let sample = ((i as i16 + channel as i16) % 50) - 25;
            file.write_all(&sample.to_le_bytes()).unwrap();
        }
    }
}

#[test]
fn epilepsy_prepare_keeps_channel_metadata_without_raw_samples() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let unit = json!({
        "unitId": "wu-epi-meta",
        "researchCause": "epilepsy",
        "slice": slice_at("epilepsy", 0).unwrap(),
    });
    let job = prepare_job("epilepsy", &unit, dir.path()).unwrap();
    let channels = job.prepared["edfChannels"].as_array().expect("edfChannels");
    assert!(!channels.is_empty());
    for channel in channels {
        assert!(channel.get("label").and_then(|v| v.as_str()).unwrap().len() > 0);
        assert!(channel.get("samples").is_none(), "prepared JSON must not embed raw EEG samples");
        assert!(channel.get("sampleCount").and_then(|v| v.as_u64()).unwrap() > 0);
    }
    let encoded = serde_json::to_vec(&job.prepared).unwrap();
    assert!(
        encoded.len() < 64 * 1024,
        "prepared epilepsy JSON grew to {} bytes",
        encoded.len()
    );
    let sums = kernels::run_kernel(&job.shader_id, &job.input, &job.params).unwrap();
    let finished = finish_job("epilepsy", &job.prepared, &sums).unwrap();
    assert_eq!(finished["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn large_ieeg_prepare_does_not_serialize_sample_arrays() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    let labels: Vec<String> = (0..24).map(|i| format!("POL LHA{i}")).collect();
    let label_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let cache_dir = dir.path().join("datasets").join("epilepsy");
    fs::create_dir_all(&cache_dir).unwrap();
    let rel = "ds003876/sub-TEST/ieeg/sub-TEST_ieeg.edf";
    let cache_name = format!("ds003876__{}", rel.replace('/', "__"));
    write_edf(&cache_dir.join(&cache_name), &label_refs, 4000);
    let unit = json!({
        "unitId": "wu-ieeg-meta",
        "researchCause": "epilepsy",
        "slice": {
            "file": rel,
            "id": rel,
            "caseId": "ds003876",
            "datasetId": "ds003876",
            "source": "OpenNeuro ds003876",
            "progress": "Slice 408 of 815 · sub-TEST_ieeg.edf"
        }
    });
    let job = prepare_job("epilepsy", &unit, dir.path()).unwrap();
    assert_eq!(job.params[0], 24);
    assert_eq!(job.params[1], 4000);
    let encoded = serde_json::to_vec(&job.prepared).unwrap();
    assert!(
        encoded.len() < 32 * 1024,
        "iEEG prepared JSON must stay small, got {} bytes",
        encoded.len()
    );
    for channel in job.prepared["edfChannels"].as_array().unwrap() {
        assert!(channel.get("samples").is_none());
        assert_eq!(channel["sampleCount"], 4000);
    }
    let sums = kernels::run_kernel(&job.shader_id, &job.input, &job.params).unwrap();
    let finished = finish_job("epilepsy", &job.prepared, &sums).unwrap();
    assert!(finished["summary"].as_str().unwrap().contains("line-length"));
}

#[test]
fn dashboard_status_includes_supervisor_restart_notice() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");
    fs::write(
        dir.path().join("runner-supervisor.json"),
        r#"{"message":"The local runner exited unexpectedly and is restarting.","restarts":2,"lastExitCode":-1073740791}"#,
    )
    .unwrap();
    let coordinator = Coordinator::new(dir.path().to_path_buf()).unwrap();
    let status = coordinator.status();
    assert_eq!(
        status["recoveryNotice"]["message"],
        "The local runner exited unexpectedly and is restarting."
    );
    assert_eq!(status["recoveryNotice"]["restarts"], 2);
    let logs = status["coordinatorLogs"].as_array().cloned().unwrap_or_default();
    assert!(logs.iter().any(|entry| {
        entry
            .get("line")
            .and_then(|v| v.as_str())
            .map(|text| text.contains("restarting"))
            .unwrap_or(false)
    }));
}
