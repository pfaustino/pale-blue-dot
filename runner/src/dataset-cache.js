"use strict";

const fs = require("fs");
const path = require("path");

const DEFAULT_CAP_GB = 20;
const DEFAULT_MIN_FREE_GB = 5;
const GB = 1024 * 1024 * 1024;

const processPins = new Set();
let unitProtected = new Set();

function parseGb(raw) {
  if (raw == null) return null;
  const trimmed = String(raw).trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase().replace(/gib$|gb$|g$/, "").trim();
  const value = Number(lower);
  if (!Number.isFinite(value) || value < 0) return null;
  return value;
}

function envGb(name, fallback) {
  const parsed = parseGb(process.env[name]);
  return parsed == null ? fallback : parsed;
}

function gbToBytes(gb) {
  return gb <= 0 ? 0 : Math.round(gb * GB);
}

function cacheDir(dataDir) {
  const override = String(process.env.PBD_DATASET_CACHE_DIR || "").trim();
  if (override) return override;
  return path.join(dataDir, "datasets");
}

function config(dataDir) {
  return {
    dir: cacheDir(dataDir),
    capBytes: gbToBytes(envGb("PBD_DATASET_CACHE_GB", DEFAULT_CAP_GB)),
    minFreeBytes: gbToBytes(envGb("PBD_DATASET_MIN_FREE_GB", DEFAULT_MIN_FREE_GB)),
  };
}

function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true });
}

function skipName(name) {
  return (
    name === "manifest.json" ||
    name.endsWith(".part") ||
    name.includes(".part.") ||
    name.endsWith(".lock") ||
    name.includes(".inuse.") ||
    name.startsWith(".")
  );
}

function listCacheFiles(root) {
  const out = [];
  if (!fs.existsSync(root)) return out;
  for (const cause of fs.readdirSync(root)) {
    const causePath = path.join(root, cause);
    let stat;
    try {
      stat = fs.statSync(causePath);
    } catch {
      continue;
    }
    if (!stat.isDirectory() || cause.startsWith(".")) continue;
    for (const name of fs.readdirSync(causePath)) {
      if (skipName(name)) continue;
      const filePath = path.join(causePath, name);
      try {
        const fileStat = fs.statSync(filePath);
        if (!fileStat.isFile()) continue;
        out.push({ path: filePath, bytes: fileStat.size, lastUsed: fileStat.mtimeMs });
      } catch {
        continue;
      }
    }
  }
  return out;
}

function pidRunning(pid) {
  if (!pid) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return err && err.code === "EPERM";
  }
}

function writePins(root) {
  const pinsDir = path.join(root, ".pins");
  ensureDir(pinsDir);
  const files = [];
  for (const filePath of processPins) {
    const rel = path.relative(root, filePath);
    if (!rel.startsWith("..")) files.push(rel.split(path.sep).join("/"));
  }
  for (const filePath of unitProtected) {
    const rel = path.relative(root, filePath);
    const normalized = rel.split(path.sep).join("/");
    if (!rel.startsWith("..") && !files.includes(normalized)) files.push(normalized);
  }
  const dest = path.join(pinsDir, process.pid + ".json");
  const tmp = dest + ".tmp";
  fs.writeFileSync(tmp, JSON.stringify({ pid: process.pid, files }, null, 2));
  fs.renameSync(tmp, dest);
}

function pinFile(filePath) {
  processPins.add(filePath);
  const causeDir = path.dirname(filePath);
  const root = path.dirname(causeDir);
  try {
    writePins(root);
  } catch {
    // Pin files are best-effort; in-process eviction still sees processPins.
  }
}

function releaseProcessPins() {
  processPins.clear();
}

function unitIsOpen(unit) {
  return ["queued", "assigned", "verifying", "unverified", "awaiting_quorum"].includes(unit && unit.status);
}

function sharedCauseFile(cause, fileName) {
  if (cause === "parkinsons") return fileName === "parkinsons.data";
  if (cause === "alzheimers") return fileName === "participants.tsv";
  if (cause === "lung-cancer") return fileName.endsWith(".pdb") || fileName.startsWith("chembl-");
  if (cause === "epilepsy") return fileName.includes("summary");
  if (cause === "antimicrobial-resistance") return fileName.endsWith(".json");
  if (cause === "clean-energy") return fileName.endsWith(".zip") || fileName.endsWith(".json");
  return false;
}

function unitNeedsFile(unit, filePath, cacheRoot) {
  const cause = unit.researchCause || "";
  const rel = path.relative(cacheRoot, filePath).split(path.sep).join("/");
  const fileName = path.basename(filePath);
  if (cause && !rel.startsWith(cause + "/")) return false;
  const blob = JSON.stringify(unit);
  if (blob.includes(fileName)) return true;
  const restored = fileName.replace(/__/g, "/");
  if (blob.includes(restored)) return true;
  const original = restored.split("/").pop();
  if (original && original.length >= 4 && blob.includes(original)) return true;
  const stem = fileName.replace(/\.[^.]+$/, "");
  if (stem.length >= 4 && blob.includes(stem)) return true;
  return sharedCauseFile(cause, fileName);
}

function protectUnits(dataDir, units) {
  const cfg = config(dataDir);
  const open = (units || []).filter(unitIsOpen);
  const next = new Set();
  if (open.length) {
    for (const file of listCacheFiles(cfg.dir)) {
      if (open.some((unit) => unitNeedsFile(unit, file.path, cfg.dir))) next.add(file.path);
    }
  }
  unitProtected = next;
  try {
    writePins(cfg.dir);
  } catch {
    // ignore
  }
}

function protectedPaths(root) {
  const protectedSet = new Set([...processPins, ...unitProtected]);
  const pinsDir = path.join(root, ".pins");
  if (!fs.existsSync(pinsDir)) return protectedSet;
  for (const name of fs.readdirSync(pinsDir)) {
    if (!name.endsWith(".json")) continue;
    const pid = Number(name.replace(/\.json$/, ""));
    const pinPath = path.join(pinsDir, name);
    if (pid !== process.pid && !pidRunning(pid)) {
      try {
        fs.unlinkSync(pinPath);
      } catch {
        // ignore
      }
      continue;
    }
    try {
      const value = JSON.parse(fs.readFileSync(pinPath, "utf8"));
      for (const rel of value.files || []) protectedSet.add(path.join(root, rel));
    } catch {
      // ignore
    }
  }
  return protectedSet;
}

function freeBytes(dir) {
  try {
    if (typeof fs.statfsSync === "function") {
      const probe = fs.existsSync(dir) ? dir : path.dirname(dir);
      const stat = fs.statfsSync(probe);
      return Number(stat.bavail) * Number(stat.bsize);
    }
  } catch {
    return null;
  }
  return null;
}

function sleep(ms) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    // busy wait is avoided by Atomics if available
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
    break;
  }
}

function lockStale(lockPath) {
  try {
    const pid = Number(String(fs.readFileSync(lockPath, "utf8")).trim());
    if (!pid) return true;
    if (pid === process.pid) return false;
    if (!pidRunning(pid)) return true;
    const age = Date.now() - fs.statSync(lockPath).mtimeMs;
    return age > 120000;
  } catch {
    return true;
  }
}

function acquireLock(lockPath) {
  ensureDir(path.dirname(lockPath));
  for (let i = 0; i < 600; i++) {
    try {
      const fd = fs.openSync(lockPath, "wx");
      fs.writeSync(fd, String(process.pid));
      fs.closeSync(fd);
      return {
        release() {
          try {
            fs.unlinkSync(lockPath);
          } catch {
            // ignore
          }
        },
      };
    } catch (err) {
      if (!err || err.code !== "EEXIST") throw err;
      if (lockStale(lockPath)) {
        try {
          fs.unlinkSync(lockPath);
        } catch {
          // ignore
        }
        continue;
      }
      sleep(50);
    }
  }
  throw new Error("timed out waiting for dataset cache lock");
}

function evictLocked(cfg, extraNeeded) {
  const files = listCacheFiles(cfg.dir).sort((a, b) => a.lastUsed - b.lastUsed);
  const protectedSet = protectedPaths(cfg.dir);
  let used = files.reduce((sum, file) => sum + file.bytes, 0);
  const removed = [];
  for (const file of files) {
    const overCap = cfg.capBytes > 0 && used + extraNeeded > cfg.capBytes;
    const free = freeBytes(cfg.dir);
    const lowDisk = free != null && free < cfg.minFreeBytes + extraNeeded;
    if (!overCap && !lowDisk) break;
    if (protectedSet.has(file.path)) continue;
    try {
      fs.unlinkSync(file.path);
      used -= file.bytes;
      removed.push(file.path);
    } catch {
      // another runner may already have removed it
    }
  }
  writePins(cfg.dir);
  return { removed, usedBytes: used };
}

function maintain(dataDir, extraNeeded) {
  const cfg = config(dataDir);
  ensureDir(cfg.dir);
  const lock = acquireLock(path.join(cfg.dir, ".cache.lock"));
  try {
    return evictLocked(cfg, extraNeeded || 0);
  } finally {
    lock.release();
  }
}

function maintainAfterUnit(dataDir) {
  releaseProcessPins();
  try {
    writePins(cacheDir(dataDir));
  } catch {
    // ignore
  }
  return maintain(dataDir, 0);
}

function validCauseId(cause) {
  const trimmed = String(cause || "").trim();
  return Boolean(trimmed) && !trimmed.startsWith(".") && !trimmed.includes("/") && !trimmed.includes("\\") && !trimmed.includes("..");
}

function cachedCauseIds(dataDir) {
  const cfg = config(dataDir);
  if (!fs.existsSync(cfg.dir)) return [];
  const causes = [];
  for (const name of fs.readdirSync(cfg.dir)) {
    const causePath = path.join(cfg.dir, name);
    try {
      if (!fs.statSync(causePath).isDirectory()) continue;
    } catch {
      continue;
    }
    if (validCauseId(name)) causes.push(name);
  }
  return causes.sort();
}

function cleanupFinishedCauses(dataDir, causes) {
  const cfg = config(dataDir);
  ensureDir(cfg.dir);
  const lock = acquireLock(path.join(cfg.dir, ".cache.lock"));
  try {
    const allowed = new Set((causes || []).filter(validCauseId));
    const files = listCacheFiles(cfg.dir);
    const protectedSet = protectedPaths(cfg.dir);
    let used = files.reduce((sum, file) => sum + file.bytes, 0);
    const removed = [];
    if (!allowed.size) return { removed, usedBytes: used };
    for (const file of files) {
      const rel = path.relative(cfg.dir, file.path).split(path.sep).join("/");
      const cause = rel.split("/")[0];
      if (!allowed.has(cause)) continue;
      if (protectedSet.has(file.path)) continue;
      try {
        fs.unlinkSync(file.path);
        used -= file.bytes;
        removed.push(file.path);
      } catch {
        // another runner may already have removed it
      }
    }
    for (const cause of allowed) {
      const causeDir = path.join(cfg.dir, cause);
      if (!fs.existsSync(causeDir)) continue;
      let leftover = [];
      try {
        leftover = fs.readdirSync(causeDir).map((name) => path.join(causeDir, name));
      } catch {
        continue;
      }
      if (leftover.some((filePath) => protectedSet.has(filePath))) continue;
      for (const filePath of leftover) {
        if (path.basename(filePath) === "manifest.json") {
          try {
            fs.unlinkSync(filePath);
          } catch {
            // ignore
          }
        }
      }
      try {
        fs.rmdirSync(causeDir);
      } catch {
        // directory still holds protected or in-progress files
      }
    }
    try {
      writePins(cfg.dir);
    } catch {
      // ignore
    }
    return { removed, usedBytes: used };
  } finally {
    lock.release();
  }
}

function statusJson(dataDir) {
  const cfg = config(dataDir);
  const files = listCacheFiles(cfg.dir);
  const used = files.reduce((sum, file) => sum + file.bytes, 0);
  const free = freeBytes(cfg.dir);
  let warning = null;
  if (free != null && free < cfg.minFreeBytes) {
    warning =
      "Low disk space on the dataset cache volume: " +
      (free / GB).toFixed(1) +
      " GB free. Pale Blue Dot is deleting unused downloaded datasets to keep crunching. Free space or set PBD_DATASET_CACHE_DIR to a larger drive.";
  } else if (cfg.capBytes > 0 && used > cfg.capBytes) {
    warning =
      "Dataset cache is " +
      (used / GB).toFixed(1) +
      " GB, above the " +
      (cfg.capBytes / GB).toFixed(1) +
      " GB cap. Unused downloads will be removed after the current unit finishes.";
  }
  return {
    dir: cfg.dir,
    capGb: cfg.capBytes / GB,
    capBytes: cfg.capBytes,
    minFreeGb: cfg.minFreeBytes / GB,
    minFreeBytes: cfg.minFreeBytes,
    usedBytes: used,
    usedGb: used / GB,
    fileCount: files.length,
    freeBytes: free,
    warning,
  };
}

function atomicWrite(dest, buf) {
  ensureDir(path.dirname(dest));
  const tmp = dest + ".part." + process.pid + "." + Date.now();
  fs.writeFileSync(tmp, buf);
  if (fs.existsSync(dest)) {
    fs.unlinkSync(tmp);
    return;
  }
  try {
    fs.renameSync(tmp, dest);
  } catch (err) {
    if (fs.existsSync(dest)) {
      try {
        fs.unlinkSync(tmp);
      } catch {
        // ignore
      }
      return;
    }
    throw err;
  }
}

function touch(filePath) {
  const now = new Date();
  try {
    fs.utimesSync(filePath, now, now);
  } catch {
    // ignore
  }
}

module.exports = {
  parseGb,
  cacheDir,
  config,
  pinFile,
  releaseProcessPins,
  protectUnits,
  maintain,
  maintainAfterUnit,
  validCauseId,
  cachedCauseIds,
  cleanupFinishedCauses,
  statusJson,
  atomicWrite,
  touch,
  acquireLock,
  freeBytes,
};
