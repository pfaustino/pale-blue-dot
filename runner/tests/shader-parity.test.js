"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const kernels = require("../../boinc-server/lib/cause-kernels");
const { readMatV5, prepareWebgpuJob, finishWebgpuJob, run } = require("../../boinc-server/workloads/alzheimers");
const { hashResult } = require("../src/canonical");
const { loadProjectForTests } = require("./load-project");

loadProjectForTests();
process.env.PBD_OFFLINE = "1";

function big(value) {
  return (BigInt(value.hi) << 32n) + BigInt(value.lo);
}

describe("WGSL integer parity edge cases", () => {
  it("matches BigInt for signed 64-bit multiply and toward-zero division", () => {
    const values = [0, 1, -1, 7, -7, 1000, -1000, 2147483647, -2147483647];
    for (const a of values) {
      for (const b of values) {
        const product = kernels.i64MulI32(kernels.fromI32(a), b);
        assert.equal(big(product), BigInt(a) * BigInt(b));
        if (b !== 0) assert.equal(kernels.i64DivI32(kernels.fromI32(a), b), Number(BigInt(a) / BigInt(b)));
      }
    }
    const wide = kernels.i64MulI32(kernels.fromI32(2000000000), 20);
    assert.equal(kernels.i64DivI32(wide, 10000), Number((2000000000n * 20n) / 10000n));
    assert.equal(kernels.mulDiv(-500000, 1000, 3000), Math.trunc((-500000 * 1000) / 3000));
  });

  it("scores a docking buffer whose pair energies exceed i32", () => {
    const nPocket = 64;
    const nLig = 8;
    const input = new Int32Array((nPocket + nLig) * 4);
    for (let i = 0; i < nPocket + nLig; i++) {
      input[i * 4] = (i % 17) * 700 - 4000;
      input[i * 4 + 1] = (i % 13) * 500 - 2000;
      input[i * 4 + 2] = (i % 11) * 600;
      input[i * 4 + 3] = i % 2 ? 7 : 8;
    }
    const tableOffset = (nPocket + nLig) * 4;
    const packed = new Int32Array(tableOffset + 2);
    packed.set(input);
    packed[tableOffset] = nPocket * 4;
    packed[tableOffset + 1] = nLig;
    const params = new Uint32Array([nPocket, 1, 27, tableOffset, 0, 0, 0, 0]);
    const scores = kernels.lungKernel(packed, params);
    assert.equal(scores.length, 27);
    for (const score of scores) assert.equal(score, score | 0);
    const again = kernels.lungKernel(packed, params);
    assert.deepEqual(Array.from(scores), Array.from(again));
  });

  it("scores a long gait series with microsecond deviations that overflow i32 squares", () => {
    const n = 400;
    const input = new Int32Array(n);
    for (let i = 0; i < n; i++) input[i] = 1200000 + ((i * 37) % 400000) - 200000;
    const out = kernels.parkinsonsKernel(input, new Uint32Array([n, 0, 0, 0, 0, 0, 0, 0]));
    assert.equal(out[0], n);
    assert.ok(out[1] > 0);
    assert.ok(out[2] > 0);
    const again = kernels.parkinsonsKernel(input, new Uint32Array([n, 0, 0, 0, 0, 0, 0, 0]));
    assert.deepEqual(Array.from(out), Array.from(again));
  });

  it("accumulates a multi-decade buoy series without i32 trend overflow", () => {
    const n = 12000;
    const input = new Int32Array(n * 2);
    for (let i = 0; i < n; i++) {
      input[i * 2] = 1987 + Math.floor(i / 330);
      input[i * 2 + 1] = 14000 + ((i * 17) % 5000) - 1500 + Math.floor(i / 80);
    }
    const out = kernels.climateKernel(input, new Uint32Array([n, 0, 0, 0, 0, 0, 0, 0]));
    let sumX = 0n;
    let sumY = 0n;
    for (let i = 0; i < n; i++) {
      sumX += BigInt(input[i * 2]);
      sumY += BigInt(input[i * 2 + 1]);
    }
    const xbar = Number(sumX / BigInt(n));
    const ybar = Number(sumY / BigInt(n));
    let num = 0n;
    let den = 0n;
    let hot = 0;
    for (let i = 0; i < n; i++) {
      const dx = BigInt(input[i * 2] - xbar);
      num += dx * BigInt(input[i * 2 + 1] - ybar);
      den += dx * dx;
      if (input[i * 2 + 1] > ybar + 500) hot++;
    }
    assert.equal(out[0], n);
    assert.equal(out[1], ybar);
    assert.equal(out[2], Number((num * 10000n) / den));
    assert.equal(out[3], hot);
  });

  it("reads the offline Alzheimer fixture and matches the CPU verifier hash", async () => {
    const unit = {
      unitId: "wu-ad",
      researchCause: "alzheimers",
      seed: 1,
      slice: { subject: "sub-001", progress: "Slice 1" },
    };
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-ad-"));
    const cpu = await run(unit, { dataDir, offline: true, progress() {} });
    const job = await prepareWebgpuJob(unit, dataDir, true);
    assert.equal(job.shaderId, "alzheimers-spectral");
    assert.ok(job.inputBuffer.length > 0);
    assert.ok(job.workgroupCount <= 65535);
    assert.ok(job.inputBuffer.byteLength < 64 * 1024 * 1024);
    let maxAbs = 0;
    for (const sample of job.inputBuffer) maxAbs = Math.max(maxAbs, Math.abs(sample));
    assert.ok(maxAbs <= 2);
    const finished = finishWebgpuJob(job.prepared, kernels.alzheimersKernel(job.inputBuffer, job.params));
    assert.equal(finished.sha256, cpu.sha256);
    assert.equal(hashResult(finished), cpu.sha256);
    const fixture = readMatV5(fs.readFileSync(path.join(__dirname, "..", "fixtures", "alzheimers", "sub-mini_task-eyesclosed_eeg.set")));
    assert.equal(fixture.nbchan[0], 2);
    assert.equal(fixture.pnts[0], 2048);
  });

  it("scores a sub-001-sized EEG prefix with real-scale amplitudes", () => {
    const channels = 19;
    const samples = 30000;
    const raw = new Int32Array(channels * samples);
    for (let i = 0; i < raw.length; i++) raw[i] = Math.round(Math.sin(i / 17) * 160000);
    let maxAbs = 1;
    for (const sample of raw) maxAbs = Math.max(maxAbs, Math.abs(sample));
    let scale = 1;
    while (Math.trunc(maxAbs / scale) > 2) scale *= 2;
    const input = new Int32Array(raw.length);
    for (let i = 0; i < raw.length; i++) input[i] = Math.trunc(raw[i] / scale);
    const params = new Uint32Array([channels, samples, 500, 0, 0, 0, 0, 0]);
    const out = kernels.alzheimersKernel(input, params);
    assert.equal(out.length, channels * 5);
    for (let c = 0; c < channels; c++) {
      assert.ok(out[c * 5 + 4] >= 7 && out[c * 5 + 4] <= 13);
    }
  });
});
