"use strict";

const crypto = require("crypto");
const fs = require("fs");
const path = require("path");
const zlib = require("zlib");

const ROOT = path.join(__dirname);
const BUNDLE_NAME = "pale-blue-dot-workloads.zip";

function crc32(buf) {
  let crc = ~0;
  for (let i = 0; i < buf.length; i++) {
    crc ^= buf[i];
    for (let j = 0; j < 8; j++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return ~crc >>> 0;
}

function dosTime(date) {
  const year = Math.max(1980, date.getFullYear());
  const time = (date.getHours() << 11) | (date.getMinutes() << 5) | Math.floor(date.getSeconds() / 2);
  const day = ((year - 1980) << 9) | ((date.getMonth() + 1) << 5) | date.getDate();
  return { time, day };
}

function collectFiles(dir, prefix, out) {
  for (const name of fs.readdirSync(dir).sort()) {
    const full = path.join(dir, name);
    const rel = prefix ? prefix + "/" + name : name;
    if (fs.statSync(full).isDirectory()) collectFiles(full, rel, out);
    else out.push({ name: rel, data: fs.readFileSync(full) });
  }
}

function zipStore(files) {
  const chunks = [];
  const centrals = [];
  let offset = 0;
  const stamp = dosTime(new Date("2026-01-01T00:00:00Z"));
  for (const file of files) {
    const name = Buffer.from(file.name, "utf8");
    const crc = crc32(file.data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt16LE(stamp.time, 10);
    local.writeUInt16LE(stamp.day, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(file.data.length, 18);
    local.writeUInt32LE(file.data.length, 22);
    local.writeUInt16LE(name.length, 26);
    local.writeUInt16LE(0, 28);
    chunks.push(local, name, file.data);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(stamp.time, 12);
    central.writeUInt16LE(stamp.day, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(file.data.length, 20);
    central.writeUInt32LE(file.data.length, 24);
    central.writeUInt16LE(name.length, 28);
    central.writeUInt32LE(offset, 42);
    centrals.push(central, name);
    offset += local.length + name.length + file.data.length;
  }
  const centralBuf = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(files.length, 8);
  end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(centralBuf.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...chunks, centralBuf, end]);
}

function withOffline(flag, fn) {
  const prev = process.env.PBD_OFFLINE;
  if (flag) process.env.PBD_OFFLINE = "1";
  else delete process.env.PBD_OFFLINE;
  try {
    return fn();
  } finally {
    if (prev == null) delete process.env.PBD_OFFLINE;
    else process.env.PBD_OFFLINE = prev;
  }
}

function buildProject() {
  const catalog = require("./catalog");
  const { RESEARCH_CAUSES, CAUSE_ALIASES } = require("./causes");
  const recordsPath = path.join(ROOT, "..", "runner", "fixtures", "epilepsy", "RECORDS");
  const recordsText = fs.existsSync(recordsPath) ? fs.readFileSync(recordsPath, "utf8") : "";
  const catalogs = {};
  for (const cause of RESEARCH_CAUSES) {
    const liveRecords = cause.records ? recordsText : "";
    const maxTier = catalog.maxTier(cause.id);
    const tiers = {
      1: {
        label: withOffline(false, () => catalog.tierLabel(cause.id, 1)),
        mission: catalog.tierMission(cause.id, 1, cause),
        slices: withOffline(false, () => catalog.slicesFor(cause.id)),
        offlineSlices: withOffline(true, () => catalog.slicesFor(cause.id)),
      },
    };
    for (let tier = 2; tier <= maxTier; tier++) {
      const records = catalog.recordsSpec(cause.id, tier) || (tier === 2 ? cause.records || null : null);
      tiers[tier] = {
        label: withOffline(false, () => catalog.tierLabel(cause.id, tier)),
        mission: catalog.tierMission(cause.id, tier, cause),
        slices: withOffline(false, () => catalog.expansionSlices(cause.id, tier, liveRecords)),
        offlineSlices: withOffline(true, () => catalog.expansionSlices(cause.id, tier, "")),
        records,
      };
    }
    catalogs[cause.id] = { maxTier, tiers };
  }
  const shaders = fs.readdirSync(path.join(ROOT, "shaders")).filter((name) => name.endsWith(".wgsl")).sort().map((name) => {
    const bytes = fs.readFileSync(path.join(ROOT, "shaders", name));
    return {
      id: name.replace(/\.wgsl$/, ""),
      file: "shaders/" + name,
      sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
      entryPoint: "main",
      contract: "storage-compute",
    };
  });
  return {
    project: "pale-blue-dot",
    defaultCause: RESEARCH_CAUSES[0].id,
    rolloverOrder: RESEARCH_CAUSES.map((cause) => cause.id),
    aliases: CAUSE_ALIASES,
    causes: RESEARCH_CAUSES,
    catalogs,
    shaders,
    defaultShader: "heat-diffusion",
    loader: {
      id: "universal-loader",
      name: "Universal Loader",
      description: "Executes any cause-specific WGSL compute shader delivered by the BOINC workload bundle at runtime.",
    },
  };
}

const COMPUTE_REVISION = {
  "lung-cancer": 1,
  parkinsons: 1,
  alzheimers: 1,
  epilepsy: 1,
  "climate-oceans": 1,
  "antimicrobial-resistance": 1,
  "clean-energy": 1,
  "neglected-diseases": 1,
};

const CAUSE_COMPUTE_FILES = {
  "lung-cancer": ["shaders/lung-cancer-docking.wgsl", "workloads/lung-cancer.js"],
  parkinsons: ["shaders/parkinsons-gait.wgsl", "workloads/parkinsons.js"],
  alzheimers: ["shaders/alzheimers-spectral.wgsl", "workloads/alzheimers.js"],
  epilepsy: ["shaders/epilepsy-line-length.wgsl", "lib/line-length.js"],
  "climate-oceans": ["shaders/climate-oceans.wgsl", "workloads/climate-oceans.js"],
  "antimicrobial-resistance": ["shaders/amr-kmer.wgsl", "workloads/antimicrobial-resistance.js"],
  "clean-energy": ["shaders/clean-energy-battery.wgsl", "workloads/clean-energy.js"],
  "neglected-diseases": [
    "workloads/neglected-diseases.js",
    "docking/engine.json",
    "docking/job.json",
    "docking/5U04_receptor.pdbqt",
    "docking/ligands/favipiravir.pdbqt",
    "docking/ligands/ribavirin.pdbqt",
    "docking/ligands/galidesivir.pdbqt",
    "docking/ligands/acyclovir.pdbqt",
    "docking/ligands/nitd008.pdbqt",
    "docking/ligands/cidofovir.pdbqt",
    "docking/ligands/sofosbuvir.pdbqt",
    "docking/ligands/remdesivir.pdbqt",
  ],
};

function normalizeNewlines(buf) {
  return Buffer.from(buf.toString("utf8").replace(/\r\n/g, "\n"));
}

function computeFingerprints(files, project) {
  const byName = Object.fromEntries(files.map((file) => [file.name, file.data]));
  const out = {};
  for (const cause of project.causes || []) {
    const hash = crypto.createHash("sha256");
    hash.update(String(cause.id));
    hash.update("\n");
    hash.update(String(COMPUTE_REVISION[cause.id] || 1));
    for (const name of CAUSE_COMPUTE_FILES[cause.id] || []) {
      hash.update("\n");
      hash.update(name);
      hash.update("\n");
      hash.update(normalizeNewlines(byName[name] || Buffer.alloc(0)));
    }
    out[cause.id] = hash.digest("hex");
  }
  return out;
}

function pack(outDir) {
  const project = buildProject();
  const files = [];
  collectFiles(path.join(ROOT, "workloads"), "workloads", files);
  collectFiles(path.join(ROOT, "lib"), "lib", files);
  collectFiles(path.join(ROOT, "shaders"), "shaders", files);
  collectFiles(path.join(ROOT, "docking"), "docking", files);
  project.computeFingerprints = computeFingerprints(files, project);
  files.push({ name: "project.json", data: Buffer.from(JSON.stringify(project)) });
  const zip = zipStore(files);
  fs.mkdirSync(outDir, { recursive: true });
  const bundlePath = path.join(outDir, BUNDLE_NAME);
  fs.writeFileSync(bundlePath, zip);
  const sha256 = crypto.createHash("sha256").update(zip).digest("hex");
  const coordinatorUrl = String(process.env.PBD_COORDINATOR_URL || "https://coordinator-production-5ed09ed3.up.railway.app").replace(/\/$/, "");
  const manifest = {
    project: "pale-blue-dot",
    bundle: BUNDLE_NAME,
    sha256,
    coordinatorUrl,
    coordinator: { url: coordinatorUrl },
    bytes: zip.length,
    entry: "workloads/run-unit.js",
    downloadPath: "/api/boinc/download/" + BUNDLE_NAME,
    defaultCause: project.defaultCause,
    rolloverOrder: project.rolloverOrder,
    causes: project.causes,
    shaders: project.shaders,
    defaultShader: project.defaultShader,
    loader: project.loader,
  };
  fs.writeFileSync(path.join(outDir, "boinc-manifest.json"), JSON.stringify(manifest, null, 2));
  return { bundlePath, manifest, sha256 };
}

if (require.main === module) {
  const outDir = process.argv[2] || path.join(ROOT, "..", "dist", "boinc");
  const packed = pack(outDir);
  console.log(packed.bundlePath);
  console.log(packed.sha256);
}

module.exports = { pack, BUNDLE_NAME, zipStore };
