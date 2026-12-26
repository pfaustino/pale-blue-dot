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

const RESEARCH_CAUSES = [
  {
    id: "lung-cancer",
    cause: "Lung Cancer",
    missionLead: "Finding a cure for",
    missionName: "Lung Cancer",
    studyTitle: "EGFR rigid docking of ChEMBL compounds (PDB 1M17)",
    dataset: "RCSB PDB 1M17 · ChEMBL_37 · PubChem",
    license: "CC0 / CC BY-SA 3.0",
    lab: "Phase 1 Pilot",
    seedOffset: 0,
  },
  {
    id: "parkinsons",
    cause: "Parkinson's",
    missionLead: "Finding a cure for",
    missionName: "Parkinson's",
    studyTitle: "Gait dynamics and voice biomarkers",
    dataset: "PhysioNet gaitpdb · UCI 174",
    license: "ODC-BY 1.0 / CC BY 4.0",
    lab: "Phase 1 Pilot",
    seedOffset: 100000,
  },
  {
    id: "alzheimers",
    cause: "Alzheimer's",
    missionLead: "Finding a cure for",
    missionName: "Alzheimer's",
    studyTitle: "Resting EEG spectral slowing (OpenNeuro ds004504)",
    dataset: "OpenNeuro ds004504",
    license: "CC0",
    lab: "Phase 1 Pilot",
    seedOffset: 500000,
  },
  {
    id: "epilepsy",
    cause: "Epilepsy",
    missionLead: "Finding a cure for",
    missionName: "Epilepsy",
    studyTitle: "CHB-MIT scalp EEG seizure detection",
    dataset: "PhysioNet CHB-MIT",
    license: "ODC-BY 1.0",
    lab: "Phase 1 Pilot",
    seedOffset: 600000,
  },
  {
    id: "climate-oceans",
    cause: "Climate & Oceans",
    missionLead: "Protecting",
    missionName: "Earth's Oceans & Climate",
    studyTitle: "NOAA buoy SST trends and marine heatwaves",
    dataset: "NOAA NDBC historical stdmet",
    license: "US Government work, public domain",
    lab: "Phase 1 Pilot",
    seedOffset: 200000,
  },
  {
    id: "antimicrobial-resistance",
    cause: "Antimicrobial Resistance",
    missionLead: "Stopping",
    missionName: "Drug-Resistant Superbugs",
    missionContext: "Antimicrobial Resistance",
    studyTitle: "A. baumannii CO-ADD similarity screen",
    dataset: "ChEMBL CHEMBL4296188",
    license: "CC BY-SA 3.0",
    lab: "Phase 1 Pilot",
    seedOffset: 300000,
  },
  {
    id: "clean-energy",
    cause: "Clean Energy Materials",
    missionLead: "Unlocking",
    missionName: "Next-Gen Clean Energy",
    studyTitle: "JARVIS-DFT battery and photovoltaic screen",
    dataset: "NIST JARVIS-DFT jdft_3d-12-12-2022",
    license: "NIST / US Government work, public domain",
    lab: "Phase 1 Pilot",
    seedOffset: 400000,
  },
];

const DEFAULT_CAUSE_ID = "lung-cancer";

const CAUSE_ALIASES = {
  lung: "lung-cancer",
  "lung-cancer": "lung-cancer",
  "lung cancer": "lung-cancer",
  parkinson: "parkinsons",
  parkinsons: "parkinsons",
  "parkinson's": "parkinsons",
  alzheimer: "alzheimers",
  alzheimers: "alzheimers",
  "alzheimer's": "alzheimers",
  epilepsy: "epilepsy",
  climate: "climate-oceans",
  "climate-oceans": "climate-oceans",
  "climate & oceans": "climate-oceans",
  oceans: "climate-oceans",
  amr: "antimicrobial-resistance",
  "antimicrobial-resistance": "antimicrobial-resistance",
  "antimicrobial resistance": "antimicrobial-resistance",
  "clean-energy": "clean-energy",
  "clean energy": "clean-energy",
  "clean energy materials": "clean-energy",
};

function causeById(id) {
  const normalized = normalizeCause(id);
  return RESEARCH_CAUSES.find((c) => c.id === normalized) || RESEARCH_CAUSES[0];
}

function normalizeCause(id) {
  const raw = String(id || "")
    .trim()
    .toLowerCase()
    .replace(/[_]+/g, "-");
  if (CAUSE_ALIASES[raw]) return CAUSE_ALIASES[raw];
  const compact = raw.replace(/['’]/g, "");
  if (CAUSE_ALIASES[compact]) return CAUSE_ALIASES[compact];
  const found = RESEARCH_CAUSES.find((c) => c.id === raw);
  return found ? found.id : DEFAULT_CAUSE_ID;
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
  const fields = causeFields(normalizeCause(unit.researchCause || DEFAULT_CAUSE_ID));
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
  const cause = causeById(causeId || DEFAULT_CAUSE_ID);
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
  RESEARCH_CAUSES,
  DEFAULT_CAUSE_ID,
  PRESETS,
  presetName,
  causeById,
  normalizeCause,
  CAUSE_ALIASES,
  causeFields,
  decorateUnit,
  makeUnit,
  inputFor,
  defaultQueue,
  nextUnitIndex,
  makeFreshUnits,
};
