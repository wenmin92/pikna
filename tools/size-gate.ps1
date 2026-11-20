<#
  Size gate: build the release binary and fail if it exceeds the budget.
  The budget is a hard project goal: the shipped executable must stay <= 4 MiB.

  Usage:
    powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1
    powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1 -NoBuild
    powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1 -Limit 3145728
#>
param(
    [int64]$Limit = 4MB,
    [switch]$NoBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $NoBuild) {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
}

$name = if ($env:OS -eq 'Windows_NT') { 'imago.exe' } else { 'imago' }
$exe = Join-Path $root (Join-Path 'target' (Join-Path 'release' $name))
if (-not (Test-Path $exe)) { throw "binary not found: $exe" }

$size = (Get-Item $exe).Length
$mib = { param($n) '{0:N2} MiB' -f ($n / 1MB) }
$line = '{0}: {1:N0} bytes ({2}) / limit {3:N0} bytes ({4})' -f $name, $size, (& $mib $size), $Limit, (& $mib $Limit)

if ($size -gt $Limit) {
    Write-Output "FAIL  $line"
    Write-Output ('      over budget by {0:N0} bytes' -f ($size - $Limit))
    exit 1
}
Write-Output "OK    $line"
Write-Output ('      headroom {0:N0} bytes ({1})' -f ($Limit - $size), (& $mib ($Limit - $size)))
