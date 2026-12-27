struct Params {
  channels: u32,
  samples: u32,
  window: u32,
  step: u32,
  windows: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
}

@group(0) @binding(0) var<storage, read> eeg: array<i32>;
@group(0) @binding(1) var<storage, read_write> lineSums: array<i32>;
@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  let index = gid.x;
  let total = params.windows * params.channels;
  if (index >= total) {
    return;
  }
  let windowIndex = index / params.channels;
  let channel = index % params.channels;
  let start = windowIndex * params.step;
  let base = channel * params.samples + start;
  // i32 accumulation matches the CPU Int32 line-length reference, including wrap.
  var sum = 0;
  for (var i = 1u; i < params.window; i = i + 1u) {
    let delta = eeg[base + i] - eeg[base + i - 1u];
    sum = sum + abs(delta);
  }
  lineSums[index] = sum;
}
