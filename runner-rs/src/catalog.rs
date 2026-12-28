use crate::paths::offline;
use crate::project;
use serde_json::Value;

fn tier_spec(cause_id: &str, tier: u32) -> Option<Value> {
    project::with_project(|project| {
        project
            .catalogs
            .get(cause_id)
            .and_then(|catalog| catalog.get("tiers"))
            .and_then(|tiers| {
                tiers
                    .get(tier.to_string())
                    .cloned()
                    .or_else(|| tiers.get(&tier.to_string()).cloned())
            })
    })
    .flatten()
}

fn packed_mission(cause_id: &str, tier: u32) -> Option<Value> {
    project::with_project(|project| {
        project
            .catalogs
            .get(cause_id)
            .and_then(|catalog| catalog.get("tiers"))
            .and_then(|tiers| tiers.get(tier.to_string()).or_else(|| tiers.get(&tier.to_string())))
            .and_then(|spec| spec.get("mission").cloned())
            .filter(|mission| {
                mission.get("studyTitle").and_then(|v| v.as_str()).unwrap_or("").len() > 0
                    || mission.get("dataset").and_then(|v| v.as_str()).unwrap_or("").len() > 0
            })
    })
    .flatten()
}

fn cause_defaults(cause_id: &str) -> (String, String, String) {
    project::with_project(|project| {
        project
            .causes
            .iter()
            .find(|cause| cause.id == cause_id)
            .or_else(|| project.causes.first())
            .map(|cause| {
                (
                    cause.dataset.clone(),
                    cause.license.clone(),
                    cause.study_title().to_string(),
                )
            })
            .unwrap_or_default()
    })
    .unwrap_or_default()
}

pub fn slices_for(cause_id: &str) -> Vec<Value> {
    let Some(spec) = tier_spec(cause_id, 1) else {
        return Vec::new();
    };
    let key = if offline() { "offlineSlices" } else { "slices" };
    spec.get(key)
        .or_else(|| spec.get("slices"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}

pub fn catalog_size(cause_id: &str) -> usize {
    slices_for(cause_id).len()
}

pub fn slice_at(cause_id: &str, index: usize) -> Option<Value> {
    slices_for(cause_id).get(index).cloned()
}

pub fn tier_label(cause_id: &str, tier: u32) -> String {
    tier_spec(cause_id, tier)
        .and_then(|s| s.get("label").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| format!("Tier {tier}"))
}

pub fn max_tier(cause_id: &str) -> u32 {
    project::with_project(|project| {
        project
            .catalogs
            .get(cause_id)
            .and_then(|catalog| catalog.get("maxTier"))
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as u32
    })
    .unwrap_or(1)
}

pub fn records_spec(cause_id: &str, tier: u32) -> Option<Value> {
    tier_spec(cause_id, tier).and_then(|s| s.get("records").cloned())
}

fn first_record(records: &Value) -> Option<Value> {
    if let Some(arr) = records.as_array() {
        arr.first().cloned()
    } else if records.is_object() {
        Some(records.clone())
    } else {
        None
    }
}

fn dataset_id_label(dataset_id: &str) -> Option<String> {
    if dataset_id.is_empty() {
        return None;
    }
    if dataset_id == "chbmit" {
        return Some("PhysioNet CHB-MIT".into());
    }
    if dataset_id == "siena" {
        return Some("PhysioNet Siena Scalp EEG".into());
    }
    if dataset_id.starts_with("ds") {
        return Some(format!("OpenNeuro {dataset_id}"));
    }
    if dataset_id.starts_with("nm") {
        return Some(format!("NEMAR {dataset_id}"));
    }
    None
}

pub fn record_tier(unit: &Value) -> u32 {
    if let Some(tier) = unit
        .get("slice")
        .and_then(|slice| slice.get("tier"))
        .and_then(|v| v.as_u64())
        .or_else(|| unit.get("tier").and_then(|v| v.as_u64()))
    {
        return tier as u32;
    }
    let unit_id = unit
        .get("unitId")
        .or_else(|| unit.get("work_unit_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if let Some((_, rest)) = unit_id.rsplit_once("-t") {
        if let Some(tier) = rest.split('-').next().and_then(|part| part.parse().ok()) {
            return tier;
        }
    }
    1
}

fn nonempty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

pub fn unit_labels(cause_id: &str, unit: &Value) -> Value {
    let slice = unit.get("slice");
    let tier = record_tier(unit);
    let mission = packed_mission(cause_id, tier).unwrap_or_else(|| tier_mission(cause_id, tier));
    let (cause_dataset, cause_license, cause_title) = cause_defaults(cause_id);
    let dataset = slice
        .and_then(|value| nonempty_str(value.get("source")))
        .or_else(|| nonempty_str(mission.get("dataset")))
        .or_else(|| {
            slice
                .and_then(|value| value.get("datasetId"))
                .and_then(|v| v.as_str())
                .and_then(dataset_id_label)
        })
        .or_else(|| nonempty_str(unit.get("dataset")))
        .unwrap_or(cause_dataset);
    let license = slice
        .and_then(|value| nonempty_str(value.get("license")))
        .or_else(|| nonempty_str(mission.get("license")))
        .or_else(|| nonempty_str(unit.get("license")))
        .unwrap_or(cause_license);
    let study_title = nonempty_str(mission.get("studyTitle"))
        .or_else(|| nonempty_str(unit.get("studyTitle")))
        .unwrap_or(cause_title);
    serde_json::json!({
        "dataset": dataset,
        "license": license,
        "studyTitle": study_title,
        "tier": tier,
    })
}

pub fn tier_mission(cause_id: &str, tier: u32) -> Value {
    if let Some(mission) = packed_mission(cause_id, tier) {
        return mission;
    }
    let (cause_dataset, cause_license, cause_title) = cause_defaults(cause_id);
    if let Some(spec) = tier_spec(cause_id, tier) {
        if let Some(mission) = spec.get("mission") {
            if mission.get("studyTitle").and_then(|v| v.as_str()).unwrap_or("").len() > 0
                || mission.get("dataset").and_then(|v| v.as_str()).unwrap_or("").len() > 0
            {
                return mission.clone();
            }
        }
        let rec = spec.get("records").and_then(first_record);
        let study = spec
            .get("label")
            .and_then(|v| v.as_str())
            .map(|label| {
                label
                    .split_once('·')
                    .map(|(_, rest)| rest.trim().to_string())
                    .unwrap_or_else(|| label.to_string())
            })
            .unwrap_or_else(|| cause_title.clone());
        let dataset = rec
            .as_ref()
            .and_then(|r| r.get("source"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| cause_dataset.clone());
        let license = rec
            .as_ref()
            .and_then(|r| r.get("license"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| cause_license.clone());
        return serde_json::json!({
            "studyTitle": if tier <= 1 { cause_title } else { study },
            "dataset": if tier <= 1 { cause_dataset } else { dataset },
            "license": if tier <= 1 { cause_license } else { license },
        });
    }
    serde_json::json!({
        "studyTitle": cause_title,
        "dataset": cause_dataset,
        "license": cause_license,
    })
}

pub fn expansion_slices(cause_id: &str, tier: u32, records_text: &str) -> Vec<Value> {
    if tier <= 1 {
        return slices_for(cause_id);
    }
    let Some(spec) = tier_spec(cause_id, tier) else {
        return Vec::new();
    };
    if let Some(records) = spec.get("records") {
        let rec = if records.is_array() {
            records.get(0).cloned().unwrap_or(Value::Null)
        } else {
            records.clone()
        };
        let kind = rec.get("kind").and_then(|v| v.as_str()).unwrap_or("physionet-records");
        if kind == "physionet-records" && !records_text.is_empty() {
            let suffix = rec
                .get("filterSuffix")
                .and_then(|v| v.as_str())
                .unwrap_or(".edf");
            let files: Vec<&str> = records_text
                .lines()
                .map(|l| l.trim())
                .filter(|l| l.ends_with(suffix))
                .collect();
            if !files.is_empty() {
                return files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let label = file.split('/').next_back().unwrap_or(file);
                        serde_json::json!({
                            "index": index,
                            "total": files.len(),
                            "id": file,
                            "label": label,
                            "progress": format!("Slice {} of {} · {}", index + 1, files.len(), label),
                            "file": file,
                            "caseId": file.split('/').next().unwrap_or(""),
                            "tier": tier,
                            "datasetId": rec.get("datasetId").and_then(|v| v.as_str()).unwrap_or("chbmit"),
                            "license": rec.get("license").cloned().unwrap_or(Value::Null),
                            "source": rec.get("source").cloned().unwrap_or(Value::Null),
                            "url": rec.get("baseUrl").and_then(|v| v.as_str()).map(|base| {
                                format!("{}/{}", base.trim_end_matches('/'), file)
                            }),
                        })
                    })
                    .collect();
            }
        }
    }
    let key = if offline() { "offlineSlices" } else { "slices" };
    spec.get(key)
        .or_else(|| spec.get("slices"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
}
