$ErrorActionPreference = "SilentlyContinue"
Get-Process PaleBlueDot -ErrorAction SilentlyContinue | Stop-Process -Force
$dataDir = Join-Path $env:LOCALAPPDATA "PaleBlueDot\data"
$lockPath = Join-Path $dataDir "runner.lock"
if (Test-Path $lockPath) {
  $lock = Get-Content $lockPath -Raw | ConvertFrom-Json
  if ($lock.pid) {
    Stop-Process -Id ([int]$lock.pid) -Force
  }
  Remove-Item $lockPath -Force
}
Get-Process node -ErrorAction SilentlyContinue | Where-Object {
  $_.Path -like "*\PaleBlueDot\runtime\node.exe"
} | Stop-Process -Force
