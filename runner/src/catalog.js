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
  if (spec.records && recordsText) {
    const files = String(recordsText)
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.endsWith(".edf"));
    if (files.length) {
      return files.map((file, index) => ({
        index,
        total: files.length,
        id: file,
        label: file.split("/").pop(),
        progress: "Slice " + (index + 1) + " of " + files.length + " · " + file.split("/").pop(),
        file,
        caseId: file.split("/")[0],
        tier: n,
      }));
    }
  }
  return process.env.PBD_OFFLINE === "1" ? spec.offlineSlices || spec.slices || [] : spec.slices || [];
}

function maxTier(causeId) {
  const catalog = project.catalogFor(causeId);
  return catalog ? Number(catalog.maxTier) || 1 : 1;
}

function recordsSpec(causeId) {
  const spec = tierSpec(causeId, 2);
  return (spec && spec.records) || null;
}

module.exports = { slicesFor, catalogSize, sliceAt, expansionSlices, tierLabel, maxTier, recordsSpec };
