"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset } = require("../lib/datasets");
const { milli, finalize, mean, auc, fixturePath } = require("./common");

function fixture(name) {
  return fixturePath("parkinsons", name);
}

function parseGait(text) {
  const rows = [];
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim()) continue;
    const p = line.trim().split(/\s+/).map(Number);
    if (p.length < 19 || p.some((n) => !Number.isFinite(n))) continue;
    rows.push({ t: p[0], left: p[17], right: p[18] });
  }
  return rows;
}

function parseStrideSeries(text) {
  const strides = [];
  for (const line of String(text || "").split(/\r?\n/)) {
    if (!line.trim()) continue;
    const p = line.trim().split(/\s+/).map(Number).filter((n) => Number.isFinite(n));
    if (!p.length) continue;
    if (p.length === 1 && p[0] >= 0.5 && p[0] <= 2.5) strides.push(p[0]);
    else if (p.length === 2 && p[1] >= 0.5 && p[1] <= 2.5) strides.push(p[1]);
    else if (p.length >= 3) {
      if (p[1] >= 0.5 && p[1] <= 2.5) strides.push(p[1]);
      if (p[2] >= 0.5 && p[2] <= 2.5) strides.push(p[2]);
    }
  }
  return strides;
}

function strideIntervals(rows, key) {
  if (rows.length < 50) return [];
  const start = rows.findIndex((r) => r.t >= 10);
  const endT = rows[rows.length - 1].t - 10;
  const slice = rows.filter((r, i) => i >= Math.max(0, start) && r.t <= endT);
  const forces = slice.map((r) => r[key]);
  const thresh = 0.05 * Math.max(...forces);
  const onsets = [];
  let last = -Infinity;
  for (let i = 1; i < slice.length; i++) {
    if (forces[i - 1] < thresh && forces[i] >= thresh && slice[i].t - last >= 0.4) {
      onsets.push(slice[i].t);
      last = slice[i].t;
    }
  }
  const strides = [];
  for (let i = 1; i < onsets.length; i++) {
    const dt = onsets[i] - onsets[i - 1];
    if (dt >= 0.5 && dt <= 2.5) strides.push(dt);
  }
  return strides;
}

function strideCv(strides) {
  if (strides.length < 3) return 0;
  const m = mean(strides);
  const v = mean(strides.map((s) => (s - m) * (s - m)));
  return m ? (Math.sqrt(v) / m) * 100 : 0;
}

function dfaAlpha(series) {
  if (series.length < 16) return 0;
  const m = mean(series);
  const y = [];
  let acc = 0;
  for (const v of series) {
    acc += v - m;
    y.push(acc);
  }
  const scales = [4, 8, 16].filter((s) => s < y.length / 2);
  const xs = [];
  const ys = [];
  for (const s of scales) {
    let sum = 0;
    let n = 0;
    for (let i = 0; i + s <= y.length; i += s) {
      const seg = y.slice(i, i + s);
      const xbar = (s - 1) / 2;
      const ybar = mean(seg);
      let num = 0;
      let den = 0;
      for (let k = 0; k < s; k++) {
        num += (k - xbar) * (seg[k] - ybar);
        den += (k - xbar) * (k - xbar);
      }
      const slope = den ? num / den : 0;
      const intercept = ybar - slope * xbar;
      let err = 0;
      for (let k = 0; k < s; k++) {
        const d = seg[k] - (intercept + slope * k);
        err += d * d;
      }
      sum += err / s;
      n++;
    }
    if (n) {
      xs.push(Math.log(s));
      ys.push(Math.log(Math.sqrt(sum / n) || 1e-9));
    }
  }
  if (xs.length < 2) return 0;
  const xbar = mean(xs);
  const ybar = mean(ys);
  let num = 0;
  let den = 0;
  for (let i = 0; i < xs.length; i++) {
    num += (xs[i] - xbar) * (ys[i] - ybar);
    den += (xs[i] - xbar) * (xs[i] - xbar);
  }
  return den ? num / den : 0;
}

function parseVoice(text) {
  const lines = text.trim().split(/\r?\n/);
  const header = lines[0].split(",");
  const rows = [];
  for (const line of lines.slice(1)) {
    const p = line.split(",");
    const rec = {};
    header.forEach((h, i) => {
      rec[h] = p[i];
    });
    const name = rec.name || "";
    const subject = name.replace(/_\d+$/, "");
    rows.push({
      name,
      subject,
      status: Number(rec.status),
      features: header.filter((h) => h !== "name" && h !== "status").map((h) => Number(rec[h])),
      featureNames: header.filter((h) => h !== "name" && h !== "status"),
    });
  }
  return rows;
}

function voiceLoso(rows) {
  const subjects = [...new Set(rows.map((r) => r.subject))].sort();
  const results = [];
  for (const hold of subjects) {
    const train = rows.filter((r) => r.subject !== hold);
    const test = rows.filter((r) => r.subject === hold);
    const dim = train[0].features.length;
    const means = [];
    const stds = [];
    for (let d = 0; d < dim; d++) {
      const vals = train.map((r) => r.features[d]);
      const m = mean(vals);
      const sd = Math.sqrt(mean(vals.map((v) => (v - m) * (v - m)))) || 1;
      means.push(m);
      stds.push(sd);
    }
    function z(feat) {
      return feat.map((v, d) => (v - means[d]) / stds[d]);
    }
    const c0 = Array(dim).fill(0);
    const c1 = Array(dim).fill(0);
    let n0 = 0;
    let n1 = 0;
    for (const r of train) {
      const zz = z(r.features);
      if (r.status) {
        n1++;
        for (let d = 0; d < dim; d++) c1[d] += zz[d];
      } else {
        n0++;
        for (let d = 0; d < dim; d++) c0[d] += zz[d];
      }
    }
    for (let d = 0; d < dim; d++) {
      c0[d] /= n0 || 1;
      c1[d] /= n1 || 1;
    }
    let votes = 0;
    for (const r of test) {
      const zz = z(r.features);
      let d0 = 0;
      let d1 = 0;
      for (let d = 0; d < dim; d++) {
        d0 += (zz[d] - c0[d]) ** 2;
        d1 += (zz[d] - c1[d]) ** 2;
      }
      if (d1 < d0) votes++;
    }
    const truth = test[0].status ? 1 : 0;
    const pred = votes * 2 >= test.length ? 1 : 0;
    results.push({ subject: hold, truth, pred, votesPd: votes, recordings: test.length });
  }
  let tp = 0, fn = 0, tn = 0, fp = 0;
  for (const r of results) {
    if (r.truth && r.pred) tp++;
    else if (r.truth && !r.pred) fn++;
    else if (!r.truth && !r.pred) tn++;
    else fp++;
  }
  return { subjects: results, confusion: { tp, fn, tn, fp } };
}

async function run(unit, ctx) {
  const job = await prepareWebgpuJob(unit, ctx.dataDir, Boolean(ctx.offline));
  const out = require("../lib/cause-kernels").parkinsonsKernel(job.inputBuffer, job.params);
  return finishWebgpuJob(job.prepared, out);
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadParkinsons(unit, dataDir, offline);
  const inputBuffer = Int32Array.from(loaded.strides.map((s) => Math.round(s * 1000000)));
  const params = new Uint32Array([inputBuffer.length, 0, 0, 0, 0, 0, 0, 0]);
  return {
    shaderId: "parkinsons-gait",
    inputBuffer,
    outputLength: 4,
    params,
    workgroupCount: 1,
    prepared: loaded,
  };
}

function finishWebgpuJob(prepared, out) {
  const cv = out[2] / 1000;
  const acc = prepared.acc;
  return finalize({
    workload: "pd-gait-voice-v1",
    researchCause: "parkinsons",
    inputs: prepared.inputs,
    gait: {
      file: prepared.gaitName,
      group: prepared.group,
      strides: out[0],
      strideMeanMs: Math.round(out[1] / 1000),
      strideCvMilliPct: out[2],
      dfaAlphaMilli: out[3],
    },
    voice: prepared.voice,
    summary: "stride CV " + cv.toFixed(2) + "% · voice LOSO accuracy " + acc.toFixed(3),
    slice: prepared.slice,
    inputLabel: prepared.inputLabel,
  });
}

async function loadParkinsons(unit, dataDir, offline) {
  const ctx = { dataDir, offline, progress() {} };
  ctx.progress("Downloading real dataset from UCI Parkinson's voice", 10);
  const voice = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "parkinsons",
    fileName: "parkinsons.data",
    url: "https://archive.ics.uci.edu/ml/machine-learning-databases/parkinsons/parkinsons.data",
    expectedSha256: "a36116c2deac07895b79ce97a2f99a1b3720ac4892995ff5c3b9ccb397ed2bc5",
    license: "CC BY 4.0",
    source: "UCI 174",
    offline: ctx.offline,
    fixturePath: fixture("parkinsons.data"),
    onProgress: (msg) => ctx.progress(msg, 15),
  });
  const gaitName = (unit.slice && unit.slice.file) || "GaCo01_01.txt";
  const gaitUrl =
    (unit.slice && unit.slice.url) ||
    "https://physionet.org/files/gaitpdb/1.0.0/" + gaitName;
  const gaitSource = (unit.slice && unit.slice.source) || "PhysioNet gaitpdb";
  ctx.progress("Downloading real dataset from " + gaitSource + " " + gaitName, 30);
  const gait = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "parkinsons",
    fileName: gaitName.replace(/[\\/]/g, "_"),
    url: gaitUrl,
    expectedSha256: gaitName === "GaCo01_01.txt" ? "81bcedc0f72c1c6804d7830627431a6c1b76e9ddb42de0cf1ae2f418848c13a4" : null,
    license: "ODC-BY 1.0",
    source: gaitSource,
    offline: ctx.offline,
    fixturePath: fixture(require("fs").existsSync(fixture(gaitName)) ? gaitName : require("fs").existsSync(fixture(path.basename(gaitName))) ? path.basename(gaitName) : "GaCo01_01.txt"),
    onProgress: (msg) => ctx.progress(msg, 40),
  });
  const gaitText = fs.readFileSync(gait.path, "utf8");
  const rows = parseGait(gaitText);
  const strides = rows.length ? strideIntervals(rows, "left").concat(strideIntervals(rows, "right")) : parseStrideSeries(gaitText);
  const cv = strideCv(strides);
  const alpha = dfaAlpha(strides);
  const voiceRows = parseVoice(fs.readFileSync(voice.path, "utf8"));
  ctx.progress("Running leave-one-subject-out voice classifier", 70);
  const loso = voiceLoso(voiceRows);
  const { tp, fn, tn, fp } = loso.confusion;
  const sens = tp + fn ? tp / (tp + fn) : 0;
  const spec = tn + fp ? tn / (tn + fp) : 0;
  const acc = (tp + tn) / Math.max(1, tp + tn + fp + fn);
  const group = gaitName.includes("Pt") ? "PD" : "control";
  return {
    strides,
    gaitName,
    group,
    acc,
    inputs: [
      { file: gaitName, url: gait.url, sha256: gait.sha256, license: "ODC-BY 1.0" },
      { file: "parkinsons.data", url: voice.url, sha256: voice.sha256, license: "CC BY 4.0" },
    ],
    voice: {
      subjects: loso.subjects,
      confusion: loso.confusion,
      sensitivityMilli: milli(sens, 1000),
      specificityMilli: milli(spec, 1000),
      accuracyMilli: milli(acc, 1000),
    },
    slice: unit.slice ? unit.slice.progress : null,
    inputLabel: (unit.slice && unit.slice.progress ? unit.slice.progress + " · " : "") + gaitName + " + UCI 174 voice",
  };
}

module.exports = { run, parseGait, parseStrideSeries, strideCv, parseVoice, voiceLoso, auc, prepareWebgpuJob, finishWebgpuJob };
