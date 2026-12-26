"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset, extractZipEntry } = require("../datasets");
const { milli, finalize } = require("./common");

const ZIP_URL = "https://ndownloader.figshare.com/files/38521619";
const ZIP_SHA = "d4c64660e9e1fa45c82bd8868a96ec10162195eed69636445972c05550d8d0d6";

function fixture(name) {
  return path.join(__dirname, "..", "..", "fixtures", "clean-energy", name);
}

function num(v) {
  if (v == null || v === "na" || v === "NaN") return null;
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}

function loadMaterials(filePath, isZip) {
  let text;
  if (isZip) {
    text = extractZipEntry(filePath, "jdft_3d-12-12-2022.json").toString("utf8");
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
  ctx.progress("Downloading real dataset from NIST JARVIS-DFT", 10);
  const zip = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "clean-energy",
    fileName: ctx.offline ? "jarvis-sample.json" : "jdft_3d-12-12-2022.json.zip",
    url: ZIP_URL,
    expectedSha256: ctx.offline ? null : ZIP_SHA,
    license: "NIST / US Government work, public domain",
    source: "NIST JARVIS-DFT",
    offline: ctx.offline,
    fixturePath: fixture("jarvis-sample.json"),
    onProgress: (msg) => ctx.progress(msg, 20),
  });
  ctx.progress("Screening JARVIS materials for stability, gap, and SLME", 45);
  const materials = loadMaterials(zip.path, !ctx.offline && zip.path.endsWith(".zip"));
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
  electrolytes.sort((a, b) => b.bandgapMilliEv - a.bandgapMilliEv || a.jid.localeCompare(b.jid));
  pv.sort((a, b) => b.slmeMilliPct - a.slmeMilliPct || a.jid.localeCompare(b.jid));
  return finalize({
    workload: "jarvis-clean-energy-screen-v1",
    researchCause: "clean-energy",
    dataset: {
      name: "JARVIS-DFT 3D",
      snapshot: "jdft_3d-12-12-2022",
      zipSha256: zip.sha256,
      license: "NIST / US Government work, public domain",
      note: "atoms.coords are Cartesian when atoms.cartesian is true",
    },
    inputs: [{ file: path.basename(zip.path), url: zip.url, sha256: zip.sha256 }],
    slice: {
      startJid: slice[0] ? slice[0].jid : null,
      endJid: slice.length ? slice[slice.length - 1].jid : null,
    },
    counts: {
      materials: slice.length,
      liBatteryRelevant: liBattery,
      stable,
      electrolyteLike: electrolytes.length,
    },
    electrolyteCandidates: electrolytes.slice(0, 20),
    pvCandidates: pv.slice(0, 10),
    summary: electrolytes.length + " solid-electrolyte candidates",
    slice: unit.slice ? unit.slice.progress : null,
    pass: unit.slice && unit.slice.pass ? unit.slice.pass : "screen",
    inputLabel: (unit.slice && unit.slice.progress ? unit.slice.progress : "JARVIS-DFT batch") + (slice[0] ? " · " + slice[0].jid : ""),
  });
}

module.exports = { run, loadMaterials, liCoordination };
