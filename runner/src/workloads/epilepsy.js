"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset } = require("../datasets");
const { milli, finalize, mean } = require("./common");

function fixture(name) {
  return path.join(__dirname, "..", "..", "fixtures", "epilepsy", name);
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

function lineLength(samples) {
  let sum = 0;
  for (let i = 1; i < samples.length; i++) sum += Math.abs(samples[i] - samples[i - 1]);
  return samples.length > 1 ? sum / (samples.length - 1) : 0;
}

function detect(edf, seizures) {
  const want = ["FP1-F7", "F7-T7", "T7-P7", "P7-O1", "FP1-F3", "F3-C3", "C3-P3", "P3-O1", "FP2-F4", "F4-C4", "C4-P4", "P4-O2", "FP2-F8", "F8-T8", "T8-P8", "P8-O2", "FZ-CZ", "CZ-PZ"];
  const used = [];
  for (const label of want) {
    const ch = edf.channels.find((c) => c.label.replace(/\s+/g, "").toUpperCase() === label);
    if (ch) used.push(ch);
  }
  const sr = edf.srate || 256;
  const win = Math.round(4 * sr);
  const step = Math.round(2 * sr);
  const n = used[0] ? used[0].samples.length : 0;
  const windows = [];
  for (let start = 0; start + win <= n; start += step) {
    const ll = mean(used.map((ch) => lineLength(ch.samples.slice(start, start + win))));
    windows.push({ startSec: start / sr, endSec: (start + win) / sr, lineLength: ll });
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
  const det = detect(parsed, seizures);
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
    },
    slice: slice.progress || file,
    inputs: [
      { file: rel, url: edf.url, sha256: edf.sha256, license: "ODC-BY 1.0" },
      { file: summaryName, url: summary.url, sha256: summary.sha256, license: "ODC-BY 1.0" },
    ],
    files: [
      {
        file: rel,
        inputSha256: edf.sha256,
        durationSec: Math.round(parsed.durationSec),
        channelsUsed: det.channelsUsed,
        annotatedSeizures: seizures,
        detectedEvents: det.detectedEvents,
        eventHits: det.eventHits,
        falseEvents: det.falseEvents,
        windowCounts: det.windowCounts,
      },
    ],
    summary:
      det.eventHits +
      "/" +
      seizures.length +
      " seizures detected (spec " +
      det.specificity.toFixed(3) +
      ")",
    inputLabel: (slice.progress ? slice.progress + " · " : "") + file,
  });
}

module.exports = { run, readEdf, parseSummary, detect };
