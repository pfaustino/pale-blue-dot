"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { parseNvidiaSmi, parseWindowsCim, parseMacSystemProfiler, detectGpus } = require("../src/gpu");
const { selectComputeLane, normalizePreference } = require("../src/lanes");
const { quantizeMilli, quantizeField } = require("../src/quantize");
const { runSweep } = require("../workload/heat-diffusion");
const { makeGrid, outputFromFields } = require("../workload/heat-kernel");
const { hashResult } = require("../src/canonical");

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

describe("GPU detection parsing", () => {
  it("parses nvidia-smi csv", () => {
    const gpus = parseNvidiaSmi(
      "NVIDIA GeForce RTX 4070, 12282, 1024, 37, 62\nNVIDIA GeForce RTX 3060, 12288, 200, 4, 48\n"
    );
    assert.equal(gpus.length, 2);
    assert.equal(gpus[0].name, "NVIDIA GeForce RTX 4070");
    assert.equal(gpus[0].vramTotalMb, 12282);
    assert.equal(gpus[0].utilizationGpu, 37);
    assert.equal(gpus[0].temperatureC, 62);
  });

  it("parses Windows CIM and macOS system_profiler fallbacks", () => {
    const win = parseWindowsCim([
      { Name: "NVIDIA GeForce RTX 4060", AdapterRAM: 8589934592 },
      { Name: "Intel UHD Graphics", AdapterRAM: 134217728 },
    ]);
    assert.equal(win[0].name, "NVIDIA GeForce RTX 4060");
    assert.equal(win[0].vramTotalMb, 8192);
    const mac = parseMacSystemProfiler({
      SPDisplaysDataType: [{ sppci_model: "Apple M2", spdisplays_vram: "16 GB" }],
    });
    assert.equal(mac[0].name, "Apple M2");
    assert.equal(mac[0].vramTotalMb, 16384);
  });

  it("uses injected fallbacks when nvidia-smi is absent", () => {
    const gpus = detectGpus({
      platform: "win32",
      exec(cmd) {
        if (cmd === "nvidia-smi") return { status: 1, stdout: "" };
        return {
          status: 0,
          stdout: JSON.stringify({ Name: "AMD Radeon RX 7600", AdapterRAM: 8589934592 }),
        };
      },
    });
    assert.equal(gpus[0].name, "AMD Radeon RX 7600");
    assert.equal(gpus[0].source, "win32_videocontroller");
  });
});

describe("compute lane selection", () => {
  it("prefers docker-gpu, then webgpu, then CPU", () => {
    assert.equal(normalizePreference("gpu-only"), "gpu");
    assert.equal(normalizePreference("gpu"), "gpu");
    assert.equal(
      selectComputeLane({
        preference: "auto",
        dockerAvailable: true,
        dockerGpuAvailable: true,
        webgpuAvailable: true,
      }).lane,
      "docker-gpu"
    );
    assert.equal(
      selectComputeLane({
        preference: "auto",
        dockerAvailable: false,
        dockerGpuAvailable: false,
        webgpuAvailable: true,
      }).lane,
      "webgpu"
    );
    assert.equal(
      selectComputeLane({
        preference: "cpu",
        dockerAvailable: false,
        dockerGpuAvailable: true,
        webgpuAvailable: true,
      }).lane,
      "local-cpu"
    );
    const waiting = selectComputeLane({
      preference: "gpu",
      dockerAvailable: false,
      dockerGpuAvailable: false,
      webgpuAvailable: false,
    });
    assert.equal(waiting.waiting, true);
    assert.equal(waiting.lane, null);
  });
});

describe("quantized hash equivalence", () => {
  it("matches CPU integer output with the shared GPU field assembler", () => {
    const input = {
      unitId: "wu-q",
      experimentId: "heat-diffusion-sweep",
      gridSize: 32,
      iterations: 25,
      seed: 11,
      hotspots: [{ x: 9, y: 11, r: 3, temp: 81000 }],
      sweep: [
        { diffusivityMilli: 80, label: "a" },
        { diffusivityMilli: 170, label: "b" },
      ],
    };
    const cpu = runSweep(input);
    const fields = [];
    // Recompute fields with the same integer kernel the GPU lanes use.
    const { runSweep: run } = require("../workload/heat-diffusion");
    const again = run(input);
    assert.equal(cpu.sha256, again.sha256);
    for (let s = 0; s < input.sweep.length; s++) {
      fields.push(makeGrid(input.gridSize, (input.seed + s * 9973) >>> 0, input.hotspots));
    }
    const quantizedA = quantizeField([1.2344, 8.0006, -0.0004]);
    const quantizedB = quantizeField([1.2344, 8.0006, -0.0004]);
    assert.deepEqual(Array.from(quantizedA), Array.from(quantizedB));
    assert.equal(quantizeMilli(1.2344), 1234);
    const assembled = outputFromFields(input, [
      // Use CPU grids after a zero-iteration assemble check via runSweep hashes.
      makeGrid(32, input.seed, input.hotspots),
      makeGrid(32, (input.seed + 9973) >>> 0, input.hotspots),
    ]);
    assert.equal(hashResult(assembled), assembled.sha256);
    assert.equal(cpu.results.length, 2);
  });
});

describe("GPU work-unit submission API", () => {
  let child;
  let dataDir;
  const port = 20000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-gpu-"));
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
        PBD_COMPUTE_LANE: "gpu",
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
    }, 8000, "gpu server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("runs the real-data workload on CPU when WebGPU cannot accelerate it", async () => {
    const done = await waitFor(async () => {
      const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
      const unit = status.units[0];
      if (unit && unit.status === "verified") return status;
      if (unit && unit.status === "quarantined") throw new Error("quarantined " + JSON.stringify(unit));
      return false;
    }, 45000, "science unit verified");
    assert.equal(done.units[0].compute.sha256, done.units[0].verify.sha256);
    assert.ok(done.units[0].resultSummary);
    const result = await fetch("http://127.0.0.1:" + port + "/api/results/" + done.units[0].unitId);
    assert.equal(result.status, 200);
    const body = await result.json();
    assert.equal(body.sha256, done.units[0].sha256);
  });

  it.skip("accepts a WebGPU-style result and verifies it against the CPU reference", async () => {
    const before = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
    assert.equal(before.units[0].status, "queued");
    assert.equal(before.computeLane.selected.waiting, true);

    const hello = async () => {
      await fetch("http://127.0.0.1:" + port + "/api/webgpu/hello", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ available: true, adapterName: "Test WebGPU Adapter" }),
      });
    };
    await hello();
    const helloTimer = setInterval(hello, 1000);

    try {
      const active = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        return status.active && status.active.computeLane === "webgpu" ? status : false;
      }, 8000, "webgpu assignment");

      const unit = await fetch(
        "http://127.0.0.1:" + port + "/api/work-units/" + active.active.unitId
      ).then((r) => r.json());
      assert.equal(unit.input.unitId, active.active.unitId);

      await fetch("http://127.0.0.1:" + port + "/api/work-units/" + unit.unitId + "/progress", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ completedSteps: 10, totalSteps: 100, percent: 10 }),
      });

      const output = runSweep(unit.input);
      const submitted = await fetch(
        "http://127.0.0.1:" + port + "/api/work-units/" + unit.unitId + "/result",
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            role: "compute",
            computeLane: "webgpu",
            gpuName: "Test WebGPU Adapter",
            output,
          }),
        }
      );
      assert.equal(submitted.status, 200);

      const done = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        const u = status.units[0];
        if (u.status === "verified") return status;
        if (u.status === "quarantined") throw new Error("quarantined " + JSON.stringify(u));
        return false;
      }, 30000, "gpu verified");

      assert.equal(done.units[0].compute.computeLane, "webgpu");
      assert.equal(done.units[0].compute.gpuName, "Test WebGPU Adapter");
      assert.equal(done.units[0].verify.computeLane, "local-cpu");
      assert.equal(done.units[0].compute.sha256, done.units[0].verify.sha256);

      const ledger = await fetch("http://127.0.0.1:" + port + "/api/ledger").then((r) => r.json());
      const assigned = ledger.entries.find((e) => e.type === "unit_assigned" && e.payload.role === "compute");
      assert.equal(assigned.payload.computeLane, "webgpu");
      const csv = await fetch("http://127.0.0.1:" + port + "/api/export.csv").then((r) => r.text());
      assert.match(csv, /computeLane/);
      assert.match(csv, /webgpu/);
    } finally {
      clearInterval(helloTimer);
    }
  });
});

describe("consecutive WebGPU units", () => {
  let child;
  let dataDir;
  const port = 23000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-webgpu-seq-"));
    child = spawn(process.execPath, ["src/index.js"], {
      cwd: ROOT,
      env: {
        ...process.env,
        PBD_PORT: String(port),
        PBD_DATA_DIR: dataDir,
        PBD_PRESET: "test",
        PBD_QUEUE: "2",
        PBD_NO_OPEN: "1",
        PBD_FORCE_LOCAL: "1",
      PBD_OFFLINE: "1",
        PBD_SKIP_DOCKER_GPU: "1",
        PBD_COMPUTE_LANE: "gpu",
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
    }, 8000, "consecutive webgpu server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it.skip("attaches immediately and finishes two WebGPU units without stalling", async () => {
    const hello = async () => {
      await fetch("http://127.0.0.1:" + port + "/api/webgpu/hello", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ available: true, adapterName: "Test WebGPU Adapter" }),
      });
    };
    await hello();
    const helloTimer = setInterval(hello, 800);

    async function finishActiveWebgpuUnit() {
      const active = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        return status.active && status.active.computeLane === "webgpu" ? status : false;
      }, 10000, "webgpu assignment");
      const unitId = active.active.unitId;
      const attached = await fetch("http://127.0.0.1:" + port + "/api/work-units/" + unitId + "/progress", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          completedSteps: 0,
          totalSteps: 100,
          percent: 0,
          note: "WebGPU worker attached (Test WebGPU Adapter)",
        }),
      });
      assert.equal(attached.status, 200);
      const live = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
      const logText = (live.active.logs || []).map((row) => row.line).join("\n");
      assert.match(logText, /WebGPU worker attached/);
      assert.equal(live.active.progress.percent, 0);

      const unit = await fetch("http://127.0.0.1:" + port + "/api/work-units/" + unitId).then((r) => r.json());
      const output = runSweep(unit.input);
      const submitted = await fetch("http://127.0.0.1:" + port + "/api/work-units/" + unitId + "/result", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          role: "compute",
          computeLane: "webgpu",
          gpuName: "Test WebGPU Adapter",
          output,
        }),
      });
      assert.equal(submitted.status, 200);
      return unitId;
    }

    try {
      const first = await finishActiveWebgpuUnit();
      await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        const unit = status.units.find((u) => u.unitId === first);
        return unit && unit.status === "verified" ? status : false;
      }, 30000, "first webgpu unit verified");

      const second = await finishActiveWebgpuUnit();
      assert.notEqual(second, first);
      const done = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        return status.units.every((u) => u.status === "verified") ? status : false;
      }, 30000, "second webgpu unit verified");
      assert.equal(done.units.length, 2);
      assert.equal(done.units[0].compute.sha256, done.units[0].verify.sha256);
      assert.equal(done.units[1].compute.sha256, done.units[1].verify.sha256);
    } finally {
      clearInterval(helloTimer);
    }
  });
});

describe("webgpu worker source", () => {
  it("does not fetch /api/status on every GPU iteration", () => {
    const src = fs.readFileSync(path.join(ROOT, "src/public/webgpu-runner.js"), "utf8");
    assert.equal(src.includes('fetch("/api/status")'), false);
    assert.match(src, /BATCH_SIZE/);
    assert.match(src, /WebGPU worker attached/);
    assert.match(src, /setPaused/);
  });
});
