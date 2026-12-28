use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cause {
    pub id: String,
    pub cause: String,
    #[serde(default)]
    pub study_title: String,
    #[serde(default, rename = "studyTitle")]
    pub study_title_camel: String,
    #[serde(default)]
    pub dataset: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub lab: String,
    #[serde(default, rename = "seedOffset")]
    pub seed_offset: i64,
    #[serde(default, rename = "shaderId")]
    pub shader_id: String,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Cause {
    pub fn study_title(&self) -> &str {
        if !self.study_title_camel.is_empty() {
            &self.study_title_camel
        } else {
            &self.study_title
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShaderMeta {
    pub id: String,
    pub file: String,
    pub sha256: String,
    #[serde(default, rename = "entryPoint")]
    pub entry_point: String,
    #[serde(default)]
    pub contract: String,
}

#[derive(Debug, Clone, Default)]
pub struct Project {
    pub raw: Value,
    pub causes: Vec<Cause>,
    pub default_cause: String,
    pub aliases: HashMap<String, String>,
    pub rollover_order: Vec<String>,
    pub catalogs: Value,
    pub shaders: Vec<ShaderMeta>,
    pub default_shader: String,
    pub loader: Value,
}

static PROJECT: OnceLock<Mutex<Option<Project>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Project>> {
    PROJECT.get_or_init(|| Mutex::new(None))
}

pub fn load_project(value: Value) -> Result<Project> {
    let causes: Vec<Cause> = serde_json::from_value(
        value
            .get("causes")
            .cloned()
            .ok_or_else(|| anyhow!("BOINC project manifest has no research causes"))?,
    )?;
    if causes.is_empty() {
        return Err(anyhow!("BOINC project manifest has no research causes"));
    }
    let default_cause = value
        .get("defaultCause")
        .and_then(|v| v.as_str())
        .unwrap_or(&causes[0].id)
        .to_string();
    let aliases = value
        .get("aliases")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let rollover_order = value
        .get("rolloverOrder")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_else(|| causes.iter().map(|c| c.id.clone()).collect());
    let shaders = value
        .get("shaders")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let project = Project {
        catalogs: value.get("catalogs").cloned().unwrap_or(Value::Null),
        default_shader: value
            .get("defaultShader")
            .and_then(|v| v.as_str())
            .unwrap_or("heat-diffusion")
            .to_string(),
        loader: value.get("loader").cloned().unwrap_or(Value::Null),
        raw: value,
        causes,
        default_cause,
        aliases,
        rollover_order,
        shaders,
    };
    *slot().lock().unwrap() = Some(project.clone());
    Ok(project)
}

pub fn load_project_file(path: &Path) -> Result<Project> {
    let text = fs::read_to_string(path)?;
    load_project(serde_json::from_str(&text)?)
}

pub fn current_project() -> Option<Project> {
    slot().lock().unwrap().clone()
}

pub fn with_project<R>(f: impl FnOnce(&Project) -> R) -> Option<R> {
    slot().lock().unwrap().as_ref().map(f)
}

pub fn causes() -> Vec<Cause> {
    current_project().map(|p| p.causes).unwrap_or_default()
}

pub fn default_cause_id() -> String {
    current_project()
        .map(|p| p.default_cause)
        .unwrap_or_default()
}

pub fn aliases() -> HashMap<String, String> {
    current_project().map(|p| p.aliases).unwrap_or_default()
}

pub fn rollover_order() -> Vec<String> {
    current_project()
        .map(|p| p.rollover_order)
        .unwrap_or_default()
}

pub fn cause_by_id(id: &str) -> Option<Cause> {
    let list = causes();
    list.iter()
        .find(|c| c.id == id)
        .cloned()
        .or_else(|| list.first().cloned())
}

pub fn catalog_for(cause_id: &str) -> Option<Value> {
    current_project().and_then(|p| p.catalogs.get(cause_id).cloned())
}

pub fn shaders() -> Vec<ShaderMeta> {
    current_project().map(|p| p.shaders).unwrap_or_default()
}

pub fn shader_by_id(id: &str) -> Option<ShaderMeta> {
    shaders().into_iter().find(|s| s.id == id)
}

pub fn normalize_cause(id: &str) -> String {
    let raw = id.trim().to_lowercase().replace('_', "-");
    let aliases = aliases();
    if let Some(mapped) = aliases.get(&raw) {
        return mapped.clone();
    }
    let compact = raw.replace(['\'', '’'], "");
    if let Some(mapped) = aliases.get(&compact) {
        return mapped.clone();
    }
    if causes().iter().any(|c| c.id == raw) {
        return raw;
    }
    default_cause_id()
}
