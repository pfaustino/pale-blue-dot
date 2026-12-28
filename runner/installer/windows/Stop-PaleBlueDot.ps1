$ErrorActionPreference = "SilentlyContinue"
Get-Process PaleBlueDot -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process pale-blue-dot-rs -ErrorAction SilentlyContinue | Stop-Process -Force
$dataDir = Join-Path $env:LOCALAPPDATA "PaleBlueDot\data"
$lockPath = Join-Path $dataDir "runner.lock"
if (Test-Path $lockPath) {
  $lock = Get-Content $lockPath -Raw | ConvertFrom-Json
  if ($lock.pid) {
    $pidValue = [int]$lock.pid
    $proc = Get-CimInstance Win32_Process -Filter "ProcessId=$pidValue"
    if ($proc) {
      $name = [string]$proc.Name
      $cmd = [string]$proc.CommandLine
      $isRunner = $name -match '^(pale-blue-dot-rs|PaleBlueDot)(\.exe)?$'
      $isNodeRunner = $name -match '^node(\.exe)?$' -and $cmd -match 'pale-blue-dot|runner'
      if ($isRunner -or $isNodeRunner) {
        Stop-Process -Id $pidValue -Force
      }
    }
  }
  Remove-Item $lockPath -Force
}
