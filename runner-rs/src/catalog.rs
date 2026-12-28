use crate::paths::offline;
use crate::project;
use serde_json::Value;

fn tier_spec(cause_id: &str, tier: u32) -> Option<Value> {
    let catalog = project::catalog_for(cause_id)?;
    catalog
        .get("tiers")
        .and_then(|t| t.get(tier.to_string()).cloned().or_else(|| t.get(&tier.to_string()).cloned()))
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
    project::catalog_for(cause_id)
        .and_then(|c| c.get("maxTier").and_then(|v| v.as_u64()))
        .unwrap_or(1) as u32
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

pub fn tier_mission(cause_id: &str, tier: u32) -> Value {
    if let Some(spec) = tier_spec(cause_id, tier) {
        if let Some(mission) = spec.get("mission") {
            if mission.get("studyTitle").and_then(|v| v.as_str()).unwrap_or("").len() > 0
                || mission.get("dataset").and_then(|v| v.as_str()).unwrap_or("").len() > 0
            {
                return mission.clone();
            }
        }
        let cause = project::cause_by_id(cause_id);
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
            .or_else(|| cause.as_ref().map(|c| c.study_title().to_string()))
            .unwrap_or_default();
        let dataset = rec
            .as_ref()
            .and_then(|r| r.get("source"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| cause.as_ref().map(|c| c.dataset.clone()))
            .unwrap_or_default();
        let license = rec
            .as_ref()
            .and_then(|r| r.get("license"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| cause.as_ref().map(|c| c.license.clone()))
            .unwrap_or_default();
        return serde_json::json!({
            "studyTitle": if tier <= 1 {
                cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or(study)
            } else {
                study
            },
            "dataset": if tier <= 1 {
                cause.as_ref().map(|c| c.dataset.clone()).unwrap_or(dataset)
            } else {
                dataset
            },
            "license": if tier <= 1 {
                cause.as_ref().map(|c| c.license.clone()).unwrap_or(license)
            } else {
                license
            },
        });
    }
    let cause = project::cause_by_id(cause_id);
    serde_json::json!({
        "studyTitle": cause.as_ref().map(|c| c.study_title().to_string()).unwrap_or_default(),
        "dataset": cause.as_ref().map(|c| c.dataset.clone()).unwrap_or_default(),
        "license": cause.as_ref().map(|c| c.license.clone()).unwrap_or_default(),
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
