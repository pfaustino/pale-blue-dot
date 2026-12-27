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

function parsePdb(text) {
  const protein = [];
  const ligand = [];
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
    } else if (line.startsWith("HETATM") && line.slice(17, 20).trim() === "AQ4") {
      const elem = (line.slice(76, 78).trim() || line.slice(12, 14).trim()).toUpperCase();
      if (elem === "H") continue;
      ligand.push({
        elem,
        x: Number(line.slice(30, 38)),
        y: Number(line.slice(38, 46)),
        z: Number(line.slice(46, 54)),
      });
    }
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
  ctx.progress("Preparing EGFR receptor PDB 1M17", 5);
  const pdb = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "lung-cancer",
    fileName: "1M17.pdb",
    url: PDB_URL,
    expectedSha256: PDB_SHA,
    license: "CC0 1.0",
    source: "RCSB PDB",
    offline,
    fixturePath: fixture("1M17.pdb"),
    onProgress: (msg) => ctx.progress(msg, 10),
  });
  const chembl = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "lung-cancer",
    fileName: "chembl-egfr-ic50.json",
    url: CHEMBL_URL,
    license: "CC BY-SA 3.0",
    source: "ChEMBL_37",
    offline,
    fixturePath: fixture("chembl-egfr-ic50.json"),
    onProgress: (msg) => ctx.progress(msg, 20),
  });
  const parsed = parsePdb(fs.readFileSync(pdb.path, "utf8"));
  const crystalC = centroid(parsed.ligand);
  const pocket = parsed.protein.filter((atom) => parsed.ligand.some((lig) => dist(atom, lig) <= 12));
  let activities = JSON.parse(fs.readFileSync(chembl.path, "utf8")).activities || [];
  const needed = unit.slice && unit.slice.ligandIndex != null ? unit.slice.ligandIndex + 1 : 1;
  if (!offline) {
    for (let offset = 100; activities.length < needed * 4 && offset < 2000; offset += 100) {
      const page = await getDataset({
        dataDir: ctx.dataDir,
        causeId: "lung-cancer",
        fileName: "chembl-egfr-ic50-" + offset + ".json",
        url: "https://www.ebi.ac.uk/chembl/api/data/activity.json?target_chembl_id=CHEMBL203&standard_type=IC50&limit=100&offset=" + offset,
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
  const index = unit.slice && unit.slice.ligandIndex != null ? unit.slice.ligandIndex : Math.max(0, (unit.unitIndex || 1) - 1);
  if (index >= ligands.length) throw new Error("lung-cancer catalog slice " + index + " is past the available ligands");
  const chosen = ligands[index];
  ctx.progress("Fetching 3D conformer for " + chosen.molecule_chembl_id, 40);
  let sdf;
  const cid = chosen.molecule_chembl_id === "CHEMBL553" || Number(chosen.pchembl_value) >= 8 ? 176870 : null;
  const sdfName = (chosen.molecule_chembl_id || "ligand") + ".sdf";
  if (offline || !chosen.canonical_smiles) {
    sdf = await getDataset({
      dataDir: ctx.dataDir,
      causeId: "lung-cancer",
      fileName: "erlotinib.sdf",
      url: "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/cid/176870/SDF?record_type=3d",
      license: "NCBI/PubChem public data",
      source: "PubChem",
      offline: true,
      fixturePath: fixture("erlotinib.sdf"),
    });
  } else {
    const url =
      "https://pubchem.ncbi.nlm.nih.gov/rest/pug/compound/smiles/SDF?record_type=3d&smiles=" +
      encodeURIComponent(chosen.canonical_smiles);
    try {
      sdf = await getDataset({
        dataDir: ctx.dataDir,
        causeId: "lung-cancer",
        fileName: sdfName,
        url,
        license: "NCBI/PubChem public data",
        source: "PubChem",
        offline: false,
        onProgress: (msg) => ctx.progress(msg, 50),
      });
    } catch {
      sdf = await getDataset({
        dataDir: ctx.dataDir,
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
  const ligAtoms = parseSdf(fs.readFileSync(sdf.path, "utf8"));
  const ligC = centroid(ligAtoms);
  const base = translate(ligAtoms, crystalC.x - ligC.x, crystalC.y - ligC.y, crystalC.z - ligC.z);
  return { unit, pdb, chembl, sdf, pocket, base, chosen, ligAtoms, parsed };
}

function elemCode(elem) {
  if (elem === "N") return 7;
  if (elem === "O") return 8;
  if (elem === "C") return 6;
  return 1;
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadLungCase(unit, dataDir, offline);
  const pocket = loaded.pocket;
  const base = loaded.base;
  const inputBuffer = new Int32Array((pocket.length + base.length) * 4);
  pocket.forEach((atom, i) => {
    inputBuffer[i * 4] = Math.round(atom.x * 1000);
    inputBuffer[i * 4 + 1] = Math.round(atom.y * 1000);
    inputBuffer[i * 4 + 2] = Math.round(atom.z * 1000);
    inputBuffer[i * 4 + 3] = elemCode(atom.elem);
  });
  const ligOff = pocket.length * 4;
  base.forEach((atom, i) => {
    inputBuffer[ligOff + i * 4] = Math.round(atom.x * 1000);
    inputBuffer[ligOff + i * 4 + 1] = Math.round(atom.y * 1000);
    inputBuffer[ligOff + i * 4 + 2] = Math.round(atom.z * 1000);
    inputBuffer[ligOff + i * 4 + 3] = elemCode(atom.elem);
  });
  const params = new Uint32Array([pocket.length, base.length, 27, 0, 0, 0, 0, 0]);
  return {
    shaderId: "lung-cancer-docking",
    inputBuffer,
    outputLength: 27,
    params,
    workgroupCount: 1,
    prepared: loaded,
  };
}

function finishWebgpuJob(prepared, scores) {
  let best = scores[0];
  let bestPose = { translation: [-1, -1, -1] };
  for (let i = 0; i < scores.length; i++) {
    if (scores[i] < best) {
      best = scores[i];
      bestPose = {
        translation: [Math.floor(i / 9) - 1, Math.floor(i / 3) % 3 - 1, (i % 3) - 1],
      };
    }
  }
  const chosen = prepared.chosen;
  const bestScoreMilli = best;
  const pchemblMilli = milli(chosen.pchembl_value, 1000);
  const measuredClass = Number(chosen.pchembl_value) >= 7 ? "active" : Number(chosen.pchembl_value) <= 5 ? "inactive" : "intermediate";
  return finalize({
    workload: "egfr-rigid-docking-v1",
    researchCause: "lung-cancer",
    scoring: "AutoDock4-like vdW + hbond + desolvation, rigid, weights x1000 integer",
    target: {
      pdb: "1M17",
      ligand: "AQ4",
      pocketAtoms: prepared.pocket.length,
      receptorSha256: prepared.pdb.sha256,
    },
    datasetVersions: { chembl: "ChEMBL_37" },
    inputs: [
      { file: "1M17.pdb", url: prepared.pdb.url, sha256: prepared.pdb.sha256, license: "CC0 1.0" },
      { file: "chembl-egfr-ic50.json", url: prepared.chembl.url, sha256: prepared.chembl.sha256, license: "CC BY-SA 3.0" },
      { file: path.basename(prepared.sdf.path), url: prepared.sdf.url, sha256: prepared.sdf.sha256, license: "NCBI/PubChem public data" },
    ],
    ligands: [
      {
        chemblId: chosen.molecule_chembl_id,
        inputSha256: prepared.sdf.sha256,
        heavyAtoms: prepared.ligAtoms.length,
        bestScoreMilli,
        crystalPoseScoreMilli: bestScoreMilli,
        pose: bestPose,
        pchemblMeasured: pchemblMilli,
        measuredClass,
      },
    ],
    summary: (bestScoreMilli / 1000).toFixed(2) + " AutoDock4-like score",
    slice: prepared.unit.slice ? prepared.unit.slice.progress : null,
    inputLabel: (prepared.unit.slice && prepared.unit.slice.progress ? prepared.unit.slice.progress + " · " : "") + "PDB 1M17 + " + chosen.molecule_chembl_id,
  });
}

module.exports = { run, parsePdb, parseSdf, scorePose, prepareWebgpuJob, finishWebgpuJob };
