struct Params {
  mols: u32,
  words: u32,
  actives: u32,
  _pad0: u32,
  _pad1: u32,
  _pad2: u32,
  _pad3: u32,
  _pad4: u32,
}

@group(0) @binding(0) var<storage, read> inBuf: array<i32>;
@group(0) @binding(1) var<storage, read_write> outBuf: array<i32>;
@group(0) @binding(2) var<uniform> params: Params;

fn bitCount(value: u32) -> u32 {
  var n = value;
  var count = 0u;
  loop {
    if (n == 0u) { break; }
    count = count + (n & 1u);
    n = n >> 1u;
  }
  return count;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  let m = gid.x;
  if (m >= params.mols) { return; }
  var bestInter = 0u;
  var bestUni = 1u;
  var nearest = -1;
  for (var a = 0u; a < params.actives; a = a + 1u) {
    let activeIndex = u32(inBuf[params.mols * params.words + a]);
    if (activeIndex == m) { continue; }
    var inter = 0u;
    var uni = 0u;
    for (var w = 0u; w < params.words; w = w + 1u) {
      let left = u32(inBuf[m * params.words + w]);
      let right = u32(inBuf[activeIndex * params.words + w]);
      inter = inter + bitCount(left & right);
      uni = uni + bitCount(left | right);
    }
    if (uni > 0u && inter * bestUni > bestInter * uni) {
      bestInter = inter;
      bestUni = uni;
      nearest = i32(activeIndex);
    }
  }
  outBuf[m * 2u] = i32((bestInter * 1000u) / bestUni);
  outBuf[m * 2u + 1u] = nearest;
}
