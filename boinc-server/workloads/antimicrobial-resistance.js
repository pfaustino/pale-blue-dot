"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset } = require("../lib/datasets");
const { milli, finalize, auc, fixturePath } = require("./common");

function fixture(name) {
  return fixturePath("antimicrobial-resistance", name);
}

function parseSmiles(smiles) {
  const atoms = [];
  const bonds = [];
  const stack = [];
  let prev = -1;
  let i = 0;
  const s = smiles;
  while (i < s.length) {
    const ch = s[i];
    if (ch === "(") {
      stack.push(prev);
      i++;
      continue;
    }
    if (ch === ")") {
      prev = stack.pop();
      i++;
      continue;
    }
    if (ch === "=" || ch === "#" || ch === "-" || ch === "/" || ch === "\\") {
      i++;
      continue;
    }
    if (/[0-9]/.test(ch)) {
      i++;
      continue;
    }
    let elem = null;
    if (ch === "[") {
      const end = s.indexOf("]", i);
      elem = s.slice(i + 1, end).replace(/[^A-Za-z]/g, "");
      i = end + 1;
    } else if (s.slice(i, i + 2) === "Cl" || s.slice(i, i + 2) === "Br") {
      elem = s.slice(i, i + 2);
      i += 2;
    } else if (/[A-Za-z]/.test(ch)) {
      elem = ch;
      i++;
    } else {
      i++;
      continue;
    }
    const idx = atoms.length;
    atoms.push(elem);
    if (prev >= 0) bonds.push([prev, idx]);
    prev = idx;
  }
  return { atoms, bonds };
}

function fnv1a(str) {
  let h = 0x811c9dc5;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

function fingerprint(smiles, bits, radius) {
  const maxRadius = radius || 2;
  const mol = parseSmiles(smiles);
  const fp = new Uint8Array(bits);
  const adj = mol.atoms.map(() => []);
  for (const [a, b] of mol.bonds) {
    adj[a].push(b);
    adj[b].push(a);
  }
  for (let i = 0; i < mol.atoms.length; i++) {
    let frontier = [[i]];
    const seen = new Set([String(i)]);
    fp[fnv1a(mol.atoms[i]) % bits] = 1;
    for (let r = 0; r < maxRadius; r++) {
      const next = [];
      for (const pathIdx of frontier) {
        const last = pathIdx[pathIdx.length - 1];
        for (const nb of adj[last]) {
          if (pathIdx.includes(nb)) continue;
          const np = pathIdx.concat(nb);
          const key = np.map((k) => mol.atoms[k]).join("-") + "@" + r;
          if (seen.has(key)) continue;
          seen.add(key);
          fp[fnv1a(key) % bits] = 1;
          next.push(np);
        }
      }
      frontier = next;
    }
  }
  return fp;
}

function tanimoto(a, b) {
  let inter = 0;
  let uni = 0;
  for (let i = 0; i < a.length; i++) {
    if (a[i] || b[i]) uni++;
    if (a[i] && b[i]) inter++;
  }
  return uni ? inter / uni : 0;
}

async function run(unit, ctx) {
  const job = await prepareWebgpuJob(unit, ctx.dataDir, Boolean(ctx.offline));
  const out = require("../lib/cause-kernels").amrKernel(job.inputBuffer, job.params);
  return finishWebgpuJob(job.prepared, out);
}

function packFingerprint(fp) {
  const words = new Int32Array(Math.ceil(fp.length / 32));
  for (let i = 0; i < fp.length; i++) {
    if (fp[i]) words[i >> 5] |= 1 << (i & 31);
  }
  return words;
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadAmr(unit, dataDir, offline);
  const words = 64;
  const inputBuffer = new Int32Array(loaded.mols.length * words + loaded.activeIndex.length);
  loaded.mols.forEach((mol, i) => {
    inputBuffer.set(packFingerprint(loaded.fps.get(mol.id)), i * words);
  });
  loaded.activeIndex.forEach((idx, i) => {
    inputBuffer[loaded.mols.length * words + i] = idx;
  });
  return {
    shaderId: "amr-kmer",
    inputBuffer,
    outputLength: loaded.mols.length * 2,
    params: new Uint32Array([loaded.mols.length, words, loaded.activeIndex.length, 0, 0, 0, 0, 0]),
    workgroupCount: Math.max(1, Math.ceil(loaded.mols.length / 64)),
    prepared: loaded,
  };
}

function finishWebgpuJob(prepared, out) {
  const scored = prepared.mols.map((mol, i) => ({
    ...mol,
    maxTanimoto: out[i * 2] / 1000,
    nearest: out[i * 2 + 1] >= 0 ? prepared.mols[out[i * 2 + 1]].id : null,
    active: mol.inhibition >= 20,
  }));
  scored.sort((a, b) => b.maxTanimoto - a.maxTanimoto || a.id.localeCompare(b.id));
  const hits = scored.slice(0, 10).map((h) => ({
    chemblId: h.id,
    maxTanimotoMilli: Math.round(h.maxTanimoto * 1000),
    nearestActive: h.nearest,
    inhibitionMilliPct: milli(h.inhibition, 1000),
    active: h.active,
  }));
  return finalize({
    workload: "abaumannii-similarity-screen-v1",
    researchCause: "antimicrobial-resistance",
    dataset: prepared.dataset,
    fingerprint: { type: "morgan-like", radius: 2, bits: 2048, hash: "fnv1a" },
    inputs: prepared.inputs,
    referenceActives: { count: prepared.activeIndex.length },
    hits,
    metrics: prepared.metrics,
    slice: prepared.slice,
    batch: prepared.batch,
    summary: prepared.summary,
    inputLabel: prepared.inputLabel,
  });
}

async function loadAmr(unit, dataDir, offline) {
  const ctx = { dataDir, offline, progress() {} };
  const assayId = (unit.slice && unit.slice.assayChemblId) || "CHEMBL4296188";
  ctx.progress("Downloading real dataset from ChEMBL CO-ADD " + assayId, 10);
  const sliceStart = unit.slice && unit.slice.start != null ? unit.slice.start : 0;
  const sliceEnd = unit.slice && unit.slice.end != null ? unit.slice.end : sliceStart + (ctx.offline ? 5 : 1000);
  const rows = [];
  const inputs = [];
  let offset = ctx.offline
    ? 0
    : unit.slice && unit.slice.activityStart != null
      ? Number(unit.slice.activityStart)
      : unit.slice && unit.slice.tier >= 3
        ? 0
        : Math.floor(sliceStart / 1000) * 1000;
  while (true) {
    const fileName = assayId.toLowerCase() + "-" + offset + ".json";
    const url =
      "https://www.ebi.ac.uk/chembl/api/data/activity.json?assay_chembl_id=" +
      assayId +
      "&limit=1000&offset=" +
      offset;
    const got = await getDataset({
      dataDir: ctx.dataDir,
      causeId: "antimicrobial-resistance",
      fileName: ctx.offline ? "coadd.json" : fileName,
      url,
      license: "CC BY-SA 3.0",
      source: "ChEMBL_37",
      offline: ctx.offline,
      fixturePath: fixture("coadd.json"),
      onProgress: (msg) => ctx.progress(msg, 20),
    });
    inputs.push({ file: fileName, url: got.url, sha256: got.sha256, license: "CC BY-SA 3.0" });
    const json = JSON.parse(fs.readFileSync(got.path, "utf8"));
    const page = json.activities || [];
    for (const a of page) rows.push(a);
    if (ctx.offline || unit.slice && unit.slice.activityStart != null || !(unit.slice && unit.slice.tier >= 3) || !page.length) break;
    offset += 1000;
    if (offset > 50000) break;
  }
  const byMol = new Map();
  for (const a of rows) {
    const id = a.molecule_chembl_id;
    const smiles = a.canonical_smiles;
    let val = Number(a.standard_value);
    if (!id || !smiles || !Number.isFinite(val)) continue;
    if (/^mic$/i.test(a.standard_type || "")) {
      const ug = /nm/i.test(a.standard_units || "") ? val / 1000 : val;
      val = ug <= 32 ? 100 : 0;
    } else if (a.standard_type && !/inhibition/i.test(a.standard_type)) {
      continue;
    }
    if (!byMol.has(id)) byMol.set(id, { id, smiles, vals: [] });
    byMol.get(id).vals.push(val);
  }
  const mols = [...byMol.values()]
    .map((m) => ({
      id: m.id,
      smiles: m.smiles,
      inhibition: m.vals.reduce((x, y) => x + y, 0) / m.vals.length,
    }))
    .sort((a, b) => a.id.localeCompare(b.id));
  const actives = mols.filter((m) => m.inhibition >= 20);
  ctx.progress("Computing Morgan-like fingerprints and Tanimoto similarity", 55);
  const fps = new Map();
  const radius = unit.slice && unit.slice.radius ? unit.slice.radius : 2;
  for (const m of mols) fps.set(m.id, fingerprint(m.smiles, 2048, radius));
  const scored = [];
  for (const m of mols) {
    let best = 0;
    let nearest = null;
    for (const ref of actives) {
      if (ref.id === m.id) continue;
      const t = tanimoto(fps.get(m.id), fps.get(ref.id));
      if (t > best) {
        best = t;
        nearest = ref.id;
      }
    }
    scored.push({ ...m, maxTanimoto: best, nearest, active: m.inhibition >= 20 });
  }
  scored.sort((a, b) => b.maxTanimoto - a.maxTanimoto || a.id.localeCompare(b.id));
  const labels = scored.map((s) => (s.active ? 1 : 0));
  const scores = scored.map((s) => s.maxTanimoto);
  const roc = auc(scores, labels);
  const base = labels.filter(Boolean).length / Math.max(1, labels.length);
  function ef(frac) {
    const n = Math.max(1, Math.floor(scored.length * frac));
    const hits = scored.slice(0, n).filter((s) => s.active).length;
    const rate = hits / n;
    return base ? rate / base : 0;
  }
  const ef1 = ef(0.01);
  const batch = ctx.offline
    ? scored.filter((s) => {
        const order = mols.findIndex((m) => m.id === s.id);
        return order >= sliceStart && order < sliceEnd;
      })
    : scored;
  return {
    mols,
    fps,
    activeIndex: actives.map((active) => mols.findIndex((mol) => mol.id === active.id)),
    inputs,
    dataset: {
      source: "ChEMBL_37",
      assay: assayId,
      activeThresholdPct: 20,
      note: "Active threshold ≥ 20% inhibition",
    },
    metrics: {
      rocAucMilli: milli(roc, 1000),
      ef1PctMilli: milli(ef1, 1000),
      ef5PctMilli: milli(ef(0.05), 1000),
      molecules: scored.length,
    },
    slice: unit.slice ? unit.slice.progress : null,
    batch: { start: sliceStart, end: sliceEnd, molecules: batch.length },
    summary: "EF1% " + ef1.toFixed(1) + "x · batch " + sliceStart + "–" + sliceEnd,
    inputLabel: (unit.slice && unit.slice.progress ? unit.slice.progress + " · " : "") + "ChEMBL " + assayId,
  };
}

module.exports = { run, parseSmiles, fingerprint, tanimoto, prepareWebgpuJob, finishWebgpuJob };
