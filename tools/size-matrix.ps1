# Measure the release size cost of each decoder feature (one isolated build per combination).
# ASCII only on purpose: Windows PowerShell 5.1 reads BOM-less files as ANSI.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\size-matrix.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\size-matrix.ps1 -Only svg,pdf,jp2
#
# Uses its own target directory so it never disturbs the normal build. The builds do not remap source
# paths (size-gate.ps1 does), so every number is ~18 KB larger than the shipped binary; the differences
# between rows are what matters. Each row is one build, a fat-LTO release build: expect minutes per row.
param(
    [string]$TargetDir = "target\size-matrix",
    # only these rows (by feature name, or "base" / "default" / "default-minus-X")
    [string[]]$Only = @()
)

$ErrorActionPreference = "Continue"
Set-Location (Join-Path $PSScriptRoot "..")

# Name, features to turn on over --no-default-features. "default" rows use the default feature set instead
# (Minus lists the features to drop from it).
# ("ktx" pulls in "dds" for the shared block decoders, so its single row is "dds + ktx"; the "default minus ktx" row is the real cost.
# "zstd" is the Zstandard decoder that "blend", "ktx" and .tar.zst archives share: "+ zstd" is what the decoder plus the .tar.zst
# support cost on their own, and "default minus blend / ktx" keep it, so those rows are the cost of the format code only.)
$singles = "gif", "webp", "legacy", "tiff", "jxl", "psd", "hdr", "dds", "jp2", "svg", "svg-text", "pdf", "eps", "projects", "exr", "film", "fits", "retro", "raw", "metafile", "xcf", "aseprite", "blend", "ktx", "zstd", "rar", "sevenz, "shaping"
$defaults = "gif,webp,legacy,tiff,jxl,psd,hdr,dds,jp2,svg,svg-text,pdf,eps,projects,exr,film,fits,retro,raw,metafile,xcf,aseprite,blend,ktx,zstd,rar,sevenz,shaping".Split(",")

$combos = @(@{ Name = "base (png + jpeg)"; Key = "base"; Features = @() })
foreach ($f in $singles) { $combos += @{ Name = "+ $f"; Key = $f; Features = @($f) } }
$combos += @{ Name = "all (default)"; Key = "default"; Features = $defaults }
foreach ($f in "pdf", "eps", "projects", "exr", "metafile", "xcf", "aseprite", "blend", "ktx", "svg-text", "svg", "jp2", "jxl") {
    $combos += @{ Name = "default minus $f"; Key = "default-minus-$f"; Features = @($defaults | Where-Object { $_ -ne $f -and -not ($f -eq "svg" -and $_ -eq "svg-text") }) }
}

$exe = Join-Path $TargetDir "release\pikna.exe"
$base = 0
$rows = @()
foreach ($c in $combos) {
    if ($Only.Count -gt 0 -and $Only -notcontains $c.Key) { continue }
    $args = @("build", "--release", "-p", "pikna", "--no-default-features", "--target-dir", $TargetDir)
    if ($c.Features.Count -gt 0) { $args += @("--features", ($c.Features -join ",")) }
    & cargo @args 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) {
        $rows += ("{0,-26} BUILD FAILED" -f $c.Name)
        continue
    }
    $size = (Get-Item $exe).Length
    if ($base -eq 0 -and $c.Key -eq "base") { $base = $size }
    $over = if ($base -gt 0) { "(+{0,9:N0} over base)" -f ($size - $base) } else { "" }
    $rows += ("{0,-26} {1,10:N0} bytes  {2,6:N2} MiB  {3}" -f $c.Name, $size, ($size / 1MB), $over)
    Write-Output $rows[-1]
}
Write-Output ""
Write-Output "---- summary ----"
$rows
