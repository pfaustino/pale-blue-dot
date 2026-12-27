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

describe("progress dashboard status", () => {
  let child;
  const port = 23000 + Math.floor(Math.random() * 1000);

  before(async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-progress-"));
    child = spawn(process.execPath, ["src/index.js"], {
      cwd: ROOT,
      env: {
        ...process.env,
        PBD_PORT: String(port),
        PBD_DATA_DIR: dataDir,
        PBD_PRESET: "test",
        PBD_QUEUE: "1",
        PBD_CONTINUOUS: "0",
        PBD_NO_OPEN: "1",
        PBD_FORCE_LOCAL: "1",
        PBD_OFFLINE: "1",
        PBD_RESEARCH_CAUSE: "epilepsy",
        PBD_COMPUTE_LANE: "cpu",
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
    }, 8000, "progress server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("exposes catalog slices for the visual progress map", async () => {
    const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
    const epilepsy = status.catalogs.find((c) => c.id === "epilepsy");
    assert.equal(status.catalogs.length, 7);
    assert.equal(epilepsy.size, 2);
    assert.equal(epilepsy.slices[0].label, "chb01_03.edf");
    assert.equal(epilepsy.slices[1].label, "chb01_04.edf");
    assert.equal(status.balances.realUsd, 0);
    assert.equal(status.balances.simulated, true);
  });
});
