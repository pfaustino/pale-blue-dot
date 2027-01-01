//! Launch Windows processes the way Explorer would: without inheriting an
//! installer's Redirection Guard mitigation.
//!
//! Inno Setup enables Redirection Guard on Setup. When `PrivilegesRequired=lowest`,
//! `[Run]` children inherit that mitigation. A guarded process cannot follow an
//! NTFS junction created by a normal user, which surfaces as os error 448
//! ("The path cannot be traversed because it contains an untrusted mount point").
//! The mitigation cannot be cleared on a running process, and a guarded parent
//! cannot reliably start a child without it. Hand the launch to WMI or the
//! already-running Explorer process so the new process is not a child of Setup.

#[cfg(windows)]
use anyhow::anyhow;
use anyhow::Result;
use std::path::Path;
use std::process::{Command, Stdio};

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

/// If this process inherited Redirection Guard, start a clean copy and tell the
/// caller to exit. Returns `true` when the caller should stop.
pub fn relaunch_if_redirection_guard_enforced() -> bool {
    if !redirection_guard_enforced() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().ok();
    match launch_independent(&exe, &args, cwd.as_deref()) {
        Ok(()) => true,
        Err(err) => {
            eprintln!(
                "Pale Blue Dot inherited a Windows folder-protection flag from the installer and could not restart cleanly: {err}"
            );
            false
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

#[cfg(windows)]
fn windows_redirection_guard_enforced() -> bool {
    #[repr(C)]
    struct Policy {
        flags: u32,
    }
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessMitigationPolicy(
            process: *mut std::ffi::c_void,
            mitigation_policy: i32,
            buffer: *mut std::ffi::c_void,
            length: usize,
        ) -> i32;
    }
    const PROCESS_REDIRECTION_TRUST_POLICY: i32 = 16;
    let mut policy = Policy { flags: 0 };
    let ok = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            PROCESS_REDIRECTION_TRUST_POLICY,
            &mut policy as *mut Policy as *mut std::ffi::c_void,
            std::mem::size_of::<Policy>(),
        )
    };
    ok != 0 && (policy.flags & 0x1) != 0
}

#[cfg(windows)]
fn windows_launch_independent(exe: &Path, args: &[String], cwd: Option<&Path>) -> Result<()> {
    if wmi_create_process(exe, args, cwd).is_ok() {
        return Ok(());
    }
    explorer_launch(exe)
}

#[cfg(windows)]
fn wmi_create_process(exe: &Path, args: &[String], cwd: Option<&Path>) -> Result<()> {
    let command_line = windows_command_line(exe, args);
    let cwd = cwd
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| {
            exe.parent()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| ".".into())
        });
    let script = format!(
        "$startup = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{{ ShowWindow = [uint16]1 }}; \
         $result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{ CommandLine = {cmd}; CurrentDirectory = {cwd}; ProcessStartupInformation = $startup }}; \
         if ($null -eq $result -or $result.ReturnValue -ne 0) {{ exit 1 }}",
        cmd = powershell_single_quote(&command_line),
        cwd = powershell_single_quote(&cwd),
    );
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(anyhow!("WMI could not start {}", exe.display()))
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
        Err(anyhow!("Explorer could not start {}", exe.display()))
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

#[cfg(windows)]
fn powershell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirection_guard_is_off_in_a_normal_test_process() {
        assert!(!redirection_guard_enforced());
        assert!(!relaunch_if_redirection_guard_enforced());
    }
}
