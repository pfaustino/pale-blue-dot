use crate::boinc::{ensure_workload_bundle, read_shader};
use crate::canonical::i32_bytes_sha256;
use crate::catalog::slice_at;
use crate::gpu::{bytes_from_i32, global_gpu, gpu_summary_line, i32_from_bytes};
use crate::jobs::prepare_job;
use crate::kernels;
use crate::line_length::{pack_eeg, select_channels, window_plan};
use anyhow::{anyhow, Result};
use serde_json::json;
use std::path::Path;
use std::time::Instant;

pub fn run_bench(data_dir: &Path) -> Result<()> {
    println!("{}", gpu_summary_line());
    let ready = ensure_workload_bundle(data_dir)?;
    println!("Bundle source: {}", ready.source);
    bench_epilepsy(data_dir, &ready.project_dir)?;
    bench_lung(data_dir, &ready.project_dir)?;
    for cause in [
        "parkinsons",
        "alzheimers",
        "climate-oceans",
        "antimicrobial-resistance",
        "clean-energy",
    ] {
        bench_cause(cause, data_dir, &ready.project_dir)?;
    }
    Ok(())
}

fn bench_cause(cause: &str, data_dir: &Path, project_dir: &Path) -> Result<()> {
    let slice = slice_at(cause, 0).unwrap_or(json!({}));
    let unit = json!({"unitId": format!("bench-{cause}"), "researchCause": cause, "unitIndex": 1, "seed": 1, "slice": slice});
    let job = prepare_job(cause, &unit, data_dir)?;
    compare_kernel(cause, &job.shader_id, &job.input, &job.params, job.output_length, job.workgroup_count, &job.resident_key, project_dir)
}

fn bench_epilepsy(data_dir: &Path, project_dir: &Path) -> Result<()> {
    let slice = slice_at("epilepsy", 0).unwrap_or(json!({"file":"chb01/chb01_03.edf","caseId":"chb01"}));
    let unit = json!({"unitId":"bench-epilepsy","researchCause":"epilepsy","slice": slice});
    let job = prepare_job("epilepsy", &unit, data_dir)?;
    let configs = sweep_configs();
    println!("Epilepsy 32-config sweep ({} configs)", configs.len());
    let parsed_channels = job.prepared["edfChannels"].as_array().cloned().unwrap_or_default();
    let _ = parsed_channels;
    for (i, cfg) in configs.iter().enumerate() {
        let mut sweep_unit = unit.clone();
        sweep_unit["slice"]["sweepConfig"] = cfg.clone();
        let sweep_job = prepare_job("epilepsy", &sweep_unit, data_dir)?;
        compare_kernel(
            &format!("epilepsy[{i}]"),
            &sweep_job.shader_id,
            &sweep_job.input,
            &sweep_job.params,
            sweep_job.output_length,
            sweep_job.workgroup_count,
            &sweep_job.resident_key,
            project_dir,
        )?;
    }
    let _ = (pack_eeg, select_channels, window_plan);
    Ok(())
}

fn bench_lung(data_dir: &Path, project_dir: &Path) -> Result<()> {
    for count in [1usize, 4, 32, 121] {
        let unit = json!({
            "unitId": format!("bench-lung-{count}"),
            "researchCause": "lung-cancer",
            "slice": {"ligandStart": 0, "ligandCount": count, "ligandIndex": 0, "progress": format!("batch {count}")}
        });
        let job = prepare_job("lung-cancer", &unit, data_dir)?;
        if job.params[1] as usize != count {
            return Err(anyhow!(
                "lung-cancer batch {count} prepared {} ligands; need ChEMBL pagination or a larger dataset",
                job.params[1]
            ));
        }
        compare_kernel(
            &format!("lung-cancer[{count}]"),
            &job.shader_id,
            &job.input,
            &job.params,
            job.output_length,
            job.workgroup_count,
            &job.resident_key,
            project_dir,
        )?;
    }
    let first = prepare_job(
        "lung-cancer",
        &json!({"slice": slice_at("lung-cancer", 0).unwrap_or(json!({"ligandStart":0,"ligandCount":4}))}),
        data_dir,
    )?;
    let second = prepare_job(
        "lung-cancer",
        &json!({"slice": slice_at("lung-cancer", 1).unwrap_or(json!({"ligandStart":4,"ligandCount":4}))}),
        data_dir,
    )?;
    if first.input != second.input && first.resident_key == second.resident_key {
        return Err(anyhow!("lung-cancer consecutive batches reused the same resident_key"));
    }
    let mut mutated = second.input.clone();
    let table = second.params[3] as usize;
    let ligand_offset = mutated[table] as usize;
    mutated[ligand_offset] += 2500;
    let mutated_key = crate::resident::lung_resident_key(&mutated);
    if mutated_key == first.resident_key {
        return Err(anyhow!("lung-cancer mutated batch reused the previous resident_key"));
    }
    println!(
        "Lung Cancer resident keys: batch0={} batch1={} mutated={}",
        &first.resident_key[..12],
        &second.resident_key[..12],
        &mutated_key[..12]
    );
    let _ = project_dir;
    Ok(())
}

fn compare_kernel(
    label: &str,
    shader_id: &str,
    input: &[i32],
    params: &[u32; 8],
    output_length: usize,
    workgroups: u32,
    resident_key: &str,
    project_dir: &Path,
) -> Result<()> {
    let cpu_started = Instant::now();
    let cpu = kernels::run_kernel(shader_id, input, params)?;
    let cpu_ms = cpu_started.elapsed().as_secs_f64() * 1000.0;
    let cpu_hash = i32_bytes_sha256(&cpu);
    let mut gpu_hash = None;
    let mut gpu_ms = None;
    if let Ok((source, _)) = read_shader(project_dir, shader_id) {
        let mut gpu = global_gpu();
        if let Some(gpu) = gpu.as_mut() {
            if gpu.available {
                let started = Instant::now();
                match gpu.run(
                    shader_id,
                    &source,
                    &bytes_from_i32(input),
                    output_length * 4,
                    [workgroups.max(1), 1, 1],
                    Some(&params_bytes(params)),
                    Some(resident_key),
                ) {
                    Ok(bytes) => {
                        gpu_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                        let vals = i32_from_bytes(&bytes);
                        gpu_hash = Some(i32_bytes_sha256(&vals));
                        if vals != cpu {
                            return Err(anyhow!("{label}: GPU output diverged from CPU"));
                        }
                    }
                    Err(err) => println!("{label}: GPU skipped ({err})"),
                }
            }
        }
    }
    let speedup = match gpu_ms {
        Some(ms) if ms > 0.0 => format!(" speedup {:.2}x", cpu_ms / ms),
        Some(_) => " speedup inf".into(),
        None => " speedup n/a".into(),
    };
    println!(
        "{label}: cpu {cpu_ms:.2} ms sha={}{}{}{}",
        &cpu_hash[..12],
        gpu_ms.map(|ms| format!(" gpu {ms:.2} ms")).unwrap_or_else(|| " gpu n/a".into()),
        gpu_hash
            .as_ref()
            .map(|h| format!(" gpu_sha={}", &h[..12]))
            .unwrap_or_default(),
        speedup
    );
    if let Some(h) = gpu_hash {
        if h != cpu_hash {
            return Err(anyhow!("{label}: SHA-256 parity failed"));
        }
    }
    if cpu.len() != output_length {
        return Err(anyhow!("{label}: CPU output length mismatch"));
    }
    Ok(())
}

fn params_bytes(params: &[u32; 8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    for p in params {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

fn sweep_configs() -> Vec<serde_json::Value> {
    let windows = [2.0, 4.0, 8.0, 16.0];
    let ratios = [0.5, 1.0];
    let thresholds = [2.0, 2.5, 3.0, 3.5];
    let mut configs = Vec::new();
    for window in windows {
        for ratio in ratios {
            for threshold in thresholds {
                configs.push(json!({
                    "windowSec": window,
                    "stepRatio": ratio,
                    "stepSec": window * ratio,
                    "thresholdMultiplier": threshold,
                }));
            }
        }
    }
    configs
}
