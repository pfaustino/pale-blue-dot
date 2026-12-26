"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { Ledger } = require("../src/ledger");
const { Coordinator } = require("../src/coordinator");
const { acquireLock } = require("../src/lock");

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

function startServer(env) {
  const child = spawn(process.execPath, ["src/index.js"], {
    cwd: ROOT,
    env: {
      ...process.env,
      PBD_NO_OPEN: "1",
      PBD_FORCE_LOCAL: "1",
      PBD_OFFLINE: "1",
      PBD_SKIP_DOCKER_GPU: "1",
      PBD_COMPUTE_LANE: "cpu",
      PBD_CONTINUOUS: "0",
      PBD_PRESET: "test",
      PBD_QUEUE: "1",
      ...env,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let output = "";
  child.stdout.on("data", (c) => {
    output += c.toString("utf8");
  });
  child.stderr.on("data", (c) => {
    output += c.toString("utf8");
  });
  child.getLog = () => output;
  return child;
}

describe("strict ledger validation", () => {
  it("still throws on a tampered ledger", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-strict-"));
    const file = path.join(dir, "ledger.jsonl");
    const ledger = new Ledger(file);
    ledger.append("unit_queued", { unitId: "wu-0001" });
    const lines = fs.readFileSync(file, "utf8").trim().split("\n");
    const tampered = JSON.parse(lines[0]);
    tampered.payload.unitId = "wu-hacked";
    fs.writeFileSync(file, JSON.stringify(tampered) + "\n");
    assert.throws(() => new Ledger(file), /hash/);
  });
});

describe("corrupt ledger recovery", () => {
  it("backs up a sequence-broken ledger and starts cleanly", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-recover-"));
    const file = path.join(dir, "ledger.jsonl");
    const ledger = new Ledger(file);
    ledger.append("ledger_opened", { coordinator: "local-pilot" });
    ledger.append("unit_queued", { unitId: "wu-0001" });
    const lines = fs.readFileSync(file, "utf8").trim().split("\n");
    const broken = JSON.parse(lines[1]);
    broken.seq = 68;
    fs.writeFileSync(file, lines[0] + "\n" + JSON.stringify(broken) + "\n");
    fs.writeFileSync(path.join(dir, "state.json"), JSON.stringify({ units: [] }));

    assert.throws(() => new Coordinator({ dataDir: dir }), /sequence break/);

    const recovered = new Coordinator({ dataDir: dir, recoverCorrupt: true });
    assert.ok(recovered.recoveryNotice);
    assert.match(recovered.recoveryNotice.backup, /^ledger\.corrupt-/);
    assert.ok(fs.existsSync(path.join(dir, recovered.recoveryNotice.backup)));
    recovered.ledger.assertValid();
    const types = recovered.ledger.entries.map((e) => e.type);
    assert.ok(types.includes("ledger_opened"));
    assert.ok(types.includes("ledger_recovered"));
    const recoveredEvent = recovered.ledger.entries.find((e) => e.type === "ledger_recovered");
    assert.equal(recoveredEvent.payload.backup, recovered.recoveryNotice.backup);
  });
});

describe("single-instance lockfile", () => {
  it("reclaims a stale lockfile whose PID is dead", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-stale-lock-"));
    fs.writeFileSync(
      path.join(dir, "runner.lock"),
      JSON.stringify({ pid: 999999, port: 4180 })
    );
    const lock = acquireLock(dir, { port: 4199 });
    const written = JSON.parse(fs.readFileSync(path.join(dir, "runner.lock"), "utf8"));
    assert.equal(written.pid, process.pid);
    assert.equal(written.port, 4199);
    lock.release();
    assert.equal(fs.existsSync(path.join(dir, "runner.lock")), false);
  });

  it("blocks a live duplicate runner on the same dataDir", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-live-lock-"));
    const port = 24000 + Math.floor(Math.random() * 1000);
    const first = startServer({
      PBD_PORT: String(port),
      PBD_DATA_DIR: dir,
    });
    try {
      await waitFor(async () => {
        try {
          const res = await fetch("http://127.0.0.1:" + port + "/api/status");
          return res.ok;
        } catch {
          return false;
        }
      }, 8000, "first runner");

      const second = startServer({
        PBD_PORT: String(port + 1),
        PBD_DATA_DIR: dir,
      });
      const code = await new Promise((resolve) => {
        second.on("exit", resolve);
        setTimeout(() => resolve("timeout"), 5000);
      });
      assert.equal(code, 1);
      assert.match(second.getLog(), /already running \(PID /);
      assert.match(second.getLog(), /Close the other window first/);
    } finally {
      first.kill("SIGTERM");
    }
  });
});
