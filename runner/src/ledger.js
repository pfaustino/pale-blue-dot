"use strict";

const fs = require("fs");
const path = require("path");
const { canonicalStringify, sha256Hex } = require("./canonical");

const GENESIS = "0".repeat(64);

class Ledger {
  constructor(filePath) {
    this.filePath = filePath;
    this.entries = [];
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    if (fs.existsSync(filePath)) {
      const text = fs.readFileSync(filePath, "utf8");
      for (const line of text.split("\n")) {
        if (!line.trim()) continue;
        this.entries.push(JSON.parse(line));
      }
      this.assertValid();
    }
  }

  lastHash() {
    if (this.entries.length === 0) return GENESIS;
    return this.entries[this.entries.length - 1].hash;
  }

  append(type, payload) {
    const entry = {
      seq: this.entries.length + 1,
      ts: new Date().toISOString(),
      type,
      payload,
      prevHash: this.lastHash(),
    };
    entry.hash = sha256Hex(canonicalStringify(entry));
    fs.appendFileSync(this.filePath, JSON.stringify(entry) + "\n", "utf8");
    this.entries.push(entry);
    return entry;
  }

  assertValid() {
    let prev = GENESIS;
    for (let i = 0; i < this.entries.length; i++) {
      const entry = this.entries[i];
      if (entry.seq !== i + 1) {
        throw new Error("ledger sequence break at " + (i + 1));
      }
      if (entry.prevHash !== prev) {
        throw new Error("ledger hash chain break at seq " + entry.seq);
      }
      const copy = { ...entry };
      delete copy.hash;
      const expected = sha256Hex(canonicalStringify(copy));
      if (entry.hash !== expected) {
        throw new Error("ledger entry hash mismatch at seq " + entry.seq);
      }
      prev = entry.hash;
    }
    return true;
  }

  toJSON() {
    return {
      genesis: GENESIS,
      length: this.entries.length,
      tip: this.lastHash(),
      entries: this.entries,
    };
  }

  toCSV() {
    const header = [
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
    const rows = [header.join(",")];
    for (const entry of this.entries) {
      const p = entry.payload || {};
      const cells = [
        entry.seq,
        entry.ts,
        entry.type,
        p.unitId || "",
        p.role || "",
        p.sha256 || "",
        p.credits != null ? p.credits : "",
        p.usd != null ? p.usd : "",
        p.computeLane || "",
        p.gpuName || "",
        entry.hash,
        entry.prevHash,
      ].map(csvEscape);
      rows.push(cells.join(","));
    }
    return rows.join("\n") + "\n";
  }
}

function csvEscape(value) {
  const s = String(value);
  if (/[",\n]/.test(s)) return '"' + s.replace(/"/g, '""') + '"';
  return s;
}

module.exports = { Ledger, GENESIS };
