"use strict";

const lung = require("./lung-cancer");
const parkinsons = require("./parkinsons");
const alzheimers = require("./alzheimers");
const epilepsy = require("./epilepsy");
const climate = require("./climate-oceans");
const amr = require("./antimicrobial-resistance");
const clean = require("./clean-energy");
const neglected = require("./neglected-diseases");

const RUNNERS = {
  "lung-cancer": lung.run,
  parkinsons: parkinsons.run,
  alzheimers: alzheimers.run,
  epilepsy: epilepsy.run,
  "climate-oceans": climate.run,
  "antimicrobial-resistance": amr.run,
  "clean-energy": clean.run,
  "neglected-diseases": neglected.run,
};

async function runCause(unit, ctx) {
  const fn = RUNNERS[unit.researchCause];
  if (!fn) throw new Error("no workload for " + unit.researchCause);
  return fn(unit, ctx);
}

module.exports = { runCause, RUNNERS };
