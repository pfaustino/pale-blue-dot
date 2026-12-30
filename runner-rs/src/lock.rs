use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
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
                        if existing.pid != std::process::id() && lock_holder_running(&existing) {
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

fn lock_holder_running(lock: &LockInfo) -> bool {
    process_is_runner(lock.pid)
}

pub fn process_is_runner(pid: u32) -> bool {
    if pid == 0 || !pid_exists(pid) {
        return false;
    }
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
        ProcessRefreshKind::new()
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always),
    );
    let Some(process) = sys.process(Pid::from_u32(pid)) else {
        return false;
    };
    let name = process.name().to_string_lossy().to_ascii_lowercase();
    let exe = process
        .exe()
        .map(|path| path.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if is_runner_binary(&name) || is_runner_binary(&exe) {
        return true;
    }
    if is_node_binary(&name) || is_node_binary(&exe) {
        let cmd = process
            .cmd()
            .iter()
            .map(|part| part.to_string_lossy().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        return cmd.contains("pale-blue-dot") || cmd.contains("runner");
    }
    false
}

fn is_runner_binary(value: &str) -> bool {
    let trimmed = value.rsplit(['/', '\\']).next().unwrap_or(value);
    trimmed.contains("pale-blue-dot-rs")
}

fn is_node_binary(value: &str) -> bool {
    let trimmed = value.rsplit(['/', '\\']).next().unwrap_or(value);
    trimmed == "node" || trimmed == "node.exe"
}

pub fn pid_is_running(pid: u32) -> bool {
    pid_exists(pid)
}

fn pid_exists(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let result = unsafe { libc_kill(pid as i32, 0) };
        if result == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(1)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::RawHandle;
        type Handle = RawHandle;
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
            fn CloseHandle(handle: Handle) -> i32;
            fn GetExitCodeProcess(handle: Handle, code: *mut u32) -> i32;
        }
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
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
