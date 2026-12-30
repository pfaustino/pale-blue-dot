"use strict";

const fs = require("fs");
const path = require("path");
const zlib = require("zlib");
const crypto = require("crypto");
const https = require("https");
const http = require("http");
const cache = require("./dataset-cache");

function sha256File(filePath) {
  const hash = crypto.createHash("sha256");
  hash.update(fs.readFileSync(filePath));
  return hash.digest("hex");
}

function sha256Buf(buf) {
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true });
}

function fetchBuffer(url, redirects) {
  const left = redirects == null ? 8 : redirects;
  return new Promise((resolve, reject) => {
    const lib = url.startsWith("https:") ? https : http;
    const req = lib.get(url, { headers: { "User-Agent": "PaleBlueDotRunner/0.1" } }, (res) => {
      if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
        res.resume();
        if (left <= 0) return reject(new Error("too many redirects for " + url));
        const next = new URL(res.headers.location, url).toString();
        return resolve(fetchBuffer(next, left - 1));
      }
      if (res.statusCode !== 200) {
        res.resume();
        return reject(new Error("HTTP " + res.statusCode + " for " + url));
      }
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => resolve(Buffer.concat(chunks)));
    });
    req.on("error", reject);
    req.setTimeout(120000, () => {
      req.destroy(new Error("timeout fetching " + url));
    });
  });
}

function readManifest(causeDir) {
  const file = path.join(causeDir, "manifest.json");
  if (!fs.existsSync(file)) return { files: {} };
  try {
    return JSON.parse(fs.readFileSync(file, "utf8"));
  } catch {
    return { files: {} };
  }
}

function writeManifest(causeDir, manifest) {
  fs.writeFileSync(path.join(causeDir, "manifest.json"), JSON.stringify(manifest, null, 2));
}

async function getDataset(opts) {
  const {
    dataDir,
    causeId,
    fileName,
    url,
    expectedSha256,
    license,
    source,
    offline,
    fixturePath,
    onProgress,
  } = opts;
  const causeDir = path.join(cache.cacheDir(dataDir), causeId);
  ensureDir(causeDir);
  const dest = path.join(causeDir, fileName);
  const lock = cache.acquireLock(dest + ".lock");
  try {
    const manifest = readManifest(causeDir);

    if (fs.existsSync(dest)) {
      const digest = sha256File(dest);
      if (!expectedSha256 || digest === expectedSha256) {
        cache.touch(dest);
        cache.pinFile(dest);
        return { path: dest, sha256: digest, url: url || null, cached: true, license, source };
      }
    }

    cache.maintain(dataDir, 0);

    if (offline) {
      if (!fixturePath || !fs.existsSync(fixturePath)) {
        throw new Error("offline fixture missing for " + causeId + " " + fileName);
      }
      const buf = fs.readFileSync(fixturePath);
      cache.maintain(dataDir, buf.length);
      cache.atomicWrite(dest, buf);
      const digest = sha256File(dest);
      manifest.files[fileName] = {
        url: url || "fixture:" + path.basename(fixturePath),
        sha256: digest,
        bytes: fs.statSync(dest).size,
        license: license || null,
        source: source || null,
        downloadedAt: new Date().toISOString(),
        fixture: true,
      };
      writeManifest(causeDir, manifest);
      cache.touch(dest);
      cache.pinFile(dest);
      return { path: dest, sha256: digest, url: manifest.files[fileName].url, cached: false, license, source, fixture: true };
    }

    if (onProgress) onProgress("Downloading real dataset from " + (source || url) + "...");
    const buf = await fetchBuffer(url);
    const digest = sha256Buf(buf);
    if (expectedSha256 && digest !== expectedSha256) {
      throw new Error("SHA-256 mismatch for " + fileName + ": got " + digest);
    }
    cache.maintain(dataDir, buf.length);
    cache.atomicWrite(dest, buf);
    manifest.files[fileName] = {
      url,
      sha256: digest,
      bytes: buf.length,
      license: license || null,
      source: source || null,
      downloadedAt: new Date().toISOString(),
    };
    writeManifest(causeDir, manifest);
    cache.touch(dest);
    cache.pinFile(dest);
    return { path: dest, sha256: digest, url, cached: false, license, source };
  } finally {
    lock.release();
  }
}

function gunzipFile(filePath) {
  return zlib.gunzipSync(fs.readFileSync(filePath));
}

function readZipEntries(zipPath) {
  const buf = fs.readFileSync(zipPath);
  // Find End of Central Directory.
  let eocd = -1;
  for (let i = buf.length - 22; i >= 0; i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("ZIP EOCD not found");
  const count = buf.readUInt16LE(eocd + 10);
  let offset = buf.readUInt32LE(eocd + 16);
  const entries = [];
  for (let n = 0; n < count; n++) {
    if (buf.readUInt32LE(offset) !== 0x02014b50) throw new Error("bad ZIP central directory");
    const method = buf.readUInt16LE(offset + 10);
    const compSize = buf.readUInt32LE(offset + 20);
    const uncompSize = buf.readUInt32LE(offset + 24);
    const nameLen = buf.readUInt16LE(offset + 28);
    const extraLen = buf.readUInt16LE(offset + 30);
    const commentLen = buf.readUInt16LE(offset + 32);
    const localOff = buf.readUInt32LE(offset + 42);
    const name = buf.slice(offset + 46, offset + 46 + nameLen).toString("utf8");
    entries.push({ name, method, compSize, uncompSize, localOff });
    offset += 46 + nameLen + extraLen + commentLen;
  }
  return { buf, entries };
}

function extractZipEntry(zipPath, entryName) {
  const { buf, entries } = readZipEntries(zipPath);
  const entry = entries.find((e) => e.name === entryName || e.name.endsWith("/" + entryName) || e.name.endsWith(entryName));
  if (!entry) throw new Error("ZIP entry not found: " + entryName);
  const local = entry.localOff;
  if (buf.readUInt32LE(local) !== 0x04034b50) throw new Error("bad ZIP local header");
  const nameLen = buf.readUInt16LE(local + 26);
  const extraLen = buf.readUInt16LE(local + 28);
  const dataStart = local + 30 + nameLen + extraLen;
  const data = buf.slice(dataStart, dataStart + entry.compSize);
  if (entry.method === 0) return data;
  if (entry.method === 8) return zlib.inflateRawSync(data);
  throw new Error("unsupported ZIP method " + entry.method);
}

module.exports = {
  sha256File,
  sha256Buf,
  fetchBuffer,
  getDataset,
  gunzipFile,
  readZipEntries,
  extractZipEntry,
};
