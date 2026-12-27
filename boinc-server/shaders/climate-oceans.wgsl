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

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  if (gid.x != 0u) { return; }
  let n = params.n;
  if (n < 2u) {
    outBuf[0] = 0; outBuf[1] = 0; outBuf[2] = 0; outBuf[3] = 0;
    return;
  }
  var sumX = 0;
  var sumY = 0;
  for (var i = 0u; i < n; i = i + 1u) {
    sumX = sumX + inBuf[i * 2u];
    sumY = sumY + inBuf[i * 2u + 1u];
  }
  let xbar = sumX / i32(n);
  let ybar = sumY / i32(n);
  var num = 0;
  var den = 0;
  var hot = 0;
  for (var i = 0u; i < n; i = i + 1u) {
    let dx = inBuf[i * 2u] - xbar;
    num = num + dx * (inBuf[i * 2u + 1u] - ybar);
    den = den + dx * dx;
    if (inBuf[i * 2u + 1u] > ybar + 500) { hot = hot + 1; }
  }
  outBuf[0] = i32(n);
  outBuf[1] = ybar;
  outBuf[2] = select(0, (num * 10000) / den, den != 0);
  outBuf[3] = hot;
}
