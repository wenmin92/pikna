# Measure the release size cost of each decoder feature (one isolated build per combination).
# ASCII only on purpose: Windows PowerShell 5.1 reads BOM-less files as ANSI.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\size-matrix.ps1
#
# Uses its own target directory so it never disturbs the normal build.
param(
    [string]$TargetDir = "target\size-matrix"
)

$ErrorActionPreference = "Continue"
Set-Location (Join-Path $PSScriptRoot "..")

$combos = @(
    @{ Name = "base (png + jpeg)"; Features = "" },
    @{ Name = "+ gif";             Features = "gif" },
    @{ Name = "+ webp";            Features = "webp" },
    @{ Name = "+ legacy";          Features = "legacy" },
    @{ Name = "+ tiff";            Features = "tiff" },
    @{ Name = "+ jxl";             Features = "jxl" },
    @{ Name = "+ raw";             Features = "raw" },
    @{ Name = "+ rar";             Features = "rar" },
    @{ Name = "+ sevenz";          Features = "sevenz" },
    @{ Name = "all (default)";     Features = "gif,webp,legacy,tiff,jxl,raw,rar,sevenz" }
)

$exe = Join-Path $TargetDir "release\imago.exe"
$base = 0
$rows = @()
foreach ($c in $combos) {
    $args = @("build", "--release", "-p", "imago", "--no-default-features", "--target-dir", $TargetDir)
    if ($c.Features) { $args += @("--features", $c.Features) }
    & cargo @args 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) {
        $rows += ("{0,-20} BUILD FAILED" -f $c.Name)
        continue
    }
    $size = (Get-Item $exe).Length
    if ($base -eq 0) { $base = $size }
    $rows += ("{0,-20} {1,10:N0} bytes  {2,6:N2} MiB  (+{3,9:N0} over base)" -f $c.Name, $size, ($size / 1MB), ($size - $base))
    Write-Output $rows[-1]
}
Write-Output ""
Write-Output "---- summary ----"
$rows
