struct Params {
  channels: u32,
  samples: u32,
  srate: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
  _pad3: u32,
  _pad4: u32,
}

@group(0) @binding(0) var<storage, read> inBuf: array<i32>;
@group(0) @binding(1) var<storage, read_write> outBuf: array<i32>;
@group(0) @binding(2) var<uniform> params: Params;

var<private> GOERTZEL_Q13: array<i32, 128> = array<i32, 128>(
  16384,16379,16364,16340,16305,16261,16207,16143,16069,15986,15893,15791,15679,15557,15426,15286,
  15137,14978,14811,14635,14449,14256,14053,13842,13623,13395,13160,12916,12665,12406,12140,11866,
  11585,11297,11003,10702,10394,10080,9760,9434,9102,8765,8423,8076,7723,7366,7005,6639,
  6270,5897,5520,5139,4756,4370,3981,3590,3196,2801,2404,2006,1606,1205,804,402,
  0,-402,-804,-1205,-1606,-2006,-2404,-2801,-3196,-3590,-3981,-4370,-4756,-5139,-5520,-5897,
  -6270,-6639,-7005,-7366,-7723,-8076,-8423,-8765,-9102,-9434,-9760,-10080,-10394,-10702,-11003,-11297,
  -11585,-11866,-12140,-12406,-12665,-12916,-13160,-13395,-13623,-13842,-14053,-14256,-14449,-14635,-14811,-14978,
  -15137,-15286,-15426,-15557,-15679,-15791,-15893,-15986,-16069,-16143,-16207,-16261,-16305,-16340,-16364,-16379
);

fn goertzel(start: u32, n: u32, k: u32) -> i32 {
  // Naga/WGSL cannot dynamically index a const array; copy into a local var.
  var table = GOERTZEL_Q13;
  let coeff = table[k];
  var s1 = 0;
  var s2 = 0;
  for (var i = 0u; i < n; i = i + 1u) {
    let s0 = inBuf[start + i] + ((coeff * s1) >> 13u) - s2;
    s2 = s1;
    s1 = s0;
  }
  let power = s1 * s1 + s2 * s2 - ((coeff * s1 * s2) >> 13u);
  if (power < 0) { return 0; }
  return power;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  let c = gid.x;
  if (c >= params.channels) { return; }
  let nfft = 256u;
  let base = c * params.samples;
  var delta = 0;
  var theta = 0;
  var alpha = 0;
  var beta = 0;
  var peakF = 0;
  var peakP = -1;
  var windows = 0u;
  if (params.samples >= nfft) {
    windows = (params.samples - nfft) / (nfft / 2u) + 1u;
  }
  for (var w = 0u; w < windows; w = w + 1u) {
    let start = base + w * (nfft / 2u);
    for (var k = 1u; k < nfft / 2u; k = k + 1u) {
      let freq = i32((k * params.srate) / nfft);
      let power = goertzel(start, nfft, k);
      if (freq >= 1 && freq < 4) { delta = delta + power; }
      else if (freq >= 4 && freq < 8) { theta = theta + power; }
      else if (freq >= 8 && freq < 13) { alpha = alpha + power; }
      else if (freq >= 13 && freq < 30) { beta = beta + power; }
      if (freq >= 7 && freq <= 13 && power > peakP) {
        peakP = power;
        peakF = freq;
      }
    }
  }
  outBuf[c * 5u] = delta;
  outBuf[c * 5u + 1u] = theta;
  outBuf[c * 5u + 2u] = alpha;
  outBuf[c * 5u + 3u] = beta;
  outBuf[c * 5u + 4u] = peakF;
}
