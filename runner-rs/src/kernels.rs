use crate::progress;
use rayon::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

fn note_chunk(done: &AtomicU64, total: u64) {
    crate::power::wait_while_throttled();
    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
    if n == total || n % 8 == 0 {
        progress::set_compute_done(n);
    }
}

#[derive(Clone, Copy, Debug)]
struct I64 {
    hi: i32,
    lo: u32,
}

fn i32v(v: i32) -> i32 {
    v
}

fn idiv(a: i32, b: i32) -> i32 {
    if b == 0 {
        0
    } else {
        a / b
    }
}

pub fn isqrt(n: u32) -> u32 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

fn from_i32(v: i32) -> I64 {
    I64 {
        hi: v >> 31,
        lo: v as u32,
    }
}

fn i64_neg(v: I64) -> I64 {
    let lo = (!v.lo).wrapping_add(1);
    let hi = (!v.hi).wrapping_add(if lo == 0 { 1 } else { 0 });
    I64 { hi, lo }
}

fn i64_add(a: I64, b: I64) -> I64 {
    let lo = a.lo.wrapping_add(b.lo);
    let carry = if lo < a.lo { 1 } else { 0 };
    I64 {
        hi: a.hi.wrapping_add(b.hi).wrapping_add(carry),
        lo,
    }
}

fn i64_add_i32(a: I64, v: i32) -> I64 {
    i64_add(a, from_i32(v))
}

fn i64_mul_i32(a: I64, b: i32) -> I64 {
    let neg = (a.hi < 0) != (b < 0);
    let left = if a.hi < 0 { i64_neg(a) } else { a };
    let right = b.unsigned_abs();
    let a0 = left.lo & 0xffff;
    let a1 = left.lo >> 16;
    let a2 = (left.hi as u32) & 0xffff;
    let b0 = right & 0xffff;
    let b1 = right >> 16;
    let p0 = a0 * b0;
    let p1 = a1 * b0 + a0 * b1;
    let p2 = a2 * b0 + a1 * b1;
    let p3 = ((left.hi as u32) >> 16) * b0 + a2 * b1;
    let w0 = p0 & 0xffff;
    let c1 = (p0 >> 16) + (p1 & 0xffff);
    let w1 = c1 & 0xffff;
    let c2 = (p1 >> 16) + (p2 & 0xffff) + (c1 >> 16);
    let w2 = c2 & 0xffff;
    let c3 = (p2 >> 16) + (p3 & 0xffff) + (c2 >> 16);
    let w3 = c3 & 0xffff;
    let product = I64 {
        hi: ((w3 << 16) | w2) as i32,
        lo: (w1 << 16) | w0,
    };
    if neg {
        i64_neg(product)
    } else {
        product
    }
}

fn i64_cmp_abs(a: I64, b: I64) -> i32 {
    let left = if a.hi < 0 { i64_neg(a) } else { a };
    let right = if b.hi < 0 { i64_neg(b) } else { b };
    let left_hi = left.hi as u32;
    let right_hi = right.hi as u32;
    if left_hi != right_hi {
        return if left_hi > right_hi { 1 } else { -1 };
    }
    if left.lo == right.lo {
        0
    } else if left.lo > right.lo {
        1
    } else {
        -1
    }
}

fn i64_bit(v: I64, bit: u32) -> u32 {
    if bit >= 32 {
        ((v.hi as u32) >> (bit - 32)) & 1
    } else {
        (v.lo >> bit) & 1
    }
}

fn i64_div_i32(numer: I64, denom: i32) -> i32 {
    if denom == 0 {
        return 0;
    }
    let neg = (numer.hi < 0) != (denom < 0);
    let n = if numer.hi < 0 { i64_neg(numer) } else { numer };
    let d = from_i32(denom.abs());
    let mut quot_hi = 0u32;
    let mut quot_lo = 0u32;
    let mut rem = I64 { hi: 0, lo: 0 };
    for step in 0..64u32 {
        let bit = 63 - step;
        rem = i64_add(rem, rem);
        if i64_bit(n, bit) == 1 {
            rem = i64_add_i32(rem, 1);
        }
        if i64_cmp_abs(rem, d) >= 0 {
            rem = i64_add(rem, i64_neg(d));
            if bit >= 32 {
                quot_hi |= 1 << (bit - 32);
            } else {
                quot_lo |= 1 << bit;
            }
        }
    }
    let q = (((quot_hi as u64) << 32) | quot_lo as u64) as i64;
    let signed = if neg { -q } else { q };
    signed as i32
}

fn i64_to_i32(v: I64) -> i32 {
    v.lo as i32
}

fn mul_div(a: i32, b: i32, d: i32) -> i32 {
    i64_div_i32(i64_mul_i32(from_i32(a), b), d)
}

fn wrapping_mul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

pub fn lung_score_pose(input: &[i32], pose_index: u32, n_pocket: u32, n_lig: u32, lig_off: usize) -> i32 {
    let dx = (pose_index / 9) as i32 - 1;
    let dy = ((pose_index / 3) % 3) as i32 - 1;
    let dz = (pose_index % 3) as i32 - 1;
    let mut energy = from_i32(0);
    for li in 0..n_lig as usize {
        let lx = input[lig_off + li * 4].wrapping_add(dx * 1000);
        let ly = input[lig_off + li * 4 + 1].wrapping_add(dy * 1000);
        let lz = input[lig_off + li * 4 + 2].wrapping_add(dz * 1000);
        let le = input[lig_off + li * 4 + 3];
        for pi in 0..n_pocket as usize {
            let ddx = lx.wrapping_sub(input[pi * 4]);
            let ddy = ly.wrapping_sub(input[pi * 4 + 1]);
            let ddz = lz.wrapping_sub(input[pi * 4 + 2]);
            let dist2 = wrapping_mul(ddx, ddx)
                .wrapping_add(wrapping_mul(ddy, ddy))
                .wrapping_add(wrapping_mul(ddz, ddz)) as u32;
            let mut r = isqrt(dist2) as i32;
            if r < 800 {
                r = 800;
            }
            let t = idiv(3600 * 1024, r);
            let t2 = idiv(wrapping_mul(t, t), 1024);
            let t4 = idiv(wrapping_mul(t2, t2), 1024);
            let t6 = idiv(wrapping_mul(t4, t2), 1024);
            let t12 = mul_div(t6, t6, 1024);
            energy = i64_add_i32(energy, idiv(wrapping_mul(166, t12.wrapping_sub(2 * t6)), 1000));
            let polar = (le == 7 || le == 8) && (input[pi * 4 + 3] == 7 || input[pi * 4 + 3] == 8);
            if polar && r < 3200 {
                energy = i64_add_i32(energy, -200);
            }
        }
    }
    i64_to_i32(energy)
}

pub fn lung_kernel(input: &[i32], params: &[u32]) -> Vec<i32> {
    let n_pocket = params[0];
    let poses = params[2];
    let table_offset = params[3];
    let n_ligands = if table_offset != 0 { params[1] } else { 1 };
    let mut out = vec![0i32; (n_ligands * poses) as usize];
    let total = n_ligands as u64;
    progress::set_compute_total(total.max(1));
    let done = AtomicU64::new(0);
    out.par_chunks_mut(poses as usize)
        .enumerate()
        .for_each(|(ligand, chunk)| {
            let atom_offset = if table_offset != 0 {
                input[table_offset as usize + ligand * 2] as usize
            } else {
                (n_pocket * 4) as usize
            };
            let atom_count = if table_offset != 0 {
                input[table_offset as usize + ligand * 2 + 1] as u32
            } else {
                params[1]
            };
            for pose in 0..poses {
                chunk[pose as usize] = lung_score_pose(input, pose, n_pocket, atom_count, atom_offset);
            }
            note_chunk(&done, total.max(1));
        });
    progress::set_compute_done(total.max(1));
    out
}

pub fn parkinsons_kernel(input: &[i32], params: &[u32]) -> Vec<i32> {
    let n = params[0] as usize;
    let mut out = vec![0i32; 4];
    if n < 3 {
        return out;
    }
    progress::set_compute_total(n as u64);
    let mut sum = from_i32(0);
    for i in 0..n {
        sum = i64_add_i32(sum, idiv(input[i], 1000));
        if i % 4096 == 0 {
            crate::power::wait_while_throttled();
            progress::set_compute_done(i as u64);
        }
    }
    let mean = i64_div_i32(sum, n as i32);
    let mut var_sum = from_i32(0);
    for i in 0..n {
        let d = idiv(input[i], 1000).wrapping_sub(mean);
        var_sum = i64_add_i32(var_sum, wrapping_mul(d, d));
    }
    let variance = i64_div_i32(var_sum, n as i32);
    let sd = isqrt(variance as u32) as i32;
    out[0] = n as i32;
    out[1] = mean;
    out[2] = if mean != 0 { mul_div(sd, 100000, mean) } else { 0 };
    let mut num = from_i32(0);
    let mut den = from_i32(0);
    for i in 1..n {
        let a = idiv(input[i], 1000).wrapping_sub(mean);
        let b = idiv(input[i - 1], 1000).wrapping_sub(mean);
        num = i64_add_i32(num, wrapping_mul(a, b));
        den = i64_add_i32(den, wrapping_mul(b, b));
    }
    let denom = if den.hi == 0 && den.lo <= 0x7fffffff {
        den.lo as i32
    } else {
        0
    };
    out[3] = if denom != 0 {
        i64_div_i32(i64_mul_i32(num, 1000), denom)
    } else {
        0
    };
    progress::set_compute_done(n as u64);
    out
}

const GOERTZEL_Q13: [i32; 128] = [
    16384, 16379, 16364, 16340, 16305, 16261, 16207, 16143, 16069, 15986, 15893, 15791, 15679, 15557,
    15426, 15286, 15137, 14978, 14811, 14635, 14449, 14256, 14053, 13842, 13623, 13395, 13160, 12916,
    12665, 12406, 12140, 11866, 11585, 11297, 11003, 10702, 10394, 10080, 9760, 9434, 9102, 8765, 8423,
    8076, 7723, 7366, 7005, 6639, 6270, 5897, 5520, 5139, 4756, 4370, 3981, 3590, 3196, 2801, 2404,
    2006, 1606, 1205, 804, 402, 0, -402, -804, -1205, -1606, -2006, -2404, -2801, -3196, -3590, -3981,
    -4370, -4756, -5139, -5520, -5897, -6270, -6639, -7005, -7366, -7723, -8076, -8423, -8765, -9102,
    -9434, -9760, -10080, -10394, -10702, -11003, -11297, -11585, -11866, -12140, -12406, -12665,
    -12916, -13160, -13395, -13623, -13842, -14053, -14256, -14449, -14635, -14811, -14978, -15137,
    -15286, -15426, -15557, -15679, -15791, -15893, -15986, -16069, -16143, -16207, -16261, -16305,
    -16340, -16364, -16379,
];

fn goertzel_power(samples: &[i32], start: usize, n: usize, k: usize) -> i32 {
    let coeff = *GOERTZEL_Q13.get(k).unwrap_or(&0);
    let mut s1 = 0i32;
    let mut s2 = 0i32;
    for i in 0..n {
        let s0 = samples[start + i]
            .wrapping_add(wrapping_mul(coeff, s1) >> 13)
            .wrapping_sub(s2);
        s2 = s1;
        s1 = s0;
    }
    let power = wrapping_mul(s1, s1)
        .wrapping_add(wrapping_mul(s2, s2))
        .wrapping_sub(wrapping_mul(wrapping_mul(coeff, s1), s2) >> 13);
    if power < 0 {
        0
    } else {
        power
    }
}

pub fn alzheimers_kernel(input: &[i32], params: &[u32]) -> Vec<i32> {
    let channels = params[0] as usize;
    let samples = params[1] as usize;
    let srate = params[2];
    let nfft = 256usize;
    let mut out = vec![0i32; channels * 5];
    let total = channels as u64;
    progress::set_compute_total(total.max(1));
    let done = AtomicU64::new(0);
    out.par_chunks_mut(5).enumerate().for_each(|(c, slot)| {
        let base = c * samples;
        let mut delta = 0i32;
        let mut theta = 0i32;
        let mut alpha = 0i32;
        let mut beta = 0i32;
        let mut peak_f = 0i32;
        let mut peak_p = -1i32;
        let windows = if samples >= nfft {
            ((samples - nfft) / (nfft / 2)) + 1
        } else {
            0
        };
        for w in 0..windows {
            let start = base + w * (nfft / 2);
            for k in 1..(nfft / 2) {
                let freq = ((k as u32 * srate) / nfft as u32) as i32;
                let power = goertzel_power(input, start, nfft, k);
                if freq >= 1 && freq < 4 {
                    delta = delta.wrapping_add(power);
                } else if freq >= 4 && freq < 8 {
                    theta = theta.wrapping_add(power);
                } else if freq >= 8 && freq < 13 {
                    alpha = alpha.wrapping_add(power);
                } else if freq >= 13 && freq < 30 {
                    beta = beta.wrapping_add(power);
                }
                if freq >= 7 && freq <= 13 && power > peak_p {
                    peak_p = power;
                    peak_f = freq;
                }
            }
        }
        slot[0] = delta;
        slot[1] = theta;
        slot[2] = alpha;
        slot[3] = beta;
        slot[4] = peak_f;
        note_chunk(&done, total.max(1));
    });
    progress::set_compute_done(total.max(1));
    out
}

pub fn climate_kernel(input: &[i32], params: &[u32]) -> Vec<i32> {
    let n = params[0] as usize;
    let mut out = vec![0i32; 4];
    if n < 2 {
        return out;
    }
    progress::set_compute_total(n as u64);
    let mut sum_x = from_i32(0);
    let mut sum_y = from_i32(0);
    for i in 0..n {
        sum_x = i64_add_i32(sum_x, input[i * 2]);
        sum_y = i64_add_i32(sum_y, input[i * 2 + 1]);
        if i % 4096 == 0 {
            crate::power::wait_while_throttled();
            progress::set_compute_done(i as u64);
        }
    }
    let xbar = i64_div_i32(sum_x, n as i32);
    let ybar = i64_div_i32(sum_y, n as i32);
    let mut num = from_i32(0);
    let mut den = from_i32(0);
    let mut hot = 0i32;
    for i in 0..n {
        let dx = input[i * 2].wrapping_sub(xbar);
        num = i64_add_i32(num, wrapping_mul(dx, input[i * 2 + 1].wrapping_sub(ybar)));
        den = i64_add_i32(den, wrapping_mul(dx, dx));
        if input[i * 2 + 1] > ybar + 500 {
            hot += 1;
        }
    }
    out[0] = n as i32;
    out[1] = ybar;
    let denom = if den.hi == 0 && den.lo <= 0x7fffffff {
        den.lo as i32
    } else {
        0
    };
    out[2] = if denom != 0 {
        i64_div_i32(i64_mul_i32(num, 10000), denom)
    } else {
        0
    };
    out[3] = hot;
    progress::set_compute_done(n as u64);
    out
}

fn bit_count(mut value: u32) -> u32 {
    let mut count = 0;
    while value != 0 {
        count += value & 1;
        value >>= 1;
    }
    count
}

pub fn amr_kernel(input: &[i32], params: &[u32]) -> Vec<i32> {
    let mols = params[0] as usize;
    let words = params[1] as usize;
    let actives = params[2] as usize;
    let mut out = vec![0i32; mols * 2];
    let total = mols as u64;
    progress::set_compute_total(total.max(1));
    let done = AtomicU64::new(0);
    out.par_chunks_mut(2).enumerate().for_each(|(m, slot)| {
        let mut best_inter = 0u32;
        let mut best_uni = 1u32;
        let mut nearest = -1i32;
        for a in 0..actives {
            let active_index = input[mols * words + a] as usize;
            if active_index == m {
                continue;
            }
            let mut inter = 0u32;
            let mut uni = 0u32;
            for w in 0..words {
                let left = input[m * words + w] as u32;
                let right = input[active_index * words + w] as u32;
                inter += bit_count(left & right);
                uni += bit_count(left | right);
            }
            if uni != 0 && inter * best_uni > best_inter * uni {
                best_inter = inter;
                best_uni = uni;
                nearest = active_index as i32;
            }
        }
        slot[0] = if best_uni != 0 {
            ((best_inter * 1000) / best_uni) as i32
        } else {
            0
        };
        slot[1] = nearest;
        note_chunk(&done, total.max(1));
    });
    progress::set_compute_done(total.max(1));
    out
}

pub fn clean_energy_kernel(input: &[i32], params: &[u32]) -> Vec<i32> {
    let n = params[0] as usize;
    let mut out = vec![0i32; n * 3];
    let total = n as u64;
    progress::set_compute_total(total.max(1));
    let done = AtomicU64::new(0);
    out.par_chunks_mut(3).enumerate().for_each(|(i, slot)| {
        let ehull = input[i * 4];
        let gap = input[i * 4 + 1];
        let slme = input[i * 4 + 2];
        let flags = input[i * 4 + 3];
        let stable = if ehull >= 0 && ehull <= 50000 { 1 } else { 0 };
        let electrolyte = if (flags & 1) != 0 && ehull >= 0 && ehull <= 10000 && gap >= 3000 {
            1
        } else {
            0
        };
        let pv = if stable == 1 && slme > 0 { slme } else { 0 };
        slot[0] = electrolyte;
        slot[1] = pv;
        slot[2] = stable;
        note_chunk(&done, total.max(1));
    });
    progress::set_compute_done(total.max(1));
    out
}

pub fn epilepsy_line_length(packed: &[i32], channels: usize, samples: usize, window: usize, step: usize, windows: usize) -> Vec<i32> {
    let mut out = vec![0i32; windows * channels];
    let total = windows as u64;
    progress::set_compute_total(total.max(1));
    let done = AtomicU64::new(0);
    out.par_chunks_mut(channels).enumerate().for_each(|(w, slot)| {
        let start = w * step;
        for c in 0..channels {
            let base = c * samples + start;
            let mut sum = 0i32;
            for i in 1..window {
                let delta = packed[base + i].wrapping_sub(packed[base + i - 1]);
                sum = sum.wrapping_add(delta.abs());
            }
            slot[c] = sum;
        }
        note_chunk(&done, total.max(1));
    });
    progress::set_compute_done(total.max(1));
    out
}

pub fn run_kernel(shader_id: &str, input: &[i32], params: &[u32]) -> anyhow::Result<Vec<i32>> {
    crate::power::wait_while_throttled();
    progress::begin_compute("local-cpu", 0);
    Ok(match shader_id {
        "lung-cancer-docking" => lung_kernel(input, params),
        "parkinsons-gait" => parkinsons_kernel(input, params),
        "alzheimers-spectral" => alzheimers_kernel(input, params),
        "climate-oceans" => climate_kernel(input, params),
        "amr-kmer" => amr_kernel(input, params),
        "clean-energy-battery" => clean_energy_kernel(input, params),
        "epilepsy-line-length" => epilepsy_line_length(
            input,
            params[0] as usize,
            params[1] as usize,
            params[2] as usize,
            params[3] as usize,
            params[4] as usize,
        ),
        other => anyhow::bail!("no CPU kernel for {other}"),
    })
}

#[allow(dead_code)]
fn _keep_i32v(v: i32) -> i32 {
    i32v(v)
}
