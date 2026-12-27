"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { createPipelineCache, createResidentCache } = require("../src/public/webgpu-resident");
const { sweepConfigs } = require("../../boinc-server/lib/remote-catalog");
const epilepsy = require("../../boinc-server/workloads/epilepsy");
const lung = require("../../boinc-server/workloads/lung-cancer");
const kernels = require("../../boinc-server/lib/cause-kernels");
const { cpuLineSums, windowPlan, selectChannels, packEeg } = require("../../boinc-server/lib/line-length");
const { loadProjectForTests } = require("./load-project");
const { hashResult } = require("../src/canonical");

loadProjectForTests();
process.env.PBD_OFFLINE = "1";

describe("persistent WebGPU cache and batched docking", () => {
  it("caches pipelines by shader hash and evicts resident buffers without leaking", () => {
    const pipelines = createPipelineCache();
    const first = { id: "pipe-a" };
    pipelines.set("epilepsy-line-length", "hash-a", first);
    assert.equal(pipelines.get("epilepsy-line-length", "hash-a"), first);
    assert.equal(pipelines.get("epilepsy-line-length", "hash-b"), null);
    pipelines.set("lung-cancer-docking", "hash-c", { id: "pipe-b" });
    assert.equal(pipelines.size(), 2);
    pipelines.clear();
    assert.equal(pipelines.size(), 0);

    const destroyed = [];
    const cache = createResidentCache({
      maxBytes: 100,
      destroy(entry, key) {
        destroyed.push(key);
      },
    });
    cache.remember("eeg-a", { buffer: { id: 1 }, bytes: 40 });
    cache.remember("eeg-b", { buffer: { id: 2 }, bytes: 40 });
    assert.equal(cache.get("eeg-a").buffer.id, 1);
    cache.remember("eeg-c", { buffer: { id: 3 }, bytes: 40 });
    assert.equal(cache.get("eeg-b"), null);
    assert.deepEqual(destroyed, ["eeg-b"]);
    assert.equal(cache.stats().entries, 2);
    cache.clear();
    assert.equal(cache.stats().entries, 0);
    assert.equal(destroyed.includes("eeg-a"), true);
    assert.equal(destroyed.includes("eeg-c"), true);

    const runner = fs.readFileSync(path.join(__dirname, "..", "src", "public", "webgpu-runner.js"), "utf8");
    assert.match(runner, /createPipelineCache/);
    assert.match(runner, /createResidentCache/);
    assert.match(runner, /device\.lost/);
    assert.match(runner, /residentKey/);
    assert.doesNotMatch(runner, /if \(transientInput\) inputBuffer\.destroy\(\);\s*inputBuffer\.destroy/);
  });

  it("scores the Epilepsy 32-config sweep from one packed EEG buffer with CPU parity", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-sweep-"));
    const unit = {
      unitId: "wu-sweep",
      researchCause: "epilepsy",
      seed: 1,
      slice: { file: "chb01/chb01_03.edf", caseId: "chb01", datasetId: "chbmit", progress: "sweep" },
    };
    const prepared = await epilepsy.prepareLineLengthJob(unit, dataDir, true);
    const packed = packEeg(selectChannels(prepared.parsed));
    const configs = sweepConfigs();
    assert.equal(configs.length, 32);
    const hashes = [];
    for (const sweepConfig of configs) {
      const plan = windowPlan(prepared.parsed, selectChannels(prepared.parsed), sweepConfig);
      const sums = cpuLineSums(packed, plan);
      const finished = epilepsy.finishLineLengthJob({ ...prepared, slice: { ...prepared.slice, sweepConfig } }, sums);
      hashes.push(finished.sha256);
      assert.equal(hashResult(finished), finished.sha256);
      const again = epilepsy.finishLineLengthJob({ ...prepared, slice: { ...prepared.slice, sweepConfig } }, cpuLineSums(packed, plan));
      assert.equal(again.sha256, finished.sha256);
    }
    assert.equal(hashes.length, 32);
    const job = await epilepsy.prepareWebgpuJob(unit, dataDir, true);
    assert.equal(job.residentKey.length, 64);
    assert.equal(job.chunkPlan, null);
    assert.equal(job.inputBuffer.length, packed.length);
  });

  it("matches CPU docking hashes for one ligand and for 16- and 64-ligand batches", async () => {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-lung-"));
    for (const count of [1, 16, 64]) {
      const unit = {
        unitId: "wu-lung-" + count,
        researchCause: "lung-cancer",
        seed: 1,
        slice: { ligandStart: 0, ligandCount: count, ligandIndex: 0, progress: "batch " + count },
      };
      const cpu = await lung.run(unit, { dataDir, offline: true, progress() {} });
      const job = await lung.prepareWebgpuJob(unit, dataDir, true);
      assert.equal(job.params[1], Math.min(count, job.prepared.ligands.length));
      assert.equal(job.outputLength, job.params[1] * 27);
      assert.ok(job.inputBuffer.byteLength < 128 * 1024 * 1024);
      assert.ok(job.workgroupCount >= 1);
      const scores = kernels.lungKernel(job.inputBuffer, job.params);
      const finished = lung.finishWebgpuJob(job.prepared, scores);
      assert.equal(finished.ligands.length, job.params[1]);
      assert.equal(finished.sha256, cpu.sha256);
    }
  });

  it("uploads each consecutive Lung Cancer batch instead of reusing the previous ligand buffer", async () => {
    const { createResidentCache } = require("../src/public/webgpu-resident");
    const { sliceAt } = require("../src/catalog");
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-lung-batch-"));
    const firstUnit = { unitId: "wu-lung-a", researchCause: "lung-cancer", seed: 1, slice: sliceAt("lung-cancer", 0) };
    const secondUnit = { unitId: "wu-lung-b", researchCause: "lung-cancer", seed: 2, slice: sliceAt("lung-cancer", 1) };
    const firstJob = await lung.prepareWebgpuJob(firstUnit, dataDir, true);
    const secondJob = await lung.prepareWebgpuJob(secondUnit, dataDir, true);
    const hashBuffer = (buffer) => require("crypto").createHash("sha256").update(Buffer.from(buffer.buffer, buffer.byteOffset, buffer.byteLength)).digest("hex");
    assert.equal(firstJob.residentKey, hashBuffer(firstJob.inputBuffer));
    assert.equal(secondJob.residentKey, hashBuffer(secondJob.inputBuffer));
    assert.notEqual(firstJob.residentKey, "lung-pocket-" + firstJob.prepared.pdb.sha256);
    assert.notEqual(secondJob.residentKey, "lung-pocket-" + secondJob.prepared.pdb.sha256);

    const firstBytes = Buffer.from(firstJob.inputBuffer.buffer, firstJob.inputBuffer.byteOffset, firstJob.inputBuffer.byteLength);
    const secondBuffer = Int32Array.from(secondJob.inputBuffer);
    const ligandOffset = secondBuffer[secondJob.params[3]];
    secondBuffer[ligandOffset] += 2500;
    const secondBytes = Buffer.from(secondBuffer.buffer, secondBuffer.byteOffset, secondBuffer.byteLength);
    const secondKey = require("crypto").createHash("sha256").update(secondBytes).digest("hex");
    assert.notEqual(secondKey, firstJob.residentKey);

    const uploads = [];
    const cache = createResidentCache({ maxBytes: 8 * 1024 * 1024 });
    function residentBuffer(key, bytes) {
      const hit = cache.get(key);
      if (hit) return hit.buffer;
      uploads.push(key);
      cache.remember(key, { buffer: Buffer.from(bytes), bytes: bytes.length });
      return bytes;
    }
    residentBuffer(firstJob.residentKey, firstBytes);
    const secondGpu = residentBuffer(secondKey, secondBytes);
    assert.deepEqual(uploads, [firstJob.residentKey, secondKey]);
    assert.equal(Buffer.from(secondGpu).equals(secondBytes), true);

    const freshScores = kernels.lungKernel(secondBuffer, secondJob.params);
    const staleScores = kernels.lungKernel(firstJob.inputBuffer, secondJob.params);
    assert.notDeepEqual(Array.from(freshScores), Array.from(staleScores));
    const secondCpu = await lung.run(secondUnit, { dataDir, offline: true, progress() {} });
    const catalogScores = kernels.lungKernel(secondJob.inputBuffer, secondJob.params);
    assert.equal(lung.finishWebgpuJob(secondJob.prepared, catalogScores).sha256, secondCpu.sha256);
  });

  it("keeps the Windows installer free of workloads and WGSL shaders", () => {
    const build = fs.readFileSync(path.join(__dirname, "..", "installer", "windows", "build-windows-installer.ps1"), "utf8");
    assert.match(build, /pale-blue-dot-rs\.exe/);
    assert.match(build, /Installer stage contains research workload, dataset, or shader files/);
    assert.match(build, /Join-Path \$Stage "runtime"/);
    assert.match(build, /Join-Path \$Stage "fixtures"/);
    assert.match(build, /\.wgsl/);
    assert.doesNotMatch(build, /node\.exe|nodejs|Node\.js/);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "workloads")), false);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "public", "lung-cancer-docking.wgsl")), false);
  });
});
