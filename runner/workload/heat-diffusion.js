#!/usr/bin/env node
/**
 * Deterministic 2D heat-diffusion parameter sweep.
 *
 * Integer (fixed-point) explicit finite differences so two independent runs
 * produce bit-identical output and the same SHA-256 hash.
 *
 * Usage: node heat-diffusion.js <input.json> <output.json>
 */
"use strict";

const fs = require("fs");
const path = require("path");
const crypto = require("crypto");

function canonicalStringify(value) {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return "[" + value.map(canonicalStringify).join(",") + "]";
  }
  const keys = Object.keys(value).sort();
  return (
    "{" +
    keys.map((k) => JSON.stringify(k) + ":" + canonicalStringify(value[k])).join(",") +
    "}"
  );
}

function sha256Hex(text) {
  return crypto.createHash("sha256").update(text, "utf8").digest("hex");
}

function lcg(seed) {
  let s = seed >>> 0;
  return function next() {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s;
  };
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function writeJsonAtomic(file, obj) {
  const tmp = file + ".tmp";
  fs.writeFileSync(tmp, JSON.stringify(obj));
  fs.renameSync(tmp, file);
}

function sleepMs(ms) {
  const ia = new Int32Array(new SharedArrayBuffer(4));
  Atomics.wait(ia, 0, 0, ms);
}

function readControl(controlPath) {
  try {
    return readJson(controlPath);
  } catch {
    return { paused: false, stop: false };
  }
}

function waitIfPaused(controlPath, progressPath, progress) {
  if (!controlPath) return;
  for (;;) {
    const control = readControl(controlPath);
    if (control.stop) {
      const err = new Error("stopped");
      err.code = "STOPPED";
      throw err;
    }
    if (!control.paused) return;
    progress.paused = true;
    progress.updatedAt = new Date().toISOString();
    try {
      writeJsonAtomic(progressPath, progress);
    } catch {
      /* scratch may be briefly unavailable */
    }
    sleepMs(25);
  }
}

function makeGrid(n, seed, hotspots) {
  const grid = new Int32Array(n * n);
  const rnd = lcg(seed);
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      const edge = i === 0 || j === 0 || i === n - 1 || j === n - 1;
      grid[i * n + j] = edge ? 0 : 8000 + (rnd() % 400);
    }
  }
  for (const spot of hotspots) {
    const r = Math.max(1, spot.r | 0);
    const cx = spot.x | 0;
    const cy = spot.y | 0;
    for (let i = 1; i < n - 1; i++) {
      for (let j = 1; j < n - 1; j++) {
        const dx = i - cx;
        const dy = j - cy;
        if (dx * dx + dy * dy <= r * r) {
          grid[i * n + j] = spot.temp | 0;
        }
      }
    }
  }
  return grid;
}

function step(src, dst, n, diffusivityMilli) {
  // u' = u + alpha * laplacian(u); alpha = diffusivityMilli / 1000, stored as milli-units.
  // Interior only; Dirichlet boundary stays 0.
  for (let i = 1; i < n - 1; i++) {
    const row = i * n;
    for (let j = 1; j < n - 1; j++) {
      const idx = row + j;
      const c = src[idx];
      const lap = src[idx - n] + src[idx + n] + src[idx - 1] + src[idx + 1] - 4 * c;
      dst[idx] = c + Math.trunc((diffusivityMilli * lap) / 1000);
    }
  }
  for (let i = 0; i < n; i++) {
    dst[i] = 0;
    dst[(n - 1) * n + i] = 0;
    dst[i * n] = 0;
    dst[i * n + n - 1] = 0;
  }
}

function summarize(grid, n) {
  let sum = 0;
  let max = 0;
  let min = grid[n + 1];
  let energy = 0;
  const interior = (n - 2) * (n - 2);
  for (let i = 1; i < n - 1; i++) {
    for (let j = 1; j < n - 1; j++) {
      const v = grid[i * n + j];
      sum += v;
      energy += v * v;
      if (v > max) max = v;
      if (v < min) min = v;
    }
  }
  const fieldHash = crypto
    .createHash("sha256")
    .update(Buffer.from(grid.buffer, grid.byteOffset, grid.byteLength))
    .digest("hex");
  return {
    meanMilli: Math.trunc(sum / interior),
    minMilli: min,
    maxMilli: max,
    energy,
    fieldSha256: fieldHash,
  };
}

function runSweep(input, hooks) {
  const n = input.gridSize | 0;
  const iterations = input.iterations | 0;
  const sweep = input.sweep;
  if (n < 8 || n > 256) throw new Error("gridSize must be 8..256");
  if (iterations < 1) throw new Error("iterations must be >= 1");
  if (!Array.isArray(sweep) || sweep.length < 1) throw new Error("sweep required");

  const totalSteps = iterations * sweep.length;
  let completed = 0;
  const results = [];

  for (let s = 0; s < sweep.length; s++) {
    const params = sweep[s];
    let a = makeGrid(n, (input.seed + s * 9973) >>> 0, input.hotspots || []);
    let b = new Int32Array(a);
    const diffusivityMilli = params.diffusivityMilli | 0;
    for (let t = 0; t < iterations; t++) {
      if (hooks && hooks.beforeStep) hooks.beforeStep(completed, totalSteps);
      step(a, b, n, diffusivityMilli);
      const tmp = a;
      a = b;
      b = tmp;
      completed += 1;
      if (hooks && hooks.afterStep) hooks.afterStep(completed, totalSteps, s, t);
    }
    const stats = summarize(a, n);
    results.push({
      sweepIndex: s,
      diffusivityMilli,
      label: params.label || "alpha-" + diffusivityMilli,
      ...stats,
    });
  }

  const output = {
    schema: "pbd.heat-diffusion.v1",
    unitId: input.unitId,
    experimentId: input.experimentId,
    deterministic: true,
    gridSize: n,
    iterations,
    seed: input.seed,
    sweepCount: sweep.length,
    results,
  };
  const canonical = canonicalStringify(output);
  output.sha256 = sha256Hex(canonical);
  return output;
}

function main() {
  const inputPath = process.argv[2];
  const outputPath = process.argv[3];
  if (!inputPath || !outputPath) {
    console.error("usage: node heat-diffusion.js <input.json> <output.json>");
    process.exit(2);
  }
  const scratch = path.dirname(outputPath);
  const progressPath = path.join(scratch, "progress.json");
  const controlPath = path.join(scratch, "control.json");
  const input = readJson(inputPath);
  const started = Date.now();

  const progress = {
    unitId: input.unitId,
    phase: "running",
    completedSteps: 0,
    totalSteps: (input.iterations | 0) * input.sweep.length,
    percent: 0,
    paused: false,
    pid: process.pid,
    startedAt: new Date(started).toISOString(),
    updatedAt: new Date(started).toISOString(),
  };
  writeJsonAtomic(progressPath, progress);
  console.log(
    JSON.stringify({
      event: "start",
      unitId: input.unitId,
      gridSize: input.gridSize,
      iterations: input.iterations,
      sweepCount: input.sweep.length,
      pid: process.pid,
    })
  );

  let lastLog = 0;
  const output = runSweep(input, {
    beforeStep() {
      waitIfPaused(controlPath, progressPath, progress);
      progress.paused = false;
    },
    afterStep(completed, totalSteps) {
      progress.completedSteps = completed;
      progress.totalSteps = totalSteps;
      progress.percent = Math.floor((completed * 1000) / totalSteps) / 10;
      progress.updatedAt = new Date().toISOString();
      const now = Date.now();
      if (now - lastLog >= 200 || completed === totalSteps) {
        lastLog = now;
        writeJsonAtomic(progressPath, progress);
        console.log(
          JSON.stringify({
            event: "progress",
            completedSteps: completed,
            totalSteps,
            percent: progress.percent,
            elapsedMs: now - started,
          })
        );
      }
    },
  });

  writeJsonAtomic(outputPath, output);
  progress.phase = "done";
  progress.percent = 100;
  progress.paused = false;
  progress.updatedAt = new Date().toISOString();
  writeJsonAtomic(progressPath, progress);
  console.log(
    JSON.stringify({
      event: "done",
      sha256: output.sha256,
      elapsedMs: Date.now() - started,
    })
  );
}

if (require.main === module) {
  try {
    main();
  } catch (err) {
    if (err && err.code === "STOPPED") {
      console.error(JSON.stringify({ event: "stopped" }));
      process.exit(3);
    }
    console.error(err && err.stack ? err.stack : String(err));
    process.exit(1);
  }
}

module.exports = { runSweep, canonicalStringify, sha256Hex };
