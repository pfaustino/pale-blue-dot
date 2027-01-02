const pauseBtn = document.getElementById("pauseBtn");
const banner = document.getElementById("banner");
const activityOverrideBtn = document.getElementById("activityOverrideBtn");
const activityAutoBtn = document.getElementById("activityAutoBtn");

function formatCount(n) {
  const value = Math.max(0, Number(n) || 0);
  return value.toLocaleString("en-US");
}

function fmtMs(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return m + "m " + String(r).padStart(2, "0") + "s";
}

function fmtComputeTime(ms) {
  const value = Math.max(0, Number(ms) || 0);
  if (value < 1000) return Math.round(value) + "ms";
  const totalSec = Math.round(value / 1000);
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  return m + "m " + String(s).padStart(2, "0") + "s";
}

function fmtDuration(ms) {
  if (ms == null || !Number.isFinite(Number(ms))) return "—";
  const value = Math.max(0, Number(ms));
  if (value < 1000) return Math.round(value) + "ms";
  if (value < 60000) return (Math.round(value / 100) / 10).toFixed(1) + "s";
  const totalSec = Math.round(value / 1000);
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  return m + "m " + String(s).padStart(2, "0") + "s";
}

function unitDuration(unit, active) {
  const live = active && active.unitId === unit.unitId ? active : null;
  const computeMs = unit.compute && unit.compute.elapsedMs;
  const verifyMs = unit.verify && unit.verify.elapsedMs;
  const lane = (unit.compute && unit.compute.computeLane) || (live && live.role === "compute" && live.computeLane) || "";
  let computeText = "—";
  if (computeMs != null) {
    computeText = fmtDuration(computeMs) + (lane ? " (" + lane + ")" : "");
  } else if (live && live.role === "compute") {
    computeText = fmtDuration(live.elapsedMs) + (live.computeLane ? " (" + live.computeLane + ")" : "");
  }
  let verifyText = "";
  if (verifyMs != null) {
    verifyText = " · verify " + fmtDuration(verifyMs);
  } else if (live && live.role === "verify") {
    verifyText = " · verify " + fmtDuration(live.elapsedMs);
  }
  if (computeText === "—" && !verifyText) return "—";
  return computeText + verifyText;
}

function kv(el, rows) {
  el.innerHTML = rows
    .map(([k, v]) => "<dt>" + k + "</dt><dd>" + (v == null ? "—" : String(v)) + "</dd>")
    .join("");
}

function shortHash(h) {
  if (!h) return "—";
  return h.slice(0, 16) + "…";
}

async function post(url, body) {
  const res = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : "{}",
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    throw new Error(data.error || ("request failed: " + res.status));
  }
  return data;
}

let controlPending = false;
let controlErrorTimer = 0;
let lastControlError = "";
let statusEpoch = 0;

function bumpStatusEpoch() {
  statusEpoch += 1;
}

function heroControlButtons() {
  return [activityOverrideBtn, activityAutoBtn, pauseBtn].filter(Boolean);
}

function setHeroControlsPending(pending) {
  controlPending = pending;
  heroControlButtons().forEach((btn) => {
    btn.classList.toggle("pending", pending);
    btn.setAttribute("aria-busy", pending ? "true" : "false");
    if (pending) btn.disabled = true;
  });
}

function showControlError(message) {
  lastControlError = message || "That control did not work. Try again.";
  const hint = document.getElementById("activityOverrideHint");
  if (hint) {
    hint.textContent = lastControlError;
    hint.classList.remove("hidden");
    hint.classList.add("error");
  }
  if (controlErrorTimer) clearTimeout(controlErrorTimer);
  controlErrorTimer = setTimeout(() => {
    lastControlError = "";
    if (hint) hint.classList.remove("error");
    if (lastStatus) renderActivityOverride(lastStatus);
  }, 3200);
}

function mergeControlStatus(partial) {
  const merged = Object.assign({}, lastStatus || {}, partial || {});
  if (partial && partial.power) merged.power = partial.power;
  lastStatus = merged;
  return merged;
}

function syncLiveHoldFromStatus(status) {
  if (!status) return;
  const paused = Boolean(status.paused);
  const hold = (status.power && status.power.hold) || "none";
  const holding = paused || hold !== "none";
  if (lastLiveProgress) {
    lastLiveProgress = Object.assign({}, lastLiveProgress, {
      paused: paused,
      activityHold: !paused && hold !== "none",
    });
  }
  const phaseEl = document.getElementById("nowWorkingPhase");
  const pulse = document.getElementById("nowWorkingPulse");
  if (holding) {
    if (phaseEl) {
      phaseEl.textContent = paused
        ? "Lending stopped"
        : ((status.power && status.power.holdMessage) || "Paused");
      phaseEl.className = "pill pause";
    }
    if (pulse) pulse.className = "pulse-dot idle";
    if (lastLiveProgress) renderPhaseSteps(lastLiveProgress, false);
  }
}

function applyHeroControls(status) {
  if (!status) return;
  renderActivityOverride(status);
  syncLiveHoldFromStatus(status);
  renderHero(status, lastLiveProgress);
  renderPowerSettings(status);
  pauseBtn.dataset.paused = status.paused ? "1" : "0";
  pauseBtn.textContent = status.paused ? "Resume lending" : "Stop lending";
  pauseBtn.className = "btn ghost" + (controlPending ? " pending" : "");
  pauseBtn.disabled = controlPending;
  const holdingWork = Boolean(status.power && status.power.holdingWork);
  if (window.PBDWebGPU) window.PBDWebGPU.setPaused(status.paused || holdingWork);
}

function optimisticPower(nextOverride) {
  const prev = (lastStatus && lastStatus.power) || {};
  const settings = prev.settings || {};
  const power = Object.assign({}, prev, { activityOverride: nextOverride });
  if (nextOverride === "hold") {
    power.hold = "manual";
    power.holdMessage = "Paused";
    power.holdingWork = true;
  } else if (nextOverride === "run") {
    if (prev.hold === "on_battery" && settings.runOnBattery !== true) {
      power.hold = "on_battery";
      power.holdingWork = true;
    } else {
      power.hold = "none";
      power.holdMessage = "";
      power.holdingWork = false;
    }
  } else if (prev.onBattery && settings.runOnBattery !== true) {
    power.hold = "on_battery";
    power.holdMessage = prev.holdMessage || "Paused while this computer is on battery.";
    power.holdingWork = true;
  } else {
    const idleMs = prev.millisSinceInput;
    const resumeMs = Math.max(30, Number(settings.idleResumeSeconds || prev.idleResumeSeconds || 120)) * 1000;
    if (settings.pauseWhileInUse !== false && idleMs != null && Number(idleMs) < resumeMs) {
      power.hold = "user_active";
      power.holdMessage = "Paused while you're using your computer";
      power.holdingWork = true;
    } else {
      power.hold = "none";
      power.holdMessage = "";
      power.holdingWork = false;
    }
  }
  return power;
}

function applyOptimisticOverride(nextOverride) {
  const status = mergeControlStatus({
    paused: Boolean(lastStatus && lastStatus.paused),
    power: optimisticPower(nextOverride),
  });
  applyHeroControls(status);
}

function applyOptimisticLending(paused) {
  const status = mergeControlStatus({ paused: paused });
  applyHeroControls(status);
}

async function runHeroControl(optimistic, work) {
  if (controlPending) return;
  const previous = lastStatus;
  bumpStatusEpoch();
  setHeroControlsPending(true);
  if (optimistic) optimistic();
  try {
    const result = await work();
    if (!result || result.error) {
      throw new Error((result && result.error) || "That control did not work. Try again.");
    }
    applyHeroControls(mergeControlStatus(result));
    refreshProgress();
  } catch (err) {
    if (previous) {
      lastStatus = previous;
      applyHeroControls(previous);
    }
    showControlError(err && err.message ? err.message : "That control did not work. Try again.");
  } finally {
    setHeroControlsPending(false);
    bumpStatusEpoch();
    if (lastStatus) applyHeroControls(lastStatus);
    refreshProgress();
  }
}

pauseBtn.addEventListener("click", async () => {
  const paused = pauseBtn.dataset.paused === "1";
  await runHeroControl(
    () => applyOptimisticLending(!paused),
    async () => {
      if (window.PBDWebGPU) window.PBDWebGPU.setPaused(!paused);
      return post(paused ? "/api/resume" : "/api/pause");
    }
  );
});

document.getElementById("continuousBtn").addEventListener("click", async () => {
  const enabled = document.getElementById("continuousBtn").dataset.enabled === "1";
  await post("/api/continuous", { continuous: !enabled });
  await refresh();
});

document.getElementById("limitsForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  await post("/api/limits", {
    cpus: Number(document.getElementById("cpus").value),
    memoryMb: Number(document.getElementById("memoryMb").value),
  });
  await refresh();
});

async function changeResearch(causeId) {
  await post("/api/research-cause", { causeId });
  await refresh();
}

document.getElementById("causeSelect").addEventListener("change", async () => {
  await changeResearch(document.getElementById("causeSelect").value);
});
document.getElementById("changeResearchBtn").addEventListener("click", async () => {
  await changeResearch(document.getElementById("causeSelect").value);
});

document.getElementById("laneForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  await post("/api/compute-lane", {
    preference: document.getElementById("laneSelect").value,
  });
  await refresh();
});

const powerForm = document.getElementById("powerForm");
if (powerForm) {
  powerForm.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const minutes = Number(document.getElementById("idleResumeMinutes").value) || 2;
    await post("/api/power-settings", {
      keepAwakePluggedIn: document.getElementById("keepAwakePluggedIn").checked,
      keepAwakeOnBattery: document.getElementById("keepAwakeOnBattery").checked,
      runOnBattery: document.getElementById("runOnBattery").checked,
      pauseWhileInUse: document.getElementById("pauseWhileInUse").checked,
      idleResumeSeconds: Math.round(minutes * 60),
    });
    await refresh();
  });
}

if (activityOverrideBtn) {
  activityOverrideBtn.addEventListener("click", async () => {
    const next = activityOverrideBtn.dataset.action === "unpause" ? "run" : "hold";
    await runHeroControl(
      () => applyOptimisticOverride(next),
      () => post("/api/activity-override", { override: next })
    );
  });
}
if (activityAutoBtn) {
  activityAutoBtn.addEventListener("click", async () => {
    await runHeroControl(
      () => applyOptimisticOverride("auto"),
      () => post("/api/activity-override", { override: "auto" })
    );
  });
}

async function startUpdate() {
  await post("/api/update/apply");
  await refresh();
}

document.getElementById("checkUpdateBtn").addEventListener("click", async () => {
  await post("/api/update/check");
  await refresh();
});
document.getElementById("applyUpdateBtn").addEventListener("click", startUpdate);
document.getElementById("bannerUpdateBtn").addEventListener("click", startUpdate);
document.getElementById("cancelUpdateBtn").addEventListener("click", async () => {
  await post("/api/update/cancel");
  await refresh();
});
document.getElementById("autoUpdateToggle").addEventListener("change", async (ev) => {
  await post("/api/update/auto", { enabled: ev.target.checked });
  await refresh();
});

let pendingStoragePath = "";

function renderStorage(status) {
  const storage = status.storage || status.datasetCache || {};
  const folder = storage.dir && storage.resolvedDir && storage.resolvedDir !== storage.dir
    ? storage.dir + " -> " + storage.resolvedDir
    : (storage.dir || "—");
  kv(document.getElementById("storageStatus"), [
    ["Folder", folder],
    ["Downloads", fmtBytes(storage.usedBytes) + (storage.fileCount != null ? " · " + storage.fileCount + " files" : "")],
    ["Free space on that drive", storage.freeBytes == null ? "—" : fmtBytes(storage.freeBytes)],
    ["Status", storage.message || "Ready"],
  ]);
  const warning = storage.warning || status.datasetCacheWarning;
  document.getElementById("storageHint").textContent = warning
    || storage.message
    || "Downloaded research data can be large. You can keep it on this computer or move it to another drive. Your results and this device’s identity stay where they are.";
  const move = storage.move;
  const moving = storage.running || (move && move.phase && move.phase !== "done");
  document.getElementById("storageMoveWrap").classList.toggle("hidden", !moving);
  if (moving) {
    const percent = move && move.percent != null ? move.percent : 0;
    document.getElementById("storageMoveBar").style.width = Math.max(2, percent) + "%";
    document.getElementById("storageMoveLabel").textContent = storage.message || "Moving downloaded research data…";
  }
  document.getElementById("changeFolderBtn").disabled = !!storage.running;
}

async function chooseStorageFolder() {
  document.getElementById("storageError").textContent = "";
  if (window.chrome && window.chrome.webview) {
    window.chrome.webview.postMessage({ type: "pickFolder" });
    return;
  }
  document.getElementById("storagePickerFallback").classList.remove("hidden");
}

async function confirmStoragePath(path) {
  const checked = await post("/api/storage/validate", { path });
  if (!checked.ok) {
    document.getElementById("storageError").textContent = checked.error || "That folder cannot be used.";
    return;
  }
  pendingStoragePath = checked.path || path;
  document.getElementById("storageChoice").classList.remove("hidden");
  document.getElementById("storageHint").textContent =
    "Use " + pendingStoragePath + "? You can move the downloads already on this computer, or start fresh in the new folder.";
}

async function applyStorageChange(mode) {
  if (!pendingStoragePath) return;
  document.getElementById("storageChoice").classList.add("hidden");
  await post("/api/storage/change", { path: pendingStoragePath, mode });
  await refresh();
}

document.getElementById("changeFolderBtn").addEventListener("click", chooseStorageFolder);
document.getElementById("storagePathContinueBtn").addEventListener("click", async () => {
  await confirmStoragePath(document.getElementById("storagePathInput").value);
});
document.getElementById("storageMoveBtn").addEventListener("click", async () => {
  await applyStorageChange("move");
});
document.getElementById("storageFreshBtn").addEventListener("click", async () => {
  await applyStorageChange("fresh");
});
if (window.chrome && window.chrome.webview) {
  window.chrome.webview.addEventListener("message", async (event) => {
    const data = event.data || {};
    if (data.type === "folderPicked" && data.path) {
      await confirmStoragePath(data.path);
    }
  });
}

function renderUpdate(status) {
  const update = status.update || {};
  kv(document.getElementById("updateStatus"), [
    ["This device", update.currentVersion || "—"],
    ["Status", update.label || update.phase || "Ready"],
    ["Detail", update.message || "—"],
    ["Newer version", update.phase === "available" || update.availableVersion ? "Ready to install" : "—"],
    ["Problem", update.error || "—"],
  ]);
  const toggle = document.getElementById("autoUpdateToggle");
  if (document.activeElement !== toggle) toggle.checked = update.autoUpdateConfigured !== false && update.autoUpdate !== false;
  const busy = ["checking", "downloading", "waitingForUnit", "installing"].includes(update.phase);
  const canUpdate = update.installed !== false && update.offline !== true && update.phase !== "upToDate";
  document.getElementById("checkUpdateBtn").disabled = busy;
  document.getElementById("applyUpdateBtn").disabled = busy || !canUpdate;
  document.getElementById("bannerUpdateBtn").disabled = busy || !canUpdate;
  document.getElementById("cancelUpdateBtn").classList.toggle("hidden", !["downloading", "waitingForUnit"].includes(update.phase));
  document.getElementById("updateHint").textContent = update.message || "When a newer version is ready, click Update. Pale Blue Dot will finish the current work, install the update, and reopen.";
  const banner = document.getElementById("updateBanner");
  const showBanner = ["available", "downloading", "waitingForUnit", "installing"].includes(update.phase);
  banner.classList.toggle("hidden", !showBanner);
  document.getElementById("bannerUpdateBtn").classList.toggle("hidden", update.phase !== "available");
  document.getElementById("updateBannerText").textContent = update.message || "Click Update to install it. Pale Blue Dot will finish the current work, then reopen.";
}

function causeColor(status, causeId) {
  const cause = (status.researchCauses || []).find((item) => item.id === causeId);
  return (cause && cause.accent) || "#4f9cc7";
}

function statusLabel(unitOrStatus) {
  const status = typeof unitOrStatus === "string" ? unitOrStatus : (unitOrStatus && (unitOrStatus.displayStatus || unitOrStatus.status));
  if (!status) return "—";
  if (status === "assigned" || status === "verifying" || status === "unverified" || status === "running") return "running";
  if (status === "awaiting_quorum" || status === "waiting for confirmation") return "waiting for confirmation";
  if (status === "verified") return "verified";
  if (status === "quarantined") return "quarantined";
  if (status === "queued") return "queued";
  return status;
}

function sliceState(unit) {
  if (!unit) return "idle";
  if (unit.status === "verified") return "verified";
  if (unit.status === "quarantined") return "failed";
  if (unit.status === "queued") return "queued";
  if (unit.status === "awaiting_quorum") return "pending";
  return "running";
}

function unitForSlice(units, causeId, slice) {
  const sliceId = slice && slice.id;
  const sliceIndex = slice && slice.index;
  const sliceTier = slice && slice.tier;
  const matches = units.filter((u) => {
    if (u.researchCause !== causeId) return false;
    const unitIndex = u.sliceIndex != null ? u.sliceIndex : (u.slice && u.slice.index);
    const unitTier = u.slice && u.slice.tier;
    if (sliceIndex != null && unitIndex === sliceIndex && (sliceTier == null || unitTier == null || unitTier === sliceTier)) {
      return true;
    }
    if (sliceIndex == null && sliceId) return Boolean(u.slice && u.slice.id === sliceId);
    return false;
  });
  const fromUnits = (
    matches.find((u) => sliceState(u) === "running") ||
    matches.find((u) => sliceState(u) === "pending") ||
    matches.find((u) => u.status === "verified") ||
    matches[matches.length - 1] ||
    null
  );
  if (fromUnits) return fromUnits;
  if (slice && slice.status) {
    return {
      unitId: slice.unitId,
      status: slice.status,
      displayStatus: slice.displayStatus,
      resultSummary: slice.resultSummary,
      compute: slice.elapsedMs != null ? { elapsedMs: slice.elapsedMs } : null,
      researchCause: causeId,
      slice: slice,
      sliceIndex: slice.index,
    };
  }
  return null;
}

function renderProgress(status) {
  document.body.dataset.cause = status.researchCause || "";
  const activeCause = (status.researchCauses || []).find((cause) => cause.id === status.researchCause);
  if (activeCause && activeCause.accent) document.body.style.setProperty("--cause", activeCause.accent);
  if (activeCause && activeCause.accent2) document.body.style.setProperty("--cause-2", activeCause.accent2);
  const catalogs = status.catalogs || [];
  const activeCatalog = catalogs.find((c) => c.id === status.researchCause) || { size: 0, slices: [], cause: "Research" };
  const causeUnits = (status.units || []).filter((u) => u.researchCause === status.researchCause);
  const verified = activeCatalog.verified != null
    ? Number(activeCatalog.verified)
    : activeCatalog.slices.filter((slice) => {
        const unit = unitForSlice(causeUnits, status.researchCause, slice);
        return unit && unit.status === "verified";
      }).length;
  const pending = activeCatalog.pending != null
    ? Number(activeCatalog.pending)
    : causeUnits.filter((u) => u.status === "awaiting_quorum").length;
  const total = activeCatalog.size || 0;
  const pct = total ? Math.round((verified / total) * 1000) / 10 : 0;
  const noun = (activeCause && activeCause.noun) || "slices";
  const causeName = activeCatalog.cause || (activeCause && activeCause.cause) || "Research";
  const mission = status.mission || {};
  const datasetName = mission.dataset || (activeCause && activeCause.dataset) || mission.studyTitle || (activeCause && activeCause.studyTitle) || "";
  const jobName = activeCatalog.tierLabel || status.catalogTier || "";
  document.getElementById("heroTitle").textContent =
    causeName + " data analysis: " + formatCount(verified) + " of " + formatCount(total) + " " + noun + " done";
  const batchBits = [];
  if (datasetName) batchBits.push(datasetName);
  if (jobName && jobName !== datasetName) batchBits.push(jobName);
  if (pending) batchBits.push(formatCount(pending) + " waiting for confirmation");
  document.getElementById("heroMeta").textContent = batchBits.join(" · ") || (formatCount(verified) + " of " + formatCount(total) + " " + noun + " done");
  const stayHint = document.getElementById("causeStayHint");
  if (stayHint) stayHint.textContent = "This batch of research work, not progress toward a cure.";
  const sliceMapTitle = document.getElementById("sliceMapTitle");
  if (sliceMapTitle) {
    sliceMapTitle.textContent = activeCatalog.mapLabel || (status.coordinatorCatalog
      ? "Current tier slice map"
      : "Slice map");
  }
  document.getElementById("sliceMap").classList.toggle("dense", (activeCatalog.slices || []).length > 300);
  document.getElementById("heroBar").style.width = pct + "%";
  const ring = document.getElementById("ringValue");
  const circ = 2 * Math.PI * 46;
  ring.style.strokeDasharray = circ + " " + circ;
  ring.style.strokeDashoffset = String(circ * (1 - pct / 100));
  document.getElementById("ringLabel").textContent = formatCount(verified) + "/" + formatCount(total);

  document.getElementById("causeBars").innerHTML = catalogs
    .map((catalog) => {
      const units = (status.units || []).filter((u) => u.researchCause === catalog.id);
      const done = catalog.verified != null
        ? Number(catalog.verified)
        : catalog.slices.filter((slice) => {
            const unit = unitForSlice(units, catalog.id, slice);
            return unit && unit.status === "verified";
          }).length;
      const pending = catalog.pending != null ? Number(catalog.pending) : units.filter((u) => u.status === "awaiting_quorum").length;
      if (!done && !pending && catalog.id !== status.researchCause && !(status.causeCursors && status.causeCursors[catalog.id])) return "";
      const share = catalog.size ? (done / catalog.size) * 100 : 0;
      const color = causeColor(status, catalog.id);
      return (
        "<div class='cause-bar'><span>" + catalog.cause + "</span>" +
        "<div class='track'><div class='fill' style='width:" + share + "%;background:" + color + "'></div></div>" +
        "<span>" + formatCount(done) + " of " + formatCount(catalog.size) + " done" + (pending ? " · " + formatCount(pending) + " waiting on this device" : "") + "</span></div>"
      );
    })
    .join("");

  const livePct = status.active && status.active.progress && status.active.progress.percent != null
    ? status.active.progress.percent
    : 0;
  const sliceCounts = { verified: 0, running: 0, pending: 0, queued: 0, idle: 0, failed: 0 };
  document.getElementById("sliceMap").innerHTML = activeCatalog.slices
    .map((slice) => {
      const unit = unitForSlice(causeUnits, status.researchCause, slice);
      const state = sliceState(unit);
      sliceCounts[state] = (sliceCounts[state] || 0) + 1;
      const tip = [
        slice.progress,
        unit ? unit.unitId + " · " + statusLabel(unit) : "not started",
        unit ? unitDuration(unit, status.active) : "",
        unit && unit.resultSummary ? unit.resultSummary : "",
        state === "running" ? livePct + "% live" : "",
      ].filter(Boolean).join(" · ");
      return (
        "<button type='button' class='slice-tile " + state + "' data-unit='" + (unit ? unit.unitId : "") +
        "' data-status='" + (unit ? unit.status : "") + "' title='" + tip.replace(/'/g, "") + "'></button>"
      );
    })
    .join("");
  document.querySelectorAll("#sliceLegend [data-count]").forEach((el) => {
    const key = el.getAttribute("data-count");
    el.textContent = String(sliceCounts[key] || 0);
  });

  const recent = (status.units || [])
    .filter((u) => u.compute && u.compute.elapsedMs != null)
    .slice(-24);
  const maxMs = Math.max(1, ...recent.map((u) => u.compute.elapsedMs));
  const bars = recent.map((u, i) => {
    const h = Math.max(4, Math.round((u.compute.elapsedMs / maxMs) * 88));
    const x = 12 + i * 26;
    const color = causeColor(status, u.researchCause);
    return "<rect x='" + x + "' y='" + (104 - h) + "' width='18' height='" + h + "' rx='3' fill='" + color + "'><title>" +
      u.unitId + " · " + fmtDuration(u.compute.elapsedMs) + "</title></rect>";
  }).join("");
  document.getElementById("sparkline").innerHTML = bars || "<text x='16' y='64' fill='#8aa4b5'>No completed units yet</text>";

  document.getElementById("recentCards").innerHTML = (status.units || [])
    .slice(-4)
    .reverse()
    .map((u) => {
      return (
        "<article class='recent-card'><strong>" + u.unitId + "</strong> · " + (u.researchLabel || "") +
        "<div>" + (u.sliceProgress || u.inputLabel || "—") + "</div>" +
        "<div>" + (u.dataset || "—") + "</div>" +
        "<div>" + statusLabel(u) + (u.resultSummary ? " · " + u.resultSummary : "") + "</div>" +
        "<div>" + unitDuration(u, status.active) + "</div>" +
        (u.status === "verified" ? "<a href='/api/results/" + u.unitId + "' target='_blank'>View / Download Result</a>" : "") +
        "</article>"
      );
    })
    .join("");
}

function renderGpuReadout(status) {
  const view = window.PBDGpuReadout.gpuReadout(status);
  const root = document.getElementById("gpuReadout");
  if (!root) return;
  root.classList.remove("low", "active", "high", "unavailable");
  root.classList.add(view.load);
  root.title = view.title;
  document.getElementById("gpuReadoutName").textContent = view.name;
  document.getElementById("gpuReadoutMeta").textContent = view.meta;
  document.getElementById("gpuRingLabel").textContent = view.percentLabel;
  const ring = document.getElementById("gpuRingValue");
  ring.style.strokeDasharray = String(window.PBDGpuReadout.RING_CIRCUMFERENCE);
  ring.style.strokeDashoffset = String(view.ringOffset);
  const badge = document.getElementById("gpuLaneBadge");
  if (view.lane) {
    badge.textContent = view.lane;
    badge.classList.remove("hidden");
    badge.classList.toggle("run", view.lane === "WebGPU");
  } else {
    badge.textContent = "";
    badge.classList.add("hidden");
    badge.classList.remove("run");
  }
}

function renderActivityOverride(status) {
  const btn = document.getElementById("activityOverrideBtn");
  const autoBtn = document.getElementById("activityAutoBtn");
  const hint = document.getElementById("activityOverrideHint");
  if (!btn) return;
  const power = status.power || {};
  const override = power.activityOverride || "auto";
  const hold = power.hold || "none";
  const heldForActivity = hold === "user_active" || hold === "manual" || override === "hold";
  btn.dataset.action = heldForActivity ? "unpause" : "pause";
  btn.textContent = heldForActivity ? "Unpause" : "Pause";
  btn.className = "btn " + (heldForActivity ? "resume" : "pause") + (controlPending ? " pending" : "");
  btn.disabled = Boolean(status.paused) || controlPending;
  if (autoBtn) {
    autoBtn.classList.toggle("hidden", override === "auto");
    autoBtn.disabled = controlPending;
    autoBtn.classList.toggle("pending", controlPending);
  }
  if (hint && lastControlError) {
    hint.textContent = lastControlError;
    hint.classList.remove("hidden");
    hint.classList.add("error");
  } else if (hint) {
    hint.classList.remove("error");
    if (override === "run" && hold !== "on_battery") {
      hint.textContent = "Keeping work running while you use this computer. This lasts until you Pause, switch back to automatic pause, or restart.";
      hint.classList.remove("hidden");
    } else if (override === "hold") {
      hint.textContent = "Computing is paused. Unpause to keep working, or switch back to automatic pause.";
      hint.classList.remove("hidden");
    } else {
      hint.textContent = "";
      hint.classList.add("hidden");
    }
  }
}

function renderPowerSettings(status) {
  const power = status.power || {};
  const settings = power.settings || {};
  const statusEl = document.getElementById("powerStatus");
  if (statusEl) {
    const hold = power.holdMessage || (power.holdingWork ? "Paused" : "Running when work is available");
    const session = power.activityOverride === "run"
      ? "Unpaused for this session"
      : power.activityOverride === "hold"
        ? "Paused for this session"
        : "Automatic pause while using this computer";
    kv(statusEl, [
      ["Right now", hold || (power.keepAwake ? "Keeping this computer awake while work runs" : "Ready")],
      ["This session", session],
      ["Power", power.onBattery ? "On battery" : "Plugged in"],
      ["Sleep", power.wakeLockHeld || power.keepAwake ? "Staying awake while work runs" : "Can sleep when idle"],
    ]);
  }
  const focused = document.activeElement;
  const setCheck = (id, value) => {
    const el = document.getElementById(id);
    if (el && focused !== el) el.checked = Boolean(value);
  };
  setCheck("keepAwakePluggedIn", settings.keepAwakePluggedIn !== false);
  setCheck("keepAwakeOnBattery", settings.keepAwakeOnBattery === true);
  setCheck("runOnBattery", settings.runOnBattery === true);
  setCheck("pauseWhileInUse", settings.pauseWhileInUse !== false);
  const idleInput = document.getElementById("idleResumeMinutes");
  if (idleInput && focused !== idleInput) {
    const secs = Number(settings.idleResumeSeconds || power.idleResumeSeconds || 120);
    idleInput.value = String(Math.max(1, Math.round(secs / 60)));
  }
}

let lastStatus = null;

function glanceFrom(status, live) {
  if (!status) {
    return {
      key: "offline",
      label: "Offline",
      title: "Can't reach this device",
      sentence: "The dashboard cannot talk to the runner right now.",
    };
  }
  const cause = (live && (live.researchLabel || live.studyTitle)) || status.researchLabel || "this cause";
  if (status.paused) {
    return {
      key: "stopped",
      label: "Stopped",
      title: cause,
      sentence: "Lending is stopped. Resume when you want this device to work again.",
    };
  }
  const hold = (status.power && status.power.hold) || "none";
  const holdMessage = (status.power && status.power.holdMessage) || "";
  if (hold === "user_active") {
    return {
      key: "paused",
      label: "Paused",
      title: cause,
      sentence: "Paused because you're using this computer.",
    };
  }
  if (hold === "manual" || (status.power && status.power.activityOverride === "hold")) {
    return {
      key: "paused",
      label: "Paused",
      title: cause,
      sentence: "Paused by you.",
    };
  }
  if (hold === "on_battery") {
    return {
      key: "paused",
      label: "Paused",
      title: cause,
      sentence: holdMessage || "Paused while this computer is on battery.",
    };
  }
  if (status.coordinatorUrl && status.coordinatorConnected === false) {
    return {
      key: "error",
      label: "Offline",
      title: cause,
      sentence: status.coordinatorStatus || "Can't reach the coordinator. This device will keep trying.",
    };
  }
  const busy = live && (live.unitId || ["leasing", "downloading", "verifying_hash", "preparing", "computing", "hashing", "submitting"].includes(live.phase));
  if (busy && !(live && live.paused)) {
    return {
      key: "working",
      label: "Working",
      title: cause,
      sentence: "This device is lending compute right now.",
    };
  }
  return {
    key: "idle",
    label: "Idle",
    title: cause,
    sentence: "Idle, waiting for work.",
  };
}

function renderHero(status, live) {
  const hero = document.getElementById("nowWorking");
  const glance = glanceFrom(status, live || lastLiveProgress);
  if (hero) hero.dataset.glance = glance.key;
  const label = document.getElementById("glanceLabel");
  const sentence = document.getElementById("glanceSentence");
  const title = document.getElementById("nowWorkingTitle");
  if (label) label.textContent = glance.label;
  if (sentence) sentence.textContent = glance.sentence;
  if (title) title.textContent = glance.title;

  const balances = (status && status.balances) || {};
  const todayEl = document.getElementById("contribToday");
  const totalEl = document.getElementById("contribTotal");
  const earnEl = document.getElementById("contribEarn");
  if (todayEl) todayEl.textContent = String(balances.verifiedToday != null ? balances.verifiedToday : 0);
  if (totalEl) totalEl.textContent = String(balances.verifiedUniqueSlices != null ? balances.verifiedUniqueSlices : 0);
  if (earnEl) earnEl.textContent = "$" + Number(balances.realUsd || 0).toFixed(2);
  renderShare(status);
  syncGlanceChrome(glance);
}

let sharePanelOpen = false;
let sharePanelStats = null;

function currentShareStats(status) {
  if (!window.PBDShare) return { verifiedUnits: 0, causeId: "", causeName: "", noun: "slices" };
  return window.PBDShare.statsFromStatus(status || lastStatus || {});
}

function renderShare(status) {
  const share = window.PBDShare;
  const btn = document.getElementById("shareBtn");
  if (!share || !btn) return;
  const stats = currentShareStats(status);
  const canShare = share.canShareVolunteer(stats);
  btn.classList.toggle("hidden", !canShare);
  if (!canShare && sharePanelOpen) closeSharePanel();
  if (sharePanelOpen) fillSharePanel(sharePanelStats || stats);
}

function fillSharePanel(stats) {
  const share = window.PBDShare;
  if (!share) return;
  const text = share.volunteerShareText(stats);
  const researcher = share.researcherShareText();
  const textEl = document.getElementById("shareText");
  const researcherEl = document.getElementById("researcherShareText");
  if (textEl) textEl.textContent = text;
  if (researcherEl) researcherEl.textContent = researcher;
  const canvas = document.getElementById("sharePreview");
  if (canvas) share.drawShareCard(canvas, stats);
  const nativeBtn = document.getElementById("shareNativeBtn");
  if (nativeBtn) nativeBtn.classList.toggle("hidden", !(navigator.share));
}

function setShareStatus(message) {
  const el = document.getElementById("shareStatus");
  if (el) el.textContent = message || "";
}

function openSharePanel() {
  const share = window.PBDShare;
  const stats = currentShareStats(lastStatus);
  if (!share || !share.canShareVolunteer(stats)) return;
  const panel = document.getElementById("sharePanel");
  if (!panel) return;
  sharePanelOpen = true;
  sharePanelStats = stats;
  panel.classList.remove("hidden");
  fillSharePanel(stats);
  setShareStatus("");
}

function closeSharePanel() {
  sharePanelOpen = false;
  sharePanelStats = null;
  const panel = document.getElementById("sharePanel");
  if (panel) panel.classList.add("hidden");
}

function panelShareStats() {
  return sharePanelStats || currentShareStats(lastStatus);
}

function bindSharePanel() {
  const share = window.PBDShare;
  if (!share) return;
  const shareBtn = document.getElementById("shareBtn");
  const closeBtn = document.getElementById("shareCloseBtn");
  const panel = document.getElementById("sharePanel");
  if (shareBtn) shareBtn.addEventListener("click", openSharePanel);
  if (closeBtn) closeBtn.addEventListener("click", closeSharePanel);
  if (panel) {
    panel.addEventListener("click", function (ev) {
      if (ev.target === panel) closeSharePanel();
    });
  }
  document.addEventListener("keydown", function (ev) {
    if (ev.key === "Escape" && sharePanelOpen) closeSharePanel();
  });
  const nativeBtn = document.getElementById("shareNativeBtn");
  if (nativeBtn) {
    nativeBtn.addEventListener("click", async function () {
      const stats = panelShareStats();
      const text = share.volunteerShareText(stats);
      const url = share.volunteerShareUrl(stats.causeId);
      try {
        await navigator.share({ title: "Pale Blue Dot", text: text, url: url });
        setShareStatus("Shared.");
      } catch (err) {
        if (err && err.name !== "AbortError") setShareStatus("Share did not finish. You can copy the text instead.");
      }
    });
  }
  const xBtn = document.getElementById("shareXBtn");
  if (xBtn) {
    xBtn.addEventListener("click", function () {
      const stats = panelShareStats();
      share.openExternal(share.xIntentUrl(share.volunteerShareText(stats)));
    });
  }
  const copyBtn = document.getElementById("shareCopyBtn");
  if (copyBtn) {
    copyBtn.addEventListener("click", async function () {
      const stats = panelShareStats();
      await share.copyText(share.volunteerShareText(stats));
      setShareStatus("Copied.");
    });
  }
  const downloadBtn = document.getElementById("shareDownloadBtn");
  if (downloadBtn) {
    downloadBtn.addEventListener("click", function () {
      const canvas = document.getElementById("sharePreview");
      if (!canvas || !canvas.toBlob) return;
      canvas.toBlob(function (blob) {
        if (!blob) return;
        const href = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = href;
        link.download = "pale-blue-dot-share.png";
        document.body.appendChild(link);
        link.click();
        document.body.removeChild(link);
        URL.revokeObjectURL(href);
        setShareStatus("Card downloaded.");
      }, "image/png");
    });
  }
  const researcherCopy = document.getElementById("researcherCopyBtn");
  if (researcherCopy) {
    researcherCopy.addEventListener("click", async function () {
      await share.copyText(share.researcherShareText());
      setShareStatus("Researcher note copied.");
    });
  }
  const researcherMail = document.getElementById("researcherMailBtn");
  if (researcherMail) {
    researcherMail.addEventListener("click", function () {
      share.openExternal(share.mailtoUrl("Research computing with Pale Blue Dot", share.researcherShareText()));
    });
  }
  const researcherX = document.getElementById("researcherXBtn");
  if (researcherX) {
    researcherX.addEventListener("click", function () {
      share.openExternal(share.xIntentUrl(share.researcherShareText()));
    });
  }
}

function syncGlanceChrome(glance) {
  const phaseEl = document.getElementById("nowWorkingPhase");
  const detail = document.getElementById("nowWorkingDetail");
  const pulse = document.getElementById("nowWorkingPulse");
  const steps = document.getElementById("nowWorkingSteps");
  const barWrap = document.getElementById("nowWorkingBarWrap");
  const quiet = glance.key === "idle" || glance.key === "stopped" || glance.key === "offline";
  if (steps) steps.classList.toggle("hidden", quiet);
  if (barWrap) barWrap.classList.toggle("hidden", quiet && glance.key !== "working");
  if (glance.key === "stopped") {
    if (phaseEl) {
      phaseEl.textContent = "Lending stopped";
      phaseEl.className = "pill pause";
    }
    if (detail) detail.textContent = "Lending is stopped.";
    if (pulse) pulse.className = "pulse-dot idle";
  } else if (glance.key === "idle") {
    if (phaseEl) {
      phaseEl.textContent = "Waiting for work";
      phaseEl.className = "pill";
    }
    if (detail) detail.textContent = "Waiting for the next piece of work.";
    if (pulse) pulse.className = "pulse-dot idle";
  } else if (glance.key === "paused") {
    if (pulse) pulse.className = "pulse-dot idle";
  } else if (glance.key === "working") {
    if (barWrap) barWrap.classList.remove("hidden");
    if (steps) steps.classList.remove("hidden");
  }
}

function render(status) {
  if (controlPending && lastStatus) {
    status = Object.assign({}, status, {
      paused: lastStatus.paused,
      power: lastStatus.power,
    });
  }
  lastStatus = status;
  renderGpuReadout(status);
  renderProgress(status);
  renderUpdate(status);
  renderStorage(status);
  renderActivityOverride(status);
  renderHero(status, lastLiveProgress);
  renderDeviceStats(status);
  kv(document.getElementById("coordinator"), [
    ["Connection", status.coordinatorConnected ? "Connected" : (status.coordinatorUrl ? "Not connected" : "Not configured")],
    ["Coordinator", status.coordinatorUrl || "pilot-latest GitHub release"],
    ["Device", status.deviceId || "local only"],
    ["Status", status.coordinatorStatus || status.boincStatus || "—"],
    ["Verification", status.verificationStatus || "—"],
  ]);

  const hw = status.hardware;
  kv(document.getElementById("hardware"), [
    ["OS", hw.platformLabel + " " + hw.osRelease],
    ["CPU", hw.cpuModel],
    ["Cores", hw.cpuCores],
    ["RAM", hw.ramGb + " GB"],
    ["Arch", hw.arch],
    ["Node", hw.node],
  ]);

  const lane = status.computeLane || {};
  kv(document.getElementById("gpu"), [
    ["Active lane", (status.active && status.active.computeLane) || lane.active || "—"],
    ["Preference", lane.preference || "auto"],
    ["Lane status", (lane.selected && lane.selected.reason) || "—"],
  ]);
  const laneReason = document.getElementById("laneReason");
  laneReason.textContent = (lane.selected && lane.selected.reason) || "";
  const laneSelect = document.getElementById("laneSelect");
  if (document.activeElement !== laneSelect && lane.preference) laneSelect.value = lane.preference;
  const causeSelect = document.getElementById("causeSelect");
  if (status.researchCauses && causeSelect.options.length !== status.researchCauses.length) {
    const options = status.researchCauses
      .map((c) => "<option value='" + c.id + "'>" + c.cause + "</option>")
      .join("");
    causeSelect.innerHTML = options;
  }
  if (document.activeElement !== causeSelect && status.researchCause) causeSelect.value = status.researchCause;
  const currentCause = (status.researchCauses || []).find((c) => c.id === status.researchCause) || {};
  const missionLead = currentCause.missionLead || "";
  const missionName = currentCause.missionName || currentCause.cause || "Research";
  document.getElementById("researchLead").textContent = missionLead;
  document.getElementById("researchCauseName").textContent = missionName;
  document.getElementById("researchContext").textContent = currentCause.missionContext || "";
  document.title = missionLead + " " + missionName + " · Pale Blue Dot";
  const mission = status.mission || {};
  document.getElementById("researchStudy").textContent = mission.studyTitle || currentCause.studyTitle || "";
  document.getElementById("researchDataset").textContent = mission.dataset || currentCause.dataset || "";
  document.getElementById("researchLicense").textContent = mission.license || currentCause.license || "";

  renderPowerSettings(status);

  kv(document.getElementById("sandbox"), [
    ["Mode", status.sandbox.mode === "docker" ? "Docker --network=none" : "Local Process"],
    ["Network", status.sandbox.mode === "docker" ? "none" : "host process (no container)"],
    ["PID limit", status.limits.pidsLimit],
    ["Preset", status.preset],
  ]);

  const cpusInput = document.getElementById("cpus");
  const memoryInput = document.getElementById("memoryMb");
  if (document.activeElement !== cpusInput) cpusInput.value = status.limits.cpus;
  if (document.activeElement !== memoryInput) memoryInput.value = status.limits.memoryMb;

  const estimated = Number(status.balances.estimatedPaidTierUsd || 0);
  const estimateLabel =
    estimated > 0 && estimated < 0.0001
      ? "$" + estimated.toFixed(6) + " est."
      : estimated > 0 && estimated < 0.01
        ? "$" + estimated.toFixed(4) + " est."
        : "$" + estimated.toFixed(2) + " est.";
  const slices = Number(status.balances.verifiedUniqueSlices || 0);
  kv(document.getElementById("credits"), [
    ["Real Payout", "$" + Number(status.balances.realUsd || 0).toFixed(2) + " — No Real Payouts Yet"],
    ["Verified Unique Slices", slices + (slices === 1 ? " slice" : " slices")],
    ["Verified Compute Time", fmtComputeTime(status.balances.verifiedComputeMs || 0)],
    ["Phase 1 Simulated Credits", estimateLabel],
  ]);

  const notices = [];
  if (status.sandbox.mode !== "docker" && status.sandbox.mode !== "native") {
    notices.push("This device is running without full container isolation.");
  }
  if (status.recoveryNotice && status.recoveryNotice.message) {
    notices.push(status.recoveryNotice.message);
  }
  if (status.downloadRetry && status.downloadRetry.active && status.downloadRetry.message) {
    notices.push(status.downloadRetry.message);
  }
  if (status.datasetCacheWarning) {
    notices.push(status.datasetCacheWarning);
  } else if (status.datasetCache && status.datasetCache.warning) {
    notices.push(status.datasetCache.warning);
  }
  if (notices.length) {
    banner.textContent = notices.join(" ");
    banner.classList.remove("hidden");
  } else {
    banner.classList.add("hidden");
  }

  pauseBtn.dataset.paused = status.paused ? "1" : "0";
  pauseBtn.textContent = status.paused ? "Resume lending" : "Stop lending";
  pauseBtn.className = "btn ghost" + (controlPending ? " pending" : "");
  pauseBtn.disabled = controlPending;
  const holdingWork = Boolean(status.power && status.power.holdingWork);
  if (window.PBDWebGPU) window.PBDWebGPU.setPaused(status.paused || holdingWork);

  const continuousBtn = document.getElementById("continuousBtn");
  continuousBtn.dataset.enabled = status.continuous ? "1" : "0";
  continuousBtn.textContent = status.continuous ? "Continuous Mode: On" : "Continuous Mode: Off";

  const liveState = document.getElementById("liveState");
  const activeEmpty = document.getElementById("activeEmpty");
  const activeBody = document.getElementById("activeBody");
  const holdMessage = (status.power && status.power.holdMessage) || "";
  if (!status.active) {
    liveState.textContent = status.paused ? "paused" : holdMessage ? "held" : "idle";
    liveState.className = "pill" + (status.paused || holdMessage ? " pause" : "");
    activeEmpty.classList.remove("hidden");
    if (holdMessage) {
      activeEmpty.textContent = holdMessage;
    } else if (status.boincWaiting) {
      activeEmpty.textContent = status.boincStatus || "Waiting for BOINC scheduling server";
    } else if (lane.selected && lane.selected.waiting) {
      activeEmpty.textContent = lane.selected.reason;
    } else if (status.verificationStatus && String(status.verificationStatus).includes("waiting for a second")) {
      activeEmpty.textContent = status.verificationStatus;
    } else if (status.downloadRetry && status.downloadRetry.active && status.downloadRetry.message) {
      activeEmpty.textContent = status.downloadRetry.message;
    } else if (status.coordinatorUrl && status.coordinatorStatus) {
      activeEmpty.textContent = status.coordinatorStatus;
    } else if (status.catalogComplete && status.catalogComplete[status.researchCause]) {
      activeEmpty.textContent = status.catalogProgress || "This batch of work units is done.";
    } else if (!status.continuous && status.queueDrained) {
      activeEmpty.textContent =
        "All queued work units are complete. Turn Continuous Mode on to keep lending compute.";
    } else {
      activeEmpty.textContent = "Waiting for the coordinator to assign a unit.";
    }
    activeBody.classList.add("hidden");
  } else {
    const a = status.active;
    liveState.textContent = status.paused ? "paused" : holdMessage || a.role;
    liveState.className = "pill " + (status.paused || holdMessage ? "pause" : "run");
    activeEmpty.classList.add("hidden");
    activeBody.classList.remove("hidden");
    kv(document.getElementById("activeMeta"), [
      ["Unit", a.unitId],
      ["Role", a.role],
      ["Input", a.inputLabel || a.dataset || "—"],
      ["Result", a.resultSummary || (a.progress && a.progress.note) || "running"],
      ["PID", a.pid],
      ["Container", a.containerName || "—"],
    ]);
    document.getElementById("liveLog").textContent = (a.logs || [])
      .map((row) => row.line)
      .join("\n");
  }

  const unitsTotal = status.unitsTotal != null ? Number(status.unitsTotal) : (status.units || []).length;
  const unitsHint = document.getElementById("unitsHistoryHint");
  if (unitsHint) {
    unitsHint.textContent = status.unitsTruncated
      ? "Showing the latest " + formatCount((status.units || []).length) + " of " + formatCount(unitsTotal) + " units. Export JSON for the full history."
      : "";
  }
  document.getElementById("unitsBody").innerHTML = (status.units || [])
    .map((u) => {
      return (
        "<tr>" +
        "<td>" + u.unitId + "</td>" +
        "<td>" + (u.researchLabel || "Lung Cancer") + "</td>" +
        "<td>" + (u.sliceProgress || u.inputLabel || u.studyTitle || "—") + "</td>" +
        "<td>" + (u.resultSummary || "—") +
          (u.status === "verified" ? " <a href='/api/results/" + u.unitId + "' target='_blank'>View / Download Result</a>" : "") +
          "</td>" +
        "<td class='status-" + u.status + "'>" + statusLabel(u) + "</td>" +
        "<td class='duration'>" + unitDuration(u, status.active) + "</td>" +
        "<td class='hash'>" + (u.sha256 || "—") + "</td>" +
        "<td class='hash'>" + shortHash(u.compute && u.compute.sha256) + "</td>" +
        "<td class='hash'>" + shortHash(u.verify && u.verify.sha256) + "</td>" +
        "</tr>"
      );
    })
    .join("");

  const ledgerHint = document.getElementById("ledgerHistoryHint");
  if (ledgerHint) {
    ledgerHint.textContent = status.ledgerTruncated
      ? "Showing the latest " + formatCount((status.ledger || []).length) + " of " + formatCount(status.ledgerLength || 0) + " ledger entries. Export JSON for the full history."
      : "";
  }
  document.getElementById("ledgerBody").innerHTML = (status.ledger || [])
    .slice()
    .reverse()
    .map((e) => {
      const p = e.payload || {};
      const detail = p.sha256
        ? p.sha256
        : p.credits != null
          ? p.credits + " credits / $" + p.usd
          : p.reason || p.role || "";
      return (
        "<tr>" +
        "<td>" + e.seq + "</td>" +
        "<td>" + e.ts.replace("T", " ").replace("Z", "") + "</td>" +
        "<td>" + e.type + "</td>" +
        "<td>" + (p.unitId || "—") + "</td>" +
        "<td class='hash'>" + detail + "</td>" +
        "<td class='hash'>" + e.hash + "</td>" +
        "</tr>"
      );
    })
    .join("");
}

function fmtBytes(n) {
  const value = Math.max(0, Number(n) || 0);
  if (value < 1024) return Math.round(value) + " B";
  if (value < 1024 * 1024) return (value / 1024).toFixed(1) + " KB";
  if (value < 1024 * 1024 * 1024) return (value / (1024 * 1024)).toFixed(1) + " MB";
  return (value / (1024 * 1024 * 1024)).toFixed(2) + " GB";
}

function fmtRate(bps) {
  const value = Math.max(0, Number(bps) || 0);
  if (!value) return "—";
  return fmtBytes(value) + "/s";
}

function fmtEta(ms) {
  if (ms == null || !Number.isFinite(Number(ms))) return "—";
  return fmtDuration(ms);
}

function escapeHtml(text) {
  return String(text == null ? "" : text)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function phaseIndex(phase) {
  const order = ["leasing", "downloading", "verifying_hash", "preparing", "computing", "hashing", "submitting", "waiting_quorum"];
  return order.indexOf(phase);
}

function renderPhaseSteps(live, busy) {
  const steps = document.getElementById("nowWorkingSteps");
  if (!steps) return;
  const list = live.steps || [];
  const calm = Boolean(live.paused || live.activityHold || !busy);
  const current = calm ? -1 : phaseIndex(live.phase);
  if (steps.children.length !== list.length) {
    steps.innerHTML = list
      .map((step) => "<li>" + escapeHtml(step.label) + "</li>")
      .join("");
  }
  Array.prototype.forEach.call(steps.children, (item, index) => {
    const step = list[index] || {};
    item.textContent = step.label || "";
    item.className = current < 0 ? "" : index < current ? "done" : index === current ? "current" : "";
  });
  steps.classList.toggle("calm", calm || current < 0);
}

let lastLiveProgress = null;
let lastLiveFetchMs = 0;
let lastLivePulse = -1;

function renderLiveProgress(live) {
  if (!live) return;
  const pulseValue = Number(live.pulse) || 0;
  if (pulseValue < lastLivePulse) return;
  lastLivePulse = pulseValue;
  lastLiveProgress = live;
  lastLiveFetchMs = Date.now();
  const title = document.getElementById("nowWorkingTitle");
  const study = document.getElementById("nowWorkingStudy");
  const phaseEl = document.getElementById("nowWorkingPhase");
  const pulse = document.getElementById("nowWorkingPulse");
  const detail = document.getElementById("nowWorkingDetail");
  const bar = document.getElementById("nowWorkingBar");
  const stats = document.getElementById("nowWorkingStats");
  const last = document.getElementById("nowWorkingLast");
  const steps = document.getElementById("nowWorkingSteps");
  const log = document.getElementById("activityLog");
  if (!title) return;

  const busy = live.unitId || ["leasing", "downloading", "verifying_hash", "preparing", "computing", "hashing", "submitting"].includes(live.phase);
  title.textContent = live.researchLabel || live.studyTitle || (lastStatus && lastStatus.researchLabel) || "Waiting for work";
  study.textContent = live.sliceLabel || (busy ? (live.studyTitle || live.detail || "Working on this slice.") : "No slice is running right now.");
  const holdMessage = live.activityHold ? (live.phaseLabel || live.detail) : "";
  phaseEl.textContent = holdMessage || live.phaseLabel || "Waiting for work";
  phaseEl.className = "pill" + (live.paused || live.activityHold ? " pause" : busy ? " run" : "");
  pulse.className = "pulse-dot" + (busy && !live.paused && !live.activityHold ? "" : " idle");
  if (holdMessage) {
    study.textContent = live.sliceLabel || live.studyTitle || "Lending will resume when this computer is free.";
  }
  pulse.dataset.pulse = String(live.pulse || 0);
  renderHero(lastStatus, live);

  renderPhaseSteps(live, busy);

  if (live.determinate && live.percent != null) {
    bar.classList.remove("indeterminate");
    bar.style.width = Math.max(2, live.percent) + "%";
  } else if (busy && !live.paused && !live.activityHold) {
    bar.classList.add("indeterminate");
    bar.style.width = "";
  } else {
    bar.classList.remove("indeterminate");
    bar.style.width = "0";
  }

  const elapsed = live.elapsedMs || 0;
  if (!busy && !live.activityHold && !live.paused) {
    detail.textContent = live.detail || live.phaseLabel || "Waiting for work.";
  } else {
    detail.textContent =
      (live.detail || live.phaseLabel || "Working") +
      " · " +
      fmtDuration(elapsed) +
      " elapsed" +
      (live.etaMs != null ? " · about " + fmtEta(live.etaMs) + " left" : "");
  }

  const rows = [];
  rows.push(["Elapsed", fmtDuration(elapsed)]);
  rows.push(["Time left", live.etaMs != null ? fmtEta(live.etaMs) : "—"]);
  if (live.laneLabel) rows.push(["Using", live.laneLabel]);
  if (live.phase === "downloading" || (live.download && live.download.bytesDone)) {
    const done = live.download && live.download.bytesDone;
    const total = live.download && live.download.bytesTotal;
    rows.push(["Downloaded", fmtBytes(done) + (total ? " of " + fmtBytes(total) : "")]);
    rows.push(["Speed", fmtRate(live.download && live.download.bytesPerSec)]);
  }
  if (live.phase === "verifying_hash" && live.hash) {
    rows.push(["Checked", fmtBytes(live.hash.bytesDone) + (live.hash.bytesTotal ? " of " + fmtBytes(live.hash.bytesTotal) : "")]);
  }
  if (live.phase === "preparing" && live.prepare && live.prepare.total) {
    rows.push(["Prepared", (live.prepare.done || 0) + " of " + live.prepare.total]);
  }
  if (live.phase === "computing" && live.compute) {
    if (live.compute.total) rows.push(["Slices done", (live.compute.done || 0) + " of " + live.compute.total]);
    else if (live.compute.dispatches) rows.push(["GPU steps", String(live.compute.dispatches)]);
  }
  if (live.percent != null) rows.push(["This step", live.percent + "%"]);
  stats.innerHTML = rows
    .map(([k, v]) => "<div><dt>" + escapeHtml(k) + "</dt><dd>" + escapeHtml(v) + "</dd></div>")
    .join("");

  if (live.lastCompleted && live.lastCompleted.unitId) {
    last.textContent =
      "Last finished: " +
      (live.lastCompleted.label || live.lastCompleted.unitId) +
      " · " +
      fmtDuration(live.lastCompleted.elapsedMs) +
      (live.lastCompleted.atMs ? " · " + new Date(live.lastCompleted.atMs).toLocaleTimeString() : "");
  } else {
    last.textContent = "";
  }

  const events = (live.events || []).slice().reverse();
  log.innerHTML = events.length
    ? events
        .map((row) => {
          const when = row.t ? new Date(row.t).toLocaleTimeString() : "";
          return "<li><time>" + escapeHtml(when) + "</time>" + escapeHtml(row.line || "") + "</li>";
        })
        .join("")
    : "<li>No activity yet. This list updates as each step starts.</li>";
}

function tickLiveClock() {
  if (!lastLiveProgress) return;
  const extra = Date.now() - lastLiveFetchMs;
  const live = Object.assign({}, lastLiveProgress, {
    elapsedMs: (lastLiveProgress.elapsedMs || 0) + extra,
    pulse: (lastLiveProgress.pulse || 0) + Math.floor(extra / 250),
  });
  const detail = document.getElementById("nowWorkingDetail");
  if (detail) {
    const glance = glanceFrom(lastStatus, live);
    if (glance.key === "stopped") {
      detail.textContent = "Lending is stopped.";
    } else if (glance.key === "idle") {
      detail.textContent = "Waiting for the next piece of work.";
    } else {
      detail.textContent =
        (live.detail || live.phaseLabel || "Working") +
        " · " +
        fmtDuration(live.elapsedMs) +
        " elapsed" +
        (live.etaMs != null ? " · about " + fmtEta(Math.max(0, live.etaMs - extra)) + " left" : "");
    }
  }
  const pulse = document.getElementById("nowWorkingPulse");
  if (pulse && pulse.classList.contains("idle") === false) {
    pulse.style.transform = pulse.dataset.beat === "1" ? "scale(1)" : "scale(1.12)";
    pulse.dataset.beat = pulse.dataset.beat === "1" ? "0" : "1";
  }
}

async function refreshProgress() {
  const epoch = statusEpoch;
  try {
    const res = await fetch("/api/progress");
    if (!res.ok) return;
    if (epoch !== statusEpoch || controlPending) return;
    renderLiveProgress(await res.json());
  } catch (err) {
    console.warn("progress refresh failed", err);
  }
}

async function refresh() {
  const epoch = statusEpoch;
  try {
    const res = await fetch("/api/status");
    if (!res.ok) throw new Error("status " + res.status);
    const status = await res.json();
    if (epoch !== statusEpoch || controlPending) return status;
    render(status);
    return status;
  } catch (err) {
    renderHero(null, lastLiveProgress);
    throw err;
  }
}

function formatSliceTime(ms) {
  if (ms == null || !Number.isFinite(Number(ms))) return "—";
  return fmtDuration(ms);
}

function renderDeviceStats(status) {
  const throughput = (status && status.throughput) || {};
  const hourEl = document.getElementById("throughputHour");
  const dayEl = document.getElementById("throughputDay");
  const avgEl = document.getElementById("throughputAvg");
  const hintEl = document.getElementById("throughputHint");
  if (hourEl) hourEl.textContent = formatCount(throughput.verifiedLastHour);
  if (dayEl) dayEl.textContent = formatCount(throughput.verifiedLast24Hours);
  if (avgEl) avgEl.textContent = formatSliceTime(throughput.averageSliceMs);
  if (hintEl) {
    hintEl.textContent = throughput.hasVerifiedWork
      ? "Average time uses verified slices that recorded a compute time."
      : "No verified slices yet, so the pace is not available.";
  }
  renderDeviceBenchmark((status && status.deviceBenchmark) || {});
}

function renderDeviceBenchmark(bench) {
  const startBtn = document.getElementById("deviceBenchmarkBtn");
  const cancelBtn = document.getElementById("deviceBenchmarkCancelBtn");
  const progressWrap = document.getElementById("deviceBenchmarkProgressWrap");
  const progressText = document.getElementById("deviceBenchmarkProgress");
  const bar = document.getElementById("deviceBenchmarkBar");
  const resultBox = document.getElementById("deviceBenchmarkResult");
  const errorEl = document.getElementById("deviceBenchmarkError");
  const running = !!bench.running;
  if (startBtn) startBtn.disabled = running;
  if (cancelBtn) cancelBtn.classList.toggle("hidden", !running);
  if (progressWrap) progressWrap.classList.toggle("hidden", !running);
  if (progressText) progressText.textContent = running ? (bench.message || "Running the device test.") : "";
  if (bar) bar.style.width = Math.max(0, Math.min(100, Number(bench.progress) || 0)) + "%";
  if (errorEl) {
    errorEl.textContent = (!running && (bench.phase === "error" || bench.phase === "cancelled"))
      ? (bench.message || "")
      : "";
  }
  const last = bench.last;
  if (!resultBox) return;
  if (!last) {
    resultBox.classList.add("hidden");
    return;
  }
  resultBox.classList.remove("hidden");
  const scoreEl = document.getElementById("deviceBenchmarkScore");
  const hint = document.getElementById("deviceBenchmarkScoreHint");
  const compare = document.getElementById("deviceBenchmarkCompare");
  if (scoreEl) scoreEl.textContent = last.score != null ? String(last.score) : "—";
  if (hint) hint.textContent = "Overall score from this short fixed test";
  const gpuText = last.gpuSkipped
    ? "Skipped (no graphics chip)"
    : (last.gpuScore != null ? String(last.gpuScore) : "—");
  const verified = last.estimatedVerifiedSlicesPerHour;
  kv(document.getElementById("deviceBenchmarkMeta"), [
    ["Graphics chip score", gpuText],
    ["Processor score", last.cpuScore != null ? String(last.cpuScore) : "—"],
    ["Estimated slices per hour", verified != null ? String(verified) : "—"],
  ]);
  if (compare) {
    const comparison = last.comparison || {};
    compare.textContent = comparison.message
      || (comparison.enoughResults && comparison.fasterThanPercent != null
        ? ("Faster than " + comparison.fasterThanPercent + "% of devices.")
        : "");
  }
}

async function startDeviceBenchmark() {
  const errorEl = document.getElementById("deviceBenchmarkError");
  if (errorEl) errorEl.textContent = "";
  try {
    const data = await post("/api/device-benchmark/start");
    if (data.error) throw new Error(data.error);
    renderDeviceBenchmark(data);
  } catch (err) {
    if (errorEl) errorEl.textContent = err.message || "The device test could not start.";
  }
}

async function cancelDeviceBenchmark() {
  try {
    const data = await post("/api/device-benchmark/cancel");
    renderDeviceBenchmark(data);
  } catch (err) {
    const errorEl = document.getElementById("deviceBenchmarkError");
    if (errorEl) errorEl.textContent = err.message || "The device test could not be cancelled.";
  }
}

async function boot() {
  if (window.PBDWebGPU) {
    try {
      await window.PBDWebGPU.initWebGPU();
    } catch (err) {
      console.warn("WebGPU init failed", err);
    }
    await window.PBDWebGPU.hello();
    setInterval(() => window.PBDWebGPU.hello(), 1500);
    setInterval(async () => {
      try {
        const status = await refresh();
        window.PBDWebGPU.setPaused(status.paused || (status.power && status.power.holdingWork));
        await window.PBDWebGPU.pump(() => Promise.resolve(status));
      } catch (err) {
        console.warn("status refresh failed", err);
      }
    }, 300);
  }
  try {
    await refresh();
  } catch (err) {
    console.warn("status refresh failed", err);
  }
  try {
    const status = await fetch("/api/status").then((res) => res.json());
    if (status.update && status.update.installed && !status.update.offline && (status.update.phase === "idle" || status.update.phase === "disabled")) {
      await post("/api/update/check");
    }
  } catch (err) {
    console.warn("Update check failed", err);
  }
  try {
    await refresh();
  } catch (err) {
    console.warn("status refresh failed", err);
  }
  await refreshProgress();
  setInterval(() => {
    refresh().catch((err) => console.warn("status refresh failed", err));
  }, 400);
  setInterval(refreshProgress, 1000);
  setInterval(tickLiveClock, 1000);
}

bindSharePanel();

document.getElementById("sliceMap").addEventListener("click", (ev) => {
  const tile = ev.target.closest(".slice-tile");
  if (!tile || tile.dataset.status !== "verified" || !tile.dataset.unit) return;
  window.open("/api/results/" + tile.dataset.unit, "_blank");
});
document.getElementById("sliceMap").addEventListener("mousemove", (ev) => {
  const tile = ev.target.closest(".slice-tile");
  const tip = document.getElementById("sliceTip");
  if (!tile) {
    tip.classList.add("hidden");
    return;
  }
  tip.textContent = tile.getAttribute("title") || "";
  tip.classList.remove("hidden");
  tip.style.left = ev.clientX + 12 + "px";
  tip.style.top = ev.clientY + 12 + "px";
});
document.getElementById("sliceMap").addEventListener("mouseleave", () => {
  document.getElementById("sliceTip").classList.add("hidden");
});

const deviceBenchmarkBtn = document.getElementById("deviceBenchmarkBtn");
const deviceBenchmarkCancelBtn = document.getElementById("deviceBenchmarkCancelBtn");
if (deviceBenchmarkBtn) deviceBenchmarkBtn.addEventListener("click", startDeviceBenchmark);
if (deviceBenchmarkCancelBtn) deviceBenchmarkCancelBtn.addEventListener("click", cancelDeviceBenchmark);

boot();
