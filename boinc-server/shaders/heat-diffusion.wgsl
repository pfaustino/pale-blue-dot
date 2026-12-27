struct Params {
  n: u32,
  diffusivityMilli: i32,
  _pad0: u32,
  _pad1: u32,
}

@group(0) @binding(0) var<storage, read> src: array<i32>;
@group(0) @binding(1) var<storage, read_write> dst: array<i32>;
@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  let n = params.n;
  let i = gid.y;
  let j = gid.x;
  if (i >= n || j >= n) {
    return;
  }
  let idx = i * n + j;
  if (i == 0u || j == 0u || i == n - 1u || j == n - 1u) {
    dst[idx] = 0;
    return;
  }
  let c = src[idx];
  let lap = src[idx - n] + src[idx + n] + src[idx - 1u] + src[idx + 1u] - 4 * c;
  dst[idx] = c + (params.diffusivityMilli * lap) / 1000;
}
