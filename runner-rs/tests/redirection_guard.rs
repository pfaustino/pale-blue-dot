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
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool SetProcessMitigationPolicy(int policy, ref Policy buffer, IntPtr length);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GetProcessMitigationPolicy(IntPtr process, int policy, out Policy buffer, IntPtr length);
  [DllImport("kernel32.dll")] public static extern IntPtr GetCurrentProcess();
}}
'@
Add-Type -TypeDefinition $sig
$p = New-Object Guard+Policy
$p.Flags = 1
if (-not [Guard]::SetProcessMitigationPolicy(16, [ref]$p, [IntPtr]4)) {{
  Write-Output ("SET_FAILED " + [Runtime.InteropServices.Marshal]::GetLastWin32Error())
  exit 3
}}
$got = New-Object Guard+Policy
if (-not [Guard]::GetProcessMitigationPolicy([Guard]::GetCurrentProcess(), 16, [ref]$got, [IntPtr]4)) {{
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

#[cfg(windows)]
#[test]
fn scheduled_task_child_does_not_inherit_redirection_guard() {
    let dir = common::temp_data();
    let out = dir.path().join("guard-flags.txt");
    let task = format!("PaleBlueDotGuardProbe{}", std::process::id());
    let probe = dir.path().join("probe.ps1");
    fs::write(
        &probe,
        format!(
            r#"
$sig = @'
using System;
using System.Runtime.InteropServices;
public static class Guard {{
  [StructLayout(LayoutKind.Sequential)] public struct Policy {{ public uint Flags; }}
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GetProcessMitigationPolicy(IntPtr process, int policy, out Policy buffer, IntPtr length);
  [DllImport("kernel32.dll")] public static extern IntPtr GetCurrentProcess();
}}
'@
Add-Type -TypeDefinition $sig
$got = New-Object Guard+Policy
[void][Guard]::GetProcessMitigationPolicy([Guard]::GetCurrentProcess(), 16, [ref]$got, [IntPtr]4)
Set-Content -Path '{path}' -Value ("FLAGS=" + $got.Flags)
"#,
            path = out.to_string_lossy().replace('\'', "''")
        ),
    )
    .unwrap();

    let parent = format!(
        r#"
$ErrorActionPreference = 'Stop'
$sig = @'
using System;
using System.Runtime.InteropServices;
public static class Guard {{
  [StructLayout(LayoutKind.Sequential)] public struct Policy {{ public uint Flags; }}
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool SetProcessMitigationPolicy(int policy, ref Policy buffer, IntPtr length);
}}
'@
Add-Type -TypeDefinition $sig
$p = New-Object Guard+Policy
$p.Flags = 1
if (-not [Guard]::SetProcessMitigationPolicy(16, [ref]$p, [IntPtr]4)) {{ exit 3 }}
$direct = Start-Process -FilePath powershell.exe -ArgumentList '-NoProfile','-File','{probe}' -Wait -PassThru
if ($direct.ExitCode -ne 0) {{ exit 4 }}
$directFlags = Get-Content -Path '{out}' -Raw
Set-Content -Path '{out}.direct' -Value $directFlags
Remove-Item -Force '{out}'
$tr = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "{probe}"'
schtasks.exe /Create /F /TN '{task}' /TR $tr /SC ONCE /ST 00:00 /IT | Out-Null
if ($LASTEXITCODE -ne 0) {{
  schtasks.exe /Create /F /TN '{task}' /TR $tr /SC ONCE /ST 00:00 | Out-Null
}}
if ($LASTEXITCODE -ne 0) {{ exit 5 }}
schtasks.exe /Run /TN '{task}' | Out-Null
$deadline = (Get-Date).AddSeconds(15)
while (-not (Test-Path '{out}') -and (Get-Date) -lt $deadline) {{ Start-Sleep -Milliseconds 200 }}
schtasks.exe /Delete /F /TN '{task}' | Out-Null
if (-not (Test-Path '{out}')) {{ exit 6 }}
"#,
        probe = probe.to_string_lossy().replace('\'', "''"),
        out = out.to_string_lossy().replace('\'', "''"),
        task = task,
    );

    let result = Command::new("powershell.exe")
        .args(["-NoProfile", "-Command", &parent])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success(),
        "guard probe failed, stdout={stdout} stderr={stderr}"
    );
    let direct = fs::read_to_string(dir.path().join("guard-flags.txt.direct")).unwrap_or_default();
    let scheduled = fs::read_to_string(&out).unwrap_or_default();
    assert!(
        direct.contains("FLAGS=1") || direct.contains("FLAGS=3"),
        "direct child should inherit Redirection Guard, got {direct}"
    );
    assert!(
        scheduled.contains("FLAGS=0"),
        "scheduled-task child should not inherit Redirection Guard, got {scheduled}"
    );
}
