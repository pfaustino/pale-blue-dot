"use strict";

const crypto = require("crypto");
const fs = require("fs");
const path = require("path");
const { fetchBuffer, readZipEntries } = require("./datasets");
const zlib = require("zlib");

const DEFAULT_MANIFEST_URL =
  "https://github.com/pfaustino/pale-blue-dot/releases/download/pilot-latest/boinc-manifest.json";
const WAITING = "Waiting for BOINC scheduling server";

function sha256Buf(buf) {
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function serverBase() {
  const raw = process.env.PBD_BOINC_SERVER_URL;
  if (!raw) return null;
  return raw.replace(/\/$/, "");
}

function manifestUrl() {
  const base = serverBase();
  if (base) return base + "/api/boinc/manifest";
  return process.env.PBD_BOINC_MANIFEST_URL || DEFAULT_MANIFEST_URL;
}

function localServerRoot() {
  const candidate = path.join(__dirname, "..", "..", "boinc-server");
  return fs.existsSync(path.join(candidate, "pack.js")) ? candidate : null;
}

function extractZip(zipPath, destDir) {
  const { buf, entries } = readZipEntries(zipPath);
  for (const entry of entries) {
    if (entry.name.endsWith("/")) continue;
    const local = entry.localOff;
    const nameLen = buf.readUInt16LE(local + 26);
    const extraLen = buf.readUInt16LE(local + 28);
    const dataStart = local + 30 + nameLen + extraLen;
    const data = buf.slice(dataStart, dataStart + entry.compSize);
    const out = entry.method === 0 ? data : entry.method === 8 ? zlib.inflateRawSync(data) : null;
    if (!out) throw new Error("unsupported ZIP method " + entry.method);
    const target = path.join(destDir, entry.name);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, out);
  }
}

async function fetchJson(url) {
  const buf = await fetchBuffer(url);
  return JSON.parse(buf.toString("utf8"));
}

async function ensureWorkloadBundle(dataDir) {
  const projectDir = path.join(dataDir, "projects", "pale-blue-dot");
  const marker = path.join(projectDir, "boinc-manifest.json");
  const runner = path.join(projectDir, "workloads", "run-unit.js");

  if (process.env.PBD_OFFLINE === "1" && !serverBase() && localServerRoot()) {
    const { pack } = require(path.join(localServerRoot(), "pack.js"));
    const packedDir = path.join(dataDir, "boinc-cache");
    const packed = pack(packedDir);
    fs.rmSync(projectDir, { recursive: true, force: true });
    fs.mkdirSync(projectDir, { recursive: true });
    extractZip(packed.bundlePath, projectDir);
    fs.writeFileSync(marker, JSON.stringify(packed.manifest, null, 2));
    return { ok: true, projectDir, runner, manifest: packed.manifest, source: "local-offline" };
  }

  const manifest = await fetchJson(manifestUrl());
  if (!manifest || !manifest.sha256 || !manifest.bundle) {
    throw new Error("BOINC manifest is missing bundle metadata");
  }
  if (fs.existsSync(marker) && fs.existsSync(runner)) {
    const cached = JSON.parse(fs.readFileSync(marker, "utf8"));
    if (cached.sha256 === manifest.sha256) {
      return { ok: true, projectDir, runner, manifest, source: "cache" };
    }
  }

  const base = serverBase();
  const bundleUrl = manifest.url
    || (base ? base + (manifest.downloadPath || "/api/boinc/download/" + manifest.bundle) : new URL(manifest.bundle, manifestUrl()).toString());
  const zipBuf = await fetchBuffer(bundleUrl);
  const digest = sha256Buf(zipBuf);
  if (digest !== manifest.sha256) {
    throw new Error("BOINC workload bundle SHA-256 mismatch");
  }
  fs.mkdirSync(path.join(dataDir, "boinc-cache"), { recursive: true });
  const zipPath = path.join(dataDir, "boinc-cache", manifest.bundle);
  fs.writeFileSync(zipPath, zipBuf);
  fs.rmSync(projectDir, { recursive: true, force: true });
  fs.mkdirSync(projectDir, { recursive: true });
  extractZip(zipPath, projectDir);
  fs.writeFileSync(marker, JSON.stringify(manifest, null, 2));
  if (!fs.existsSync(runner)) throw new Error("BOINC workload bundle is missing run-unit.js");
  return { ok: true, projectDir, runner, manifest, source: base ? "server" : "release" };
}

async function requestWork(cause) {
  const base = serverBase();
  if (!base) return null;
  return fetchJson(base + "/api/boinc/get_work?cause=" + encodeURIComponent(cause));
}

async function reportResult(result) {
  const base = serverBase();
  if (!base) return;
  const payload = JSON.stringify(result);
  await new Promise((resolve, reject) => {
    const url = new URL(base + "/api/boinc/report_result");
    const lib = url.protocol === "https:" ? require("https") : require("http");
    const req = lib.request(url, { method: "POST", headers: { "Content-Type": "application/json", "Content-Length": Buffer.byteLength(payload) } }, (res) => {
      res.resume();
      if (res.statusCode && res.statusCode >= 400) reject(new Error("BOINC report_result HTTP " + res.statusCode));
      else resolve();
    });
    req.on("error", reject);
    req.end(payload);
  });
}

module.exports = {
  DEFAULT_MANIFEST_URL,
  WAITING,
  ensureWorkloadBundle,
  extractWorkloadBundle: extractZip,
  requestWork,
  reportResult,
  manifestUrl,
};
