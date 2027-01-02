use crate::canonical::{finalize, sha256_hex};
use crate::datasets::fetch_buffer;
use crate::paths::{fixture_path, offline, repo_root};
use crate::progress;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub fn is_vina_cause(cause: &str) -> bool {
    cause == "neglected-diseases"
}

pub fn run_vina_job(unit: &Value, data_dir: &Path) -> Result<Value> {
    progress::begin_prepare("Preparing the docking inputs");
    let root = docking_root(data_dir)?;
    let job: Value = serde_json::from_str(&fs::read_to_string(root.join("job.json"))?)?;
    let engine: Value = serde_json::from_str(&fs::read_to_string(root.join("engine.json"))?)?;
    let slice = unit.get("slice").cloned().unwrap_or(Value::Null);
    let ligands = ligand_batch(&job, &slice)?;
    if ligands.is_empty() {
        return Err(anyhow!("docking slice has no ligands"));
    }
    let exhaustiveness = slice
        .get("exhaustiveness")
        .and_then(|v| v.as_u64())
        .unwrap_or(if offline() { 1 } else { 16 });
    let seed = slice
        .get("seed")
        .and_then(|v| v.as_i64())
        .or_else(|| job.pointer("/vina/seed").and_then(|v| v.as_i64()))
        .or_else(|| unit.get("seed").and_then(|v| v.as_i64()))
        .unwrap_or(1701);
    let vina_path = ensure_vina(data_dir, &engine)?;
    let receptor_file = job
        .pointer("/receptor/file")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("docking job is missing receptor file"))?;
    let receptor_src = root.join(receptor_file);
    let receptor_sha = sha256_docking_file(&receptor_src)?;
    let expected_receptor = job
        .pointer("/receptor/sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if receptor_sha != expected_receptor {
        return Err(anyhow!("receptor PDBQT SHA-256 mismatch"));
    }

    let scratch = data_dir.join("scratch-vina");
    fs::create_dir_all(&scratch)?;
    let receptor = scratch.join("receptor.pdbqt");
    write_lf_copy(&receptor_src, &receptor)?;
    let mut rows = Vec::new();
    let total = ligands.len().max(1) as u64;
    progress::begin_compute("local-cpu", total);
    for (index, ligand) in ligands.iter().enumerate() {
        crate::power::wait_while_throttled();
        let ligand_id = ligand.get("id").and_then(|v| v.as_str()).unwrap_or("ligand");
        let ligand_name = ligand.get("name").and_then(|v| v.as_str()).unwrap_or(ligand_id);
        progress::set_compute_done(index as u64);
        progress::begin_prepare(&format!("Docking {ligand_name} with AutoDock Vina"));
        progress::begin_compute("local-cpu", total);
        let ligand_file = ligand
            .get("file")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("ligand {ligand_id} is missing a file"))?;
        let ligand_src = root.join(ligand_file);
        let ligand_sha = sha256_docking_file(&ligand_src)?;
        let expected_ligand = ligand.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
        if ligand_sha != expected_ligand {
            return Err(anyhow!("ligand PDBQT SHA-256 mismatch for {ligand_id}"));
        }
        let ligand_path = scratch.join(format!("{ligand_id}.pdbqt"));
        write_lf_copy(&ligand_src, &ligand_path)?;
        let conf_path = scratch.join(format!("{ligand_id}.conf"));
        let out_path = scratch.join(format!("{ligand_id}_out.pdbqt"));
        let box_cfg = job.get("box").cloned().unwrap_or(Value::Null);
        let vina_cfg = job.get("vina").cloned().unwrap_or(Value::Null);
        let conf = format!(
            "receptor = {}\nligand = {}\ncenter_x = {}\ncenter_y = {}\ncenter_z = {}\nsize_x = {}\nsize_y = {}\nsize_z = {}\ncpu = 1\nseed = {}\nexhaustiveness = {}\nnum_modes = {}\nenergy_range = {}\n",
            vina_config_path(&receptor),
            vina_config_path(&ligand_path),
            num(&box_cfg, "center_x"),
            num(&box_cfg, "center_y"),
            num(&box_cfg, "center_z"),
            num(&box_cfg, "size_x"),
            num(&box_cfg, "size_y"),
            num(&box_cfg, "size_z"),
            seed,
            exhaustiveness,
            vina_cfg.get("num_modes").and_then(|v| v.as_i64()).unwrap_or(9),
            vina_cfg.get("energy_range").and_then(|v| v.as_i64()).unwrap_or(3),
        );
        fs::write(&conf_path, conf)?;
        let output = Command::new(&vina_path)
            .arg("--config")
            .arg(&conf_path)
            .arg("--out")
            .arg(&out_path)
            .arg("--verbosity")
            .arg("0")
            .output()
            .map_err(|e| anyhow!("failed to start AutoDock Vina: {e}"))?;
        if !output.status.success() {
            return Err(anyhow!(
                "AutoDock Vina failed for {ligand_id}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let score = parse_best_score(&fs::read_to_string(&out_path)?)?;
        rows.push(json!({
            "id": ligand_id,
            "name": ligand_name,
            "cid": ligand.get("cid").cloned().unwrap_or(Value::Null),
            "inputSha256": ligand_sha,
            "affinityMilli": (score * 1000.0).round() as i64,
        }));
        progress::set_compute_done((index + 1) as u64);
    }
    let _ = fs::remove_dir_all(&scratch);
    rows.sort_by(|a, b| {
        let left = a.get("affinityMilli").and_then(|v| v.as_i64()).unwrap_or(0);
        let right = b.get("affinityMilli").and_then(|v| v.as_i64()).unwrap_or(0);
        left.cmp(&right).then_with(|| {
            a.get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .cmp(b.get("id").and_then(|v| v.as_str()).unwrap_or(""))
        })
    });
    let best = rows.first().cloned().unwrap_or(Value::Null);
    let best_name = best.get("name").and_then(|v| v.as_str()).unwrap_or("ligand");
    let best_milli = best.get("affinityMilli").and_then(|v| v.as_i64()).unwrap_or(0);
    let pdb_id = job
        .pointer("/receptor/pdbId")
        .and_then(|v| v.as_str())
        .unwrap_or("5U04");
    let mut inputs = vec![json!({
        "file": receptor_file,
        "url": job.pointer("/receptor/url").cloned().unwrap_or(Value::Null),
        "sha256": receptor_sha,
        "license": job.pointer("/receptor/license").cloned().unwrap_or(Value::Null),
    })];
    for ligand in &ligands {
        let file = ligand.get("file").and_then(|v| v.as_str()).unwrap_or("");
        inputs.push(json!({
            "file": Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or(file),
            "url": ligand.get("url").cloned().unwrap_or(Value::Null),
            "sha256": ligand.get("sha256").cloned().unwrap_or(Value::Null),
            "license": ligand.get("license").cloned().unwrap_or(Value::Null),
        }));
    }
    let progress_label = slice.get("progress").and_then(|v| v.as_str()).unwrap_or("");
    progress::begin_hashing_result();
    Ok(finalize(json!({
        "workload": job.get("workload").cloned().unwrap_or(json!("zika-ns5-vina-docking-v1")),
        "researchCause": "neglected-diseases",
        "engine": {
            "name": engine.get("name").cloned().unwrap_or(json!("AutoDock Vina")),
            "version": engine.get("version").cloned().unwrap_or(json!("1.2.5")),
            "license": engine.get("license").cloned().unwrap_or(json!("Apache-2.0")),
            "cpu": 1,
            "seed": seed,
            "exhaustiveness": exhaustiveness,
        },
        "target": {
            "pdb": pdb_id,
            "receptorSha256": receptor_sha,
            "boxMilliAngstrom": box_milli(job.get("box").unwrap_or(&Value::Null)),
        },
        "inputs": inputs,
        "ligands": rows,
        "summary": format!("{} {} · best {:.3} kcal/mol · {}", ligands.len(), if ligands.len() == 1 { "ligand" } else { "ligands" }, best_milli as f64 / 1000.0, best_name),
        "slice": if progress_label.is_empty() { Value::Null } else { json!(progress_label) },
        "inputLabel": if progress_label.is_empty() {
            format!("PDB {pdb_id} + {} ligands", ligands.len())
        } else {
            format!("{progress_label} · PDB {pdb_id} + {} ligands", ligands.len())
        },
    })))
}

/// Fixed one-ligand docking used only when the volunteer asks to test this device.
pub fn run_benchmark_dock(
    data_dir: &Path,
    exhaustiveness: u64,
    seed: i64,
    cancel: &AtomicBool,
) -> Result<Value> {
    if cancel.load(Ordering::Relaxed) {
        return Err(anyhow!("cancelled"));
    }
    let root = docking_root(data_dir)?;
    let job: Value = serde_json::from_str(&fs::read_to_string(root.join("job.json"))?)?;
    let engine: Value = serde_json::from_str(&fs::read_to_string(root.join("engine.json"))?)?;
    let ligands = job
        .get("ligands")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ligand = ligands
        .iter()
        .find(|row| row.get("id").and_then(|v| v.as_str()) == Some("favipiravir"))
        .or_else(|| ligands.first())
        .cloned()
        .ok_or_else(|| anyhow!("docking benchmark ligand is missing"))?;
    let vina_path = ensure_vina(data_dir, &engine)?;
    let receptor_file = job
        .pointer("/receptor/file")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("docking job is missing receptor file"))?;
    let receptor_src = root.join(receptor_file);
    let receptor_sha = sha256_docking_file(&receptor_src)?;
    let expected_receptor = job
        .pointer("/receptor/sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if receptor_sha != expected_receptor {
        return Err(anyhow!("receptor PDBQT SHA-256 mismatch"));
    }
    let ligand_id = ligand.get("id").and_then(|v| v.as_str()).unwrap_or("ligand");
    let ligand_file = ligand
        .get("file")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("ligand {ligand_id} is missing a file"))?;
    let ligand_src = root.join(ligand_file);
    let ligand_sha = sha256_docking_file(&ligand_src)?;
    let expected_ligand = ligand.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
    if ligand_sha != expected_ligand {
        return Err(anyhow!("ligand PDBQT SHA-256 mismatch for {ligand_id}"));
    }

    let scratch = data_dir.join("scratch-device-benchmark");
    fs::create_dir_all(&scratch)?;
    let receptor = scratch.join("receptor.pdbqt");
    write_lf_copy(&receptor_src, &receptor)?;
    let ligand_path = scratch.join(format!("{ligand_id}.pdbqt"));
    write_lf_copy(&ligand_src, &ligand_path)?;
    let conf_path = scratch.join(format!("{ligand_id}.conf"));
    let out_path = scratch.join(format!("{ligand_id}_out.pdbqt"));
    let box_cfg = job.get("box").cloned().unwrap_or(Value::Null);
    let vina_cfg = job.get("vina").cloned().unwrap_or(Value::Null);
    let conf = format!(
        "receptor = {}\nligand = {}\ncenter_x = {}\ncenter_y = {}\ncenter_z = {}\nsize_x = {}\nsize_y = {}\nsize_z = {}\ncpu = 1\nseed = {}\nexhaustiveness = {}\nnum_modes = {}\nenergy_range = {}\n",
        vina_config_path(&receptor),
        vina_config_path(&ligand_path),
        num(&box_cfg, "center_x"),
        num(&box_cfg, "center_y"),
        num(&box_cfg, "center_z"),
        num(&box_cfg, "size_x"),
        num(&box_cfg, "size_y"),
        num(&box_cfg, "size_z"),
        seed,
        exhaustiveness,
        vina_cfg.get("num_modes").and_then(|v| v.as_i64()).unwrap_or(9),
        vina_cfg.get("energy_range").and_then(|v| v.as_i64()).unwrap_or(3),
    );
    fs::write(&conf_path, conf)?;
    crate::power::wait_while_throttled();
    let started = Instant::now();
    let mut child = Command::new(&vina_path)
        .arg("--config")
        .arg(&conf_path)
        .arg("--out")
        .arg(&out_path)
        .arg("--verbosity")
        .arg("0")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("failed to start AutoDock Vina: {e}"))?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_dir_all(&scratch);
            return Err(anyhow!("cancelled"));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let _ = fs::remove_dir_all(&scratch);
                    return Err(anyhow!("AutoDock Vina failed for {ligand_id}"));
                }
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(80)),
            Err(err) => {
                let _ = fs::remove_dir_all(&scratch);
                return Err(anyhow!("AutoDock Vina wait failed: {err}"));
            }
        }
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let score = parse_best_score(&fs::read_to_string(&out_path)?)?;
    let _ = fs::remove_dir_all(&scratch);
    Ok(json!({
        "ligandId": ligand_id,
        "exhaustiveness": exhaustiveness,
        "seed": seed,
        "cpu": 1,
        "elapsedMs": elapsed_ms,
        "affinityMilli": (score * 1000.0).round() as i64,
        "receptorSha256": receptor_sha,
        "ligandSha256": ligand_sha,
    }))
}

fn ligand_batch(job: &Value, slice: &Value) -> Result<Vec<Value>> {
    let all = job
        .get("ligands")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let start = slice.get("ligandStart").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let count = slice
        .get("ligandCount")
        .and_then(|v| v.as_u64())
        .unwrap_or(all.len() as u64) as usize;
    Ok(all.into_iter().skip(start).take(count).collect())
}

pub(crate) fn docking_root(data_dir: &Path) -> Result<PathBuf> {
    let bundled = data_dir.join("projects").join("pale-blue-dot").join("docking");
    if bundled.join("job.json").is_file() {
        return Ok(bundled);
    }
    if let Some(root) = repo_root() {
        let source = root.join("boinc-server").join("docking");
        if source.join("job.json").is_file() {
            return Ok(source);
        }
    }
    if let Some(fixture) = fixture_path("neglected-diseases", "job.json") {
        if let Some(parent) = fixture.parent() {
            return Ok(parent.to_path_buf());
        }
    }
    Err(anyhow!("docking workload assets are missing"))
}

fn platform_key() -> String {
    let arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    if cfg!(windows) {
        "windows-x86_64".into()
    } else if cfg!(target_os = "macos") {
        format!("macos-{arch}")
    } else {
        format!("linux-{arch}")
    }
}

pub(crate) fn ensure_vina(data_dir: &Path, engine: &Value) -> Result<PathBuf> {
    if let Ok(path) = env::var("PBD_VINA_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
    }
    let key = platform_key();
    let binary = engine
        .pointer(&format!("/binaries/{key}"))
        .ok_or_else(|| anyhow!("no AutoDock Vina binary for {key}"))?;
    let file = binary
        .get("file")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Vina binary file name missing"))?;
    let expected = binary
        .get("sha256")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Vina binary SHA-256 missing"))?;
    let url = binary
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Vina binary URL missing"))?;
    let dest = data_dir.join("engines").join("autodock-vina").join(file);
    if dest.is_file() && sha256_hex(&fs::read(&dest)?) == expected {
        make_executable(&dest)?;
        return Ok(dest);
    }
    progress::begin_download(file, None);
    let bytes = fetch_buffer(url)?;
    let digest = sha256_hex(&bytes);
    if digest != expected {
        return Err(anyhow!("AutoDock Vina SHA-256 mismatch: got {digest}"));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = dest.with_extension("tmp");
    fs::write(&tmp, &bytes)?;
    fs::rename(&tmp, &dest)?;
    make_executable(&dest)?;
    Ok(dest)
}

fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms)?;
    }
    let _ = path;
    Ok(())
}

pub(crate) fn vina_config_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn lf_bytes(path: &Path) -> Result<Vec<u8>> {
    let text = fs::read_to_string(path)?.replace("\r\n", "\n");
    Ok(text.into_bytes())
}

pub(crate) fn sha256_docking_file(path: &Path) -> Result<String> {
    Ok(sha256_hex(&lf_bytes(path)?))
}

pub(crate) fn write_lf_copy(src: &Path, dest: &Path) -> Result<()> {
    fs::write(dest, lf_bytes(src)?)?;
    Ok(())
}

pub(crate) fn parse_best_score(text: &str) -> Result<f64> {
    for line in text.lines() {
        if line.starts_with("REMARK VINA RESULT") {
            let score = line
                .split_whitespace()
                .nth(3)
                .ok_or_else(|| anyhow!("could not parse Vina score"))?
                .parse::<f64>()?;
            return Ok(score);
        }
    }
    Err(anyhow!("Vina output is missing REMARK VINA RESULT"))
}

pub(crate) fn num(value: &Value, key: &str) -> String {
    value
        .get(key)
        .map(|v| v.to_string())
        .unwrap_or_else(|| "0".into())
}

fn box_milli(box_cfg: &Value) -> Value {
    json!({
        "centerX": milli_angstrom(box_cfg, "center_x"),
        "centerY": milli_angstrom(box_cfg, "center_y"),
        "centerZ": milli_angstrom(box_cfg, "center_z"),
        "sizeX": milli_angstrom(box_cfg, "size_x"),
        "sizeY": milli_angstrom(box_cfg, "size_y"),
        "sizeZ": milli_angstrom(box_cfg, "size_z"),
        "site": box_cfg.get("site").cloned().unwrap_or(Value::Null),
    })
}

fn milli_angstrom(box_cfg: &Value, key: &str) -> i64 {
    (box_cfg.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0) * 1000.0).round() as i64
}
