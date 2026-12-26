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

describe("per-cause slice cursor", () => {
  let child;
  let dataDir;
  const port = 22000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-slice-"));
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
    }, 8000, "slice server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("queues distinct epilepsy recordings and stops at the catalog end", async () => {
    await fetch("http://127.0.0.1:" + port + "/api/queue", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ count: 1 }),
    });
    const done = await waitFor(async () => {
      const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
      if (status.units.length >= 2 && status.units.every((u) => u.status === "verified")) return status;
      return false;
    }, 30000, "two epilepsy units");
    assert.match(done.units[0].sliceProgress, /chb01_03\.edf/);
    assert.match(done.units[1].sliceProgress, /chb01_04\.edf/);
    assert.notEqual(done.units[0].sha256, done.units[1].sha256);

    const extra = await fetch("http://127.0.0.1:" + port + "/api/queue", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ count: 3 }),
    }).then((r) => r.json());
    assert.equal(extra.queued.length, 0);
    assert.equal(extra.status.catalogComplete.epilepsy, true);
    assert.match(extra.status.catalogProgress, /Catalog complete: 2\/2/);
    const state = JSON.parse(fs.readFileSync(path.join(dataDir, "state.json"), "utf8"));
    assert.equal(state.causeCursors.epilepsy, 2);
  });
});
