mod common;

use pale_blue_dot_rs::canonical::i32_bytes_sha256;
use pale_blue_dot_rs::catalog::slice_at;
use pale_blue_dot_rs::jobs::{finish_job, prepare_job, run_cpu_job};
use pale_blue_dot_rs::kernels;
use serde_json::json;
use std::process::Command;

#[test]
fn cpu_kernels_are_deterministic_and_match_node_reference() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    std::env::set_var("PBD_OFFLINE", "1");

    let epilepsy_unit = json!({
        "unitId": "wu-epi",
        "researchCause": "epilepsy",
        "slice": slice_at("epilepsy", 0).unwrap(),
        "unitIndex": 1,
        "seed": 1
    });
    let epi = prepare_job("epilepsy", &epilepsy_unit, dir.path()).unwrap();
    let epi_a = kernels::run_kernel(&epi.shader_id, &epi.input, &epi.params).unwrap();
    let epi_b = kernels::run_kernel(&epi.shader_id, &epi.input, &epi.params).unwrap();
    assert_eq!(epi_a, epi_b);
    assert_eq!(i32_bytes_sha256(&epi_a), i32_bytes_sha256(&epi_b));
    assert_eq!(epi.params[0] * epi.params[4], epi_a.len() as u32);

    let lung_unit = json!({
        "unitId": "wu-lung",
        "researchCause": "lung-cancer",
        "slice": {"ligandStart": 0, "ligandCount": 4, "ligandIndex": 0, "progress": "batch 4"},
        "unitIndex": 1,
        "seed": 1
    });
    let lung = prepare_job("lung-cancer", &lung_unit, dir.path()).unwrap();
    let scores = kernels::lung_kernel(&lung.input, &lung.params);
    assert_eq!(scores.len(), lung.output_length);
    let finished = finish_job("lung-cancer", &lung.prepared, &scores).unwrap();
    assert_eq!(finished["ligands"].as_array().unwrap().len(), 4);

    if common::node_available() {
        let script = r#"
          process.env.PBD_OFFLINE = "1";
          const path = require("path");
          const epilepsy = require(process.argv[1]);
          const lung = require(process.argv[2]);
          const kernels = require(process.argv[3]);
          (async () => {
            const dataDir = process.argv[4];
            const epiUnit = { unitId: "wu-epi", researchCause: "epilepsy", slice: JSON.parse(process.argv[5]), unitIndex: 1, seed: 1 };
            const job = await epilepsy.prepareWebgpuJob(epiUnit, dataDir, true);
            const { cpuLineSums } = require(process.argv[6]);
            const sums = cpuLineSums(job.inputBuffer, job.prepared.job.plan);
            const crypto = require("crypto");
            const hash = crypto.createHash("sha256").update(Buffer.from(sums.buffer, sums.byteOffset, sums.byteLength)).digest("hex");
            const lungUnit = { unitId: "wu-lung", researchCause: "lung-cancer", slice: { ligandStart: 0, ligandCount: 4, ligandIndex: 0 }, unitIndex: 1, seed: 1 };
            const lungJob = await lung.prepareWebgpuJob(lungUnit, dataDir, true);
            const lungScores = kernels.lungKernel(lungJob.inputBuffer, lungJob.params);
            const lungHash = crypto.createHash("sha256").update(Buffer.from(lungScores.buffer, lungScores.byteOffset, lungScores.byteLength)).digest("hex");
            console.log(JSON.stringify({ epilepsy: hash, lung: lungHash, epiLen: sums.length, lungLen: lungScores.length }));
          })().catch((err) => { console.error(err); process.exit(1); });
        "#;
        let root = common::repo_root();
        let output = Command::new("node")
            .arg("-e")
            .arg(script)
            .arg(root.join("boinc-server/workloads/epilepsy.js"))
            .arg(root.join("boinc-server/workloads/lung-cancer.js"))
            .arg(root.join("boinc-server/lib/cause-kernels.js"))
            .arg(dir.path())
            .arg(epilepsy_unit["slice"].to_string())
            .arg(root.join("boinc-server/lib/line-length.js"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(parsed["epilepsy"].as_str().unwrap(), i32_bytes_sha256(&epi_a));
        assert_eq!(parsed["lung"].as_str().unwrap(), i32_bytes_sha256(&scores));
        assert_eq!(parsed["epiLen"].as_u64().unwrap() as usize, epi_a.len());
        assert_eq!(parsed["lungLen"].as_u64().unwrap() as usize, scores.len());
    }

    for cause in ["parkinsons", "alzheimers", "climate-oceans", "antimicrobial-resistance", "clean-energy"] {
        let unit = json!({
            "unitId": format!("wu-{cause}"),
            "researchCause": cause,
            "slice": slice_at(cause, 0).unwrap_or(json!({})),
            "unitIndex": 1,
            "seed": 12345
        });
        let result = run_cpu_job(cause, &unit, dir.path()).unwrap();
        assert!(result.get("sha256").and_then(|v| v.as_str()).unwrap().len() == 64);
        let again = run_cpu_job(cause, &unit, dir.path()).unwrap();
        assert_eq!(result["sha256"], again["sha256"], "{cause} result hash changed between runs");
    }
}

#[test]
fn epilepsy_32_config_sweep_is_stable() {
    let dir = common::temp_data();
    common::pack_offline_bundle(dir.path());
    let windows = [2.0, 4.0, 8.0, 16.0];
    let ratios = [0.5, 1.0];
    let thresholds = [2.0, 2.5, 3.0, 3.5];
    let mut hashes = Vec::new();
    for window in windows {
        for ratio in ratios {
            for threshold in thresholds {
                let unit = json!({
                    "slice": {
                        "file": "chb01/chb01_03.edf",
                        "caseId": "chb01",
                        "datasetId": "chbmit",
                        "sweepConfig": {
                            "windowSec": window,
                            "stepSec": window * ratio,
                            "thresholdMultiplier": threshold
                        }
                    }
                });
                let job = prepare_job("epilepsy", &unit, dir.path()).unwrap();
                let sums = kernels::run_kernel(&job.shader_id, &job.input, &job.params).unwrap();
                hashes.push(i32_bytes_sha256(&sums));
            }
        }
    }
    assert_eq!(hashes.len(), 32);
    assert_eq!(hashes.iter().collect::<std::collections::HashSet<_>>().len() > 1, true);
}
