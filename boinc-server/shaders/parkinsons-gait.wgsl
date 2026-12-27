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

struct I64 {
  hi: i32,
  lo: u32,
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

fn fromI32(v: i32) -> I64 { return I64(v >> 31u, bitcast<u32>(v)); }

fn i64Neg(v: I64) -> I64 {
  let lo = ~v.lo + 1u;
  var hi = ~v.hi;
  if (lo == 0u) { hi = hi + 1; }
  return I64(hi, lo);
}

fn i64Add(a: I64, b: I64) -> I64 {
  let lo = a.lo + b.lo;
  var carry = 0;
  if (lo < a.lo) { carry = 1; }
  return I64(a.hi + b.hi + carry, lo);
}

fn i64AddI32(a: I64, v: i32) -> I64 { return i64Add(a, fromI32(v)); }

fn i64MulI32(a: I64, b: i32) -> I64 {
  let neg = (a.hi < 0) != (b < 0);
  var left = a;
  if (a.hi < 0) { left = i64Neg(a); }
  let right = bitcast<u32>(abs(b));
  let a0 = left.lo & 0xffffu;
  let a1 = left.lo >> 16u;
  let a2 = bitcast<u32>(left.hi) & 0xffffu;
  let b0 = right & 0xffffu;
  let b1 = right >> 16u;
  let p0 = a0 * b0;
  let p1 = a1 * b0 + a0 * b1;
  let p2 = a2 * b0 + a1 * b1;
  let p3 = (bitcast<u32>(left.hi) >> 16u) * b0 + a2 * b1;
  let w0 = p0 & 0xffffu;
  let c1 = (p0 >> 16u) + (p1 & 0xffffu);
  let w1 = c1 & 0xffffu;
  let c2 = (p1 >> 16u) + (p2 & 0xffffu) + (c1 >> 16u);
  let w2 = c2 & 0xffffu;
  let c3 = (p2 >> 16u) + (p3 & 0xffffu) + (c2 >> 16u);
  let w3 = c3 & 0xffffu;
  let product = I64(bitcast<i32>((w3 << 16u) | w2), (w1 << 16u) | w0);
  if (neg) { return i64Neg(product); }
  return product;
}

fn i64CmpAbs(a: I64, b: I64) -> i32 {
  var left = a;
  var right = b;
  if (a.hi < 0) { left = i64Neg(a); }
  if (b.hi < 0) { right = i64Neg(b); }
  let leftHi = bitcast<u32>(left.hi);
  let rightHi = bitcast<u32>(right.hi);
  if (leftHi != rightHi) {
    if (leftHi > rightHi) { return 1; }
    return -1;
  }
  if (left.lo == right.lo) { return 0; }
  if (left.lo > right.lo) { return 1; }
  return -1;
}

fn i64Bit(v: I64, bit: u32) -> u32 {
  if (bit >= 32u) { return (bitcast<u32>(v.hi) >> (bit - 32u)) & 1u; }
  return (v.lo >> bit) & 1u;
}

fn i64DivI32(numer: I64, denom: i32) -> i32 {
  if (denom == 0) { return 0; }
  let neg = (numer.hi < 0) != (denom < 0);
  var n = numer;
  if (numer.hi < 0) { n = i64Neg(numer); }
  let d = fromI32(abs(denom));
  var quotLo = 0u;
  var rem = I64(0, 0u);
  for (var step = 0u; step < 64u; step = step + 1u) {
    let bit = 63u - step;
    rem = i64Add(rem, rem);
    if (i64Bit(n, bit) == 1u) { rem = i64AddI32(rem, 1); }
    if (i64CmpAbs(rem, d) >= 0) {
      rem = i64Add(rem, i64Neg(d));
      if (bit < 32u) { quotLo = quotLo | (1u << bit); }
    }
  }
  var q = bitcast<i32>(quotLo);
  if (neg) { q = -q; }
  return q;
}

fn mulDiv(a: i32, b: i32, d: i32) -> i32 {
  return i64DivI32(i64MulI32(fromI32(a), b), d);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  if (gid.x != 0u) { return; }
  let n = params.n;
  if (n < 3u) {
    outBuf[0] = 0; outBuf[1] = 0; outBuf[2] = 0; outBuf[3] = 0;
    return;
  }
  var sum = I64(0, 0u);
  for (var i = 0u; i < n; i = i + 1u) { sum = i64AddI32(sum, inBuf[i] / 1000); }
  let mean = i64DivI32(sum, i32(n));
  var varSum = I64(0, 0u);
  for (var i = 0u; i < n; i = i + 1u) {
    let d = inBuf[i] / 1000 - mean;
    varSum = i64AddI32(varSum, d * d);
  }
  let variance = i64DivI32(varSum, i32(n));
  let sd = i32(isqrt(bitcast<u32>(variance)));
  var num = I64(0, 0u);
  var den = I64(0, 0u);
  for (var i = 1u; i < n; i = i + 1u) {
    let a = inBuf[i] / 1000 - mean;
    let b = inBuf[i - 1u] / 1000 - mean;
    num = i64AddI32(num, a * b);
    den = i64AddI32(den, b * b);
  }
  outBuf[0] = i32(n);
  outBuf[1] = mean;
  outBuf[2] = select(0, mulDiv(sd, 100000, mean), mean != 0);
  var corr = 0;
  if (den.hi == 0 && den.lo > 0u && den.lo <= 2147483647u) {
    corr = i64DivI32(i64MulI32(num, 1000), bitcast<i32>(den.lo));
  }
  outBuf[3] = corr;
}
