"use strict";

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

function sha256Hex(buf) {
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function lcg(seed) {
  let s = seed >>> 0;
  return function next() {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s;
  };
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
  for (const spot of hotspots || []) {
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
  const fieldHash = sha256Hex(Buffer.from(grid.buffer, grid.byteOffset, grid.byteLength));
  return {
    meanMilli: Math.trunc(sum / interior),
    minMilli: min,
    maxMilli: max,
    energy,
    fieldSha256: fieldHash,
  };
}

function outputFromFields(input, fields) {
  const results = [];
  for (let s = 0; s < input.sweep.length; s++) {
    const params = input.sweep[s];
    const stats = summarize(fields[s], input.gridSize);
    results.push({
      sweepIndex: s,
      diffusivityMilli: params.diffusivityMilli | 0,
      label: params.label || "alpha-" + (params.diffusivityMilli | 0),
      ...stats,
    });
  }
  const output = {
    schema: "pbd.heat-diffusion.v1",
    unitId: input.unitId,
    experimentId: input.experimentId,
    deterministic: true,
    gridSize: input.gridSize,
    iterations: input.iterations,
    seed: input.seed,
    sweepCount: input.sweep.length,
    results,
  };
  output.sha256 = sha256Hex(canonicalStringify(output));
  return output;
}

module.exports = {
  canonicalStringify,
  sha256Hex,
  makeGrid,
  summarize,
  outputFromFields,
};
