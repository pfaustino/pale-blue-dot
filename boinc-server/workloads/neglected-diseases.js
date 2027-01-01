"use strict";

const crypto = require("crypto");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawnSync } = require("child_process");
const { fetchBuffer } = require("../lib/datasets");
const { finalize, fixturePath } = require("./common");

function sha256File(filePath) {
  return crypto.createHash("sha256").update(fs.readFileSync(filePath)).digest("hex");
}

function lfBytes(filePath) {
  return Buffer.from(fs.readFileSync(filePath, "utf8").replace(/\r\n/g, "\n"));
}

function sha256DockingFile(filePath) {
  return crypto.createHash("sha256").update(lfBytes(filePath)).digest("hex");
}

function writeLfCopy(src, dest) {
  fs.writeFileSync(dest, lfBytes(src));
}

function dockingRoot() {
  const bundled = path.join(__dirname, "..", "docking");
  if (fs.existsSync(path.join(bundled, "job.json"))) return bundled;
  const fixture = fixturePath("neglected-diseases", "job.json");
  if (fs.existsSync(fixture)) return path.dirname(fixture);
  throw new Error("docking workload assets are missing");
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function platformKey() {
  const arch = os.arch() === "arm64" ? "aarch64" : "x86_64";
  if (process.platform === "win32") return "windows-x86_64";
  if (process.platform === "darwin") return "macos-" + arch;
  return "linux-" + arch;
}

function engineCachePath(dataDir, binary) {
  return path.join(dataDir, "engines", "autodock-vina", binary.file);
}

async function ensureVina(dataDir) {
  if (process.env.PBD_VINA_PATH && fs.existsSync(process.env.PBD_VINA_PATH)) {
    return process.env.PBD_VINA_PATH;
  }
  const root = dockingRoot();
  const engine = readJson(path.join(root, "engine.json"));
  const binary = engine.binaries[platformKey()];
  if (!binary) throw new Error("no AutoDock Vina binary for " + platformKey());
  const dest = engineCachePath(dataDir, binary);
  if (fs.existsSync(dest) && sha256File(dest) === binary.sha256) {
    if (process.platform !== "win32") fs.chmodSync(dest, 0o755);
    return dest;
  }
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  const buf = await fetchBuffer(binary.url);
  const digest = crypto.createHash("sha256").update(buf).digest("hex");
  if (digest !== binary.sha256) {
    throw new Error("AutoDock Vina SHA-256 mismatch: got " + digest);
  }
  const tmp = dest + ".tmp";
  fs.writeFileSync(tmp, buf);
  fs.renameSync(tmp, dest);
  if (process.platform !== "win32") fs.chmodSync(dest, 0o755);
  return dest;
}

function parseBestScore(pdbqtText) {
  for (const line of String(pdbqtText).split(/\r?\n/)) {
    if (line.startsWith("REMARK VINA RESULT")) {
      const score = Number(line.trim().split(/\s+/)[3]);
      if (!Number.isFinite(score)) throw new Error("could not parse Vina score");
      return score;
    }
  }
  throw new Error("Vina output is missing REMARK VINA RESULT");
}

function ligandBatch(job, slice) {
  const all = job.ligands || [];
  const start = Number(slice && slice.ligandStart) || 0;
  const count = Number(slice && slice.ligandCount) || all.length;
  return all.slice(start, start + count);
}

async function run(unit, ctx) {
  const root = dockingRoot();
  const job = readJson(path.join(root, "job.json"));
  const engine = readJson(path.join(root, "engine.json"));
  const slice = unit.slice || {};
  const ligands = ligandBatch(job, slice);
  if (!ligands.length) throw new Error("docking slice has no ligands");
  const exhaustiveness = Number(slice.exhaustiveness) || (ctx.offline ? 1 : 16);
  const seed = Number(slice.seed || job.vina.seed || unit.seed || 1701);
  const vinaPath = await ensureVina(ctx.dataDir);
  const receptorSrc = path.join(root, job.receptor.file);
  if (sha256DockingFile(receptorSrc) !== job.receptor.sha256) {
    throw new Error("receptor PDBQT SHA-256 mismatch");
  }

  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-vina-"));
  const receptor = path.join(scratch, "receptor.pdbqt");
  writeLfCopy(receptorSrc, receptor);
  const rows = [];
  try {
    for (let i = 0; i < ligands.length; i++) {
      await ctx.waitWhilePaused();
      const ligand = ligands[i];
      const ligandSrc = path.join(root, ligand.file);
      if (sha256DockingFile(ligandSrc) !== ligand.sha256) {
        throw new Error("ligand PDBQT SHA-256 mismatch for " + ligand.id);
      }
      const ligandPath = path.join(scratch, ligand.id + ".pdbqt");
      writeLfCopy(ligandSrc, ligandPath);
      ctx.progress("Docking " + ligand.name + " with AutoDock Vina", Math.round(((i + 0.1) / ligands.length) * 100));
      const outPath = path.join(scratch, ligand.id + "_out.pdbqt");
      const confPath = path.join(scratch, ligand.id + ".conf");
      const conf = [
        "receptor = " + receptor.replace(/\\/g, "/"),
        "ligand = " + ligandPath.replace(/\\/g, "/"),
        "center_x = " + job.box.center_x,
        "center_y = " + job.box.center_y,
        "center_z = " + job.box.center_z,
        "size_x = " + job.box.size_x,
        "size_y = " + job.box.size_y,
        "size_z = " + job.box.size_z,
        "cpu = 1",
        "seed = " + seed,
        "exhaustiveness = " + exhaustiveness,
        "num_modes = " + job.vina.num_modes,
        "energy_range = " + job.vina.energy_range,
        "",
      ].join("\n");
      fs.writeFileSync(confPath, conf);
      const ran = spawnSync(vinaPath, ["--config", confPath, "--out", outPath, "--verbosity", "0"], {
        encoding: "utf8",
        timeout: 30 * 60 * 1000,
      });
      if (ran.status !== 0) {
        throw new Error("AutoDock Vina failed for " + ligand.id + ": " + (ran.stderr || ran.stdout || ran.status));
      }
      const score = parseBestScore(fs.readFileSync(outPath, "utf8"));
      rows.push({
        id: ligand.id,
        name: ligand.name,
        cid: ligand.cid,
        inputSha256: ligand.sha256,
        affinityMilli: Math.round(score * 1000),
      });
    }
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }

  rows.sort((a, b) => a.affinityMilli - b.affinityMilli || a.id.localeCompare(b.id));
  const best = rows[0];
  return finalize({
    workload: job.workload,
    researchCause: "neglected-diseases",
    engine: {
      name: engine.name,
      version: engine.version,
      license: engine.license,
      cpu: 1,
      seed,
      exhaustiveness,
    },
    target: {
      pdb: job.receptor.pdbId,
      receptorSha256: job.receptor.sha256,
      boxMilliAngstrom: {
        centerX: Math.round(job.box.center_x * 1000),
        centerY: Math.round(job.box.center_y * 1000),
        centerZ: Math.round(job.box.center_z * 1000),
        sizeX: Math.round(job.box.size_x * 1000),
        sizeY: Math.round(job.box.size_y * 1000),
        sizeZ: Math.round(job.box.size_z * 1000),
        site: job.box.site,
      },
    },
    inputs: [
      {
        file: job.receptor.file,
        url: job.receptor.url,
        sha256: job.receptor.sha256,
        license: job.receptor.license,
      },
      ...ligands.map((ligand) => ({
        file: path.basename(ligand.file),
        url: ligand.url,
        sha256: ligand.sha256,
        license: ligand.license,
      })),
    ],
    ligands: rows,
    summary: ligands.length + (ligands.length === 1 ? " ligand" : " ligands") + " · best " + (best.affinityMilli / 1000).toFixed(3) + " kcal/mol · " + best.name,
    slice: slice.progress || null,
    inputLabel:
      (slice.progress ? slice.progress + " · " : "") +
      "PDB " +
      job.receptor.pdbId +
      " + " +
      ligands.length +
      " ligands",
  });
}

module.exports = { run, ensureVina, parseBestScore };
