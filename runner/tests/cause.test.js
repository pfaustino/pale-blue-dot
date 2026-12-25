"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { RESEARCH_CAUSES, makeUnit, PRESETS } = require("../src/workunits");

const ROOT = path.join(__dirname, "..");

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function waitFor(fn, timeoutMs, label) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const value = await fn();
    if (value) return value;
    await sleep(100);
  }
  throw new Error("timeout waiting for " + label);
}

describe("research cause catalog", () => {
  it("defines the five pilot causes with distinct seed offsets", () => {
    assert.equal(RESEARCH_CAUSES.length, 5);
    const ids = RESEARCH_CAUSES.map((c) => c.id);
    assert.deepEqual(ids, ["lung-cancer", "parkinsons", "climate", "amr", "clean-energy"]);
    const offsets = RESEARCH_CAUSES.map((c) => c.seedOffset);
    assert.equal(new Set(offsets).size, 5);
    const lung = makeUnit(1, PRESETS.test, "lung-cancer");
    const park = makeUnit(1, PRESETS.test, "parkinsons");
    assert.equal(lung.researchLabel, "Lung Cancer");
    assert.equal(park.researchLabel, "Parkinson's");
    assert.notEqual(lung.seed, park.seed);
  });
});

describe("research cause API", () => {
  let child;
  let dataDir;
  const port = 25000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-cause-"));
    child = spawn(process.execPath, ["src/index.js"], {
      cwd: ROOT,
      env: {
        ...process.env,
        PBD_PORT: String(port),
        PBD_DATA_DIR: dataDir,
        PBD_PRESET: "test",
        PBD_QUEUE: "1",
        PBD_NO_OPEN: "1",
        PBD_FORCE_LOCAL: "1",
        PBD_SKIP_DOCKER_GPU: "1",
        PBD_COMPUTE_LANE: "cpu",
        PBD_CONTINUOUS: "0",
      },
      stdio: ["ignore", "pipe", "pipe"],
    });
    await waitFor(async () => {
      try {
        const res = await fetch("http://127.0.0.1:" + port + "/api/status");
        return res.ok;
      } catch {
        return false;
      }
    }, 8000, "cause server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("switches cause live and tags newly queued units and ledger events", async () => {
    const before = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
    assert.equal(before.researchCause, "lung-cancer");
    assert.equal(before.units[0].researchLabel, "Lung Cancer");

    const switched = await fetch("http://127.0.0.1:" + port + "/api/research-cause", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ researchCause: "parkinsons" }),
    }).then((r) => r.json());
    assert.equal(switched.researchCause, "parkinsons");

    const queued = await fetch("http://127.0.0.1:" + port + "/api/queue", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ count: 1 }),
    }).then((r) => r.json());
    assert.equal(queued.queued[0].researchCause, "parkinsons");
    assert.equal(queued.queued[0].researchLabel, "Parkinson's");
    assert.match(queued.queued[0].studyTitle, /Alpha-Synuclein/);

    const verified = await waitFor(async () => {
      const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
      const park = status.units.find((u) => u.researchCause === "parkinsons" && u.status === "verified");
      return park ? status : false;
    }, 30000, "parkinsons unit verified");

    const ledger = await fetch("http://127.0.0.1:" + port + "/api/ledger").then((r) => r.json());
    const queuedEvent = ledger.entries.find(
      (e) => e.type === "unit_queued" && e.payload.researchCause === "parkinsons"
    );
    const assignedEvent = ledger.entries.find(
      (e) => e.type === "unit_assigned" && e.payload.researchCause === "parkinsons"
    );
    const verifiedEvent = ledger.entries.find(
      (e) => e.type === "unit_verified" && e.payload.researchCause === "parkinsons"
    );
    assert.ok(queuedEvent);
    assert.ok(assignedEvent);
    assert.ok(verifiedEvent);
    assert.equal(verified.units.find((u) => u.researchCause === "parkinsons").researchLabel, "Parkinson's");

    const state = JSON.parse(fs.readFileSync(path.join(dataDir, "state.json"), "utf8"));
    assert.equal(state.researchCause, "parkinsons");
  });
});
