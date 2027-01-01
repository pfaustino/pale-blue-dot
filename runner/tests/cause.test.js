"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const workunits = require("../src/workunits");
const { makeUnit, PRESETS, normalizeCause } = workunits;
const { loadProjectForTests } = require("./load-project");

loadProjectForTests();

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
  it("defines the canonical causes with distinct seed offsets", () => {
    const RESEARCH_CAUSES = workunits.RESEARCH_CAUSES;
    assert.equal(RESEARCH_CAUSES.length, 8);
    const ids = RESEARCH_CAUSES.map((c) => c.id);
    assert.deepEqual(ids, [
      "lung-cancer",
      "parkinsons",
      "alzheimers",
      "epilepsy",
      "climate-oceans",
      "antimicrobial-resistance",
      "clean-energy",
      "neglected-diseases",
    ]);
    const offsets = RESEARCH_CAUSES.map((c) => c.seedOffset);
    assert.equal(new Set(offsets).size, 8);
    const lung = makeUnit(1, PRESETS.test, "lung-cancer");
    const park = makeUnit(1, PRESETS.test, "parkinsons");
    const alz = makeUnit(1, PRESETS.test, "alzheimers");
    const epi = makeUnit(1, PRESETS.test, "epilepsy");
    assert.equal(lung.researchLabel, "Lung Cancer");
    assert.equal(park.researchLabel, "Parkinson's");
    assert.equal(alz.researchLabel, "Alzheimer's");
    assert.equal(epi.researchLabel, "Epilepsy");
    assert.notEqual(lung.seed, park.seed);
    assert.notEqual(alz.seed, epi.seed);
  });

  it("normalizes common case-insensitive aliases", () => {
    assert.equal(normalizeCause("Alzheimer"), "alzheimers");
    assert.equal(normalizeCause("alzheimers"), "alzheimers");
    assert.equal(normalizeCause("Alzheimer's"), "alzheimers");
    assert.equal(normalizeCause("Parkinson"), "parkinsons");
    assert.equal(normalizeCause("Parkinson's"), "parkinsons");
    assert.equal(normalizeCause("EPILEPSY"), "epilepsy");
    assert.equal(normalizeCause("lung"), "lung-cancer");
    assert.equal(normalizeCause("climate"), "climate-oceans");
    assert.equal(normalizeCause("amr"), "antimicrobial-resistance");
    assert.equal(normalizeCause("clean-energy"), "clean-energy");
    assert.equal(normalizeCause("zika"), "neglected-diseases");
    assert.equal(normalizeCause("neglected tropical diseases"), "neglected-diseases");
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
      PBD_OFFLINE: "1",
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
    assert.match(queued.queued[0].studyTitle, /Gait dynamics/);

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

    const alz = await fetch("http://127.0.0.1:" + port + "/api/research-cause", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ causeId: "Alzheimer's" }),
    }).then((r) => r.json());
    assert.equal(alz.researchCause, "alzheimers");

    const epi = await fetch("http://127.0.0.1:" + port + "/api/research-cause", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ cause: "epilepsy" }),
    }).then((r) => r.json());
    assert.equal(epi.researchCause, "epilepsy");
  });
});

describe("CORS and private network access", () => {
  let child;
  const port = 26000 + Math.floor(Math.random() * 1000);
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-cors-"));

  before(async () => {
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
      PBD_OFFLINE: "1",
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
    }, 8000, "cors server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("answers portal preflight and API requests with CORS and PNA headers", async () => {
    const origin = "https://pale-blue-dot.apps.grok.bot";
    const preflight = await fetch("http://127.0.0.1:" + port + "/api/status", {
      method: "OPTIONS",
      headers: {
        Origin: origin,
        "Access-Control-Request-Method": "GET",
        "Access-Control-Request-Headers": "Content-Type",
        "Access-Control-Request-Private-Network": "true",
      },
    });
    assert.equal(preflight.status, 204);
    assert.equal(preflight.headers.get("access-control-allow-origin"), origin);
    assert.equal(preflight.headers.get("vary"), "Origin");
    assert.match(preflight.headers.get("access-control-allow-methods"), /GET/);
    assert.match(preflight.headers.get("access-control-allow-headers"), /Content-Type/);
    assert.equal(preflight.headers.get("access-control-allow-private-network"), "true");

    const status = await fetch("http://127.0.0.1:" + port + "/api/status", {
      headers: { Origin: origin },
    });
    assert.equal(status.status, 200);
    assert.equal(status.headers.get("access-control-allow-origin"), origin);
    assert.equal(status.headers.get("access-control-allow-private-network"), "true");

    const local = await fetch("http://127.0.0.1:" + port + "/api/status", {
      headers: { Origin: "http://localhost:4173" },
    });
    assert.equal(local.headers.get("access-control-allow-origin"), "http://localhost:4173");

    const pages = await fetch("http://127.0.0.1:" + port + "/api/status", {
      headers: { Origin: "https://pfaustino.github.io" },
    });
    assert.equal(pages.status, 200);
    assert.equal(pages.headers.get("access-control-allow-origin"), "https://pfaustino.github.io");
    assert.equal(pages.headers.get("access-control-allow-private-network"), "true");

    const denied = await fetch("http://127.0.0.1:" + port + "/api/status", {
      headers: { Origin: "https://evil.example" },
    });
    assert.equal(denied.headers.get("access-control-allow-origin"), null);
  });
});
