use crate::canonical::{finalize, sha256_hex};
use crate::datasets::{get_dataset, gunzip_file};
use crate::kernels;
use crate::line_length::{self, pack_eeg, parse_summary, read_edf_file, select_channels, window_plan};
use crate::paths::{fixture_path, offline};
use crate::progress;
use crate::resident::lung_resident_key;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Clone)]
pub struct PreparedJob {
    pub shader_id: String,
    pub input: Vec<i32>,
    pub params: [u32; 8],
    pub output_length: usize,
    pub workgroup_count: u32,
    pub resident_key: String,
    pub prepared: Value,
}

pub fn prepare_job(cause: &str, unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    progress::begin_prepare("Preparing the research data");
    match cause {
        "lung-cancer" => prepare_lung(unit, data_dir),
        "parkinsons" => prepare_parkinsons(unit, data_dir),
        "alzheimers" => prepare_alzheimers(unit, data_dir),
        "epilepsy" => prepare_epilepsy(unit, data_dir),
        "climate-oceans" => prepare_climate(unit, data_dir),
        "antimicrobial-resistance" => prepare_amr(unit, data_dir),
        "clean-energy" => prepare_clean(unit, data_dir),
        other => Err(anyhow!("no workload for {other}")),
    }
}

pub fn finish_job(cause: &str, prepared: &Value, output: &[i32]) -> Result<Value> {
    match cause {
        "lung-cancer" => finish_lung(prepared, output),
        "parkinsons" => finish_parkinsons(prepared, output),
        "alzheimers" => finish_alzheimers(prepared, output),
        "epilepsy" => finish_epilepsy(prepared, output),
        "climate-oceans" => finish_climate(prepared, output),
        "antimicrobial-resistance" => finish_amr(prepared, output),
        "clean-energy" => finish_clean(prepared, output),
        other => Err(anyhow!("no finisher for {other}")),
    }
}

pub fn run_cpu_job(cause: &str, unit: &Value, data_dir: &Path) -> Result<Value> {
    if crate::vina::is_vina_cause(cause) {
        return crate::vina::run_vina_job(unit, data_dir);
    }
    let job = prepare_job(cause, unit, data_dir)?;
    let output = kernels::run_kernel(&job.shader_id, &job.input, &job.params)?;
    finish_job(cause, &job.prepared, &output)
}

fn milli(value: f64, scale: f64) -> Value {
    json!((value * scale).round() as i64)
}

fn elem_code(elem: &str) -> i32 {
    match elem {
        "N" => 7,
        "O" => 8,
        "C" => 6,
        _ => 1,
    }
}

fn parse_pdb_residue(text: &str, ligand_residue: Option<&str>) -> (Vec<(String, f64, f64, f64)>, Vec<(String, f64, f64, f64)>) {
    let mut protein = Vec::new();
    let mut ligand = Vec::new();
    let mut fallback: Vec<(String, String, f64, f64, f64)> = Vec::new();
    let skip = ["HOH", "WAT", "SO4", "PO4", "GOL", "EDO", "NA", "CL", "MG", "ZN", "CA", "K"];
    let wanted = ligand_residue.unwrap_or("").trim();
    for line in text.lines() {
        if line.starts_with("ATOM") && line.len() >= 54 {
            let alt = line.chars().nth(16).unwrap_or(' ');
            if alt != ' ' && alt != 'A' {
                continue;
            }
            let elem = line
                .get(76..78)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(line.get(12..14).unwrap_or("").trim())
                .to_ascii_uppercase();
            if elem == "H" {
                continue;
            }
            protein.push((
                elem,
                line[30..38].trim().parse().unwrap_or(0.0),
                line[38..46].trim().parse().unwrap_or(0.0),
                line[46..54].trim().parse().unwrap_or(0.0),
            ));
        } else if line.starts_with("HETATM") && line.len() >= 54 {
            let res = line.get(17..20).unwrap_or("").trim().to_string();
            let elem = line
                .get(76..78)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(line.get(12..14).unwrap_or("").trim())
                .to_ascii_uppercase();
            if elem == "H" {
                continue;
            }
            let atom = (
                elem,
                line[30..38].trim().parse().unwrap_or(0.0),
                line[38..46].trim().parse().unwrap_or(0.0),
                line[46..54].trim().parse().unwrap_or(0.0),
            );
            if (!wanted.is_empty() && res == wanted) || (wanted.is_empty() && res == "AQ4") {
                ligand.push(atom);
            } else if !skip.contains(&res.as_str()) {
                fallback.push((res, atom.0, atom.1, atom.2, atom.3));
            }
        }
    }
    if ligand.is_empty() && !fallback.is_empty() {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for item in &fallback {
            *counts.entry(item.0.clone()).or_insert(0) += 1;
        }
        if let Some((best, _)) = counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))) {
            for item in fallback {
                if item.0 == best {
                    ligand.push((item.1, item.2, item.3, item.4));
                }
            }
        }
    }
    (protein, ligand)
}

fn parse_sdf(text: &str) -> Vec<(String, f64, f64, f64)> {
    let lines: Vec<&str> = text.lines().collect();
    let n_atoms = lines.get(3).and_then(|l| l.get(0..3)).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let mut atoms = Vec::new();
    for i in 0..n_atoms {
        let Some(line) = lines.get(4 + i) else { break };
        if line.len() < 34 {
            continue;
        }
        let elem = line[31..34].trim().to_ascii_uppercase();
        if elem == "H" {
            continue;
        }
        atoms.push((
            elem,
            line[0..10].trim().parse().unwrap_or(0.0),
            line[10..20].trim().parse().unwrap_or(0.0),
            line[20..30].trim().parse().unwrap_or(0.0),
        ));
    }
    atoms
}

fn centroid(atoms: &[(String, f64, f64, f64)]) -> (f64, f64, f64) {
    let n = atoms.len().max(1) as f64;
    (
        atoms.iter().map(|a| a.1).sum::<f64>() / n,
        atoms.iter().map(|a| a.2).sum::<f64>() / n,
        atoms.iter().map(|a| a.3).sum::<f64>() / n,
    )
}

fn dist(a: &(String, f64, f64, f64), b: &(String, f64, f64, f64)) -> f64 {
    let dx = a.1 - b.1;
    let dy = a.2 - b.2;
    let dz = a.3 - b.3;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn write_atom(buf: &mut [i32], offset: usize, atom: &(String, f64, f64, f64)) {
    buf[offset] = (atom.1 * 1000.0).round() as i32;
    buf[offset + 1] = (atom.2 * 1000.0).round() as i32;
    buf[offset + 2] = (atom.3 * 1000.0).round() as i32;
    buf[offset + 3] = elem_code(&atom.0);
}

fn prepare_lung(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let off = offline();
    let slice = unit.get("slice").cloned().unwrap_or(Value::Null);
    let pdb_id = slice.get("pdbId").and_then(|v| v.as_str()).unwrap_or("1M17");
    let target = slice.get("targetChemblId").and_then(|v| v.as_str()).unwrap_or("CHEMBL203");
    let ligand_residue = slice.get("ligandResidue").and_then(|v| v.as_str());
    let pdb_url = format!("https://files.rcsb.org/download/{pdb_id}.pdb");
    let pdb_file = format!("{pdb_id}.pdb");
    let pdb = get_dataset(
        data_dir,
        "lung-cancer",
        &pdb_file,
        Some(&pdb_url),
        if pdb_id == "1M17" {
            Some("5b020cd186307d657de80611793554b074f6936a3443d33f81d9b1a58004962e")
        } else {
            None
        },
        off,
        fixture_path("lung-cancer", &pdb_file)
            .or_else(|| fixture_path("lung-cancer", "1M17.pdb"))
            .as_deref(),
    )?;
    let activity_start = slice.get("activityStart").and_then(|v| v.as_u64());
    let activity_count = slice.get("activityCount").and_then(|v| v.as_u64()).unwrap_or(32);
    let page_limit = if activity_start.is_some() {
        activity_count.max(1)
    } else if slice.get("tier").and_then(|v| v.as_u64()).unwrap_or(1) >= 3 {
        1000
    } else {
        100
    };
    let chembl_offset = activity_start.unwrap_or(0);
    let chembl_url = format!(
        "https://www.ebi.ac.uk/chembl/api/data/activity.json?target_chembl_id={target}&standard_type=IC50&limit={page_limit}&offset={chembl_offset}"
    );
    let chembl_file = if target == "CHEMBL203" && page_limit == 100 {
        "chembl-egfr-ic50.json".to_string()
    } else {
        format!("chembl-{target}-ic50.json")
    };
    let chembl = get_dataset(
        data_dir,
        "lung-cancer",
        &chembl_file,
        Some(&chembl_url),
        None,
        off,
        fixture_path("lung-cancer", "chembl-egfr-ic50.json").as_deref(),
    )?;
    let parsed = parse_pdb_residue(&fs::read_to_string(&pdb.path)?, ligand_residue);
    let crystal_c = centroid(&parsed.1);
    let pocket: Vec<_> = parsed
        .0
        .iter()
        .filter(|atom| parsed.1.iter().any(|lig| dist(atom, lig) <= 12.0))
        .cloned()
        .collect();
    let mut activities = serde_json::from_str::<Value>(&fs::read_to_string(&chembl.path)?)?
        .get("activities")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let slice_preview = unit.get("slice").cloned().unwrap_or(Value::Null);
    let needed = slice_preview
        .get("ligandStart")
        .and_then(|v| v.as_u64())
        .or_else(|| slice_preview.get("ligandIndex").and_then(|v| v.as_u64()))
        .unwrap_or(0)
        + slice_preview.get("ligandCount").and_then(|v| v.as_u64()).unwrap_or(1);
    if !off && activity_start.is_none() {
        let mut offset = page_limit as u64;
        let max_offset = if page_limit == 1000 { 40000 } else { 2000 };
        while offset < max_offset && (page_limit == 1000 || (activities.len() as u64) < needed.saturating_mul(4)) {
            let page = get_dataset(
                data_dir,
                "lung-cancer",
                &format!("chembl-{target}-ic50-{offset}.json"),
                Some(&format!(
                    "https://www.ebi.ac.uk/chembl/api/data/activity.json?target_chembl_id={target}&standard_type=IC50&limit={page_limit}&offset={offset}"
                )),
                None,
                false,
                None,
            )?;
            let more = serde_json::from_str::<Value>(&fs::read_to_string(&page.path)?)?
                .get("activities")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if more.is_empty() {
                break;
            }
            activities.extend(more);
            offset += page_limit as u64;
        }
    }
    let mut ligands_meta = Vec::new();
    let mut seen = HashSet::new();
    for row in activities {
        if row.get("standard_relation").and_then(|v| v.as_str()).map(|s| s != "=").unwrap_or(false) {
            continue;
        }
        if row.get("pchembl_value").map(|v| v.is_null()).unwrap_or(true) {
            continue;
        }
        if row.get("data_validity_comment").map(|v| !v.is_null()).unwrap_or(false) {
            continue;
        }
        let smiles = row.get("canonical_smiles").and_then(|v| v.as_str()).unwrap_or("");
        if smiles.is_empty() || smiles.contains('.') {
            continue;
        }
        let id = row.get("molecule_chembl_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !seen.insert(id) {
            continue;
        }
        ligands_meta.push(row);
    }
    ligands_meta.sort_by(|a, b| {
        a.get("molecule_chembl_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .cmp(b.get("molecule_chembl_id").and_then(|v| v.as_str()).unwrap_or(""))
    });
    let slice = unit.get("slice").cloned().unwrap_or(Value::Null);
    let activity_slice = slice.get("activityStart").is_some();
    let start = if activity_slice {
        0
    } else {
        slice
            .get("ligandStart")
            .and_then(|v| v.as_u64())
            .or_else(|| slice.get("ligandIndex").and_then(|v| v.as_u64()))
            .unwrap_or_else(|| unit.get("unitIndex").and_then(|v| v.as_u64()).unwrap_or(1).saturating_sub(1)) as usize
    };
    let count = if activity_slice {
        ligands_meta.len()
    } else {
        slice.get("ligandCount").and_then(|v| v.as_u64()).unwrap_or(1) as usize
    };
    if ligands_meta.is_empty() {
        return Err(anyhow!("lung-cancer catalog slice has no usable ChEMBL ligands"));
    }
    if start >= ligands_meta.len() {
        return Err(anyhow!("lung-cancer catalog slice {start} is past the available ligands"));
    }
    let mut batch = Vec::new();
    for index in start..ligands_meta.len().min(start + count) {
        let chosen = ligands_meta[index].clone();
        let sdf = load_ligand_sdf(&chosen, data_dir, off)?;
        let lig_atoms = parse_sdf(&fs::read_to_string(&sdf.path)?);
        let lig_c = centroid(&lig_atoms);
        let base: Vec<_> = lig_atoms
            .iter()
            .map(|a| {
                (
                    a.0.clone(),
                    a.1 + crystal_c.0 - lig_c.0,
                    a.2 + crystal_c.1 - lig_c.1,
                    a.3 + crystal_c.2 - lig_c.2,
                )
            })
            .collect();
        batch.push(json!({
            "chosen": chosen,
            "sdfSha": sdf.sha256,
            "sdfUrl": sdf.url,
            "sdfPath": sdf.path,
            "ligAtoms": lig_atoms.len(),
            "base": base.iter().map(|a| json!({"elem": a.0, "x": a.1, "y": a.2, "z": a.3})).collect::<Vec<_>>(),
        }));
    }
    let table_offset = pocket.len() * 4;
    let atom_base = table_offset + batch.len() * 2;
    let atom_words: usize = batch
        .iter()
        .map(|lig| lig["base"].as_array().map(|a| a.len()).unwrap_or(0) * 4)
        .sum();
    let mut input = vec![0i32; atom_base + atom_words];
    for (i, atom) in pocket.iter().enumerate() {
        write_atom(&mut input, i * 4, atom);
    }
    let mut cursor = atom_base;
    for (i, ligand) in batch.iter().enumerate() {
        let atoms = ligand["base"].as_array().cloned().unwrap_or_default();
        input[table_offset + i * 2] = cursor as i32;
        input[table_offset + i * 2 + 1] = atoms.len() as i32;
        for (atom_index, atom) in atoms.iter().enumerate() {
            let packed = (
                atom["elem"].as_str().unwrap_or("C").to_string(),
                atom["x"].as_f64().unwrap_or(0.0),
                atom["y"].as_f64().unwrap_or(0.0),
                atom["z"].as_f64().unwrap_or(0.0),
            );
            write_atom(&mut input, cursor + atom_index * 4, &packed);
        }
        cursor += atoms.len() * 4;
    }
    let resident_key = lung_resident_key(&input);
    Ok(PreparedJob {
        shader_id: "lung-cancer-docking".into(),
        output_length: batch.len() * 27,
        params: [pocket.len() as u32, batch.len() as u32, 27, table_offset as u32, 0, 0, 0, 0],
        workgroup_count: ((batch.len() * 27 + 63) / 64).max(1) as u32,
        resident_key,
        prepared: json!({
            "pocketAtoms": pocket.len(),
            "pdbSha": pdb.sha256,
            "pdbUrl": pdb.url,
            "chemblSha": chembl.sha256,
            "chemblUrl": chembl.url,
            "ligands": batch,
            "slice": unit.get("slice").cloned().unwrap_or(Value::Null),
        }),
        input,
    })
}

#[derive(Debug, Clone)]
pub struct LigandFetchPlan {
    pub file_name: String,
    pub url: String,
    pub offline: bool,
}

pub fn ligand_fetch_plan(chosen: &Value, offline: bool) -> LigandFetchPlan {
    const ERLOTINIB_URL: &str =
        "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/cid/176870/SDF?record_type=3d";
    let smiles = chosen.get("canonical_smiles").and_then(|v| v.as_str()).unwrap_or("");
    if offline || smiles.is_empty() {
        return LigandFetchPlan {
            file_name: "erlotinib.sdf".into(),
            url: ERLOTINIB_URL.into(),
            offline: true,
        };
    }
    LigandFetchPlan {
        file_name: format!(
            "{}.sdf",
            chosen
                .get("molecule_chembl_id")
                .and_then(|v| v.as_str())
                .unwrap_or("ligand")
        ),
        url: format!(
            "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/smiles/SDF?record_type=3d&smiles={}",
            encode_smiles(smiles)
        ),
        offline: false,
    }
}

fn encode_smiles(smiles: &str) -> String {
    let mut out = String::new();
    for b in smiles.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn load_ligand_sdf(chosen: &Value, data_dir: &Path, offline: bool) -> Result<crate::datasets::DatasetFile> {
    let plan = ligand_fetch_plan(chosen, offline);
    if plan.offline {
        return get_dataset(
            data_dir,
            "lung-cancer",
            &plan.file_name,
            Some(&plan.url),
            None,
            true,
            fixture_path("lung-cancer", "erlotinib.sdf").as_deref(),
        );
    }
    match get_dataset(
        data_dir,
        "lung-cancer",
        &plan.file_name,
        Some(&plan.url),
        None,
        false,
        None,
    ) {
        Ok(sdf) => Ok(sdf),
        Err(_) => get_dataset(
            data_dir,
            "lung-cancer",
            "erlotinib.sdf",
            Some("https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/cid/176870/SDF?record_type=3d"),
            None,
            false,
            fixture_path("lung-cancer", "erlotinib.sdf").as_deref(),
        ),
    }
}

fn finish_lung(prepared: &Value, scores: &[i32]) -> Result<Value> {
    let ligands = prepared["ligands"].as_array().cloned().unwrap_or_default();
    let mut rows = Vec::new();
    for (index, ligand) in ligands.iter().enumerate() {
        let offset = index * 27;
        let mut best = scores.get(offset).copied().unwrap_or(0);
        let mut pose = [-1, -1, -1];
        for i in 0..27 {
            if scores.get(offset + i).copied().unwrap_or(i32::MAX) < best {
                best = scores[offset + i];
                pose = [(i / 9) as i32 - 1, ((i / 3) % 3) as i32 - 1, (i % 3) as i32 - 1];
            }
        }
        let chosen = &ligand["chosen"];
        let pchembl = chosen.get("pchembl_value").and_then(|v| v.as_f64()).unwrap_or(0.0);
        rows.push(json!({
            "chemblId": chosen.get("molecule_chembl_id"),
            "inputSha256": ligand.get("sdfSha"),
            "heavyAtoms": ligand.get("ligAtoms"),
            "bestScoreMilli": best,
            "crystalPoseScoreMilli": best,
            "pose": { "translation": pose },
            "pchemblMeasured": milli(pchembl, 1000.0),
            "measuredClass": if pchembl >= 7.0 { "active" } else if pchembl <= 5.0 { "inactive" } else { "intermediate" },
        }));
    }
    let mut inputs = vec![
        json!({"file":"1M17.pdb","url": prepared.get("pdbUrl"), "sha256": prepared.get("pdbSha"), "license":"CC0 1.0"}),
        json!({"file":"chembl-egfr-ic50.json","url": prepared.get("chemblUrl"), "sha256": prepared.get("chemblSha"), "license":"CC BY-SA 3.0"}),
    ];
    let mut seen = HashSet::new();
    for ligand in &ligands {
        let name = ligand["sdfPath"].as_str().and_then(|p| Path::new(p).file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "erlotinib.sdf".into());
        if seen.insert(name.clone()) {
            inputs.push(json!({"file": name, "url": ligand.get("sdfUrl"), "sha256": ligand.get("sdfSha"), "license":"NCBI/PubChem public data"}));
        }
    }
    let best = rows.first().and_then(|r| r.get("bestScoreMilli")).and_then(|v| v.as_i64()).unwrap_or(0);
    let slice = prepared.get("slice").cloned().unwrap_or(Value::Null);
    Ok(finalize(json!({
        "workload": "egfr-rigid-docking-v1",
        "researchCause": "lung-cancer",
        "scoring": "AutoDock4-like vdW + hbond + desolvation, rigid, weights x1000 integer",
        "target": {
            "pdb": "1M17",
            "ligand": "AQ4",
            "pocketAtoms": prepared.get("pocketAtoms"),
            "receptorSha256": prepared.get("pdbSha"),
        },
        "datasetVersions": { "chembl": "ChEMBL_37" },
        "inputs": inputs,
        "ligands": rows,
        "summary": format!("{} ligands · {:.2} AutoDock4-like score", rows.len(), best as f64 / 1000.0),
        "slice": slice.get("progress").cloned().unwrap_or(Value::Null),
        "inputLabel": format!("{}PDB 1M17 + {} ligands", slice.get("progress").and_then(|v| v.as_str()).map(|s| format!("{s} · ")).unwrap_or_default(), rows.len()),
    })))
}

pub fn is_chbmit_slice(slice: &Value) -> bool {
    let dataset_id = slice
        .get("datasetId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let source = slice.get("source").and_then(|v| v.as_str()).unwrap_or("");
    let file = slice
        .get("file")
        .or_else(|| slice.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    dataset_id == "chbmit"
        || source.to_ascii_uppercase().contains("CHB-MIT")
        || file.to_ascii_lowercase().starts_with("chb") && file.contains('/')
}

pub fn epilepsy_cache_name(slice: &Value, rel: &str) -> String {
    let dataset_id = slice
        .get("datasetId")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(if is_chbmit_slice(slice) { "chbmit" } else { "epilepsy" });
    format!("{dataset_id}__{}", rel.replace(['/', '\\'], "__"))
}

pub fn epilepsy_edf_url(slice: &Value) -> Result<String> {
    if let Some(url) = slice.get("url").and_then(|v| v.as_str()) {
        if !url.trim().is_empty() {
            return Ok(url.to_string());
        }
    }
    let rel = slice
        .get("file")
        .or_else(|| slice.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("chb01/chb01_03.edf");
    let file = rel.rsplit('/').next().unwrap_or(rel);
    let case_id = slice
        .get("caseId")
        .and_then(|v| v.as_str())
        .unwrap_or(rel.split('/').next().unwrap_or("chb01"));
    let dataset_id = slice
        .get("datasetId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let source = slice.get("source").and_then(|v| v.as_str()).unwrap_or("");
    if dataset_id == "siena" || rel.starts_with("PN") || source.to_ascii_lowercase().contains("siena") {
        let path = rel.strip_prefix("siena/").unwrap_or(rel);
        return Ok(format!(
            "https://physionet.org/files/siena-scalp-eeg/1.0.0/{path}"
        ));
    }
    if rel.starts_with("ds") || dataset_id.starts_with("ds") {
        let key = if rel.starts_with("ds") {
            rel.to_string()
        } else {
            format!("{dataset_id}/{rel}")
        };
        return Ok(format!("https://s3.amazonaws.com/openneuro.org/{key}"));
    }
    if dataset_id.starts_with("nm") || rel.starts_with("nm") {
        anyhow::bail!("NEMAR slice is missing a download URL for {rel}");
    }
    if is_chbmit_slice(slice) || rel.starts_with("chb") || dataset_id.is_empty() {
        return Ok(format!(
            "https://physionet.org/files/chbmit/1.0.0/{case_id}/{file}"
        ));
    }
    anyhow::bail!("epilepsy slice is missing a download URL for dataset {dataset_id} file {rel}")
}

fn prepare_epilepsy(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let slice = unit.get("slice").cloned().unwrap_or(json!({
        "file": "chb01/chb01_03.edf",
        "caseId": "chb01",
        "datasetId": "chbmit",
        "progress": "Slice 1 · chb01_03.edf"
    }));
    let rel = slice.get("file").or_else(|| slice.get("id")).and_then(|v| v.as_str()).unwrap_or("chb01/chb01_03.edf");
    let case_id = slice.get("caseId").and_then(|v| v.as_str()).unwrap_or(rel.split('/').next().unwrap_or("chb01"));
    let file = rel.split('/').next_back().unwrap_or(rel);
    let off = offline();
    let chbmit = is_chbmit_slice(&slice);
    let summary = if chbmit {
        get_dataset(
            data_dir,
            "epilepsy",
            &format!("chbmit__{case_id}-summary.txt"),
            Some(&format!("https://physionet.org/files/chbmit/1.0.0/{case_id}/{case_id}-summary.txt")),
            None,
            off,
            fixture_path("epilepsy", &format!("{case_id}-summary.txt"))
                .or_else(|| fixture_path("epilepsy", "chb01-summary.txt"))
                .as_deref(),
        )
        .ok()
    } else {
        None
    };
    let seizures = summary
        .as_ref()
        .and_then(|s| fs::read_to_string(&s.path).ok())
        .map(|text| parse_summary(&text, &file.replace(".edf", "")))
        .unwrap_or_default();
    let edf_url = epilepsy_edf_url(&slice)?;
    let cache_name = if chbmit {
        format!("chbmit__{}", rel.replace('/', "__"))
    } else {
        epilepsy_cache_name(&slice, rel)
    };
    let edf = get_dataset(
        data_dir,
        "epilepsy",
        &cache_name,
        Some(&edf_url),
        if file == "chb01_03.edf" && chbmit {
            Some("4c4a95a9b4331aeaadadd538763eb2e735950d9aa615b85ee6246c784be8ae90")
        } else {
            None
        },
        off,
        fixture_path("epilepsy", file)
            .or_else(|| fixture_path("epilepsy", "chb01_03.edf"))
            .as_deref(),
    )?;
    let parsed = read_edf_file(&edf.path, Some(1800.0))?;
    let used = select_channels(&parsed);
    if used.is_empty() {
        anyhow::bail!("no EEG channels found in {}", file);
    }
    let sweep = slice.get("sweepConfig");
    let plan = window_plan(&parsed, &used, sweep);
    let packed = pack_eeg(&used);
    let channels_used = used.len();
    // Keep only channel metadata in the prepared JSON. Serializing every raw
    // sample as a serde_json::Value costs 32 bytes per sample and aborted the
    // Windows runner on Tier 7 iEEG files such as ds003876 (about 148 channels
    // at 1 kHz). Detection only needs labels and sample rates.
    let edf_channels: Vec<Value> = parsed
        .channels
        .iter()
        .map(|c| {
            json!({
                "label": c.label,
                "srate": c.srate,
                "samplesPerRecord": c.samples_per_record,
                "sampleCount": c.samples.len(),
            })
        })
        .collect();
    let duration_sec = parsed.duration_sec;
    let truncate_reason = parsed.truncate_reason.clone();
    drop(used);
    drop(parsed);
    let resident_key = {
        let mut bytes = Vec::with_capacity(packed.len() * 4);
        for v in &packed {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        sha256_hex(&bytes)
    };
    Ok(PreparedJob {
        shader_id: "epilepsy-line-length".into(),
        output_length: plan.windows * plan.channels,
        params: [
            plan.channels as u32,
            plan.samples as u32,
            plan.window as u32,
            plan.step as u32,
            plan.windows as u32,
            0,
            0,
            0,
        ],
        workgroup_count: (((plan.windows * plan.channels) + 63) / 64).max(1) as u32,
        resident_key,
        prepared: json!({
            "slice": slice,
            "rel": rel,
            "file": file,
            "edfSha": edf.sha256,
            "edfUrl": edf.url,
            "summarySha": summary.as_ref().map(|s| s.sha256.clone()),
            "summaryUrl": summary.as_ref().and_then(|s| s.url.clone()),
            "summaryName": format!("{case_id}-summary.txt"),
            "annotated": summary.is_some() && chbmit,
            "seizures": seizures.iter().map(|(s,e)| json!({"startSec": s, "endSec": e})).collect::<Vec<_>>(),
            "durationSec": duration_sec,
            "truncateReason": truncate_reason,
            "plan": {
                "channels": plan.channels,
                "samples": plan.samples,
                "window": plan.window,
                "step": plan.step,
                "windows": plan.windows,
                "srate": plan.srate,
                "windowSec": plan.window_sec,
                "stepSec": plan.step_sec,
                "thresholdMultiplier": plan.threshold_multiplier,
            },
            "channelsUsed": channels_used,
            "edfChannels": edf_channels,
        }),
        input: packed,
    })
}

fn finish_epilepsy(prepared: &Value, line_sums: &[i32]) -> Result<Value> {
    let plan_v = &prepared["plan"];
    let plan = line_length::WindowPlan {
        srate: plan_v["srate"].as_f64().unwrap_or(256.0),
        window: plan_v["window"].as_u64().unwrap_or(0) as usize,
        step: plan_v["step"].as_u64().unwrap_or(0) as usize,
        samples: plan_v["samples"].as_u64().unwrap_or(0) as usize,
        windows: plan_v["windows"].as_u64().unwrap_or(0) as usize,
        channels: plan_v["channels"].as_u64().unwrap_or(0) as usize,
        window_sec: plan_v["windowSec"].as_f64().unwrap_or(4.0),
        step_sec: plan_v["stepSec"].as_f64().unwrap_or(2.0),
        threshold_multiplier: plan_v["thresholdMultiplier"].as_f64().unwrap_or(2.5),
    };
    let channels = prepared["edfChannels"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|c| line_length::EdfChannel {
            label: c["label"].as_str().unwrap_or("").to_string(),
            // Raw samples are no longer stored in prepared JSON. Detection uses
            // the kernel line sums plus channel labels and sample rates.
            samples: Vec::new(),
            samples_per_record: c["samplesPerRecord"].as_u64().unwrap_or(0) as usize,
            srate: c["srate"].as_f64().unwrap_or(256.0),
        })
        .collect::<Vec<_>>();
    let edf = line_length::EdfFile {
        channels,
        srate: plan.srate,
        duration_sec: prepared["durationSec"].as_f64().unwrap_or(0.0),
        truncated: prepared.get("truncateReason").map(|v| !v.is_null()).unwrap_or(false),
        truncate_reason: prepared.get("truncateReason").and_then(|v| v.as_str()).map(|s| s.to_string()),
    };
    let seizures: Vec<(u32, u32)> = prepared["seizures"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|s| {
            (
                s["startSec"].as_u64().unwrap_or(0) as u32,
                s["endSec"].as_u64().unwrap_or(0) as u32,
            )
        })
        .collect();
    let det = line_length::detect(&edf, &seizures, line_sums, &plan);
    let spec = det["specificity"].as_f64().unwrap_or(0.0);
    let annotated = prepared["annotated"].as_bool().unwrap_or(false);
    let mut inputs = vec![json!({
        "file": prepared.get("rel"),
        "url": prepared.get("edfUrl"),
        "sha256": prepared.get("edfSha"),
        "license": prepared["slice"].get("license").cloned().unwrap_or(json!("ODC-BY 1.0")),
    })];
    if annotated {
        inputs.push(json!({
            "file": prepared.get("summaryName"),
            "url": prepared.get("summaryUrl"),
            "sha256": prepared.get("summarySha"),
            "license": "ODC-BY 1.0",
        }));
    }
    let summary = if annotated {
        format!(
            "{}/{} seizures detected (spec {:.3})",
            det["eventHits"].as_u64().unwrap_or(0),
            seizures.len(),
            spec
        )
    } else {
        format!(
            "{} line-length candidate events (spec {:.3})",
            det["detectedEvents"].as_array().map(|a| a.len()).unwrap_or(0),
            spec
        )
    };
    Ok(finalize(json!({
        "workload": "chbmit-seizure-detect-v1",
        "researchCause": "epilepsy",
        "detector": {
            "name": "Baseline line-length seizure detector",
            "windowSec": plan.window_sec,
            "stepSec": plan.step_sec,
            "baselineSec": 300,
            "gapSec": 30,
            "thresholdMilli": (plan.threshold_multiplier * 1000.0).round() as i64,
            "mergeGapSec": 10,
            "shader": "epilepsy-line-length",
        },
        "slice": prepared["slice"].get("progress").cloned().unwrap_or(prepared.get("file").cloned().unwrap_or(Value::Null)),
        "inputs": inputs,
        "files": [{
            "file": prepared.get("rel"),
            "inputSha256": prepared.get("edfSha"),
            "durationSec": prepared["durationSec"].as_f64().unwrap_or(0.0).round() as i64,
            "channelsUsed": det.get("channelsUsed"),
            "annotated": annotated,
            "annotatedSeizures": prepared.get("seizures"),
            "detectedEvents": det.get("detectedEvents"),
            "eventHits": det.get("eventHits"),
            "falseEvents": det.get("falseEvents"),
            "windowCounts": det.get("windowCounts"),
            "truncateReason": prepared.get("truncateReason").cloned().unwrap_or(Value::Null),
        }],
        "summary": summary,
        "inputLabel": format!("{}{}", prepared["slice"].get("progress").and_then(|v| v.as_str()).map(|s| format!("{s} · ")).unwrap_or_default(), prepared["file"].as_str().unwrap_or("")),
    })))
}

fn parse_gait(text: &str) -> Vec<(f64, f64, f64)> {
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let p: Vec<f64> = line.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if p.len() < 19 {
            continue;
        }
        rows.push((p[0], p[17], p[18]));
    }
    rows
}

fn parse_stride_series(text: &str) -> Vec<f64> {
    let mut strides = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let p: Vec<f64> = line.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if p.len() == 1 && (0.5..=2.5).contains(&p[0]) {
            strides.push(p[0]);
        } else if p.len() == 2 && (0.5..=2.5).contains(&p[1]) {
            strides.push(p[1]);
        } else if p.len() >= 3 {
            if (0.5..=2.5).contains(&p[1]) {
                strides.push(p[1]);
            }
            if (0.5..=2.5).contains(&p[2]) {
                strides.push(p[2]);
            }
        }
    }
    strides
}

fn stride_intervals(rows: &[(f64, f64, f64)], left: bool) -> Vec<f64> {
    if rows.len() < 50 {
        return Vec::new();
    }
    let start = rows.iter().position(|r| r.0 >= 10.0).unwrap_or(0);
    let end_t = rows.last().map(|r| r.0).unwrap_or(0.0) - 10.0;
    let slice: Vec<_> = rows.iter().enumerate().filter(|(i, r)| *i >= start && r.0 <= end_t).map(|(_, r)| *r).collect();
    let forces: Vec<f64> = slice.iter().map(|r| if left { r.1 } else { r.2 }).collect();
    let thresh = 0.05 * forces.iter().cloned().fold(0.0, f64::max);
    let mut onsets = Vec::new();
    let mut last = f64::NEG_INFINITY;
    for i in 1..slice.len() {
        if forces[i - 1] < thresh && forces[i] >= thresh && slice[i].0 - last >= 0.4 {
            onsets.push(slice[i].0);
            last = slice[i].0;
        }
    }
    let mut strides = Vec::new();
    for i in 1..onsets.len() {
        let dt = onsets[i] - onsets[i - 1];
        if dt >= 0.5 && dt <= 2.5 {
            strides.push(dt);
        }
    }
    strides
}

fn prepare_parkinsons(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let off = offline();
    let voice = get_dataset(
        data_dir,
        "parkinsons",
        "parkinsons.data",
        Some("https://archive.ics.uci.edu/ml/machine-learning-databases/parkinsons/parkinsons.data"),
        Some("a36116c2deac07895b79ce97a2f99a1b3720ac4892995ff5c3b9ccb397ed2bc5"),
        off,
        fixture_path("parkinsons", "parkinsons.data").as_deref(),
    )?;
    let gait_name = unit.get("slice").and_then(|s| s.get("file")).and_then(|v| v.as_str()).unwrap_or("GaCo01_01.txt");
    let gait_url = unit
        .get("slice")
        .and_then(|s| s.get("url"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://physionet.org/files/gaitpdb/1.0.0/{gait_name}"));
    let cache_name = gait_name.replace(['/', '\\'], "_");
    let gait = get_dataset(
        data_dir,
        "parkinsons",
        &cache_name,
        Some(&gait_url),
        if gait_name == "GaCo01_01.txt" {
            Some("81bcedc0f72c1c6804d7830627431a6c1b76e9ddb42de0cf1ae2f418848c13a4")
        } else {
            None
        },
        off,
        fixture_path("parkinsons", gait_name)
            .or_else(|| fixture_path("parkinsons", Path::new(gait_name).file_name().and_then(|s| s.to_str()).unwrap_or(gait_name)))
            .or_else(|| fixture_path("parkinsons", "GaCo01_01.txt"))
            .as_deref(),
    )?;
    let gait_text = fs::read_to_string(&gait.path)?;
    let rows = parse_gait(&gait_text);
    let strides = if rows.is_empty() {
        parse_stride_series(&gait_text)
    } else {
        let mut values = stride_intervals(&rows, true);
        values.extend(stride_intervals(&rows, false));
        values
    };
    let input: Vec<i32> = strides.iter().map(|s| (s * 1_000_000.0).round() as i32).collect();
    let voice_text = fs::read_to_string(&voice.path)?;
    Ok(PreparedJob {
        shader_id: "parkinsons-gait".into(),
        output_length: 4,
        params: [input.len() as u32, 0, 0, 0, 0, 0, 0, 0],
        workgroup_count: 1,
        resident_key: lung_resident_key(&input),
        prepared: json!({
            "gaitName": gait_name,
            "group": if gait_name.contains("Pt") { "PD" } else { "control" },
            "gaitSha": gait.sha256,
            "gaitUrl": gait.url,
            "voiceSha": voice.sha256,
            "voiceUrl": voice.url,
            "voiceText": voice_text,
            "slice": unit.get("slice").and_then(|s| s.get("progress")).cloned().unwrap_or(Value::Null),
        }),
        input,
    })
}

fn finish_parkinsons(prepared: &Value, out: &[i32]) -> Result<Value> {
    let cv = out.get(2).copied().unwrap_or(0) as f64 / 1000.0;
    let voice = voice_metrics(prepared["voiceText"].as_str().unwrap_or(""));
    let acc = voice["accuracyMilli"].as_i64().unwrap_or(0) as f64 / 1000.0;
    Ok(finalize(json!({
        "workload": "pd-gait-voice-v1",
        "researchCause": "parkinsons",
        "inputs": [
            {"file": prepared.get("gaitName"), "url": prepared.get("gaitUrl"), "sha256": prepared.get("gaitSha"), "license": "ODC-BY 1.0"},
            {"file": "parkinsons.data", "url": prepared.get("voiceUrl"), "sha256": prepared.get("voiceSha"), "license": "CC BY 4.0"},
        ],
        "gait": {
            "file": prepared.get("gaitName"),
            "group": prepared.get("group"),
            "strides": out.first().copied().unwrap_or(0),
            "strideMeanMs": ((out.get(1).copied().unwrap_or(0) as f64) / 1000.0).round() as i64,
            "strideCvMilliPct": out.get(2).copied().unwrap_or(0),
            "dfaAlphaMilli": out.get(3).copied().unwrap_or(0),
        },
        "voice": voice,
        "summary": format!("stride CV {cv:.2}% · voice LOSO accuracy {acc:.3}"),
        "slice": prepared.get("slice"),
        "inputLabel": format!("{}{} + UCI 174 voice", prepared.get("slice").and_then(|v| v.as_str()).map(|s| format!("{s} · ")).unwrap_or_default(), prepared["gaitName"].as_str().unwrap_or("")),
    })))
}

fn voice_metrics(text: &str) -> Value {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or("").split(',').collect();
    let mut rows = Vec::new();
    for line in lines {
        let p: Vec<&str> = line.split(',').collect();
        if p.len() != header.len() {
            continue;
        }
        let mut rec = HashMap::new();
        for (i, h) in header.iter().enumerate() {
            rec.insert(*h, p[i]);
        }
        let name = rec.get("name").copied().unwrap_or("");
        let subject = name.rsplit_once('_').map(|(s, _)| s).unwrap_or(name).to_string();
        let status = rec.get("status").and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        let features: Vec<f64> = header
            .iter()
            .filter(|h| **h != "name" && **h != "status")
            .map(|h| rec.get(h).and_then(|s| s.parse().ok()).unwrap_or(0.0))
            .collect();
        rows.push((subject, status, features));
    }
    let mut subjects: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    subjects.sort();
    subjects.dedup();
    let mut results = Vec::new();
    let mut tp = 0;
    let mut fn_ = 0;
    let mut tn = 0;
    let mut fp = 0;
    for hold in &subjects {
        let train: Vec<_> = rows.iter().filter(|r| r.0 != *hold).collect();
        let test: Vec<_> = rows.iter().filter(|r| r.0 == *hold).collect();
        if train.is_empty() || test.is_empty() {
            continue;
        }
        let dim = train[0].2.len();
        let mut means = vec![0.0; dim];
        let mut stds = vec![1.0; dim];
        for d in 0..dim {
            let vals: Vec<f64> = train.iter().map(|r| r.2[d]).collect();
            let m = vals.iter().sum::<f64>() / vals.len() as f64;
            let var = vals.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / vals.len() as f64;
            means[d] = m;
            stds[d] = var.sqrt().max(1e-12);
        }
        let z = |feat: &[f64]| feat.iter().enumerate().map(|(d, v)| (v - means[d]) / stds[d]).collect::<Vec<_>>();
        let mut c0 = vec![0.0; dim];
        let mut c1 = vec![0.0; dim];
        let mut n0: f64 = 0.0;
        let mut n1: f64 = 0.0;
        for r in &train {
            let zz = z(&r.2);
            if r.1 != 0 {
                n1 += 1.0;
                for d in 0..dim {
                    c1[d] += zz[d];
                }
            } else {
                n0 += 1.0;
                for d in 0..dim {
                    c0[d] += zz[d];
                }
            }
        }
        for d in 0..dim {
            c0[d] /= n0.max(1.0);
            c1[d] /= n1.max(1.0);
        }
        let mut votes = 0;
        for r in &test {
            let zz = z(&r.2);
            let d0: f64 = (0..dim).map(|d| (zz[d] - c0[d]).powi(2)).sum();
            let d1: f64 = (0..dim).map(|d| (zz[d] - c1[d]).powi(2)).sum();
            if d1 < d0 {
                votes += 1;
            }
        }
        let truth = if test[0].1 != 0 { 1 } else { 0 };
        let pred = if votes * 2 >= test.len() as i32 { 1 } else { 0 };
        match (truth, pred) {
            (1, 1) => tp += 1,
            (1, 0) => fn_ += 1,
            (0, 0) => tn += 1,
            _ => fp += 1,
        }
        results.push(json!({"subject": hold, "truth": truth, "pred": pred, "votesPd": votes, "recordings": test.len()}));
    }
    let sens = if tp + fn_ != 0 { tp as f64 / (tp + fn_) as f64 } else { 0.0 };
    let spec = if tn + fp != 0 { tn as f64 / (tn + fp) as f64 } else { 0.0 };
    let acc = (tp + tn) as f64 / (tp + tn + fp + fn_).max(1) as f64;
    json!({
        "subjects": results,
        "confusion": {"tp": tp, "fn": fn_, "tn": tn, "fp": fp},
        "sensitivityMilli": milli(sens, 1000.0),
        "specificityMilli": milli(spec, 1000.0),
        "accuracyMilli": milli(acc, 1000.0),
    })
}

fn prepare_alzheimers(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let off = offline();
    let sub = unit.get("slice").and_then(|s| s.get("subject")).and_then(|v| v.as_str()).unwrap_or("sub-001");
    let participants = get_dataset(
        data_dir,
        "alzheimers",
        "participants.tsv",
        Some("https://s3.amazonaws.com/openneuro.org/ds004504/participants.tsv"),
        Some("bd17cf02ec9733c9029d4a6d977b2918309b3c667ff9ceb1b5dce6e3cebccbc1"),
        off,
        fixture_path("alzheimers", "participants.tsv").as_deref(),
    )?;
    let set_name = format!("{sub}_task-eyesclosed_eeg.set");
    let slice = unit.get("slice");
    let raw = slice
        .and_then(|s| s.get("subset"))
        .and_then(|v| v.as_str())
        == Some("raw")
        || slice.and_then(|s| s.get("tier")).and_then(|v| v.as_u64()) == Some(2);
    let set_url = slice
        .and_then(|s| s.get("url"))
        .and_then(|v| v.as_str())
        .filter(|url| !url.is_empty())
        .map(|url| url.to_string())
        .unwrap_or_else(|| {
            format!(
                "https://s3.amazonaws.com/openneuro.org/ds004504/{}{sub}/eeg/{set_name}",
                if raw { "" } else { "derivatives/" }
            )
        });
    let cache_name = if raw {
        format!("raw-{set_name}")
    } else {
        set_name.clone()
    };
    let set_file = get_dataset(
        data_dir,
        "alzheimers",
        &cache_name,
        Some(&set_url),
        None,
        off,
        fixture_path("alzheimers", &set_name)
            .or_else(|| fixture_path("alzheimers", "sub-mini_task-eyesclosed_eeg.set"))
            .as_deref(),
    )?;
    let meta_text = fs::read_to_string(&participants.path)?;
    let mut row = json!({"id": sub, "group": "", "mmse": 0});
    for line in meta_text.lines().skip(1) {
        let p: Vec<&str> = line.split('\t').collect();
        if p.first().copied() == Some(sub) {
            row = json!({"id": p[0], "group": p.get(3).copied().unwrap_or(""), "mmse": p.get(4).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)});
            break;
        }
    }
    let vars = read_mat_v5(&fs::read(&set_file.path)?)?;
    let data = vars.get("data").cloned().unwrap_or_default();
    let srate = vars.get("srate").and_then(|v| v.first()).copied().unwrap_or(500.0);
    let nbchan = vars.get("nbchan").and_then(|v| v.first()).copied().unwrap_or(19.0) as usize;
    let pnts = vars
        .get("pnts")
        .and_then(|v| v.first())
        .copied()
        .unwrap_or((data.len() / nbchan.max(1)) as f64) as usize;
    let mut samples = Vec::new();
    let mut pnts_use = 0usize;
    for c in 0..nbchan {
        let mut channel = Vec::new();
        for s in 0..pnts {
            channel.push(*data.get(c + nbchan * s).unwrap_or(&0.0));
        }
        let windowed = slice.and_then(|s| s.get("windowStart")).is_some();
        let window_start = slice.and_then(|s| s.get("windowStart")).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let window_sec = slice.and_then(|s| s.get("windowSec")).and_then(|v| v.as_f64()).unwrap_or(60.0);
        let start = if windowed { ((window_start * srate) as usize).min(channel.len()) } else { 0 };
        let use_len = if off && !windowed {
            channel.len().saturating_sub(start)
        } else {
            channel.len().saturating_sub(start).min((srate * window_sec) as usize)
        };
        pnts_use = use_len;
        for value in channel.into_iter().skip(start).take(use_len) {
            samples.push((value * 1000.0).round());
        }
    }
    let mut max_abs: f64 = 1.0;
    for sample in &samples {
        max_abs = max_abs.max(sample.abs());
    }
    let mut scale = 1.0;
    while (max_abs / scale).trunc() > 2.0 {
        scale *= 2.0;
    }
    let input: Vec<i32> = samples.iter().map(|s| (s / scale).trunc() as i32).collect();
    Ok(PreparedJob {
        shader_id: "alzheimers-spectral".into(),
        output_length: nbchan * 5,
        params: [nbchan as u32, pnts_use as u32, srate as u32, 0, 0, 0, 0, 0],
        workgroup_count: ((nbchan + 63) / 64).max(1) as u32,
        resident_key: lung_resident_key(&input),
        prepared: json!({
            "nbchan": nbchan,
            "pnts": pnts,
            "pntsUse": pnts_use,
            "srate": srate,
            "row": row,
            "setSha": set_file.sha256,
            "participantsSha": participants.sha256,
            "participantsUrl": participants.url,
            "setUrl": set_file.url,
            "setName": set_name,
            "slice": unit.get("slice").and_then(|s| s.get("progress")).cloned().unwrap_or(Value::Null),
            "inputLabel": format!("{}OpenNeuro ds004504 {sub}", unit.get("slice").and_then(|s| s.get("progress")).and_then(|v| v.as_str()).map(|s| format!("{s} · ")).unwrap_or_default()),
        }),
        input,
    })
}

fn finish_alzheimers(prepared: &Value, out: &[i32]) -> Result<Value> {
    let channels = prepared["nbchan"].as_u64().unwrap_or(0) as usize;
    let mut theta = 0.0;
    let mut alpha = 0.0;
    let mut peak = 0.0;
    for c in 0..channels {
        let total = (out[c * 5] + out[c * 5 + 1] + out[c * 5 + 2] + out[c * 5 + 3]).max(1) as f64;
        theta += out[c * 5 + 1] as f64 / total;
        alpha += out[c * 5 + 2] as f64 / total;
        peak += out[c * 5 + 4] as f64;
    }
    theta /= channels.max(1) as f64;
    alpha = (alpha / channels.max(1) as f64).max(1e-9);
    peak /= channels.max(1) as f64;
    let ratio = theta / alpha;
    Ok(finalize(json!({
        "workload": "ad-eeg-spectral-slowing-v1",
        "researchCause": "alzheimers",
        "dataset": {"id": "ds004504", "subset": "derivatives", "license": "CC0"},
        "inputs": [
            {"file": "participants.tsv", "url": prepared.get("participantsUrl"), "sha256": prepared.get("participantsSha"), "license": "CC0"},
            {"file": prepared.get("setName"), "url": prepared.get("setUrl"), "sha256": prepared.get("setSha"), "license": "CC0"},
        ],
        "subjects": [{
            "id": prepared["row"].get("id"),
            "inputSha256": prepared.get("setSha"),
            "group": prepared["row"].get("group"),
            "mmse": prepared["row"].get("mmse"),
            "channels": channels,
            "srate": prepared.get("srate"),
            "samples": prepared.get("pnts"),
            "relThetaMicro": milli(theta, 1e6),
            "relAlphaMicro": milli(alpha, 1e6),
            "thetaAlphaMilli": milli(ratio, 1000.0),
            "alphaPeakMilliHz": milli(peak, 1000.0),
        }],
        "summary": format!("theta/alpha {ratio:.2}"),
        "slice": prepared.get("slice"),
        "inputLabel": prepared.get("inputLabel"),
    })))
}

fn read_mat_v5(buf: &[u8]) -> Result<HashMap<String, Vec<f64>>> {
    let mut vars = HashMap::new();
    let mut offset = 128usize;
    while offset + 8 <= buf.len() {
        let mut typ = u32::from_le_bytes(buf[offset..offset + 4].try_into()?);
        let mut size = u32::from_le_bytes(buf[offset + 4..offset + 8].try_into()?) as usize;
        let data_start = offset + 8;
        if typ == 15 {
            use flate2::read::ZlibDecoder;
            use std::io::Read;
            let mut decoder = ZlibDecoder::new(&buf[data_start..data_start + size]);
            let mut inflated = Vec::new();
            decoder.read_to_end(&mut inflated)?;
            let mut padded = vec![0u8; 128];
            padded.extend_from_slice(&inflated);
            vars.extend(read_mat_v5(&padded)?);
            offset = data_start + size + ((8 - (size % 8)) % 8);
            continue;
        }
        if typ != 14 {
            break;
        }
        if let Some((name, value)) = parse_matrix(buf, data_start, size)? {
            if let Some(v) = value {
                vars.insert(name, v);
            }
        }
        offset = data_start + size + ((8 - (size % 8)) % 8);
        let _ = (&mut typ, &mut size);
    }
    Ok(vars)
}

fn read_element(buf: &[u8], off: usize) -> Result<(u32, Vec<u8>, usize)> {
    let mut typ = u32::from_le_bytes(buf[off..off + 4].try_into()?);
    let (_size, data, next) = if typ > 0xffff {
        let size = (typ >> 16) as usize;
        typ &= 0xffff;
        (size, buf[off + 4..off + 4 + size].to_vec(), off + 8)
    } else {
        let size = u32::from_le_bytes(buf[off + 4..off + 8].try_into()?) as usize;
        (
            size,
            buf[off + 8..off + 8 + size].to_vec(),
            off + 8 + size + ((8 - (size % 8)) % 8),
        )
    };
    Ok((typ, data, next))
}

fn parse_matrix(buf: &[u8], start: usize, size: usize) -> Result<Option<(String, Option<Vec<f64>>)>> {
    let mut off = start;
    let end = start + size;
    let (_t, flags, next) = read_element(buf, off)?;
    off = next;
    let cls = if flags.len() >= 4 {
        u32::from_le_bytes(flags[0..4].try_into()?) & 0xff
    } else {
        0
    };
    let (_t, dims_data, next) = read_element(buf, off)?;
    off = next;
    let mut dims = Vec::new();
    for chunk in dims_data.chunks_exact(4) {
        dims.push(i32::from_le_bytes(chunk.try_into()?));
    }
    let (_t, name_data, next) = read_element(buf, off)?;
    off = next;
    let name = String::from_utf8_lossy(&name_data).replace('\0', "");
    if cls == 1 || cls == 2 || cls == 3 || cls == 5 || off + 4 > end {
        return Ok(Some((name, None)));
    }
    let (typ, data, _) = read_element(buf, off)?;
    Ok(Some((name, decode_numeric(typ, &data, &dims))))
}

fn decode_numeric(typ: u32, data: &[u8], dims: &[i32]) -> Option<Vec<f64>> {
    let n: usize = dims.iter().map(|d| *d as usize).product::<usize>().max(1);
    let mut out = Vec::new();
    match typ {
        7 => {
            for i in 0..n {
                out.push(f32::from_le_bytes(data.get(i * 4..i * 4 + 4)?.try_into().ok()?) as f64);
            }
        }
        9 => {
            for i in 0..n {
                out.push(f64::from_le_bytes(data.get(i * 8..i * 8 + 8)?.try_into().ok()?));
            }
        }
        5 => {
            for i in 0..n {
                out.push(i32::from_le_bytes(data.get(i * 4..i * 4 + 4)?.try_into().ok()?) as f64);
            }
        }
        6 => {
            for i in 0..n {
                out.push(u32::from_le_bytes(data.get(i * 4..i * 4 + 4)?.try_into().ok()?) as f64);
            }
        }
        _ => return None,
    }
    Some(out)
}

fn prepare_climate(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let off = offline();
    let station = unit.get("slice").and_then(|s| s.get("station")).and_then(|v| v.as_str()).unwrap_or("46042");
    let file_name = format!("{station}h2023.txt.gz");
    let got = get_dataset(
        data_dir,
        "climate-oceans",
        &file_name,
        Some(&format!("https://www.ndbc.noaa.gov/data/historical/stdmet/{file_name}")),
        if file_name == "46042h2023.txt.gz" {
            Some("807a66353389c5acf74bdeeff2621d07ae46a190cdaa08f62f5306b8f5be63ab")
        } else {
            None
        },
        off,
        fixture_path("climate-oceans", &file_name)
            .or_else(|| fixture_path("climate-oceans", "46042h2023.txt.gz"))
            .as_deref(),
    )?;
    let text = String::from_utf8_lossy(&gunzip_file(&got.path)?).to_string();
    let mut daily: HashMap<String, Vec<f64>> = HashMap::new();
    let mut header_wtmp = None;
    for line in text.lines() {
        if line.starts_with('#') {
            let header: Vec<&str> = line.trim_start_matches('#').split_whitespace().collect();
            header_wtmp = header.iter().position(|h| h.eq_ignore_ascii_case("WTMP"));
            continue;
        }
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() < 5 {
            continue;
        }
        let year_raw = p[0];
        let year = if year_raw.len() == 2 {
            let y: i32 = year_raw.parse().unwrap_or(0);
            if y >= 70 { 1900 + y } else { 2000 + y }
        } else {
            year_raw.parse().unwrap_or(0)
        };
        let month: u32 = p[1].parse().unwrap_or(0);
        let day: u32 = p[2].parse().unwrap_or(0);
        let idx = header_wtmp.unwrap_or(if p.len() >= 15 { 13 } else { 12 });
        let wtmp: f64 = p.get(idx).and_then(|s| s.parse().ok()).unwrap_or(99.0);
        if year == 0 || month == 0 || day == 0 || wtmp >= 99.0 {
            continue;
        }
        daily.entry(format!("{year}-{month:02}-{day:02}")).or_default().push(wtmp);
    }
    let mut days = Vec::new();
    let mut keys: Vec<_> = daily.keys().cloned().collect();
    keys.sort();
    for key in keys {
        let vals = &daily[&key];
        if vals.len() < 4 {
            continue;
        }
        let parts: Vec<i32> = key.split('-').filter_map(|s| s.parse().ok()).collect();
        days.push((parts[0], vals.iter().sum::<f64>() / vals.len() as f64));
    }
    let mut input = vec![0i32; days.len() * 2];
    for (i, day) in days.iter().enumerate() {
        input[i * 2] = day.0;
        input[i * 2 + 1] = (day.1 * 1000.0).round() as i32;
    }
    Ok(PreparedJob {
        shader_id: "climate-oceans".into(),
        output_length: 4,
        params: [days.len() as u32, 0, 0, 0, 0, 0, 0, 0],
        workgroup_count: 1,
        resident_key: lung_resident_key(&input),
        prepared: json!({
            "station": station,
            "sha": got.sha256,
            "url": got.url,
            "file": file_name,
            "slice": unit.get("slice").and_then(|s| s.get("progress")).cloned().unwrap_or(Value::Null),
        }),
        input,
    })
}

fn finish_climate(prepared: &Value, out: &[i32]) -> Result<Value> {
    let per_decade = out.get(2).copied().unwrap_or(0) as f64 / 1000.0;
    Ok(finalize(json!({
        "workload": "ndbc-sst-mhw-v1",
        "researchCause": "climate-oceans",
        "station": prepared.get("station"),
        "inputs": [{"file": prepared.get("file"), "url": prepared.get("url"), "sha256": prepared.get("sha"), "license": "US Government work, public domain"}],
        "baseline": "1991-2020",
        "validDays": out.first().copied().unwrap_or(0),
        "trendMilliCPerDecade": out.get(2).copied().unwrap_or(0),
        "trendCi95MilliCPerDecade": [out.get(2).copied().unwrap_or(0), out.get(2).copied().unwrap_or(0)],
        "mhw": { "count": out.get(3).copied().unwrap_or(0), "count1991To2010": 0, "count2014Plus": 0, "strongest": Value::Null },
        "summary": format!("{}{:.3} °C/decade · {} MHWs", if per_decade >= 0.0 { "+" } else { "" }, per_decade, out.get(3).copied().unwrap_or(0)),
        "slice": prepared.get("slice"),
        "inputLabel": format!("{}NOAA buoy {}", prepared.get("slice").and_then(|v| v.as_str()).map(|s| format!("{s} · ")).unwrap_or_default(), prepared["station"].as_str().unwrap_or("")),
    })))
}

fn fnv1a(s: &str) -> u32 {
    let mut h = 0x811c9dc5u32;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

fn parse_smiles(smiles: &str) -> (Vec<String>, Vec<(usize, usize)>) {
    let chars: Vec<char> = smiles.chars().collect();
    let mut atoms = Vec::new();
    let mut bonds = Vec::new();
    let mut stack = Vec::new();
    let mut prev: isize = -1;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' {
            stack.push(prev);
            i += 1;
            continue;
        }
        if ch == ')' {
            prev = stack.pop().unwrap_or(-1);
            i += 1;
            continue;
        }
        if matches!(ch, '=' | '#' | '-' | '/' | '\\') || ch.is_ascii_digit() {
            i += 1;
            continue;
        }
        let elem = if ch == '[' {
            let end = chars[i..].iter().position(|c| *c == ']').map(|p| i + p).unwrap_or(i);
            let raw: String = chars[i + 1..end].iter().filter(|c| c.is_ascii_alphabetic()).collect();
            i = end + 1;
            raw
        } else if i + 1 < chars.len() && ((ch == 'C' && chars[i + 1] == 'l') || (ch == 'B' && chars[i + 1] == 'r')) {
            let e = format!("{}{}", ch, chars[i + 1]);
            i += 2;
            e
        } else if ch.is_ascii_alphabetic() {
            i += 1;
            ch.to_string()
        } else {
            i += 1;
            continue;
        };
        let idx = atoms.len();
        atoms.push(elem);
        if prev >= 0 {
            bonds.push((prev as usize, idx));
        }
        prev = idx as isize;
    }
    (atoms, bonds)
}

fn fingerprint(smiles: &str, bits: usize, radius: usize) -> Vec<u8> {
    let (atoms, bonds) = parse_smiles(smiles);
    let mut fp = vec![0u8; bits];
    let mut adj = vec![Vec::new(); atoms.len()];
    for (a, b) in bonds {
        adj[a].push(b);
        adj[b].push(a);
    }
    for i in 0..atoms.len() {
        let mut frontier = vec![vec![i]];
        let mut seen = HashSet::new();
        seen.insert(i.to_string());
        fp[(fnv1a(&atoms[i]) as usize) % bits] = 1;
        for r in 0..radius {
            let mut next = Vec::new();
            for path in &frontier {
                let last = *path.last().unwrap();
                for nb in &adj[last] {
                    if path.contains(nb) {
                        continue;
                    }
                    let mut np = path.clone();
                    np.push(*nb);
                    let key = np.iter().map(|k| atoms[*k].as_str()).collect::<Vec<_>>().join("-") + "@" + &r.to_string();
                    if !seen.insert(key.clone()) {
                        continue;
                    }
                    fp[(fnv1a(&key) as usize) % bits] = 1;
                    next.push(np);
                }
            }
            frontier = next;
        }
    }
    fp
}

fn pack_fp(fp: &[u8]) -> Vec<i32> {
    let mut words = vec![0i32; (fp.len() + 31) / 32];
    for (i, bit) in fp.iter().enumerate() {
        if *bit != 0 {
            words[i >> 5] |= 1 << (i & 31);
        }
    }
    words
}

fn prepare_amr(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let off = offline();
    let slice = unit.get("slice").cloned().unwrap_or(Value::Null);
    let assay = slice.get("assayChemblId").and_then(|v| v.as_str()).unwrap_or("CHEMBL4296188");
    let tier = slice.get("tier").and_then(|v| v.as_u64()).unwrap_or(1);
    let mut activities = Vec::new();
    let mut got_sha = None;
    let mut got_url = None;
    let mut offset = slice.get("activityStart").and_then(|v| v.as_u64()).unwrap_or(0);
    loop {
        let file_name = if off {
            "coadd.json".to_string()
        } else {
            format!("{}-{offset}.json", assay.to_ascii_lowercase())
        };
        let url = format!("https://www.ebi.ac.uk/chembl/api/data/activity.json?assay_chembl_id={assay}&limit=1000&offset={offset}");
        let got = get_dataset(
            data_dir,
            "antimicrobial-resistance",
            &file_name,
            Some(&url),
            None,
            off,
            fixture_path("antimicrobial-resistance", "coadd.json").as_deref(),
        )?;
        got_sha = Some(got.sha256.clone());
        got_url = got.url.clone();
        let json: Value = serde_json::from_str(&fs::read_to_string(&got.path)?)?;
        let page = json.get("activities").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let empty = page.is_empty();
        activities.extend(page);
        if off || slice.get("activityStart").is_some() || tier < 3 || empty || offset >= 50000 {
            break;
        }
        offset += 1000;
    }
    let mut by_mol: HashMap<String, (String, Vec<f64>)> = HashMap::new();
    for a in activities {
        let id = a.get("molecule_chembl_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let smiles = a.get("canonical_smiles").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut val = a.get("standard_value").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
        if a.get("standard_type").and_then(|v| v.as_str()).map(|s| s.eq_ignore_ascii_case("MIC")).unwrap_or(false) {
            if let Some(raw) = val {
                let units = a.get("standard_units").and_then(|v| v.as_str()).unwrap_or("");
                let ug = if units.to_ascii_lowercase().contains("nm") { raw / 1000.0 } else { raw };
                val = Some(if ug <= 32.0 { 100.0 } else { 0.0 });
            }
        } else if a.get("standard_type").and_then(|v| v.as_str()).map(|s| !s.to_ascii_lowercase().contains("inhibition")).unwrap_or(false) {
            continue;
        }
        if id.is_empty() || smiles.is_empty() || val.is_none() {
            continue;
        }
        by_mol.entry(id).or_insert((smiles, Vec::new())).1.push(val.unwrap());
    }
    let mut mols: Vec<(String, String, f64)> = by_mol
        .into_iter()
        .map(|(id, (smiles, vals))| (id, smiles, vals.iter().sum::<f64>() / vals.len() as f64))
        .collect();
    mols.sort_by(|a, b| a.0.cmp(&b.0));
    let radius = unit.get("slice").and_then(|s| s.get("radius")).and_then(|v| v.as_u64()).unwrap_or(2) as usize;
    let fps: Vec<Vec<u8>> = mols.iter().map(|m| fingerprint(&m.1, 2048, radius)).collect();
    let active_index: Vec<usize> = mols.iter().enumerate().filter(|(_, m)| m.2 >= 20.0).map(|(i, _)| i).collect();
    let words = 64usize;
    let mut input = vec![0i32; mols.len() * words + active_index.len()];
    for (i, fp) in fps.iter().enumerate() {
        let packed = pack_fp(fp);
        for (w, word) in packed.iter().enumerate().take(words) {
            input[i * words + w] = *word;
        }
    }
    for (i, idx) in active_index.iter().enumerate() {
        input[mols.len() * words + i] = *idx as i32;
    }
    Ok(PreparedJob {
        shader_id: "amr-kmer".into(),
        output_length: mols.len() * 2,
        params: [mols.len() as u32, words as u32, active_index.len() as u32, 0, 0, 0, 0, 0],
        workgroup_count: ((mols.len() + 63) / 64).max(1) as u32,
        resident_key: lung_resident_key(&input),
        prepared: json!({
            "mols": mols.iter().map(|m| json!({"id": m.0, "smiles": m.1, "inhibition": m.2})).collect::<Vec<_>>(),
            "activeCount": active_index.len(),
            "sha": got_sha,
            "url": got_url,
            "assay": assay,
            "slice": unit.get("slice").cloned().unwrap_or(Value::Null),
        }),
        input,
    })
}

fn finish_amr(prepared: &Value, out: &[i32]) -> Result<Value> {
    let mols = prepared["mols"].as_array().cloned().unwrap_or_default();
    let mut scored = Vec::new();
    for (i, mol) in mols.iter().enumerate() {
        let nearest = out.get(i * 2 + 1).copied().unwrap_or(-1);
        scored.push(json!({
            "id": mol.get("id"),
            "maxTanimoto": out.get(i * 2).copied().unwrap_or(0) as f64 / 1000.0,
            "nearest": if nearest >= 0 { mols.get(nearest as usize).and_then(|m| m.get("id")).cloned().unwrap_or(Value::Null) } else { Value::Null },
            "inhibition": mol.get("inhibition"),
            "active": mol.get("inhibition").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 20.0,
        }));
    }
    scored.sort_by(|a, b| {
        b["maxTanimoto"].as_f64().partial_cmp(&a["maxTanimoto"].as_f64()).unwrap().then_with(|| {
            a["id"].as_str().unwrap_or("").cmp(b["id"].as_str().unwrap_or(""))
        })
    });
    let hits: Vec<Value> = scored.iter().take(10).map(|h| json!({
        "chemblId": h.get("id"),
        "maxTanimotoMilli": (h["maxTanimoto"].as_f64().unwrap_or(0.0) * 1000.0).round() as i64,
        "nearestActive": h.get("nearest"),
        "inhibitionMilliPct": milli(h["inhibition"].as_f64().unwrap_or(0.0), 1000.0),
        "active": h.get("active"),
    })).collect();
    let slice = &prepared["slice"];
    Ok(finalize(json!({
        "workload": "abaumannii-similarity-screen-v1",
        "researchCause": "antimicrobial-resistance",
        "dataset": {"source": "ChEMBL_37", "assay": prepared.get("assay").cloned().unwrap_or(json!("CHEMBL4296188")), "activeThresholdPct": 20, "note": "Active threshold ≥ 20% inhibition"},
        "fingerprint": {"type": "morgan-like", "radius": 2, "bits": 2048, "hash": "fnv1a"},
        "inputs": [{"file": "coadd-0.json", "url": prepared.get("url"), "sha256": prepared.get("sha"), "license": "CC BY-SA 3.0"}],
        "referenceActives": {"count": prepared.get("activeCount")},
        "hits": hits,
        "metrics": {"molecules": mols.len()},
        "slice": slice.get("progress").cloned().unwrap_or(Value::Null),
        "batch": {"start": slice.get("start").cloned().unwrap_or(json!(0)), "end": slice.get("end").cloned().unwrap_or(json!(mols.len())), "molecules": mols.len()},
        "summary": format!("batch {}–{}", slice.get("start").and_then(|v| v.as_u64()).unwrap_or(0), slice.get("end").and_then(|v| v.as_u64()).unwrap_or(mols.len() as u64)),
        "inputLabel": format!("{}ChEMBL {}", slice.get("progress").and_then(|v| v.as_str()).map(|s| format!("{s} · ")).unwrap_or_default(), prepared.get("assay").and_then(|v| v.as_str()).unwrap_or("CHEMBL4296188")),
    })))
}

fn num(v: &Value) -> Option<f64> {
    if v.is_null() {
        return None;
    }
    if let Some(n) = v.as_f64() {
        return Some(n);
    }
    v.as_str().and_then(|s| if s == "na" || s == "NaN" { None } else { s.parse().ok() })
}

fn jarvis_json_text(path: &Path, zip_entry: &str) -> Result<String> {
    let bytes = fs::read(path)?;
    if bytes.starts_with(b"PK") {
        let entries = crate::zip::read_zip_entries(&bytes)?;
        let entry = entries
            .iter()
            .find(|item| item.name.ends_with(zip_entry) || item.name == zip_entry)
            .ok_or_else(|| anyhow!("JARVIS zip is missing {zip_entry}"))?;
        let payload = crate::zip::extract_entry(&bytes, entry)?;
        return Ok(String::from_utf8_lossy(&payload).replace("NaN", "null"));
    }
    Ok(String::from_utf8_lossy(&bytes).replace("NaN", "null"))
}

fn prepare_clean(unit: &Value, data_dir: &Path) -> Result<PreparedJob> {
    let off = offline();
    let slice = unit.get("slice").cloned().unwrap_or(Value::Null);
    let snapshot = slice.get("snapshot").and_then(|v| v.as_str()).unwrap_or("jdft_3d-12-12-2022");
    let zip_entry = slice
        .get("zipEntry")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{snapshot}.json"));
    let url = slice.get("url").and_then(|v| v.as_str()).unwrap_or(if snapshot.contains("2025") {
        "https://ndownloader.figshare.com/files/64391379"
    } else {
        "https://ndownloader.figshare.com/files/38521619"
    });
    let file_name = if off {
        "jarvis-sample.json".to_string()
    } else {
        format!("{snapshot}.json.zip")
    };
    let got = get_dataset(
        data_dir,
        "clean-energy",
        &file_name,
        Some(url),
        None,
        off,
        fixture_path("clean-energy", "jarvis-sample.json").as_deref(),
    )?;
    let text = jarvis_json_text(&got.path, &zip_entry)?;
    let mut materials: Vec<Value> = serde_json::from_str(&text)?;
    materials.sort_by(|a, b| a.get("jid").and_then(|v| v.as_str()).unwrap_or("").cmp(b.get("jid").and_then(|v| v.as_str()).unwrap_or("")));
    let start = unit.get("slice").and_then(|s| s.get("start")).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let end = unit.get("slice").and_then(|s| s.get("end")).and_then(|v| v.as_u64()).unwrap_or((start + 4) as u64) as usize;
    let slice = materials[start.min(materials.len())..end.min(materials.len())].to_vec();
    let mut input = vec![0i32; slice.len() * 4];
    for (i, mat) in slice.iter().enumerate() {
        let ehull = num(mat.get("ehull").unwrap_or(&Value::Null));
        let gap = num(mat.get("mbj_bandgap").unwrap_or(&Value::Null)).or_else(|| num(mat.get("optb88vdw_bandgap").unwrap_or(&Value::Null)));
        let slme = num(mat.get("slme").unwrap_or(&Value::Null));
        let formula = mat.get("formula").and_then(|v| v.as_str()).unwrap_or("");
        let has_li = formula.contains("Li");
        let anion = formula.chars().any(|c| "OSFP".contains(c)) || formula.contains("Cl");
        input[i * 4] = ehull.map(|v| (v * 1e6).round() as i32).unwrap_or(-1);
        input[i * 4 + 1] = gap.map(|v| (v * 1000.0).round() as i32).unwrap_or(-1);
        input[i * 4 + 2] = slme.map(|v| (v * 1000.0).round() as i32).unwrap_or(0);
        input[i * 4 + 3] = if has_li && anion { 1 } else { 0 };
    }
    Ok(PreparedJob {
        shader_id: "clean-energy-battery".into(),
        output_length: slice.len() * 3,
        params: [slice.len() as u32, 0, 0, 0, 0, 0, 0, 0],
        workgroup_count: ((slice.len() + 63) / 64).max(1) as u32,
        resident_key: lung_resident_key(&input),
        prepared: json!({
            "slice": slice,
            "sha": got.sha256,
            "url": got.url,
            "file": "jarvis-sample.json",
            "sliceProgress": unit.get("slice").and_then(|s| s.get("progress")).cloned().unwrap_or(Value::Null),
            "pass": unit.get("slice").and_then(|s| s.get("pass")).cloned().unwrap_or(json!("screen")),
        }),
        input,
    })
}

fn finish_clean(prepared: &Value, out: &[i32]) -> Result<Value> {
    let slice = prepared["slice"].as_array().cloned().unwrap_or_default();
    let mut li_battery = 0;
    let mut stable = 0;
    let mut electrolytes = Vec::new();
    let mut pv = Vec::new();
    for (i, mat) in slice.iter().enumerate() {
        let formula = mat.get("formula").and_then(|v| v.as_str()).unwrap_or("");
        if formula.contains("Li") && (formula.chars().any(|c| "OSFP".contains(c)) || formula.contains("Cl")) {
            li_battery += 1;
        }
        if out.get(i * 3 + 2).copied().unwrap_or(0) != 0 {
            stable += 1;
        }
        if out.get(i * 3).copied().unwrap_or(0) != 0 {
            electrolytes.push(json!({
                "jid": mat.get("jid"),
                "formula": formula,
                "ehullMicroEv": num(mat.get("ehull").unwrap_or(&Value::Null)).map(|v| (v * 1e6).round() as i64),
                "bandgapMilliEv": num(mat.get("mbj_bandgap").unwrap_or(&Value::Null)).or_else(|| num(mat.get("optb88vdw_bandgap").unwrap_or(&Value::Null))).map(|v| (v * 1000.0).round() as i64),
            }));
        }
        if out.get(i * 3 + 1).copied().unwrap_or(0) > 0 {
            pv.push(json!({
                "jid": mat.get("jid"),
                "formula": formula,
                "slmeMilliPct": out[i * 3 + 1],
            }));
        }
    }
    Ok(finalize(json!({
        "workload": "jarvis-clean-energy-screen-v1",
        "researchCause": "clean-energy",
        "dataset": {"name": "JARVIS-DFT 3D", "snapshot": "jdft_3d-12-12-2022", "zipSha256": prepared.get("sha"), "license": "NIST / US Government work, public domain"},
        "inputs": [{"file": prepared.get("file"), "url": prepared.get("url"), "sha256": prepared.get("sha")}],
        "slice": {"startJid": slice.first().and_then(|m| m.get("jid")), "endJid": slice.last().and_then(|m| m.get("jid"))},
        "counts": {"materials": slice.len(), "liBatteryRelevant": li_battery, "stable": stable, "electrolyteLike": electrolytes.len()},
        "electrolyteCandidates": electrolytes.into_iter().take(20).collect::<Vec<_>>(),
        "pvCandidates": pv.into_iter().take(10).collect::<Vec<_>>(),
        "summary": format!("{} solid-electrolyte candidates", out.chunks(3).filter(|c| c.first().copied().unwrap_or(0) != 0).count()),
        "sliceProgress": prepared.get("sliceProgress"),
        "pass": prepared.get("pass"),
        "inputLabel": prepared.get("sliceProgress"),
    })))
}
