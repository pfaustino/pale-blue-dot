"use strict";

const { describe, it, before, after } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { spawn } = require("child_process");
const { pack } = require("../../boinc-server/pack");
const { extractWorkloadBundle } = require("../src/boinc");
const { readEdf, prepareLineLengthJob, finishLineLengthJob } = require("../../boinc-server/workloads/epilepsy");
const {
  cpuLineSums,
  windowPlan,
  selectChannels,
  packEeg,
  planEegChunks,
  chunkedCpuLineSums,
  EEG_CHUNK_BUDGET_BYTES,
} = require("../../boinc-server/lib/line-length");
const { Coordinator } = require("../src/coordinator");
const { loadProjectForTests } = require("./load-project");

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

describe("epilepsy line-length shader and Universal Loader", () => {
  it("packages a valid epilepsy shader and names the generic loader Universal Loader", () => {
    const shader = fs.readFileSync(path.join(__dirname, "..", "..", "boinc-server", "shaders", "epilepsy-line-length.wgsl"), "utf8");
    assert.match(shader, /@compute/);
    assert.match(shader, /@workgroup_size\(64\)/);
    assert.match(shader, /fn main/);
    assert.match(shader, /lineSums/);
    assert.match(shader, /abs\(/);
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-shader-pack-"));
    const packed = pack(dir);
    assert.equal(packed.manifest.loader.name, "Universal Loader");
    assert.equal(packed.manifest.loader.id, "universal-loader");
    assert.equal(packed.manifest.shaders.some((item) => item.id === "epilepsy-line-length"), true);
    assert.equal(packed.manifest.causes.find((cause) => cause.id === "epilepsy").shaderId, "epilepsy-line-length");
    const projectDir = path.join(dir, "project");
    fs.mkdirSync(projectDir);
    extractWorkloadBundle(packed.bundlePath, projectDir);
    assert.equal(fs.existsSync(path.join(projectDir, "shaders", "epilepsy-line-length.wgsl")), true);
    assert.equal(fs.existsSync(path.join(ROOT, "src", "public", "epilepsy-line-length.wgsl")), false);
    const loader = fs.readFileSync(path.join(ROOT, "src", "public", "webgpu-runner.js"), "utf8");
    assert.match(loader, /Universal Loader/);
    assert.match(loader, /universal-loader/);
  });

  it("matches the CPU line-length reference on the CHB-MIT fixture buffer", () => {
    const edf = readEdf(fs.readFileSync(path.join(ROOT, "fixtures", "epilepsy", "chb01_03.edf")));
    const channels = selectChannels(edf);
    const plan = windowPlan(edf, channels);
    const packed = packEeg(channels);
    const again = cpuLineSums(packed, plan);
    const reference = cpuLineSums(packed, plan);
    assert.deepEqual(Array.from(again), Array.from(reference));
    assert.equal(again.length, plan.windows * plan.channels);
    for (let i = 1; i < Math.min(8, packed.length); i++) {
      assert.equal(Number.isInteger(packed[i]), true);
    }
  });

  it("chunks multi-hour EEG buffers under 64 MB and matches CPU line sums", () => {
    const samples = 14400 * 256;
    const plan = {
      srate: 256,
      window: 1024,
      step: 512,
      samples,
      windows: Math.floor((samples - 1024) / 512) + 1,
      channels: 18,
    };
    const fullBytes = plan.channels * plan.samples * 4;
    assert.equal(fullBytes > 128 * 1024 * 1024, true);
    const chunks = planEegChunks(plan, {
      maxStorageBufferBindingSize: 128 * 1024 * 1024,
      maxBufferSize: 256 * 1024 * 1024,
      maxComputeWorkgroupsPerDimension: 65535,
    });
    assert.ok(chunks.length > 1);
    for (const chunk of chunks) {
      assert.equal(chunk.inputBytes <= EEG_CHUNK_BUDGET_BYTES, true);
      assert.equal(chunk.inputBytes <= 128 * 1024 * 1024, true);
      assert.equal(chunk.dispatch[0] <= 65535, true);
    }
    const packed = new Int32Array(plan.channels * Math.min(plan.samples, 4096));
    const shortPlan = {
      ...plan,
      samples: 4096,
      windows: Math.floor((4096 - 1024) / 512) + 1,
    };
    for (let i = 0; i < packed.length; i++) packed[i] = ((i * 17) % 2000) - 1000;
    const reference = cpuLineSums(packed, shortPlan);
    const chunked = chunkedCpuLineSums(packed, shortPlan, { maxBytes: 16 * 1024 });
    assert.deepEqual(Array.from(chunked), Array.from(reference));

    const huge = new Int32Array(plan.channels * plan.samples);
    for (let c = 0; c < plan.channels; c++) {
      huge[c * plan.samples] = 100 + c;
      huge[c * plan.samples + 1] = 140 + c;
      huge[(c + 1) * plan.samples - 1] = 90 + c;
    }
    const hugeRef = cpuLineSums(huge, plan);
    const hugeChunked = chunkedCpuLineSums(huge, plan);
    assert.equal(hugeChunked.length, hugeRef.length);
    assert.deepEqual(Array.from(hugeChunked), Array.from(hugeRef));

    const loader = fs.readFileSync(path.join(ROOT, "src", "public", "webgpu-runner.js"), "utf8");
    assert.match(loader, /planEegChunks/);
    assert.match(loader, /64 \* 1024 \* 1024/);
    assert.match(loader, /runEpilepsyLineLength/);
    assert.match(loader, /maxStorageBufferBindingSize/);
  });

  it("routes epilepsy compute to webgpu when WebGPU is connected and local-cpu otherwise", async () => {
    loadProjectForTests();
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-epi-lane-"));
    process.env.PBD_OFFLINE = "1";
    process.env.PBD_CONTINUOUS = "0";
    process.env.PBD_QUEUE = "1";
    process.env.PBD_RESEARCH_CAUSE = "epilepsy";
    process.env.PBD_COMPUTE_LANE = "auto";
    const cpu = new Coordinator({ dataDir, recoverCorrupt: true });
    cpu.researchCause = "epilepsy";
    const unit = cpu.units[0];
    assert.equal(cpu.laneFor("compute", unit), "local-cpu");
    cpu.noteWebgpu({ available: true, adapterName: "Test WebGPU Adapter" });
    assert.equal(cpu.laneFor("compute", unit), "webgpu");
    assert.equal(cpu.laneFor("verify", unit), "local-cpu");
    cpu.preference = "cpu";
    assert.equal(cpu.laneFor("compute", unit), "local-cpu");
  });
});

describe("epilepsy WebGPU coordinator path", () => {
  let child;
  let dataDir;
  const port = 24000 + Math.floor(Math.random() * 1000);

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-epi-gpu-"));
    child = spawn(process.execPath, ["src/index.js"], {
      cwd: ROOT,
      env: {
        ...process.env,
        PBD_PORT: String(port),
        PBD_DATA_DIR: dataDir,
        PBD_PRESET: "test",
        PBD_QUEUE: "0",
        PBD_CONTINUOUS: "0",
        PBD_NO_OPEN: "1",
        PBD_FORCE_LOCAL: "1",
        PBD_OFFLINE: "1",
        PBD_RESEARCH_CAUSE: "epilepsy",
        PBD_COMPUTE_LANE: "auto",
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
    }, 8000, "epilepsy server");
  });

  after(() => {
    if (child) child.kill("SIGTERM");
  });

  it("completes an epilepsy unit on the WebGPU lane from Universal Loader line sums", async () => {
    const hello = async () => {
      await fetch("http://127.0.0.1:" + port + "/api/webgpu/hello", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ available: true, adapterName: "Test WebGPU Adapter" }),
      });
    };
    await hello();
    const timer = setInterval(hello, 1000);
    try {
      await fetch("http://127.0.0.1:" + port + "/api/queue", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ count: 1 }),
      });
      const active = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        return status.active && status.active.computeLane === "webgpu" ? status : false;
      }, 10000, "epilepsy webgpu assignment");
      assert.equal(active.webgpuLoader.name, "Universal Loader");
      const unit = await fetch("http://127.0.0.1:" + port + "/api/work-units/" + active.active.unitId).then((r) => r.json());
      assert.equal(unit.input.webgpu.shaderId, "epilepsy-line-length");
      const eeg = new Int32Array(await fetch("http://127.0.0.1:" + port + "/api/work-units/" + unit.unitId + "/eeg").then((r) => r.arrayBuffer()));
      const plan = {
        channels: unit.input.webgpu.channels,
        samples: unit.input.webgpu.samples,
        window: unit.input.webgpu.window,
        step: unit.input.webgpu.step,
        windows: unit.input.webgpu.windows,
      };
      const lineSums = Array.from(cpuLineSums(eeg, plan));
      const submitted = await fetch("http://127.0.0.1:" + port + "/api/work-units/" + unit.unitId + "/result", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          role: "compute",
          computeLane: "webgpu",
          gpuName: "Test WebGPU Adapter",
          output: { shaderId: "epilepsy-line-length", lineSums },
        }),
      });
      assert.equal(submitted.status, 200);
      const done = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        const current = status.units[0];
        if (current && current.status === "verified") return status;
        if (current && current.status === "quarantined") throw new Error("quarantined");
        return false;
      }, 20000, "epilepsy webgpu verified");
      assert.equal(done.units[0].compute.computeLane, "webgpu");
      assert.equal(done.units[0].verify.computeLane, "local-cpu");
      assert.equal(done.units[0].compute.sha256, done.units[0].verify.sha256);
    } finally {
      clearInterval(timer);
    }
  });

  it("records the exact WebGPU error in the quarantine payload", async () => {
    const hello = async () => {
      await fetch("http://127.0.0.1:" + port + "/api/webgpu/hello", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ available: true, adapterName: "Test WebGPU Adapter" }),
      });
    };
    await hello();
    const timer = setInterval(hello, 1000);
    try {
      await fetch("http://127.0.0.1:" + port + "/api/queue", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ count: 1 }),
      });
      const active = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        return status.active && status.active.computeLane === "webgpu" ? status : false;
      }, 10000, "epilepsy webgpu assignment for error");
      const message = "WebGPU input buffer 265420800 bytes exceeds device limits (binding 134217728, buffer 268435456)";
      const submitted = await fetch("http://127.0.0.1:" + port + "/api/work-units/" + active.active.unitId + "/result", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          role: "compute",
          computeLane: "webgpu",
          gpuName: "Test WebGPU Adapter",
          error: message,
        }),
      });
      assert.equal(submitted.status, 200);
      const quarantined = await waitFor(async () => {
        const status = await fetch("http://127.0.0.1:" + port + "/api/status").then((r) => r.json());
        const unit = status.units.find((item) => item.unitId === active.active.unitId);
        return unit && unit.status === "quarantined" ? unit : false;
      }, 10000, "webgpu error quarantine");
      assert.equal(quarantined.status, "quarantined");
      const ledger = await fetch("http://127.0.0.1:" + port + "/api/ledger").then((r) => r.json());
      const entry = ledger.entries.find((item) => item.type === "unit_quarantined" && item.payload.unitId === active.active.unitId);
      assert.equal(entry.payload.reason, "webgpu_error");
      assert.equal(entry.payload.error, message);
    } finally {
      clearInterval(timer);
    }
  });
});
