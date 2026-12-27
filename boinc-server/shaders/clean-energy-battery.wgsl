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
  let i = gid.x;
  if (i >= params.n) { return; }
  let ehull = inBuf[i * 4u];
  let gap = inBuf[i * 4u + 1u];
  let slme = inBuf[i * 4u + 2u];
  let flags = inBuf[i * 4u + 3u];
  let stable = select(0, 1, ehull >= 0 && ehull <= 50000);
  let electrolyte = select(0, 1, (flags & 1) != 0 && ehull >= 0 && ehull <= 10000 && gap >= 3000);
  let pv = select(0, slme, stable == 1 && slme > 0);
  outBuf[i * 3u] = electrolyte;
  outBuf[i * 3u + 1u] = pv;
  outBuf[i * 3u + 2u] = stable;
}
