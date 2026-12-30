use regex_lite_fallback::*;

const CHANNELS: [&str; 18] = [
    "FP1-F7", "F7-T7", "T7-P7", "P7-O1", "FP1-F3", "F3-C3", "C3-P3", "P3-O1", "FP2-F4", "F4-C4",
    "C4-P4", "P4-O2", "FP2-F8", "F8-T8", "T8-P8", "P8-O2", "FZ-CZ", "CZ-PZ",
];

mod regex_lite_fallback {
    pub fn is_non_eeg(label: &str) -> bool {
        let upper = label.to_ascii_uppercase();
        [
            "EDF ANNOTATIONS",
            "ECG",
            "EKG",
            "EMG",
            "EOG",
            "MOV",
            "ACC",
            "GYR",
            "TRIG",
            "MARKER",
            "STATUS",
            "RESP",
            "SPO2",
            "TEMP",
            "PHOTIC",
        ]
        .iter()
        .any(|needle| upper.contains(needle))
            || upper.split_whitespace().any(|tok| tok == "HR")
    }
}

#[derive(Debug, Clone)]
pub struct EdfChannel {
    pub label: String,
    pub samples: Vec<f64>,
    pub samples_per_record: usize,
    pub srate: f64,
}

#[derive(Debug, Clone)]
pub struct EdfFile {
    pub channels: Vec<EdfChannel>,
    pub srate: f64,
    pub duration_sec: f64,
    pub truncated: bool,
    pub truncate_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WindowPlan {
    pub srate: f64,
    pub window: usize,
    pub step: usize,
    pub samples: usize,
    pub windows: usize,
    pub channels: usize,
    pub window_sec: f64,
    pub step_sec: f64,
    pub threshold_multiplier: f64,
}

pub fn quantize_sample(value: f64) -> i32 {
    value.mul_add(1000.0, 0.0).round() as i32
}

fn channel_rate(edf: &EdfFile, channel: &EdfChannel) -> f64 {
    if channel.srate > 0.0 {
        channel.srate
    } else {
        edf.srate
    }
}

pub fn is_eeg_channel(channel: &EdfChannel) -> bool {
    let label = channel.label.split_whitespace().collect::<Vec<_>>().join(" ");
    !label.is_empty() && !is_non_eeg(&label)
}

pub fn select_channels(edf: &EdfFile) -> Vec<EdfChannel> {
    let mut preferred = Vec::new();
    for label in CHANNELS {
        if let Some(channel) = edf.channels.iter().find(|item| {
            item.label.replace(' ', "").eq_ignore_ascii_case(label) && is_eeg_channel(item)
        }) {
            preferred.push(channel.clone());
        }
    }
    let pool = if preferred.is_empty() {
        edf.channels.iter().filter(|c| is_eeg_channel(c)).cloned().collect::<Vec<_>>()
    } else {
        preferred
    };
    if pool.is_empty() {
        return Vec::new();
    }
    let rates: Vec<f64> = pool.iter().map(|c| channel_rate(edf, c)).collect();
    let mut counts = std::collections::HashMap::<i64, usize>::new();
    for rate in &rates {
        *counts.entry((rate * 1000.0).round() as i64).or_default() += 1;
    }
    let mut primary = (rates[0] * 1000.0).round() as i64;
    for (rate, count) in &counts {
        if *count > *counts.get(&primary).unwrap_or(&0) {
            primary = *rate;
        }
    }
    pool.into_iter()
        .filter(|c| (channel_rate(edf, c) * 1000.0).round() as i64 == primary)
        .collect()
}

pub fn window_plan(edf: &EdfFile, channels: &[EdfChannel], sweep: Option<&serde_json::Value>) -> WindowPlan {
    let window_sec = sweep
        .and_then(|s| s.get("windowSec"))
        .and_then(|v| v.as_f64())
        .filter(|v| *v > 0.0)
        .unwrap_or(4.0);
    let step_sec = sweep
        .and_then(|s| s.get("stepSec"))
        .and_then(|v| v.as_f64())
        .filter(|v| *v > 0.0)
        .unwrap_or(2.0);
    let srate = channels
        .first()
        .map(|c| channel_rate(edf, c))
        .unwrap_or(edf.srate);
    let window = (window_sec * srate).round().max(2.0) as usize;
    let step = (step_sec * srate).round().max(1.0) as usize;
    let samples = channels.first().map(|c| c.samples.len()).unwrap_or(0);
    let windows = if samples >= window {
        (samples - window) / step + 1
    } else {
        0
    };
    WindowPlan {
        srate,
        window,
        step,
        samples,
        windows,
        channels: channels.len(),
        window_sec,
        step_sec,
        threshold_multiplier: sweep
            .and_then(|s| s.get("thresholdMultiplier"))
            .and_then(|v| v.as_f64())
            .filter(|v| *v > 0.0)
            .unwrap_or(2.5),
    }
}

pub fn pack_eeg(channels: &[EdfChannel]) -> Vec<i32> {
    let samples = channels.first().map(|c| c.samples.len()).unwrap_or(0);
    let mut packed = vec![0i32; channels.len() * samples];
    for (c, channel) in channels.iter().enumerate() {
        for i in 0..samples {
            packed[c * samples + i] = quantize_sample(channel.samples[i]);
        }
    }
    packed
}

pub fn read_edf_file(path: &std::path::Path, max_seconds: Option<f64>) -> anyhow::Result<EdfFile> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut header = [0u8; 256];
    file.read_exact(&mut header)?;
    let header_text = String::from_utf8_lossy(&header);
    let ns = header_text[252..256].trim().parse::<usize>().unwrap_or(0);
    let header_bytes_raw = header_text[184..192].trim().parse::<usize>().unwrap_or(0);
    let header_bytes = if header_bytes_raw >= 256 {
        header_bytes_raw
    } else {
        256 + ns * 256
    };
    let duration = header_text[244..252].trim().parse::<f64>().unwrap_or(1.0);
    let n_records = header_text[236..244].trim().parse::<usize>().unwrap_or(0);
    let mut signal_header = vec![0u8; header_bytes.saturating_sub(256)];
    if !signal_header.is_empty() {
        file.read_exact(&mut signal_header)?;
    }
    let mut full_header = header.to_vec();
    full_header.extend_from_slice(&signal_header);
    let spr_off = 256 + ns * 16 + ns * 80 + ns * 8 + ns * 8 + ns * 8 + ns * 8 + ns * 8 + ns * 80;
    let mut bytes_per_record = 0usize;
    for i in 0..ns {
        let start = spr_off + i * 8;
        let spr = if start + 8 <= full_header.len() {
            parse_f64(&full_header[start..start + 8]) as usize
        } else {
            0
        };
        bytes_per_record += spr * 2;
    }
    let max_seconds = max_seconds.unwrap_or(1800.0);
    let too_big = file_len > 512 * 1024 * 1024 || (n_records as f64) * duration > max_seconds;
    let max_records = if too_big {
        ((max_seconds / duration.max(0.001)).ceil() as usize).max(1)
    } else {
        n_records
    };
    let records_to_read = n_records.min(max_records);
    let need = (header_bytes + records_to_read * bytes_per_record) as u64;
    let bytes = file_len.min(need) as usize;
    let mut buf = vec![0u8; bytes];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut buf)?;
    crate::progress::begin_prepare("Decoding the brain recording");
    crate::progress::set_prepare_progress(0, records_to_read as u64);
    let mut parsed = read_edf(&buf, Some(if too_big { max_seconds } else { n_records as f64 * duration + 1.0 }))?;
    crate::progress::set_prepare_progress(records_to_read as u64, records_to_read as u64);
    if too_big {
        parsed.truncated = true;
        parsed.truncate_reason = Some(format!(
            "capped {} byte / {}s EDF to first {}s to stay within safe RAM",
            file_len,
            ((n_records as f64) * duration).round() as i64,
            max_seconds.round() as i64
        ));
    }
    Ok(parsed)
}

pub fn read_edf(buf: &[u8], max_seconds: Option<f64>) -> anyhow::Result<EdfFile> {
    if buf.len() < 256 {
        anyhow::bail!("EDF header is truncated");
    }
    let header = String::from_utf8_lossy(&buf[..256]);
    let header_bytes_raw = header[184..192].trim().parse::<usize>().unwrap_or(0);
    let n_records = header[236..244].trim().parse::<usize>().unwrap_or(0);
    let duration = header[244..252].trim().parse::<f64>().unwrap_or(1.0);
    let ns = header[252..256].trim().parse::<usize>().unwrap_or(0);
    let header_bytes = if header_bytes_raw >= 256 {
        header_bytes_raw
    } else {
        256 + ns * 256
    };
    let mut off = 256;
    let mut labels = Vec::new();
    for i in 0..ns {
        labels.push(String::from_utf8_lossy(&buf[off + i * 16..off + i * 16 + 16]).trim().to_string());
    }
    off += ns * 16 + ns * 80 + ns * 8;
    let mut phys_min = Vec::new();
    let mut phys_max = Vec::new();
    let mut dig_min = Vec::new();
    let mut dig_max = Vec::new();
    for i in 0..ns {
        phys_min.push(parse_f64(&buf[off + i * 8..off + i * 8 + 8]));
    }
    off += ns * 8;
    for i in 0..ns {
        phys_max.push(parse_f64(&buf[off + i * 8..off + i * 8 + 8]));
    }
    off += ns * 8;
    for i in 0..ns {
        dig_min.push(parse_f64(&buf[off + i * 8..off + i * 8 + 8]));
    }
    off += ns * 8;
    for i in 0..ns {
        dig_max.push(parse_f64(&buf[off + i * 8..off + i * 8 + 8]));
    }
    off += ns * 8 + ns * 80;
    let mut spr = Vec::new();
    for i in 0..ns {
        spr.push(parse_f64(&buf[off + i * 8..off + i * 8 + 8]) as usize);
    }
    off += ns * 8 + ns * 32;
    if off != header_bytes && header_bytes > off {
        off = header_bytes;
    }
    let max_seconds = max_seconds.unwrap_or(1800.0);
    let max_records = if duration > 0.0 {
        ((max_seconds / duration).ceil() as usize).max(1)
    } else {
        n_records
    };
    let records_to_read = n_records.min(max_records);
    let mut channels: Vec<EdfChannel> = labels
        .into_iter()
        .enumerate()
        .map(|(idx, label)| EdfChannel {
            label,
            samples: Vec::new(),
            samples_per_record: spr[idx],
            srate: if duration != 0.0 {
                spr[idx] as f64 / duration
            } else {
                256.0
            },
        })
        .collect();
    for rec in 0..records_to_read {
        if rec == 0 || rec + 1 == records_to_read || rec % 8 == 0 {
            crate::progress::set_prepare_progress(rec as u64, records_to_read as u64);
        }
        for s in 0..ns {
            let n = spr[s];
            for _ in 0..n {
                if off + 2 > buf.len() {
                    break;
                }
                let dig = i16::from_le_bytes([buf[off], buf[off + 1]]) as f64;
                off += 2;
                let denom = (dig_max[s] - dig_min[s]).abs().max(1.0) * (dig_max[s] - dig_min[s]).signum();
                let gain = (phys_max[s] - phys_min[s]) / if (dig_max[s] - dig_min[s]) == 0.0 { 1.0 } else { dig_max[s] - dig_min[s] };
                let _ = denom;
                channels[s].samples.push(phys_min[s] + (dig - dig_min[s]) * gain);
            }
        }
    }
    let truncated = records_to_read < n_records;
    Ok(EdfFile {
        srate: if duration != 0.0 {
            spr.first().copied().unwrap_or(256) as f64 / duration
        } else {
            256.0
        },
        duration_sec: records_to_read as f64 * duration,
        truncated,
        truncate_reason: if truncated {
            Some(format!(
                "capped EDF decode to first {}s of {}s",
                (records_to_read as f64 * duration).round(),
                (n_records as f64 * duration).round()
            ))
        } else {
            None
        },
        channels,
    })
}

fn parse_f64(bytes: &[u8]) -> f64 {
    String::from_utf8_lossy(bytes).trim().parse().unwrap_or(0.0)
}

pub fn parse_summary(text: &str, file_base: &str) -> Vec<(u32, u32)> {
    let mut seizures = Vec::new();
    for block in text.split("File Name:").skip(1) {
        let name = block.lines().next().unwrap_or("").trim();
        if !file_base.is_empty() && !name.contains(file_base) {
            continue;
        }
        let starts: Vec<u32> = block
            .lines()
            .filter_map(|line| {
                let lower = line.to_ascii_lowercase();
                if lower.contains("seizure") && lower.contains("start time") {
                    line.split(':').nth(1)?.split_whitespace().next()?.parse().ok()
                } else {
                    None
                }
            })
            .collect();
        let ends: Vec<u32> = block
            .lines()
            .filter_map(|line| {
                let lower = line.to_ascii_lowercase();
                if lower.contains("seizure") && lower.contains("end time") {
                    line.split(':').nth(1)?.split_whitespace().next()?.parse().ok()
                } else {
                    None
                }
            })
            .collect();
        for (i, start) in starts.iter().enumerate() {
            seizures.push((*start, *ends.get(i).unwrap_or(start)));
        }
    }
    seizures
}

pub fn window_line_lengths(line_sums: &[i32], plan: &WindowPlan) -> Vec<f64> {
    let denom = (plan.window.saturating_sub(1)).max(1) as f64;
    let mut lengths = Vec::new();
    for w in 0..plan.windows {
        let mut sum = 0.0;
        for c in 0..plan.channels {
            sum += line_sums[w * plan.channels + c] as f64 / denom;
        }
        lengths.push(if plan.channels == 0 {
            0.0
        } else {
            sum / plan.channels as f64
        });
    }
    lengths
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut s = values.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[s.len() / 2]
}

pub fn detect(edf: &EdfFile, seizures: &[(u32, u32)], line_sums: &[i32], plan: &WindowPlan) -> serde_json::Value {
    let used = select_channels(edf);
    let lengths = window_line_lengths(line_sums, plan);
    let mut windows = Vec::new();
    for w in 0..plan.windows {
        let start = (w * plan.step) as f64;
        windows.push((
            start / plan.srate,
            (start + plan.window as f64) / plan.srate,
            lengths[w],
        ));
    }
    let scores: Vec<f64> = windows
        .iter()
        .enumerate()
        .map(|(idx, w)| {
            let t = w.0;
            let base: Vec<f64> = windows
                .iter()
                .filter(|b| b.1 <= t - 30.0 && b.0 >= t - 330.0)
                .map(|b| b.2)
                .collect();
            let med = if !base.is_empty() {
                median(&base)
            } else {
                let fallback: Vec<f64> = windows[..idx.max(1)].iter().map(|b| b.2).collect();
                median(&fallback)
            };
            if med != 0.0 {
                w.2 / med
            } else {
                0.0
            }
        })
        .collect();
    let thresh = plan.threshold_multiplier;
    let mut raw = Vec::new();
    for i in 0..windows.len() {
        if scores[i] >= thresh {
            raw.push((windows[i].0, windows[i].1, scores[i]));
        }
    }
    let mut events: Vec<(f64, f64, f64)> = Vec::new();
    for ev in raw {
        if let Some(last) = events.last_mut() {
            if ev.0 - last.1 <= 10.0 {
                last.1 = ev.1;
                last.2 = last.2.max(ev.2);
                continue;
            }
        }
        events.push(ev);
    }
    let mut hits = 0usize;
    let mut matched = std::collections::HashSet::new();
    for sz in seizures {
        if let Some((idx, _)) = events.iter().enumerate().find(|(_, ev)| {
            ev.0 <= sz.1 as f64 + 30.0 && ev.1 >= sz.0 as f64 - 30.0
        }) {
            hits += 1;
            matched.insert(idx);
        }
    }
    let mut tp = 0;
    let mut fn_ = 0;
    let mut fp = 0;
    let mut tn = 0;
    for i in 0..windows.len() {
        let annotated = seizures
            .iter()
            .any(|sz| windows[i].0 < sz.1 as f64 && windows[i].1 > sz.0 as f64);
        let det = scores[i] >= thresh;
        match (annotated, det) {
            (true, true) => tp += 1,
            (true, false) => fn_ += 1,
            (false, true) => fp += 1,
            (false, false) => tn += 1,
        }
    }
    serde_json::json!({
        "channelsUsed": used.len(),
        "detectedEvents": events.iter().map(|e| serde_json::json!({
            "startSec": e.0.round() as i64,
            "endSec": e.1.round() as i64,
            "peakScoreMilli": (e.2 * 1000.0).round() as i64,
        })).collect::<Vec<_>>(),
        "eventHits": hits,
        "falseEvents": events.len() - matched.len(),
        "windowCounts": { "tp": tp, "fn": fn_, "fp": fp, "tn": tn },
        "specificity": if tn + fp != 0 { tn as f64 / (tn + fp) as f64 } else { 0.0 },
        "annotated": !seizures.is_empty(),
        "thresholdMultiplier": thresh,
    })
}
