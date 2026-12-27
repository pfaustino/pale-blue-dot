"use strict";

const CHANNELS = [
  "FP1-F7", "F7-T7", "T7-P7", "P7-O1", "FP1-F3", "F3-C3", "C3-P3", "P3-O1",
  "FP2-F4", "F4-C4", "C4-P4", "P4-O2", "FP2-F8", "F8-T8", "T8-P8", "P8-O2",
  "FZ-CZ", "CZ-PZ",
];

function quantizeSample(value) {
  return Math.round(Number(value) * 1000);
}

const NON_EEG = /EDF ANNOTATIONS|ECG|EKG|EMG|EOG|MOV|ACC|GYR|TRIG|MARKER|STATUS|RESP|SPO2|\bHR\b|TEMP|PHOTIC/i;

function channelRate(edf, channel) {
  if (channel && channel.srate) return channel.srate;
  if (edf && edf.duration && channel && channel.samplesPerRecord) return channel.samplesPerRecord / edf.duration;
  return (edf && edf.srate) || 256;
}

function isEegChannel(channel) {
  const label = String((channel && channel.label) || "").replace(/\s+/g, " ").trim();
  if (!label) return false;
  return !NON_EEG.test(label);
}

function selectChannels(edf) {
  const preferred = [];
  for (const label of CHANNELS) {
    const channel = (edf.channels || []).find((item) => item.label.replace(/\s+/g, "").toUpperCase() === label);
    if (channel && isEegChannel(channel)) preferred.push(channel);
  }
  const pool = preferred.length ? preferred : (edf.channels || []).filter(isEegChannel);
  if (!pool.length) return [];
  const rates = pool.map((channel) => channelRate(edf, channel));
  const counts = new Map();
  for (const rate of rates) counts.set(rate, (counts.get(rate) || 0) + 1);
  let primary = rates[0];
  for (const [rate, count] of counts) {
    if (count > (counts.get(primary) || 0)) primary = rate;
  }
  return pool.filter((channel) => channelRate(edf, channel) === primary);
}

function windowPlan(edf, channels, sweep) {
  const cfg = sweep || {};
  const srate = (channels[0] && channelRate(edf, channels[0])) || edf.srate || 256;
  const windowSec = Number(cfg.windowSec) > 0 ? Number(cfg.windowSec) : 4;
  const stepSec = Number(cfg.stepSec) > 0 ? Number(cfg.stepSec) : 2;
  const window = Math.max(2, Math.round(windowSec * srate));
  const step = Math.max(1, Math.round(stepSec * srate));
  const samples = channels[0] ? channels[0].samples.length : 0;
  const windows = samples >= window ? Math.floor((samples - window) / step) + 1 : 0;
  return {
    srate,
    window,
    step,
    samples,
    windows,
    channels: channels.length,
    windowSec,
    stepSec,
    thresholdMultiplier: Number(cfg.thresholdMultiplier) > 0 ? Number(cfg.thresholdMultiplier) : 2.5,
  };
}

function packEeg(channels) {
  const samples = channels[0] ? channels[0].samples.length : 0;
  const packed = new Int32Array(channels.length * samples);
  for (let c = 0; c < channels.length; c++) {
    for (let i = 0; i < samples; i++) packed[c * samples + i] = quantizeSample(channels[c].samples[i]);
  }
  return packed;
}

function cpuLineSums(packed, plan) {
  const out = new Int32Array(plan.windows * plan.channels);
  for (let w = 0; w < plan.windows; w++) {
    const start = w * plan.step;
    for (let c = 0; c < plan.channels; c++) {
      const base = c * plan.samples + start;
      // Match WGSL i32 accumulation: wrap with |0 after each add so overflow stays bit-identical.
      let sum = 0;
      for (let i = 1; i < plan.window; i++) {
        const delta = (packed[base + i] - packed[base + i - 1]) | 0;
        sum = (sum + Math.abs(delta)) | 0;
      }
      out[w * plan.channels + c] = sum;
    }
  }
  return out;
}

const EEG_CHUNK_BUDGET_BYTES = 64 * 1024 * 1024;
const DEFAULT_MAX_WORKGROUPS = 65535;

function eegChunkBudget(limits) {
  const opts = limits || {};
  const requested = Number(opts.maxBytes) > 0 ? Number(opts.maxBytes) : EEG_CHUNK_BUDGET_BYTES;
  const bind = Number(opts.maxStorageBufferBindingSize) > 0 ? Number(opts.maxStorageBufferBindingSize) : requested;
  const buffer = Number(opts.maxBufferSize) > 0 ? Number(opts.maxBufferSize) : requested;
  return Math.max(4, Math.min(requested, bind, buffer));
}

function planEegChunks(plan, limits) {
  const channels = Math.max(0, plan.channels | 0);
  const samples = Math.max(0, plan.samples | 0);
  const windows = Math.max(0, plan.windows | 0);
  const window = Math.max(2, plan.window | 0);
  const step = Math.max(1, plan.step | 0);
  const budget = eegChunkBudget(limits);
  const maxWorkgroups = Math.max(1, Number((limits && limits.maxComputeWorkgroupsPerDimension) || DEFAULT_MAX_WORKGROUPS));
  const chunks = [];
  if (!channels || !samples || !windows) return chunks;

  let channelStart = 0;
  while (channelStart < channels) {
    const bytesPerChannel = samples * 4;
    let channelCount = 1;
    if (bytesPerChannel <= budget) {
      channelCount = Math.max(1, Math.min(channels - channelStart, Math.floor(budget / bytesPerChannel)));
    }
    const maxOutputs = maxWorkgroups * 64;
    const maxWindowsByDispatch = Math.max(1, Math.floor(maxOutputs / channelCount));
    let windowStart = 0;
    while (windowStart < windows) {
      let windowCount = Math.min(windows - windowStart, maxWindowsByDispatch);
      let sampleStart = windowStart * step;
      let sampleEnd = Math.min(samples, (windowStart + windowCount - 1) * step + window);
      while (windowCount > 1 && channelCount * (sampleEnd - sampleStart) * 4 > budget) {
        windowCount -= 1;
        sampleEnd = Math.min(samples, (windowStart + windowCount - 1) * step + window);
      }
      if (channelCount * (sampleEnd - sampleStart) * 4 > budget && channelCount > 1) {
        channelCount = 1;
        sampleStart = windowStart * step;
        sampleEnd = Math.min(samples, (windowStart + windowCount - 1) * step + window);
        continue;
      }
      chunks.push({
        channelStart,
        channelCount,
        windowStart,
        windowCount,
        sampleStart,
        sampleCount: sampleEnd - sampleStart,
        inputBytes: channelCount * (sampleEnd - sampleStart) * 4,
        outputCount: windowCount * channelCount,
        dispatch: [Math.max(1, Math.ceil((windowCount * channelCount) / 64)), 1, 1],
      });
      windowStart += windowCount;
    }
    channelStart += channelCount;
  }
  return chunks;
}

function extractEegChunk(packed, plan, chunk) {
  const out = new Int32Array(chunk.channelCount * chunk.sampleCount);
  for (let c = 0; c < chunk.channelCount; c++) {
    const src = (chunk.channelStart + c) * plan.samples + chunk.sampleStart;
    out.set(packed.subarray(src, src + chunk.sampleCount), c * chunk.sampleCount);
  }
  return out;
}

function assembleChunkLineSums(target, plan, chunk, chunkSums) {
  for (let w = 0; w < chunk.windowCount; w++) {
    for (let c = 0; c < chunk.channelCount; c++) {
      target[(chunk.windowStart + w) * plan.channels + (chunk.channelStart + c)] = chunkSums[w * chunk.channelCount + c];
    }
  }
  return target;
}

function chunkedCpuLineSums(packed, plan, limits) {
  const out = new Int32Array(plan.windows * plan.channels);
  for (const chunk of planEegChunks(plan, limits)) {
    const slice = extractEegChunk(packed, plan, chunk);
    const chunkPlan = {
      channels: chunk.channelCount,
      samples: chunk.sampleCount,
      window: plan.window,
      step: plan.step,
      windows: chunk.windowCount,
    };
    assembleChunkLineSums(out, plan, chunk, cpuLineSums(slice, chunkPlan));
  }
  return out;
}

function windowLineLengths(lineSums, plan) {
  const lengths = [];
  const denom = Math.max(1, plan.window - 1);
  for (let w = 0; w < plan.windows; w++) {
    let sum = 0;
    for (let c = 0; c < plan.channels; c++) sum += lineSums[w * plan.channels + c] / denom;
    lengths.push(plan.channels ? sum / plan.channels : 0);
  }
  return lengths;
}

module.exports = {
  CHANNELS,
  NON_EEG,
  quantizeSample,
  isEegChannel,
  selectChannels,
  windowPlan,
  packEeg,
  cpuLineSums,
  windowLineLengths,
  EEG_CHUNK_BUDGET_BYTES,
  planEegChunks,
  extractEegChunk,
  assembleChunkLineSums,
  chunkedCpuLineSums,
};
