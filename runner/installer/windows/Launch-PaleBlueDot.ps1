$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $root "PaleBlueDot.exe"
if (-not (Test-Path $exe)) {
  throw "PaleBlueDot.exe is missing: $exe"
}

function Write-LaunchLog([string]$Message) {
  try {
    $dir = Join-Path $env:LOCALAPPDATA "PaleBlueDot"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Add-Content -Path (Join-Path $dir "desktop-host.log") -Value ((Get-Date).ToString("o") + " " + $Message)
  } catch {
  }
}

function Get-RedirectionGuard([int]$ProcessId) {
  $sig = @'
using System;
using System.Runtime.InteropServices;
public static class PbdGuard {
  [StructLayout(LayoutKind.Sequential)] public struct Policy { public uint Flags; }
  [DllImport("kernel32.dll", SetLastError=true)] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern bool GetProcessMitigationPolicy(IntPtr process, int policy, out Policy buffer, IntPtr length);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
}
'@
  if (-not ("PbdGuard" -as [type])) { Add-Type -TypeDefinition $sig }
  $handle = [PbdGuard]::OpenProcess(0x1000, $false, $ProcessId)
  if ($handle -eq [IntPtr]::Zero) { return $null }
  try {
    $policy = New-Object PbdGuard+Policy
    if (-not [PbdGuard]::GetProcessMitigationPolicy($handle, 16, [ref]$policy, [IntPtr]4)) { return $null }
    return (($policy.Flags -band 1) -ne 0)
  } finally {
    [void][PbdGuard]::CloseHandle($handle)
  }
}

function Start-IndependentProcess {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory
  )
  $task = "PaleBlueDotCleanLaunch$PID"
  $tr = '"' + $FilePath + '"'
  try {
    & schtasks.exe /Create /F /TN $task /TR $tr /SC ONCE /ST 00:00 /IT | Out-Null
    if ($LASTEXITCODE -ne 0) {
      & schtasks.exe /Create /F /TN $task /TR $tr /SC ONCE /ST 00:00 | Out-Null
    }
    if ($LASTEXITCODE -eq 0) {
      & schtasks.exe /Run /TN $task | Out-Null
      $ran = $LASTEXITCODE -eq 0
      Start-Sleep -Milliseconds 800
      & schtasks.exe /Delete /F /TN $task | Out-Null
      if ($ran) {
        return
      }
    }
  } catch {
    Write-LaunchLog ("Scheduled-task launch failed: " + $_.Exception.Message)
  }
  # explorer.exe hands the launch to the desktop shell, which does not inherit
  # the installer's Redirection Guard token.
  Start-Process -FilePath "explorer.exe" -ArgumentList "`"$FilePath`""
}

Start-IndependentProcess -FilePath $exe -WorkingDirectory $root
Start-Sleep -Milliseconds 600
$started = Get-Process -Name "PaleBlueDot" -ErrorAction SilentlyContinue | Select-Object -First 1
if ($null -ne $started) {
  $guard = Get-RedirectionGuard -ProcessId $started.Id
  Write-LaunchLog ("clean launch pid=" + $started.Id + " redirection_guard=" + $guard)
}
