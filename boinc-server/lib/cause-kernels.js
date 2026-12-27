"use strict";

function idiv(a, b) {
  return (a / b) | 0;
}

function isqrt(n) {
  let value = n >>> 0;
  if (value < 2) return value;
  let x = value;
  let y = Math.floor((x + 1) / 2);
  while (y < x) {
    x = y;
    y = Math.floor((x + Math.floor(value / x)) / 2);
  }
  return x;
}

function padParams(values) {
  const out = new Uint32Array(8);
  for (let i = 0; i < Math.min(8, values.length); i++) out[i] = values[i] >>> 0;
  return out;
}

function lungScorePose(input, poseIndex, nPocket, nLig) {
  const dx = ((poseIndex / 9) | 0) - 1;
  const dy = (((poseIndex / 3) | 0) % 3) - 1;
  const dz = (poseIndex % 3) - 1;
  const pocketOff = 0;
  const ligOff = nPocket * 4;
  let energy = 0;
  for (let li = 0; li < nLig; li++) {
    const lx = input[ligOff + li * 4] + dx * 1000;
    const ly = input[ligOff + li * 4 + 1] + dy * 1000;
    const lz = input[ligOff + li * 4 + 2] + dz * 1000;
    const le = input[ligOff + li * 4 + 3];
    for (let pi = 0; pi < nPocket; pi++) {
      const rx = input[pocketOff + pi * 4];
      const ry = input[pocketOff + pi * 4 + 1];
      const rz = input[pocketOff + pi * 4 + 2];
      const re = input[pocketOff + pi * 4 + 3];
      const ddx = lx - rx;
      const ddy = ly - ry;
      const ddz = lz - rz;
      let r = isqrt(ddx * ddx + ddy * ddy + ddz * ddz);
      if (r < 800) r = 800;
      const req = 3600;
      const r2 = r * r;
      const req2 = req * req;
      const ratio = idiv(req2, r2) * 1024 + idiv((req2 % r2) * 1024, r2);
      const r6 = idiv(ratio * ratio * ratio, 1024 * 1024);
      const r12 = idiv(r6 * r6, 1024);
      energy += idiv(166 * (r12 - 2 * r6), 1000);
      const polar = (le === 7 || le === 8) && (re === 7 || re === 8);
      if (polar && r < 3200) energy -= 200;
    }
  }
  return energy | 0;
}

function lungKernel(input, params) {
  const nPocket = params[0] >>> 0;
  const nLig = params[1] >>> 0;
  const poses = params[2] >>> 0;
  const out = new Int32Array(poses);
  for (let i = 0; i < poses; i++) out[i] = lungScorePose(input, i, nPocket, nLig);
  return out;
}

function parkinsonsKernel(input, params) {
  const n = params[0] >>> 0;
  const out = new Int32Array(4);
  if (n < 3) return out;
  let sum = 0;
  for (let i = 0; i < n; i++) sum += input[i];
  const mean = idiv(sum, n);
  let varSum = 0;
  for (let i = 0; i < n; i++) {
    const d = input[i] - mean;
    varSum += d * d;
  }
  const variance = idiv(varSum, n);
  const sd = isqrt(variance);
  out[0] = n;
  out[1] = mean;
  out[2] = mean ? idiv(sd * 100000, mean) : 0;
  let num = 0;
  let den = 0;
  for (let i = 1; i < n; i++) {
    num += (input[i] - mean) * (input[i - 1] - mean);
    den += (input[i - 1] - mean) * (input[i - 1] - mean);
  }
  out[3] = den ? idiv(num * 1000, den) : 0;
  return out;
}

const GOERTZEL_COEFF = {
  // 2*cos(2*pi*k/256) * 16384 for bins covering 1-30 Hz at 500 Hz is dataset-specific.
  // Use a fixed 256-point Goertzel bank; callers resample conceptually by using sample rate in params.
};

const GOERTZEL_Q13 = [
  16384,16379,16364,16340,16305,16261,16207,16143,16069,15986,15893,15791,15679,15557,15426,15286,
  15137,14978,14811,14635,14449,14256,14053,13842,13623,13395,13160,12916,12665,12406,12140,11866,
  11585,11297,11003,10702,10394,10080,9760,9434,9102,8765,8423,8076,7723,7366,7005,6639,
  6270,5897,5520,5139,4756,4370,3981,3590,3196,2801,2404,2006,1606,1205,804,402,
  0,-402,-804,-1205,-1606,-2006,-2404,-2801,-3196,-3590,-3981,-4370,-4756,-5139,-5520,-5897,
  -6270,-6639,-7005,-7366,-7723,-8076,-8423,-8765,-9102,-9434,-9760,-10080,-10394,-10702,-11003,-11297,
  -11585,-11866,-12140,-12406,-12665,-12916,-13160,-13395,-13623,-13842,-14053,-14256,-14449,-14635,-14811,-14978,
  -15137,-15286,-15426,-15557,-15679,-15791,-15893,-15986,-16069,-16143,-16207,-16261,-16305,-16340,-16364,-16379,
];

function goertzelPower(samples, start, n, k) {
  const coeff = GOERTZEL_Q13[k] || 0;
  let s1 = 0;
  let s2 = 0;
  for (let i = 0; i < n; i++) {
    const s0 = samples[start + i] + ((coeff * s1) >> 13) - s2;
    s2 = s1;
    s1 = s0;
  }
  const power = s1 * s1 + s2 * s2 - ((coeff * s1 * s2) >> 13);
  return power < 0 ? 0 : power;
}

function alzheimersKernel(input, params) {
  const channels = params[0] >>> 0;
  const samples = params[1] >>> 0;
  const srate = params[2] >>> 0;
  const nfft = 256;
  const out = new Int32Array(channels * 5);
  for (let c = 0; c < channels; c++) {
    const base = c * samples;
    let delta = 0;
    let theta = 0;
    let alpha = 0;
    let beta = 0;
    let peakF = 0;
    let peakP = -1;
    const windows = samples >= nfft ? Math.floor((samples - nfft) / (nfft / 2)) + 1 : 0;
    for (let w = 0; w < windows; w++) {
      const start = base + w * (nfft / 2);
      for (let k = 1; k < nfft / 2; k++) {
        const freq = idiv(k * srate, nfft);
        const power = goertzelPower(input, start, nfft, k);
        if (freq >= 1 && freq < 4) delta += power;
        else if (freq >= 4 && freq < 8) theta += power;
        else if (freq >= 8 && freq < 13) alpha += power;
        else if (freq >= 13 && freq < 30) beta += power;
        if (freq >= 7 && freq <= 13 && power > peakP) {
          peakP = power;
          peakF = freq;
        }
      }
    }
    out[c * 5] = delta | 0;
    out[c * 5 + 1] = theta | 0;
    out[c * 5 + 2] = alpha | 0;
    out[c * 5 + 3] = beta | 0;
    out[c * 5 + 4] = peakF | 0;
  }
  return out;
}

function climateKernel(input, params) {
  const n = params[0] >>> 0;
  const out = new Int32Array(4);
  if (n < 2) return out;
  let sumY = 0;
  let sumX = 0;
  for (let i = 0; i < n; i++) {
    sumX += input[i * 2];
    sumY += input[i * 2 + 1];
  }
  const xbar = idiv(sumX, n);
  const ybar = idiv(sumY, n);
  let num = 0;
  let den = 0;
  let hot = 0;
  for (let i = 0; i < n; i++) {
    const dx = input[i * 2] - xbar;
    num += dx * (input[i * 2 + 1] - ybar);
    den += dx * dx;
    if (input[i * 2 + 1] > ybar + 500) hot++;
  }
  out[0] = n;
  out[1] = ybar;
  out[2] = den ? idiv(num * 10000, den) : 0;
  out[3] = hot;
  return out;
}

function amrKernel(input, params) {
  const mols = params[0] >>> 0;
  const words = params[1] >>> 0;
  const actives = params[2] >>> 0;
  const out = new Int32Array(mols * 2);
  for (let m = 0; m < mols; m++) {
    let bestInter = 0;
    let bestUni = 1;
    let nearest = -1;
    for (let a = 0; a < actives; a++) {
      const activeIndex = input[mols * words + a];
      if (activeIndex === m) continue;
      let inter = 0;
      let uni = 0;
      for (let w = 0; w < words; w++) {
        const left = input[m * words + w] >>> 0;
        const right = input[activeIndex * words + w] >>> 0;
        const both = left & right;
        const either = left | right;
        inter += bitCount(both);
        uni += bitCount(either);
      }
      if (uni && inter * bestUni > bestInter * uni) {
        bestInter = inter;
        bestUni = uni;
        nearest = activeIndex;
      }
    }
    out[m * 2] = bestUni ? idiv(bestInter * 1000, bestUni) : 0;
    out[m * 2 + 1] = nearest;
  }
  return out;
}

function bitCount(value) {
  let n = value >>> 0;
  let count = 0;
  while (n) {
    count += n & 1;
    n >>>= 1;
  }
  return count;
}

function cleanEnergyKernel(input, params) {
  const n = params[0] >>> 0;
  const out = new Int32Array(n * 3);
  for (let i = 0; i < n; i++) {
    const ehull = input[i * 4];
    const gap = input[i * 4 + 1];
    const slme = input[i * 4 + 2];
    const flags = input[i * 4 + 3];
    const stable = ehull >= 0 && ehull <= 50000 ? 1 : 0;
    const electrolyte = (flags & 1) && ehull >= 0 && ehull <= 10000 && gap >= 3000 ? 1 : 0;
    const pv = stable && slme > 0 ? slme : 0;
    out[i * 3] = electrolyte;
    out[i * 3 + 1] = pv;
    out[i * 3 + 2] = stable;
  }
  return out;
}

module.exports = {
  isqrt,
  padParams,
  lungKernel,
  parkinsonsKernel,
  alzheimersKernel,
  climateKernel,
  amrKernel,
  cleanEnergyKernel,
  goertzelPower,
};
