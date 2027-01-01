"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { pack } = require("../../boinc-server/pack");
const { runCause } = require("../../boinc-server/workloads");
const { hashResult } = require("../src/canonical");
const { sliceAt } = require("../src/catalog");
const { loadProjectForTests } = require("./load-project");

loadProjectForTests();
process.env.PBD_OFFLINE = "1";
if (!process.env.PBD_VINA_PATH && fs.existsSync("/tmp/vina-prep/vina_1.2.5_linux_x86_64")) {
  process.env.PBD_VINA_PATH = "/tmp/vina-prep/vina_1.2.5_linux_x86_64";
}

function ctx() {
  return {
    dataDir: fs.mkdtempSync(path.join(os.tmpdir(), "pbd-dock-")),
    offline: true,
    progress() {},
    paused() {
      return false;
    },
    async waitWhilePaused() {},
  };
}

describe("AutoDock Vina sample docking cause", () => {
  it("packs docking assets into the downloadable bundle and keeps them out of the installer tree", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pbd-dock-pack-"));
    const packed = pack(dir);
    const zip = fs.readFileSync(packed.bundlePath);
    assert.ok(zip.includes(Buffer.from("docking/job.json")));
    assert.ok(zip.includes(Buffer.from("docking/5U04_receptor.pdbqt")));
    assert.ok(zip.includes(Buffer.from("workloads/neglected-diseases.js")));
    const installer = fs.readFileSync(
      path.join(__dirname, "..", "installer", "windows", "build-windows-installer.ps1"),
      "utf8"
    );
    assert.doesNotMatch(installer, /vina|pdbqt|neglected-diseases|docking/i);
    assert.equal(fs.existsSync(path.join(__dirname, "..", "src", "docking")), false);
  });

  it("accepts CRLF PDBQT copies and still matches the published input hashes", () => {
    const src = path.join(__dirname, "..", "..", "boinc-server", "docking", "5U04_receptor.pdbqt");
    const lf = fs.readFileSync(src, "utf8").replace(/\r\n/g, "\n");
    const crlf = lf.replace(/\n/g, "\r\n");
    const hash = (text) => require("crypto").createHash("sha256").update(Buffer.from(text.replace(/\r\n/g, "\n"))).digest("hex");
    const job = JSON.parse(fs.readFileSync(path.join(__dirname, "..", "..", "boinc-server", "docking", "job.json"), "utf8"));
    assert.equal(hash(lf), job.receptor.sha256);
    assert.equal(hash(crlf), job.receptor.sha256);
    assert.notEqual(require("crypto").createHash("sha256").update(crlf).digest("hex"), job.receptor.sha256);
  });

  it("runs a real Vina unit twice and returns the same quorum hash", async () => {
    const unit = {
      unitId: "wu-vina",
      unitIndex: 1,
      researchCause: "neglected-diseases",
      seed: 1701,
      slice: sliceAt("neglected-diseases", 0),
    };
    const a = await runCause(unit, ctx());
    const b = await runCause(unit, ctx());
    assert.equal(a.researchCause, "neglected-diseases");
    assert.equal(a.engine.name, "AutoDock Vina");
    assert.equal(a.engine.cpu, 1);
    assert.equal(a.engine.exhaustiveness, 1);
    assert.ok(a.ligands.length >= 1);
    assert.equal(typeof a.ligands[0].affinityMilli, "number");
    assert.equal(a.sha256, b.sha256);
    assert.equal(hashResult(a), a.sha256);
    assert.notEqual(a.ligands[0].affinityMilli, 0);
  });
});
