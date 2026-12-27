use crate::boinc::{ensure_workload_bundle, read_shader, WAITING};
use crate::canonical::hash_result;
use crate::catalog::{expansion_slices, max_tier, records_spec, slice_at, slices_for, tier_label};
use crate::gpu::{bytes_from_i32, global_gpu, i32_from_bytes};
use crate::hardware::{detect_gpus, hardware_profile};
use crate::jobs::{finish_job, prepare_job};
use crate::kernels;
use crate::ledger::Ledger;
use crate::paths::{offline, resolve_data_dir};
use crate::project::{self, cause_by_id, default_cause_id, normalize_cause, rollover_order};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const POSTED_USD_PER_HOUR: f64 = 0.2;
const CRUNCHER_SHARE: f64 = 0.85;
const CREDIT_USD: f64 = 0.001;

#[derive(Clone)]
pub struct Coordinator {
    inner: Arc<Mutex<Inner>>,
}

struct Inner {
    data_dir: PathBuf,
    ledger: Ledger,
    units: Vec<Value>,
    research_cause: String,
    continuous: bool,
    paused: bool,
    preference: String,
    cause_cursors: HashMap<String, usize>,
    catalog_complete: HashMap<String, bool>,
    cause_tiers: HashMap<String, u32>,
    expanded_slices: HashMap<String, Vec<Value>>,
    logs: Vec<Value>,
    project_dir: Option<PathBuf>,
    boinc_waiting: bool,
    boinc_error: Option<String>,
    active: Option<Value>,
    hardware: Value,
}

impl Coordinator {
    pub fn new(data_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&data_dir)?;
        fs::create_dir_all(data_dir.join("results"))?;
        let ledger = Ledger::open(&data_dir.join("ledger.jsonl"))?;
        let mut inner = Inner {
            data_dir,
            ledger,
            units: Vec::new(),
            research_cause: std::env::var("PBD_RESEARCH_CAUSE").unwrap_or_default(),
            continuous: std::env::var("PBD_CONTINUOUS").ok().as_deref() != Some("0"),
            paused: false,
            preference: std::env::var("PBD_COMPUTE_LANE").unwrap_or_else(|_| "auto".into()),
            cause_cursors: HashMap::new(),
            catalog_complete: HashMap::new(),
            cause_tiers: HashMap::new(),
            expanded_slices: HashMap::new(),
            logs: Vec::new(),
            project_dir: None,
            boinc_waiting: true,
            boinc_error: None,
            active: None,
            hardware: hardware_profile(),
        };
        inner.load_state();
        if inner.ledger.entries.is_empty() {
            inner.ledger.append(
                "ledger_opened",
                json!({"coordinator": "local-pilot-rs", "experimentId": "heat-diffusion-sweep"}),
            )?;
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }

    pub fn from_env() -> Result<Self> {
        Self::new(resolve_data_dir())
    }

    pub fn status(&self) -> Value {
        self.inner.lock().unwrap().status()
    }

    pub fn set_research_cause(&self, cause_id: &str) -> Result<Value> {
        let mut inner = self.inner.lock().unwrap();
        inner.research_cause = normalize_cause(cause_id);
        inner.save()?;
        let cause = cause_by_id(&inner.research_cause);
        let research_cause = inner.research_cause.clone();
        inner.ledger.append(
            "research_cause_updated",
            json!({
                "researchCause": research_cause,
                "researchLabel": cause.as_ref().map(|c| c.cause.clone()).unwrap_or_default(),
                "studyTitle": cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or_default(),
            }),
        )?;
        inner.push_log(&format!(
            "Research cause set to {}",
            cause.map(|c| c.cause).unwrap_or(research_cause)
        ));
        Ok(inner.status())
    }

    pub fn pause(&self) -> Value {
        let mut inner = self.inner.lock().unwrap();
        inner.paused = true;
        inner.status()
    }

    pub fn resume(&self) -> Value {
        let mut inner = self.inner.lock().unwrap();
        inner.paused = false;
        inner.status()
    }

    pub fn set_continuous(&self, enabled: bool) -> Result<Value> {
        let mut inner = self.inner.lock().unwrap();
        inner.continuous = enabled;
        inner.save()?;
        inner.ledger.append("continuous_updated", json!({"continuous": enabled}))?;
        Ok(inner.status())
    }

    pub fn set_preference(&self, preference: &str) -> Result<Value> {
        let mut inner = self.inner.lock().unwrap();
        inner.preference = match preference {
            "gpu" | "gpu-only" | "gpu_only" => "gpu".into(),
            "cpu" | "cpu-only" | "cpu_only" => "cpu".into(),
            _ => "auto".into(),
        };
        inner.save()?;
        Ok(inner.status())
    }

    pub fn queue_units(&self, count: usize) -> Result<Value> {
        let mut inner = self.inner.lock().unwrap();
        let queued = inner.queue_units(count)?;
        Ok(json!({"queued": queued, "status": inner.status()}))
    }

    pub fn ledger_json(&self) -> Value {
        self.inner.lock().unwrap().ledger.to_json()
    }

    pub fn ledger_csv(&self) -> String {
        self.inner.lock().unwrap().ledger.to_csv()
    }

    pub fn read_result(&self, unit_id: &str) -> Option<Value> {
        let path = self
            .inner
            .lock()
            .unwrap()
            .data_dir
            .join("results")
            .join(format!("{unit_id}.json"));
        fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok())
    }

    pub fn read_shader_source(&self, id: &str) -> Option<String> {
        let inner = self.inner.lock().unwrap();
        let dir = inner.project_dir.as_ref()?;
        read_shader(dir, id).ok().map(|(src, _)| src)
    }

    pub fn tick(&self) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        if inner.paused {
            return Ok(());
        }
        match ensure_workload_bundle(&inner.data_dir) {
            Ok(ready) => {
                inner.project_dir = Some(ready.project_dir);
                inner.boinc_waiting = false;
                inner.boinc_error = None;
                if inner.research_cause.is_empty() {
                    inner.research_cause = normalize_cause(&default_cause_id());
                } else {
                    inner.research_cause = normalize_cause(&inner.research_cause);
                }
                if inner.units.is_empty() {
                    let count = std::env::var("PBD_QUEUE")
                        .ok()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(3);
                    inner.queue_units(count)?;
                }
            }
            Err(err) => {
                inner.boinc_waiting = true;
                inner.boinc_error = Some(err.to_string());
                inner.push_log(&format!("{WAITING}: {err}"));
                return Ok(());
            }
        }
        if inner.next_assignment().is_none() && inner.continuous {
            inner.advance_continuous()?;
        }
        let Some((index, role)) = inner.next_assignment() else {
            return Ok(());
        };
        inner.execute(index, &role)?;
        Ok(())
    }
}

impl Inner {
    fn load_state(&mut self) {
        let path = self.data_dir.join("state.json");
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(state) = serde_json::from_str::<Value>(&text) {
                self.units = state.get("units").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                if let Some(cause) = state.get("researchCause").and_then(|v| v.as_str()) {
                    self.research_cause = cause.to_string();
                }
                if let Some(c) = state.get("continuous").and_then(|v| v.as_bool()) {
                    self.continuous = c;
                }
                if let Some(p) = state.get("preference").and_then(|v| v.as_str()) {
                    self.preference = p.to_string();
                }
                if let Some(map) = state.get("causeCursors").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.cause_cursors.insert(k.clone(), v.as_u64().unwrap_or(0) as usize);
                    }
                }
                if let Some(map) = state.get("causeTiers").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.cause_tiers.insert(k.clone(), v.as_u64().unwrap_or(1) as u32);
                    }
                }
                if let Some(map) = state.get("expandedSlices").and_then(|v| v.as_object()) {
                    for (k, v) in map {
                        self.expanded_slices
                            .insert(k.clone(), v.as_array().cloned().unwrap_or_default());
                    }
                }
            }
        }
    }

    fn save(&self) -> Result<()> {
        let path = self.data_dir.join("state.json");
        let tmp = self.data_dir.join("state.json.tmp");
        let state = json!({
            "units": self.units,
            "researchCause": self.research_cause,
            "continuous": self.continuous,
            "preference": self.preference,
            "causeCursors": self.cause_cursors,
            "catalogComplete": self.catalog_complete,
            "causeTiers": self.cause_tiers,
            "expandedSlices": self.expanded_slices,
        });
        fs::write(&tmp, serde_json::to_string_pretty(&state)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    fn push_log(&mut self, line: &str) {
        self.logs.push(json!({"t": now_ms(), "line": line}));
        if self.logs.len() > 200 {
            self.logs.remove(0);
        }
    }

    fn active_slices(&self, cause: &str) -> Vec<Value> {
        if let Some(slices) = self.expanded_slices.get(cause) {
            if !slices.is_empty() {
                return slices.clone();
            }
        }
        slices_for(cause)
    }

    fn verified_slice_ids(&self, cause: &str) -> HashSet<String> {
        self.units
            .iter()
            .filter(|u| u.get("researchCause").and_then(|v| v.as_str()) == Some(cause) && u.get("status").and_then(|v| v.as_str()) == Some("verified"))
            .filter_map(|u| u.get("slice").and_then(|s| s.get("id")).and_then(|v| v.as_str()).map(|s| s.to_string()))
            .filter(|id| {
                self.units.iter().any(|u| {
                    u.get("slice").and_then(|s| s.get("id")).and_then(|v| v.as_str()) == Some(id)
                        && self.data_dir.join("results").join(format!("{}.json", u.get("unitId").and_then(|v| v.as_str()).unwrap_or(""))).is_file()
                })
            })
            .collect()
    }

    fn verified_count(&self, cause: &str) -> usize {
        let verified = self.verified_slice_ids(cause);
        self.active_slices(cause)
            .iter()
            .filter(|s| s.get("id").and_then(|v| v.as_str()).map(|id| verified.contains(id)).unwrap_or(false))
            .count()
    }

    fn catalog_finished(&self, cause: &str) -> bool {
        let catalog = self.active_slices(cause);
        !catalog.is_empty() && self.verified_count(cause) >= catalog.len()
    }

    fn has_open_work(&self, cause: &str) -> bool {
        self.units.iter().any(|u| {
            u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                && matches!(
                    u.get("status").and_then(|v| v.as_str()),
                    Some("queued" | "assigned" | "unverified" | "verifying")
                )
        })
    }

    fn has_retryable_quarantine(&self, cause: &str) -> bool {
        self.units.iter().any(|u| {
            u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                && u.get("status").and_then(|v| v.as_str()) == Some("quarantined")
                && u.get("retryCount").and_then(|v| v.as_u64()).unwrap_or(0) < 2
        })
    }

    fn permanently_quarantined(&self, cause: &str) -> HashSet<String> {
        self.units
            .iter()
            .filter(|u| {
                u.get("researchCause").and_then(|v| v.as_str()) == Some(cause)
                    && u.get("status").and_then(|v| v.as_str()) == Some("quarantined")
                    && u.get("retryCount").and_then(|v| v.as_u64()).unwrap_or(0) >= 2
            })
            .filter_map(|u| u.get("slice").and_then(|s| s.get("id")).and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect()
    }

    fn tier_exhausted(&self, cause: &str) -> bool {
        if self.has_open_work(cause) || self.has_retryable_quarantine(cause) {
            return false;
        }
        let catalog = self.active_slices(cause);
        if catalog.is_empty() {
            return false;
        }
        let verified = self.verified_slice_ids(cause);
        let quarantined = self.permanently_quarantined(cause);
        catalog.iter().all(|slice| {
            slice
                .get("id")
                .and_then(|v| v.as_str())
                .map(|id| verified.contains(id) || quarantined.contains(id))
                .unwrap_or(false)
        })
    }

    fn next_slice_peek(&self, cause: &str) -> Option<Value> {
        let used: HashSet<String> = self
            .units
            .iter()
            .filter(|u| u.get("researchCause").and_then(|v| v.as_str()) == Some(cause))
            .filter_map(|u| u.get("slice").and_then(|s| s.get("id")).and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect();
        self.active_slices(cause)
            .into_iter()
            .find(|slice| slice.get("id").and_then(|v| v.as_str()).map(|id| !used.contains(id)).unwrap_or(false))
    }

    fn next_slice(&mut self, cause: &str) -> Option<Value> {
        let slice = self.next_slice_peek(cause)?;
        let catalog = self.active_slices(cause);
        if let Some(id) = slice.get("id").and_then(|v| v.as_str()) {
            if let Some(idx) = catalog.iter().position(|s| s.get("id").and_then(|v| v.as_str()) == Some(id)) {
                self.cause_cursors.insert(cause.to_string(), idx + 1);
            }
        }
        Some(slice)
    }

    fn cause_has_work(&self, cause: &str) -> bool {
        if self.has_open_work(cause) || self.has_retryable_quarantine(cause) {
            return true;
        }
        if self.next_slice_peek(cause).is_some() {
            return true;
        }
        (self.catalog_finished(cause) || self.tier_exhausted(cause))
            && self.cause_tiers.get(cause).copied().unwrap_or(1) < max_tier(cause)
    }

    fn expand_cause(&mut self, cause: &str) -> Result<bool> {
        let tier = self.cause_tiers.get(cause).copied().unwrap_or(1);
        if tier >= max_tier(cause) {
            return Ok(false);
        }
        let next = tier + 1;
        let records = records_spec(cause, next);
        let mut records_text = String::new();
        if offline() {
            if let Some(spec) = &records {
                let fixture = spec.get("fixture").and_then(|v| v.as_str()).unwrap_or("epilepsy/RECORDS");
                if let Some(root) = crate::paths::fixture_root() {
                    let path = root.join(fixture);
                    if path.is_file() {
                        records_text = fs::read_to_string(path).unwrap_or_default();
                    }
                }
            }
        }
        let slices = expansion_slices(cause, next, &records_text);
        if slices.is_empty() {
            return Ok(false);
        }
        self.cause_tiers.insert(cause.to_string(), next);
        self.expanded_slices.insert(cause.to_string(), slices.clone());
        self.catalog_complete.insert(cause.to_string(), false);
        self.ledger.append(
            "catalog_expanded",
            json!({"researchCause": cause, "tier": next, "slices": slices.len(), "label": tier_label(cause, next)}),
        )?;
        self.save()?;
        Ok(true)
    }

    fn advance_continuous(&mut self) -> Result<bool> {
        if self.next_assignment().is_some() {
            return Ok(true);
        }
        if self.has_open_work(&self.research_cause.clone()) {
            return Ok(false);
        }
        let cause = self.research_cause.clone();
        if self.next_slice_peek(&cause).is_some() {
            self.queue_units(1)?;
            return Ok(self.next_assignment().is_some());
        }
        if !(self.catalog_finished(&cause) || self.tier_exhausted(&cause)) {
            return Ok(false);
        }
        if self.cause_tiers.get(&cause).copied().unwrap_or(1) < max_tier(&cause) {
            if self.expand_cause(&cause)? {
                self.queue_units(1)?;
                return Ok(self.next_assignment().is_some());
            }
            return Ok(false);
        }
        let causes = rollover_order();
        let start = causes.iter().position(|c| c == &cause).unwrap_or(0);
        for step in 1..=causes.len() {
            let next = &causes[(start + step) % causes.len()];
            if next == &cause || !self.cause_has_work(next) {
                continue;
            }
            let previous = self.research_cause.clone();
            self.research_cause = next.clone();
            self.ledger.append(
                "cause_auto_advanced",
                json!({"from": previous, "to": next, "researchCause": next}),
            )?;
            self.save()?;
            if self.next_slice_peek(next).is_none() {
                let _ = self.expand_cause(next);
            }
            self.queue_units(1)?;
            return Ok(self.next_assignment().is_some());
        }
        Ok(false)
    }

    fn queue_units(&mut self, count: usize) -> Result<Vec<Value>> {
        let n = count.clamp(1, 50);
        let mut fresh = Vec::new();
        for _ in 0..n {
            let Some(slice) = self.next_slice(&self.research_cause.clone()) else {
                break;
            };
            let index = next_unit_index(&self.units) + fresh.len();
            let cause = cause_by_id(&self.research_cause);
            let unit = json!({
                "unitId": format!("wu-{index:04}"),
                "experimentId": self.research_cause,
                "experimentName": cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or_default(),
                "unitIndex": index,
                "workload": cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or_default(),
                "dataset": cause.as_ref().map(|c| c.dataset.clone()).unwrap_or_default(),
                "license": cause.as_ref().map(|c| c.license.clone()).unwrap_or_default(),
                "researchCause": self.research_cause,
                "researchLabel": cause.as_ref().map(|c| c.cause.clone()).unwrap_or_default(),
                "studyTitle": cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or_default(),
                "lab": cause.as_ref().map(|c| c.lab.clone()).unwrap_or_default(),
                "status": "queued",
                "seed": 1000 + index as i64 * 17 + cause.as_ref().map(|c| c.seed_offset).unwrap_or(0),
                "slice": slice,
                "inputLabel": slice.get("progress").cloned().unwrap_or(Value::Null),
                "compute": Value::Null,
                "verify": Value::Null,
                "sha256": Value::Null,
            });
            fresh.push(unit);
        }
        for unit in &fresh {
            self.units.push(unit.clone());
            self.ledger.append(
                "unit_queued",
                json!({
                    "unitId": unit.get("unitId"),
                    "experimentId": unit.get("experimentId"),
                    "seed": unit.get("seed"),
                    "researchCause": unit.get("researchCause"),
                    "researchLabel": unit.get("researchLabel"),
                    "studyTitle": unit.get("studyTitle"),
                    "slice": unit.get("slice"),
                }),
            )?;
        }
        self.save()?;
        Ok(fresh)
    }

    fn next_assignment(&self) -> Option<(usize, String)> {
        if let Some(i) = self.units.iter().position(|u| u.get("status").and_then(|v| v.as_str()) == Some("unverified")) {
            return Some((i, "verify".into()));
        }
        if let Some(i) = self.units.iter().position(|u| u.get("status").and_then(|v| v.as_str()) == Some("queued")) {
            return Some((i, "compute".into()));
        }
        None
    }

    fn execute(&mut self, index: usize, role: &str) -> Result<()> {
        let unit = self.units[index].clone();
        let cause = unit.get("researchCause").and_then(|v| v.as_str()).unwrap_or("lung-cancer").to_string();
        let unit_id = unit.get("unitId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let started = now_ms();
        self.units[index]["status"] = json!(if role == "verify" { "verifying" } else { "assigned" });
        let gpu_guard = global_gpu();
        let gpu_available = gpu_guard.as_ref().map(|g| g.available).unwrap_or(false);
        let gpu_name = gpu_guard.as_ref().map(|g| g.adapter_name.clone());
        drop(gpu_guard);
        let use_gpu = role == "compute" && self.preference != "cpu" && gpu_available;
        let lane = if use_gpu { "wgpu" } else { "local-cpu" };
        self.active = Some(json!({
            "unitId": unit_id,
            "role": role,
            "computeLane": lane,
            "gpuName": if use_gpu { gpu_name.clone() } else { None },
            "startedAt": started,
        }));
        self.ledger.append(
            "unit_assigned",
            json!({
                "unitId": unit_id,
                "role": role,
                "clientId": if role == "verify" { "local-verifier" } else { "local-runner" },
                "computeLane": lane,
                "gpuName": if use_gpu { gpu_name.clone() } else { None },
                "researchCause": cause,
                "researchLabel": unit.get("researchLabel"),
            }),
        )?;
        self.save()?;
        let result = (|| -> Result<Value> {
            let job = prepare_job(&cause, &unit, &self.data_dir)?;
            let output_vals = if use_gpu {
                let project_dir = self.project_dir.clone().ok_or_else(|| anyhow!("project dir missing"))?;
                let (source, _) = read_shader(&project_dir, &job.shader_id)?;
                let mut gpu = global_gpu();
                let gpu = gpu.as_mut().ok_or_else(|| anyhow!("GPU missing"))?;
                let bytes = gpu.run(
                    &job.shader_id,
                    &source,
                    &bytes_from_i32(&job.input),
                    job.output_length * 4,
                    [job.workgroup_count, 1, 1],
                    Some(&params_bytes(&job.params)),
                    Some(&job.resident_key),
                )?;
                i32_from_bytes(&bytes)
            } else {
                kernels::run_kernel(&job.shader_id, &job.input, &job.params)?
            };
            if output_vals.len() != job.output_length {
                return Err(anyhow!("kernel output size mismatch"));
            }
            finish_job(&cause, &job.prepared, &output_vals)
        })();
        let elapsed = now_ms().saturating_sub(started);
        match result {
            Ok(output) => {
                let digest = hash_result(&output);
                let claimed = output.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
                if digest != claimed {
                    self.quarantine(index, "hash_or_exit_failure", "result hash mismatch")?;
                    return Ok(());
                }
                let record = json!({
                    "clientId": if role == "verify" { "local-verifier" } else { "local-runner" },
                    "role": role,
                    "elapsedMs": elapsed,
                    "computeLane": lane,
                    "gpuName": if use_gpu { gpu_name } else { None },
                    "sha256": digest,
                    "claimedSha256": claimed,
                    "hashOk": true,
                });
                if role == "compute" {
                    self.units[index]["compute"] = record;
                    self.units[index]["status"] = json!("unverified");
                    self.units[index]["sha256"] = json!(digest);
                    self.ledger.append(
                        "unit_returned",
                        json!({"unitId": unit_id, "role": role, "status": "unverified", "sha256": digest, "elapsedMs": elapsed, "computeLane": lane}),
                    )?;
                } else {
                    self.units[index]["verify"] = record;
                    let compute_hash = self.units[index]["compute"].get("sha256").and_then(|v| v.as_str()).unwrap_or("");
                    if compute_hash != digest {
                        self.quarantine(index, "duplicate_mismatch", "compute/verify SHA-256 mismatch")?;
                        return Ok(());
                    }
                    self.units[index]["status"] = json!("verified");
                    self.units[index]["sha256"] = json!(digest);
                    self.ledger.append(
                        "unit_verified",
                        json!({"unitId": unit_id, "sha256": digest, "computeLane": self.units[index]["compute"].get("computeLane"), "verifyLane": lane, "researchCause": cause}),
                    )?;
                    let compute_ms = self.units[index]["compute"].get("elapsedMs").and_then(|v| v.as_u64()).unwrap_or(0);
                    let pay = credits_for(compute_ms);
                    self.ledger.append(
                        "credit_granted",
                        json!({
                            "unitId": unit_id,
                            "role": "compute",
                            "credits": pay.0,
                            "usd": pay.1,
                            "sha256": digest,
                            "computeLane": self.units[index]["compute"].get("computeLane"),
                            "simulated": true,
                            "realUsd": 0,
                            "phase": 1,
                        }),
                    )?;
                    fs::write(
                        self.data_dir.join("results").join(format!("{unit_id}.json")),
                        serde_json::to_string_pretty(&output)?,
                    )?;
                    self.units[index]["resultSummary"] = output.get("summary").cloned().unwrap_or(Value::Null);
                }
            }
            Err(err) => {
                self.quarantine(index, "execution_error", &err.to_string())?;
            }
        }
        self.active = None;
        self.save()?;
        Ok(())
    }

    fn quarantine(&mut self, index: usize, reason: &str, error: &str) -> Result<()> {
        self.units[index]["status"] = json!("quarantined");
        let unit_id = self.units[index].get("unitId").cloned().unwrap_or(Value::Null);
        self.ledger.append(
            "unit_quarantined",
            json!({"unitId": unit_id, "reason": reason, "error": error}),
        )?;
        self.push_log(&format!("{} quarantined: {error}", unit_id.as_str().unwrap_or("unit")));
        Ok(())
    }

    fn status(&self) -> Value {
        let gpu_guard = global_gpu();
        let adapter = gpu_guard.as_ref().filter(|g| g.available).map(|g| g.adapter_name.clone());
        let wgpu_ready = adapter.is_some();
        drop(gpu_guard);
        let (gpu, gpus) = detect_gpus(adapter.as_deref());
        let cause = cause_by_id(&self.research_cause);
        json!({
            "experiment": {
                "id": "heat-diffusion-sweep",
                "name": "2D Heat Diffusion Parameter Sweep",
            },
            "hardware": self.hardware,
            "gpu": gpu,
            "gpus": gpus,
            "sandbox": {"mode": "native", "label": "Native Rust runner", "docker": false, "dockerGpu": false},
            "limits": {"cpus": rayon::current_num_threads(), "memoryMb": 512, "pidsLimit": 64},
            "paused": self.paused,
            "continuous": self.continuous,
            "queueDrained": false,
            "preset": std::env::var("PBD_PRESET").unwrap_or_else(|_| "demo".into()),
            "computeLane": {
                "preference": self.preference,
                "active": self.active.as_ref().and_then(|a| a.get("computeLane")).cloned().unwrap_or(json!(if wgpu_ready && self.preference != "cpu" { "wgpu" } else { "local-cpu" })),
                "selected": {"preference": self.preference, "lane": if wgpu_ready && self.preference != "cpu" { "wgpu" } else { "local-cpu" }, "gpu": wgpu_ready, "waiting": false, "reason": if wgpu_ready { "Native wgpu Universal Loader" } else { "CPU fallback" }},
                "webgpu": false,
                "wgpu": wgpu_ready,
                "dockerGpu": false,
            },
            "balances": self.balances(),
            "active": self.active.as_ref().map(|active| {
                let unit = self.units.iter().find(|u| u.get("unitId") == active.get("unitId"));
                let started = active.get("startedAt").and_then(|v| v.as_u64()).unwrap_or(0);
                json!({
                    "unitId": active.get("unitId"),
                    "experimentName": unit.and_then(|u| u.get("experimentName")).cloned().unwrap_or(Value::Null),
                    "researchCause": unit.and_then(|u| u.get("researchCause")).cloned().unwrap_or(json!(self.research_cause)),
                    "researchLabel": unit.and_then(|u| u.get("researchLabel")).cloned().unwrap_or(Value::Null),
                    "studyTitle": unit.and_then(|u| u.get("studyTitle")).cloned().unwrap_or(Value::Null),
                    "workload": unit.and_then(|u| u.get("workload")).cloned().unwrap_or(Value::Null),
                    "dataset": unit.and_then(|u| u.get("dataset")).cloned().unwrap_or(Value::Null),
                    "license": unit.and_then(|u| u.get("license")).cloned().unwrap_or(Value::Null),
                    "inputLabel": unit.and_then(|u| u.get("inputLabel")).cloned().unwrap_or(Value::Null),
                    "sliceProgress": unit.and_then(|u| u.get("slice")).and_then(|s| s.get("progress")).cloned().unwrap_or(Value::Null),
                    "resultSummary": unit.and_then(|u| u.get("resultSummary")).cloned().unwrap_or(Value::Null),
                    "role": active.get("role"),
                    "clientId": if active.get("role").and_then(|v| v.as_str()) == Some("verify") { "local-verifier" } else { "local-runner" },
                    "computeLane": active.get("computeLane"),
                    "gpuName": active.get("gpuName"),
                    "pid": std::process::id(),
                    "containerName": Value::Null,
                    "elapsedMs": now_ms().saturating_sub(started),
                    "paused": self.paused,
                    "progress": {"percent": 0, "completedSteps": 0, "totalSteps": 0, "paused": self.paused},
                    "logs": self.logs.iter().rev().take(80).cloned().collect::<Vec<_>>(),
                })
            }),
            "researchCause": self.research_cause,
            "researchCauses": project::causes(),
            "boincWaiting": self.boinc_waiting,
            "boincStatus": if self.boinc_waiting { WAITING } else { "BOINC workloads ready" },
            "boincError": self.boinc_error,
            "defaultShader": project::current_project().map(|p| p.default_shader),
            "shaders": project::shaders(),
            "webgpuLoader": project::current_project().map(|p| p.loader).unwrap_or(json!({"id":"universal-loader","name":"Universal Loader"})),
            "causeCursors": self.cause_cursors,
            "catalogComplete": project::causes().iter().map(|c| (c.id.clone(), json!(self.catalog_finished(&c.id)))).collect::<serde_json::Map<_,_>>(),
            "catalogTier": tier_label(&self.research_cause, self.cause_tiers.get(&self.research_cause).copied().unwrap_or(1)),
            "catalogProgress": if self.catalog_finished(&self.research_cause) {
                format!("Catalog complete: {}/{} slices processed", self.verified_count(&self.research_cause), self.active_slices(&self.research_cause).len())
            } else {
                format!("{} · {} of {} verified", tier_label(&self.research_cause, self.cause_tiers.get(&self.research_cause).copied().unwrap_or(1)), self.verified_count(&self.research_cause), self.active_slices(&self.research_cause).len())
            },
            "catalogs": project::causes().iter().map(|c| {
                let slices = self.active_slices(&c.id);
                json!({
                    "id": c.id,
                    "cause": c.cause,
                    "tier": self.cause_tiers.get(&c.id).copied().unwrap_or(1),
                    "tierLabel": tier_label(&c.id, self.cause_tiers.get(&c.id).copied().unwrap_or(1)),
                    "size": slices.len(),
                    "slices": slices.iter().map(|s| json!({"index": s.get("index"), "id": s.get("id"), "label": s.get("label"), "progress": s.get("progress")})).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
            "units": self.units.iter().map(|unit| {
                let mut decorated = unit.clone();
                if let Some(progress) = unit.get("slice").and_then(|s| s.get("progress")).cloned() {
                    decorated["sliceProgress"] = progress;
                }
                decorated
            }).collect::<Vec<_>>(),
            "ledger": self.ledger.entries.iter().rev().take(100).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>(),
            "ledgerLength": self.ledger.entries.len(),
            "ledgerTip": self.ledger.last_hash(),
            "coordinatorLogs": self.logs.iter().rev().take(40).cloned().collect::<Vec<_>>(),
            "researchLabel": cause.as_ref().map(|c| c.cause.clone()),
        })
    }

    fn balances(&self) -> Value {
        let mut compute_ms = 0u64;
        let mut unique = 0u64;
        for unit in &self.units {
            if unit.get("status").and_then(|v| v.as_str()) == Some("verified") {
                unique += 1;
                compute_ms += unit.get("compute").and_then(|c| c.get("elapsedMs")).and_then(|v| v.as_u64()).unwrap_or(0);
            }
        }
        let pay = credits_for(compute_ms);
        json!({
            "credits": pay.0,
            "usd": pay.1,
            "estimatedPaidTierUsd": pay.1,
            "realUsd": 0,
            "verifiedUniqueSlices": unique,
            "verifiedComputeMs": compute_ms,
            "postedUsdPerHour": POSTED_USD_PER_HOUR,
            "cruncherShare": CRUNCHER_SHARE,
            "simulated": true,
        })
    }
}

fn next_unit_index(units: &[Value]) -> usize {
    units
        .iter()
        .filter_map(|u| u.get("unitId").and_then(|v| v.as_str()))
        .filter_map(|id| id.rsplit('-').next()?.parse::<usize>().ok())
        .max()
        .unwrap_or(0)
        + 1
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn credits_for(elapsed_ms: u64) -> (f64, f64) {
    let hours = elapsed_ms as f64 / 3_600_000.0;
    let researcher = POSTED_USD_PER_HOUR * hours;
    let cruncher = researcher * CRUNCHER_SHARE;
    let credits = cruncher / CREDIT_USD;
    ((credits * 1e6).round() / 1e6, (cruncher * 1e6).round() / 1e6)
}

fn params_bytes(params: &[u32; 8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    for p in params {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}

pub fn stay_on_cause_until_exhausted(
    current: &str,
    catalog_complete: bool,
    tier: u32,
    max: u32,
    has_open_work: bool,
) -> bool {
    if has_open_work {
        return true;
    }
    if !catalog_complete {
        return true;
    }
    tier < max || current.is_empty()
}

#[allow(dead_code)]
fn _slice_at(cause: &str, index: usize) -> Option<Value> {
    slice_at(cause, index)
}

pub fn data_dir_from(path: &Path) -> PathBuf {
    path.to_path_buf()
}
