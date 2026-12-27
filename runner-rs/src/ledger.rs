use crate::canonical::{canonical_stringify, canonical_stringify_js, sha256_text};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub seq: u64,
    pub ts: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: Value,
    #[serde(rename = "prevHash")]
    pub prev_hash: String,
    pub hash: String,
}

pub struct Ledger {
    pub file_path: PathBuf,
    pub entries: Vec<LedgerEntry>,
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut entries = Vec::new();
        if path.exists() {
            let text = fs::read_to_string(path)?;
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                entries.push(serde_json::from_str(line)?);
            }
        }
        let ledger = Self {
            file_path: path.to_path_buf(),
            entries,
        };
        ledger.assert_valid()?;
        Ok(ledger)
    }

    pub fn last_hash(&self) -> String {
        self.entries
            .last()
            .map(|e| e.hash.clone())
            .unwrap_or_else(|| GENESIS.to_string())
    }

    pub fn append(&mut self, kind: &str, payload: Value) -> Result<LedgerEntry> {
        let mut entry = LedgerEntry {
            seq: self.entries.len() as u64 + 1,
            ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            kind: kind.to_string(),
            payload,
            prev_hash: self.last_hash(),
            hash: String::new(),
        };
        let unsigned = json!({
            "seq": entry.seq,
            "ts": entry.ts,
            "type": entry.kind,
            "payload": entry.payload,
            "prevHash": entry.prev_hash,
        });
        entry.hash = sha256_text(&canonical_stringify_js(&unsigned));
        let line = serde_json::to_string(&entry)? + "\n";
        atomic_append(&self.file_path, line.as_bytes())?;
        self.entries.push(entry.clone());
        Ok(entry)
    }

    pub fn assert_valid(&self) -> Result<()> {
        let mut prev = GENESIS.to_string();
        for (i, entry) in self.entries.iter().enumerate() {
            if entry.seq != (i as u64 + 1) {
                return Err(anyhow!("ledger sequence break at {}", i + 1));
            }
            if entry.prev_hash != prev {
                return Err(anyhow!("ledger hash chain break at seq {}", entry.seq));
            }
            let unsigned = json!({
                "seq": entry.seq,
                "ts": entry.ts,
                "type": entry.kind,
                "payload": entry.payload,
                "prevHash": entry.prev_hash,
            });
            if !entry_hash_matches(&unsigned, &entry.hash) {
                return Err(anyhow!("ledger entry hash mismatch at seq {}", entry.seq));
            }
            prev = entry.hash.clone();
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "genesis": GENESIS,
            "length": self.entries.len(),
            "tip": self.last_hash(),
            "entries": self.entries,
        })
    }

    pub fn to_csv(&self) -> String {
        let header = [
            "seq",
            "ts",
            "type",
            "unitId",
            "role",
            "sha256",
            "credits",
            "usd",
            "computeLane",
            "gpuName",
            "hash",
            "prevHash",
        ];
        let mut rows = vec![header.join(",")];
        for entry in &self.entries {
            let p = &entry.payload;
            let cells = [
                entry.seq.to_string(),
                entry.ts.clone(),
                entry.kind.clone(),
                p.get("unitId").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                p.get("role").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                p.get("sha256").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                p.get("credits").map(|v| v.to_string()).unwrap_or_default(),
                p.get("usd").map(|v| v.to_string()).unwrap_or_default(),
                p.get("computeLane")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                p.get("gpuName").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                entry.hash.clone(),
                entry.prev_hash.clone(),
            ]
            .into_iter()
            .map(csv_escape)
            .collect::<Vec<_>>();
            rows.push(cells.join(","));
        }
        rows.join("\n") + "\n"
    }
}

fn entry_hash_matches(unsigned: &Value, stored: &str) -> bool {
    let js_hash = sha256_text(&canonical_stringify_js(unsigned));
    if stored == js_hash {
        return true;
    }
    // Ledgers already written by this Rust runner hashed serde_json's number
    // Display (`9e-6`). Keep those histories valid after switching to Node's form.
    stored == sha256_text(&canonical_stringify(unsigned))
}

fn csv_escape(value: String) -> String {
    if value.contains([',', '"', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

fn atomic_append(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
