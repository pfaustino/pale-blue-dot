"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { Coordinator } = require("../src/coordinator");

function makeCoordinator() {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-credits-"));
  process.env.PBD_OFFLINE = "1";
  process.env.PBD_CONTINUOUS = "0";
  process.env.PBD_QUEUE = "0";
  return new Coordinator({ dataDir, recoverCorrupt: true });
}

describe("phase 1 credit accounting", () => {
  it("credits a 1-second verified compute pass proportionally", () => {
    const coordinator = makeCoordinator();
    const pay = coordinator.creditsFor(1000);
    const expected = (1000 / 3600000) * 0.2 * 0.85;
    assert.ok(Math.abs(pay.cruncherUsd - expected) < 1e-6);
    assert.ok(pay.cruncherUsd < 0.00005);
    assert.ok(pay.cruncherUsd > 0.00004);
  });

  it("awards zero additional credit for a duplicate slice", () => {
    const coordinator = makeCoordinator();
    const first = {
      unitId: "wu-0001",
      researchCause: "epilepsy",
      status: "verified",
      sha256: "abc",
      slice: { id: "chb01/chb01_03.edf" },
      compute: { elapsedMs: 1000, clientId: "local-runner", computeLane: "local-cpu" },
      creditedUsd: coordinator.creditsFor(1000).cruncherUsd,
    };
    first.creditKey = coordinator.creditKey(first);
    const second = {
      unitId: "wu-0002",
      researchCause: "epilepsy",
      status: "verified",
      sha256: "abc",
      slice: { id: "chb01/chb01_03.edf" },
      compute: { elapsedMs: 1000, clientId: "local-runner", computeLane: "local-cpu" },
    };
    coordinator.units = [first, second];
    assert.equal(coordinator.alreadyCredited(second), true);
    const balances = coordinator.balances();
    assert.equal(balances.verifiedUniqueSlices, 1);
    assert.equal(balances.verifiedComputeMs, 1000);
    assert.equal(balances.realUsd, 0);
    assert.equal(balances.simulated, true);
    assert.ok(balances.estimatedPaidTierUsd < 0.00005);
  });

  it("distinguishes real payout from simulated paid-tier value", () => {
    const coordinator = makeCoordinator();
    coordinator.units = [
      {
        unitId: "wu-0001",
        researchCause: "epilepsy",
        status: "verified",
        sha256: "def",
        slice: { id: "chb01/chb01_04.edf" },
        compute: { elapsedMs: 2000 },
      },
    ];
    const balances = coordinator.balances();
    assert.equal(balances.realUsd, 0);
    assert.equal(balances.simulated, true);
    assert.equal(balances.estimatedPaidTierUsd, coordinator.creditsFor(2000).cruncherUsd);
    assert.notEqual(balances.realUsd, balances.estimatedPaidTierUsd);
  });
});
