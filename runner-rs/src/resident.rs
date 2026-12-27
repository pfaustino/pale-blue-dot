use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ResidentEntry<T> {
    pub key: String,
    pub buffer: T,
    pub bytes: usize,
    pub used: u64,
}

pub struct PipelineCache<T> {
    pipelines: HashMap<String, T>,
}

impl<T> PipelineCache<T> {
    pub fn new() -> Self {
        Self {
            pipelines: HashMap::new(),
        }
    }

    pub fn key(shader_id: &str, source_hash: &str) -> String {
        format!("{shader_id}:{source_hash}")
    }

    pub fn get(&self, shader_id: &str, source_hash: &str) -> Option<&T> {
        self.pipelines.get(&Self::key(shader_id, source_hash))
    }

    pub fn set(&mut self, shader_id: &str, source_hash: &str, pipeline: T) -> &T {
        let key = Self::key(shader_id, source_hash);
        self.pipelines.insert(key.clone(), pipeline);
        self.pipelines.get(&key).unwrap()
    }

    pub fn clear(&mut self) {
        self.pipelines.clear();
    }

    pub fn size(&self) -> usize {
        self.pipelines.len()
    }
}

pub struct ResidentCache<T> {
    max_bytes: usize,
    entries: HashMap<String, ResidentEntry<T>>,
    bytes: usize,
    clock: u64,
}

impl<T> ResidentCache<T> {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
            entries: HashMap::new(),
            bytes: 0,
            clock: 0,
        }
    }

    pub fn get(&mut self, key: &str) -> Option<&ResidentEntry<T>> {
        if let Some(entry) = self.entries.get_mut(key) {
            self.clock += 1;
            entry.used = self.clock;
        }
        self.entries.get(key)
    }

    pub fn remember(&mut self, key: &str, buffer: T, bytes: usize) -> Option<&ResidentEntry<T>> {
        if let Some(previous) = self.entries.remove(key) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.evict_if_needed(bytes);
        if bytes > self.max_bytes {
            return None;
        }
        self.clock += 1;
        self.entries.insert(
            key.to_string(),
            ResidentEntry {
                key: key.to_string(),
                buffer,
                bytes,
                used: self.clock,
            },
        );
        self.bytes += bytes;
        self.entries.get(key)
    }

    fn evict_if_needed(&mut self, needed: usize) {
        while !self.entries.is_empty() && self.bytes + needed > self.max_bytes {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone());
            let Some(oldest) = oldest else { break };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    pub fn stats(&self) -> (usize, usize, usize) {
        (self.entries.len(), self.bytes, self.max_bytes)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }
}

pub fn lung_resident_key(packed: &[i32]) -> String {
    let mut bytes = Vec::with_capacity(packed.len() * 4);
    for v in packed {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    crate::canonical::sha256_hex(&bytes)
}
