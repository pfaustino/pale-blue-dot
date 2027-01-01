//! Start Pale Blue Dot with a normal user token after an installer launch.
//!
//! Inno Setup enables Redirection Guard on Setup. With `PrivilegesRequired=lowest`,
//! `[Run]` children inherit `TOKEN_ENFORCE_REDIRECTION_TRUST`. WMI
//! `Win32_Process.Create` keeps that token, so a WMI relaunch stays guarded and
//! the app can restart itself forever. Task Scheduler starts the process with a
//! fresh interactive-user token. `explorer.exe` hands the launch to the desktop
//! shell. Neither path is a child of the guarded process.
//!
//! A guarded process may relaunch itself only once. If the new copy is still
//! guarded, it keeps running instead of starting another copy.

use anyhow::Result;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

const RELAUNCH_MARKER_MAX_AGE: Duration = Duration::from_secs(60);
static RELAUNCH_ATTEMPTED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    Continue,
    RelaunchOnce,
}

pub fn guard_relaunch_action(guarded: bool, already_relaunched: bool) -> GuardAction {
    if guarded && !already_relaunched {
        GuardAction::RelaunchOnce
    } else {
        GuardAction::Continue
    }
}

pub fn redirection_guard_enforced() -> bool {
    #[cfg(windows)]
    {
        windows_redirection_guard_enforced()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// If this process inherited Redirection Guard, start one clean copy and tell
/// the caller to exit. A second guarded start continues instead of looping.
pub fn relaunch_if_redirection_guard_enforced() -> bool {
    let guarded = redirection_guard_enforced();
    let already = RELAUNCH_ATTEMPTED.load(Ordering::SeqCst) || recent_relaunch_marker();
    match guard_relaunch_action(guarded, already) {
        GuardAction::Continue => {
            if guarded {
                eprintln!(
                    "Pale Blue Dot is still running with the installer's folder protection. Dataset folders that are junctions may be opened by their real path."
                );
            }
            clear_relaunch_marker();
            false
        }
        GuardAction::RelaunchOnce => {
            RELAUNCH_ATTEMPTED.store(true, Ordering::SeqCst);
            write_relaunch_marker();
            let Ok(exe) = std::env::current_exe() else {
                return false;
            };
            let args: Vec<String> = std::env::args().skip(1).collect();
            let cwd = std::env::current_dir().ok();
            match launch_independent(&exe, &args, cwd.as_deref()) {
                Ok(()) => true,
                Err(err) => {
                    eprintln!(
                        "Pale Blue Dot could not restart without the installer folder protection: {err}"
                    );
                    false
                }
            }
        }
    }
}

pub fn launch_independent(exe: &Path, args: &[String], cwd: Option<&Path>) -> Result<()> {
    #[cfg(windows)]
    {
        windows_launch_independent(exe, args, cwd)
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(exe);
        cmd.args(args);
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }
}

fn marker_path() -> std::path::PathBuf {
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        return Path::new(&base)
            .join("PaleBlueDot")
            .join("guard-relaunch.stamp");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Path::new(&home)
            .join(".local")
            .join("share")
            .join("PaleBlueDot")
            .join("guard-relaunch.stamp");
    }
    std::env::temp_dir().join("pale-blue-dot-guard-relaunch.stamp")
}

fn recent_relaunch_marker() -> bool {
    let path = marker_path();
    let Ok(meta) = std::fs::metadata(&path) else {
        return false;
    };
    meta.modified()
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .map(|age| age <= RELAUNCH_MARKER_MAX_AGE)
        .unwrap_or(false)
}

fn write_relaunch_marker() {
    let path = marker_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, b"1");
}

fn clear_relaunch_marker() {
    let _ = std::fs::remove_file(marker_path());
}

#[cfg(windows)]
fn windows_redirection_guard_enforced() -> bool {
    process_redirection_guard_enforced(std::process::id()).unwrap_or(false)
}

#[cfg(windows)]
pub fn process_redirection_guard_enforced(pid: u32) -> Option<bool> {
    #[repr(C)]
    struct Policy {
        flags: u32,
    }
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessMitigationPolicy(
            process: *mut std::ffi::c_void,
            mitigation_policy: i32,
            buffer: *mut std::ffi::c_void,
            length: usize,
        ) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const PROCESS_REDIRECTION_TRUST_POLICY: i32 = 16;
    unsafe {
        let handle = if pid == std::process::id() {
            GetCurrentProcess()
        } else {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
        };
        if handle.is_null() {
            return None;
        }
        let mut policy = Policy { flags: 0 };
        let ok = GetProcessMitigationPolicy(
            handle,
            PROCESS_REDIRECTION_TRUST_POLICY,
            &mut policy as *mut Policy as *mut std::ffi::c_void,
            std::mem::size_of::<Policy>(),
        );
        if pid != std::process::id() {
            CloseHandle(handle);
        }
        if ok == 0 {
            None
        } else {
            Some((policy.flags & 0x1) != 0)
        }
    }
}

#[cfg(windows)]
fn windows_launch_independent(exe: &Path, args: &[String], cwd: Option<&Path>) -> Result<()> {
    if scheduled_task_launch(exe, args, cwd).is_ok() {
        log_child_mitigation(exe);
        return Ok(());
    }
    explorer_launch(exe)?;
    log_child_mitigation(exe);
    Ok(())
}

#[cfg(windows)]
fn scheduled_task_launch(exe: &Path, args: &[String], cwd: Option<&Path>) -> Result<()> {
    let task = format!("PaleBlueDotCleanLaunch{}", std::process::id());
    let command = windows_command_line(exe, args);
    let script = std::env::temp_dir().join(format!("pbd-clean-launch-{}.cmd", std::process::id()));
    let mut body = String::from("@echo off\r\n");
    if let Some(cwd) = cwd {
        body.push_str(&format!("cd /d \"{}\"\r\n", cwd.display()));
    }
    for (key, value) in std::env::vars() {
        if key.starts_with("PBD_") {
            body.push_str(&format!("set \"{key}={value}\"\r\n"));
        }
    }
    body.push_str(&format!("start \"\" {command}\r\n"));
    std::fs::write(&script, body)?;
    let tr = format!("\"{}\"", script.display());
    let mut create = Command::new("schtasks.exe")
        .args([
            "/Create", "/F", "/TN", &task, "/TR", &tr, "/SC", "ONCE", "/ST", "00:00", "/IT",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !create.success() {
        create = Command::new("schtasks.exe")
            .args([
                "/Create", "/F", "/TN", &task, "/TR", &tr, "/SC", "ONCE", "/ST", "00:00",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
    }
    if !create.success() {
        anyhow::bail!("schtasks create failed");
    }
    let run = Command::new("schtasks.exe")
        .args(["/Run", "/TN", &task])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    std::thread::sleep(Duration::from_millis(800));
    let _ = Command::new("schtasks.exe")
        .args(["/Delete", "/F", "/TN", &task])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if run.success() {
        Ok(())
    } else {
        anyhow::bail!("schtasks run failed");
    }
}

#[cfg(windows)]
fn explorer_launch(exe: &Path) -> Result<()> {
    let status = Command::new("explorer.exe")
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        anyhow::bail!("Explorer could not start {}", exe.display());
    }
}

#[cfg(windows)]
fn log_child_mitigation(exe: &Path) {
    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    std::thread::sleep(Duration::from_millis(400));
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    for (pid, process) in sys.processes() {
        let process_name = process.name().to_string_lossy().to_ascii_lowercase();
        if process_name == name
            || process_name.trim_end_matches(".exe") == name.trim_end_matches(".exe")
        {
            if let Some(enforced) = process_redirection_guard_enforced(pid.as_u32()) {
                eprintln!(
                    "clean launch pid={} redirection_guard={}",
                    pid.as_u32(),
                    if enforced { "enforced" } else { "off" }
                );
            }
        }
    }
}

#[cfg(windows)]
fn windows_command_line(exe: &Path, args: &[String]) -> String {
    let mut parts = vec![windows_quote(&exe.display().to_string())];
    for arg in args {
        parts.push(windows_quote(arg));
    }
    parts.join(" ")
}

#[cfg(windows)]
fn windows_quote(value: &str) -> String {
    if value.is_empty() {
        return "\"\"".into();
    }
    if !value.chars().any(|c| c.is_whitespace() || c == '"') {
        return value.to_string();
    }
    format!("\"{}\"", value.replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_relaunch_happens_only_once() {
        assert_eq!(guard_relaunch_action(false, false), GuardAction::Continue);
        assert_eq!(
            guard_relaunch_action(true, false),
            GuardAction::RelaunchOnce
        );
        assert_eq!(guard_relaunch_action(true, true), GuardAction::Continue);
        assert_eq!(guard_relaunch_action(false, true), GuardAction::Continue);
    }

    #[test]
    fn redirection_guard_is_off_in_a_normal_test_process() {
        assert!(!redirection_guard_enforced());
        assert!(!relaunch_if_redirection_guard_enforced());
    }
}
