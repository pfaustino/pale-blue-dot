use crate::paths::offline;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/boinc-manifest.json";

static DISCOVERED: OnceLock<Mutex<Discovery>> = OnceLock::new();

#[derive(Default)]
struct Discovery {
    done: bool,
    url: Option<String>,
}

fn discovered_slot() -> &'static Mutex<Discovery> {
    DISCOVERED.get_or_init(|| Mutex::new(Discovery::default()))
}

#[derive(Debug, Clone)]
pub struct DeviceIdentity {
    pub device_id: String,
    pub contributor_id: String,
}

#[derive(Debug, Clone)]
pub struct Lease {
    pub work_unit_id: String,
    pub replica_slot: u64,
    pub cause_id: String,
    pub lease_ttl_sec: u64,
    pub payload: Value,
    pub bundle_sha256: String,
    pub bundle_generation: u64,
}

#[derive(Debug, Clone)]
pub struct SubmitOutcome {
    pub status: String,
    pub result_sha256: Option<String>,
    pub raw: Value,
}

#[derive(Debug)]
pub enum RemoteError {
    NoWork(String),
    Http { status: u16, message: String },
    Other(String),
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RemoteError::NoWork(msg) | RemoteError::Other(msg) => write!(f, "{msg}"),
            RemoteError::Http { status, message } => write!(f, "HTTP {status}: {message}"),
        }
    }
}

impl std::error::Error for RemoteError {}

fn trim_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/').to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn env_coordinator_url() -> Option<String> {
    std::env::var("PBD_BOINC_SERVER_URL")
        .ok()
        .and_then(|s| trim_url(&s))
}

fn url_from_manifest(manifest: &Value) -> Option<String> {
    for key in ["coordinatorUrl", "coordinator_url", "boincServerUrl"] {
        if let Some(url) = manifest
            .get(key)
            .and_then(|v| v.as_str())
            .and_then(trim_url)
        {
            return Some(url);
        }
    }
    if let Some(coord) = manifest.get("coordinator") {
        if let Some(url) = coord.as_str().and_then(trim_url) {
            return Some(url);
        }
        for key in ["url", "baseUrl", "base_url"] {
            if let Some(url) = coord.get(key).and_then(|v| v.as_str()).and_then(trim_url) {
                return Some(url);
            }
        }
    }
    None
}

fn release_manifest_url() -> String {
    std::env::var("PBD_BOINC_MANIFEST_URL").unwrap_or_else(|_| DEFAULT_MANIFEST_URL.to_string())
}

pub fn discover_coordinator_url(data_dir: &Path) -> Result<Option<String>> {
    if let Some(url) = env_coordinator_url() {
        let mut slot = discovered_slot().lock().unwrap();
        slot.done = true;
        slot.url = Some(url.clone());
        return Ok(Some(url));
    }
    {
        let slot = discovered_slot().lock().unwrap();
        if slot.done {
            return Ok(slot.url.clone());
        }
    }
    let cache_path = data_dir.join("coordinator-url.txt");
    if offline() {
        // Offline mode stays local unless a coordinator URL is set explicitly.
        return Ok(None);
    }
    let manifest: Value = match crate::datasets::fetch_buffer(&release_manifest_url())
        .and_then(|buf| serde_json::from_slice(&buf).map_err(Into::into))
    {
        Ok(value) => value,
        Err(err) => {
            if let Ok(text) = fs::read_to_string(&cache_path) {
                if let Some(url) = trim_url(&text) {
                    let mut slot = discovered_slot().lock().unwrap();
                    slot.url = Some(url.clone());
                    return Ok(Some(url));
                }
            }
            return Err(err);
        }
    };
    let mut slot = discovered_slot().lock().unwrap();
    slot.done = true;
    if let Some(url) = url_from_manifest(&manifest) {
        fs::write(&cache_path, format!("{url}\n"))?;
        slot.url = Some(url.clone());
        return Ok(Some(url));
    }
    slot.url = None;
    let _ = fs::remove_file(cache_path);
    Ok(None)
}

pub fn coordinator_base() -> Option<String> {
    env_coordinator_url().or_else(|| discovered_slot().lock().unwrap().url.clone())
}

fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom_fill(&mut buf)?;
    Ok(hex::encode(buf))
}

fn getrandom_fill(buf: &mut [u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut file = fs::File::open("/dev/urandom")?;
        file.read_exact(buf)?;
        return Ok(());
    }
    #[cfg(not(unix))]
    {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        use std::time::{SystemTime, UNIX_EPOCH};
        let mut hasher = DefaultHasher::new();
        SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .hash(&mut hasher);
        std::process::id().hash(&mut hasher);
        buf.as_ptr().hash(&mut hasher);
        let seed = hasher.finish().to_le_bytes();
        for (i, slot) in buf.iter_mut().enumerate() {
            *slot = seed[i % seed.len()] ^ (i as u8).wrapping_mul(31);
        }
        Ok(())
    }
}

pub fn load_or_create_identity(data_dir: &Path) -> Result<DeviceIdentity> {
    if let Ok(forced) = std::env::var("PBD_DEVICE_ID") {
        if let Some(device_id) = trim_url(&forced).or_else(|| {
            let t = forced.trim().to_string();
            if t.is_empty() {
                None
            } else {
                Some(t)
            }
        }) {
            let contributor_id =
                std::env::var("PBD_CONTRIBUTOR_ID").unwrap_or_else(|_| device_id.clone());
            return Ok(DeviceIdentity {
                device_id,
                contributor_id,
            });
        }
    }
    let path = data_dir.join("device.json");
    if path.is_file() {
        let value: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
        let device_id = value
            .get("device_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("device.json is missing device_id"))?
            .to_string();
        let contributor_id = value
            .get("contributor_id")
            .and_then(|v| v.as_str())
            .unwrap_or(&device_id)
            .to_string();
        return Ok(DeviceIdentity {
            device_id,
            contributor_id,
        });
    }
    let identity = DeviceIdentity {
        device_id: format!("pbd-{}", random_hex(16)?),
        contributor_id: format!("contrib-{}", random_hex(8)?),
    };
    fs::create_dir_all(data_dir)?;
    fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "device_id": identity.device_id,
            "contributor_id": identity.contributor_id,
        }))?,
    )?;
    Ok(identity)
}

fn client() -> Result<reqwest::blocking::Client> {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    if let Some(existing) = CLIENT.get() {
        return Ok(existing.clone());
    }
    let built = reqwest::blocking::Client::builder()
        .user_agent("PaleBlueDotRunner/0.1")
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()?;
    Ok(CLIENT.get_or_init(|| built).clone())
}

fn retryable_status(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

fn request_json(
    method: &str,
    url: &str,
    body: Option<&Value>,
) -> Result<(u16, Value), RemoteError> {
    let http = client().map_err(|e| RemoteError::Other(e.to_string()))?;
    let mut last = RemoteError::Other(format!("failed to reach {url}"));
    for attempt in 0..5 {
        let mut req = if method == "POST" {
            http.post(url)
        } else {
            http.get(url)
        };
        if let Some(payload) = body {
            req = req.json(payload);
        }
        match req.send() {
            Ok(response) => {
                let status = response.status().as_u16();
                let text = response.text().unwrap_or_default();
                let parsed =
                    serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({"error": text}));
                if (200..300).contains(&status) {
                    return Ok((status, parsed));
                }
                let message = parsed
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&text)
                    .to_string();
                if status == 404 && message.contains("no work available") {
                    return Err(RemoteError::NoWork(message));
                }
                last = RemoteError::Http { status, message };
                if !retryable_status(status) || attempt == 4 {
                    return Err(last);
                }
            }
            Err(err) => {
                last = RemoteError::Other(err.to_string());
                if attempt == 4 {
                    return Err(last);
                }
            }
        }
        thread::sleep(Duration::from_millis(300 * 2u64.pow(attempt)));
    }
    Err(last)
}

#[derive(Clone)]
pub struct RemoteClient {
    pub base: String,
    pub identity: DeviceIdentity,
}

impl RemoteClient {
    pub fn new(base: String, data_dir: &Path) -> Result<Self> {
        Ok(Self {
            base: base.trim_end_matches('/').to_string(),
            identity: load_or_create_identity(data_dir)?,
        })
    }

    pub fn health(&self) -> Result<(), RemoteError> {
        request_json("GET", &format!("{}/health", self.base), None).map(|_| ())
    }

    pub fn register(&self, cause_id: &str, allow_cause_switch: bool) -> Result<Value, RemoteError> {
        self.register_with_compute(cause_id, allow_cause_switch, None, None)
    }

    pub fn register_with_compute(
        &self,
        cause_id: &str,
        allow_cause_switch: bool,
        lane: Option<&str>,
        gpu_name: Option<&str>,
    ) -> Result<Value, RemoteError> {
        let body = register_payload(
            &self.identity,
            cause_id,
            allow_cause_switch,
            lane,
            gpu_name,
        );
        request_json(
            "POST",
            &format!("{}/api/boinc/register", self.base),
            Some(&body),
        )
        .map(|(_, v)| v)
    }

    pub fn lease(
        &self,
        cause_id: &str,
        bundle_sha256: &str,
        bundle_generation: u64,
    ) -> Result<Lease, RemoteError> {
        let body = json!({
            "device_id": self.identity.device_id,
            "causeId": cause_id,
            "cause_id": cause_id,
            "bundle_sha256": bundle_sha256,
            "bundleSha256": bundle_sha256,
            "bundle_generation": bundle_generation,
            "bundleGeneration": bundle_generation,
        });
        let (_, value) = request_json(
            "POST",
            &format!("{}/api/boinc/lease", self.base),
            Some(&body),
        )?;
        Ok(Lease {
            work_unit_id: value
                .get("work_unit_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| RemoteError::Other("lease missing work_unit_id".into()))?
                .to_string(),
            replica_slot: value
                .get("replica_slot")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            cause_id: value
                .get("cause_id")
                .and_then(|v| v.as_str())
                .unwrap_or(cause_id)
                .to_string(),
            lease_ttl_sec: value
                .get("lease_ttl_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(120),
            payload: value.get("payload").cloned().unwrap_or(Value::Null),
            bundle_sha256: value
                .get("bundle_sha256")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            bundle_generation: value
                .get("bundle_generation")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
        })
    }

    pub fn renew(&self, work_unit_id: &str) -> Result<Value, RemoteError> {
        let body = json!({
            "work_unit_id": work_unit_id,
            "device_id": self.identity.device_id,
        });
        request_json(
            "POST",
            &format!("{}/api/boinc/renew", self.base),
            Some(&body),
        )
        .map(|(_, v)| v)
    }

    pub fn submit(
        &self,
        work_unit_id: &str,
        digest: &str,
        compute_lane: &str,
        compute_ms: u64,
        summary: &str,
        bundle_sha256: &str,
        bundle_generation: u64,
    ) -> Result<SubmitOutcome, RemoteError> {
        self.submit_with_result(
            work_unit_id,
            digest,
            compute_lane,
            compute_ms,
            summary,
            bundle_sha256,
            bundle_generation,
            None,
        )
    }

    pub fn submit_with_result(
        &self,
        work_unit_id: &str,
        digest: &str,
        compute_lane: &str,
        compute_ms: u64,
        summary: &str,
        bundle_sha256: &str,
        bundle_generation: u64,
        result_bytes: Option<&[u8]>,
    ) -> Result<SubmitOutcome, RemoteError> {
        let mut body = json!({
            "work_unit_id": work_unit_id,
            "device_id": self.identity.device_id,
            "contributor_id": self.identity.contributor_id,
            "result_sha256": digest,
            "compute_lane": compute_lane,
            "compute_ms": compute_ms,
            "summary": summary,
            "bundle_sha256": bundle_sha256,
            "bundleSha256": bundle_sha256,
            "bundle_generation": bundle_generation,
            "bundleGeneration": bundle_generation,
        });
        if let Err(err) = crate::result_upload::attach_result_fields(&mut body, result_bytes) {
            return Err(RemoteError::Other(format!(
                "could not encode result upload: {err}"
            )));
        }
        let (_, value) = request_json(
            "POST",
            &format!("{}/api/boinc/submit", self.base),
            Some(&body),
        )?;
        Ok(SubmitOutcome {
            status: value
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            result_sha256: value
                .get("result_sha256")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            raw: value,
        })
    }

    pub fn fail(&self, work_unit_id: &str, reason: &str) -> Result<Value, RemoteError> {
        let body = json!({
            "work_unit_id": work_unit_id,
            "device_id": self.identity.device_id,
            "reason": reason,
        });
        request_json(
            "POST",
            &format!("{}/api/boinc/fail", self.base),
            Some(&body),
        )
        .map(|(_, v)| v)
    }

    pub fn unit_status(&self, work_unit_id: &str) -> Result<Value, RemoteError> {
        request_json(
            "GET",
            &format!("{}/api/boinc/unit/{work_unit_id}", self.base),
            None,
        )
        .map(|(_, v)| v)
    }

    pub fn submit_benchmark(&self, body: &Value) -> Result<Value, RemoteError> {
        request_json(
            "POST",
            &format!("{}/api/boinc/benchmark", self.base),
            Some(body),
        )
        .map(|(_, v)| v)
    }

    pub fn benchmark_percentile(&self, score: u64) -> Result<Value, RemoteError> {
        request_json(
            "GET",
            &format!(
                "{}/api/boinc/benchmark/percentile?score={score}",
                self.base
            ),
            None,
        )
        .map(|(_, v)| v)
    }

    pub fn stats(&self) -> Result<Value, RemoteError> {
        request_json("GET", &format!("{}/api/boinc/stats", self.base), None).map(|(_, v)| v)
    }

    pub fn results_needed(&self, work_unit_ids: &[String]) -> Result<Value, RemoteError> {
        let body = json!({ "work_unit_ids": work_unit_ids });
        request_json(
            "POST",
            &format!("{}/api/boinc/results/needed", self.base),
            Some(&body),
        )
        .map(|(_, v)| v)
    }

    pub fn upload_result(
        &self,
        work_unit_id: &str,
        digest: &str,
        result_bytes: &[u8],
    ) -> Result<Value, RemoteError> {
        let (b64, encoding) = crate::result_upload::upload_fields(result_bytes)
            .map_err(|e| RemoteError::Other(e.to_string()))?;
        let body = json!({
            "work_unit_id": work_unit_id,
            "device_id": self.identity.device_id,
            "contributor_id": self.identity.contributor_id,
            "result_sha256": digest,
            "result_gzip_b64": b64,
            "result_encoding": encoding,
        });
        request_json(
            "POST",
            &format!("{}/api/boinc/result", self.base),
            Some(&body),
        )
        .map(|(_, v)| v)
    }
}

pub struct LeaseGuard {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl LeaseGuard {
    pub fn start(client: RemoteClient, work_unit_id: String, ttl_sec: u64) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let interval = Duration::from_secs((ttl_sec / 3).max(5).min(40));
        let handle = thread::spawn(move || {
            let _ = client.renew(&work_unit_id);
            let mut waited = Duration::from_secs(0);
            while !flag.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(200));
                waited += Duration::from_millis(200);
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                if waited >= interval {
                    waited = Duration::from_secs(0);
                    if let Err(err) = client.renew(&work_unit_id) {
                        eprintln!("lease renew failed for {work_unit_id}: {err}");
                    }
                }
            }
        });
        Self {
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for LeaseGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn identity_path(data_dir: &Path) -> PathBuf {
    data_dir.join("device.json")
}

pub fn runner_commit() -> String {
    option_env!("PBD_GIT_SHA")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

pub fn machine_hostname() -> String {
    hostname_from_sources(
        std::env::var("COMPUTERNAME").ok().as_deref(),
        std::env::var("HOSTNAME").ok().as_deref(),
        fs::read_to_string("/etc/hostname").ok().as_deref(),
    )
}

pub fn hostname_from_sources(
    computername: Option<&str>,
    hostname: Option<&str>,
    etc_hostname: Option<&str>,
) -> String {
    for value in [computername, hostname, etc_hostname] {
        if let Some(trimmed) = value.map(str::trim).filter(|item| !item.is_empty()) {
            return trimmed.to_string();
        }
    }
    "unknown".into()
}

pub fn default_compute_lane() -> (String, Option<String>) {
    let preference = std::env::var("PBD_COMPUTE_LANE").unwrap_or_else(|_| "auto".into());
    compute_lane_for_preference(&preference)
}

pub fn compute_lane_for_preference(preference: &str) -> (String, Option<String>) {
    let (wgpu_ready, gpu_name) = crate::gpu::gpu_snapshot();
    let cpu_only = matches!(preference, "cpu" | "cpu-only" | "cpu_only");
    if !cpu_only && wgpu_ready {
        ("wgpu".into(), gpu_name)
    } else {
        ("local-cpu".into(), None)
    }
}

pub fn register_payload(
    identity: &DeviceIdentity,
    cause_id: &str,
    allow_cause_switch: bool,
    lane: Option<&str>,
    gpu_name: Option<&str>,
) -> Value {
    register_payload_with_hostname(
        identity,
        cause_id,
        allow_cause_switch,
        lane,
        gpu_name,
        &machine_hostname(),
    )
}

pub fn register_payload_with_hostname(
    identity: &DeviceIdentity,
    cause_id: &str,
    allow_cause_switch: bool,
    lane: Option<&str>,
    gpu_name: Option<&str>,
    hostname: &str,
) -> Value {
    let (default_lane, default_gpu) = default_compute_lane();
    let lane = lane.unwrap_or(default_lane.as_str());
    let gpu_name = gpu_name
        .map(str::to_string)
        .or(default_gpu)
        .filter(|value| !value.trim().is_empty());
    let hostname = hostname.trim();
    let hostname = if hostname.is_empty() {
        "unknown"
    } else {
        hostname
    };
    let commit = runner_commit();
    json!({
        "device_id": identity.device_id,
        "contributor_id": identity.contributor_id,
        "cause_id": cause_id,
        "causeId": cause_id,
        "allow_cause_switch": allow_cause_switch,
        "hostname": hostname,
        "version": commit,
        "commit": commit,
        "lane": lane,
        "compute_lane": lane,
        "gpu_name": gpu_name,
        "capabilities": {
            "cpu": true,
            "gpu": lane == "wgpu",
            "runner": "pale-blue-dot-rs",
            "hostname": hostname,
            "version": commit,
            "commit": commit,
            "lane": lane,
            "gpu_name": gpu_name,
        }
    })
}
