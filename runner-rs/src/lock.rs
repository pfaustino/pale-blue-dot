use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockInfo {
    pub pid: u32,
    pub port: u16,
    pub started_at: String,
}

#[derive(Debug, Error)]
pub enum LockError {
    #[error("Pale Blue Dot Runner is already running (PID {pid}). Opening http://localhost:{port}.")]
    Locked { pid: u32, port: u16 },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub struct RunnerLock {
    path: PathBuf,
}

impl RunnerLock {
    pub fn acquire(data_dir: &Path, port: u16) -> Result<Self, LockError> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join("runner.lock");
        let payload = LockInfo {
            pid: std::process::id(),
            port,
            started_at: chrono::Utc::now().to_rfc3339(),
        };
        for _ in 0..3 {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    file.write_all(serde_json::to_string_pretty(&payload).unwrap().as_bytes())?;
                    file.sync_all()?;
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Some(existing) = read_lock(&path) {
                        if pid_alive(existing.pid) && existing.pid != std::process::id() {
                            return Err(LockError::Locked {
                                pid: existing.pid,
                                port: existing.port,
                            });
                        }
                    }
                    let _ = fs::remove_file(&path);
                }
                Err(err) => return Err(err.into()),
            }
        }
        let leftover = read_lock(&path);
        Err(LockError::Locked {
            pid: leftover.as_ref().map(|l| l.pid).unwrap_or(payload.pid),
            port: leftover.as_ref().map(|l| l.port).unwrap_or(port),
        })
    }

    pub fn release(&self) {
        if let Some(existing) = read_lock(&self.path) {
            if existing.pid != std::process::id() {
                return;
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for RunnerLock {
    fn drop(&mut self) {
        self.release();
    }
}

fn read_lock(path: &Path) -> Option<LockInfo> {
    let text = fs::read_to_string(path).ok()?;
    if let Ok(info) = serde_json::from_str::<LockInfo>(&text) {
        return Some(info);
    }
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(LockInfo {
        pid: value.get("pid")?.as_u64()? as u32,
        port: value.get("port").and_then(|v| v.as_u64()).unwrap_or(4180) as u16,
        started_at: value
            .get("started_at")
            .or_else(|| value.get("startedAt"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        unsafe { libc_kill(pid as i32, 0) == 0 }
    }
    #[cfg(windows)]
    {
        std::path::Path::new(&format!("\\\\.\\pipe\\")).exists() || {
            use std::process::Command;
            Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}")])
                .output()
                .ok()
                .map(|out| String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()))
                .unwrap_or(false)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

#[cfg(unix)]
unsafe fn libc_kill(pid: i32, sig: i32) -> i32 {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    kill(pid, sig)
}
