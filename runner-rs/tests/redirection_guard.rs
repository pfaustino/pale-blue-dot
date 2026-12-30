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
    if std::env::var("PBD_TEST_JUNCTION_PROBE").ok().as_deref() == Some("1") {
        return;
    }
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

    let guarded = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "$sig = @'\nusing System;\nusing System.Runtime.InteropServices;\npublic static class Guard {{\n  [StructLayout(LayoutKind.Sequential)] public struct Policy {{ public uint Flags; }}\n  [DllImport(\"kernel32.dll\")] public static extern bool SetProcessMitigationPolicy(int policy, ref Policy buffer, int length);\n}}\n'@; Add-Type -TypeDefinition $sig; $p = New-Object Guard+Policy; $p.Flags = 1; [void][Guard]::SetProcessMitigationPolicy(16, [ref]$p, 4); try {{ Get-Content -Raw '{}' | Out-Null; exit 0 }} catch {{ if ($_.Exception.Message -match '448|untrusted mount point') {{ exit 42 }} else {{ exit 1 }} }}",
                junction.join("probe.txt").to_string_lossy().replace('\'', "''")
            ),
        ])
        .output()
        .unwrap();
    assert_eq!(
        guarded.status.code(),
        Some(42),
        "guarded process should fail with os error 448, stdout={} stderr={}",
        String::from_utf8_lossy(&guarded.stdout),
        String::from_utf8_lossy(&guarded.stderr)
    );
}
