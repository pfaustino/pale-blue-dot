"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset, extractZipEntry } = require("../lib/datasets");
const { milli, finalize, fixturePath } = require("./common");

const ZIP_URL = "https://ndownloader.figshare.com/files/38521619";
const ZIP_SHA = "d4c64660e9e1fa45c82bd8868a96ec10162195eed69636445972c05550d8d0d6";
const ZIP_URL_2025 = "https://ndownloader.figshare.com/files/64391379";

function fixture(name) {
  return fixturePath("clean-energy", name);
}

function num(v) {
  if (v == null || v === "na" || v === "NaN") return null;
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}

function loadMaterials(filePath, isZip, zipEntry) {
  let text;
  if (isZip) {
    text = extractZipEntry(filePath, zipEntry || "jdft_3d-12-12-2022.json").toString("utf8");
  } else {
    text = fs.readFileSync(filePath, "utf8");
  }
  text = text.replace(/\bNaN\b/g, "null");
  return JSON.parse(text);
}

function liCoordination(mat) {
  const atoms = mat.atoms;
  if (!atoms || !atoms.coords || !atoms.elements) return { coord: 0, minLiLi: 0 };
  const coords = atoms.coords;
  const els = atoms.elements;
  const li = [];
  for (let i = 0; i < els.length; i++) if (els[i] === "Li") li.push(i);
  if (!li.length) return { coord: 0, minLiLi: 0 };
  // coords are Cartesian when atoms.cartesian is true.
  let coordSum = 0;
  let minLiLi = Infinity;
  for (const i of li) {
    let c = 0;
    for (let j = 0; j < els.length; j++) {
      if (i === j) continue;
      const dx = coords[i][0] - coords[j][0];
      const dy = coords[i][1] - coords[j][1];
      const dz = coords[i][2] - coords[j][2];
      const r = Math.sqrt(dx * dx + dy * dy + dz * dz);
      if (els[j] !== "Li" && r > 0.1 && r < 3.0) c++;
      if (els[j] === "Li" && r > 0.1 && r < minLiLi) minLiLi = r;
    }
    coordSum += c;
  }
  return { coord: coordSum / li.length, minLiLi: Number.isFinite(minLiLi) ? minLiLi : 0 };
}

async function run(unit, ctx) {
  const job = await prepareWebgpuJob(unit, ctx.dataDir, Boolean(ctx.offline));
  const out = require("../lib/cause-kernels").cleanEnergyKernel(job.inputBuffer, job.params);
  return finishWebgpuJob(job.prepared, out);
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadClean(unit, dataDir, offline);
  const inputBuffer = new Int32Array(loaded.slice.length * 4);
  loaded.slice.forEach((mat, i) => {
    const ehull = num(mat.ehull);
    const gap = num(mat.mbj_bandgap) != null ? num(mat.mbj_bandgap) : num(mat.optb88vdw_bandgap);
    const slme = num(mat.slme);
    const hasLi = /Li/.test(mat.formula || "");
    const anion = /[OSFPCl]/.test(mat.formula || "");
    inputBuffer[i * 4] = ehull == null ? -1 : Math.round(ehull * 1e6);
    inputBuffer[i * 4 + 1] = gap == null ? -1 : Math.round(gap * 1000);
    inputBuffer[i * 4 + 2] = slme == null ? 0 : Math.round(slme * 1000);
    inputBuffer[i * 4 + 3] = hasLi && anion ? 1 : 0;
  });
  return {
    shaderId: "clean-energy-battery",
    inputBuffer,
    outputLength: loaded.slice.length * 3,
    params: new Uint32Array([loaded.slice.length, 0, 0, 0, 0, 0, 0, 0]),
    workgroupCount: Math.max(1, Math.ceil(loaded.slice.length / 64)),
    prepared: loaded,
  };
}

function finishWebgpuJob(prepared, out) {
  let liBattery = 0;
  let stable = 0;
  const electrolytes = [];
  const pv = [];
  prepared.slice.forEach((mat, i) => {
    if ((inputFlags(mat) & 1) !== 0) liBattery++;
    if (out[i * 3 + 2]) stable++;
    if (out[i * 3]) {
      const geo = liCoordination(mat);
      electrolytes.push({
        jid: mat.jid,
        formula: mat.formula || "",
        ehullMicroEv: Math.round(num(mat.ehull) * 1e6),
        bandgapMilliEv: Math.round((num(mat.mbj_bandgap) != null ? num(mat.mbj_bandgap) : num(mat.optb88vdw_bandgap)) * 1000),
        liCoordinationMilli: milli(geo.coord, 1000),
        liLiMinDistanceMilliAng: milli(geo.minLiLi, 1000),
        spacegroup: mat.spg_symbol || null,
        cartesian: Boolean(mat.atoms && mat.atoms.cartesian),
      });
    }
    if (out[i * 3 + 1] > 0) {
      pv.push({
        jid: mat.jid,
        formula: mat.formula || "",
        slmeMilliPct: out[i * 3 + 1],
        bandgapMilliEv: Math.round((num(mat.mbj_bandgap) != null ? num(mat.mbj_bandgap) : num(mat.optb88vdw_bandgap) || 0) * 1000),
      });
    }
  });
  electrolytes.sort((a, b) => b.bandgapMilliEv - a.bandgapMilliEv || a.jid.localeCompare(b.jid));
  pv.sort((a, b) => b.slmeMilliPct - a.slmeMilliPct || a.jid.localeCompare(b.jid));
  return finalize({
    workload: "jarvis-clean-energy-screen-v1",
    researchCause: "clean-energy",
    dataset: prepared.dataset,
    inputs: prepared.inputs,
    slice: { startJid: prepared.slice[0] ? prepared.slice[0].jid : null, endJid: prepared.slice.length ? prepared.slice[prepared.slice.length - 1].jid : null },
    counts: {
      materials: prepared.slice.length,
      liBatteryRelevant: liBattery,
      stable,
      electrolyteLike: electrolytes.length,
    },
    electrolyteCandidates: electrolytes.slice(0, 20),
    pvCandidates: pv.slice(0, 10),
    summary: electrolytes.length + " solid-electrolyte candidates",
    sliceProgress: prepared.sliceProgress,
    pass: prepared.pass,
    inputLabel: prepared.inputLabel,
  });
}

function inputFlags(mat) {
  const hasLi = /Li/.test(mat.formula || "");
  const anion = /[OSFPCl]/.test(mat.formula || "");
  return hasLi && anion ? 1 : 0;
}

async function loadClean(unit, dataDir, offline) {
  const ctx = { dataDir, offline, progress() {}, paused() { return false; }, async waitWhilePaused() {} };
  ctx.progress("Downloading real dataset from NIST JARVIS-DFT", 10);
  const snapshot = (unit.slice && unit.slice.snapshot) || "jdft_3d-12-12-2022";
  const zipUrl = (unit.slice && unit.slice.url) || (snapshot.indexOf("2025") >= 0 ? ZIP_URL_2025 : ZIP_URL);
  const zipEntry = (unit.slice && unit.slice.zipEntry) || snapshot + ".json";
  const zip = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "clean-energy",
    fileName: ctx.offline ? "jarvis-sample.json" : snapshot + ".json.zip",
    url: zipUrl,
    expectedSha256: ctx.offline || snapshot.indexOf("2025") >= 0 ? null : ZIP_SHA,
    license: "NIST / US Government work, public domain",
    source: "NIST JARVIS-DFT",
    offline: ctx.offline,
    fixturePath: fixture("jarvis-sample.json"),
    onProgress: (msg) => ctx.progress(msg, 20),
  });
  ctx.progress("Screening JARVIS materials for stability, gap, and SLME", 45);
  const materials = loadMaterials(zip.path, !ctx.offline && zip.path.endsWith(".zip"), zipEntry);
  materials.sort((a, b) => String(a.jid).localeCompare(String(b.jid)));
  const start = unit.slice && unit.slice.start != null ? unit.slice.start : 0;
  const end = unit.slice && unit.slice.end != null ? unit.slice.end : start + (ctx.offline ? 4 : 2000);
  const slice = materials.slice(start, Math.min(end, materials.length));
  let liBattery = 0;
  let stable = 0;
  const electrolytes = [];
  const pv = [];
  for (const m of slice) {
    if (ctx.paused && ctx.paused()) await ctx.waitWhilePaused();
    const formula = m.formula || "";
    const ehull = num(m.ehull);
    const gap = num(m.mbj_bandgap) != null ? num(m.mbj_bandgap) : num(m.optb88vdw_bandgap);
    const slme = num(m.slme);
    const hasLi = /Li/.test(formula);
    const anion = /[OSFPCl]/.test(formula);
    if (hasLi && anion) liBattery++;
    if (ehull != null && ehull <= 0.05) stable++;
    if (hasLi && ehull != null && ehull <= 0.01 && gap != null && gap >= 3) {
      const geo = liCoordination(m);
      electrolytes.push({
        jid: m.jid,
        formula,
        ehullMicroEv: milli(ehull, 1e6),
        bandgapMilliEv: milli(gap, 1000),
        liCoordinationMilli: milli(geo.coord, 1000),
        liLiMinDistanceMilliAng: milli(geo.minLiLi, 1000),
        spacegroup: m.spg_symbol || null,
        cartesian: Boolean(m.atoms && m.atoms.cartesian),
      });
    }
    if (ehull != null && ehull <= 0.05 && slme != null) {
      pv.push({
        jid: m.jid,
        formula,
        slmeMilliPct: milli(slme, 1000),
        bandgapMilliEv: gap == null ? null : milli(gap, 1000),
      });
    }
  }
  return {
    slice,
    inputs: [{ file: path.basename(zip.path), url: zip.url, sha256: zip.sha256 }],
    dataset: {
      name: "JARVIS-DFT 3D",
      snapshot: (unit.slice && unit.slice.snapshot) || "jdft_3d-12-12-2022",
      zipSha256: zip.sha256,
      license: "NIST / US Government work, public domain",
      note: "atoms.coords are Cartesian when atoms.cartesian is true",
    },
    sliceProgress: unit.slice ? unit.slice.progress : null,
    pass: unit.slice && unit.slice.pass ? unit.slice.pass : "screen",
    inputLabel: (unit.slice && unit.slice.progress ? unit.slice.progress : "JARVIS-DFT batch") + (slice[0] ? " · " + slice[0].jid : ""),
  };
}

module.exports = { run, loadMaterials, liCoordination, prepareWebgpuJob, finishWebgpuJob };
