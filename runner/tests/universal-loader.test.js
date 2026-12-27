"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { pack } = require("../../boinc-server/pack");
const { extractWorkloadBundle } = require("../src/boinc");
const { runCause } = require("../../boinc-server/workloads");
const { sliceAt } = require("../src/catalog");
const { loadProjectForTests } = require("./load-project");
const { hashResult } = require("../src/canonical");

loadProjectForTests();
process.env.PBD_OFFLINE = "1";

const CAUSES = [
  ["lung-cancer", "lung-cancer-docking", "lungKernel"],
  ["parkinsons", "parkinsons-gait", "parkinsonsKernel"],
  ["alzheimers", "alzheimers-spectral", "alzheimersKernel"],
  ["epilepsy", "epilepsy-line-length", null],
  ["climate-oceans", "climate-oceans", "climateKernel"],
  ["antimicrobial-resistance", "amr-kmer", "amrKernel"],
  ["clean-energy", "clean-energy-battery", "cleanEnergyKernel"],
];

function ctx() {
  return {
    dataDir: fs.mkdtempSync(path.join(os.tmpdir(), "pbd-ul-")),
    offline: true,
    progress() {},
    paused() { return false; },
    async waitWhilePaused() {},
  };
}

describe("generic Universal Loader shaders", () => {
  it("registers all 7 cause shaders in the BOINC manifest with matching digests", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-ul-pack-"));
    const packed = pack(dir);
    const projectDir = path.join(dir, "project");
    fs.mkdirSync(projectDir);
    extractWorkloadBundle(packed.bundlePath, projectDir);
    const project = JSON.parse(fs.readFileSync(path.join(projectDir, "project.json"), "utf8"));
    for (const [cause, shaderId] of CAUSES) {
      const declared = packed.manifest.causes.find((item) => item.id === cause);
      assert.equal(declared.shaderId, shaderId);
      const shader = packed.manifest.shaders.find((item) => item.id === shaderId);
      assert.ok(shader, shaderId);
      const bytes = fs.readFileSync(path.join(projectDir, "shaders", shaderId + ".wgsl"));
      assert.equal(require("crypto").createHash("sha256").update(bytes).digest("hex"), shader.sha256);
      assert.equal(project.causes.find((item) => item.id === cause).shaderId, shaderId);
      const source = bytes.toString("utf8");
      assert.match(source, /@binding\(0\)/);
      assert.match(source, /@binding\(1\)/);
      assert.match(source, /@binding\(2\)/);
    }
    const coordinator = fs.readFileSync(path.join(__dirname, "..", "src", "coordinator.js"), "utf8");
    const runner = fs.readFileSync(path.join(__dirname, "..", "src", "public", "webgpu-runner.js"), "utf8");
    assert.doesNotMatch(coordinator, /cause === "epilepsy"/);
    assert.doesNotMatch(runner, /shaderId === "epilepsy-line-length"/);
    assert.match(runner, /\/api\/webgpu-input\//);
  });

  for (const [cause, shaderId, kernelName] of CAUSES) {
    it(cause + " prepare/finish WebGPU path matches the CPU verifier SHA-256", async () => {
      const unit = { unitId: "wu-gpu", unitIndex: 1, researchCause: cause, seed: 12345, slice: sliceAt(cause, 0) };
      const cpu = await runCause(unit, ctx());
      const workload = require("../../boinc-server/workloads/" + cause + ".js");
      assert.equal(typeof workload.prepareWebgpuJob, "function");
      assert.equal(typeof workload.finishWebgpuJob, "function");
      const job = await workload.prepareWebgpuJob(unit, ctx().dataDir, true);
      assert.equal(job.shaderId, shaderId);
      let output;
      if (cause === "epilepsy") {
        output = job.prepared.job.lineSums;
      } else {
        const kernels = require("../../boinc-server/lib/cause-kernels");
        output = kernels[kernelName](job.inputBuffer, job.params);
      }
      const finished = workload.finishWebgpuJob(job.prepared, output);
      assert.equal(finished.sha256, cpu.sha256);
      assert.equal(hashResult(finished), cpu.sha256);
    });
  }
});
