struct Params {
  n: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
  _pad3: u32,
  _pad4: u32,
  _pad5: u32,
  _pad6: u32,
}

@group(0) @binding(0) var<storage, read> inBuf: array<i32>;
@group(0) @binding(1) var<storage, read_write> outBuf: array<i32>;
@group(0) @binding(2) var<uniform> params: Params;

fn isqrt(n: u32) -> u32 {
  if (n < 2u) { return n; }
  var x = n;
  var y = (x + 1u) / 2u;
  loop {
    if (y >= x) { break; }
    x = y;
    y = (x + n / x) / 2u;
  }
  return x;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  if (gid.x != 0u) { return; }
  let n = params.n;
  if (n < 3u) {
    outBuf[0] = 0; outBuf[1] = 0; outBuf[2] = 0; outBuf[3] = 0;
    return;
  }
  var sum = 0;
  for (var i = 0u; i < n; i = i + 1u) { sum = sum + inBuf[i]; }
  let mean = sum / i32(n);
  var varSum = 0;
  for (var i = 0u; i < n; i = i + 1u) {
    let d = inBuf[i] - mean;
    varSum = varSum + d * d;
  }
  let sd = i32(isqrt(u32(varSum / i32(n))));
  var num = 0;
  var den = 0;
  for (var i = 1u; i < n; i = i + 1u) {
    num = num + (inBuf[i] - mean) * (inBuf[i - 1u] - mean);
    den = den + (inBuf[i - 1u] - mean) * (inBuf[i - 1u] - mean);
  }
  outBuf[0] = i32(n);
  outBuf[1] = mean;
  outBuf[2] = select(0, (sd * 100000) / mean, mean != 0);
  outBuf[3] = select(0, (num * 1000) / den, den != 0);
}
