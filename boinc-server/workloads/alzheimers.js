"use strict";

const fs = require("fs");
const path = require("path");
const zlib = require("zlib");
const { getDataset } = require("../lib/datasets");
const { milli, finalize, mean, fixturePath } = require("./common");

function fixture(name) {
  return fixturePath("alzheimers", name);
}

function readMatV5(buf) {
  // Minimal MATLAB v5 reader for EEGLAB .set: finds numeric arrays by name.
  let offset = 128;
  const vars = {};
  while (offset + 8 <= buf.length) {
    let type = buf.readUInt32LE(offset);
    let size = buf.readUInt32LE(offset + 4);
    let dataStart = offset + 8;
    if (type === 15) {
      const inflated = zlib.inflateSync(buf.slice(dataStart, dataStart + size));
      const nested = readMatV5(Buffer.concat([Buffer.alloc(128), inflated]));
      Object.assign(vars, nested);
      offset = dataStart + size + ((8 - (size % 8)) % 8);
      continue;
    }
    if (type !== 14) break;
    const parsed = parseMatrix(buf, dataStart, size);
    if (parsed && parsed.name) vars[parsed.name] = parsed.value;
    offset = dataStart + size + ((8 - (size % 8)) % 8);
  }
  return vars;
}

function parseMatrix(buf, start, size) {
  let off = start;
  const end = start + size;
  const flagsEl = readElement(buf, off);
  off = flagsEl.next;
  const cls = flagsEl.data.length >= 4 ? flagsEl.data.readUInt32LE(0) & 0xff : 0;
  const dimsEl = readElement(buf, off);
  off = dimsEl.next;
  const dims = [];
  for (let i = 0; i + 4 <= dimsEl.data.length; i += 4) dims.push(dimsEl.data.readInt32LE(i));
  const nameEl = readElement(buf, off);
  off = nameEl.next;
  const name = nameEl.data.toString("ascii").replace(/\0/g, "");
  // Struct, cell, object, and sparse arrays are not EEG sample buffers.
  if (cls === 1 || cls === 2 || cls === 3 || cls === 5 || off + 4 > end) {
    return { name, value: null, dims };
  }
  const dataEl = readElement(buf, off);
  const value = decodeNumeric(dataEl.type, dataEl.data, dims);
  return { name, value, dims };
}

function readElement(buf, off) {
  let type = buf.readUInt32LE(off);
  let size;
  let data;
  let next;
  if (type > 0xffff) {
    // small data element
    size = type >>> 16;
    type = type & 0xffff;
    data = buf.slice(off + 4, off + 4 + size);
    next = off + 8;
  } else {
    size = buf.readUInt32LE(off + 4);
    data = buf.slice(off + 8, off + 8 + size);
    next = off + 8 + size + ((8 - (size % 8)) % 8);
  }
  return { type, size, data, next };
}

function skipElement(buf, off) {
  return readElement(buf, off).next;
}

function decodeNumeric(type, data, dims) {
  const n = dims.reduce((a, b) => a * b, 1) || 0;
  const out = [];
  const width = type === 9 ? 8 : type === 7 || type === 5 || type === 6 ? 4 : type === 3 || type === 4 ? 2 : 1;
  if (n > 0 && data.length < n * width) return null;
  if (type === 7) {
    for (let i = 0; i < n; i++) out.push(data.readFloatLE(i * 4));
  } else if (type === 9) {
    for (let i = 0; i < n; i++) out.push(data.readDoubleLE(i * 8));
  } else if (type === 6) {
    for (let i = 0; i < n; i++) out.push(data.readUInt32LE(i * 4));
  } else if (type === 5) {
    for (let i = 0; i < n; i++) out.push(data.readInt32LE(i * 4));
  } else if (type === 4) {
    for (let i = 0; i < n; i++) out.push(data.readUInt16LE(i * 2));
  } else if (type === 3) {
    for (let i = 0; i < n; i++) out.push(data.readInt16LE(i * 2));
  } else if (type === 2) {
    for (let i = 0; i < n; i++) out.push(data.readUInt8(i));
  } else if (type === 1) {
    for (let i = 0; i < n; i++) out.push(data.readInt8(i));
  } else {
    return data;
  }
  return out;
}

function welchBand(channel, srate) {
  const nfft = 1024;
  const hop = 512;
  const psd = new Array(nfft / 2).fill(0);
  let windows = 0;
  for (let start = 0; start + nfft <= channel.length; start += hop) {
    const re = new Array(nfft);
    for (let i = 0; i < nfft; i++) {
      const w = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / (nfft - 1));
      re[i] = channel[start + i] * w;
    }
    const spec = fftMag(re);
    for (let k = 0; k < psd.length; k++) psd[k] += spec[k];
    windows++;
  }
  if (!windows) return null;
  for (let k = 0; k < psd.length; k++) psd[k] /= windows;
  function band(lo, hi) {
    let s = 0;
    for (let k = 1; k < psd.length; k++) {
      const f = (k * srate) / nfft;
      if (f >= lo && f < hi) s += psd[k];
    }
    return s;
  }
  const total = band(1, 45) || 1;
  const delta = band(1, 4) / total;
  const theta = band(4, 8) / total;
  const alpha = band(8, 13) / total;
  const beta = band(13, 30) / total;
  let peakF = 7;
  let peakP = -1;
  for (let k = 1; k < psd.length; k++) {
    const f = (k * srate) / nfft;
    if (f >= 7 && f <= 13 && psd[k] > peakP) {
      peakP = psd[k];
      peakF = f;
    }
  }
  return { delta, theta, alpha, beta, peakF };
}

function fftMag(re) {
  const n = re.length;
  const out = new Array(n / 2);
  for (let k = 0; k < n / 2; k++) {
    let rr = 0;
    let ii = 0;
    for (let t = 0; t < n; t++) {
      const ang = (-2 * Math.PI * k * t) / n;
      rr += re[t] * Math.cos(ang);
      ii += re[t] * Math.sin(ang);
    }
    out[k] = rr * rr + ii * ii;
  }
  return out;
}

async function run(unit, ctx) {
  const job = await prepareWebgpuJob(unit, ctx.dataDir, Boolean(ctx.offline));
  const out = require("../lib/cause-kernels").alzheimersKernel(job.inputBuffer, job.params);
  return finishWebgpuJob(job.prepared, out);
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadAlzheimers(unit, dataDir, offline);
  if (!loaded.samples.length || !loaded.nbchan || !loaded.pntsUse) {
    throw new Error("Alzheimer EEG prepare found no usable samples for " + ((unit.slice && unit.slice.subject) || "sub-001"));
  }
  let maxAbs = 1;
  for (const sample of loaded.samples) maxAbs = Math.max(maxAbs, Math.abs(sample));
  let scale = 1;
  while (Math.trunc(maxAbs / scale) > 2) scale *= 2;
  const inputBuffer = new Int32Array(loaded.samples.length);
  for (let i = 0; i < loaded.samples.length; i++) inputBuffer[i] = Math.trunc(loaded.samples[i] / scale);
  const params = new Uint32Array([loaded.nbchan, loaded.pntsUse, loaded.srate, 0, 0, 0, 0, 0]);
  const bytes = inputBuffer.byteLength;
  const chunkPlan = [];
  if (bytes > 64 * 1024 * 1024) {
    const channelsPerChunk = Math.max(1, Math.floor((64 * 1024 * 1024) / (loaded.pntsUse * 4)));
    for (let start = 0; start < loaded.nbchan; start += channelsPerChunk) {
      const channelCount = Math.min(channelsPerChunk, loaded.nbchan - start);
      chunkPlan.push({
        inputOffset: start * loaded.pntsUse,
        inputCount: channelCount * loaded.pntsUse,
        outputOffset: start * 5,
        outputCount: channelCount * 5,
        params: [channelCount, loaded.pntsUse, loaded.srate, 0, 0, 0, 0, 0],
        workgroupCount: Math.max(1, Math.min(65535, Math.ceil(channelCount / 64))),
      });
    }
  }
  return {
    shaderId: "alzheimers-spectral",
    inputBuffer,
    outputLength: loaded.nbchan * 5,
    params,
    workgroupCount: Math.max(1, Math.min(65535, Math.ceil(loaded.nbchan / 64))),
    chunkPlan: chunkPlan.length ? chunkPlan : null,
    prepared: loaded,
  };
}

function finishWebgpuJob(prepared, out) {
  let theta = 0;
  let alpha = 0;
  let peak = 0;
  const channels = prepared.nbchan;
  for (let c = 0; c < channels; c++) {
    const total = (out[c * 5] + out[c * 5 + 1] + out[c * 5 + 2] + out[c * 5 + 3]) || 1;
    theta += out[c * 5 + 1] / total;
    alpha += out[c * 5 + 2] / total;
    peak += out[c * 5 + 4];
  }
  theta /= channels || 1;
  alpha = alpha / (channels || 1) || 1e-9;
  peak /= channels || 1;
  const ratio = theta / alpha;
  return finalize({
    workload: "ad-eeg-spectral-slowing-v1",
    researchCause: "alzheimers",
    dataset: { id: "ds004504", subset: "derivatives", license: "CC0" },
    inputs: prepared.inputs,
    subjects: [{
      id: prepared.row.id,
      inputSha256: prepared.setSha,
      group: prepared.row.group,
      mmse: prepared.row.mmse,
      channels,
      srate: prepared.srate,
      samples: prepared.pnts,
      relThetaMicro: milli(theta, 1e6),
      relAlphaMicro: milli(alpha, 1e6),
      thetaAlphaMilli: milli(ratio, 1000),
      alphaPeakMilliHz: milli(peak, 1000),
    }],
    summary: "theta/alpha " + ratio.toFixed(2),
    slice: prepared.slice,
    inputLabel: prepared.inputLabel,
  });
}

async function loadAlzheimers(unit, dataDir, offline) {
  const ctx = { dataDir, offline, progress() {} };
  const sub = (unit.slice && unit.slice.subject) || "sub-001";
  ctx.progress("Downloading real dataset from OpenNeuro ds004504 " + sub, 10);
  const participants = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "alzheimers",
    fileName: "participants.tsv",
    url: "https://s3.amazonaws.com/openneuro.org/ds004504/participants.tsv",
    expectedSha256: "bd17cf02ec9733c9029d4a6d977b2918309b3c667ff9ceb1b5dce6e3cebccbc1",
    license: "CC0",
    source: "OpenNeuro ds004504",
    offline: ctx.offline,
    fixturePath: fixture("participants.tsv"),
  });
  const setName = sub + "_task-eyesclosed_eeg.set";
  const raw = unit.slice && unit.slice.subset === "raw";
  const setUrl =
    (unit.slice && unit.slice.url) ||
    "https://s3.amazonaws.com/openneuro.org/ds004504/" + (raw ? "" : "derivatives/") + sub + "/eeg/" + setName;
  const setFile = await getDataset({
    dataDir: ctx.dataDir,
    causeId: "alzheimers",
    fileName: (raw ? "raw-" : "") + setName,
    url: setUrl,
    license: "CC0",
    source: "OpenNeuro ds004504 derivatives",
    offline: ctx.offline,
    fixturePath: fixture(fs.existsSync(fixture(setName)) ? setName : "sub-mini_task-eyesclosed_eeg.set"),
    onProgress: (msg) => ctx.progress(msg, 25),
  });
  const meta = fs
    .readFileSync(participants.path, "utf8")
    .trim()
    .split(/\r?\n/)
    .slice(1)
    .map((line) => {
      const p = line.split("\t");
      return { id: p[0], group: p[3], mmse: Number(p[4]) };
    });
  const row = meta.find((m) => m.id === sub) || meta[0];
  ctx.progress("Computing Welch band power and theta/alpha ratio", 60);
  const vars = readMatV5(fs.readFileSync(setFile.path));
  const data = vars.data;
  if (!Array.isArray(data)) {
    throw new Error("Alzheimer EEG file " + setName + " has no numeric data array");
  }
  const srate = Array.isArray(vars.srate) ? vars.srate[0] : 500;
  const nbchan = Array.isArray(vars.nbchan) ? vars.nbchan[0] : 19;
  const pnts = Array.isArray(vars.pnts) ? vars.pnts[0] : Math.floor((data.length || 0) / nbchan);
  const samples = [];
  let pntsUse = 0;
  for (let c = 0; c < nbchan; c++) {
    const channel = [];
    for (let s = 0; s < pnts; s++) channel.push(data[c + nbchan * s] || 0);
    const windowed = unit.slice && unit.slice.windowStart != null;
    const windowStart = Number((unit.slice && unit.slice.windowStart) || 0);
    const windowSec = Number((unit.slice && unit.slice.windowSec) || 60);
    const startSample = windowed ? Math.max(0, Math.floor(windowStart * srate)) : 0;
    const take = offline && !windowed ? channel.length : Math.min(channel.length - startSample, Math.floor(windowSec * srate) || channel.length);
    const use = channel.slice(startSample, startSample + Math.max(0, take));
    pntsUse = use.length;
    for (const value of use) samples.push(Math.round(value * 1000));
  }
  return {
    samples,
    nbchan,
    pnts,
    pntsUse,
    srate,
    row,
    setSha: setFile.sha256,
    inputs: [
      { file: "participants.tsv", url: participants.url, sha256: participants.sha256, license: "CC0" },
      { file: setName, url: setFile.url, sha256: setFile.sha256, license: "CC0" },
    ],
    slice: unit.slice ? unit.slice.progress : null,
    inputLabel: (unit.slice && unit.slice.progress ? unit.slice.progress + " · " : "") + "OpenNeuro ds004504 " + sub,
  };
}

module.exports = { run, readMatV5, welchBand, prepareWebgpuJob, finishWebgpuJob };
