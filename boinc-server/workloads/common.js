"use strict";

const fs = require("fs");
const path = require("path");
const { canonicalStringify, hashResult } = require("../lib/canonical");

function fixturePath(cause, name) {
  const roots = [];
  if (process.env.PBD_FIXTURE_DIR) roots.push(process.env.PBD_FIXTURE_DIR);
  roots.push(path.join(__dirname, "fixtures"));
  roots.push(path.join(__dirname, "..", "..", "runner", "fixtures"));
  for (const root of roots) {
    const candidate = path.join(root, cause, name);
    if (fs.existsSync(candidate)) return candidate;
  }
  return path.join(roots[roots.length - 1], cause, name);
}

function milli(value, scale) {
  if (value == null || value === "na" || Number.isNaN(Number(value))) return null;
  return Math.round(Number(value) * (scale || 1000));
}

function finalize(output) {
  const clone = { ...output };
  delete clone.sha256;
  clone.sha256 = hashResult(clone);
  return clone;
}

function mean(values) {
  if (!values.length) return 0;
  return values.reduce((a, b) => a + b, 0) / values.length;
}

function auc(scores, labels) {
  // labels: 1 positive. Higher score = more positive unless invert.
  const pairs = scores.map((s, i) => ({ s, y: labels[i] }));
  let pos = 0;
  let neg = 0;
  for (const p of pairs) {
    if (p.y) pos++;
    else neg++;
  }
  if (!pos || !neg) return 0;
  let wins = 0;
  for (const a of pairs) {
    if (!a.y) continue;
    for (const b of pairs) {
      if (b.y) continue;
      if (a.s > b.s) wins++;
      else if (a.s === b.s) wins += 0.5;
    }
  }
  return wins / (pos * neg);
}

function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

module.exports = { milli, finalize, mean, auc, mulberry32, canonicalStringify, fixturePath };
