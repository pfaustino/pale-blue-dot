"use strict";

function i32(value) {
  return value | 0;
}

function idiv(a, b) {
  return Math.trunc(a / b) | 0;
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

function fromI32(value) {
  const v = value | 0;
  return { hi: v >> 31, lo: v >>> 0 };
}

function i64Neg(value) {
  const lo = (~value.lo + 1) >>> 0;
  const hi = (~value.hi + (lo === 0 ? 1 : 0)) | 0;
  return { hi, lo };
}

function i64Add(a, b) {
  const loSum = a.lo + b.lo;
  return { hi: (a.hi + b.hi + (loSum > 0xffffffff ? 1 : 0)) | 0, lo: loSum >>> 0 };
}

function i64AddI32(a, value) {
  return i64Add(a, fromI32(value));
}

function i64MulI32(a, b) {
  b |= 0;
  const neg = (a.hi < 0) !== (b < 0);
  const left = a.hi < 0 ? i64Neg(a) : a;
  const right = Math.abs(b) >>> 0;
  const a0 = left.lo & 0xffff;
  const a1 = left.lo >>> 16;
  const a2 = left.hi & 0xffff;
  const b0 = right & 0xffff;
  const b1 = right >>> 16;
  const p0 = a0 * b0;
  const p1 = a1 * b0 + a0 * b1;
  const p2 = a2 * b0 + a1 * b1;
  const p3 = (left.hi >> 16) * b0 + a2 * b1;
  const w0 = p0 & 0xffff;
  const c1 = (p0 >>> 16) + (p1 & 0xffff);
  const w1 = c1 & 0xffff;
  const c2 = (p1 >>> 16) + (p2 & 0xffff) + (c1 >>> 16);
  const w2 = c2 & 0xffff;
  const c3 = (p2 >>> 16) + (p3 & 0xffff) + (c2 >>> 16);
  const w3 = c3 & 0xffff;
  const product = { hi: ((w3 << 16) | w2) | 0, lo: ((w1 << 16) | w0) >>> 0 };
  return neg ? i64Neg(product) : product;
}

function i64CmpAbs(a, b) {
  const left = a.hi < 0 ? i64Neg(a) : a;
  const right = b.hi < 0 ? i64Neg(b) : b;
  if (left.hi !== right.hi) return left.hi > right.hi ? 1 : -1;
  if (left.lo === right.lo) return 0;
  return left.lo > right.lo ? 1 : -1;
}

function i64DivI32(numer, denom) {
  denom |= 0;
  if (!denom) return 0;
  const neg = (numer.hi < 0) !== (denom < 0);
  let n = numer.hi < 0 ? i64Neg(numer) : numer;
  const d = fromI32(Math.abs(denom));
  let quotHi = 0;
  let quotLo = 0;
  let rem = { hi: 0, lo: 0 };
  for (let bit = 63; bit >= 0; bit--) {
    rem = i64Add(rem, rem);
    const src = bit >= 32 ? (n.hi >>> (bit - 32)) & 1 : (n.lo >>> bit) & 1;
    if (src) rem = i64AddI32(rem, 1);
    if (i64CmpAbs(rem, d) >= 0) {
      rem = i64Add(rem, i64Neg(d));
      if (bit >= 32) quotHi |= 1 << (bit - 32);
      else quotLo = (quotLo | (1 << bit)) >>> 0;
    }
  }
  const q = neg ? -Number((BigInt(quotHi | 0) << 32n) + BigInt(quotLo >>> 0)) : Number((BigInt(quotHi | 0) << 32n) + BigInt(quotLo >>> 0));
  return q | 0;
}

function i64ToI32(value) {
  return value.lo | 0;
}

function mulDiv(a, b, d) {
  return i64DivI32(i64MulI32(fromI32(a), b), d);
}

function padParams(values) {
  const out = new Uint32Array(8);
  for (let i = 0; i < Math.min(8, values.length); i++) out[i] = values[i] >>> 0;
  return out;
}

function lungScorePose(input, poseIndex, nPocket, nLig, ligOff) {
  const dx = idiv(poseIndex, 9) - 1;
  const dy = (idiv(poseIndex, 3) % 3) - 1;
  const dz = (poseIndex % 3) - 1;
  if (ligOff == null) ligOff = nPocket * 4;
  let energy = fromI32(0);
  for (let li = 0; li < nLig; li++) {
    const lx = i32(input[ligOff + li * 4] + dx * 1000);
    const ly = i32(input[ligOff + li * 4 + 1] + dy * 1000);
    const lz = i32(input[ligOff + li * 4 + 2] + dz * 1000);
    const le = input[ligOff + li * 4 + 3];
    for (let pi = 0; pi < nPocket; pi++) {
      const ddx = i32(lx - input[pi * 4]);
      const ddy = i32(ly - input[pi * 4 + 1]);
      const ddz = i32(lz - input[pi * 4 + 2]);
      const dist2 = i32(Math.imul(ddx, ddx) + Math.imul(ddy, ddy) + Math.imul(ddz, ddz)) >>> 0;
      let r = isqrt(dist2);
      if (r < 800) r = 800;
      const t = idiv(3600 * 1024, r);
      const t2 = idiv(Math.imul(t, t), 1024);
      const t4 = idiv(Math.imul(t2, t2), 1024);
      const t6 = idiv(Math.imul(t4, t2), 1024);
      const t12 = mulDiv(t6, t6, 1024);
      energy = i64AddI32(energy, idiv(Math.imul(166, i32(t12 - 2 * t6)), 1000));
      const polar = (le === 7 || le === 8) && (input[pi * 4 + 3] === 7 || input[pi * 4 + 3] === 8);
      if (polar && r < 3200) energy = i64AddI32(energy, -200);
    }
  }
  return i64ToI32(energy);
}

function lungKernel(input, params) {
  const nPocket = params[0] >>> 0;
  const poses = params[2] >>> 0;
  const tableOffset = params[3] >>> 0;
  const nLigands = tableOffset ? params[1] >>> 0 : 1;
  const out = new Int32Array(nLigands * poses);
  for (let ligand = 0; ligand < nLigands; ligand++) {
    const atomOffset = tableOffset ? input[tableOffset + ligand * 2] : nPocket * 4;
    const atomCount = tableOffset ? input[tableOffset + ligand * 2 + 1] : params[1] >>> 0;
    for (let pose = 0; pose < poses; pose++) {
      out[ligand * poses + pose] = lungScorePose(input, pose, nPocket, atomCount, atomOffset);
    }
  }
  return out;
}

function parkinsonsKernel(input, params) {
  const n = params[0] >>> 0;
  const out = new Int32Array(4);
  if (n < 3) return out;
  let sum = fromI32(0);
  for (let i = 0; i < n; i++) sum = i64AddI32(sum, idiv(input[i], 1000));
  const mean = i64DivI32(sum, n);
  let varSum = fromI32(0);
  for (let i = 0; i < n; i++) {
    const d = i32(idiv(input[i], 1000) - mean);
    varSum = i64AddI32(varSum, Math.imul(d, d));
  }
  const variance = i64DivI32(varSum, n);
  const sd = isqrt(variance >>> 0);
  out[0] = n;
  out[1] = mean;
  out[2] = mean ? mulDiv(sd, 100000, mean) : 0;
  let num = fromI32(0);
  let den = fromI32(0);
  for (let i = 1; i < n; i++) {
    const a = i32(idiv(input[i], 1000) - mean);
    const b = i32(idiv(input[i - 1], 1000) - mean);
    num = i64AddI32(num, Math.imul(a, b));
    den = i64AddI32(den, Math.imul(b, b));
  }
  const denom = den.hi === 0 && den.lo <= 0x7fffffff ? den.lo | 0 : 0;
  out[3] = denom ? i64DivI32(i64MulI32(num, 1000), denom) : 0;
  return out;
}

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
    const s0 = i32(i32(samples[start + i] + (Math.imul(coeff, s1) >> 13)) - s2);
    s2 = s1;
    s1 = s0;
  }
  const power = i32(i32(Math.imul(s1, s1) + Math.imul(s2, s2)) - (Math.imul(Math.imul(coeff, s1), s2) >> 13));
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
    const windows = samples >= nfft ? idiv(samples - nfft, nfft / 2) + 1 : 0;
    for (let w = 0; w < windows; w++) {
      const start = base + w * (nfft / 2);
      for (let k = 1; k < nfft / 2; k++) {
        const freq = idiv(k * srate, nfft);
        const power = goertzelPower(input, start, nfft, k);
        if (freq >= 1 && freq < 4) delta = i32(delta + power);
        else if (freq >= 4 && freq < 8) theta = i32(theta + power);
        else if (freq >= 8 && freq < 13) alpha = i32(alpha + power);
        else if (freq >= 13 && freq < 30) beta = i32(beta + power);
        if (freq >= 7 && freq <= 13 && power > peakP) {
          peakP = power;
          peakF = freq;
        }
      }
    }
    out[c * 5] = delta;
    out[c * 5 + 1] = theta;
    out[c * 5 + 2] = alpha;
    out[c * 5 + 3] = beta;
    out[c * 5 + 4] = peakF;
  }
  return out;
}

function climateKernel(input, params) {
  const n = params[0] >>> 0;
  const out = new Int32Array(4);
  if (n < 2) return out;
  let sumX = fromI32(0);
  let sumY = fromI32(0);
  for (let i = 0; i < n; i++) {
    sumX = i64AddI32(sumX, input[i * 2]);
    sumY = i64AddI32(sumY, input[i * 2 + 1]);
  }
  const xbar = i64DivI32(sumX, n);
  const ybar = i64DivI32(sumY, n);
  let num = fromI32(0);
  let den = fromI32(0);
  let hot = 0;
  for (let i = 0; i < n; i++) {
    const dx = i32(input[i * 2] - xbar);
    num = i64AddI32(num, Math.imul(dx, i32(input[i * 2 + 1] - ybar)));
    den = i64AddI32(den, Math.imul(dx, dx));
    if (input[i * 2 + 1] > ybar + 500) hot++;
  }
  out[0] = n;
  out[1] = ybar;
  const denom = den.hi === 0 && den.lo <= 0x7fffffff ? den.lo | 0 : 0;
  out[2] = denom ? i64DivI32(i64MulI32(num, 10000), denom) : 0;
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
        inter += bitCount(left & right);
        uni += bitCount(left | right);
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
  i32,
  idiv,
  isqrt,
  fromI32,
  i64Add,
  i64AddI32,
  i64MulI32,
  i64DivI32,
  i64ToI32,
  mulDiv,
  padParams,
  lungKernel,
  parkinsonsKernel,
  alzheimersKernel,
  climateKernel,
  amrKernel,
  cleanEnergyKernel,
  goertzelPower,
};
