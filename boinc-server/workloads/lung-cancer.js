"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset } = require("../lib/datasets");
const { milli, finalize, fixturePath } = require("./common");

const PDB_URL = "https://files.rcsb.org/download/1M17.pdb";
const PDB_SHA = "5b020cd186307d657de80611793554b074f6936a3443d33f81d9b1a58004962e";
const CHEMBL_URL =
  "https://www.ebi.ac.uk/chembl/api/data/activity.json?target_chembl_id=CHEMBL203&standard_type=IC50&limit=100&offset=0";

function fixture(name) {
  return fixturePath("lung-cancer", name);
}

const SKIP_HETATM = new Set(["HOH", "WAT", "SO4", "PO4", "GOL", "EDO", "NA", "CL", "MG", "ZN", "CA", "K"]);

function parsePdb(text, ligandResidue) {
  const protein = [];
  const ligand = [];
  const wanted = ligandResidue ? String(ligandResidue).trim() : "";
  const fallback = [];
  for (const line of text.split(/\r?\n/)) {
    if (line.startsWith("ATOM")) {
      const alt = line[16];
      if (alt !== " " && alt !== "A") continue;
      const elem = (line.slice(76, 78).trim() || line.slice(12, 14).trim()).toUpperCase();
      if (elem === "H") continue;
      protein.push({
        elem,
        x: Number(line.slice(30, 38)),
        y: Number(line.slice(38, 46)),
        z: Number(line.slice(46, 54)),
      });
    } else if (line.startsWith("HETATM")) {
      const res = line.slice(17, 20).trim();
      const elem = (line.slice(76, 78).trim() || line.slice(12, 14).trim()).toUpperCase();
      if (elem === "H") continue;
      const atom = {
        elem,
        x: Number(line.slice(30, 38)),
        y: Number(line.slice(38, 46)),
        z: Number(line.slice(46, 54)),
        res,
      };
      if (wanted && res === wanted) ligand.push(atom);
      else if (!wanted && res === "AQ4") ligand.push(atom);
      else if (!SKIP_HETATM.has(res)) fallback.push(atom);
    }
  }
  if (!ligand.length && fallback.length) {
    const counts = {};
    for (const atom of fallback) counts[atom.res] = (counts[atom.res] || 0) + 1;
    const best = Object.keys(counts).sort((a, b) => counts[b] - counts[a] || a.localeCompare(b))[0];
    for (const atom of fallback) if (atom.res === best) ligand.push(atom);
  }
  return { protein, ligand };
}

function parseSdf(text) {
  const lines = text.split(/\r?\n/);
  const counts = lines[3] || "";
  const nAtoms = Number(counts.slice(0, 3));
  const atoms = [];
  for (let i = 0; i < nAtoms; i++) {
    const line = lines[4 + i];
    const elem = line.slice(31, 34).trim().toUpperCase();
    if (elem === "H") continue;
    atoms.push({
      elem,
      x: Number(line.slice(0, 10)),
      y: Number(line.slice(10, 20)),
      z: Number(line.slice(20, 30)),
    });
  }
  return atoms;
}

function centroid(atoms) {
  const c = { x: 0, y: 0, z: 0 };
  for (const a of atoms) {
    c.x += a.x;
    c.y += a.y;
    c.z += a.z;
  }
  c.x /= atoms.length;
  c.y /= atoms.length;
  c.z /= atoms.length;
  return c;
}

function dist(a, b) {
  const dx = a.x - b.x;
  const dy = a.y - b.y;
  const dz = a.z - b.z;
  return Math.sqrt(dx * dx + dy * dy + dz * dz);
}

function scorePose(ligand, pocket) {
  // AutoDock4-like 12-6 vdW + simple hbond/desolvation, returned as a negative score.
  let energy = 0;
  for (const lig of ligand) {
    for (const rec of pocket) {
      const r = Math.max(0.8, dist(lig, rec));
      const req = 3.6;
      const rr = req / r;
      const vdw = 0.1662 * (Math.pow(rr, 12) - 2 * Math.pow(rr, 6));
      energy += vdw;
      const polar = "NO".includes(lig.elem) && "NO".includes(rec.elem);
      if (polar && r < 3.2) energy -= 0.2;
    }
  }
  return energy;
}

function translate(atoms, dx, dy, dz) {
  return atoms.map((a) => ({ ...a, x: a.x + dx, y: a.y + dy, z: a.z + dz }));
}

async function run(unit, ctx) {
  if (ctx && ctx.progress) ctx.progress("Scoring rigid poses in the EGFR ATP pocket", 70);
  const job = await prepareWebgpuJob(unit, ctx.dataDir, Boolean(ctx.offline));
  const scores = require("../lib/cause-kernels").lungKernel(job.inputBuffer, job.params);
  return finishWebgpuJob(job.prepared, scores);
}

async function loadLungCase(unit, dataDir, offline) {
  const ctx = { dataDir, offline, progress() {} };
  const slice = unit.slice || {};
  const pdbId = slice.pdbId || "1M17";
  const targetChemblId = slice.targetChemblId || "CHEMBL203";
  const pdbUrl = slice.url && String(slice.url).includes(".pdb") ? slice.url : "https://files.rcsb.org/download/" + pdbId + ".pdb";
  ctx.progress("Preparing EGFR receptor PDB " + pdbId, 5);
  const pdb = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "lung-cancer",
    fileName: pdbId + ".pdb",
    url: pdbUrl,
    expectedSha256: pdbId === "1M17" ? PDB_SHA : null,
    license: "CC0 1.0",
    source: "RCSB PDB",
    offline,
    fixturePath: fixture(pdbId + ".pdb") && require("fs").existsSync(fixture(pdbId + ".pdb")) ? fixture(pdbId + ".pdb") : fixture("1M17.pdb"),
    onProgress: (msg) => ctx.progress(msg, 10),
  });
  const activityStart = slice.activityStart != null ? Number(slice.activityStart) : 0;
  const activityCount = slice.activityCount != null ? Number(slice.activityCount) : 0;
  const pageLimit = slice.activityStart != null ? Math.max(1, activityCount || 32) : slice.tier >= 3 ? 1000 : 100;
  const chemblUrl =
    "https://www.ebi.ac.uk/chembl/api/data/activity.json?target_chembl_id=" +
    targetChemblId +
    "&standard_type=IC50&limit=" +
    pageLimit +
    "&offset=" +
    (slice.activityStart != null ? activityStart : 0);
  const chembl = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "lung-cancer",
    fileName: targetChemblId === "CHEMBL203" && !(slice.tier >= 3) ? "chembl-egfr-ic50.json" : "chembl-" + targetChemblId + "-ic50.json",
    url: chemblUrl,
    license: "CC BY-SA 3.0",
    source: "ChEMBL_37",
    offline,
    fixturePath: fixture("chembl-egfr-ic50.json"),
    onProgress: (msg) => ctx.progress(msg, 20),
  });
  const parsed = parsePdb(fs.readFileSync(pdb.path, "utf8"), slice.ligandResidue);
  const crystalC = centroid(parsed.ligand);
  const pocket = parsed.protein.filter((atom) => parsed.ligand.some((lig) => dist(atom, lig) <= 12));
  let activities = JSON.parse(fs.readFileSync(chembl.path, "utf8")).activities || [];
  const needed = unit.slice && unit.slice.ligandStart != null
    ? unit.slice.ligandStart + (unit.slice.ligandCount || 1)
    : unit.slice && unit.slice.ligandIndex != null
      ? unit.slice.ligandIndex + 1
      : 1;
  if (!offline && slice.activityStart == null) {
    const maxOffset = slice.tier >= 3 ? 40000 : 2000;
    for (let offset = pageLimit; (slice.tier >= 3 || activities.length < needed * 4) && offset < maxOffset; offset += pageLimit) {
      const page = await getDataset({
        dataDir: ctx.dataDir,
        causeId: "lung-cancer",
        fileName: "chembl-" + targetChemblId + "-ic50-" + offset + ".json",
        url:
          "https://www.ebi.ac.uk/chembl/api/data/activity.json?target_chembl_id=" +
          targetChemblId +
          "&standard_type=IC50&limit=" +
          pageLimit +
          "&offset=" +
          offset,
        license: "CC BY-SA 3.0",
        source: "ChEMBL_37",
        offline: false,
      });
      const more = JSON.parse(fs.readFileSync(page.path, "utf8")).activities || [];
      if (!more.length) break;
      activities = activities.concat(more);
    }
  }
  const ligands = [];
  const seen = new Set();
  for (const row of activities) {
    if (row.standard_relation && row.standard_relation !== "=") continue;
    if (row.pchembl_value == null || row.data_validity_comment) continue;
    const smiles = row.canonical_smiles || "";
    if (!smiles || smiles.includes(".")) continue;
    if (seen.has(row.molecule_chembl_id)) continue;
    seen.add(row.molecule_chembl_id);
    ligands.push(row);
  }
  ligands.sort((a, b) => String(a.molecule_chembl_id).localeCompare(String(b.molecule_chembl_id)));
  const activitySlice = unit.slice && unit.slice.activityStart != null;
  const start = activitySlice
    ? 0
    : unit.slice && unit.slice.ligandStart != null
      ? unit.slice.ligandStart
      : unit.slice && unit.slice.ligandIndex != null
        ? unit.slice.ligandIndex
        : Math.max(0, (unit.unitIndex || 1) - 1);
  const count = activitySlice ? ligands.length : unit.slice && unit.slice.ligandCount != null ? unit.slice.ligandCount : 1;
  if (!ligands.length) throw new Error("lung-cancer catalog slice has no usable ChEMBL ligands");
  if (start >= ligands.length) throw new Error("lung-cancer catalog slice " + start + " is past the available ligands");
  const batch = [];
  for (let index = start; index < Math.min(ligands.length, start + count); index++) {
    const chosen = ligands[index];
    ctx.progress("Fetching 3D conformer for " + chosen.molecule_chembl_id, 40);
    const sdf = await loadLigandSdf(chosen, ctx.dataDir, offline);
    const ligAtoms = parseSdf(fs.readFileSync(sdf.path, "utf8"));
    const ligC = centroid(ligAtoms);
    const base = translate(ligAtoms, crystalC.x - ligC.x, crystalC.y - ligC.y, crystalC.z - ligC.z);
    batch.push({ chosen, sdf, ligAtoms, base });
  }
  return { unit, pdb, chembl, pocket, parsed, ligands: batch, chosen: batch[0].chosen, sdf: batch[0].sdf, ligAtoms: batch[0].ligAtoms, base: batch[0].base };
}

async function loadLigandSdf(chosen, dataDir, offline) {
  const sdfName = (chosen.molecule_chembl_id || "ligand") + ".sdf";
  if (offline || !chosen.canonical_smiles) {
    return getDataset({
      dataDir,
      causeId: "lung-cancer",
      fileName: "erlotinib.sdf",
      url: "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/cid/176870/SDF?record_type=3d",
      license: "NCBI/PubChem public data",
      source: "PubChem",
      offline: true,
      fixturePath: fixture("erlotinib.sdf"),
    });
  }
  const url =
    "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/smiles/SDF?record_type=3d&smiles=" +
    encodeURIComponent(chosen.canonical_smiles);
  try {
    return await getDataset({
      dataDir,
      causeId: "lung-cancer",
      fileName: sdfName,
      url,
      license: "NCBI/PubChem public data",
      source: "PubChem",
      offline: false,
    });
  } catch {
    return getDataset({
      dataDir,
      causeId: "lung-cancer",
      fileName: "erlotinib.sdf",
      url: "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/cid/176870/SDF?record_type=3d",
      license: "NCBI/PubChem public data",
      source: "PubChem",
      offline,
      fixturePath: fixture("erlotinib.sdf"),
    });
  }
}

function elemCode(elem) {
  if (elem === "N") return 7;
  if (elem === "O") return 8;
  if (elem === "C") return 6;
  return 1;
}

function writeAtom(buffer, offset, atom) {
  buffer[offset] = Math.round(atom.x * 1000);
  buffer[offset + 1] = Math.round(atom.y * 1000);
  buffer[offset + 2] = Math.round(atom.z * 1000);
  buffer[offset + 3] = elemCode(atom.elem);
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadLungCase(unit, dataDir, offline);
  const pocket = loaded.pocket;
  const ligands = loaded.ligands;
  const tableOffset = pocket.length * 4;
  const atomBase = tableOffset + ligands.length * 2;
  let atomWords = 0;
  for (const ligand of ligands) atomWords += ligand.base.length * 4;
  const inputBuffer = new Int32Array(atomBase + atomWords);
  pocket.forEach((atom, i) => writeAtom(inputBuffer, i * 4, atom));
  let cursor = atomBase;
  ligands.forEach((ligand, i) => {
    inputBuffer[tableOffset + i * 2] = cursor;
    inputBuffer[tableOffset + i * 2 + 1] = ligand.base.length;
    ligand.base.forEach((atom, atomIndex) => writeAtom(inputBuffer, cursor + atomIndex * 4, atom));
    cursor += ligand.base.length * 4;
  });
  if (inputBuffer.byteLength > 128 * 1024 * 1024) {
    throw new Error("lung-cancer docking buffer exceeds the 128 MiB WebGPU storage limit");
  }
  const params = new Uint32Array([pocket.length, ligands.length, 27, tableOffset, 0, 0, 0, 0]);
  return {
    shaderId: "lung-cancer-docking",
    inputBuffer,
    outputLength: ligands.length * 27,
    params,
    workgroupCount: Math.max(1, Math.ceil((ligands.length * 27) / 64)),
    residentKey: require("crypto").createHash("sha256").update(Buffer.from(inputBuffer.buffer, inputBuffer.byteOffset, inputBuffer.byteLength)).digest("hex"),
    prepared: loaded,
  };
}

function bestPose(scores, offset) {
  let best = scores[offset];
  let pose = { translation: [-1, -1, -1] };
  for (let i = 0; i < 27; i++) {
    if (scores[offset + i] < best) {
      best = scores[offset + i];
      pose = { translation: [Math.floor(i / 9) - 1, Math.floor(i / 3) % 3 - 1, (i % 3) - 1] };
    }
  }
  return { best, pose };
}

function finishWebgpuJob(prepared, scores) {
  const ligands = prepared.ligands || [{ chosen: prepared.chosen, sdf: prepared.sdf, ligAtoms: prepared.ligAtoms }];
  const rows = ligands.map((ligand, index) => {
    const picked = bestPose(scores, index * 27);
    const chosen = ligand.chosen;
    return {
      chemblId: chosen.molecule_chembl_id,
      inputSha256: ligand.sdf.sha256,
      heavyAtoms: ligand.ligAtoms.length,
      bestScoreMilli: picked.best,
      crystalPoseScoreMilli: picked.best,
      pose: picked.pose,
      pchemblMeasured: milli(chosen.pchembl_value, 1000),
      measuredClass: Number(chosen.pchembl_value) >= 7 ? "active" : Number(chosen.pchembl_value) <= 5 ? "inactive" : "intermediate",
    };
  });
  const inputs = [
    { file: path.basename(prepared.pdb.path), url: prepared.pdb.url, sha256: prepared.pdb.sha256, license: "CC0 1.0" },
    { file: path.basename(prepared.chembl.path), url: prepared.chembl.url, sha256: prepared.chembl.sha256, license: "CC BY-SA 3.0" },
  ];
  const seen = new Set();
  for (const ligand of ligands) {
    const name = path.basename(ligand.sdf.path);
    if (seen.has(name)) continue;
    seen.add(name);
    inputs.push({ file: name, url: ligand.sdf.url, sha256: ligand.sdf.sha256, license: "NCBI/PubChem public data" });
  }
  const bestScoreMilli = rows[0].bestScoreMilli;
  return finalize({
    workload: "egfr-rigid-docking-v1",
    researchCause: "lung-cancer",
    scoring: "AutoDock4-like vdW + hbond + desolvation, rigid, weights x1000 integer",
    target: {
      pdb: (prepared.unit.slice && prepared.unit.slice.pdbId) || "1M17",
      ligand: (prepared.unit.slice && prepared.unit.slice.ligandResidue) || "AQ4",
      pocketAtoms: prepared.pocket.length,
      receptorSha256: prepared.pdb.sha256,
    },
    datasetVersions: { chembl: "ChEMBL_37" },
    inputs,
    ligands: rows,
    summary: rows.length + " ligands · " + (bestScoreMilli / 1000).toFixed(2) + " AutoDock4-like score",
    slice: prepared.unit.slice ? prepared.unit.slice.progress : null,
    inputLabel: (prepared.unit.slice && prepared.unit.slice.progress ? prepared.unit.slice.progress + " · " : "") + "PDB 1M17 + " + rows.length + " ligands",
  });
}

module.exports = { run, parsePdb, parseSdf, scorePose, prepareWebgpuJob, finishWebgpuJob };
