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

function excludedPath(key, spec) {
  const value = String(key || "");
  if (spec && spec.allowDerivatives) {
    return /(^|\/)sourcedata\//i.test(value);
  }
  if (spec && spec.derivativesOnly) {
    return !/(^|\/)derivatives\//i.test(value) || /(^|\/)sourcedata\//i.test(value);
  }
  return /(^|\/)derivatives\//i.test(value) || /(^|\/)sourcedata\//i.test(value);
}

function matchesFilter(key, spec) {
  if (excludedPath(key, spec)) return false;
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

function physionetFileName(line, spec) {
  let file = String(line || "").trim();
  const suffix = spec && spec.recordSuffix;
  if (suffix && file && !file.toLowerCase().endsWith(String(suffix).toLowerCase())) {
    file += suffix;
  }
  return file;
}

function parsePhysionetRecords(text, spec) {
  const files = String(text || "")
    .split(/\r?\n/)
    .map((line) => physionetFileName(line, spec))
    .filter((line) => line && matchesFilter(line, { filterSuffix: spec.filterSuffix || spec.recordSuffix || ".edf", filterRegex: spec.filterRegex }));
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
  const slices = files.map((file, index) => sliceRecord(index, files.length, spec, file, baseUrl + "/" + file));
  return expandWindows(slices, spec);
}

function expandWindows(slices, spec) {
  const starts = Array.isArray(spec && spec.windowStarts) ? spec.windowStarts : null;
  if (!starts || !starts.length) return slices;
  const windowSec = Number(spec.windowSec) > 0 ? Number(spec.windowSec) : 60;
  const out = [];
  for (const slice of slices) {
    for (const windowStart of starts) {
      out.push({
        ...slice,
        id: slice.id + ":w" + windowStart,
        label: slice.label + " · " + windowStart + "s",
        windowStart: Number(windowStart) || 0,
        windowSec,
      });
    }
  }
  return out.map((slice, index) => ({
    ...slice,
    index,
    total: out.length,
    progress: "Slice " + (index + 1) + " of " + out.length + " · " + slice.label,
  }));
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

function ligandPasses(row) {
  if (row.standard_relation && row.standard_relation !== "=") return false;
  if (row.pchembl_value == null || row.data_validity_comment) return false;
  const smiles = row.canonical_smiles || "";
  if (!smiles || smiles.includes(".")) return false;
  return Boolean(row.molecule_chembl_id);
}

function chemblActivityUrl(spec, offset, limit) {
  if (spec.url && offset === 0 && !spec.targetChemblId && !spec.assayChemblId) return spec.url;
  const params = new URLSearchParams();
  if (spec.targetChemblId) params.set("target_chembl_id", spec.targetChemblId);
  if (spec.assayChemblId) params.set("assay_chembl_id", spec.assayChemblId);
  if (spec.standardType) params.set("standard_type", spec.standardType);
  params.set("limit", String(limit));
  params.set("offset", String(offset));
  return "https://www.ebi.ac.uk/chembl/api/data/activity.json?" + params.toString();
}

async function collectChemblActivities(spec, fetchText) {
  const limit = Number(spec.pageSize) > 0 ? Number(spec.pageSize) : 1000;
  const activities = [];
  let offset = 0;
  let total = Infinity;
  while (offset < total) {
    const payload = JSON.parse(await fetchText(chemblActivityUrl(spec, offset, limit)));
    const page = payload.activities || [];
    total = Number((payload.page_meta && payload.page_meta.total_count) || page.length);
    activities.push(...page);
    if (!page.length) break;
    offset += limit;
    if (spec.maxPages && offset / limit >= spec.maxPages) break;
  }
  return activities;
}

function uniqueChemblLigands(activities) {
  const seen = new Set();
  const ligands = [];
  for (const row of activities || []) {
    if (!ligandPasses(row) || seen.has(row.molecule_chembl_id)) continue;
    seen.add(row.molecule_chembl_id);
    ligands.push(row);
  }
  ligands.sort((a, b) => String(a.molecule_chembl_id).localeCompare(String(b.molecule_chembl_id)));
  return ligands;
}

function batchSlices(items, spec, extraFor) {
  const size = Number(spec.batchSize) > 0 ? Number(spec.batchSize) : 32;
  const total = Math.ceil(items.length / size) || 0;
  const slices = [];
  for (let index = 0; index < total; index++) {
    const start = index * size;
    const count = Math.min(size, items.length - start);
    const extra = extraFor(start, count, items);
    slices.push({
      index,
      total,
      id: extra.id,
      label: extra.label,
      progress: "Slice " + (index + 1) + " of " + total + " · " + extra.label,
      tier: spec.tier || null,
      datasetId: spec.datasetId || null,
      license: spec.license || null,
      source: spec.source || null,
      ...extra,
    });
  }
  return slices;
}

async function chemblTotalCount(spec, fetchText) {
  const payload = JSON.parse(await fetchText(chemblActivityUrl(spec, 0, 1)));
  return Number((payload.page_meta && payload.page_meta.total_count) || (payload.activities || []).length || 0);
}

async function loadChemblLigandBatches(spec, fetchText) {
  const total = await chemblTotalCount(spec, fetchText);
  const items = Array.from({ length: total }, (_, index) => index);
  return batchSlices(items, spec, (start, count) => ({
    id: (spec.pdbId || "pdb") + "-acts-" + start,
    label: (spec.targetChemblId || "ChEMBL") + " activities " + (start + 1) + "–" + (start + count),
    ligandIndex: start,
    ligandStart: start,
    ligandCount: count,
    activityStart: start,
    activityCount: count,
    pdbId: spec.pdbId || "1M17",
    ligandResidue: spec.ligandResidue || null,
    targetChemblId: spec.targetChemblId || "CHEMBL203",
    url: spec.pdbUrl || "https://files.rcsb.org/download/" + (spec.pdbId || "1M17") + ".pdb",
  }));
}

function activityScore(row) {
  const value = Number(row.standard_value);
  if (!Number.isFinite(value)) return null;
  const type = String(row.standard_type || "");
  const units = String(row.standard_units || "");
  if (/inhibition/i.test(type)) return value;
  if (/^mic$/i.test(type)) {
    let ug = value;
    if (/nm/i.test(units)) ug = value / 1000;
    return ug <= 32 ? 100 : 0;
  }
  return value;
}

function uniqueAssayMolecules(activities) {
  const byMol = new Map();
  for (const row of activities || []) {
    const score = activityScore(row);
    const id = row.molecule_chembl_id;
    const smiles = row.canonical_smiles;
    if (!id || !smiles || score == null) continue;
    if (!byMol.has(id)) byMol.set(id, { id, smiles, vals: [] });
    byMol.get(id).vals.push(score);
  }
  return [...byMol.values()].sort((a, b) => a.id.localeCompare(b.id));
}

async function loadChemblAssayBatches(spec, fetchText) {
  const total = await chemblTotalCount(spec, fetchText);
  const items = Array.from({ length: total }, (_, index) => index);
  return batchSlices(items, spec, (start, count) => ({
    id: (spec.assayChemblId || "assay") + "-acts-" + start + "-" + (start + count),
    label: (spec.assayChemblId || "assay") + " activities " + start + "–" + (start + count),
    start,
    end: start + count,
    size: count,
    activityStart: start,
    activityCount: count,
    assayChemblId: spec.assayChemblId,
    radius: spec.radius || 2,
  }));
}

function parseNdbcIndex(html, spec) {
  const year = String(spec.year || "2023");
  const names = [...String(html || "").matchAll(/href="([^"]+)"/gi)].map((match) => match[1]);
  const files = names
    .map((name) => name.split("/").pop())
    .filter((name) => new RegExp("^[0-9A-Za-z]+h" + year + "\\.txt\\.gz$", "i").test(name));
  const unique = [...new Set(files)].sort();
  return unique.map((file, index) => {
    const station = file.replace(new RegExp("h" + year + "\\.txt\\.gz$", "i"), "");
    return {
      index,
      total: unique.length,
      id: station,
      label: "NOAA buoy " + station,
      progress: "Slice " + (index + 1) + " of " + unique.length + " · NOAA buoy " + station,
      station,
      year: Number(year),
      file,
      url: String(spec.baseUrl || "https://www.ndbc.noaa.gov/data/historical/stdmet").replace(/\/$/, "") + "/" + file,
      tier: spec.tier || null,
      datasetId: spec.datasetId || "ndbc",
      license: spec.license || "US Government work, public domain",
      source: spec.source || "NOAA NDBC",
    };
  });
}

function parseStaticSlices(spec) {
  const rows = Array.isArray(spec.slices) ? spec.slices : [];
  return rows.map((row, index) => ({
    index,
    total: rows.length,
    progress: "Slice " + (index + 1) + " of " + rows.length + " · " + (row.label || row.id),
    tier: spec.tier || row.tier || null,
    datasetId: spec.datasetId || row.datasetId || null,
    license: spec.license || row.license || null,
    source: spec.source || row.source || null,
    ...row,
  }));
}

async function loadJsonArrayBatches(spec, fetchText, fetchBuffer) {
  let text;
  if (spec.zipEntry && fetchBuffer) {
    const zlib = require("zlib");
    const buf = await fetchBuffer(spec.url);
    text = extractZipJson(buf, spec.zipEntry, zlib);
  } else {
    text = await fetchText(spec.url);
  }
  const payload = JSON.parse(String(text).replace(/\bNaN\b/g, "null"));
  const rows = Array.isArray(payload) ? payload : [];
  return batchSlices(rows, spec, (start, count) => ({
    id: (spec.idPrefix || "batch") + "-" + start + "-" + (start + count),
    label: (spec.labelPrefix || "batch") + " #" + (Math.floor(start / (spec.batchSize || 2000)) + 1),
    start,
    end: start + count,
    size: count,
    pass: spec.pass || "screen",
    snapshot: spec.snapshot || null,
    url: spec.url,
    zipEntry: spec.zipEntry || null,
  }));
}

function extractZipJson(buf, entryName, zlib) {
  let eocd = -1;
  for (let i = buf.length - 22; i >= 0; i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("ZIP EOCD not found");
  const count = buf.readUInt16LE(eocd + 10);
  let offset = buf.readUInt32LE(eocd + 16);
  for (let n = 0; n < count; n++) {
    const nameLen = buf.readUInt16LE(offset + 28);
    const extraLen = buf.readUInt16LE(offset + 30);
    const commentLen = buf.readUInt16LE(offset + 32);
    const name = buf.slice(offset + 46, offset + 46 + nameLen).toString("utf8");
    if (name === entryName || name.endsWith("/" + entryName) || name.endsWith(entryName)) {
      const method = buf.readUInt16LE(offset + 10);
      const compSize = buf.readUInt32LE(offset + 20);
      const localOff = buf.readUInt32LE(offset + 42);
      const localNameLen = buf.readUInt16LE(localOff + 26);
      const localExtraLen = buf.readUInt16LE(localOff + 28);
      const dataStart = localOff + 30 + localNameLen + localExtraLen;
      const data = buf.slice(dataStart, dataStart + compSize);
      if (method === 0) return data.toString("utf8");
      if (method === 8) return zlib.inflateRawSync(data).toString("utf8");
      throw new Error("unsupported ZIP method " + method);
    }
    offset += 46 + nameLen + extraLen + commentLen;
  }
  throw new Error("ZIP entry not found: " + entryName);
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
    } else if (spec.kind === "chembl-ligand-batches") {
      slices.push(...(await loadChemblLigandBatches(tierSpec, fetchText)));
    } else if (spec.kind === "chembl-assay-batches") {
      slices.push(...(await loadChemblAssayBatches(tierSpec, fetchText)));
    } else if (spec.kind === "ndbc-stdmet-index") {
      slices.push(...parseNdbcIndex(await fetchText(spec.url), tierSpec));
    } else if (spec.kind === "json-array-batches") {
      if (opts.countOnly && spec.expectedCount) {
        const size = Number(spec.batchSize) > 0 ? Number(spec.batchSize) : 2000;
        const total = Math.ceil(Number(spec.expectedCount) / size);
        for (let index = 0; index < total; index++) slices.push({ index, id: "count-" + index });
      } else {
        slices.push(...(await loadJsonArrayBatches(tierSpec, fetchText, opts.fetchBuffer)));
      }
    } else if (spec.kind === "static-slices") {
      slices.push(...parseStaticSlices(tierSpec));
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
  parseNdbcIndex,
  uniqueChemblLigands,
  uniqueAssayMolecules,
  expandWindows,
  sweepConfigs,
  buildSweepSlices,
  loadRemoteCatalog,
};
