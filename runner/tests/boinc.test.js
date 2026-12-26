"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { pack } = require("../../boinc-server/pack");
const { ensureWorkloadBundle, WAITING } = require("../src/boinc");
const { Coordinator } = require("../src/coordinator");

describe("BOINC workload distribution", () => {
  let child;
  const port = 23000 + Math.floor(Math.random() * 1000);
  const dist = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-boinc-dist-"));

  before(async () => {
    pack(dist);
    child = spawn(process.execPath, [path.join(__dirname, "..", "..", "boinc-server", "server.js")], {
      env: { ...process.env, PBD_BOINC_PORT: String(port), PBD_BOINC_DIST: dist },
      stdio: ["ignore", "pipe", "pipe"],
    });
    const start = Date.now();
    while (Date.now() - start < 5000) {
      try {
        const res = await fetch("http://127.0.0.1:" + port + "/api/boinc/manifest");
        if (res.ok) return;
      } catch {
        /* starting */
      }
      await new Promise((r) => setTimeout(r, 50));
    }
    throw new Error("BOINC server did not start");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("serves a SHA-256 manifest and workload bundle", async () => {
    const manifest = await fetch("http://127.0.0.1:" + port + "/api/boinc/manifest").then((r) => r.json());
    assert.equal(manifest.project, "pale-blue-dot");
    assert.match(manifest.sha256, /^[a-f0-9]{64}$/);
    const work = await fetch("http://127.0.0.1:" + port + "/api/boinc/get_work?cause=epilepsy").then((r) => r.json());
    assert.equal(work.researchCause, "epilepsy");
    const zip = Buffer.from(await fetch("http://127.0.0.1:" + port + "/api/boinc/download/" + manifest.bundle).then((r) => r.arrayBuffer()));
    const digest = require("crypto").createHash("sha256").update(zip).digest("hex");
    assert.equal(digest, manifest.sha256);
    const reported = await fetch("http://127.0.0.1:" + port + "/api/boinc/report_result", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ unitId: "wu-0001", sha256: "abc" }),
    }).then((r) => r.json());
    assert.equal(reported.ok, true);
  });

  it("downloads and verifies the workload bundle from the scheduling server", async () => {
    const prev = process.env.PBD_BOINC_SERVER_URL;
    const offline = process.env.PBD_OFFLINE;
    process.env.PBD_BOINC_SERVER_URL = "http://127.0.0.1:" + port;
    delete process.env.PBD_OFFLINE;
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-boinc-client-"));
    const ready = await ensureWorkloadBundle(dataDir);
    assert.equal(fs.existsSync(ready.runner), true);
    assert.match(ready.runner, /projects[\\/]pale-blue-dot[\\/]workloads[\\/]run-unit\.js$/);
    if (prev == null) delete process.env.PBD_BOINC_SERVER_URL;
    else process.env.PBD_BOINC_SERVER_URL = prev;
    if (offline == null) delete process.env.PBD_OFFLINE;
    else process.env.PBD_OFFLINE = offline;
  });

  it("waits when the BOINC scheduling server is unreachable", async () => {
    const prevUrl = process.env.PBD_BOINC_SERVER_URL;
    const offline = process.env.PBD_OFFLINE;
    const backoff = process.env.PBD_RETRY_BACKOFF_MS;
    process.env.PBD_BOINC_SERVER_URL = "http://127.0.0.1:1";
    process.env.PBD_OFFLINE = "0";
    process.env.PBD_RETRY_BACKOFF_MS = "0";
    process.env.PBD_CONTINUOUS = "0";
    process.env.PBD_QUEUE = "0";
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-boinc-wait-"));
    const coordinator = new Coordinator({ dataDir, recoverCorrupt: true });
    const cursorBefore = coordinator.causeCursors.epilepsy || 0;
    await coordinator.tick();
    const status = coordinator.status();
    assert.equal(status.boincWaiting, true);
    assert.equal(status.boincStatus, WAITING);
    assert.equal(status.catalogComplete.epilepsy, false);
    assert.equal(coordinator.causeCursors.epilepsy || 0, cursorBefore);
    if (prevUrl == null) delete process.env.PBD_BOINC_SERVER_URL;
    else process.env.PBD_BOINC_SERVER_URL = prevUrl;
    if (offline == null) delete process.env.PBD_OFFLINE;
    else process.env.PBD_OFFLINE = offline;
    if (backoff == null) delete process.env.PBD_RETRY_BACKOFF_MS;
    else process.env.PBD_RETRY_BACKOFF_MS = backoff;
  });
});
