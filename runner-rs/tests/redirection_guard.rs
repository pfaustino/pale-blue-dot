#[allow(dead_code)]
mod common;

use pale_blue_dot_rs::windows_launch::redirection_guard_enforced;
#[cfg(windows)]
use std::fs;
#[cfg(windows)]
use std::process::Command;

#[test]
fn normal_process_does_not_enforce_redirection_guard() {
    assert!(!redirection_guard_enforced());
}

#[cfg(windows)]
#[test]
fn user_junction_fails_under_redirection_guard_and_succeeds_for_a_normal_process() {
    let dir = common::temp_data();
    let target = dir.path().join("real-datasets");
    let junction = dir.path().join("datasets");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("probe.txt"), b"ok").unwrap();
    let status = Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction.to_string_lossy(),
            &target.to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "could not create a directory junction");

    let readable = fs::read(junction.join("probe.txt")).unwrap();
    assert_eq!(readable, b"ok");

    let probe_path = junction.join("probe.txt");
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$sig = @'
using System;
using System.Runtime.InteropServices;
public static class Guard {{
  [StructLayout(LayoutKind.Sequential)] public struct Policy {{ public uint Flags; }}
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool SetProcessMitigationPolicy(int policy, ref Policy buffer, UIntPtr length);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GetProcessMitigationPolicy(IntPtr process, int policy, out Policy buffer, UIntPtr length);
  [DllImport("kernel32.dll")] public static extern IntPtr GetCurrentProcess();
}}
'@
Add-Type -TypeDefinition $sig
$p = New-Object Guard+Policy
$p.Flags = 1
if (-not [Guard]::SetProcessMitigationPolicy(16, [ref]$p, [UIntPtr]4)) {{
  Write-Output ("SET_FAILED " + [Runtime.InteropServices.Marshal]::GetLastWin32Error())
  exit 3
}}
$got = New-Object Guard+Policy
if (-not [Guard]::GetProcessMitigationPolicy([Guard]::GetCurrentProcess(), 16, [ref]$got, [UIntPtr]4)) {{
  Write-Output "GET_FAILED"
  exit 4
}}
Write-Output ("FLAGS=" + $got.Flags)
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Write-Output ("ELEVATED=" + $elevated)
try {{
  [IO.File]::ReadAllText('{path}') | Out-Null
  Write-Output "READ_OK"
  if ($elevated) {{ exit 0 }} else {{ exit 1 }}
}} catch {{
  Write-Output ("READ_FAIL " + $_.Exception.Message)
  if ($_.Exception.Message -match '448|untrusted mount point') {{ exit 42 }}
  exit 1
}}
"#,
        path = probe_path.to_string_lossy().replace('\'', "''")
    );

    let guarded = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&guarded.stdout);
    let stderr = String::from_utf8_lossy(&guarded.stderr);
    assert!(
        stdout.contains("FLAGS=1") || stdout.contains("FLAGS=3"),
        "Redirection Guard was not enabled, stdout={stdout} stderr={stderr}"
    );
    let elevated = stdout.contains("ELEVATED=True");
    if elevated {
        // GitHub windows-latest runners are administrators, so junctions they
        // create are trusted and Redirection Guard does not block them.
        assert!(
            guarded.status.code() == Some(0) || guarded.status.code() == Some(42),
            "elevated probe should either read a trusted junction or fail with 448, stdout={stdout} stderr={stderr}"
        );
    } else {
        assert_eq!(
            guarded.status.code(),
            Some(42),
            "guarded non-admin process should fail with os error 448, stdout={stdout} stderr={stderr}"
        );
    }
}
