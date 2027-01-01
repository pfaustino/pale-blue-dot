$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$Root = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$Stage = Join-Path $PSScriptRoot "stage"
$Dist = Join-Path $Root "dist"
$RunnerRs = Join-Path $Root "runner-rs"

New-Item -ItemType Directory -Force -Path $Dist | Out-Null
if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

if (-not $env:PBD_GIT_SHA) {
  if ($env:GITHUB_SHA) {
    $env:PBD_GIT_SHA = $env:GITHUB_SHA
  } else {
    $gitSha = (git -C $Root rev-parse HEAD 2>$null)
    if ($gitSha) { $env:PBD_GIT_SHA = $gitSha.Trim() }
  }
}

Push-Location $RunnerRs
try {
  cargo build --release --locked
  if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
} finally {
  Pop-Location
}

$RustExe = Join-Path $RunnerRs "target\release\pale-blue-dot-rs.exe"
if (-not (Test-Path $RustExe)) { throw "pale-blue-dot-rs.exe was not built." }
Copy-Item $RustExe (Join-Path $Stage "pale-blue-dot-rs.exe")
Copy-Item (Join-Path $RunnerRs "public") (Join-Path $Stage "public") -Recurse
Copy-Item (Join-Path $PSScriptRoot "Stop-PaleBlueDot.ps1") (Join-Path $Stage "Stop-PaleBlueDot.ps1")
Copy-Item (Join-Path $PSScriptRoot "Launch-PaleBlueDot.ps1") (Join-Path $Stage "Launch-PaleBlueDot.ps1")

$PublishDir = Join-Path $PSScriptRoot "desktop-host\publish"
if (Test-Path $PublishDir) { Remove-Item $PublishDir -Recurse -Force }
dotnet publish (Join-Path $PSScriptRoot "desktop-host\PaleBlueDot.csproj") -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -o $PublishDir
if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed with exit code $LASTEXITCODE" }
Copy-Item (Join-Path $PublishDir "PaleBlueDot.exe") (Join-Path $Stage "PaleBlueDot.exe")

$IdentityCommit = if ($env:PBD_GIT_SHA) { $env:PBD_GIT_SHA } else { "unknown" }
$IdentityPath = Join-Path $Stage "client-identity.json"
$IdentityJson = "{`"version`":`"0.1.0`",`"commit`":`"$IdentityCommit`"}"
[System.IO.File]::WriteAllText($IdentityPath, $IdentityJson)

$Forbidden = @(
  (Join-Path $Stage "workload"),
  (Join-Path $Stage "src"),
  (Join-Path $Stage "runtime"),
  (Join-Path $Stage "fixtures")
)
foreach ($Path in $Forbidden) {
  if (Test-Path $Path) { throw "Installer stage must not contain $Path" }
}
$Bundled = Get-ChildItem -Path $Stage -Recurse -File | Where-Object {
  $_.FullName -match '[\\/](workload|src[\\/]workloads|fixtures)[\\/]' -or $_.Extension -eq ".wgsl"
}
if ($Bundled) { throw "Installer stage contains research workload, dataset, or shader files." }
if (-not (Test-Path (Join-Path $Stage "pale-blue-dot-rs.exe"))) { throw "Installer stage is missing pale-blue-dot-rs.exe" }
if (-not (Test-Path (Join-Path $Stage "public\index.html"))) { throw "Installer stage is missing the dashboard UI" }
if (-not (Test-Path (Join-Path $Stage "client-identity.json"))) { throw "Installer stage is missing client-identity.json" }

$IsccCandidates = @(
  "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
  "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
  "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
)
$Iscc = $IsccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Iscc) {
  throw "Inno Setup 6 was not found. Install it from https://jrsoftware.org/isinfo.php and re-run this script. ISCC.exe is required to compile PaleBlueDot-Setup.exe."
}

& $Iscc (Join-Path $PSScriptRoot "pale-blue-dot.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
Write-Host "Built $(Join-Path $Dist 'PaleBlueDot-Setup.exe')"
