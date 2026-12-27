use serde_json::{json, Value};
use sysinfo::System;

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
    })
}

pub fn detect_gpus(adapter_name: Option<&str>) -> (Option<Value>, Vec<Value>) {
    if let Some(name) = adapter_name {
        let gpu = json!({
            "name": name,
            "source": "wgpu",
        });
        return (Some(gpu.clone()), vec![gpu]);
    }
    (None, Vec::new())
}
