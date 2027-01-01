$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $root "PaleBlueDot.exe"
if (-not (Test-Path $exe)) {
  throw "PaleBlueDot.exe is missing: $exe"
}

function Start-IndependentProcess {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [Parameter(Mandatory = $true)][string]$WorkingDirectory
  )
  $commandLine = '"' + $FilePath + '"'
  try {
    $startup = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ ShowWindow = [uint16]1 }
    $result = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
      CommandLine = $commandLine
      CurrentDirectory = $WorkingDirectory
      ProcessStartupInformation = $startup
    }
    if ($null -ne $result -and $result.ReturnValue -eq 0) {
      return
    }
  } catch {
    # Fall through to Explorer. A silent install still needs the app to reopen.
  }
  Start-Process -FilePath "explorer.exe" -ArgumentList "`"$FilePath`""
}

Start-IndependentProcess -FilePath $exe -WorkingDirectory $root
