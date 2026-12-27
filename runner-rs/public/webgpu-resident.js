"use strict";

function createPipelineCache() {
  const pipelines = new Map();
  return {
    key(shaderId, sourceHash) {
      return String(shaderId || "") + ":" + String(sourceHash || "");
    },
    get(shaderId, sourceHash) {
      return pipelines.get(this.key(shaderId, sourceHash)) || null;
    },
    set(shaderId, sourceHash, pipeline) {
      pipelines.set(this.key(shaderId, sourceHash), pipeline);
      return pipeline;
    },
    clear() {
      pipelines.clear();
    },
    size() {
      return pipelines.size;
    },
  };
}

function createResidentCache(options) {
  const opts = options || {};
  const maxBytes = Math.max(1, Number(opts.maxBytes) || 256 * 1024 * 1024);
  const destroy = typeof opts.destroy === "function" ? opts.destroy : function () {};
  const entries = new Map();
  let bytes = 0;
  let clock = 0;

  function evictIfNeeded(needed) {
    while (entries.size && bytes + needed > maxBytes) {
      let oldestKey = null;
      let oldestUsed = Infinity;
      for (const [key, entry] of entries) {
        if (entry.used < oldestUsed) {
          oldestUsed = entry.used;
          oldestKey = key;
        }
      }
      if (oldestKey == null) break;
      const entry = entries.get(oldestKey);
      entries.delete(oldestKey);
      bytes -= entry.bytes;
      destroy(entry, oldestKey);
    }
  }

  return {
    get(key) {
      const entry = entries.get(key);
      if (!entry) return null;
      entry.used = ++clock;
      return entry;
    },
    remember(key, entry) {
      if (entries.has(key)) {
        const previous = entries.get(key);
        bytes -= previous.bytes;
        destroy(previous, key);
        entries.delete(key);
      }
      const record = { key, buffer: entry.buffer, bytes: entry.bytes, used: ++clock };
      evictIfNeeded(record.bytes);
      if (record.bytes > maxBytes) {
        destroy(record, key);
        return null;
      }
      entries.set(key, record);
      bytes += record.bytes;
      return record;
    },
    clear() {
      for (const [key, entry] of entries) destroy(entry, key);
      entries.clear();
      bytes = 0;
    },
    stats() {
      return { entries: entries.size, bytes, maxBytes };
    },
  };
}

if (typeof module !== "undefined" && module.exports) {
  module.exports = { createPipelineCache, createResidentCache };
}

if (typeof window !== "undefined") {
  window.PBDWebGPUResident = { createPipelineCache, createResidentCache };
}
