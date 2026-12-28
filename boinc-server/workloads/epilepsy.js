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

const MAX_EDF_SECONDS = 1800;
const MAX_EDF_BYTES = 512 * 1024 * 1024;

function readEdf(buf, options) {
  const opts = options || {};
  const header = buf.slice(0, 256).toString("ascii");
  const headerBytesRaw = Number(header.slice(184, 192).trim());
  const nRecords = Number(header.slice(236, 244).trim());
  const duration = Number(header.slice(244, 252).trim());
  const ns = Number(header.slice(252, 256).trim());
  const headerBytes = Number.isFinite(headerBytesRaw) && headerBytesRaw >= 256 ? headerBytesRaw : 256 + ns * 256;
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
  if (off !== headerBytes && headerBytes > off) off = headerBytes;
  const bytesPerRecord = spr.reduce((sum, n) => sum + n * 2, 0);
  const maxSeconds = Number(opts.maxSeconds) > 0 ? Number(opts.maxSeconds) : MAX_EDF_SECONDS;
  const maxRecords = duration > 0 ? Math.max(1, Math.ceil(maxSeconds / duration)) : nRecords;
  const recordsToRead = Math.min(nRecords, maxRecords);
  const channels = labels.map((label, idx) => ({
    label,
    idx,
    samples: [],
    samplesPerRecord: spr[idx],
    srate: duration ? spr[idx] / duration : 256,
  }));
  for (let r = 0; r < recordsToRead; r++) {
    for (let s = 0; s < ns; s++) {
      const n = spr[s];
      for (let k = 0; k < n; k++) {
        if (off + 2 > buf.length) break;
        const dig = buf.readInt16LE(off);
        off += 2;
        const gain = (physMax[s] - physMin[s]) / ((digMax[s] - digMin[s]) || 1);
        channels[s].samples.push(physMin[s] + (dig - digMin[s]) * gain);
      }
    }
  }
  const srate = duration ? spr[0] / duration : 256;
  const truncated = recordsToRead < nRecords;
  return {
    channels,
    srate,
    durationSec: recordsToRead * duration,
    nRecords: recordsToRead,
    headerBytes,
    truncated,
    truncateReason: truncated
      ? "capped EDF decode to first " + Math.round(recordsToRead * duration) + "s of " + Math.round(nRecords * duration) + "s"
      : null,
    bytesPerRecord,
  };
}

function lineLengthJob(edf, sweep) {
  const used = selectChannels(edf);
  const plan = windowPlan(edf, used, sweep);
  const packed = packEeg(used);
  return { used, plan, packed, lineSums: cpuLineSums(packed, plan) };
}

function detect(edf, seizures, lineSums, sweep) {
  const job = lineLengthJob(edf, sweep);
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
  const thresh = job.plan.thresholdMultiplier || 2.5;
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
    annotated: seizures.length > 0,
    thresholdMultiplier: thresh,
  };
}

function isChbmitSlice(slice) {
  const datasetId = String((slice && slice.datasetId) || "").toLowerCase();
  const source = String((slice && slice.source) || "");
  const file = String((slice && (slice.file || slice.id)) || "");
  return datasetId === "chbmit" || /CHB-MIT/i.test(source) || /^chb\d+\//i.test(file);
}

function cacheName(slice, file) {
  const datasetId = (slice && slice.datasetId) || (isChbmitSlice(slice) ? "chbmit" : "epilepsy");
  return datasetId + "__" + String(file || "recording.edf").replace(/[\\/]/g, "__");
}

function sliceUrl(slice, file, caseId) {
  if (slice && slice.url) return slice.url;
  const datasetId = String((slice && slice.datasetId) || "").toLowerCase();
  const rel = String((slice && (slice.file || slice.id)) || file || "");
  if (datasetId === "siena" || /^PN\d+\//i.test(rel) || /siena/i.test(String((slice && slice.source) || ""))) {
    return "https://physionet.org/files/siena-scalp-eeg/1.0.0/" + rel.replace(/^siena\//, "");
  }
  if (/^ds\d+\//i.test(rel) || /^ds\d+$/i.test(datasetId)) {
    const key = /^ds\d+\//i.test(rel) ? rel : datasetId + "/" + rel.replace(/^\//, "");
    return "https://s3.amazonaws.com/openneuro.org/" + key;
  }
  if (/^nm\d+/i.test(datasetId) || /^nm\d+/i.test(rel)) {
    throw new Error("NEMAR slice is missing a download URL for " + (rel || file));
  }
  if (isChbmitSlice(slice) || /^chb\d+\//i.test(rel) || !datasetId) {
    return "https://physionet.org/files/chbmit/1.0.0/" + caseId + "/" + file;
  }
  throw new Error("epilepsy slice is missing a download URL for dataset " + datasetId + " file " + rel);
}

function readEdfFile(filePath) {
  const stat = fs.statSync(filePath);
  const fd = fs.openSync(filePath, "r");
  try {
    const header = Buffer.alloc(256);
    fs.readSync(fd, header, 0, 256, 0);
    const ns = Number(header.slice(252, 256).toString("ascii").trim());
    const headerBytesRaw = Number(header.slice(184, 192).toString("ascii").trim());
    const headerBytes = Number.isFinite(headerBytesRaw) && headerBytesRaw >= 256 ? headerBytesRaw : 256 + ns * 256;
    const duration = Number(header.slice(244, 252).toString("ascii").trim()) || 1;
    const nRecords = Number(header.slice(236, 244).toString("ascii").trim()) || 0;
    const signalHeader = Buffer.alloc(Math.max(0, headerBytes - 256));
    if (signalHeader.length) fs.readSync(fd, signalHeader, 0, signalHeader.length, 256);
    const fullHeader = Buffer.concat([header, signalHeader]);
    let sprOff = 256 + ns * 16 + ns * 80 + ns * 8 + ns * 8 + ns * 8 + ns * 8 + ns * 8 + ns * 80;
    let sprBytes = 0;
    for (let i = 0; i < ns; i++) {
      sprBytes += Number(fullHeader.slice(sprOff + i * 8, sprOff + i * 8 + 8).toString("ascii").trim()) * 2;
    }
    const tooBig = stat.size > MAX_EDF_BYTES || nRecords * duration > MAX_EDF_SECONDS;
    const maxRecords = tooBig ? Math.max(1, Math.ceil(MAX_EDF_SECONDS / duration)) : nRecords;
    const bytes = Math.min(stat.size, headerBytes + Math.min(nRecords, maxRecords) * sprBytes);
    const buf = Buffer.alloc(bytes);
    fs.readSync(fd, buf, 0, bytes, 0);
    const parsed = readEdf(buf, { maxSeconds: tooBig ? MAX_EDF_SECONDS : nRecords * duration + 1 });
    if (tooBig) {
      parsed.truncated = true;
      parsed.truncateReason =
        "capped " + stat.size + " byte / " + Math.round(nRecords * duration) + "s EDF to first " + MAX_EDF_SECONDS + "s to stay within safe RAM";
    }
    return parsed;
  } finally {
    fs.closeSync(fd);
  }
}

function median(values) {
  if (!values.length) return 0;
  const s = values.slice().sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

async function loadSliceInputs(slice, dataDir, offline, onProgress) {
  const rel = slice.file || slice.id || "chb01/chb01_03.edf";
  const caseId = slice.caseId || String(rel).split("/")[0];
  const file = String(rel).split("/").pop();
  const license = slice.license || (isChbmitSlice(slice) ? "ODC-BY 1.0" : null);
  const source = slice.source || (isChbmitSlice(slice) ? "PhysioNet CHB-MIT" : slice.datasetId || "epilepsy");
  if (onProgress) onProgress("Downloading real dataset from " + source + " " + file, 10);
  let summary = null;
  let summaryName = null;
  let seizures = [];
  if (isChbmitSlice(slice)) {
    summaryName = caseId + "-summary.txt";
    summary = await getDataset({
      dataDir,
      causeId: "epilepsy",
      fileName: cacheName(slice, summaryName),
      url: "https://physionet.org/files/chbmit/1.0.0/" + caseId + "/" + summaryName,
      license: "ODC-BY 1.0",
      source: "PhysioNet CHB-MIT",
      offline,
      fixturePath: fixture(fs.existsSync(fixture(summaryName)) ? summaryName : "chb01-summary.txt"),
      onProgress: onProgress ? (msg) => onProgress(msg, 15) : undefined,
    });
    seizures = parseSummary(fs.readFileSync(summary.path, "utf8"), file.replace(/\.edf$/, ""));
  }
  const edf = await getDataset({
    dataDir,
    causeId: "epilepsy",
    fileName: cacheName(slice, rel),
    url: sliceUrl(slice, file, caseId),
    expectedSha256: file === "chb01_03.edf" && isChbmitSlice(slice) ? "4c4a95a9b4331aeaadadd538763eb2e735950d9aa615b85ee6246c784be8ae90" : null,
    license,
    source,
    offline,
    fixturePath: fixture(fs.existsSync(fixture(file)) ? file : "chb01_03.edf"),
    onProgress: onProgress ? (msg) => onProgress(msg, 30) : undefined,
  });
  const parsed = readEdfFile(edf.path);
  const job = lineLengthJob(parsed, slice.sweepConfig);
  return { slice, rel, file, summaryName, summary, edf, parsed, seizures, job, annotated: Boolean(summary) };
}

async function run(unit, ctx) {
  const job = await prepareWebgpuJob(unit, ctx.dataDir, ctx.offline, ctx);
  ctx.progress("Running baseline line-length seizure detector", 60);
  if (job.prepared.parsed.truncateReason) ctx.progress(job.prepared.parsed.truncateReason, 55);
  return finishWebgpuJob(job.prepared, job.prepared.job.lineSums);
}

async function prepareWebgpuJob(unit, dataDir, offline, ctx) {
  const slice = unit.slice || { file: "chb01/chb01_03.edf", caseId: "chb01", datasetId: "chbmit", progress: "Slice 1 · chb01_03.edf" };
  const prepared = await loadSliceInputs(slice, dataDir, offline, ctx && ctx.progress ? (msg, pct) => ctx.progress(msg, pct) : null);
  const plan = prepared.job.plan;
  const { planEegChunks, extractEegChunk } = require("../lib/line-length");
  const packed = prepared.job.packed;
  const residentKey = require("crypto").createHash("sha256").update(Buffer.from(packed.buffer, packed.byteOffset, packed.byteLength)).digest("hex");
  if (packed.byteLength <= 64 * 1024 * 1024) {
    const params = new Uint32Array([plan.channels, plan.samples, plan.window, plan.step, plan.windows, 0, 0, 0]);
    return {
      shaderId: "epilepsy-line-length",
      inputBuffer: packed,
      outputLength: plan.windows * plan.channels,
      params,
      workgroupCount: Math.max(1, Math.ceil((plan.windows * plan.channels) / 64)),
      chunkPlan: null,
      residentKey,
      prepared,
    };
  }
  const chunks = planEegChunks(plan);
  const parts = [];
  let cursor = 0;
  const chunkPlan = chunks.map((chunk) => {
    const sliceBuf = extractEegChunk(packed, plan, chunk);
    const entry = {
      inputOffset: cursor,
      inputCount: sliceBuf.length,
      outputOffset: 0,
      outputCount: chunk.outputCount,
      params: [chunk.channelCount, chunk.sampleCount, plan.window, plan.step, chunk.windowCount, 0, 0, 0],
      workgroupCount: chunk.dispatch[0],
      scatter: {
        windowStart: chunk.windowStart,
        windowCount: chunk.windowCount,
        channelStart: chunk.channelStart,
        channelCount: chunk.channelCount,
        totalChannels: plan.channels,
      },
    };
    parts.push(sliceBuf);
    cursor += sliceBuf.length;
    return entry;
  });
  const inputBuffer = new Int32Array(cursor);
  let offset = 0;
  for (const part of parts) {
    inputBuffer.set(part, offset);
    offset += part.length;
  }
  const params = new Uint32Array([plan.channels, plan.samples, plan.window, plan.step, plan.windows, 0, 0, 0]);
  return {
    shaderId: "epilepsy-line-length",
    inputBuffer: chunkPlan.length ? inputBuffer : packed,
    outputLength: plan.windows * plan.channels,
    params,
    workgroupCount: Math.max(1, Math.ceil((plan.windows * plan.channels) / 64)),
    chunkPlan: chunkPlan.length ? chunkPlan : null,
    residentKey,
    prepared,
  };
}

function finishWebgpuJob(prepared, outputInt32) {
  return finishLineLengthJob(prepared, outputInt32);
}

async function prepareLineLengthJob(unit, dataDir, offline) {
  const slice = unit.slice || { file: "chb01/chb01_03.edf", caseId: "chb01", datasetId: "chbmit", progress: "Slice 1 · chb01_03.edf" };
  return loadSliceInputs(slice, dataDir, offline);
}

function finishLineLengthJob(prepared, lineSums) {
  const sweep = (prepared.slice && prepared.slice.sweepConfig) || {};
  const det = detect(prepared.parsed, prepared.seizures, lineSums, sweep);
  const inputs = [
    { file: prepared.rel, url: prepared.edf.url, sha256: prepared.edf.sha256, license: prepared.slice.license || "ODC-BY 1.0" },
  ];
  if (prepared.summary) {
    inputs.push({
      file: prepared.summaryName,
      url: prepared.summary.url,
      sha256: prepared.summary.sha256,
      license: "ODC-BY 1.0",
    });
  }
  return finalize({
    workload: "chbmit-seizure-detect-v1",
    researchCause: "epilepsy",
    detector: {
      name: "Baseline line-length seizure detector",
      windowSec: prepared.job.plan.windowSec || 4,
      stepSec: prepared.job.plan.stepSec || 2,
      baselineSec: 300,
      gapSec: 30,
      thresholdMilli: Math.round((prepared.job.plan.thresholdMultiplier || 2.5) * 1000),
      mergeGapSec: 10,
      shader: "epilepsy-line-length",
    },
    slice: prepared.slice.progress || prepared.file,
    inputs,
    files: [
      {
        file: prepared.rel,
        inputSha256: prepared.edf.sha256,
        durationSec: Math.round(prepared.parsed.durationSec),
        channelsUsed: det.channelsUsed,
        annotated: Boolean(prepared.annotated),
        annotatedSeizures: prepared.seizures,
        detectedEvents: det.detectedEvents,
        eventHits: det.eventHits,
        falseEvents: det.falseEvents,
        windowCounts: det.windowCounts,
        truncateReason: prepared.parsed.truncateReason || null,
      },
    ],
    summary:
      (prepared.annotated
        ? det.eventHits + "/" + prepared.seizures.length + " seizures detected"
        : det.detectedEvents.length + " line-length candidate events") +
      " (spec " +
      det.specificity.toFixed(3) +
      ")",
    inputLabel: (prepared.slice.progress ? prepared.slice.progress + " · " : "") + prepared.file,
  });
}

module.exports = {
  run,
  readEdf,
  readEdfFile,
  parseSummary,
  detect,
  lineLengthJob,
  prepareLineLengthJob,
  finishLineLengthJob,
  prepareWebgpuJob,
  finishWebgpuJob,
  isChbmitSlice,
  sliceUrl,
};
