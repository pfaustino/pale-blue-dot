$ErrorActionPreference = "SilentlyContinue"
Get-Process PaleBlueDot -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process pale-blue-dot-rs -ErrorAction SilentlyContinue | Stop-Process -Force
$dataDir = Join-Path $env:LOCALAPPDATA "PaleBlueDot\data"
$lockPath = Join-Path $dataDir "runner.lock"
if (Test-Path $lockPath) {
  $lock = Get-Content $lockPath -Raw | ConvertFrom-Json
  if ($lock.pid) {
    Stop-Process -Id ([int]$lock.pid) -Force
  }
  Remove-Item $lockPath -Force
}
