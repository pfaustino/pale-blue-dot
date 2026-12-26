$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$Root = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$Runner = Join-Path $Root "runner"
$Stage = Join-Path $PSScriptRoot "stage"
$Dist = Join-Path $Root "dist"
$NodeVersion = if ($env:PBD_NODE_VERSION) { $env:PBD_NODE_VERSION } else { "22.14.0" }
$NodeZipName = "node-v$NodeVersion-win-x64.zip"
$NodeUrl = "https://nodejs.org/dist/v$NodeVersion/$NodeZipName"
$ShasumsUrl = "https://nodejs.org/dist/v$NodeVersion/SHASUMS256.txt"
$Cache = Join-Path $env:TEMP "pale-blue-dot-node"

New-Item -ItemType Directory -Force -Path $Cache, $Dist | Out-Null
if (Test-Path $Stage) { Remove-Item $Stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

$ZipPath = Join-Path $Cache $NodeZipName
if (-not (Test-Path $ZipPath)) {
  Write-Host "Downloading $NodeUrl"
  Invoke-WebRequest -UseBasicParsing -Uri $NodeUrl -OutFile $ZipPath
}

$ShasumsPath = Join-Path $Cache "SHASUMS256.txt"
Invoke-WebRequest -UseBasicParsing -Uri $ShasumsUrl -OutFile $ShasumsPath
$Shasums = Get-Content -Path $ShasumsPath -Raw
$Expected = ($Shasums -split "`n" | Where-Object { $_ -match [regex]::Escape($NodeZipName) } | Select-Object -First 1).Split(" ")[0].Trim().ToLower()
if (-not $Expected) { throw "Could not find SHA-256 for $NodeZipName in SHASUMS256.txt" }
$Actual = (Get-FileHash -Algorithm SHA256 -Path $ZipPath).Hash.ToLower()
if ($Actual -ne $Expected) { throw "Node.js zip SHA-256 mismatch. Expected $Expected got $Actual" }
Write-Host "Verified Node.js $NodeVersion SHA-256 $Actual"

$Extract = Join-Path $Cache "extract"
if (Test-Path $Extract) { Remove-Item $Extract -Recurse -Force }
Expand-Archive -Path $ZipPath -DestinationPath $Extract -Force
$NodeHome = Get-ChildItem $Extract | Select-Object -First 1
New-Item -ItemType Directory -Force -Path (Join-Path $Stage "runtime") | Out-Null
Copy-Item (Join-Path $NodeHome.FullName "node.exe") (Join-Path $Stage "runtime\node.exe")

Copy-Item (Join-Path $Runner "src") (Join-Path $Stage "src") -Recurse
if (Test-Path (Join-Path $Stage "src\workloads")) { Remove-Item (Join-Path $Stage "src\workloads") -Recurse -Force }
Copy-Item (Join-Path $Runner "fixtures") (Join-Path $Stage "fixtures") -Recurse
Copy-Item (Join-Path $Runner "package.json") (Join-Path $Stage "package.json")
Copy-Item (Join-Path $Runner "src\public") (Join-Path $Stage "public") -Recurse
Copy-Item (Join-Path $PSScriptRoot "Stop-PaleBlueDot.ps1") (Join-Path $Stage "Stop-PaleBlueDot.ps1")

$PublishDir = Join-Path $PSScriptRoot "desktop-host\publish"
if (Test-Path $PublishDir) { Remove-Item $PublishDir -Recurse -Force }
dotnet publish (Join-Path $PSScriptRoot "desktop-host\PaleBlueDot.csproj") -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -o $PublishDir
if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed with exit code $LASTEXITCODE" }
Copy-Item (Join-Path $PublishDir "PaleBlueDot.exe") (Join-Path $Stage "PaleBlueDot.exe")

$Forbidden = @(
  (Join-Path $Stage "workload"),
  (Join-Path $Stage "src\workloads")
)
foreach ($Path in $Forbidden) {
  if (Test-Path $Path) { throw "Installer stage must not contain research workloads: $Path" }
}
$Bundled = Get-ChildItem -Path $Stage -Recurse -File | Where-Object {
  $_.FullName -match '[\\/](workload|src[\\/]workloads)[\\/]' -or $_.Extension -eq ".wgsl"
}
if ($Bundled) { throw "Installer stage contains research workload or shader files." }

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
