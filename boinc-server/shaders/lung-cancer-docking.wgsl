struct Params {
  nPocket: u32,
  nLig: u32,
  poses: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
  _pad3: u32,
  _pad4: u32,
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
  let pose = gid.x;
  if (pose >= params.poses) { return; }
  let dx = i32(pose / 9u) - 1;
  let dy = i32((pose / 3u) % 3u) - 1;
  let dz = i32(pose % 3u) - 1;
  let ligOff = params.nPocket * 4u;
  var energy = 0;
  for (var li = 0u; li < params.nLig; li = li + 1u) {
    let lx = inBuf[ligOff + li * 4u] + dx * 1000;
    let ly = inBuf[ligOff + li * 4u + 1u] + dy * 1000;
    let lz = inBuf[ligOff + li * 4u + 2u] + dz * 1000;
    let le = inBuf[ligOff + li * 4u + 3u];
    for (var pi = 0u; pi < params.nPocket; pi = pi + 1u) {
      let ddx = lx - inBuf[pi * 4u];
      let ddy = ly - inBuf[pi * 4u + 1u];
      let ddz = lz - inBuf[pi * 4u + 2u];
      let re = inBuf[pi * 4u + 3u];
      var r = i32(isqrt(u32(ddx * ddx + ddy * ddy + ddz * ddz)));
      if (r < 800) { r = 800; }
      let r2 = r * r;
      let req2 = 3600 * 3600;
      let ratio = (req2 / r2) * 1024 + ((req2 % r2) * 1024) / r2;
      let r6 = (ratio * ratio * ratio) / (1024 * 1024);
      let r12 = (r6 * r6) / 1024;
      energy = energy + (166 * (r12 - 2 * r6)) / 1000;
      let polar = (le == 7 || le == 8) && (re == 7 || re == 8);
      if (polar && r < 3200) { energy = energy - 200; }
    }
  }
  outBuf[pose] = energy;
}
