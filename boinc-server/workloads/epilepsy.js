"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset } = require("../lib/datasets");
const { milli, finalize, fixturePath } = require("./common");
const {
  selectChannels,
  windowPlan,
  packEeg,
  cpuLineSums,
  windowLineLengths,
} = require("../lib/line-length");

function fixture(name) {
  return fixturePath("epilepsy", name);
}

function parseSummary(text, fileBase) {
  const seizures = [];
  const blocks = text.split(/File Name:\s*/i).slice(1);
  for (const block of blocks) {
    const name = block.split(/\r?\n/)[0].trim();
    if (fileBase && !name.includes(fileBase)) continue;
    const starts = [...block.matchAll(/Seizure(?: \d+)? Start Time:\s*(\d+)\s*seconds/gi)];
    const ends = [...block.matchAll(/Seizure(?: \d+)? End Time:\s*(\d+)\s*seconds/gi)];
    for (let i = 0; i < starts.length; i++) {
      seizures.push({ startSec: Number(starts[i][1]), endSec: Number(ends[i] ? ends[i][1] : starts[i][1]) });
    }
  }
  return seizures;
}

function readEdf(buf) {
  const header = buf.slice(0, 256).toString("ascii");
  const nRecords = Number(header.slice(236, 244).trim());
  const duration = Number(header.slice(244, 252).trim());
  const ns = Number(header.slice(252, 256).trim());
  let off = 256;
  const labels = [];
  for (let i = 0; i < ns; i++) labels.push(buf.slice(off + i * 16, off + i * 16 + 16).toString("ascii").trim());
  off += ns * 16; // labels
  off += ns * 80; // transducer
  off += ns * 8; // phys dim
  const physMin = [];
  const physMax = [];
  const digMin = [];
  const digMax = [];
  for (let i = 0; i < ns; i++) physMin.push(Number(buf.slice(off + i * 8, off + i * 8 + 8).toString("ascii")));
  off += ns * 8;
  for (let i = 0; i < ns; i++) physMax.push(Number(buf.slice(off + i * 8, off + i * 8 + 8).toString("ascii")));
  off += ns * 8;
  for (let i = 0; i < ns; i++) digMin.push(Number(buf.slice(off + i * 8, off + i * 8 + 8).toString("ascii")));
  off += ns * 8;
  for (let i = 0; i < ns; i++) digMax.push(Number(buf.slice(off + i * 8, off + i * 8 + 8).toString("ascii")));
  off += ns * 8;
  off += ns * 80; // prefilter
  const spr = [];
  for (let i = 0; i < ns; i++) spr.push(Number(buf.slice(off + i * 8, off + i * 8 + 8).toString("ascii")));
  off += ns * 8;
  off += ns * 32;
  const channels = labels.map((label, idx) => ({ label, idx, samples: [] }));
  for (let r = 0; r < nRecords; r++) {
    for (let s = 0; s < ns; s++) {
      const n = spr[s];
      for (let k = 0; k < n; k++) {
        const dig = buf.readInt16LE(off);
        off += 2;
        const gain = (physMax[s] - physMin[s]) / ((digMax[s] - digMin[s]) || 1);
        channels[s].samples.push(physMin[s] + (dig - digMin[s]) * gain);
      }
    }
  }
  const srate = duration ? spr[0] / duration : 256;
  return { channels, srate, durationSec: nRecords * duration, nRecords };
}

function lineLengthJob(edf) {
  const used = selectChannels(edf);
  const plan = windowPlan(edf, used);
  const packed = packEeg(used);
  return { used, plan, packed, lineSums: cpuLineSums(packed, plan) };
}

function detect(edf, seizures, lineSums) {
  const job = lineLengthJob(edf);
  const used = job.used;
  const sr = job.plan.srate;
  const win = job.plan.window;
  const step = job.plan.step;
  const sums = lineSums || job.lineSums;
  const lengths = windowLineLengths(sums, job.plan);
  const windows = [];
  for (let w = 0; w < job.plan.windows; w++) {
    const start = w * step;
    windows.push({ startSec: start / sr, endSec: (start + win) / sr, lineLength: lengths[w] });
  }
  const scores = windows.map((w, idx) => {
    const t = w.startSec;
    const base = windows.filter((b) => b.endSec <= t - 30 && b.startSec >= t - 330);
    const med = base.length ? median(base.map((b) => b.lineLength)) : median(windows.slice(0, Math.max(1, idx)).map((b) => b.lineLength) || [w.lineLength]);
    return med ? w.lineLength / med : 0;
  });
  const thresh = 2.5;
  const raw = [];
  for (let i = 0; i < windows.length; i++) {
    if (scores[i] >= thresh) raw.push({ startSec: windows[i].startSec, endSec: windows[i].endSec, peak: scores[i] });
  }
  const events = [];
  for (const ev of raw) {
    const last = events[events.length - 1];
    if (last && ev.startSec - last.endSec <= 10) {
      last.endSec = ev.endSec;
      last.peak = Math.max(last.peak, ev.peak);
    } else events.push({ ...ev });
  }
  let hits = 0;
  const matched = new Set();
  for (const sz of seizures) {
    const hit = events.find((ev) => ev.startSec <= sz.endSec + 30 && ev.endSec >= sz.startSec - 30);
    if (hit) {
      hits++;
      matched.add(hit);
    }
  }
  let tp = 0, fn = 0, fp = 0, tn = 0;
  for (let i = 0; i < windows.length; i++) {
    const annotated = seizures.some((sz) => windows[i].startSec < sz.endSec && windows[i].endSec > sz.startSec);
    const det = scores[i] >= thresh;
    if (annotated && det) tp++;
    else if (annotated && !det) fn++;
    else if (!annotated && det) fp++;
    else tn++;
  }
  return {
    channelsUsed: used.length,
    detectedEvents: events.map((e) => ({
      startSec: Math.round(e.startSec),
      endSec: Math.round(e.endSec),
      peakScoreMilli: milli(e.peak, 1000),
    })),
    eventHits: hits,
    falseEvents: events.length - matched.size,
    windowCounts: { tp, fn, fp, tn },
    specificity: tn + fp ? tn / (tn + fp) : 0,
  };
}

function median(values) {
  if (!values.length) return 0;
  const s = values.slice().sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

async function run(unit, ctx) {
  const slice = unit.slice || { file: "chb01/chb01_03.edf", caseId: "chb01", progress: "Slice 1 · chb01_03.edf" };
  const rel = slice.file || "chb01/chb01_03.edf";
  const caseId = slice.caseId || rel.split("/")[0];
  const file = rel.split("/").pop();
  ctx.progress("Downloading real dataset from PhysioNet CHB-MIT " + file, 10);
  const summaryName = caseId + "-summary.txt";
  const summary = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "epilepsy",
    fileName: summaryName,
    url: "https://physionet.org/files/chbmit/1.0.0/" + caseId + "/" + summaryName,
    license: "ODC-BY 1.0",
    source: "PhysioNet CHB-MIT",
    offline: ctx.offline,
    fixturePath: fixture(fs.existsSync(fixture(summaryName)) ? summaryName : "chb01-summary.txt"),
    onProgress: (msg) => ctx.progress(msg, 15),
  });
  const edf = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "epilepsy",
    fileName: file,
    url: "https://physionet.org/files/chbmit/1.0.0/" + caseId + "/" + file,
    expectedSha256: file === "chb01_03.edf" ? "4c4a95a9b4331aeaadadd538763eb2e735950d9aa615b85ee6246c784be8ae90" : null,
    license: "ODC-BY 1.0",
    source: "PhysioNet CHB-MIT",
    offline: ctx.offline,
    fixturePath: fixture(fs.existsSync(fixture(file)) ? file : "chb01_03.edf"),
    onProgress: (msg) => ctx.progress(msg, 30),
  });
  ctx.progress("Running baseline line-length seizure detector", 60);
  const parsed = readEdf(fs.readFileSync(edf.path));
  const seizures = parseSummary(fs.readFileSync(summary.path, "utf8"), file.replace(/\.edf$/, ""));
  const job = lineLengthJob(parsed);
  return finishLineLengthJob(
    { slice, rel, file, summaryName, summary, edf, parsed, seizures, job },
    job.lineSums
  );
}

async function prepareLineLengthJob(unit, dataDir, offline) {
  const slice = unit.slice || { file: "chb01/chb01_03.edf", caseId: "chb01", progress: "Slice 1 · chb01_03.edf" };
  const rel = slice.file || "chb01/chb01_03.edf";
  const caseId = slice.caseId || rel.split("/")[0];
  const file = rel.split("/").pop();
  const summaryName = caseId + "-summary.txt";
  const summary = await getDataset({
    dataDir,
    causeId: "epilepsy",
    fileName: summaryName,
    url: "https://physionet.org/files/chbmit/1.0.0/" + caseId + "/" + summaryName,
    license: "ODC-BY 1.0",
    source: "PhysioNet CHB-MIT",
    offline,
    fixturePath: fixture(fs.existsSync(fixture(summaryName)) ? summaryName : "chb01-summary.txt"),
  });
  const edf = await getDataset({
    dataDir,
    causeId: "epilepsy",
    fileName: file,
    url: "https://physionet.org/files/chbmit/1.0.0/" + caseId + "/" + file,
    expectedSha256: file === "chb01_03.edf" ? "4c4a95a9b4331aeaadadd538763eb2e735950d9aa615b85ee6246c784be8ae90" : null,
    license: "ODC-BY 1.0",
    source: "PhysioNet CHB-MIT",
    offline,
    fixturePath: fixture(fs.existsSync(fixture(file)) ? file : "chb01_03.edf"),
  });
  const parsed = readEdf(fs.readFileSync(edf.path));
  const seizures = parseSummary(fs.readFileSync(summary.path, "utf8"), file.replace(/\.edf$/, ""));
  const job = lineLengthJob(parsed);
  return { slice, rel, file, summaryName, summary, edf, parsed, seizures, job };
}

function finishLineLengthJob(prepared, lineSums) {
  const det = detect(prepared.parsed, prepared.seizures, lineSums);
  return finalize({
    workload: "chbmit-seizure-detect-v1",
    researchCause: "epilepsy",
    detector: {
      name: "Baseline line-length seizure detector",
      windowSec: 4,
      stepSec: 2,
      baselineSec: 300,
      gapSec: 30,
      thresholdMilli: 2500,
      mergeGapSec: 10,
      shader: "epilepsy-line-length",
    },
    slice: prepared.slice.progress || prepared.file,
    inputs: [
      { file: prepared.rel, url: prepared.edf.url, sha256: prepared.edf.sha256, license: "ODC-BY 1.0" },
      { file: prepared.summaryName, url: prepared.summary.url, sha256: prepared.summary.sha256, license: "ODC-BY 1.0" },
    ],
    files: [
      {
        file: prepared.rel,
        inputSha256: prepared.edf.sha256,
        durationSec: Math.round(prepared.parsed.durationSec),
        channelsUsed: det.channelsUsed,
        annotatedSeizures: prepared.seizures,
        detectedEvents: det.detectedEvents,
        eventHits: det.eventHits,
        falseEvents: det.falseEvents,
        windowCounts: det.windowCounts,
      },
    ],
    summary:
      det.eventHits +
      "/" +
      prepared.seizures.length +
      " seizures detected (spec " +
      det.specificity.toFixed(3) +
      ")",
    inputLabel: (prepared.slice.progress ? prepared.slice.progress + " · " : "") + prepared.file,
  });
}

module.exports = { run, readEdf, parseSummary, detect, lineLengthJob, prepareLineLengthJob, finishLineLengthJob };
