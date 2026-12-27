"use strict";

const SWEEP_WINDOWS = [2, 4, 8, 16];
const SWEEP_STEP_RATIOS = [0.5, 1.0];
const SWEEP_THRESHOLDS = [2.0, 2.5, 3.0, 3.5];

function decodeXml(text) {
  return String(text || "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'");
}

function excludedPath(key) {
  const value = String(key || "");
  return /(^|\/)derivatives\//i.test(value) || /(^|\/)sourcedata\//i.test(value);
}

function matchesFilter(key, spec) {
  if (excludedPath(key)) return false;
  const suffix = spec && spec.filterSuffix;
  if (suffix && !String(key).toLowerCase().endsWith(String(suffix).toLowerCase())) return false;
  const pattern = spec && spec.filterRegex;
  if (pattern && !new RegExp(pattern, "i").test(key)) return false;
  return true;
}

function sliceRecord(index, total, spec, file, url) {
  const label = String(file).split("/").pop();
  const datasetId = spec.datasetId || "dataset";
  const id = spec.idPrefix === false ? file : datasetId + "/" + file.replace(new RegExp("^" + datasetId + "/"), "");
  return {
    index,
    total,
    id,
    label,
    progress: "Slice " + (index + 1) + " of " + total + " · " + label,
    file,
    caseId: String(file).split("/")[0],
    tier: spec.tier || null,
    url,
    datasetId,
    license: spec.license || null,
    source: spec.source || null,
  };
}

function parsePhysionetRecords(text, spec) {
  const files = String(text || "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => matchesFilter(line, { filterSuffix: spec.filterSuffix || ".edf" }));
  const baseUrl = String(spec.baseUrl || "").replace(/\/$/, "");
  return files.map((file, index) =>
    sliceRecord(index, files.length, spec, file, baseUrl + "/" + file.replace(/^\//, ""))
  );
}

function parseOpenNeuroPage(xml) {
  const keys = [...String(xml || "").matchAll(/<Key>([^<]+)<\/Key>/g)].map((match) => decodeXml(match[1]));
  const truncated = /<IsTruncated>true<\/IsTruncated>/.test(xml);
  const tokenMatch = String(xml || "").match(/<NextContinuationToken>([^<]+)<\/NextContinuationToken>/);
  return {
    keys,
    truncated,
    nextToken: tokenMatch ? decodeXml(tokenMatch[1]) : null,
  };
}

function parseOpenNeuroKeys(keys, spec) {
  const prefix = spec.prefix || (spec.datasetId ? spec.datasetId + "/" : "");
  const files = keys.filter((key) => key.startsWith(prefix) && matchesFilter(key, spec));
  const baseUrl = String(spec.baseUrl || "https://s3.amazonaws.com/openneuro.org").replace(/\/$/, "");
  return files.map((file, index) => sliceRecord(index, files.length, spec, file, baseUrl + "/" + file));
}

function parseNemarManifest(payload, spec) {
  const rows = Array.isArray(payload) ? payload : [];
  const files = rows.filter((row) => row && matchesFilter(row.path || "", spec));
  return files.map((row, index) =>
    sliceRecord(index, files.length, spec, row.path, row.url || row.bytes_url || "")
  );
}

function sweepConfigs(spec) {
  const windows = (spec && spec.windows) || SWEEP_WINDOWS;
  const ratios = (spec && spec.stepRatios) || SWEEP_STEP_RATIOS;
  const thresholds = (spec && spec.thresholds) || SWEEP_THRESHOLDS;
  const configs = [];
  for (const windowSec of windows) {
    for (const stepRatio of ratios) {
      for (const thresholdMultiplier of thresholds) {
        configs.push({
          windowSec,
          stepRatio,
          stepSec: windowSec * stepRatio,
          thresholdMultiplier,
        });
      }
    }
  }
  return configs;
}

function buildSweepSlices(baseSlices, spec) {
  const configs = sweepConfigs(spec);
  const slices = [];
  for (const base of baseSlices || []) {
    for (const sweepConfig of configs) {
      const id =
        "sweep:" +
        base.id +
        ":w" +
        sweepConfig.windowSec +
        ":s" +
        sweepConfig.stepSec +
        ":t" +
        sweepConfig.thresholdMultiplier;
      slices.push({
        ...base,
        index: slices.length,
        id,
        label: base.label + " · " + sweepConfig.windowSec + "s/" + sweepConfig.stepSec + "s/×" + sweepConfig.thresholdMultiplier,
        sweepConfig,
        tier: spec.tier || 8,
      });
    }
  }
  const total = slices.length;
  return slices.map((slice, index) => ({
    ...slice,
    index,
    total,
    progress: "Slice " + (index + 1) + " of " + total + " · " + slice.label,
  }));
}

function listRecords(records) {
  if (!records) return [];
  return Array.isArray(records) ? records : [records];
}

async function fetchOpenNeuroKeys(spec, fetchText) {
  const keys = [];
  let token = null;
  let pages = 0;
  const maxPages = Number(spec.maxPages) > 0 ? Number(spec.maxPages) : 10000;
  do {
    let url = String(spec.url || "https://s3.amazonaws.com/openneuro.org/?list-type=2&prefix=" + encodeURIComponent(spec.prefix || spec.datasetId + "/"));
    if (token) url += (url.includes("?") ? "&" : "?") + "continuation-token=" + encodeURIComponent(token);
    const page = parseOpenNeuroPage(await fetchText(url));
    keys.push(...page.keys);
    token = page.truncated ? page.nextToken : null;
    pages += 1;
  } while (token && pages < maxPages);
  return keys;
}

async function loadRemoteCatalog(records, fetchText, options) {
  const opts = options || {};
  const specs = listRecords(records);
  const slices = [];
  for (const spec of specs) {
    const tierSpec = { ...spec, tier: opts.tier || spec.tier };
    if (spec.kind === "physionet-records") {
      const text = await fetchText(spec.url);
      slices.push(...parsePhysionetRecords(text, tierSpec));
    } else if (spec.kind === "openneuro-s3") {
      const keys = await fetchOpenNeuroKeys(spec, fetchText);
      slices.push(...parseOpenNeuroKeys(keys, tierSpec));
    } else if (spec.kind === "nemar-manifest") {
      const payload = JSON.parse(await fetchText(spec.url));
      slices.push(...parseNemarManifest(payload, tierSpec));
    } else if (spec.kind === "parameter-sweep") {
      const base = [];
      for (const source of spec.sources || []) {
        const loaded = await loadRemoteCatalog(source, fetchText, opts);
        for (const slice of loaded) base.push(slice);
      }
      if (opts.baseSlices) {
        for (const slice of opts.baseSlices) base.push(slice);
      }
      for (const slice of buildSweepSlices(base, tierSpec)) slices.push(slice);
    } else {
      throw new Error("unknown catalog kind " + spec.kind);
    }
  }
  return slices.map((slice, index) => ({
    ...slice,
    index,
    total: slices.length,
    progress: "Slice " + (index + 1) + " of " + slices.length + " · " + slice.label,
  }));
}

module.exports = {
  SWEEP_WINDOWS,
  SWEEP_STEP_RATIOS,
  SWEEP_THRESHOLDS,
  excludedPath,
  matchesFilter,
  parsePhysionetRecords,
  parseOpenNeuroPage,
  parseOpenNeuroKeys,
  parseNemarManifest,
  sweepConfigs,
  buildSweepSlices,
  loadRemoteCatalog,
};
