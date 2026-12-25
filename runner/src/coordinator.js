"use strict";

const fs = require("fs");
const path = require("path");
const { Ledger } = require("./ledger");
const { hashResult } = require("./canonical");
const { hardwareProfile } = require("./hardware");
const { detectSandbox, startJob, readProgress } = require("./sandbox");
const { EXPERIMENT, defaultQueue, inputFor, presetName } = require("./workunits");

const POSTED_USD_PER_HOUR = 0.2;
const CRUNCHER_SHARE = 0.85;
const CREDIT_USD = 0.001;

class Coordinator {
  constructor(options) {
    this.dataDir = options.dataDir;
    this.scratchRoot = path.join(this.dataDir, "scratch");
    fs.mkdirSync(this.scratchRoot, { recursive: true });
    this.ledger = new Ledger(path.join(this.dataDir, "ledger.jsonl"));
    this.statePath = path.join(this.dataDir, "state.json");
    this.hardware = hardwareProfile();
    this.sandbox = detectSandbox();
    this.limits = {
      cpus: Number(process.env.PBD_CPUS || 1),
      memoryMb: Number(process.env.PBD_MEMORY_MB || 512),
      pidsLimit: Number(process.env.PBD_PIDS || 64),
    };
    this.paused = false;
    this.running = false;
    this.active = null;
    this.units = [];
    this.logs = [];
    this.loadOrSeed();
    if (this.ledger.entries.length === 0) {
      this.ledger.append("ledger_opened", {
        coordinator: "local-pilot",
        experimentId: EXPERIMENT.id,
        sandbox: this.sandbox.mode,
      });
      for (const unit of this.units) {
        this.ledger.append("unit_queued", {
          unitId: unit.unitId,
          experimentId: unit.experimentId,
        });
      }
    }
  }

  loadOrSeed() {
    if (fs.existsSync(this.statePath)) {
      const state = JSON.parse(fs.readFileSync(this.statePath, "utf8"));
      this.units = state.units || [];
      this.limits = { ...this.limits, ...(state.limits || {}) };
      for (const unit of this.units) {
        if (unit.status === "assigned") unit.status = "queued";
        if (unit.status === "verifying") unit.status = "unverified";
      }
      return;
    }
    const count = Number(process.env.PBD_QUEUE || (presetName() === "test" ? 1 : 3));
    this.units = defaultQueue(count);
    this.save();
  }

  save() {
    fs.writeFileSync(
      this.statePath,
      JSON.stringify({ units: this.units, limits: this.limits }, null, 2)
    );
  }

  unitById(id) {
    return this.units.find((u) => u.unitId === id);
  }

  nextAssignment() {
    const unverified = this.units.find((u) => u.status === "unverified");
    if (unverified) {
      return { unit: unverified, role: "verify", clientId: "local-verifier" };
    }
    const queued = this.units.find((u) => u.status === "queued");
    if (queued) {
      return { unit: queued, role: "compute", clientId: "local-runner" };
    }
    return null;
  }

  creditsFor(elapsedMs) {
    const hours = elapsedMs / 3600000;
    const researcherUsd = POSTED_USD_PER_HOUR * hours;
    const cruncherUsd = researcherUsd * CRUNCHER_SHARE;
    const credits = Math.round((cruncherUsd / CREDIT_USD) * 1000) / 1000;
    return {
      hours,
      researcherUsd: roundUsd(researcherUsd),
      cruncherUsd: roundUsd(cruncherUsd),
      platformUsd: roundUsd(researcherUsd - cruncherUsd),
      credits,
    };
  }

  async tick() {
    if (this.running || this.paused) return;
    const assignment = this.nextAssignment();
    if (!assignment) return;
    this.running = true;
    try {
      await this.execute(assignment);
    } finally {
      this.running = false;
      this.active = null;
      this.save();
    }
  }

  async execute(assignment) {
    const { unit, role, clientId } = assignment;
    const startedAt = Date.now();
    unit.status = role === "verify" ? "verifying" : "assigned";
    this.ledger.append("unit_assigned", {
      unitId: unit.unitId,
      role,
      clientId,
      sandbox: this.sandbox.mode,
    });
    this.save();

    const scratchDir = path.join(
      this.scratchRoot,
      unit.unitId + "-" + role + "-" + startedAt
    );
    const timeoutMs = Math.max(unit.timeoutMs, 15000);
    const { handle, sandbox } = startJob({
      scratchDir,
      input: inputFor(unit),
      sandbox: this.sandbox,
      limits: { ...this.limits, timeoutMs },
    });
    this.sandbox = sandbox.mode ? sandbox : this.sandbox;
    this.active = {
      unitId: unit.unitId,
      experimentName: unit.experimentName,
      role,
      clientId,
      pid: handle.pid,
      containerName: handle.containerName,
      scratchDir,
      startedAt,
      pausedAccumMs: 0,
      pauseStartedAt: null,
      handle,
    };
    this.pushLog(
      "Assigned " + unit.unitId + " (" + role + ") pid=" + handle.pid + " mode=" + handle.mode
    );

    const result = await handle.wait();
    const elapsedMs = this.activeElapsed();
    const output = result.output;
    const computedHash = output ? hashResult(output) : null;
    const claimed = output && output.sha256;
    const hashOk = Boolean(computedHash && claimed && computedHash === claimed);

    const record = {
      clientId,
      role,
      elapsedMs,
      pid: handle.pid,
      sandbox: handle.mode,
      sha256: computedHash,
      claimedSha256: claimed || null,
      hashOk,
      exitCode: result.code,
      timedOut: result.timedOut,
    };

    if (role === "compute") unit.compute = record;
    else unit.verify = record;

    if (!hashOk || result.code !== 0) {
      unit.status = "quarantined";
      this.ledger.append("unit_returned", {
        unitId: unit.unitId,
        role,
        clientId,
        status: "rejected",
        sha256: computedHash,
        exitCode: result.code,
      });
      this.ledger.append("unit_quarantined", {
        unitId: unit.unitId,
        reason: result.timedOut ? "timeout" : "hash_or_exit_failure",
      });
      this.pushLog(unit.unitId + " quarantined after " + role);
      return;
    }

    this.ledger.append("unit_returned", {
      unitId: unit.unitId,
      role,
      clientId,
      status: "unverified",
      sha256: computedHash,
      elapsedMs,
    });

    if (role === "compute") {
      unit.status = "unverified";
      unit.sha256 = computedHash;
      this.pushLog(unit.unitId + " returned unverified " + computedHash.slice(0, 12));
      return;
    }

    const match = unit.compute && unit.compute.sha256 === computedHash;
    if (!match) {
      unit.status = "quarantined";
      this.ledger.append("unit_mismatch", {
        unitId: unit.unitId,
        computeSha256: unit.compute && unit.compute.sha256,
        verifySha256: computedHash,
      });
      this.ledger.append("unit_quarantined", {
        unitId: unit.unitId,
        reason: "duplicate_mismatch",
      });
      this.pushLog(unit.unitId + " hash mismatch; quarantined");
      return;
    }

    unit.status = "verified";
    unit.sha256 = computedHash;
    this.ledger.append("unit_verified", {
      unitId: unit.unitId,
      sha256: computedHash,
      computeClient: unit.compute.clientId,
      verifyClient: clientId,
    });

    for (const pass of [unit.compute, unit.verify]) {
      const pay = this.creditsFor(pass.elapsedMs);
      this.ledger.append("credit_granted", {
        unitId: unit.unitId,
        role: pass.role,
        clientId: pass.clientId,
        credits: pay.credits,
        usd: pay.cruncherUsd,
        researcherUsd: pay.researcherUsd,
        platformUsd: pay.platformUsd,
        sha256: computedHash,
        simulated: true,
        phase: 1,
      });
    }
    this.pushLog(unit.unitId + " verified " + computedHash);
  }

  activeElapsed() {
    if (!this.active) return 0;
    const now = Date.now();
    let paused = this.active.pausedAccumMs;
    if (this.active.pauseStartedAt) paused += now - this.active.pauseStartedAt;
    return Math.max(0, now - this.active.startedAt - paused);
  }

  pause() {
    this.paused = true;
    if (this.active && this.active.handle) {
      this.active.handle.pause();
      this.active.pauseStartedAt = Date.now();
      this.ledger.append("runner_paused", {
        unitId: this.active.unitId,
        pid: this.active.pid,
      });
    }
    this.pushLog("Paused");
  }

  resume() {
    this.paused = false;
    if (this.active && this.active.handle) {
      if (this.active.pauseStartedAt) {
        this.active.pausedAccumMs += Date.now() - this.active.pauseStartedAt;
        this.active.pauseStartedAt = null;
      }
      this.active.handle.resume();
      this.ledger.append("runner_resumed", {
        unitId: this.active.unitId,
        pid: this.active.pid,
      });
    }
    this.pushLog("Resumed");
  }

  setLimits(next) {
    if (next.cpus != null) this.limits.cpus = Math.max(0.1, Number(next.cpus));
    if (next.memoryMb != null) this.limits.memoryMb = Math.max(64, Number(next.memoryMb));
    this.save();
    this.ledger.append("limits_updated", { ...this.limits });
  }

  pushLog(line) {
    this.logs.push({ t: Date.now(), line });
    if (this.logs.length > 200) this.logs.shift();
  }

  balances() {
    let credits = 0;
    let usd = 0;
    for (const entry of this.ledger.entries) {
      if (entry.type === "credit_granted") {
        credits += Number(entry.payload.credits || 0);
        usd += Number(entry.payload.usd || 0);
      }
    }
    return {
      credits: Math.round(credits * 1000) / 1000,
      usd: roundUsd(usd),
      postedUsdPerHour: POSTED_USD_PER_HOUR,
      cruncherShare: CRUNCHER_SHARE,
      creditUsd: CREDIT_USD,
      simulated: true,
    };
  }

  status() {
    const progress = this.active ? readProgress(this.active.scratchDir) : null;
    const handleLogs = this.active && this.active.handle ? this.active.handle.logs : [];
    return {
      experiment: EXPERIMENT,
      hardware: this.hardware,
      sandbox: this.sandbox,
      limits: this.limits,
      paused: this.paused,
      preset: presetName(),
      balances: this.balances(),
      active: this.active
        ? {
            unitId: this.active.unitId,
            experimentName: this.active.experimentName,
            role: this.active.role,
            clientId: this.active.clientId,
            pid: this.active.handle.pid || this.active.pid,
            containerName: this.active.containerName,
            elapsedMs: this.activeElapsed(),
            paused: this.paused,
            progress,
            logs: handleLogs.slice(-80),
          }
        : null,
      units: this.units.map((u) => ({
        unitId: u.unitId,
        experimentName: u.experimentName,
        status: u.status,
        sha256: u.sha256,
        compute: u.compute,
        verify: u.verify,
      })),
      ledger: this.ledger.entries.slice(-100),
      ledgerLength: this.ledger.entries.length,
      ledgerTip: this.ledger.lastHash(),
      coordinatorLogs: this.logs.slice(-40),
    };
  }
}

function roundUsd(n) {
  return Math.round(n * 1e6) / 1e6;
}

module.exports = { Coordinator, POSTED_USD_PER_HOUR, CRUNCHER_SHARE };
