<#
  Size gate: build the release binary and fail if it exceeds the budget.
  The budget is a hard project goal: the shipped executable must stay <= 4 MiB.

  The release build is made with the registry source paths remapped (see Get-RemapFlags): panic
  messages embed the source path of every crate, and without the remap they carry the builder's
  home directory (including the user name) and cost ~18 KB. Ship the binary this script produces.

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

# `--remap-path-prefix` for every crates.io index checkout (`$CARGO_HOME/registry/src/index.crates.io-<hash>/`),
# so `...\registry\src\index.crates.io-<hash>\fax-0.2.7\src\maps.rs` becomes `fax-0.2.7\src\maps.rs`.
function Get-RemapFlags {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo' }
    $src = Join-Path $cargoHome 'registry/src'
    if (-not (Test-Path $src)) { return @() }
    $sep = [IO.Path]::DirectorySeparatorChar
    Get-ChildItem $src -Directory | ForEach-Object { "--remap-path-prefix=$($_.FullName)$sep=" }
}

if (-not $NoBuild) {
    # CARGO_ENCODED_RUSTFLAGS (0x1f-separated) copes with spaces in paths, unlike RUSTFLAGS
    $flags = @(Get-RemapFlags)
    if ($flags.Count -gt 0) { $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f }
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
}

$name = if ($env:OS -eq 'Windows_NT') { 'pikna.exe' } else { 'pikna' }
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
