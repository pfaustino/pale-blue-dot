"use strict";

const fs = require("fs");
const path = require("path");
const { Ledger } = require("./ledger");
const { hashResult } = require("./canonical");
const { hardwareProfile } = require("./hardware");
const { detectSandbox, startJob, readProgress } = require("./sandbox");
const { ensureWorkloadBundle, requestWork, reportResult, WAITING } = require("./boinc");
const workunits = require("./workunits");
const {
  EXPERIMENT,
  defaultQueue,
  inputFor,
  presetName,
  makeFreshUnits,
  normalizeCause,
  decorateUnit,
  causeById,
} = workunits;
const { detectGpus, primaryGpu } = require("./gpu");
const { sliceAt, catalogSize, slicesFor, expansionSlices, tierLabel, maxTier, recordsSpec, unitMission } = require("./catalog");
const { loadProjectFile } = require("./project");
const { getDataset } = require("./datasets");
const datasetCache = require("./dataset-cache");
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
    this.researchCause = process.env.PBD_RESEARCH_CAUSE || "";
    this.continuous = process.env.PBD_CONTINUOUS === "0" ? false : true;
    this.webgpu = { available: false, adapterName: null, lastSeen: 0 };
    this.paused = false;
    this.running = false;
    this.active = null;
    this.units = [];
    this.causeCursors = {};
    this.catalogComplete = {};
    this.causeTiers = {};
    this.expandedSlices = {};
    this.boincWaiting = false;
    this.boincError = null;
    this.workloadRunner = null;
    this.bootstrapProjectSync();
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

  bootstrapProjectSync() {
    const cached = path.join(this.dataDir, "projects", "pale-blue-dot", "project.json");
    if (fs.existsSync(cached)) {
      loadProjectFile(cached);
      this.projectDir = path.dirname(cached);
      this.projectReady = true;
      if (!this.researchCause) this.researchCause = normalizeCause(process.env.PBD_RESEARCH_CAUSE || workunits.DEFAULT_CAUSE_ID);
      return;
    }
    if (process.env.PBD_OFFLINE === "1" && !process.env.PBD_BOINC_SERVER_URL) {
      const packPath = path.join(__dirname, "..", "..", "boinc-server", "pack.js");
      if (!fs.existsSync(packPath)) return;
      const { pack } = require(packPath);
      const packedDir = path.join(this.dataDir, "boinc-cache");
      const packed = pack(packedDir);
      const projectDir = path.join(this.dataDir, "projects", "pale-blue-dot");
      fs.mkdirSync(projectDir, { recursive: true });
      const { extractWorkloadBundle } = require("./boinc");
      extractWorkloadBundle(packed.bundlePath, projectDir);
      loadProjectFile(path.join(projectDir, "project.json"));
      this.projectDir = projectDir;
      this.workloadRunner = path.join(projectDir, "workloads", "run-unit.js");
      this.projectReady = true;
      if (!this.researchCause) this.researchCause = normalizeCause(process.env.PBD_RESEARCH_CAUSE || workunits.DEFAULT_CAUSE_ID);
    }
  }

  loadOrSeed() {
    if (!require("./project").currentProject()) {
      this.units = [];
      return;
    }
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
        this.causeTiers = state.causeTiers || {};
        this.expandedSlices = state.expandedSlices || {};
        for (const unit of this.units) {
          if (unit.status === "assigned") unit.status = "queued";
          if (unit.status === "verifying") unit.status = "unverified";
        }
        this.ensureSlices();
        this.save();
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
      const cause = unit.researchCause || workunits.DEFAULT_CAUSE_ID;
      if (unit.slice && unit.slice.id) {
        seen[cause] = Math.max(seen[cause] || 0, (unit.slice.index || 0) + 1);
        continue;
      }
      const index = seen[cause] || 0;
      const slice = sliceAt(cause, index);
      if (!slice) {
        this.refreshCatalogComplete(cause);
        continue;
      }
      unit.slice = slice;
      unit.inputLabel = unit.inputLabel || slice.progress;
      seen[cause] = index + 1;
    }
    for (const cause of Object.keys(seen)) {
      this.causeCursors[cause] = Math.max(this.causeCursors[cause] || 0, seen[cause]);
      this.refreshCatalogComplete(cause);
    }
  }

  verifiedSliceIds(causeId) {
    const cause = causeId || this.researchCause;
    return new Set(
      this.units
        .filter((unit) => (unit.researchCause || workunits.DEFAULT_CAUSE_ID) === cause && unit.status === "verified" && unit.slice && unit.slice.id && fs.existsSync(path.join(this.dataDir, "results", unit.unitId + ".json")))
        .map((unit) => unit.slice.id)
    );
  }

  verifiedCount(causeId) {
    const verified = this.verifiedSliceIds(causeId);
    return this.activeSlices(causeId).filter((slice) => verified.has(slice.id)).length;
  }

  catalogFinished(causeId) {
    const catalog = this.activeSlices(causeId);
    return catalog.length > 0 && this.verifiedCount(causeId) >= catalog.length;
  }

  refreshCatalogComplete(causeId) {
    const cause = causeId || this.researchCause;
    this.catalogComplete[cause] = this.catalogFinished(cause);
    return this.catalogComplete[cause];
  }

  hasOpenWork(causeId) {
    const cause = causeId || this.researchCause;
    return this.units.some((unit) => {
      if ((unit.researchCause || workunits.DEFAULT_CAUSE_ID) !== cause) return false;
      return unit.status === "queued" || unit.status === "assigned" || unit.status === "unverified" || unit.status === "verifying";
    });
  }

  permanentlyQuarantinedSliceIds(causeId) {
    const cause = causeId || this.researchCause;
    return new Set(
      this.units
        .filter((unit) => {
          if ((unit.researchCause || workunits.DEFAULT_CAUSE_ID) !== cause) return false;
          return unit.status === "quarantined" && Number(unit.retryCount || 0) >= 2 && unit.slice && unit.slice.id;
        })
        .map((unit) => unit.slice.id)
    );
  }

  hasRetryableQuarantine(causeId) {
    const cause = causeId || this.researchCause;
    return this.units.some((unit) => {
      if ((unit.researchCause || workunits.DEFAULT_CAUSE_ID) !== cause) return false;
      return unit.status === "quarantined" && Number(unit.retryCount || 0) < 2;
    });
  }

  tierExhausted(causeId) {
    const cause = causeId || this.researchCause;
    if (this.hasOpenWork(cause) || this.hasRetryableQuarantine(cause)) return false;
    const catalog = this.activeSlices(cause);
    if (!catalog.length) return false;
    const verified = this.verifiedSliceIds(cause);
    const quarantined = this.permanentlyQuarantinedSliceIds(cause);
    return catalog.every((slice) => verified.has(slice.id) || quarantined.has(slice.id));
  }

  tierReadyToAdvance(causeId) {
    const cause = causeId || this.researchCause;
    return this.catalogFinished(cause) || this.tierExhausted(cause);
  }

  activeSlices(causeId) {
    const cause = causeId || this.researchCause;
    if (this.expandedSlices[cause] && this.expandedSlices[cause].length) return this.expandedSlices[cause];
    return slicesFor(cause);
  }

  nextSlice(causeId) {
    const cause = causeId || this.researchCause;
    const catalog = this.activeSlices(cause);
    const used = new Set(
      this.units
        .filter((unit) => (unit.researchCause || workunits.DEFAULT_CAUSE_ID) === cause && unit.slice && unit.slice.id)
        .map((unit) => unit.slice.id)
    );
    const slice = catalog.find((item) => !used.has(item.id));
    if (!slice) {
      this.causeCursors[cause] = catalog.length;
      this.refreshCatalogComplete(cause);
      return null;
    }
    this.causeCursors[cause] = catalog.findIndex((item) => item.id === slice.id) + 1;
    this.refreshCatalogComplete(cause);
    return slice;
  }

  retryBackoffMs() {
    return Number(process.env.PBD_RETRY_BACKOFF_MS || 15000);
  }

  requeueQuarantines(causeId) {
    const cause = causeId || this.researchCause;
    const now = Date.now();
    let changed = 0;
    for (const unit of this.units) {
      if ((unit.researchCause || workunits.DEFAULT_CAUSE_ID) !== cause) continue;
      if (unit.status !== "quarantined") continue;
      const retries = Number(unit.retryCount || 0);
      if (retries >= 2) continue;
      if (unit.retryAfter && now < unit.retryAfter) continue;
      unit.retryCount = retries + 1;
      unit.retryAfter = now + this.retryBackoffMs() * unit.retryCount;
      unit.status = "queued";
      unit.compute = null;
      unit.verify = null;
      unit.sha256 = null;
      changed++;
      this.ledger.append("unit_requeued", {
        unitId: unit.unitId,
        researchCause: cause,
        retryCount: unit.retryCount,
        slice: unit.slice || null,
      });
      this.pushLog("Retrying quarantined " + unit.unitId + " attempt " + unit.retryCount);
    }
    if (changed) this.save();
    return changed;
  }

  catalogLib() {
    const projectLib = this.projectDir && path.join(this.projectDir, "lib", "remote-catalog.js");
    if (projectLib && fs.existsSync(projectLib)) return require(projectLib);
    const repoLib = path.join(__dirname, "..", "..", "boinc-server", "lib", "remote-catalog.js");
    if (fs.existsSync(repoLib)) return require(repoLib);
    return null;
  }

  async fetchCatalogText(url) {
    const { fetchBuffer } = require("./datasets");
    return (await fetchBuffer(url)).toString("utf8");
  }

  async loadCauseRecords(causeId, records) {
    const specs = Array.isArray(records) ? records : [records];
    const first = specs[0] || {};
    const fallback = path.join(__dirname, "..", "fixtures", first.fixture || "");
    try {
      const got = await getDataset({
        dataDir: this.dataDir,
        causeId,
        fileName: first.fileName || path.basename(first.fixture || first.url || "RECORDS"),
        url: first.url,
        license: first.license,
        source: first.source,
        offline: process.env.PBD_OFFLINE === "1",
        fixturePath: fallback,
      });
      return fs.readFileSync(got.path, "utf8");
    } catch {
      return fs.existsSync(fallback) ? fs.readFileSync(fallback, "utf8") : "";
    }
  }

  async loadRemoteSlices(causeId, tier, records) {
    const lib = this.catalogLib();
    if (!lib) throw new Error("remote catalog loader is missing from the BOINC workload bundle");
    const { fetchBuffer } = require("./datasets");
    return lib.loadRemoteCatalog(records, (url) => this.fetchCatalogText(url), {
      tier,
      fetchBuffer: (url) => fetchBuffer(url),
    });
  }

  async expandCause(causeId) {
    const cause = causeId || this.researchCause;
    const tier = Number(this.causeTiers[cause] || 1);
    if (tier >= maxTier(cause)) return false;
    const nextTier = tier + 1;
    const records = recordsSpec(cause, nextTier);
    let slices = [];
    if (process.env.PBD_OFFLINE === "1") {
      let recordsText = "";
      if (records && !Array.isArray(records) && records.kind === "physionet-records") {
        recordsText = await this.loadCauseRecords(cause, records);
      } else if (records && records.fixture) {
        recordsText = await this.loadCauseRecords(cause, records);
      }
      slices = expansionSlices(cause, nextTier, recordsText);
    } else if (records) {
      slices = await this.loadRemoteSlices(cause, nextTier, records);
    } else {
      slices = expansionSlices(cause, nextTier, "");
    }
    if (!slices.length) return false;
    this.causeTiers[cause] = nextTier;
    this.expandedSlices[cause] = slices;
    this.catalogComplete[cause] = false;
    this.ledger.append("catalog_expanded", {
      researchCause: cause,
      tier: nextTier,
      slices: slices.length,
      label: tierLabel(cause, nextTier),
    });
    this.pushLog("Expanded " + cause + " to " + tierLabel(cause, nextTier));
    this.save();
    return true;
  }

  causeHasWork(causeId) {
    if (this.hasOpenWork(causeId) || this.hasRetryableQuarantine(causeId)) return true;
    if (this.nextSlicePeek(causeId)) return true;
    if (this.tierReadyToAdvance(causeId) && Number(this.causeTiers[causeId] || 1) < maxTier(causeId)) return true;
    return false;
  }

  continuousWorkAvailable() {
    if (!this.continuous) return false;
    if (this.hasOpenWork(this.researchCause) || this.hasRetryableQuarantine(this.researchCause)) return true;
    if (this.nextSlicePeek(this.researchCause)) return true;
    if (this.tierReadyToAdvance(this.researchCause) && Number(this.causeTiers[this.researchCause] || 1) < maxTier(this.researchCause)) {
      return true;
    }
    const causes = require("./project").rolloverOrder();
    return causes.some((cause) => cause !== this.researchCause && this.causeHasWork(cause));
  }

  async advanceContinuous() {
    this.requeueQuarantines(this.researchCause);
    if (this.nextAssignment()) return true;
    if (this.hasOpenWork(this.researchCause)) return false;
    if (this.nextSlicePeek(this.researchCause)) {
      this.queueUnits(1);
      return Boolean(this.nextAssignment());
    }
    if (!this.tierReadyToAdvance(this.researchCause)) return false;
    if (Number(this.causeTiers[this.researchCause] || 1) < maxTier(this.researchCause)) {
      if (await this.expandCause(this.researchCause)) {
        this.queueUnits(1);
        return Boolean(this.nextAssignment());
      }
      return false;
    }
    const causes = require("./project").rolloverOrder();
    const start = Math.max(0, causes.indexOf(this.researchCause));
    for (let step = 1; step <= causes.length; step++) {
      const next = causes[(start + step) % causes.length];
      if (next === this.researchCause) continue;
      if (!this.causeHasWork(next)) continue;
      const previous = this.researchCause;
      this.researchCause = next;
      this.ledger.append("cause_auto_advanced", {
        from: previous,
        to: next,
        researchCause: next,
      });
      this.pushLog("Continuous Mode advanced from " + previous + " to " + next);
      this.save();
      this.requeueQuarantines(next);
      if (!this.nextSlicePeek(next)) await this.expandCause(next);
      this.queueUnits(1);
      return Boolean(this.nextAssignment());
    }
    return false;
  }

  nextSlicePeek(causeId) {
    const cause = causeId || this.researchCause;
    const catalog = this.activeSlices(cause);
    const used = new Set(
      this.units.filter((unit) => (unit.researchCause || workunits.DEFAULT_CAUSE_ID) === cause && unit.slice).map((unit) => unit.slice.id)
    );
    return catalog.find((slice) => !used.has(slice.id)) || null;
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
          causeTiers: this.causeTiers,
          expandedSlices: this.expandedSlices,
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
    return [unit.researchCause || workunits.DEFAULT_CAUSE_ID, sliceKey, unit.sha256 || ""].join("|");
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
      const labels = unitMission(this.researchCause, unit, causeById(this.researchCause));
      unit.dataset = labels.dataset;
      unit.license = labels.license;
      unit.studyTitle = labels.studyTitle;
      unit.experimentName = labels.studyTitle;
      unit.workload = labels.studyTitle;
      fresh.push(unit);
    }
    if (!fresh.length) {
      const total = this.activeSlices(this.researchCause).length;
      const verified = this.verifiedCount(this.researchCause);
      this.refreshCatalogComplete(this.researchCause);
      if (this.catalogComplete[this.researchCause]) {
        this.pushLog("Catalog complete: " + verified + "/" + total + " slices processed");
      }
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
    const drained = this.units.length > 0 && this.units.every((u) => u.status === "verified" || u.status === "quarantined");
    if (!drained) return false;
    if (this.continuousWorkAvailable()) return false;
    return true;
  }

  async tick() {
    if (this.running || this.paused) return;
    if (this.fatalBackoffUntil && Date.now() < this.fatalBackoffUntil) return;
    try {
      const ready = await ensureWorkloadBundle(this.dataDir);
      this.workloadRunner = ready.runner;
      this.projectDir = ready.projectDir;
      loadProjectFile(path.join(ready.projectDir, "project.json"));
      if (!this.researchCause) this.researchCause = normalizeCause(process.env.PBD_RESEARCH_CAUSE || workunits.DEFAULT_CAUSE_ID);
      else this.researchCause = normalizeCause(this.researchCause);
      if (!this.projectReady) {
        this.projectReady = true;
        if (!this.units.length) {
          const count = Number(process.env.PBD_QUEUE || (presetName() === "test" ? 1 : 3));
          this.units = defaultQueue(count, this.researchCause);
          this.ensureSlices();
          this.save();
        } else {
          this.ensureSlices();
        }
      }
      this.boincWaiting = false;
      this.boincError = null;
      await requestWork(this.researchCause);
    } catch (err) {
      this.boincWaiting = true;
      this.boincError = err && err.message ? err.message : String(err);
      this.fatalBackoffUntil = Date.now() + this.retryBackoffMs();
      this.pushLog(WAITING + ": " + this.boincError);
      return;
    }
    let assignment = this.nextAssignment();
    if (!assignment && this.continuous) {
      await this.advanceContinuous();
      assignment = this.nextAssignment();
    }
    if (!assignment) {
      this.cleanupFinishedCauseDatasets();
      return;
    }
    const lane = this.laneFor(assignment.role, assignment.unit);
    if (!lane) return;
    this.running = true;
    try {
      await this.execute(assignment, lane);
    } catch (err) {
      this.quarantineFailedUnit(assignment, err);
      this.fatalBackoffUntil = Date.now() + this.retryBackoffMs();
      this.pushLog("tick error: " + err.message);
    } finally {
      this.running = false;
      this.active = null;
      this.cleanupFinishedCauseDatasets();
      datasetCache.maintainAfterUnit(this.dataDir);
      this.save();
    }
  }

  causeHasOpenDatasetWork(causeId) {
    const cause = causeId || this.researchCause;
    return this.units.some((unit) => {
      if ((unit.researchCause || workunits.DEFAULT_CAUSE_ID) !== cause) return false;
      return ["queued", "assigned", "unverified", "verifying", "awaiting_quorum"].includes(unit.status);
    });
  }

  localCauseFullyExhausted(causeId) {
    const cause = causeId || this.researchCause;
    if (this.causeHasOpenDatasetWork(cause) || this.hasRetryableQuarantine(cause)) return false;
    const catalog = this.activeSlices(cause);
    if (!catalog.length) return false;
    const tier = Number(this.causeTiers[cause] || 1);
    if (tier < maxTier(cause)) return false;
    return this.catalogFinished(cause) || this.tierExhausted(cause);
  }

  cleanupFinishedCauseDatasets() {
    datasetCache.protectUnits(this.dataDir, this.units);
    const finished = datasetCache.cachedCauseIds(this.dataDir).filter((cause) => this.localCauseFullyExhausted(cause));
    if (!finished.length) return;
    datasetCache.cleanupFinishedCauses(this.dataDir, finished);
  }

  quarantineFailedUnit(assignment, err) {
    const unit = assignment && assignment.unit;
    if (!unit) return;
    unit.status = "quarantined";
    this.ledger.append("unit_quarantined", {
      unitId: unit.unitId,
      reason: "execution_error",
      error: err && err.message ? err.message : String(err),
      researchCause: unit.researchCause || workunits.DEFAULT_CAUSE_ID,
    });
    this.pushLog(unit.unitId + " quarantined after execution error");
  }

  laneFor(role, unit) {
    if (role === "verify") {
      return cpuLane(Boolean(this.sandbox.docker));
    }
    const selected = this.laneState();
    const cause = unit && (unit.researchCause || workunits.DEFAULT_CAUSE_ID);
    const shaderId = causeById(cause) && causeById(cause).shaderId;
    if (shaderId && selected.lane === "webgpu" && this.webgpuReady()) {
      return "webgpu";
    }
    if (selected.lane === "webgpu" || selected.lane === "docker-gpu") {
      return cpuLane(Boolean(this.sandbox.docker));
    }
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
      researchCause: unit.researchCause || workunits.DEFAULT_CAUSE_ID,
      researchLabel: unit.researchLabel || causeById(workunits.DEFAULT_CAUSE_ID).cause,
    });
    this.save();

    const docking = (unit.researchCause || "") === "neglected-diseases";
    const timeoutMs = Math.max(unit.timeoutMs || 0, docking ? 90 * 60 * 1000 : 180000);
    if (docking) computeLane = "local-cpu";
    if (computeLane === "webgpu" && role === "compute") {
      await this.executeWebgpu(unit, role, clientId, startedAt, timeoutMs, gpuName);
      return;
    }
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
      workloadRunner: this.workloadRunner,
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
        error:
          "compute SHA-256 " +
          ((unit.compute && unit.compute.sha256) || "missing") +
          " did not match CPU verify SHA-256 " +
          computedHash,
        computeLane: unit.compute && unit.compute.computeLane,
        verifyLane: computeLane,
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
      researchCause: unit.researchCause || workunits.DEFAULT_CAUSE_ID,
      researchLabel: unit.researchLabel || causeById(workunits.DEFAULT_CAUSE_ID).cause,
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
    this.refreshCatalogComplete(unit.researchCause || workunits.DEFAULT_CAUSE_ID);
    try {
      await reportResult({
        unitId: unit.unitId,
        researchCause: unit.researchCause || workunits.DEFAULT_CAUSE_ID,
        sha256: computedHash,
        slice: unit.slice || null,
      });
    } catch (err) {
      this.pushLog("BOINC report_result failed: " + (err && err.message ? err.message : String(err)));
    }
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

  readShader(shaderId) {
    const { shaderById } = require("./project");
    const shader = shaderById(shaderId);
    const projectDir = this.projectDir || path.join(this.dataDir, "projects", "pale-blue-dot");
    if (!shader) return null;
    const file = path.join(projectDir, shader.file);
    if (!file.startsWith(projectDir) || !fs.existsSync(file)) return null;
    const source = fs.readFileSync(file);
    const digest = require("crypto").createHash("sha256").update(source).digest("hex");
    if (shader.sha256 && digest !== shader.sha256) return null;
    return { id: shader.id, sha256: digest, source: source.toString("utf8"), entryPoint: shader.entryPoint || "main" };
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
    const input = inputFor(unit);
    if (this.active && this.active.unitId === unitId && this.active.webgpuJob) {
      input.webgpu = this.active.webgpuJob.meta;
      input.shaderId = this.active.webgpuJob.meta.shaderId;
    }
    return {
      unitId: unit.unitId,
      status: unit.status,
      role: this.active && this.active.unitId === unitId ? this.active.role : null,
      computeLane: this.active && this.active.unitId === unitId ? this.active.computeLane : null,
      paused: this.paused,
      input,
    };
  }

  webgpuErrorMessage(result) {
    const logs = (result && result.logs) || [];
    for (let i = logs.length - 1; i >= 0; i--) {
      const line = logs[i] && logs[i].line ? String(logs[i].line) : "";
      try {
        const parsed = JSON.parse(line);
        if (parsed && parsed.error) return String(parsed.error);
      } catch {
        if (/error/i.test(line)) return line;
      }
    }
    return null;
  }

  webgpuInputBuffer(unitId) {
    if (!this.active || this.active.unitId !== unitId || !this.active.webgpuJob) return null;
    return this.active.webgpuJob.inputBuffer;
  }

  epilepsyEegBuffer(unitId) {
    if (!this.active || this.active.unitId !== unitId || !this.active.webgpuJob) return null;
    return this.active.webgpuJob.packed || this.active.webgpuJob.inputBuffer;
  }

  workloadModule(causeId) {
    return require(path.join(this.projectDir, "workloads", causeId + ".js"));
  }

  async executeWebgpu(unit, role, clientId, startedAt, timeoutMs, gpuName) {
    const cause = unit.researchCause || workunits.DEFAULT_CAUSE_ID;
    const workload = this.workloadModule(cause);
    if (!workload || typeof workload.prepareWebgpuJob !== "function" || typeof workload.finishWebgpuJob !== "function") {
      throw new Error("workload " + cause + " does not export the Universal Loader WebGPU contract");
    }
    if (!process.env.PBD_FIXTURE_DIR) {
      const fixtures = path.join(__dirname, "..", "fixtures");
      if (fs.existsSync(fixtures)) process.env.PBD_FIXTURE_DIR = fixtures;
    }
    const job = await workload.prepareWebgpuJob(unit, this.dataDir, process.env.PBD_OFFLINE === "1");
    const handle = new BrowserHandle();
    this.active = {
      unitId: unit.unitId,
      experimentName: unit.experimentName,
      role,
      clientId,
      computeLane: "webgpu",
      gpuName,
      pid: null,
      containerName: null,
      scratchDir: null,
      startedAt,
      pausedAccumMs: 0,
      pauseStartedAt: this.paused ? Date.now() : null,
      handle,
      input: inputFor(unit),
      webgpuJob: {
        inputBuffer: job.inputBuffer,
        packed: (job.prepared && job.prepared.job && job.prepared.job.packed) || job.inputBuffer,
        prepared: job.prepared,
        finish: workload.finishWebgpuJob.bind(workload),
        meta: {
          shaderId: job.shaderId,
          outputCount: job.outputLength,
          outputLength: job.outputLength,
          params: Array.from(job.params || []),
          workgroupCount: job.workgroupCount,
          dispatch: [Math.max(1, job.workgroupCount || 1), 1, 1],
          chunkPlan: job.chunkPlan || null,
          residentKey: job.residentKey || null,
          ...(job.prepared && job.prepared.job && job.prepared.job.plan
            ? {
                channels: job.prepared.job.plan.channels,
                samples: job.prepared.job.plan.samples,
                window: job.prepared.job.plan.window,
                step: job.prepared.job.plan.step,
                windows: job.prepared.job.plan.windows,
              }
            : {}),
        },
      },
    };
    this.pushLog("Assigned " + unit.unitId + " (compute) lane=webgpu Universal Loader shader=" + job.shaderId);
    const timer = setTimeout(() => {
      handle.appendLog(JSON.stringify({ event: "error", error: "WebGPU compute timed out", lane: "webgpu" }));
      handle.finish(1, null);
    }, timeoutMs);
    const result = await handle.wait();
    clearTimeout(timer);
    const output = result.output;
    const computedHash = output ? hashResult(output) : null;
    const claimed = output && output.sha256;
    const hashOk = Boolean(computedHash && claimed && computedHash === claimed);
    const webgpuError = this.webgpuErrorMessage(result);
    unit.compute = {
      clientId,
      role,
      elapsedMs: this.activeElapsed(),
      pid: null,
      sandbox: "webgpu",
      computeLane: "webgpu",
      gpuName: this.active && this.active.gpuName ? this.active.gpuName : gpuName,
      sha256: computedHash,
      claimedSha256: claimed || null,
      hashOk,
      exitCode: result.code,
      timedOut: Boolean(webgpuError && /timed out/i.test(webgpuError)),
      error: webgpuError,
    };
    if (!hashOk || result.code !== 0) {
      unit.status = "quarantined";
      this.ledger.append("unit_quarantined", {
        unitId: unit.unitId,
        reason: webgpuError ? "webgpu_error" : "hash_or_exit_failure",
        error: webgpuError || "WebGPU compute failed without a result hash",
        computeLane: "webgpu",
      });
      this.pushLog(unit.unitId + " quarantined after compute" + (webgpuError ? ": " + webgpuError : ""));
      return;
    }
    unit.status = "unverified";
    unit.sha256 = computedHash;
    this.ledger.append("unit_returned", {
      unitId: unit.unitId,
      role,
      clientId,
      status: "unverified",
      sha256: computedHash,
      computeLane: "webgpu",
      gpuName: unit.compute.gpuName,
    });
    this.pushLog(unit.unitId + " returned unverified " + computedHash.slice(0, 12));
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
    let output = body.output || null;
    const values = output && (output.values || output.lineSums);
    if (this.active.webgpuJob && Array.isArray(values)) {
      const expected = this.active.webgpuJob.meta.outputCount;
      if (values.length !== expected) {
        return { ok: false, error: "webgpu result size mismatch" };
      }
      output = this.active.webgpuJob.finish(this.active.webgpuJob.prepared, Int32Array.from(values));
    }
    this.active.handle.appendLog(
      JSON.stringify({ event: "done", sha256: output && output.sha256, lane: "webgpu" })
    );
    this.active.handle.finish(0, output);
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
            researchCause: (this.unitById(this.active.unitId) || {}).researchCause || workunits.DEFAULT_CAUSE_ID,
            researchLabel:
              (this.unitById(this.active.unitId) || {}).researchLabel ||
              causeById(workunits.DEFAULT_CAUSE_ID).cause,
            studyTitle:
              (this.unitById(this.active.unitId) || {}).studyTitle ||
              causeById(workunits.DEFAULT_CAUSE_ID).studyTitle,
            workload:
              (this.unitById(this.active.unitId) || {}).workload ||
              causeById(workunits.DEFAULT_CAUSE_ID).studyTitle,
            dataset: unitMission(
              (this.unitById(this.active.unitId) || {}).researchCause || this.researchCause,
              this.unitById(this.active.unitId) || {},
              causeById(this.researchCause)
            ).dataset,
            license: unitMission(
              (this.unitById(this.active.unitId) || {}).researchCause || this.researchCause,
              this.unitById(this.active.unitId) || {},
              causeById(this.researchCause)
            ).license,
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
      researchCauses: workunits.RESEARCH_CAUSES,
      boincWaiting: Boolean(this.boincWaiting),
      boincStatus: this.boincWaiting ? WAITING : "BOINC workloads ready",
      boincError: this.boincError,
      defaultShader: require("./project").currentProject() && require("./project").currentProject().defaultShader,
      shaders: require("./project").shaders(),
      webgpuLoader: (require("./project").currentProject() && require("./project").currentProject().loader) || {
        id: "universal-loader",
        name: "Universal Loader",
      },
      causeCursors: this.causeCursors,
      catalogComplete: Object.fromEntries(
        workunits.RESEARCH_CAUSES.map((cause) => [cause.id, this.catalogFinished(cause.id)])
      ),
      catalogTier: tierLabel(this.researchCause, this.causeTiers[this.researchCause] || 1),
      mission: (() => {
        const catalog = require("./project").catalogFor(this.researchCause);
        const tier = Number(this.causeTiers[this.researchCause] || 1);
        const spec = catalog && catalog.tiers && (catalog.tiers[String(tier)] || catalog.tiers[tier]);
        if (spec && spec.mission) return spec.mission;
        const cause = causeById(this.researchCause);
        return { studyTitle: cause.studyTitle, dataset: cause.dataset, license: cause.license, tier };
      })(),
      catalogProgress: this.catalogFinished(this.researchCause)
        ? "Catalog complete: " + this.verifiedCount(this.researchCause) + "/" + this.activeSlices(this.researchCause).length + " slices processed"
        : tierLabel(this.researchCause, this.causeTiers[this.researchCause] || 1) + " · " +
          this.verifiedCount(this.researchCause) + " of " + this.activeSlices(this.researchCause).length + " verified",
      catalogs: workunits.RESEARCH_CAUSES.map((cause) => {
        const slices = this.activeSlices(cause.id);
        return {
          id: cause.id,
          cause: cause.cause,
          tier: Number(this.causeTiers[cause.id] || 1),
          tierLabel: tierLabel(cause.id, this.causeTiers[cause.id] || 1),
          size: slices.length,
          slices: slices.map((slice) => ({
            index: slice.index,
            id: slice.id,
            label: slice.label,
            progress: slice.progress,
          })),
        };
      }),
      units: this.units.map((u) => {
        const decorated = decorateUnit(u);
        const labels = unitMission(decorated.researchCause, decorated, causeById(decorated.researchCause));
        return {
          unitId: decorated.unitId,
          experimentName: labels.studyTitle || decorated.experimentName,
          researchCause: decorated.researchCause,
          researchLabel: decorated.researchLabel,
          studyTitle: labels.studyTitle || decorated.studyTitle,
          dataset: labels.dataset,
          license: labels.license,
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
