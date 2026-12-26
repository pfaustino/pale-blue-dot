"use strict";

const fs = require("fs");
const path = require("path");
const { Ledger } = require("./ledger");
const { hashResult } = require("./canonical");
const { hardwareProfile } = require("./hardware");
const { detectSandbox, startJob, readProgress } = require("./sandbox");
const {
  EXPERIMENT,
  RESEARCH_CAUSES,
  DEFAULT_CAUSE_ID,
  defaultQueue,
  inputFor,
  presetName,
  makeFreshUnits,
  normalizeCause,
  decorateUnit,
  causeById,
} = require("./workunits");
const { detectGpus, primaryGpu } = require("./gpu");
const { sliceAt, catalogSize, slicesFor } = require("./catalog");
const { normalizePreference, selectComputeLane, isGpuLane, cpuLane } = require("./lanes");

const POSTED_USD_PER_HOUR = 0.2;
const CRUNCHER_SHARE = 0.85;
const CREDIT_USD = 0.001;
const WEBGPU_TTL_MS = 4000;

class BrowserHandle {
  constructor() {
    this.mode = "webgpu";
    this.pid = null;
    this.containerName = null;
    this.logs = [];
    this.paused = false;
    this.progress = {
      completedSteps: 0,
      totalSteps: 0,
      percent: 0,
      paused: false,
    };
    this._done = new Promise((resolve) => {
      this._resolve = resolve;
    });
    this.exitCode = null;
  }

  appendLog(line) {
    this.logs.push({ t: Date.now(), line: String(line) });
    if (this.logs.length > 400) this.logs.shift();
  }

  pause() {
    this.paused = true;
    this.progress.paused = true;
  }

  resume() {
    this.paused = false;
    this.progress.paused = false;
  }

  stop() {
    this.finish(1, null);
  }

  wait() {
    return this._done;
  }

  finish(code, output) {
    if (this.exitCode != null) return;
    this.exitCode = code;
    this._resolve({ code, timedOut: false, output, logs: this.logs });
  }
}

class Coordinator {
  constructor(options) {
    this.dataDir = options.dataDir;
    this.scratchRoot = path.join(this.dataDir, "scratch");
    fs.mkdirSync(this.scratchRoot, { recursive: true });
    this.recoverCorrupt = Boolean(options.recoverCorrupt);
    this.recoveryNotice = null;
    this.logs = [];
    this.ledgerPath = path.join(this.dataDir, "ledger.jsonl");
    this.statePath = path.join(this.dataDir, "state.json");
    this.ledger = this.openLedger();
    this.hardware = hardwareProfile();
    this.sandbox = detectSandbox();
    this.gpus = detectGpus();
    this.gpu = primaryGpu(this.gpus);
    this.limits = {
      cpus: Number(process.env.PBD_CPUS || 1),
      memoryMb: Number(process.env.PBD_MEMORY_MB || 512),
      pidsLimit: Number(process.env.PBD_PIDS || 64),
    };
    this.preference = normalizePreference(process.env.PBD_COMPUTE_LANE || "auto");
    this.researchCause = normalizeCause(process.env.PBD_RESEARCH_CAUSE || DEFAULT_CAUSE_ID);
    this.continuous = process.env.PBD_CONTINUOUS === "0" ? false : true;
    this.webgpu = { available: false, adapterName: null, lastSeen: 0 };
    this.paused = false;
    this.running = false;
    this.active = null;
    this.units = [];
    this.causeCursors = {};
    this.catalogComplete = {};
    this.loadOrSeed();
    if (this.ledger.entries.length === 0) {
      this.ledger.append("ledger_opened", {
        coordinator: "local-pilot",
        experimentId: EXPERIMENT.id,
        sandbox: this.sandbox.mode,
        gpuName: this.gpu && this.gpu.name,
      });
      if (this.recoveryNotice) {
        this.ledger.append("ledger_recovered", {
          backup: this.recoveryNotice.backup,
          reason: this.recoveryNotice.reason,
        });
      }
      for (const unit of this.units) {
        this.ledger.append("unit_queued", {
          unitId: unit.unitId,
          experimentId: unit.experimentId,
          researchCause: unit.researchCause,
          researchLabel: unit.researchLabel,
          studyTitle: unit.studyTitle,
        });
      }
    }
    this._gpuTimer = setInterval(() => this.refreshGpu(), 1500);
    if (this._gpuTimer.unref) this._gpuTimer.unref();
  }

  refreshGpu() {
    this.gpus = detectGpus();
    this.gpu = primaryGpu(this.gpus);
  }

  webgpuReady() {
    return Boolean(this.webgpu.available && Date.now() - this.webgpu.lastSeen < WEBGPU_TTL_MS);
  }

  laneState() {
    return selectComputeLane({
      preference: this.preference,
      dockerAvailable: Boolean(this.sandbox.docker),
      dockerGpuAvailable: Boolean(this.sandbox.dockerGpu),
      webgpuAvailable: this.webgpuReady(),
    });
  }

  openLedger() {
    try {
      return new Ledger(this.ledgerPath);
    } catch (err) {
      if (!this.recoverCorrupt) throw err;
      return this.recoverLedger(err);
    }
  }

  recoverLedger(err) {
    const stamp = new Date().toISOString().replace(/[:.]/g, "-");
    const backupName = "ledger.corrupt-" + stamp + ".jsonl";
    const backupPath = path.join(this.dataDir, backupName);
    if (fs.existsSync(this.ledgerPath)) {
      fs.renameSync(this.ledgerPath, backupPath);
    }
    if (fs.existsSync(this.statePath)) {
      fs.renameSync(this.statePath, path.join(this.dataDir, "state.corrupt-" + stamp + ".json"));
    }
    this.recoveryNotice = {
      backup: backupName,
      reason: err && err.message ? err.message : String(err),
      message:
        "Previous ledger failed validation and was backed up as " +
        backupName +
        ". A fresh ledger was started.",
    };
    this.pushLog(this.recoveryNotice.message);
    return new Ledger(this.ledgerPath);
  }

  loadOrSeed() {
    if (fs.existsSync(this.statePath)) {
      let state;
      try {
        state = JSON.parse(fs.readFileSync(this.statePath, "utf8"));
      } catch (err) {
        if (!this.recoverCorrupt) throw err;
        const stamp = new Date().toISOString().replace(/[:.]/g, "-");
        fs.renameSync(this.statePath, path.join(this.dataDir, "state.corrupt-" + stamp + ".json"));
        state = null;
      }
      if (state) {
        this.units = state.units || [];
        this.limits = { ...this.limits, ...(state.limits || {}) };
        if (state.preference) this.preference = normalizePreference(state.preference);
        if (state.researchCause) this.researchCause = normalizeCause(state.researchCause);
        if (typeof state.continuous === "boolean") this.continuous = state.continuous;
        if (process.env.PBD_CONTINUOUS === "0") this.continuous = false;
        if (process.env.PBD_CONTINUOUS === "1") this.continuous = true;
        this.units = this.units.map((unit) => decorateUnit(unit));
        this.causeCursors = state.causeCursors || {};
        this.catalogComplete = state.catalogComplete || {};
        for (const unit of this.units) {
          if (unit.status === "assigned") unit.status = "queued";
          if (unit.status === "verifying") unit.status = "unverified";
        }
        this.ensureSlices();
        return;
      }
    }
    const count = Number(process.env.PBD_QUEUE || (presetName() === "test" ? 1 : 3));
    this.units = defaultQueue(count, this.researchCause);
    this.ensureSlices();
    this.save();
  }

  ensureSlices() {
    const seen = {};
    for (const unit of this.units) {
      const cause = unit.researchCause || DEFAULT_CAUSE_ID;
      if (unit.slice && unit.slice.id) {
        seen[cause] = Math.max(seen[cause] || 0, (unit.slice.index || 0) + 1);
        continue;
      }
      const index = seen[cause] || 0;
      const slice = sliceAt(cause, index);
      if (!slice) {
        this.catalogComplete[cause] = true;
        continue;
      }
      unit.slice = slice;
      unit.inputLabel = unit.inputLabel || slice.progress;
      seen[cause] = index + 1;
    }
    for (const cause of Object.keys(seen)) {
      this.causeCursors[cause] = Math.max(this.causeCursors[cause] || 0, seen[cause]);
      this.catalogComplete[cause] = this.causeCursors[cause] >= catalogSize(cause);
    }
  }

  nextSlice(causeId) {
    const cause = causeId || this.researchCause;
    const index = this.causeCursors[cause] || 0;
    const slice = sliceAt(cause, index);
    if (!slice) {
      this.catalogComplete[cause] = true;
      return null;
    }
    this.causeCursors[cause] = index + 1;
    this.catalogComplete[cause] = this.causeCursors[cause] >= catalogSize(cause);
    return slice;
  }

  save() {
    const tmp = this.statePath + ".tmp";
    fs.writeFileSync(
      tmp,
      JSON.stringify(
        {
          units: this.units,
          limits: this.limits,
          preference: this.preference,
          researchCause: this.researchCause,
          continuous: this.continuous,
          causeCursors: this.causeCursors,
          catalogComplete: this.catalogComplete,
        },
        null,
        2
      )
    );
    fs.renameSync(tmp, this.statePath);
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
    const hours = Math.max(0, Number(elapsedMs) || 0) / 3600000;
    const researcherUsd = POSTED_USD_PER_HOUR * hours;
    const cruncherUsd = researcherUsd * CRUNCHER_SHARE;
    const credits = cruncherUsd / CREDIT_USD;
    return {
      hours,
      researcherUsd: roundUsd(researcherUsd),
      cruncherUsd: roundUsd(cruncherUsd),
      platformUsd: roundUsd(researcherUsd - cruncherUsd),
      credits: roundUsd(credits),
    };
  }

  creditKey(unit) {
    const sliceKey =
      (unit.slice && (unit.slice.id || unit.slice.progress)) ||
      unit.inputLabel ||
      unit.unitId;
    return [unit.researchCause || DEFAULT_CAUSE_ID, sliceKey, unit.sha256 || ""].join("|");
  }

  alreadyCredited(unit) {
    const key = this.creditKey(unit);
    return this.units.some(
      (other) =>
        other !== unit &&
        other.status === "verified" &&
        other.creditKey === key &&
        Number(other.creditedUsd || 0) > 0
    );
  }

  queueUnits(count) {
    const n = Math.max(1, Math.min(50, Number(count) || 3));
    const fresh = [];
    for (let i = 0; i < n; i++) {
      const slice = this.nextSlice(this.researchCause);
      if (!slice) break;
      const unit = makeFreshUnits(this.units.concat(fresh), 1, this.researchCause)[0];
      unit.slice = slice;
      unit.inputLabel = slice.progress;
      fresh.push(unit);
    }
    if (!fresh.length) {
      const total = catalogSize(this.researchCause);
      this.catalogComplete[this.researchCause] = true;
      this.pushLog("Catalog complete: " + total + "/" + total + " slices processed");
      this.save();
      return [];
    }
    for (const unit of fresh) {
      this.units.push(unit);
      this.ledger.append("unit_queued", {
        unitId: unit.unitId,
        experimentId: unit.experimentId,
        seed: unit.seed,
        researchCause: unit.researchCause,
        researchLabel: unit.researchLabel,
        studyTitle: unit.studyTitle,
        slice: unit.slice,
      });
    }
    this.save();
    this.pushLog("Queued " + fresh.map((u) => u.unitId + " " + u.slice.progress).join(", "));
    return fresh;
  }

  setContinuous(enabled) {
    this.continuous = Boolean(enabled);
    this.save();
    this.ledger.append("continuous_updated", { continuous: this.continuous });
  }

  setResearchCause(causeId) {
    this.researchCause = normalizeCause(causeId);
    this.save();
    const cause = causeById(this.researchCause);
    this.ledger.append("research_cause_updated", {
      researchCause: cause.id,
      researchLabel: cause.cause,
      studyTitle: cause.studyTitle,
    });
    this.pushLog("Research cause set to " + cause.cause);
  }

  queueDrained() {
    return this.units.length > 0 && this.units.every((u) => u.status === "verified" || u.status === "quarantined");
  }

  async tick() {
    if (this.running || this.paused) return;
    let assignment = this.nextAssignment();
    if (!assignment && this.continuous) {
      if (this.catalogComplete[this.researchCause]) {
        return;
      }
      this.queueUnits(1);
      assignment = this.nextAssignment();
    }
    if (!assignment) return;
    const lane = this.laneFor(assignment.role);
    if (!lane) return;
    this.running = true;
    try {
      await this.execute(assignment, lane);
    } finally {
      this.running = false;
      this.active = null;
      this.save();
    }
  }

  laneFor(role) {
    if (role === "verify") {
      return cpuLane(Boolean(this.sandbox.docker));
    }
    const selected = this.laneState();
    // Real-data workloads run on the local CPU path; GPU lanes fall back seamlessly.
    return selected.lane || cpuLane(Boolean(this.sandbox.docker));
  }

  async execute(assignment, computeLane) {
    const { unit, role, clientId } = assignment;
    const startedAt = Date.now();
    unit.status = role === "verify" ? "verifying" : "assigned";
    const gpuName = isGpuLane(computeLane)
      ? (this.gpu && this.gpu.name) || this.webgpu.adapterName || null
      : null;
    this.ledger.append("unit_assigned", {
      unitId: unit.unitId,
      role,
      clientId,
      sandbox: this.sandbox.mode,
      computeLane,
      gpuName,
      researchCause: unit.researchCause || DEFAULT_CAUSE_ID,
      researchLabel: unit.researchLabel || causeById(DEFAULT_CAUSE_ID).cause,
    });
    this.save();

    const timeoutMs = Math.max(unit.timeoutMs || 0, 180000);
    if (computeLane === "webgpu" || computeLane === "docker-gpu") {
      computeLane = cpuLane(Boolean(this.sandbox.docker));
    }
    const scratchDir = path.join(
      this.scratchRoot,
      unit.unitId + "-" + role + "-" + startedAt
    );
    fs.mkdirSync(scratchDir, { recursive: true });
    const input = {
      ...inputFor(unit),
      dataDir: this.dataDir,
      offline: process.env.PBD_OFFLINE === "1",
    };
    fs.writeFileSync(path.join(scratchDir, "input.json"), JSON.stringify(input, null, 2));
    fs.writeFileSync(path.join(scratchDir, "control.json"), JSON.stringify({ paused: false, stop: false }));
    const started = startJob({
      scratchDir,
      input,
      sandbox: { mode: "local", docker: false },
      limits: { ...this.limits, timeoutMs },
      computeLane: "local-cpu",
      dataDir: this.dataDir,
      science: true,
    });
    const handle = started.handle;
    computeLane = "local-cpu";
    this.active = this.active || {};
    this.active.scratchDir = scratchDir;

    this.active = {
      unitId: unit.unitId,
      experimentName: unit.experimentName,
      role,
      clientId,
      computeLane,
      gpuName,
      pid: handle.pid,
      containerName: handle.containerName,
      scratchDir: this.active && this.active.scratchDir,
      startedAt,
      pausedAccumMs: 0,
      pauseStartedAt: this.paused ? Date.now() : null,
      handle,
      input: inputFor(unit),
    };
    if (this.paused) handle.pause();
    this.pushLog(
      "Assigned " +
        unit.unitId +
        " (" +
        role +
        ") lane=" +
        computeLane +
        " pid=" +
        handle.pid
    );

    const result = await handle.wait();
    if (handle._timeout) clearTimeout(handle._timeout);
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
      computeLane,
      gpuName,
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
        computeLane,
        gpuName,
        exitCode: result.code,
      });
      this.ledger.append("unit_quarantined", {
        unitId: unit.unitId,
        reason: result.timedOut ? "timeout" : "hash_or_exit_failure",
        computeLane,
        gpuName,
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
      computeLane,
      gpuName,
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
        computeLane: unit.compute && unit.compute.computeLane,
        verifyLane: computeLane,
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
      computeLane: unit.compute.computeLane,
      verifyLane: computeLane,
      gpuName: unit.compute.gpuName,
      researchCause: unit.researchCause || DEFAULT_CAUSE_ID,
      researchLabel: unit.researchLabel || causeById(DEFAULT_CAUSE_ID).cause,
    });

    const duplicate = this.alreadyCredited(unit);
    const computeMs = unit.compute && unit.compute.elapsedMs ? unit.compute.elapsedMs : 0;
    const pay = duplicate ? this.creditsFor(0) : this.creditsFor(computeMs);
    unit.creditKey = this.creditKey(unit);
    unit.creditedUsd = pay.cruncherUsd;
    unit.creditedComputeMs = duplicate ? 0 : computeMs;
    this.ledger.append("credit_granted", {
      unitId: unit.unitId,
      role: "compute",
      clientId: unit.compute.clientId,
      credits: pay.credits,
      usd: pay.cruncherUsd,
      researcherUsd: pay.researcherUsd,
      platformUsd: pay.platformUsd,
      computeDurationMs: duplicate ? 0 : computeMs,
      duplicateSlice: duplicate,
      creditKey: unit.creditKey,
      sha256: computedHash,
      computeLane: unit.compute.computeLane,
      gpuName: unit.compute.gpuName,
      simulated: true,
      realUsd: 0,
      phase: 1,
    });
    this.pushLog(unit.unitId + " verified " + computedHash);
    this.saveResult(unit, result.output);
  }

  saveResult(unit, output) {
    if (!output) return;
    const dir = path.join(this.dataDir, "results");
    fs.mkdirSync(dir, { recursive: true });
    const file = path.join(dir, unit.unitId + ".json");
    const tmp = file + ".tmp";
    fs.writeFileSync(tmp, JSON.stringify(output, null, 2));
    fs.renameSync(tmp, file);
    unit.resultSummary = output.summary || null;
    unit.inputLabel = output.inputLabel || null;
    unit.resultPath = file;
  }

  readResult(unitId) {
    const file = path.join(this.dataDir, "results", unitId + ".json");
    if (!fs.existsSync(file)) return null;
    return JSON.parse(fs.readFileSync(file, "utf8"));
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
        computeLane: this.active.computeLane,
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
        computeLane: this.active.computeLane,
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

  setPreference(preference) {
    this.preference = normalizePreference(preference);
    this.save();
    this.ledger.append("compute_lane_updated", {
      preference: this.preference,
      lane: this.laneState().lane,
    });
  }

  noteWebgpu(info) {
    this.webgpu = {
      available: Boolean(info && info.available),
      adapterName: (info && info.adapterName) || null,
      lastSeen: Date.now(),
    };
  }

  workUnitPayload(unitId) {
    const unit = this.unitById(unitId);
    if (!unit) return null;
    return {
      unitId: unit.unitId,
      status: unit.status,
      role: this.active && this.active.unitId === unitId ? this.active.role : null,
      computeLane: this.active && this.active.unitId === unitId ? this.active.computeLane : null,
      paused: this.paused,
      input: inputFor(unit),
    };
  }

  updateWebgpuProgress(unitId, progress) {
    if (!this.active || this.active.unitId !== unitId || this.active.computeLane !== "webgpu") {
      return false;
    }
    this.active.handle.progress = {
      completedSteps: Number(progress.completedSteps || 0),
      totalSteps: Number(progress.totalSteps || 0),
      percent: Number(progress.percent || 0),
      paused: this.paused,
    };
    this.active.handle.appendLog(
      JSON.stringify({
        event: progress.error ? "error" : progress.note ? "attached" : "progress",
        completedSteps: this.active.handle.progress.completedSteps,
        totalSteps: this.active.handle.progress.totalSteps,
        percent: this.active.handle.progress.percent,
        note: progress.note || undefined,
        error: progress.error || undefined,
      })
    );
    return true;
  }

  submitWebgpuResult(unitId, body) {
    if (!this.active || this.active.unitId !== unitId || this.active.computeLane !== "webgpu") {
      return { ok: false, error: "no active webgpu unit" };
    }
    if (body.role && body.role !== this.active.role) {
      return { ok: false, error: "role mismatch" };
    }
    if (body.gpuName) this.active.gpuName = body.gpuName;
    if (body.error) {
      this.active.handle.appendLog(
        JSON.stringify({ event: "error", error: String(body.error), lane: "webgpu" })
      );
      this.active.handle.finish(1, null);
      return { ok: true };
    }
    this.active.handle.appendLog(
      JSON.stringify({ event: "done", sha256: body.output && body.output.sha256, lane: "webgpu" })
    );
    this.active.handle.finish(0, body.output || null);
    return { ok: true };
  }

  pushLog(line) {
    this.logs.push({ t: Date.now(), line });
    if (this.logs.length > 200) this.logs.shift();
  }

  balances() {
    const seen = new Set();
    let uniqueSlices = 0;
    let computeMs = 0;
    for (const unit of this.units) {
      if (unit.status !== "verified" || !unit.compute) continue;
      const key = unit.creditKey || this.creditKey(unit);
      if (seen.has(key)) continue;
      seen.add(key);
      uniqueSlices += 1;
      computeMs += Number(unit.compute.elapsedMs || 0);
    }
    const pay = this.creditsFor(computeMs);
    return {
      credits: pay.credits,
      usd: pay.cruncherUsd,
      estimatedPaidTierUsd: pay.cruncherUsd,
      realUsd: 0,
      verifiedUniqueSlices: uniqueSlices,
      verifiedComputeMs: computeMs,
      postedUsdPerHour: POSTED_USD_PER_HOUR,
      cruncherShare: CRUNCHER_SHARE,
      paidTierUsdPerHour: POSTED_USD_PER_HOUR * CRUNCHER_SHARE,
      creditUsd: CREDIT_USD,
      simulated: true,
    };
  }

  status() {
    const handle = this.active && this.active.handle;
    const progress =
      handle && handle.progress
        ? handle.progress
        : this.active && this.active.scratchDir
          ? readProgress(this.active.scratchDir)
          : null;
    const handleLogs = handle ? handle.logs : [];
    const lane = this.laneState();
    return {
      experiment: EXPERIMENT,
      hardware: this.hardware,
      gpu: this.gpu,
      gpus: this.gpus,
      sandbox: this.sandbox,
      limits: this.limits,
      paused: this.paused,
      continuous: this.continuous,
      queueDrained: this.queueDrained(),
      preset: presetName(),
      computeLane: {
        preference: this.preference,
        active: this.active ? this.active.computeLane : lane.lane,
        selected: lane,
        webgpu: this.webgpuReady(),
        dockerGpu: Boolean(this.sandbox.dockerGpu),
      },
      balances: this.balances(),
      active: this.active
        ? {
            unitId: this.active.unitId,
            experimentName: this.active.experimentName,
            researchCause: (this.unitById(this.active.unitId) || {}).researchCause || DEFAULT_CAUSE_ID,
            researchLabel:
              (this.unitById(this.active.unitId) || {}).researchLabel ||
              causeById(DEFAULT_CAUSE_ID).cause,
            studyTitle:
              (this.unitById(this.active.unitId) || {}).studyTitle ||
              causeById(DEFAULT_CAUSE_ID).studyTitle,
            workload:
              (this.unitById(this.active.unitId) || {}).workload ||
              causeById(DEFAULT_CAUSE_ID).studyTitle,
            dataset: (this.unitById(this.active.unitId) || {}).dataset || causeById(this.researchCause).dataset,
            license: (this.unitById(this.active.unitId) || {}).license || causeById(this.researchCause).license,
            inputLabel: (this.unitById(this.active.unitId) || {}).inputLabel || null,
            sliceProgress: ((this.unitById(this.active.unitId) || {}).slice || {}).progress || null,
            resultSummary: (this.unitById(this.active.unitId) || {}).resultSummary || null,
            role: this.active.role,
            clientId: this.active.clientId,
            computeLane: this.active.computeLane,
            gpuName: this.active.gpuName,
            pid: (handle && handle.pid) || this.active.pid,
            containerName: this.active.containerName,
            elapsedMs: this.activeElapsed(),
            paused: this.paused,
            progress,
            logs: handleLogs.slice(-80),
          }
        : null,
      researchCause: this.researchCause,
      researchCauses: RESEARCH_CAUSES,
      causeCursors: this.causeCursors,
      catalogComplete: this.catalogComplete,
      catalogProgress: this.catalogComplete[this.researchCause]
        ? "Catalog complete: " + catalogSize(this.researchCause) + "/" + catalogSize(this.researchCause) + " slices processed"
        : "Slice " + ((this.causeCursors[this.researchCause] || 0)) + " of " + catalogSize(this.researchCause) + " assigned",
      catalogs: RESEARCH_CAUSES.map((cause) => ({
        id: cause.id,
        cause: cause.cause,
        size: catalogSize(cause.id),
        slices: slicesFor(cause.id).map((slice) => ({
          index: slice.index,
          id: slice.id,
          label: slice.label,
          progress: slice.progress,
        })),
      })),
      units: this.units.map((u) => {
        const decorated = decorateUnit(u);
        return {
          unitId: decorated.unitId,
          experimentName: decorated.experimentName,
          researchCause: decorated.researchCause,
          researchLabel: decorated.researchLabel,
          studyTitle: decorated.studyTitle,
          dataset: decorated.dataset || causeById(decorated.researchCause).dataset,
          license: decorated.license || causeById(decorated.researchCause).license,
          inputLabel: decorated.inputLabel || null,
          slice: decorated.slice || null,
          sliceProgress: decorated.slice ? decorated.slice.progress : null,
          resultSummary: decorated.resultSummary || null,
          status: decorated.status,
          sha256: decorated.sha256,
          compute: decorated.compute,
          verify: decorated.verify,
        };
      }),
      ledger: this.ledger.entries.slice(-100),
      ledgerLength: this.ledger.entries.length,
      ledgerTip: this.ledger.lastHash(),
      coordinatorLogs: this.logs.slice(-40),
      recoveryNotice: this.recoveryNotice,
    };
  }
}

function roundUsd(n) {
  return Math.round(n * 1e6) / 1e6;
}

module.exports = { Coordinator, POSTED_USD_PER_HOUR, CRUNCHER_SHARE };
