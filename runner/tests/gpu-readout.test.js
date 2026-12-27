"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { gpuReadout, shortGpuName } = require("../src/public/gpu-readout");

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

describe("dashboard GPU utilization readout", () => {
  it("places a live GPU widget beside the Active Mission banner", () => {
    const html = fs.readFileSync(path.join(ROOT, "src", "public", "index.html"), "utf8");
    const css = fs.readFileSync(path.join(ROOT, "src", "public", "styles.css"), "utf8");
    const app = fs.readFileSync(path.join(ROOT, "src", "public", "app.js"), "utf8");
    assert.match(html, /class="mission-row"/);
    assert.match(html, /id="researchBanner"/);
    assert.match(html, /id="gpuReadout"/);
    assert.match(html, /id="gpuRingValue"/);
    assert.match(html, /id="gpuLaneBadge"/);
    assert.match(html, /src="\/gpu-readout.js"/);
    assert.match(css, /\.gpu-readout\.high/);
    assert.match(css, /\.gpu-readout\.unavailable/);
    assert.match(app, /renderGpuReadout\(status\)/);
    assert.match(app, /PBDGpuReadout\.gpuReadout\(status\)/);
  });

  it("maps live nvidia-smi metrics onto the banner readout", () => {
    assert.equal(shortGpuName("NVIDIA GeForce RTX 4070 SUPER"), "RTX 4070 SUPER");
    const view = gpuReadout({
      gpu: {
        name: "NVIDIA GeForce RTX 4070 SUPER",
        utilizationGpu: 37,
        temperatureC: 62,
        vramUsedMb: 2048,
        vramTotalMb: 12282,
      },
      computeLane: { active: "webgpu" },
    });
    assert.equal(view.available, true);
    assert.equal(view.name, "RTX 4070 SUPER");
    assert.equal(view.percentLabel, "37%");
    assert.equal(view.utilization, 37);
    assert.equal(view.load, "active");
    assert.equal(view.meta, "62 °C · 2048 / 12282 MB");
    assert.equal(view.lane, "WebGPU");
    assert.equal(view.percentLabel.includes("NaN"), false);
  });

  it("uses cool, active, and high-load colors from utilization", () => {
    assert.equal(gpuReadout({ gpu: { name: "GPU", utilizationGpu: 12 } }).load, "low");
    assert.equal(gpuReadout({ gpu: { name: "GPU", utilizationGpu: 30 } }).load, "active");
    assert.equal(gpuReadout({ gpu: { name: "GPU", utilizationGpu: 81 } }).load, "high");
    assert.equal(gpuReadout({ gpu: { name: "GPU", utilizationGpu: 81 }, computeLane: { active: "local-cpu" } }).lane, "CPU");
  });

  it("renders GPU unavailable when status.gpu is null or utilization is missing", () => {
    const missingGpu = gpuReadout({ gpu: null, computeLane: { active: "local-cpu" } });
    assert.equal(missingGpu.available, false);
    assert.equal(missingGpu.name, "GPU unavailable");
    assert.equal(missingGpu.percentLabel, "—");
    assert.equal(missingGpu.load, "unavailable");
    assert.equal(missingGpu.lane, "CPU");
    assert.equal(String(missingGpu.percentLabel).includes("NaN"), false);

    const missingUtil = gpuReadout({
      gpu: { name: "AMD Radeon RX 7600", utilizationGpu: null, vramTotalMb: 8192 },
    });
    assert.equal(missingUtil.available, false);
    assert.equal(missingUtil.name, "GPU unavailable");
    assert.equal(missingUtil.percentLabel, "—");
    assert.equal(missingUtil.meta, "");
    assert.equal(JSON.stringify(missingUtil).includes("NaN"), false);
  });
});

describe("GPU readout status payload", () => {
  let child;
  const port = 24100 + Math.floor(Math.random() * 800);

  before(async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-gpu-readout-"));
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
    }, 8000, "gpu readout server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("serves the GPU widget and maps the live /api/status payload", async () => {
    const html = await fetch("http://127.0.0.1:" + port + "/").then((r) => r.text());
    assert.match(html, /id="gpuReadout"/);
    const script = await fetch("http://127.0.0.1:" + port + "/gpu-readout.js");
    assert.equal(script.status, 200);

    const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
    assert.equal(Object.prototype.hasOwnProperty.call(status, "gpu"), true);
    const view = gpuReadout(status);
    if (status.gpu && Number.isFinite(Number(status.gpu.utilizationGpu))) {
      assert.equal(view.available, true);
      assert.match(view.percentLabel, /^\d+%$/);
      assert.ok(view.name);
    } else {
      assert.equal(view.available, false);
      assert.equal(view.name, "GPU unavailable");
      assert.equal(view.percentLabel, "—");
    }
    assert.equal(JSON.stringify(view).includes("NaN"), false);
  });
});
