"use strict";

const fs = require("fs");
const path = require("path");

function pidAlive(pid) {
  if (!pid || !Number.isFinite(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return err && err.code === "EPERM";
  }
}

function readLock(lockPath) {
  try {
    return JSON.parse(fs.readFileSync(lockPath, "utf8"));
  } catch {
    return null;
  }
}

function alreadyRunningMessage(lock) {
  const pid = lock && lock.pid ? lock.pid : "unknown";
  const port = lock && lock.port ? lock.port : 4180;
  return (
    "Pale Blue Dot Runner is already running (PID " +
    pid +
    "). Close the other window first, or open http://localhost:" +
    port +
    "."
  );
}

function acquireLock(dataDir, info) {
  fs.mkdirSync(dataDir, { recursive: true });
  const lockPath = path.join(dataDir, "runner.lock");
  const payload = {
    pid: process.pid,
    port: info && info.port ? info.port : 4180,
    startedAt: new Date().toISOString(),
  };

  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const fd = fs.openSync(lockPath, "wx");
      fs.writeFileSync(fd, JSON.stringify(payload, null, 2));
      fs.closeSync(fd);
      return {
        lockPath,
        release() {
          releaseLock(lockPath);
        },
      };
    } catch (err) {
      if (!err || err.code !== "EEXIST") throw err;
      const existing = readLock(lockPath);
      if (existing && pidAlive(Number(existing.pid)) && Number(existing.pid) !== process.pid) {
        const error = new Error(alreadyRunningMessage(existing));
        error.code = "RUNNER_LOCKED";
        error.lock = existing;
        throw error;
      }
      try {
        fs.unlinkSync(lockPath);
      } catch {
        /* another process may have reclaimed it */
      }
    }
  }

  const leftover = readLock(lockPath);
  const error = new Error(alreadyRunningMessage(leftover || payload));
  error.code = "RUNNER_LOCKED";
  throw error;
}

function releaseLock(lockPath) {
  try {
    const existing = readLock(lockPath);
    if (existing && Number(existing.pid) !== process.pid) return;
    fs.unlinkSync(lockPath);
  } catch {
    /* already gone */
  }
}

module.exports = { acquireLock, releaseLock, pidAlive, alreadyRunningMessage };
