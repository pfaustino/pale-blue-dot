"use strict";

const EXPERIMENT = {
  id: "heat-diffusion-sweep",
  name: "2D Heat Diffusion Parameter Sweep",
  field: "computational physics",
  description:
    "Integer finite-difference heat equation on a metal plate. Each unit sweeps thermal diffusivity and returns a deterministic temperature-field hash.",
  deterministic: true,
};

const SWEEP = [
  { diffusivityMilli: 70, label: "alpha-0.070" },
  { diffusivityMilli: 110, label: "alpha-0.110" },
  { diffusivityMilli: 150, label: "alpha-0.150" },
  { diffusivityMilli: 190, label: "alpha-0.190" },
  { diffusivityMilli: 230, label: "alpha-0.230" },
];

const HOTSPOTS = [
  { x: 28, y: 36, r: 5, temp: 92000 },
  { x: 70, y: 58, r: 4, temp: 76000 },
];

/**
 * Iteration counts chosen so a typical laptop spends about the named wall time
 * on the demo preset. Tests override with PBD_PRESET=test.
 */
const PRESETS = {
  test: { gridSize: 72, iterations: 2200, timeoutMs: 30000 },
  pause: { gridSize: 88, iterations: 9000, timeoutMs: 90000 },
  demo: { gridSize: 112, iterations: 38000, timeoutMs: 180000 },
  medium: { gridSize: 128, iterations: 90000, timeoutMs: 900000 },
  long: { gridSize: 144, iterations: 280000, timeoutMs: 3600000 },
};

function presetName() {
  const name = (process.env.PBD_PRESET || "demo").toLowerCase();
  return PRESETS[name] ? name : "demo";
}

function makeUnit(index, preset) {
  const unitId = "wu-" + String(index).padStart(4, "0");
  return {
    unitId,
    experimentId: EXPERIMENT.id,
    experimentName: EXPERIMENT.name,
    status: "queued",
    seed: 1000 + index * 17,
    gridSize: preset.gridSize,
    iterations: preset.iterations,
    timeoutMs: preset.timeoutMs,
    sweep: SWEEP,
    hotspots: HOTSPOTS.map((h) => ({
      ...h,
      x: Math.min(preset.gridSize - 3, h.x),
      y: Math.min(preset.gridSize - 3, h.y),
    })),
    compute: null,
    verify: null,
    sha256: null,
  };
}

function inputFor(unit) {
  return {
    unitId: unit.unitId,
    experimentId: unit.experimentId,
    gridSize: unit.gridSize,
    iterations: unit.iterations,
    seed: unit.seed,
    sweep: unit.sweep,
    hotspots: unit.hotspots,
  };
}

function defaultQueue(count) {
  const preset = PRESETS[presetName()];
  const units = [];
  for (let i = 1; i <= count; i++) units.push(makeUnit(i, preset));
  return units;
}

function nextUnitIndex(units) {
  let max = 0;
  for (const unit of units || []) {
    const match = String(unit.unitId || "").match(/(\d+)$/);
    if (match) max = Math.max(max, Number(match[1]));
  }
  return max + 1;
}

function makeFreshUnits(units, count) {
  const preset = PRESETS[presetName()];
  const start = nextUnitIndex(units);
  const fresh = [];
  for (let i = 0; i < count; i++) fresh.push(makeUnit(start + i, preset));
  return fresh;
}

module.exports = {
  EXPERIMENT,
  PRESETS,
  presetName,
  makeUnit,
  inputFor,
  defaultQueue,
  nextUnitIndex,
  makeFreshUnits,
};
