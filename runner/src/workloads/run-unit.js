#!/usr/bin/env node
"use strict";

const fs = require("fs");
const path = require("path");
const { runCause } = require("./index");

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function writeJson(file, obj) {
  const tmp = file + ".tmp";
  fs.writeFileSync(tmp, JSON.stringify(obj));
  fs.renameSync(tmp, file);
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function main() {
  const inputPath = process.argv[2];
  const outputPath = process.argv[3];
  const input = readJson(inputPath);
  const scratch = path.dirname(outputPath);
  const controlPath = path.join(scratch, "control.json");
  const progressPath = path.join(scratch, "progress.json");
  const started = Date.now();

  function control() {
    try {
      return readJson(controlPath);
    } catch {
      return { paused: false, stop: false };
    }
  }

  const ctx = {
    dataDir: input.dataDir,
    offline: Boolean(input.offline),
    progress(note, percent) {
      const progress = {
        unitId: input.unitId,
        phase: "running",
        percent: percent || 0,
        completedSteps: percent || 0,
        totalSteps: 100,
        note,
        pid: process.pid,
        updatedAt: new Date().toISOString(),
      };
      writeJson(progressPath, progress);
      console.log(JSON.stringify({ event: "progress", note, percent: progress.percent, elapsedMs: Date.now() - started }));
    },
    paused() {
      return Boolean(control().paused);
    },
    async waitWhilePaused() {
      while (control().paused) {
        if (control().stop) process.exit(3);
        await sleep(40);
      }
    },
  };

  ctx.progress("Starting " + input.researchCause + " workload", 1);
  const output = await runCause(input, ctx);
  writeJson(outputPath, output);
  ctx.progress(output.summary || "done", 100);
  console.log(JSON.stringify({ event: "done", sha256: output.sha256, summary: output.summary }));
}

main().catch((err) => {
  console.error(err && err.stack ? err.stack : String(err));
  process.exit(1);
});
