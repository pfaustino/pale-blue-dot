use anyhow::{anyhow, Result};
use flate2::read::DeflateDecoder;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub method: u16,
    pub comp_size: u32,
    pub uncomp_size: u32,
    pub local_off: u32,
}

pub fn read_zip_entries(buf: &[u8]) -> Result<Vec<ZipEntry>> {
    let mut eocd = None;
    if buf.len() >= 22 {
        for i in (0..=buf.len() - 22).rev() {
            if u32::from_le_bytes(buf[i..i + 4].try_into().unwrap()) == 0x06054b50 {
                eocd = Some(i);
                break;
            }
        }
    }
    let eocd = eocd.ok_or_else(|| anyhow!("ZIP EOCD not found"))?;
    let count = u16::from_le_bytes(buf[eocd + 10..eocd + 12].try_into().unwrap()) as usize;
    let mut offset = u32::from_le_bytes(buf[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    let mut entries = Vec::new();
    for _ in 0..count {
        if offset + 46 > buf.len()
            || u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap()) != 0x02014b50
        {
            return Err(anyhow!("bad ZIP central directory"));
        }
        let method = u16::from_le_bytes(buf[offset + 10..offset + 12].try_into().unwrap());
        let comp_size = u32::from_le_bytes(buf[offset + 20..offset + 24].try_into().unwrap());
        let uncomp_size = u32::from_le_bytes(buf[offset + 24..offset + 28].try_into().unwrap());
        let name_len = u16::from_le_bytes(buf[offset + 28..offset + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(buf[offset + 30..offset + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(buf[offset + 32..offset + 34].try_into().unwrap()) as usize;
        let local_off = u32::from_le_bytes(buf[offset + 42..offset + 46].try_into().unwrap());
        let name = String::from_utf8_lossy(&buf[offset + 46..offset + 46 + name_len]).to_string();
        entries.push(ZipEntry {
            name,
            method,
            comp_size,
            uncomp_size,
            local_off,
        });
        offset += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

pub fn extract_entry(buf: &[u8], entry: &ZipEntry) -> Result<Vec<u8>> {
    let local = entry.local_off as usize;
    if local + 30 > buf.len()
        || u32::from_le_bytes(buf[local..local + 4].try_into().unwrap()) != 0x04034b50
    {
        return Err(anyhow!("bad ZIP local header"));
    }
    let name_len = u16::from_le_bytes(buf[local + 26..local + 28].try_into().unwrap()) as usize;
    let extra_len = u16::from_le_bytes(buf[local + 28..local + 30].try_into().unwrap()) as usize;
    let data_start = local + 30 + name_len + extra_len;
    let data_end = data_start + entry.comp_size as usize;
    if data_end > buf.len() {
        return Err(anyhow!("ZIP entry truncated"));
    }
    let data = &buf[data_start..data_end];
    match entry.method {
        0 => Ok(data.to_vec()),
        8 => {
            let mut decoder = DeflateDecoder::new(data);
            let mut out = Vec::with_capacity(entry.uncomp_size as usize);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        other => Err(anyhow!("unsupported ZIP method {other}")),
    }
}

pub fn extract_zip(buf: &[u8], dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir)?;
    for entry in read_zip_entries(buf)? {
        if entry.name.ends_with('/') {
            continue;
        }
        if entry.name.contains("..") {
            return Err(anyhow!("refusing ZIP path {}", entry.name));
        }
        let data = extract_entry(buf, &entry)?;
        let target = dest_dir.join(&entry.name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(target, data)?;
    }
    Ok(())
}

pub fn extract_named_entry(buf: &[u8], name: &str) -> Result<Vec<u8>> {
    let entries = read_zip_entries(buf)?;
    let entry = entries
        .iter()
        .find(|e| e.name == name || e.name.ends_with(&format!("/{name}")) || e.name.ends_with(name))
        .ok_or_else(|| anyhow!("ZIP entry not found: {name}"))?;
    extract_entry(buf, entry)
}

fn crc32(buf: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in buf {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

pub fn zip_store(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut chunks = Vec::new();
    let mut centrals = Vec::new();
    let mut offset = 0u32;
    // 2026-01-01 00:00:00 UTC DOS stamp used by the Node packer.
    let time: u16 = 0;
    let day: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;
    for (name, data) in files {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let mut local = vec![0u8; 30];
        local[0..4].copy_from_slice(&0x04034b50u32.to_le_bytes());
        local[4..6].copy_from_slice(&20u16.to_le_bytes());
        local[10..12].copy_from_slice(&time.to_le_bytes());
        local[12..14].copy_from_slice(&day.to_le_bytes());
        local[14..18].copy_from_slice(&crc.to_le_bytes());
        local[18..22].copy_from_slice(&(data.len() as u32).to_le_bytes());
        local[22..26].copy_from_slice(&(data.len() as u32).to_le_bytes());
        local[26..28].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        chunks.extend_from_slice(&local);
        chunks.extend_from_slice(name_bytes);
        chunks.extend_from_slice(data);
        let mut central = vec![0u8; 46];
        central[0..4].copy_from_slice(&0x02014b50u32.to_le_bytes());
        central[4..6].copy_from_slice(&20u16.to_le_bytes());
        central[6..8].copy_from_slice(&20u16.to_le_bytes());
        central[12..14].copy_from_slice(&time.to_le_bytes());
        central[14..16].copy_from_slice(&day.to_le_bytes());
        central[16..20].copy_from_slice(&crc.to_le_bytes());
        central[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());
        central[24..28].copy_from_slice(&(data.len() as u32).to_le_bytes());
        central[28..30].copy_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central[42..46].copy_from_slice(&offset.to_le_bytes());
        centrals.extend_from_slice(&central);
        centrals.extend_from_slice(name_bytes);
        offset += (local.len() + name_bytes.len() + data.len()) as u32;
    }
    let mut end = vec![0u8; 22];
    end[0..4].copy_from_slice(&0x06054b50u32.to_le_bytes());
    end[8..10].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[10..12].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[12..16].copy_from_slice(&(centrals.len() as u32).to_le_bytes());
    end[16..20].copy_from_slice(&offset.to_le_bytes());
    let mut out = chunks;
    out.extend_from_slice(&centrals);
    out.extend_from_slice(&end);
    out
}

pub fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    Ok(())
}
