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

  it("loads a dynamically added cause and shader from the BOINC manifest", async () => {
    const mockDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-boinc-mock-"));
    const packed = pack(mockDir);
    const { extractWorkloadBundle } = require("../src/boinc");
    const projectDir = path.join(mockDir, "extracted");
    fs.mkdirSync(projectDir, { recursive: true });
    extractWorkloadBundle(packed.bundlePath, projectDir);
    const loaded = JSON.parse(fs.readFileSync(path.join(projectDir, "project.json"), "utf8"));
    loaded.causes.push({
      id: "rare-disease",
      cause: "Rare Disease",
      missionLead: "Finding a cure for",
      missionName: "Rare Disease",
      studyTitle: "Mock rare disease screen",
      dataset: "mock",
      license: "CC0",
      lab: "Phase 1 Pilot",
      seedOffset: 900000,
      accent: "#ffffff",
      accent2: "#dddddd",
      noun: "slices",
    });
    loaded.rolloverOrder.push("rare-disease");
    loaded.catalogs["rare-disease"] = {
      maxTier: 1,
      tiers: {
        1: {
          label: "Tier 1 · Mock rare disease",
          slices: [{ index: 0, total: 1, id: "mock-1", label: "mock-1", progress: "Slice 1 of 1 · mock-1" }],
          offlineSlices: [{ index: 0, total: 1, id: "mock-1", label: "mock-1", progress: "Slice 1 of 1 · mock-1" }],
        },
      },
    };
    const shaderSource = "@compute @workgroup_size(1) fn main() {}\n";
    fs.mkdirSync(path.join(projectDir, "shaders"), { recursive: true });
    fs.writeFileSync(path.join(projectDir, "shaders", "rare-disease.wgsl"), shaderSource);
    loaded.shaders.push({
      id: "rare-disease",
      file: "shaders/rare-disease.wgsl",
      sha256: require("crypto").createHash("sha256").update(shaderSource).digest("hex"),
      entryPoint: "main",
    });
    fs.writeFileSync(path.join(projectDir, "project.json"), JSON.stringify(loaded));
    const { loadProjectFile, causes, shaderById } = require("../src/project");
    loadProjectFile(path.join(projectDir, "project.json"));
    assert.equal(causes().some((cause) => cause.id === "rare-disease"), true);
    assert.equal(shaderById("rare-disease").file, "shaders/rare-disease.wgsl");
    const { slicesFor } = require("../src/catalog");
    assert.equal(slicesFor("rare-disease")[0].id, "mock-1");
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-boinc-dyn-"));
    fs.mkdirSync(path.join(dataDir, "projects", "pale-blue-dot"), { recursive: true });
    fs.cpSync(projectDir, path.join(dataDir, "projects", "pale-blue-dot"), { recursive: true });
    process.env.PBD_OFFLINE = "1";
    process.env.PBD_CONTINUOUS = "0";
    process.env.PBD_QUEUE = "0";
    const { Coordinator } = require("../src/coordinator");
    const coordinator = new Coordinator({ dataDir, recoverCorrupt: true });
    const shader = coordinator.readShader("rare-disease");
    assert.equal(shader.source, shaderSource);
    assert.equal(coordinator.status().researchCauses.some((cause) => cause.id === "rare-disease"), true);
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
    assert.notEqual(status.catalogComplete.epilepsy, true);
    assert.equal(coordinator.causeCursors.epilepsy || 0, cursorBefore);
    if (prevUrl == null) delete process.env.PBD_BOINC_SERVER_URL;
    else process.env.PBD_BOINC_SERVER_URL = prevUrl;
    if (offline == null) delete process.env.PBD_OFFLINE;
    else process.env.PBD_OFFLINE = offline;
    if (backoff == null) delete process.env.PBD_RETRY_BACKOFF_MS;
    else process.env.PBD_RETRY_BACKOFF_MS = backoff;
  });
});
