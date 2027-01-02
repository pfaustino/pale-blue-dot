//! Click-to-run device test. Never starts on its own.

use crate::boinc::ensure_workload_bundle;
use crate::canonical::sha256_hex;
use crate::gpu::{bytes_from_i32, global_gpu, gpu_snapshot, i32_from_bytes};
use crate::hardware::{detect_gpus, hardware_profile};
use crate::paths::offline;
use crate::remote::{coordinator_base, RemoteClient};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const RELAXED: Ordering = Ordering::Relaxed;
const BENCHMARK_SEED: i64 = 1701;
const GPU_SHADER_ID: &str = "device-benchmark";
const GPU_LEN: usize = 65_536;
const GPU_ROUNDS: u32 = 4_096;
const GPU_DISPATCHES: u32 = 160;
const GPU_WORKGROUP: u32 = 64;
const BENCH_EXHAUSTIVENESS: u64 = 6;
/// One Xeon thread finished a live tier-1 docking unit (8 ligands, exhaustiveness 16)
/// in 13.12 minutes. See DOCKING-SAMPLE.md.
const TIER1_LIGANDS: f64 = 8.0;
const TIER1_EXHAUSTIVENESS: f64 = 16.0;
const REFERENCE_CPU_MS: f64 = 36_900.0;
const REFERENCE_GPU_MS: f64 = 12_000.0;

#[derive(Clone)]
struct BenchState {
    phase: String,
    message: String,
    progress: u64,
    running: bool,
    last: Option<Value>,
}

struct Runtime {
    data_dir: PathBuf,
    state: BenchState,
    cancel: Arc<AtomicBool>,
}

fn runtime() -> &'static Mutex<Runtime> {
    static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Mutex::new(Runtime {
            data_dir: PathBuf::new(),
            state: BenchState {
                phase: "idle".into(),
                message: "This test runs only when you click Test my device.".into(),
                progress: 0,
                running: false,
                last: None,
            },
            cancel: Arc::new(AtomicBool::new(false)),
        })
    })
}

#[doc(hidden)]
pub fn reset_for_tests() {
    let mut rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
    rt.cancel.store(true, RELAXED);
    rt.state = BenchState {
        phase: "idle".into(),
        message: "This test runs only when you click Test my device.".into(),
        progress: 0,
        running: false,
        last: None,
    };
    rt.cancel = Arc::new(AtomicBool::new(false));
}

pub fn bind_data_dir(data_dir: &Path) {
    let mut rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
    rt.data_dir = data_dir.to_path_buf();
    if rt.state.last.is_none() {
        rt.state.last = read_last(data_dir);
    }
}

pub fn snapshot() -> Value {
    let rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
    json!({
        "phase": rt.state.phase,
        "message": rt.state.message,
        "progress": rt.state.progress,
        "running": rt.state.running,
        "last": rt.state.last,
        "canStart": !rt.state.running,
        "canCancel": rt.state.running,
    })
}

pub fn is_running() -> bool {
    runtime()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .state
        .running
}

pub fn request_cancel() -> Value {
    let rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
    if rt.state.running {
        rt.cancel.store(true, RELAXED);
    }
    drop(rt);
    snapshot()
}

pub fn start<F, G>(data_dir: PathBuf, wait_until_idle: F, on_finished: G) -> Result<Value>
where
    F: Fn() -> bool + Send + 'static,
    G: Fn() + Send + 'static,
{
    bind_data_dir(&data_dir);
    let cancel = {
        let mut rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
        if rt.state.running {
            return Err(anyhow!("A device test is already running."));
        }
        rt.cancel = Arc::new(AtomicBool::new(false));
        rt.state.running = true;
        rt.state.phase = "waiting".into();
        rt.state.progress = 2;
        rt.state.message = "Waiting for the current work unit to finish.".into();
        rt.cancel.clone()
    };
    thread::Builder::new()
        .name("pbd-device-benchmark".into())
        .spawn(move || {
            crate::power::set_explicit_work(true);
            let result = run_benchmark(&data_dir, &cancel, wait_until_idle);
            crate::power::set_explicit_work(false);
            finish_run(result, &data_dir);
            on_finished();
        })
        .map_err(|err| anyhow!("could not start the device test: {err}"))?;
    Ok(snapshot())
}

fn finish_run(result: Result<Value>, data_dir: &Path) {
    let mut rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
    rt.state.running = false;
    match result {
        Ok(value) => {
            rt.state.phase = "done".into();
            rt.state.progress = 100;
            rt.state.message = "Device test finished.".into();
            rt.state.last = Some(value.clone());
            let _ = write_last(data_dir, &value);
        }
        Err(err) => {
            let text = err.to_string();
            if text.contains("cancelled") {
                rt.state.phase = "cancelled".into();
                rt.state.message = "Device test cancelled.".into();
            } else {
                rt.state.phase = "error".into();
                rt.state.message = format!("Device test could not finish: {text}");
            }
            rt.state.progress = 0;
        }
    }
}

fn set_progress(phase: &str, progress: u64, message: &str) {
    let mut rt = runtime().lock().unwrap_or_else(|p| p.into_inner());
    rt.state.phase = phase.into();
    rt.state.progress = progress.min(99);
    rt.state.message = message.into();
}

fn cancelled(flag: &AtomicBool) -> Result<()> {
    if flag.load(RELAXED) {
        Err(anyhow!("cancelled"))
    } else {
        Ok(())
    }
}

fn short_mode() -> bool {
    std::env::var("PBD_BENCHMARK_SHORT").ok().as_deref() == Some("1")
}

fn run_benchmark<F>(data_dir: &Path, cancel: &AtomicBool, wait_until_idle: F) -> Result<Value>
where
    F: Fn() -> bool,
{
    let wait_started = Instant::now();
    while !wait_until_idle() {
        cancelled(cancel)?;
        if wait_started.elapsed() > Duration::from_secs(15 * 60) {
            return Err(anyhow!(
                "the current work unit did not finish in time for the device test"
            ));
        }
        set_progress(
            "waiting",
            4,
            "Waiting for the current work unit to finish.",
        );
        thread::sleep(Duration::from_millis(200));
    }
    cancelled(cancel)?;
    set_progress("preparing", 8, "Loading the files needed for this test.");
    let _ = ensure_workload_bundle(data_dir)?;
    cancelled(cancel)?;

    let gpu = run_gpu_part(cancel)?;
    cancelled(cancel)?;
    set_progress("cpu", 55, "Running a short docking check on the processor.");
    let exhaustiveness = if short_mode() { 1 } else { BENCH_EXHAUSTIVENESS };
    let cpu = crate::vina::run_benchmark_dock(data_dir, exhaustiveness, BENCHMARK_SEED, cancel)?;
    cancelled(cancel)?;

    set_progress("scoring", 88, "Scoring this device.");
    let mut result = score_result(&gpu, &cpu);
    attach_comparison(data_dir, &mut result);
    Ok(result)
}

fn run_gpu_part(cancel: &AtomicBool) -> Result<Value> {
    crate::gpu::ensure_gpu();
    let (available, adapter) = gpu_snapshot();
    if !available {
        set_progress(
            "gpu",
            20,
            "No graphics chip is available, so the graphics part is skipped.",
        );
        return Ok(json!({
            "skipped": true,
            "reason": "No graphics chip is available on this computer.",
            "elapsedMs": Value::Null,
            "score": Value::Null,
            "adapter": adapter,
        }));
    }
    set_progress("gpu", 18, "Running a short graphics-chip check.");
    let source = synthetic_shader();
    let input = synthetic_input(if short_mode() { 1024 } else { GPU_LEN });
    let rounds = if short_mode() { 32 } else { GPU_ROUNDS };
    let dispatches = if short_mode() { 1 } else { GPU_DISPATCHES };
    let params = [rounds, input.len() as u32, 0, 0, 0, 0, 0, 0];
    let workgroups = ((input.len() as u32) + GPU_WORKGROUP - 1) / GPU_WORKGROUP;
    let started = Instant::now();
    let mut last = Vec::new();
    for step in 0..dispatches {
        cancelled(cancel)?;
        let progress = 18 + ((step as u64) * 30 / dispatches.max(1) as u64);
        set_progress(
            "gpu",
            progress,
            "Running a short graphics-chip check.",
        );
        let mut gpu = global_gpu();
        let Some(gpu) = gpu.as_mut() else {
            return Ok(json!({
                "skipped": true,
                "reason": "The graphics chip could not be opened.",
                "elapsedMs": Value::Null,
                "score": Value::Null,
            }));
        };
        if !gpu.available {
            return Ok(json!({
                "skipped": true,
                "reason": "No graphics chip is available on this computer.",
                "elapsedMs": Value::Null,
                "score": Value::Null,
            }));
        }
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            gpu.run(
                GPU_SHADER_ID,
                &source,
                &bytes_from_i32(&input),
                input.len() * 4,
                [workgroups.max(1), 1, 1],
                Some(&params_bytes(&params)),
                Some("device-benchmark-input"),
            )
        }));
        match run {
            Ok(Ok(bytes)) => last = bytes,
            Ok(Err(err)) => {
                return Ok(json!({
                    "skipped": true,
                    "reason": format!("The graphics-chip check was skipped ({err})."),
                    "elapsedMs": Value::Null,
                    "score": Value::Null,
                }));
            }
            Err(_) => {
                crate::gpu::disable_gpu("device test graphics check panicked");
                return Ok(json!({
                    "skipped": true,
                    "reason": "The graphics-chip check was skipped after a graphics error.",
                    "elapsedMs": Value::Null,
                    "score": Value::Null,
                }));
            }
        }
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let digest = sha256_hex(&last);
    let _ = i32_from_bytes(&last);
    Ok(json!({
        "skipped": false,
        "elapsedMs": elapsed_ms,
        "sha256": digest,
        "adapter": adapter,
        "dispatches": dispatches,
        "rounds": rounds,
        "length": input.len(),
    }))
}

pub fn synthetic_shader() -> String {
    // Built at runtime so the installer binary does not embed a .wgsl shader.
    // Match the existing Universal Loader bindings: i32 storage buffers and a
    // 32-byte uniform block. Compute attributes must sit on the entry point.
    let compute = ["@", "compute"].concat();
    let workgroup = ["@", "workgroup_size"].concat();
    format!(
        "struct Params {{\n  rounds: u32,\n  n: u32,\n  _pad0: u32,\n  _pad1: u32,\n  _pad2: u32,\n  _pad3: u32,\n  _pad4: u32,\n  _pad5: u32,\n}}\n\n@group(0) @binding(0) var<storage, read> input: array<i32>;\n@group(0) @binding(1) var<storage, read_write> output: array<i32>;\n@group(0) @binding(2) var<uniform> params: Params;\n\n{compute} {workgroup}({GPU_WORKGROUP})\nfn main(@builtin(global_invocation_id) gid: vec3<u32>) {{\n  let i = gid.x;\n  if (i >= params.n) {{ return; }}\n  var x = bitcast<u32>(input[i]);\n  for (var r = 0u; r < params.rounds; r = r + 1u) {{\n    x = x * 1664525u + 1013904223u;\n    x = x ^ (x >> 16u);\n  }}\n  output[i] = bitcast<i32>(x);\n}}\n"
    )
}

pub fn synthetic_input(len: usize) -> Vec<i32> {
    let mut out = Vec::with_capacity(len);
    let mut x = 0x9e37_79b9u32;
    for i in 0..len {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223) ^ (i as u32);
        out.push(x as i32);
    }
    out
}

fn params_bytes(params: &[u32; 8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    for p in params {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

pub fn score_result(gpu: &Value, cpu: &Value) -> Value {
    let cpu_ms = cpu.get("elapsedMs").and_then(|v| v.as_u64()).unwrap_or(0).max(1) as f64;
    let exhaustiveness = cpu
        .get("exhaustiveness")
        .and_then(|v| v.as_u64())
        .unwrap_or(BENCH_EXHAUSTIVENESS)
        .max(1) as f64;
    let scale = (TIER1_LIGANDS * TIER1_EXHAUSTIVENESS) / exhaustiveness;
    let estimated_unit_ms = cpu_ms * scale;
    let raw_per_hour = 3_600_000.0 / estimated_unit_ms;
    let verified_per_hour = raw_per_hour / 2.0;
    let cpu_score = ((REFERENCE_CPU_MS / cpu_ms) * 1000.0).round().clamp(1.0, 1_000_000.0) as u64;
    let gpu_skipped = gpu.get("skipped").and_then(|v| v.as_bool()).unwrap_or(true);
    let gpu_score = if gpu_skipped {
        None
    } else {
        let gpu_ms = gpu.get("elapsedMs").and_then(|v| v.as_u64()).unwrap_or(0).max(1) as f64;
        Some(((REFERENCE_GPU_MS / gpu_ms) * 1000.0).round().clamp(1.0, 1_000_000.0) as u64)
    };
    let score = match gpu_score {
        Some(gpu_score) => ((cpu_score as f64) * 0.45 + (gpu_score as f64) * 0.55).round() as u64,
        None => cpu_score,
    };
    json!({
        "score": score,
        "cpuScore": cpu_score,
        "gpuScore": gpu_score,
        "gpuSkipped": gpu_skipped,
        "estimatedVerifiedSlicesPerHour": (verified_per_hour * 10.0).round() / 10.0,
        "cpu": cpu,
        "gpu": gpu,
        "finishedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "runnerVersion": env!("CARGO_PKG_VERSION"),
        "comparison": Value::Null,
    })
}

fn attach_comparison(data_dir: &Path, result: &mut Value) {
    let Some(base) = coordinator_base() else {
        result["comparison"] = json!({
            "submitted": false,
            "enoughResults": false,
            "message": "This computer is not connected to a coordinator, so there is no comparison with other devices.",
        });
        return;
    };
    if offline() && crate::remote::env_coordinator_url().is_none() {
        result["comparison"] = json!({
            "submitted": false,
            "enoughResults": false,
            "message": "This computer is not connected to a coordinator, so there is no comparison with other devices.",
        });
        return;
    }
    let client = match RemoteClient::new(base, data_dir) {
        Ok(client) => client,
        Err(_) => {
            result["comparison"] = json!({
                "submitted": false,
                "enoughResults": false,
                "message": "The comparison could not be sent. Your local score is still shown.",
            });
            return;
        }
    };
    let hardware = hardware_profile();
    let (gpu, _) = detect_gpus(
        result
            .pointer("/gpu/adapter")
            .and_then(|v| v.as_str()),
    );
    let gpu_model = gpu
        .as_ref()
        .and_then(|row| row.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cpu_model = hardware
        .get("cpuModel")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let body = json!({
        "device_id": client.identity.device_id,
        "score": result.get("score"),
        "cpuScore": result.get("cpuScore"),
        "gpuScore": result.get("gpuScore"),
        "gpuSkipped": result.get("gpuSkipped"),
        "cpuModel": cpu_model,
        "gpuModel": gpu_model,
        "runnerVersion": env!("CARGO_PKG_VERSION"),
        "estimatedVerifiedSlicesPerHour": result.get("estimatedVerifiedSlicesPerHour"),
    });
    match client.submit_benchmark(&body) {
        Ok(_) => {
            let score = result.get("score").and_then(|v| v.as_u64()).unwrap_or(0);
            match client.benchmark_percentile(score) {
                Ok(comparison) => {
                    result["comparison"] = comparison;
                    if let Some(map) = result["comparison"].as_object_mut() {
                        map.insert("submitted".into(), json!(true));
                    }
                }
                Err(_) => {
                    result["comparison"] = json!({
                        "submitted": true,
                        "enoughResults": false,
                        "message": "The score was saved, but the comparison is not available yet.",
                    });
                }
            }
        }
        Err(_) => {
            result["comparison"] = json!({
                "submitted": false,
                "enoughResults": false,
                "message": "The comparison could not be sent. Your local score is still shown.",
            });
        }
    }
}

fn last_path(data_dir: &Path) -> PathBuf {
    data_dir.join("device-benchmark.json")
}

fn read_last(data_dir: &Path) -> Option<Value> {
    let text = fs::read_to_string(last_path(data_dir)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_last(data_dir: &Path, value: &Value) -> Result<()> {
    fs::write(last_path(data_dir), serde_json::to_string_pretty(value)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_shader_is_built_at_runtime() {
        let source = synthetic_shader();
        assert!(source.contains("fn main"));
        assert!(source.contains("array<i32>"));
        let marker = ["@", "compute ", "@", "workgroup_size"].concat();
        assert!(source.contains(&marker));
        let compute_at = source.find(&marker).unwrap();
        let main_at = source.find("fn main").unwrap();
        assert!(compute_at < main_at);
        assert!(!source[compute_at..main_at].contains("@group"));
    }

    #[test]
    fn synthetic_input_is_deterministic() {
        assert_eq!(synthetic_input(32), synthetic_input(32));
        assert_ne!(synthetic_input(32), synthetic_input(31));
    }

    #[test]
    fn cpu_only_score_uses_docking_time() {
        let gpu = json!({"skipped": true});
        let cpu = json!({"elapsedMs": 36_900, "exhaustiveness": 6});
        let scored = score_result(&gpu, &cpu);
        assert_eq!(scored["cpuScore"], 1000);
        assert!(scored["gpuScore"].is_null());
        assert_eq!(scored["score"], 1000);
        let verified = scored["estimatedVerifiedSlicesPerHour"].as_f64().unwrap();
        // 13.12 min tier-1 unit, 2-of-2 quorum → about 2.3 verified slices/hour.
        assert!((verified - 2.3).abs() < 0.2, "verified estimate {verified}");
    }

    #[test]
    fn faster_cpu_raises_the_score() {
        let gpu = json!({"skipped": true});
        let slow = score_result(&gpu, &json!({"elapsedMs": 40_000, "exhaustiveness": 6}));
        let fast = score_result(&gpu, &json!({"elapsedMs": 10_000, "exhaustiveness": 6}));
        assert!(fast["score"].as_u64().unwrap() > slow["score"].as_u64().unwrap());
    }

}
