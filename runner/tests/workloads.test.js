"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { runCause } = require("../../boinc-server/workloads");
const { hashResult } = require("../src/canonical");
const { sliceAt, catalogSize } = require("../src/catalog");
const { loadProjectForTests } = require("./load-project");

loadProjectForTests();

process.env.PBD_OFFLINE = "1";

const CAUSES = [
  "lung-cancer",
  "parkinsons",
  "alzheimers",
  "epilepsy",
  "climate-oceans",
  "antimicrobial-resistance",
  "clean-energy",
  "neglected-diseases",
];

function ctx() {
  return {
    dataDir: fs.mkdtempSync(path.join(os.tmpdir(), "pbd-wl-")),
    offline: true,
    progress() {},
    paused() { return false; },
    async waitWhilePaused() {},
  };
}

describe("real-data workloads", () => {
  for (const cause of CAUSES) {
    it(cause + " produces a deterministic hashed result from fixtures", async () => {
      const unit = { unitId: "wu-test", unitIndex: 1, researchCause: cause, seed: 12345, slice: sliceAt(cause, 0) };
      const a = await runCause(unit, ctx());
      const b = await runCause(unit, ctx());
      assert.equal(a.researchCause, cause);
      assert.ok(a.summary);
      assert.ok(a.sha256);
      assert.equal(a.sha256, b.sha256);
      assert.equal(hashResult(a), a.sha256);
      assert.ok(Array.isArray(a.inputs) && a.inputs.length >= 1);
      assert.ok(a.inputs[0].sha256);
    });
  }

  for (const cause of CAUSES) {
    it(cause + " consecutive slices are distinct and the catalog ends cleanly", async () => {
      process.env.PBD_OFFLINE = "1";
      const first = sliceAt(cause, 0);
      const second = sliceAt(cause, 1);
      assert.ok(first && second);
      assert.notEqual(first.id, second.id);
      const a = await runCause({ unitId: "wu-a", researchCause: cause, seed: 1, slice: first }, ctx());
      const b = await runCause({ unitId: "wu-b", researchCause: cause, seed: 2, slice: second }, ctx());
      assert.notEqual(a.inputLabel, b.inputLabel);
      assert.notEqual(a.sha256, b.sha256);
      assert.equal(sliceAt(cause, catalogSize(cause)), null);
    });
  }
});
