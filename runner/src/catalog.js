"use strict";

const project = require("./project");

function tierSpec(causeId, tier) {
  const catalog = project.catalogFor(causeId);
  if (!catalog) return null;
  return catalog.tiers[String(tier)] || catalog.tiers[tier] || null;
}

function slicesFor(causeId) {
  const spec = tierSpec(causeId, 1);
  if (!spec) return [];
  return process.env.PBD_OFFLINE === "1" ? spec.offlineSlices || spec.slices || [] : spec.slices || [];
}

function catalogSize(causeId) {
  return slicesFor(causeId).length;
}

function sliceAt(causeId, index) {
  return slicesFor(causeId)[index] || null;
}

function tierLabel(causeId, tier) {
  const spec = tierSpec(causeId, Number(tier) || 1);
  return (spec && spec.label) || "Tier " + (Number(tier) || 1);
}

function expansionSlices(causeId, tier, recordsText) {
  const n = Number(tier) || 1;
  if (n <= 1) return slicesFor(causeId);
  const spec = tierSpec(causeId, n);
  if (!spec) return [];
  if (Array.isArray(recordsText)) return recordsText;
  if (spec.records && typeof recordsText === "string" && recordsText && (!spec.records.kind || spec.records.kind === "physionet-records" || !Array.isArray(spec.records))) {
    const records = Array.isArray(spec.records) ? spec.records[0] : spec.records;
    if (!records.kind || records.kind === "physionet-records") {
      const files = String(recordsText)
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line.endsWith((records && records.filterSuffix) || ".edf"));
      if (files.length) {
        return files.map((file, index) => ({
          index,
          total: files.length,
          id: records && records.idPrefix === false ? file : file,
          label: file.split("/").pop(),
          progress: "Slice " + (index + 1) + " of " + files.length + " · " + file.split("/").pop(),
          file,
          caseId: file.split("/")[0],
          tier: n,
          datasetId: (records && records.datasetId) || "chbmit",
          license: (records && records.license) || null,
          source: (records && records.source) || null,
          url: records && records.baseUrl ? String(records.baseUrl).replace(/\/$/, "") + "/" + file : null,
        }));
      }
    }
  }
  return process.env.PBD_OFFLINE === "1" ? spec.offlineSlices || spec.slices || [] : spec.slices || [];
}

function maxTier(causeId) {
  const catalog = project.catalogFor(causeId);
  return catalog ? Number(catalog.maxTier) || 1 : 1;
}

function recordsSpec(causeId, tier) {
  const spec = tierSpec(causeId, Number(tier) || 2);
  return (spec && spec.records) || null;
}

function firstRecord(records) {
  if (!records) return null;
  return Array.isArray(records) ? records[0] || null : records;
}

function tierMission(causeId, tier) {
  const n = Number(tier) || 1;
  const spec = tierSpec(causeId, n);
  if (spec && spec.mission && (spec.mission.dataset || spec.mission.studyTitle)) {
    return spec.mission;
  }
  const cause = project.causeById(causeId) || {};
  const rec = spec && firstRecord(spec.records);
  return {
    studyTitle: (cause && cause.studyTitle) || (spec && spec.label) || "Tier " + n,
    dataset: (rec && rec.source) || (cause && cause.dataset) || "",
    license: (rec && rec.license) || (cause && cause.license) || "",
  };
}

function datasetIdLabel(datasetId) {
  const id = String(datasetId || "");
  if (!id) return "";
  if (id === "chbmit") return "PhysioNet CHB-MIT";
  if (id === "siena") return "PhysioNet Siena Scalp EEG";
  if (id.indexOf("ds") === 0) return "OpenNeuro " + id;
  if (id.indexOf("nm") === 0) return "NEMAR " + id;
  return "";
}

function recordTier(unit) {
  const slice = (unit && unit.slice) || unit || {};
  if (slice.tier != null && slice.tier !== "") return Number(slice.tier) || 1;
  if (unit && unit.tier != null && unit.tier !== "") return Number(unit.tier) || 1;
  const unitId = String((unit && (unit.unitId || unit.work_unit_id)) || "");
  const match = unitId.match(/-t(\d+)-/);
  return match ? Number(match[1]) || 1 : 1;
}

function unitMission(causeId, unit, cause) {
  const slice = (unit && unit.slice) || {};
  const resolvedCause = cause || project.causeById(causeId) || {};
  const tier = recordTier(unit);
  const mission = tierMission(causeId, tier);
  const dataset =
    slice.source ||
    (mission && mission.dataset) ||
    datasetIdLabel(slice.datasetId) ||
    (unit && unit.dataset) ||
    resolvedCause.dataset ||
    "";
  const license =
    slice.license ||
    (mission && mission.license) ||
    (unit && unit.license) ||
    resolvedCause.license ||
    "";
  const studyTitle =
    (mission && mission.studyTitle) ||
    (unit && unit.studyTitle) ||
    resolvedCause.studyTitle ||
    "";
  return { dataset, license, studyTitle, tier };
}

module.exports = {
  slicesFor,
  catalogSize,
  sliceAt,
  expansionSlices,
  tierLabel,
  tierMission,
  unitMission,
  recordTier,
  maxTier,
  recordsSpec,
};
