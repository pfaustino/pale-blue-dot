"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");

const ROOT = path.join(__dirname, "..");

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function waitFor(fn, timeoutMs, label) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const value = await fn();
    if (value) return value;
    await sleep(120);
  }
  throw new Error("timeout waiting for " + label);
}

function startServer(env) {
  return spawn(process.execPath, ["src/index.js"], {
    cwd: ROOT,
    env: {
      ...process.env,
      PBD_NO_OPEN: "1",
      PBD_FORCE_LOCAL: "1",
      PBD_OFFLINE: "1",
      PBD_SKIP_DOCKER_GPU: "1",
      PBD_COMPUTE_LANE: "cpu",
      PBD_PRESET: "test",
      ...env,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
}

async function getJson(port, pathname) {
  const res = await fetch("http://127.0.0.1:" + port + pathname);
  assert.equal(res.status, 200);
  return res.json();
}

describe("manual queue API", () => {
  let child;
  let dataDir;
  const port = 21000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-queue-"));
    child = startServer({
      PBD_PORT: String(port),
      PBD_DATA_DIR: dataDir,
      PBD_QUEUE: "1",
      PBD_CONTINUOUS: "0",
    });
    await waitFor(async () => {
      try {
        await getJson(port, "/api/status");
        return true;
      } catch {
        return false;
      }
    }, 8000, "queue server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("queues unique unit IDs and seeds and writes ledger events", async () => {
    const before = await getJson(port, "/api/status");
    const res = await fetch("http://127.0.0.1:" + port + "/api/queue", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ count: 3 }),
    });
    assert.equal(res.status, 200);
    const body = await res.json();
    assert.equal(body.queued.length, 3);
    const ids = body.queued.map((u) => u.unitId);
    const seeds = body.queued.map((u) => u.seed);
    assert.deepEqual(ids, ["wu-0002", "wu-0003", "wu-0004"]);
    assert.equal(new Set(ids).size, 3);
    assert.equal(new Set(seeds).size, 3);
    assert.ok(!seeds.includes(before.units[0] && 1017));

    const status = await getJson(port, "/api/status");
    assert.equal(status.units.length, 4);
    const allIds = status.units.map((u) => u.unitId);
    assert.equal(new Set(allIds).size, 4);

    const ledger = await getJson(port, "/api/ledger");
    const queued = ledger.entries.filter((e) => e.type === "unit_queued").map((e) => e.payload.unitId);
    assert.ok(queued.includes("wu-0002"));
    assert.ok(queued.includes("wu-0003"));
    assert.ok(queued.includes("wu-0004"));

    const state = JSON.parse(fs.readFileSync(path.join(dataDir, "state.json"), "utf8"));
    assert.equal(state.units.length, 4);
  });
});

describe("continuous mode", () => {
  let child;
  let dataDir;
  const port = 22000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-cont-"));
    child = startServer({
      PBD_PORT: String(port),
      PBD_DATA_DIR: dataDir,
      PBD_QUEUE: "1",
      PBD_CONTINUOUS: "1",
    });
    await waitFor(async () => {
      try {
        await getJson(port, "/api/status");
        return true;
      } catch {
        return false;
      }
    }, 8000, "continuous server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("auto-queues a fresh unit when the queue drains", async () => {
    const status = await getJson(port, "/api/status");
    assert.equal(status.continuous, true);

    const grown = await waitFor(async () => {
      const live = await getJson(port, "/api/status");
      if (live.units.length >= 2) return live;
      return false;
    }, 30000, "continuous auto-queue");

    assert.ok(grown.units.some((u) => u.unitId === "wu-0001" && u.status === "verified"));
    assert.ok(grown.units.some((u) => u.unitId === "wu-0002"));
    const seeds = grown.units.map((u) => {
      const state = JSON.parse(fs.readFileSync(path.join(dataDir, "state.json"), "utf8"));
      const found = state.units.find((s) => s.unitId === u.unitId);
      return found && found.seed;
    });
    assert.equal(new Set(seeds).size, seeds.length);

    const ledger = await getJson(port, "/api/ledger");
    const queued = ledger.entries.filter((e) => e.type === "unit_queued").map((e) => e.payload.unitId);
    assert.ok(queued.includes("wu-0002"));
  });
});
