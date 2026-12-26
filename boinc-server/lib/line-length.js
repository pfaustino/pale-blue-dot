"use strict";

const CHANNELS = [
  "FP1-F7", "F7-T7", "T7-P7", "P7-O1", "FP1-F3", "F3-C3", "C3-P3", "P3-O1",
  "FP2-F4", "F4-C4", "C4-P4", "P4-O2", "FP2-F8", "F8-T8", "T8-P8", "P8-O2",
  "FZ-CZ", "CZ-PZ",
];

function quantizeSample(value) {
  return Math.round(Number(value) * 1000);
}

function selectChannels(edf) {
  const used = [];
  for (const label of CHANNELS) {
    const channel = edf.channels.find((item) => item.label.replace(/\s+/g, "").toUpperCase() === label);
    if (channel) used.push(channel);
  }
  return used.length ? used : edf.channels;
}

function windowPlan(edf, channels) {
  const srate = edf.srate || 256;
  const window = Math.max(2, Math.round(4 * srate));
  const step = Math.max(1, Math.round(2 * srate));
  const samples = channels[0] ? channels[0].samples.length : 0;
  const windows = samples >= window ? Math.floor((samples - window) / step) + 1 : 0;
  return { srate, window, step, samples, windows, channels: channels.length };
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
      let sum = 0;
      for (let i = 1; i < plan.window; i++) sum += Math.abs(packed[base + i] - packed[base + i - 1]);
      out[w * plan.channels + c] = sum;
    }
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
  quantizeSample,
  selectChannels,
  windowPlan,
  packEeg,
  cpuLineSums,
  windowLineLengths,
};
