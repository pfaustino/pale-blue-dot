"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { Ledger } = require("../src/ledger");
const { hashResult } = require("../src/canonical");
const { runSweep } = require("../workload/heat-diffusion");

const ROOT = path.join(__dirname, "..");

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function waitFor(fn, timeoutMs, label) {
  const start = Date.now();
  let last;
  while (Date.now() - start < timeoutMs) {
    last = await fn();
    if (last) return last;
    await sleep(150);
  }
  throw new Error("timeout waiting for " + label + (last ? "" : ""));
}

function startServer(env) {
  const child = spawn(process.execPath, ["src/index.js"], {
    cwd: ROOT,
    env: {
      ...process.env,
      ...env,
      PBD_NO_OPEN: "1",
      PBD_FORCE_LOCAL: "1",
      PBD_OFFLINE: "1",
      PBD_SKIP_DOCKER_GPU: "1",
      PBD_COMPUTE_LANE: env.PBD_COMPUTE_LANE || "cpu",
      PBD_CONTINUOUS: env.PBD_CONTINUOUS || "0",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let stdout = "";
  child.stdout.on("data", (c) => {
    stdout += c.toString("utf8");
  });
  child.stderr.on("data", (c) => {
    stdout += c.toString("utf8");
  });
  child.getLog = () => stdout;
  return child;
}

async function getJson(port, pathname) {
  const res = await fetch("http://127.0.0.1:" + port + pathname);
  assert.equal(res.status, 200);
  return res.json();
}

describe("workload determinism", () => {
  it("produces the same SHA-256 on two independent runs", () => {
    const input = {
      unitId: "wu-det",
      experimentId: "heat-diffusion-sweep",
      gridSize: 32,
      iterations: 40,
      seed: 7,
      hotspots: [{ x: 10, y: 12, r: 3, temp: 80000 }],
      sweep: [
        { diffusivityMilli: 90, label: "a" },
        { diffusivityMilli: 160, label: "b" },
      ],
    };
    const a = runSweep(input);
    const b = runSweep(input);
    assert.equal(a.sha256, b.sha256);
    assert.equal(hashResult(a), a.sha256);
    assert.equal(a.results.length, 2);
  });
});

describe("append-only ledger", () => {
  it("hash-chains entries and rejects tampering", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-ledger-"));
    const file = path.join(dir, "ledger.jsonl");
    const ledger = new Ledger(file);
    ledger.append("unit_queued", { unitId: "wu-0001" });
    ledger.append("unit_verified", { unitId: "wu-0001", sha256: "abc" });
    ledger.assertValid();
    const lines = fs.readFileSync(file, "utf8").trim().split("\n");
    const tampered = JSON.parse(lines[1]);
    tampered.payload.sha256 = "nope";
    fs.writeFileSync(file, lines[0] + "\n" + JSON.stringify(tampered) + "\n");
    assert.throws(() => new Ledger(file), /hash/);
  });
});

describe("local coordinator end-to-end", () => {
  let child;
  let dataDir;
  const port = 18000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-e2e-"));
    child = startServer({
      PBD_PORT: String(port),
      PBD_DATA_DIR: dataDir,
      PBD_PRESET: "test",
      PBD_QUEUE: "1",
    });
    await waitFor(async () => {
      try {
        await getJson(port, "/api/status");
        return true;
      } catch {
        return false;
      }
    }, 8000, "server start");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("queues, executes, hashes, duplicate-verifies, and writes the ledger", async () => {
    const done = await waitFor(async () => {
      const status = await getJson(port, "/api/status");
      const unit = status.units[0];
      if (unit && unit.status === "verified") return status;
      if (unit && unit.status === "quarantined") {
        throw new Error("unit quarantined: " + JSON.stringify(unit));
      }
      return false;
    }, 45000, "verified unit");

    const unit = done.units[0];
    assert.equal(unit.status, "verified");
    assert.ok(unit.sha256);
    assert.equal(unit.compute.sha256, unit.verify.sha256);
    assert.equal(unit.compute.sha256, unit.sha256);
    assert.equal(unit.compute.hashOk, true);
    assert.equal(unit.verify.hashOk, true);
    assert.ok(unit.compute.elapsedMs > 50, "compute pass should use real CPU time");
    assert.ok(unit.verify.elapsedMs > 50, "verify pass should use real CPU time");
    assert.ok(done.balances.credits > 0);
    assert.ok(done.balances.usd > 0);

    const ledger = await getJson(port, "/api/ledger");
    const types = ledger.entries.map((e) => e.type);
    assert.ok(types.includes("unit_queued"));
    assert.ok(types.includes("unit_assigned"));
    assert.ok(types.includes("unit_returned"));
    assert.ok(types.includes("unit_verified"));
    assert.ok(types.includes("credit_granted"));
    const verified = ledger.entries.find((e) => e.type === "unit_verified");
    assert.equal(verified.payload.sha256, unit.sha256);

    const disk = new Ledger(path.join(dataDir, "ledger.jsonl"));
    disk.assertValid();
    assert.equal(disk.lastHash(), ledger.tip);

    const csv = await fetch("http://127.0.0.1:" + port + "/api/export.csv");
    const csvText = await csv.text();
    assert.match(csvText, /unit_verified/);
    assert.match(csvText, new RegExp(unit.sha256));
  });
});

describe("instant pause and resume", () => {
  let child;
  let dataDir;
  const port = 19000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-pause-"));
    child = startServer({
      PBD_PORT: String(port),
      PBD_DATA_DIR: dataDir,
      PBD_PRESET: "pause",
      PBD_QUEUE: "1",
    });
    await waitFor(async () => {
      try {
        const status = await getJson(port, "/api/status");
        return status.active && status.active.progress && status.active.progress.completedSteps > 0;
      } catch {
        return false;
      }
    }, 15000, "active work");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("freezes the worker immediately and continues after resume", async () => {
    const pauseRes = await fetch("http://127.0.0.1:" + port + "/api/pause", { method: "POST" });
    assert.equal(pauseRes.status, 200);
    await sleep(250);
    const pausedA = await getJson(port, "/api/status");
    assert.equal(pausedA.paused, true);
    const stepsA = pausedA.active.progress.completedSteps;
    const elapsedA = pausedA.active.elapsedMs;
    await sleep(1200);
    const pausedB = await getJson(port, "/api/status");
    assert.equal(pausedB.paused, true);
    assert.equal(pausedB.active.progress.completedSteps, stepsA);
    assert.ok(
      pausedB.active.elapsedMs - elapsedA < 400,
      "elapsed compute time should freeze while paused"
    );

    const resumeRes = await fetch("http://127.0.0.1:" + port + "/api/resume", { method: "POST" });
    assert.equal(resumeRes.status, 200);
    const resumed = await waitFor(async () => {
      const status = await getJson(port, "/api/status");
      if (status.units[0] && status.units[0].status === "verified") return status;
      if (!status.active || !status.active.progress) return false;
      if (status.active.role !== pausedA.active.role) return status;
      if (status.active.progress.completedSteps > stepsA) return status;
      return false;
    }, 8000, "progress after resume");
    assert.equal(resumed.paused, false);

    const done = await waitFor(async () => {
      const status = await getJson(port, "/api/status");
      return status.units[0] && status.units[0].status === "verified" ? status : false;
    }, 60000, "verified after resume");
    assert.equal(done.units[0].compute.sha256, done.units[0].verify.sha256);
  });
});
