"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { Coordinator } = require("../src/coordinator");
const { expansionSlices } = require("../src/catalog");
const { loadProjectForTests } = require("./load-project");

loadProjectForTests();

function makeCoordinator() {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-dataset-"));
  process.env.PBD_OFFLINE = "1";
  process.env.PBD_CONTINUOUS = "0";
  process.env.PBD_QUEUE = "0";
  process.env.PBD_RESEARCH_CAUSE = "epilepsy";
  return new Coordinator({ dataDir, recoverCorrupt: true });
}

describe("multi-tier work-unit dataset labels", () => {
  it("queues Epilepsy Tier 3 units with the SeizeIT2 dataset label", () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator();
    coordinator.researchCause = "epilepsy";
    coordinator.causeTiers.epilepsy = 3;
    coordinator.expandedSlices.epilepsy = expansionSlices("epilepsy", 3, "");
    const queued = coordinator.queueUnits(1);
    assert.equal(queued.length, 1);
    assert.equal(queued[0].dataset, "OpenNeuro ds005873");
    assert.equal(queued[0].license, "CC0");
    assert.match(queued[0].studyTitle, /SeizeIT2/);
    const status = coordinator.status();
    const unit = status.units.find((row) => row.unitId === queued[0].unitId);
    assert.equal(unit.dataset, "OpenNeuro ds005873");
    assert.equal(status.mission.dataset, "OpenNeuro ds005873");
  });

  it("queues Alzheimer's Tier 2 units with the raw ds004504 dataset label", () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator();
    coordinator.researchCause = "alzheimers";
    coordinator.causeTiers.alzheimers = 2;
    coordinator.expandedSlices.alzheimers = expansionSlices("alzheimers", 2, "");
    const queued = coordinator.queueUnits(1);
    assert.equal(queued.length, 1);
    assert.equal(queued[0].dataset, "OpenNeuro ds004504 raw");
    const status = coordinator.status();
    assert.equal(status.units[0].dataset, "OpenNeuro ds004504 raw");
  });

  it("normalizes stale unit dataset labels for display without rewriting the ledger", () => {
    process.env.PBD_OFFLINE = "1";
    const coordinator = makeCoordinator();
    coordinator.researchCause = "epilepsy";
    coordinator.causeTiers.epilepsy = 3;
    coordinator.units = [
      {
        unitId: "epilepsy-t3-0000",
        researchCause: "epilepsy",
        researchLabel: "Epilepsy",
        studyTitle: "CHB-MIT scalp EEG seizure detection",
        dataset: "PhysioNet CHB-MIT",
        license: "ODC-BY 1.0",
        status: "verified",
        slice: {
          id: "ds005873/sub-001_eeg.edf",
          datasetId: "ds005873",
          source: "OpenNeuro ds005873",
          license: "CC0",
          tier: 3,
          progress: "Slice 1 of 2 · sub-001_eeg.edf",
        },
      },
    ];
    const ledgerPath = path.join(coordinator.dataDir, "ledger.jsonl");
    const before = fs.existsSync(ledgerPath) ? fs.readFileSync(ledgerPath, "utf8") : "";
    const status = coordinator.status();
    assert.equal(status.units[0].dataset, "OpenNeuro ds005873");
    assert.equal(status.units[0].license, "CC0");
    assert.match(status.units[0].studyTitle, /SeizeIT2/);
    const after = fs.existsSync(ledgerPath) ? fs.readFileSync(ledgerPath, "utf8") : "";
    assert.equal(after, before);
    const reloaded = new Coordinator({ dataDir: coordinator.dataDir, recoverCorrupt: true });
    assert.equal(reloaded.ledger.lastHash(), coordinator.ledger.lastHash());
  });
});
