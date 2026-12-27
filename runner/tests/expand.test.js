"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { expansionSlices, slicesFor } = require("../src/catalog");
const { EPILEPSY_FILES } = require("../../boinc-server/catalog");
const { Coordinator } = require("../src/coordinator");
const { loadProjectForTests } = require("./load-project");

loadProjectForTests();

function makeCoordinator(extra) {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-expand-"));
  process.env.PBD_CONTINUOUS = "1";
  process.env.PBD_QUEUE = "0";
  process.env.PBD_RETRY_BACKOFF_MS = "0";
  Object.assign(process.env, extra || {});
  return new Coordinator({ dataDir, recoverCorrupt: true });
}

describe("catalog expansion and rollover", () => {
  it("expands epilepsy from 141 seizure recordings to 686 CHB-MIT files", () => {
    const prev = process.env.PBD_OFFLINE;
    delete process.env.PBD_OFFLINE;
    assert.equal(EPILEPSY_FILES.length, 141);
    assert.equal(slicesFor("epilepsy").length, 141);
    const records = fs.readFileSync(path.join(__dirname, "..", "fixtures", "epilepsy", "RECORDS"), "utf8");
    const expanded = expansionSlices("epilepsy", 2, records);
    assert.equal(expanded.length, 686);
    assert.equal(expanded[0].id, "chb01/chb01_01.edf");
    const tier1 = new Set(EPILEPSY_FILES);
    const fresh = expanded.filter((slice) => !tier1.has(slice.id));
    assert.equal(fresh.length, 545);
    if (prev == null) delete process.env.PBD_OFFLINE;
    else process.env.PBD_OFFLINE = prev;
  });

  it("resumes a completed 141/141 epilepsy catalog by expanding and skipping verified files", async () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator({ PBD_OFFLINE: "1", PBD_RESEARCH_CAUSE: "epilepsy" });
    coordinator.researchCause = "epilepsy";
    coordinator.continuous = true;
    coordinator.units = slicesFor("epilepsy").map((slice, index) => {
      const unitId = "wu-" + String(index + 1).padStart(4, "0");
      fs.mkdirSync(path.join(coordinator.dataDir, "results"), { recursive: true });
      fs.writeFileSync(path.join(coordinator.dataDir, "results", unitId + ".json"), JSON.stringify({ ok: true, slice: slice.id }));
      return {
        unitId,
        researchCause: "epilepsy",
        status: "verified",
        slice,
        sha256: "hash-" + index,
      };
    });
    coordinator.causeCursors.epilepsy = slicesFor("epilepsy").length;
    coordinator.catalogComplete.epilepsy = true;
    coordinator.save();
    const expanded = await coordinator.expandCause("epilepsy");
    assert.equal(expanded, true);
    assert.equal(coordinator.causeTiers.epilepsy, 2);
    const next = coordinator.nextSlicePeek("epilepsy");
    assert.ok(next);
    assert.notEqual(next.id, "chb01/chb01_03.edf");
    assert.equal(coordinator.units.some((unit) => unit.slice.id === next.id), false);
  });

  it("requeues a quarantined slice up to two times", () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator({ PBD_OFFLINE: "1" });
    coordinator.units = [
      {
        unitId: "wu-0001",
        researchCause: "epilepsy",
        status: "quarantined",
        retryCount: 0,
        slice: { id: "chb18/chb18_32.edf", index: 0 },
      },
    ];
    assert.equal(coordinator.requeueQuarantines("epilepsy"), 1);
    assert.equal(coordinator.units[0].status, "queued");
    assert.equal(coordinator.units[0].retryCount, 1);
    coordinator.units[0].status = "quarantined";
    assert.equal(coordinator.requeueQuarantines("epilepsy"), 1);
    coordinator.units[0].status = "quarantined";
    assert.equal(coordinator.requeueQuarantines("epilepsy"), 0);
    assert.equal(coordinator.units[0].status, "quarantined");
  });

  it("rolls continuous mode to the next unfinished cause", async () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator({ PBD_OFFLINE: "1", PBD_RESEARCH_CAUSE: "epilepsy" });
    coordinator.researchCause = "epilepsy";
    coordinator.continuous = true;
    coordinator.causeTiers.epilepsy = 8;
    coordinator.expandedSlices.epilepsy = expansionSlices("epilepsy", 8, "");
    coordinator.units = coordinator.expandedSlices.epilepsy.map((slice, index) => {
      const unitId = "wu-" + String(index + 1).padStart(4, "0");
      fs.mkdirSync(path.join(coordinator.dataDir, "results"), { recursive: true });
      fs.writeFileSync(path.join(coordinator.dataDir, "results", unitId + ".json"), JSON.stringify({ ok: true, slice: slice.id }));
      return {
        unitId,
        researchCause: "epilepsy",
        status: "verified",
        slice,
      };
    });
    coordinator.catalogComplete.epilepsy = true;
    const advanced = await coordinator.advanceContinuous();
    assert.equal(advanced, true);
    assert.notEqual(coordinator.researchCause, "epilepsy");
    assert.ok(coordinator.ledger.entries.some((entry) => entry.type === "cause_auto_advanced"));
  });

  it("stays on epilepsy through tiers 1 to 8 before rolling over", async () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator({ PBD_OFFLINE: "1", PBD_RESEARCH_CAUSE: "epilepsy" });
    coordinator.researchCause = "epilepsy";
    coordinator.continuous = true;
    const { maxTier } = require("../src/catalog");
    assert.equal(maxTier("epilepsy"), 8);
    for (let tier = 1; tier <= 8; tier++) {
      const slices = coordinator.activeSlices("epilepsy");
      coordinator.units = slices.map((slice, index) => {
        const unitId = "wu-t" + tier + "-" + index;
        fs.mkdirSync(path.join(coordinator.dataDir, "results"), { recursive: true });
        fs.writeFileSync(path.join(coordinator.dataDir, "results", unitId + ".json"), JSON.stringify({ ok: true, slice: slice.id }));
        return { unitId, researchCause: "epilepsy", status: "verified", slice, sha256: "hash-" + tier + "-" + index };
      });
      coordinator.causeCursors.epilepsy = slices.length;
      coordinator.catalogComplete.epilepsy = true;
      const advanced = await coordinator.advanceContinuous();
      if (tier < 8) {
        assert.equal(coordinator.researchCause, "epilepsy");
        assert.equal(advanced, true);
        assert.equal(coordinator.causeTiers.epilepsy, tier + 1);
        assert.equal(coordinator.ledger.entries.some((entry) => entry.type === "cause_auto_advanced"), false);
      } else {
        assert.equal(advanced, true);
        assert.notEqual(coordinator.researchCause, "epilepsy");
        assert.ok(coordinator.ledger.entries.some((entry) => entry.type === "cause_auto_advanced"));
      }
    }
  });

  it("does not complete or roll over a catalog when slices are unverified", async () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator({ PBD_OFFLINE: "1", PBD_RESEARCH_CAUSE: "epilepsy" });
    coordinator.researchCause = "epilepsy";
    coordinator.continuous = true;
    coordinator.causeTiers.epilepsy = 2;
    coordinator.expandedSlices.epilepsy = expansionSlices(
      "epilepsy",
      2,
      "chb01/chb01_03.edf\nchb01/chb01_04.edf\n"
    );
    coordinator.units = coordinator.expandedSlices.epilepsy.map((slice, index) => ({
      unitId: "wu-" + String(index + 1).padStart(4, "0"),
      researchCause: "epilepsy",
      status: "quarantined",
      retryCount: 0,
      retryAfter: Date.now() + 60_000,
      slice,
    }));
    coordinator.causeCursors.epilepsy = coordinator.expandedSlices.epilepsy.length;
    coordinator.catalogComplete.epilepsy = true;
    const status = coordinator.status();
    assert.equal(status.catalogComplete.epilepsy, false);
    assert.doesNotMatch(status.catalogProgress, /Catalog complete/);
    assert.equal(coordinator.verifiedCount("epilepsy"), 0);
    const advanced = await coordinator.advanceContinuous();
    assert.equal(advanced, false);
    assert.equal(coordinator.researchCause, "epilepsy");
    assert.equal(coordinator.ledger.entries.some((entry) => entry.type === "cause_auto_advanced"), false);
    assert.equal(coordinator.causeTiers.epilepsy, 2);
  });

  it("expands and rolls over after permanently quarantined slices without inflating verified counts", async () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator({ PBD_OFFLINE: "1", PBD_RESEARCH_CAUSE: "epilepsy" });
    coordinator.researchCause = "epilepsy";
    coordinator.continuous = true;
    const tier1 = slicesFor("epilepsy");
    coordinator.units = tier1.map((slice, index) => {
      const unitId = "wu-" + String(index + 1).padStart(4, "0");
      if (index === 0) {
        fs.mkdirSync(path.join(coordinator.dataDir, "results"), { recursive: true });
        fs.writeFileSync(path.join(coordinator.dataDir, "results", unitId + ".json"), JSON.stringify({ ok: true, slice: slice.id }));
        return { unitId, researchCause: "epilepsy", status: "verified", slice, sha256: "hash-0" };
      }
      return {
        unitId,
        researchCause: "epilepsy",
        status: "quarantined",
        retryCount: 2,
        slice,
      };
    });
    coordinator.causeCursors.epilepsy = tier1.length;
    assert.equal(coordinator.catalogFinished("epilepsy"), false);
    assert.equal(coordinator.tierExhausted("epilepsy"), true);
    assert.equal(coordinator.verifiedCount("epilepsy"), 1);
    assert.equal(coordinator.queueDrained(), false);
    const expanded = await coordinator.advanceContinuous();
    assert.equal(expanded, true);
    assert.equal(coordinator.causeTiers.epilepsy, 2);
    assert.equal(coordinator.researchCause, "epilepsy");
    assert.equal(coordinator.status().catalogComplete.epilepsy, false);
    assert.doesNotMatch(coordinator.status().catalogProgress, /Catalog complete/);
    assert.ok(coordinator.nextSlicePeek("epilepsy") || coordinator.units.some((unit) => unit.status === "queued" || unit.status === "assigned"));
    assert.equal(coordinator.ledger.entries.some((entry) => entry.type === "cause_auto_advanced"), false);
  });
});
