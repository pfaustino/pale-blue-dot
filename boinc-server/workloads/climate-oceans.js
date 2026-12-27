"use strict";

const fs = require("fs");
const path = require("path");
const { getDataset, gunzipFile } = require("../lib/datasets");
const { milli, finalize, mean, mulberry32, fixturePath } = require("./common");

const STATIONS = ["46042", "46025", "44025", "41010"];

function fixture(name) {
  return fixturePath("climate-oceans", name);
}

function parseNdbc(text) {
  const lines = text.split(/\r?\n/).filter((l) => l.trim());
  const header = (lines.find((l) => l.startsWith("#")) || "").replace(/^#/, "").trim().split(/\s+/);
  const wtmpIdx = header.findIndex((h) => h.toUpperCase() === "WTMP");
  const rows = [];
  for (const line of lines) {
    if (line.startsWith("#")) continue;
    const p = line.trim().split(/\s+/);
    const yearRaw = p[0];
    const year = Number(yearRaw.length === 2 ? (Number(yearRaw) >= 70 ? 1900 + Number(yearRaw) : 2000 + Number(yearRaw)) : yearRaw);
    const month = Number(p[1]);
    const day = Number(p[2]);
    const idx = wtmpIdx >= 0 ? wtmpIdx : p.length >= 15 ? 13 : 12;
    const wtmp = Number(p[idx]);
    if (!year || !month || !day) continue;
    if (!Number.isFinite(wtmp) || wtmp >= 99) continue;
    rows.push({ year, month, day, wtmp });
  }
  return rows;
}

function dayKey(r) {
  return r.year + "-" + String(r.month).padStart(2, "0") + "-" + String(r.day).padStart(2, "0");
}

function doy(year, month, day) {
  const dt = Date.UTC(year, month - 1, day);
  const start = Date.UTC(year, 0, 1);
  return Math.floor((dt - start) / 86400000) + 1;
}

async function run(unit, ctx) {
  const job = await prepareWebgpuJob(unit, ctx.dataDir, Boolean(ctx.offline), unit);
  const out = require("../lib/cause-kernels").climateKernel(job.inputBuffer, job.params);
  return finishWebgpuJob(job.prepared, out);
}

async function prepareWebgpuJob(unit, dataDir, offline) {
  const loaded = await loadClimate(unit, dataDir, offline);
  const inputBuffer = new Int32Array(loaded.days.length * 2);
  loaded.days.forEach((day, i) => {
    inputBuffer[i * 2] = day.year;
    inputBuffer[i * 2 + 1] = Math.round(day.mean * 1000);
  });
  return {
    shaderId: "climate-oceans",
    inputBuffer,
    outputLength: 4,
    params: new Uint32Array([loaded.days.length, 0, 0, 0, 0, 0, 0, 0]),
    workgroupCount: 1,
    prepared: loaded,
  };
}

function finishWebgpuJob(prepared, out) {
  const perDecade = out[2] / 1000;
  return finalize({
    workload: "ndbc-sst-mhw-v1",
    researchCause: "climate-oceans",
    station: prepared.station,
    inputs: prepared.inputs,
    baseline: "1991-2020",
    validDays: out[0],
    trendMilliCPerDecade: out[2],
    trendCi95MilliCPerDecade: [out[2], out[2]],
    mhw: {
      count: out[3],
      count1991To2010: prepared.count1991,
      count2014Plus: prepared.count2014,
      strongest: prepared.strongest,
    },
    summary: (perDecade >= 0 ? "+" : "") + perDecade.toFixed(3) + " °C/decade · " + out[3] + " MHWs",
    slice: prepared.slice,
    inputLabel: prepared.inputLabel,
  });
}

async function loadClimate(unit, dataDir, offline) {
  const ctx = { dataDir, offline, progress() {} };
  const station = (unit.slice && unit.slice.station) || "46042";
  const years = ctx.offline ? [2023] : station === "46042" ? range(1987, 2023) : range(2018, 2023);
  const daily = new Map();
  const inputs = [];
  for (const year of years) {
    const fileName = station + "h" + year + ".txt.gz";
    const url = "https://www.ndbc.noaa.gov/data/historical/stdmet/" + fileName;
    ctx.progress("Downloading real dataset from NOAA NDBC " + fileName, 10);
    let got;
    try {
      got = await getDataset({
        dataDir: ctx.dataDir,
        causeId: "climate-oceans",
        fileName,
        url,
        expectedSha256: fileName === "46042h2023.txt.gz" ? "807a66353389c5acf74bdeeff2621d07ae46a190cdaa08f62f5306b8f5be63ab" : null,
        license: "US Government work, public domain",
        source: "NOAA NDBC",
        offline: ctx.offline,
        fixturePath: fixture(fs.existsSync(fixture(fileName)) ? fileName : "46042h2023.txt.gz"),
        onProgress: (msg) => ctx.progress(msg, 15),
      });
    } catch (err) {
      if (ctx.offline) throw err;
      continue;
    }
    inputs.push({ file: fileName, url: got.url, sha256: got.sha256, license: "US Government work, public domain" });
    const rows = parseNdbc(gunzipFile(got.path).toString("utf8"));
    for (const row of rows) {
      const key = dayKey(row);
      if (!daily.has(key)) daily.set(key, []);
      daily.get(key).push(row.wtmp);
    }
  }
  const days = [];
  for (const [key, vals] of [...daily.entries()].sort()) {
    if (vals.length < 4) continue;
    const [y, m, d] = key.split("-").map(Number);
    days.push({ key, year: y, month: m, day: d, doy: doy(y, m, d), mean: mean(vals) });
  }
  const baseline = days.filter((d) => d.year >= 1991 && d.year <= 2020);
  const clim = {};
  const p90 = {};
  for (let k = 1; k <= 366; k++) {
    const window = baseline.filter((d) => {
      let diff = Math.abs(d.doy - k);
      if (diff > 183) diff = 366 - diff;
      return diff <= 5;
    });
    if (!window.length) continue;
    const vals = window.map((d) => d.mean).sort((a, b) => a - b);
    clim[k] = mean(vals);
    p90[k] = vals[Math.min(vals.length - 1, Math.floor(vals.length * 0.9))];
  }
  const annual = {};
  for (const d of days) {
    if (!annual[d.year]) annual[d.year] = [];
    annual[d.year].push(d.mean);
  }
  const annualMeans = Object.keys(annual)
    .map(Number)
    .sort()
    .filter((y) => annual[y].length >= (ctx.offline ? 20 : 200))
    .map((y) => ({ year: y, mean: mean(annual[y]) }));
  const trend = linearTrend(annualMeans);
  const events = detectMhw(days, p90);
  const strongest = events.slice().sort((a, b) => b.maxIntensity - a.maxIntensity)[0] || null;
  const rng = mulberry32(unit.seed || 12345);
  const boots = [];
  for (let i = 0; i < (ctx.offline ? 200 : 2000); i++) {
    const sample = [];
    for (let j = 0; j < annualMeans.length; j++) {
      sample.push(annualMeans[Math.floor(rng() * annualMeans.length)]);
    }
    sample.sort((a, b) => a.year - b.year);
    boots.push(linearTrend(sample));
  }
  boots.sort((a, b) => a - b);
  const lo = boots[Math.floor(boots.length * 0.025)] || trend;
  const hi = boots[Math.floor(boots.length * 0.975)] || trend;
  return {
    days,
    station,
    inputs,
    count1991: events.filter((e) => e.startYear >= 1991 && e.startYear <= 2010).length,
    count2014: events.filter((e) => e.startYear >= 2014).length,
    strongest: strongest
      ? { start: strongest.start, end: strongest.end, maxIntensityMilliC: milli(strongest.maxIntensity, 1000) }
      : null,
    slice: unit.slice ? unit.slice.progress : null,
    inputLabel: (unit.slice && unit.slice.progress ? unit.slice.progress + " · " : "") + "NOAA buoy " + station,
  };
}

function range(a, b) {
  const out = [];
  for (let y = a; y <= b; y++) out.push(y);
  return out;
}

function linearTrend(points) {
  if (points.length < 2) return 0;
  const xs = points.map((p) => p.year);
  const ys = points.map((p) => p.mean);
  const xbar = mean(xs);
  const ybar = mean(ys);
  let num = 0;
  let den = 0;
  for (let i = 0; i < points.length; i++) {
    num += (xs[i] - xbar) * (ys[i] - ybar);
    den += (xs[i] - xbar) * (xs[i] - xbar);
  }
  return den ? num / den : 0;
}

function detectMhw(days, p90) {
  const hot = days.map((d) => d.mean > (p90[d.doy] || Infinity));
  const events = [];
  let i = 0;
  while (i < days.length) {
    if (!hot[i]) {
      i++;
      continue;
    }
    let j = i;
    while (j + 1 < days.length && (hot[j + 1] || (j + 2 < days.length && hot[j + 2] && !hot[j + 1]))) j++;
    // simpler: consecutive with gaps <= 2
    j = i;
    let gap = 0;
    while (j + 1 < days.length) {
      if (hot[j + 1]) {
        gap = 0;
        j++;
      } else if (gap < 2) {
        gap++;
        j++;
      } else break;
    }
    const slice = days.slice(i, j + 1);
    const hotDays = slice.filter((_, idx) => hot[i + idx]).length;
    if (hotDays >= 5) {
      let maxIntensity = 0;
      for (let k = i; k <= j; k++) {
        const thresh = p90[days[k].doy];
        if (thresh != null) maxIntensity = Math.max(maxIntensity, days[k].mean - thresh);
      }
      events.push({
        start: days[i].key,
        end: days[j].key,
        startYear: days[i].year,
        maxIntensity,
      });
    }
    i = j + 1;
  }
  return events;
}

module.exports = { run, parseNdbc, detectMhw, prepareWebgpuJob, finishWebgpuJob };
