"use strict";

const EXPERIMENT = {
  id: "heat-diffusion-sweep",
  name: "2D Heat Diffusion Parameter Sweep",
  workload: "2D Heat Diffusion Parameter Sweep (Phase 1 Pilot)",
  field: "computational physics",
  description:
    "Integer finite-difference heat equation on a metal plate. Each unit sweeps thermal diffusivity and returns a deterministic temperature-field hash.",
  deterministic: true,
};

const project = require("./project");

function researchCauses() {
  return project.causes();
}

function defaultCauseId() {
  return project.defaultCauseId();
}

function causeById(id) {
  const normalized = normalizeCause(id);
  return project.causeById(normalized) || {
    id: normalized || "research",
    cause: "Research",
    studyTitle: "Research",
    dataset: "",
    license: "",
    lab: "Phase 1 Pilot",
    seedOffset: 0,
  };
}

function normalizeCause(id) {
  const raw = String(id || "")
    .trim()
    .toLowerCase()
    .replace(/[_]+/g, "-");
  const aliases = project.aliases();
  if (aliases[raw]) return aliases[raw];
  const compact = raw.replace(/['’]/g, "");
  if (aliases[compact]) return aliases[compact];
  const found = researchCauses().find((c) => c.id === raw);
  return found ? found.id : defaultCauseId();
}

function causeFields(causeId) {
  const cause = causeById(causeId);
  return {
    researchCause: cause.id,
    researchLabel: cause.cause,
    studyTitle: cause.studyTitle,
    lab: cause.lab,
  };
}

function decorateUnit(unit) {
  const fields = causeFields(normalizeCause(unit.researchCause || defaultCauseId()));
  return { ...unit, ...fields };
}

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

function makeUnit(index, preset, causeId) {
  const unitId = "wu-" + String(index).padStart(4, "0");
  const cause = causeById(causeId || defaultCauseId());
  return {
    unitId,
    experimentId: cause.id,
    experimentName: cause.studyTitle,
    unitIndex: index,
    workload: cause.studyTitle,
    dataset: cause.dataset,
    license: cause.license,
    ...causeFields(cause.id),
    status: "queued",
    seed: 1000 + index * 17 + cause.seedOffset,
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
    unitIndex: unit.unitIndex || 1,
    experimentId: unit.experimentId,
    researchCause: unit.researchCause,
    seed: unit.seed,
    slice: unit.slice || null,
    gridSize: unit.gridSize,
    iterations: unit.iterations,
    shaderId: (project.currentProject() && project.currentProject().defaultShader) || null,
  };
}

function defaultQueue(count, causeId) {
  const preset = PRESETS[presetName()];
  const units = [];
  for (let i = 1; i <= count; i++) units.push(makeUnit(i, preset, causeId));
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

function makeFreshUnits(units, count, causeId) {
  const preset = PRESETS[presetName()];
  const start = nextUnitIndex(units);
  const fresh = [];
  for (let i = 0; i < count; i++) fresh.push(makeUnit(start + i, preset, causeId));
  return fresh;
}

module.exports = {
  EXPERIMENT,
  get RESEARCH_CAUSES() {
    return researchCauses();
  },
  get DEFAULT_CAUSE_ID() {
    return defaultCauseId();
  },
  PRESETS,
  presetName,
  causeById,
  normalizeCause,
  get CAUSE_ALIASES() {
    return project.aliases();
  },
  causeFields,
  decorateUnit,
  makeUnit,
  inputFor,
  defaultQueue,
  nextUnitIndex,
  makeFreshUnits,
};
