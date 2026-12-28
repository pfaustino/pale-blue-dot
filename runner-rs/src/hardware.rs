use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::System;

struct GpuCache {
    at: Instant,
    adapter: Option<String>,
    gpu: Option<Value>,
    gpus: Vec<Value>,
}

static GPU_CACHE: OnceLock<Mutex<Option<GpuCache>>> = OnceLock::new();

pub fn hardware_profile() -> Value {
    let mut sys = System::new_all();
    sys.refresh_all();
    let cpu_model = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .unwrap_or_else(|| "unknown CPU".into());
    json!({
        "hostname": System::host_name().unwrap_or_else(|| "unknown".into()),
        "platform": std::env::consts::OS,
        "platformLabel": match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            other => other,
        },
        "osType": System::name().unwrap_or_else(|| std::env::consts::OS.into()),
        "osRelease": System::os_version().unwrap_or_default(),
        "arch": std::env::consts::ARCH,
        "cpuModel": cpu_model,
        "cpuCores": sys.cpus().len(),
        "ramBytes": sys.total_memory(),
        "ramGb": ((sys.total_memory() as f64 / 1024.0 / 1024.0 / 1024.0) * 10.0).round() / 10.0,
        "freeRamGb": ((sys.available_memory() as f64 / 1024.0 / 1024.0 / 1024.0) * 10.0).round() / 10.0,
        "runtime": "pale-blue-dot-rs",
        "node": "pale-blue-dot-rs",
    })
}

pub fn detect_gpus(adapter_name: Option<&str>) -> (Option<Value>, Vec<Value>) {
    let cache = GPU_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.as_ref() {
            if cached.at.elapsed() < Duration::from_secs(8)
                && cached.adapter.as_deref() == adapter_name
            {
                return (cached.gpu.clone(), cached.gpus.clone());
            }
        }
    }
    let detected = detect_gpus_uncached(adapter_name);
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(GpuCache {
            at: Instant::now(),
            adapter: adapter_name.map(|s| s.to_string()),
            gpu: detected.0.clone(),
            gpus: detected.1.clone(),
        });
    }
    detected
}

fn detect_gpus_uncached(adapter_name: Option<&str>) -> (Option<Value>, Vec<Value>) {
    let mut gpus = nvidia_smi_gpus();
    if gpus.is_empty() {
        if let Some(name) = adapter_name {
            gpus.push(json!({
                "name": name,
                "source": "wgpu",
            }));
        }
    } else if let Some(name) = adapter_name {
        if let Some(first) = gpus.first_mut() {
            if first.get("name").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                first["name"] = json!(name);
            }
        }
    }
    (gpus.first().cloned(), gpus)
}

fn nvidia_smi_gpus() -> Vec<Value> {
    let output = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.used,utilization.gpu,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split(',').map(|p| p.trim()).collect();
            if parts.len() < 2 || parts[0].is_empty() {
                return None;
            }
            Some(json!({
                "name": parts[0],
                "vramTotalMb": parts.get(1).and_then(|v| v.parse::<f64>().ok()),
                "vramUsedMb": parts.get(2).and_then(|v| v.parse::<f64>().ok()),
                "utilizationGpu": parts.get(3).and_then(|v| v.parse::<f64>().ok()),
                "temperatureC": parts.get(4).and_then(|v| v.parse::<f64>().ok()),
                "source": "nvidia-smi",
            }))
        })
        .collect()
}
