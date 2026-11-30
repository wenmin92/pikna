<#
  Release-exe smoke test (Windows).

  Checks what unit tests cannot see: the shipped exe starts at all (a broken manifest makes Windows
  refuse to load it), it carries its icon, version info and manifest, and `register` / `unregister`
  round-trip through the real registry. Only HKCU\Software\pikna, HKCU\Software\Classes\pikna.* and the
  entries `register` itself writes are touched, and everything is removed again at the end.

  The experimental one-click default (`set-default`) is tried on `.png` alone: it either takes or says why
  not (newer Windows 11 ignores this kind of write), and `set-default --undo` puts the previous default
  program back. This writes the real `UserChoice` of `.png`, so run the script on a CI machine, not on a
  profile whose defaults you care about.

  Usage:
    powershell -ExecutionPolicy Bypass -File tools/smoke-windows.ps1
    powershell -ExecutionPolicy Bypass -File tools/smoke-windows.ps1 -Exe path\to\pikna.exe
#>
param(
    [string]$Exe = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\pikna.exe')
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { throw "binary not found: $Exe" }
$Exe = (Resolve-Path $Exe).Path

Add-Type -Namespace Pikna -Name Native -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern uint ExtractIconEx(string file, int index, IntPtr[] large, IntPtr[] small, uint count);
'@

$failures = New-Object System.Collections.Generic.List[string]
function Check([bool]$ok, [string]$what) {
    if ($ok) { Write-Output "ok    $what" } else { Write-Output "FAIL  $what"; $failures.Add($what) }
}

# A GUI-subsystem exe does not make PowerShell wait for it: use Start-Process -Wait and collect
# the output through files.
function Invoke-Pikna([string[]]$Arguments) {
    $out = [IO.Path]::GetTempFileName()
    $err = [IO.Path]::GetTempFileName()
    try {
        $p = Start-Process -FilePath $Exe -ArgumentList $Arguments -Wait -PassThru -NoNewWindow `
            -RedirectStandardOutput $out -RedirectStandardError $err
        [pscustomobject]@{
            Code = $p.ExitCode
            Out  = [string](Get-Content $out -Raw -Encoding UTF8)
            Err  = [string](Get-Content $err -Raw -Encoding UTF8)
        }
    } finally {
        Remove-Item $out, $err -ErrorAction SilentlyContinue
    }
}

function Test-Registered {
    (Test-Path 'HKCU:\Software\pikna') -or (Test-Path 'HKCU:\Software\Classes\pikna.png') -or
    (Test-Path 'HKCU:\Software\Classes\Applications\pikna.exe') -or
    ($null -ne (Get-ItemProperty 'HKCU:\Software\RegisteredApplications' -Name pikna -ErrorAction SilentlyContinue))
}

try {
    # 1. starts, and says what it is
    $v = Invoke-Pikna @('--version')
    Check ($v.Code -eq 0 -and $v.Out -match 'pikna') "--version starts and answers (exit $($v.Code))"

    # 1b. SVG is rendered by a helper process (the exe starting itself): the picture comes out enlarged
    #     to 2048 on the long edge, and a broken document is refused with a reason instead of hanging
    $fixtures = Join-Path (Split-Path -Parent $PSScriptRoot) 'crates\pikna\tests\fixtures'
    $png = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-svg.png'
    $broken = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-broken.svg'
    Remove-Item $png -ErrorAction SilentlyContinue
    $c = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad.svg'), '-o', $png)
    Check ($c.Code -eq 0 -and (Test-Path $png)) "convert renders an SVG in a helper process (exit $($c.Code))"
    if (Test-Path $png) {
        # IHDR: width and height are big-endian 32-bit numbers at offsets 16 and 20 (cast to int first:
        # -shl on a [byte] overflows)
        $head = [int[]][IO.File]::ReadAllBytes($png)[0..23]
        $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
        $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
        Check ($w -eq 2048 -and $h -eq 1024) "the SVG came out ${w}x${h} (expected 2048x1024)"
    }
    Set-Content -Path $broken -Value '<svg width="5" height="5"><rect>' -Encoding ASCII
    $b = Invoke-Pikna @('convert', $broken, '-o', $png)
    Check ($b.Code -ne 0 -and (($b.Out + $b.Err) -match 'SVG')) "a broken SVG is refused with a reason (exit $($b.Code))"

    # 1c. PDF goes through the same helper process: the first page comes out on white paper, 2048 on the
    #     long edge, and a document with an open password is refused with the reason
    $pdfPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-pdf.png'
    Remove-Item $pdfPng -ErrorAction SilentlyContinue
    $d = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad.pdf'), '-o', $pdfPng)
    Check ($d.Code -eq 0 -and (Test-Path $pdfPng)) "convert renders a PDF in a helper process (exit $($d.Code))"
    if (Test-Path $pdfPng) {
        $head = [int[]][IO.File]::ReadAllBytes($pdfPng)[0..23]
        $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
        $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
        Check ($w -eq 2048 -and $h -eq 1024) "the PDF came out ${w}x${h} (expected 2048x1024)"
    }
    Remove-Item $pdfPng -ErrorAction SilentlyContinue
    $locked = Invoke-Pikna @('convert', (Join-Path $fixtures 'locked.pdf'), '-o', $pdfPng)
    Check ($locked.Code -ne 0 -and (($locked.Out + $locked.Err) -match 'PDF')) "a PDF with an open password is refused with a reason (exit $($locked.Code))"
    Remove-Item $png, $pdfPng -ErrorAction SilentlyContinue

    # 1d. OpenEXR is decoded in the process itself (no helper): the size-optimized, fat-LTO release build must
    #     still read a DWAA-compressed file (the most involved codec), 64x40 like the fixture
    $exrPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-exr.png'
    Remove-Item $exrPng -ErrorAction SilentlyContinue
    $x = Invoke-Pikna @('convert', (Join-Path $fixtures 'ramp-dwaa.exr'), '-o', $exrPng)
    Check ($x.Code -eq 0 -and (Test-Path $exrPng)) "convert reads a DWAA-compressed OpenEXR (exit $($x.Code))"
    if (Test-Path $exrPng) {
        $head = [int[]][IO.File]::ReadAllBytes($exrPng)[0..23]
        $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
        $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
        Check ($w -eq 64 -and $h -eq 40) "the EXR came out ${w}x${h} (expected 64x40)"
    }
    Remove-Item $exrPng -ErrorAction SilentlyContinue

    # 1e. EPS is read in the process itself too: no PostScript is run, the preview stored in the file is
    #     shown (a TIFF behind the DOS header, 16x8 like the fixture); a file without any preview is refused
    $epsPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-eps.png'
    Remove-Item $epsPng -ErrorAction SilentlyContinue
    $e = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad-tiff.eps'), '-o', $epsPng)
    Check ($e.Code -eq 0 -and (Test-Path $epsPng)) "convert reads the TIFF preview of an EPS (exit $($e.Code))"
    if (Test-Path $epsPng) {
        $head = [int[]][IO.File]::ReadAllBytes($epsPng)[0..23]
        $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
        $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
        Check ($w -eq 16 -and $h -eq 8) "the EPS came out ${w}x${h} (expected 16x8)"
    }
    Remove-Item $epsPng -ErrorAction SilentlyContinue
    $bare = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad-noprev.eps'), '-o', $epsPng)
    Check ($bare.Code -ne 0 -and (($bare.Out + $bare.Err) -match 'EPS')) "an EPS without a preview is refused with a reason (exit $($bare.Code))"
    Remove-Item $epsPng -ErrorAction SilentlyContinue

    # 1f. Design-project files are read in the process itself as well: only the preview stored in the file is
    #     shown. A ZIP-based one (an OpenRaster written by Python's zipfile) and Clip Studio's chunk container
    #     with a real SQLite database inside (the size-optimized build must still walk the b-tree and the
    #     overflow pages); a truncated one is refused with a reason. All 16x8 like the fixtures.
    $projPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-project.png'
    foreach ($name in 'quad.ora', 'quad.clip', 'quad-deep.clip') {
        Remove-Item $projPng -ErrorAction SilentlyContinue
        $p = Invoke-Pikna @('convert', (Join-Path $fixtures $name), '-o', $projPng)
        Check ($p.Code -eq 0 -and (Test-Path $projPng)) "convert reads the preview of $name (exit $($p.Code))"
        if (Test-Path $projPng) {
            $head = [int[]][IO.File]::ReadAllBytes($projPng)[0..23]
            $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
            $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
            Check ($w -eq 16 -and $h -eq 8) "the preview of $name came out ${w}x${h} (expected 16x8)"
        }
    }
    Remove-Item $projPng -ErrorAction SilentlyContinue
    $cutClip = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.clip'
    [IO.File]::WriteAllBytes($cutClip, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures 'quad.clip'))[0..200]))
    $cut = Invoke-Pikna @('convert', $cutClip, '-o', $projPng)
    Check ($cut.Code -ne 0 -and (($cut.Out + $cut.Err) -match 'Clip Studio')) "a truncated Clip Studio file is refused with a reason (exit $($cut.Code))"
    Remove-Item $projPng, $cutClip -ErrorAction SilentlyContinue

    # 1g. Windows metafiles are drawn by the system's GDI+ in a helper process, on an opaque white ground:
    #     the (nearly) 2:1 fixtures come out 2048 on the long edge; a header cut short is refused with a reason
    $emfPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-emf.png'
    foreach ($name in 'quad.emf', 'quad-plus.emf', 'quad.wmf', 'quad.emz') {
        Remove-Item $emfPng -ErrorAction SilentlyContinue
        $m = Invoke-Pikna @('convert', (Join-Path $fixtures $name), '-o', $emfPng)
        Check ($m.Code -eq 0 -and (Test-Path $emfPng)) "convert draws $name (exit $($m.Code))"
        if (Test-Path $emfPng) {
            $head = [int[]][IO.File]::ReadAllBytes($emfPng)[0..23]
            $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
            $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
            # the frame System.Drawing wrote is not exactly 2:1 (2048x1022), so a few pixels of slack
            Check ($w -eq 2048 -and [Math]::Abs($h - 1024) -le 4) "$name came out ${w}x${h} (expected about 2048x1024)"
        }
    }
    Remove-Item $emfPng -ErrorAction SilentlyContinue
    $cutEmf = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.emf'
    [IO.File]::WriteAllBytes($cutEmf, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures 'quad.emf'))[0..59]))
    $cutE = Invoke-Pikna @('convert', $cutEmf, '-o', $emfPng)
    Check ($cutE.Code -ne 0 -and (($cutE.Out + $cutE.Err) -match 'EMF')) "a truncated EMF is refused with a reason (exit $($cutE.Code))"
    Remove-Item $emfPng, $cutEmf -ErrorAction SilentlyContinue

    # 1h. GIMP's XCF holds no merged image: the layers are composited in the process itself (blend modes, masks,
    #     groups, 8/16-bit and half-float precisions, on several threads). Files GIMP 3.2.8 saved, next to the
    #     picture GIMP itself rendered from each (72x66): the size-optimized build must agree with GIMP to within
    #     two levels per (premultiplied) channel. A truncated file is refused with a reason.
    Add-Type -AssemblyName System.Drawing
    function Get-WorstDifference([string]$First, [string]$Second, [switch]$FlipSecond) {
        $a = [System.Drawing.Bitmap]::FromFile($First)
        $b = [System.Drawing.Bitmap]::FromFile($Second)
        try {
            if ($a.Width -ne $b.Width -or $a.Height -ne $b.Height) { return 255 }
            $worst = 0
            for ($y = 0; $y -lt $a.Height; $y++) {
                $rowOfB = if ($FlipSecond) { $b.Height - 1 - $y } else { $y }
                for ($x = 0; $x -lt $a.Width; $x++) {
                    $p = $a.GetPixel($x, $y)
                    $q = $b.GetPixel($x, $rowOfB)
                    $d = [Math]::Abs($p.A - $q.A)
                    foreach ($pair in @(@($p.R, $q.R), @($p.G, $q.G), @($p.B, $q.B))) {
                        $d = [Math]::Max($d, [Math]::Abs([Math]::Round($pair[0] * $p.A / 255) - [Math]::Round($pair[1] * $q.A / 255)))
                    }
                    if ($d -gt $worst) { $worst = $d }
                }
            }
            return $worst
        } finally {
            $a.Dispose(); $b.Dispose()
        }
    }
    $xcfDir = Join-Path $fixtures 'xcf'
    $xcfPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-xcf.png'
    foreach ($name in 'real-basic.xcf', 'real-groups.xcf', 'real-masks.xcf', 'real-half-gamma.xcf', 'real-gz.xcfgz') {
        Remove-Item $xcfPng -ErrorAction SilentlyContinue
        $xc = Invoke-Pikna @('convert', (Join-Path $xcfDir $name), '-o', $xcfPng)
        Check ($xc.Code -eq 0 -and (Test-Path $xcfPng)) "convert composites the layers of $name (exit $($xc.Code))"
        if (Test-Path $xcfPng) {
            $reference = Join-Path $xcfDir ([IO.Path]::GetFileNameWithoutExtension($name) + '.png')
            $worst = Get-WorstDifference $xcfPng $reference
            Check ($worst -le 2) "$name agrees with GIMP's own rendering (worst difference $worst, allowed 2)"
        }
    }
    Remove-Item $xcfPng -ErrorAction SilentlyContinue
    $cutXcf = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.xcf'
    [IO.File]::WriteAllBytes($cutXcf, [byte[]]([IO.File]::ReadAllBytes((Join-Path $xcfDir 'real-basic.xcf'))[0..99]))
    $cutX = Invoke-Pikna @('convert', $cutXcf, '-o', $xcfPng)
    Check ($cutX.Code -ne 0 -and (($cutX.Out + $cutX.Err) -match 'XCF')) "a truncated XCF is refused with a reason (exit $($cutX.Code))"
    Remove-Item $xcfPng, $cutXcf -ErrorAction SilentlyContinue

    # 1i. Aseprite files hold no merged image either: the layers are composited in the process itself, with
    #     Aseprite's own 8-bit blend arithmetic. Files made with Aseprite (from the asefile project's test data),
    #     next to the picture Aseprite itself exported for frame 0: the size-optimized build must agree with it
    #     to the last bit. A file cut short is refused with a reason.
    $aseDir = Join-Path $fixtures 'aseprite'
    $asePng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-ase.png'
    foreach ($name in 'basic-16x16', 'blend_saturation_bug', 'indexed', 'layers_and_tags', 'linked_cels', 'tilemap_multi', 'transparency') {
        Remove-Item $asePng -ErrorAction SilentlyContinue
        $as = Invoke-Pikna @('convert', (Join-Path $aseDir "$name.aseprite"), '-o', $asePng)
        Check ($as.Code -eq 0 -and (Test-Path $asePng)) "convert composites the layers of $name.aseprite (exit $($as.Code))"
        if (Test-Path $asePng) {
            $worst = Get-WorstDifference $asePng (Join-Path $aseDir "$name.f0.png")
            Check ($worst -eq 0) "$name.aseprite agrees with Aseprite's own picture of frame 0 (worst difference $worst, allowed 0)"
        }
    }
    Remove-Item $asePng -ErrorAction SilentlyContinue
    $cutAse = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.aseprite'
    [IO.File]::WriteAllBytes($cutAse, [byte[]]([IO.File]::ReadAllBytes((Join-Path $aseDir 'basic-16x16.aseprite'))[0..139]))
    $cutA = Invoke-Pikna @('convert', $cutAse, '-o', $asePng)
    Check ($cutA.Code -ne 0 -and (($cutA.Out + $cutA.Err) -match 'Aseprite')) "a truncated Aseprite file is refused with a reason (exit $($cutA.Code))"
    Remove-Item $asePng, $cutAse -ErrorAction SilentlyContinue

    # 1j. Blender scenes can't be drawn by anything but Blender: what shows is the thumbnail stored at the very start of
    #     the file (gzip and zstd compressed files are unpacked only that far). Real files from Blender 2.81 to 4.4,
    #     trimmed to their first few KB, next to the thumbnail taken out separately by a few lines of Python: the
    #     size-optimized build must agree with it. A file cut short is refused with a reason.
    $blendDir = Join-Path $fixtures 'blend'
    $blendPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-blend.png'
    foreach ($name in 'real-281-gzip', 'real-293-gzip', 'real-303-zstd', 'real-304-zstd', 'real-404-zstd') {
        Remove-Item $blendPng -ErrorAction SilentlyContinue
        $bl = Invoke-Pikna @('convert', (Join-Path $blendDir "$name.blend"), '-o', $blendPng)
        Check ($bl.Code -eq 0 -and (Test-Path $blendPng)) "convert takes the thumbnail out of $name.blend (exit $($bl.Code))"
        if (Test-Path $blendPng) {
            $worst = Get-WorstDifference $blendPng (Join-Path $blendDir "$name.png")
            Check ($worst -le 1) "$name.blend agrees with the thumbnail taken out separately (worst difference $worst, allowed 1)"
        }
    }
    Remove-Item $blendPng -ErrorAction SilentlyContinue
    $cutBlend = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.blend'
    [IO.File]::WriteAllBytes($cutBlend, [byte[]]([IO.File]::ReadAllBytes((Join-Path $blendDir 'real-293-gzip.blend'))[0..3999]))
    $cutB = Invoke-Pikna @('convert', $cutBlend, '-o', $blendPng)
    Check ($cutB.Code -ne 0 -and (($cutB.Out + $cutB.Err) -match 'Blender')) "a truncated Blender file is refused with a reason (exit $($cutB.Code))"
    Remove-Item $blendPng, $cutBlend -ErrorAction SilentlyContinue

    # 1k. KTX and KTX2 (GPU texture containers). Khronos' own test files: the uncompressed ones next to the pictures
    #     taken out separately by a few lines of Python (Pillow saved the PNG), the ASTC and ETC2 twins of a red square
    #     against the same picture (ASTC exactly, ETC2 within the lossy encoder's rounding), the two sRGB/linear
    #     spellings of one ETC2 photo against each other. What cannot be shown (a damaged Zstandard level, a file cut
    #     short) is refused with a reason.
    $ktxDir = Join-Path $fixtures 'ktx'
    $ktxPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-ktx.png'
    $ktxPng2 = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-ktx2.png'
    $ktxCases = @(
        @('unicode.ktx', 'unicode', 1),
        @('unicode_zstd.ktx2', 'unicode', 1),
        @('orient_up_metadata.ktx2', 'orient', 1),
        @('orient_down_metadata.ktx', 'orient', 1),
        @('l8_unorm_metadata.ktx', 'l8_unorm_metadata', 1),
        @('r8g8b8_srgb_mip.ktx', 'r8g8b8_srgb_mip', 1),
        @('r8g8b8a8_srgb_array_7_mip.ktx2', 'array_7_mip', 1),
        @('r8g8b8a8_srgb_mip_astc.ktx2', 'r8g8b8a8_srgb_mip', 1),
        @('r8g8b8a8_srgb_mip_etc2.ktx2', 'r8g8b8a8_srgb_mip', 4)
    )
    foreach ($case in $ktxCases) {
        $file, $ref, $allowed = $case
        Remove-Item $ktxPng -ErrorAction SilentlyContinue
        $k = Invoke-Pikna @('convert', (Join-Path $ktxDir $file), '-o', $ktxPng)
        Check ($k.Code -eq 0 -and (Test-Path $ktxPng)) "convert opens $file (exit $($k.Code))"
        if (Test-Path $ktxPng) {
            $worst = Get-WorstDifference $ktxPng (Join-Path $ktxDir "reference-$ref.png")
            Check ($worst -le $allowed) "$file agrees with the picture taken out separately (worst difference $worst, allowed $allowed)"
        }
    }
    foreach ($name in 'etc1.ktx', 'etc2_rgba1.ktx', 'eac_r11.ktx', 'eac_rg11_signed.ktx') {
        Remove-Item $ktxPng -ErrorAction SilentlyContinue
        $e = Invoke-Pikna @('convert', (Join-Path $ktxDir $name), '-o', $ktxPng)
        Check ($e.Code -eq 0 -and (Test-Path $ktxPng)) "convert decodes $name (exit $($e.Code))"
    }
    Remove-Item $ktxPng, $ktxPng2 -ErrorAction SilentlyContinue
    $t1 = Invoke-Pikna @('convert', (Join-Path $ktxDir 'etc2_rgba8.ktx'), '-o', $ktxPng)
    $t2 = Invoke-Pikna @('convert', (Join-Path $ktxDir 'etc2_srgba8.ktx'), '-o', $ktxPng2)
    if ($t1.Code -eq 0 -and $t2.Code -eq 0 -and (Test-Path $ktxPng) -and (Test-Path $ktxPng2)) {
        $worst = Get-WorstDifference $ktxPng $ktxPng2
        Check ($worst -eq 0) "the linear and sRGB spellings of the ETC2 photo come out the same (worst difference $worst, allowed 0)"
    } else {
        Check $false "convert decodes etc2_rgba8.ktx and etc2_srgba8.ktx (exit $($t1.Code), $($t2.Code))"
    }
    Remove-Item $ktxPng, $ktxPng2 -ErrorAction SilentlyContinue
    $cutKtx = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.ktx2'
    [IO.File]::WriteAllBytes($cutKtx, [byte[]]([IO.File]::ReadAllBytes((Join-Path $ktxDir 'unicode.ktx2'))[0..99]))
    $cutK = Invoke-Pikna @('convert', $cutKtx, '-o', $ktxPng)
    Check ($cutK.Code -ne 0 -and (($cutK.Out + $cutK.Err) -match 'KTX')) "a truncated KTX2 file is refused with a reason (exit $($cutK.Code))"
    $badZ = Invoke-Pikna @('convert', (Join-Path $ktxDir 'invalid_zstd_level0_padding.ktx2'), '-o', $ktxPng)
    Check ($badZ.Code -ne 0 -and (($badZ.Out + $badZ.Err) -match 'KTX')) "a KTX2 file with a damaged Zstandard level is refused with a reason (exit $($badZ.Code))"
    Remove-Item $ktxPng, $cutKtx -ErrorAction SilentlyContinue

    # 1k2. Basis Universal, in a KTX2 or as a .basis file (ETC1S and UASTC, with and without alpha, mipmaps, a cube,
    #      an array). Khronos' BasisLZ sample is a flat red; the other files were made with Binomial's own encoder
    #      from synthetic pictures, and each must come out as exactly the picture Binomial's own transcoder makes
    #      of it (worst difference 0). A .basis file cut short is refused with a reason.
    $basisDir = Join-Path $fixtures 'basis'
    Remove-Item $ktxPng -ErrorAction SilentlyContinue
    $blz = Invoke-Pikna @('convert', (Join-Path $ktxDir 'r8g8b8a8_srgb_mip_blze.ktx2'), '-o', $ktxPng)
    Check ($blz.Code -eq 0 -and (Test-Path $ktxPng)) "convert opens the BasisLZ sample (exit $($blz.Code))"
    if (Test-Path $ktxPng) {
        $worst = Get-WorstDifference $ktxPng (Join-Path $ktxDir 'reference-blze.png')
        Check ($worst -eq 0) "the BasisLZ sample agrees with the Basis Universal transcoder (worst difference $worst, allowed 0)"
    }
    foreach ($name in 'etc1s_rgb.ktx2', 'etc1s_rgba_mip.ktx2', 'etc1s_cube.ktx2', 'uastc_rgb_zstd.ktx2', 'uastc_rgba_raw.ktx2', 'uastc_la.ktx2', 'uastc_array.ktx2', 'etc1s_alpha.basis', 'uastc.basis') {
        Remove-Item $ktxPng -ErrorAction SilentlyContinue
        $bs = Invoke-Pikna @('convert', (Join-Path $basisDir $name), '-o', $ktxPng)
        Check ($bs.Code -eq 0 -and (Test-Path $ktxPng)) "convert opens $name (exit $($bs.Code))"
        if (Test-Path $ktxPng) {
            $worst = Get-WorstDifference $ktxPng (Join-Path $basisDir ('reference-' + [IO.Path]::GetFileNameWithoutExtension($name) + '.png'))
            Check ($worst -eq 0) "$name agrees with the Basis Universal transcoder (worst difference $worst, allowed 0)"
        }
    }
    Remove-Item $ktxPng -ErrorAction SilentlyContinue
    $cutBasis = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.basis'
    [IO.File]::WriteAllBytes($cutBasis, [byte[]]([IO.File]::ReadAllBytes((Join-Path $basisDir 'uastc.basis'))[0..999]))
    $cutBs = Invoke-Pikna @('convert', $cutBasis, '-o', $ktxPng)
    Check ($cutBs.Code -ne 0 -and (($cutBs.Out + $cutBs.Err) -match 'Basis')) "a truncated .basis file is refused with a reason (exit $($cutBs.Code))"
    Remove-Item $ktxPng, $cutBasis -ErrorAction SilentlyContinue

    # 1l. Pages of a document: `--page` writes one numbered file per page, each page at its own size. The PDF is
    #     drawn page by page in the helper process (pages of 200x100, 100x200 and 150x150 points, 2048 on the long
    #     edge); the multi-page TIFF is read page by page (three pages of 16x8). A page the document doesn't have
    #     fails with its reason while the other pages are still written; the default is still the first page alone.
    function Get-PngSize([string]$Path) {
        $head = [int[]][IO.File]::ReadAllBytes($Path)[0..23]
        $w = ($head[16] -shl 24) -bor ($head[17] -shl 16) -bor ($head[18] -shl 8) -bor $head[19]
        $h = ($head[20] -shl 24) -bor ($head[21] -shl 16) -bor ($head[22] -shl 8) -bor $head[23]
        "${w}x${h}"
    }
    function Get-PageFiles([string]$Dir) {
        $names = @(Get-ChildItem $Dir -Filter *.png -ErrorAction SilentlyContinue | ForEach-Object { $_.Name } | Sort-Object)
        $names -join ','
    }
    $pageDir = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-pages'
    Remove-Item $pageDir -Recurse -ErrorAction SilentlyContinue
    $pr = Invoke-Pikna @('convert', (Join-Path $fixtures 'pages3.pdf'), '-o', "$pageDir\all\", '--page', 'all')
    Check ($pr.Code -eq 0) "convert --page all renders every page of a PDF (exit $($pr.Code))"
    $made = Get-PageFiles "$pageDir\all"
    Check ($made -eq 'pages3-1.png,pages3-2.png,pages3-3.png') "the PDF pages are written as numbered files (got $made)"
    if ($made -eq 'pages3-1.png,pages3-2.png,pages3-3.png') {
        $sizes = (1, 2, 3 | ForEach-Object { Get-PngSize "$pageDir\all\pages3-$_.png" }) -join ','
        Check ($sizes -eq '2048x1024,1024x2048,2048x2048') "every PDF page came out at its own size (got $sizes)"
    }
    $pt = Invoke-Pikna @('convert', (Join-Path $fixtures 'pages3.tif'), '-o', "$pageDir\tif\", '-f', 'png', '--page', '2-')
    Check ($pt.Code -eq 0) "convert --page 2- reads the later pages of a multi-page TIFF (exit $($pt.Code))"
    $made = Get-PageFiles "$pageDir\tif"
    Check ($made -eq 'pages3-2.png,pages3-3.png') "the TIFF pages are written as numbered files (got $made)"
    # A DCX is several PCX pages in one file (16x8 palette, 7x5 true colour, 24x10 one-bit): read page by page, each at
    # its own size, and each next to the picture Pillow's PCX decoder made of that page
    $px = Invoke-Pikna @('convert', (Join-Path $fixtures 'pages3.dcx'), '-o', "$pageDir\dcx\", '-f', 'png', '--page', 'all')
    Check ($px.Code -eq 0) "convert --page all reads every page of a DCX (exit $($px.Code))"
    $made = Get-PageFiles "$pageDir\dcx"
    Check ($made -eq 'pages3-1.png,pages3-2.png,pages3-3.png') "the DCX pages are written as numbered files (got $made)"
    if ($made -eq 'pages3-1.png,pages3-2.png,pages3-3.png') {
        $sizes = (1, 2, 3 | ForEach-Object { Get-PngSize "$pageDir\dcx\pages3-$_.png" }) -join ','
        Check ($sizes -eq '16x8,7x5,24x10') "every DCX page came out at its own size (got $sizes)"
        $worst = 0
        foreach ($n in 1, 2, 3) {
            $worst = [Math]::Max($worst, (Get-WorstDifference "$pageDir\dcx\pages3-$n.png" (Join-Path $fixtures "pages3-dcx-$n.png")))
        }
        Check ($worst -eq 0) "the DCX pages match what Pillow decoded from them (worst difference $worst)"
    }
    $pm = Invoke-Pikna @('convert', (Join-Path $fixtures 'pages3.pdf'), '-o', "$pageDir\gone\", '--page', '2,9')
    $made = Get-PageFiles "$pageDir\gone"
    Check ($pm.Code -ne 0 -and (($pm.Out + $pm.Err) -match '9') -and $made -eq 'pages3-2.png') "a page the document does not have fails with a reason, the others are still written (exit $($pm.Code), got $made)"
    $pd = Invoke-Pikna @('convert', (Join-Path $fixtures 'pages3.pdf'), '-o', "$pageDir\first\")
    Check ($pd.Code -eq 0 -and (Get-PageFiles "$pageDir\first") -eq 'pages3.png') "without --page only the first page is written, under the plain name (exit $($pd.Code))"
    Remove-Item $pageDir -Recurse -ErrorAction SilentlyContinue

    # 1m. The console launcher (crates/pikna-com, shipped as pikna.com beside pikna.exe). In a terminal it runs the
    #     command-line verbs and waits for them, passing the output through and handing back the exit code; given a
    #     picture (or nothing) it opens the window and returns at once. A shell finds it before the exe because .COM
    #     comes before .EXE in PATHEXT. The tests in crates/pikna-com cover the logic with a stand-in for pikna.exe;
    #     this is the pair of real files. (Stderr is merged with 2>&1 below, which Windows PowerShell 5.1 turns into
    #     errors under 'Stop': hence 'Continue' for this block.)
    $exeDir = Split-Path -Parent $Exe
    $launcherSrc = @('pikna.com', 'pikna-com.exe' | ForEach-Object { Join-Path $exeDir $_ } | Where-Object { Test-Path $_ }) | Select-Object -First 1
    Check ($null -ne $launcherSrc) 'the console launcher (pikna.com) sits beside pikna.exe'
    if ($null -ne $launcherSrc) {
        $binDir = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-bin'
        $savedPath = $env:PATH
        $savedEap = $ErrorActionPreference
        try {
            Remove-Item $binDir -Recurse -ErrorAction SilentlyContinue
            New-Item -ItemType Directory $binDir | Out-Null
            Copy-Item $Exe (Join-Path $binDir 'pikna.exe')
            Copy-Item $launcherSrc (Join-Path $binDir 'pikna.com')
            $env:PATH = "$binDir;$env:PATH"
            $ErrorActionPreference = 'Continue'

            $found = (Get-Command pikna -ErrorAction SilentlyContinue).Source
            Check ([bool]($found -and ([IO.Path]::GetFileName($found) -eq 'pikna.com'))) "typing pikna finds the launcher before the exe (got $found)"

            $v = & pikna --version 2>&1
            Check ($LASTEXITCODE -eq 0 -and ("$v" -match 'pikna')) "pikna --version answers in the terminal (exit $LASTEXITCODE)"

            # a failing command hands back its exit code and its message; output goes through a pipe
            $gone = Join-Path $binDir 'no-such-picture.png'
            $failed = & pikna convert $gone -o (Join-Path $binDir 'never.png') 2>&1
            Check ($LASTEXITCODE -ne 0 -and ("$failed" -match 'no-such-picture')) "a failing command hands back its exit code and message (exit $LASTEXITCODE)"
            $keyLines = @(& pikna keys | Where-Object { $_ }).Count
            Check ($keyLines -gt 5) "output goes through a pipe ($keyLines lines of keys)"

            # it waits: the converted file is there the moment the call returns (the exe alone would return at once)
            $waited = Join-Path $binDir 'waited.png'
            & pikna convert (Join-Path $fixtures 'quad.svg') -o $waited
            Check ($LASTEXITCODE -eq 0 -and (Test-Path $waited)) "the launcher waits for a conversion to finish (exit $LASTEXITCODE)"

            # cmd.exe finds it the same way and gets the exit code
            $viaCmd = cmd /c 'pikna --version' 2>&1
            Check ($LASTEXITCODE -eq 0 -and ("$viaCmd" -match 'pikna')) "cmd.exe finds the launcher too (exit $LASTEXITCODE)"
            cmd /c "pikna convert `"$gone`" -o `"$binDir\never.png`"" 2>&1 | Out-Null
            Check ($LASTEXITCODE -ne 0) "cmd.exe gets the exit code of a failing command (exit $LASTEXITCODE)"

            # given a picture, the launcher returns at once and the window stays open. That needs a desktop session
            # (a runner installed as a service has none), so it only runs where there is one.
            if ([Environment]::UserInteractive) {
                Copy-Item $waited (Join-Path $binDir 'view.png')
                $p = Start-Process -FilePath (Join-Path $binDir 'pikna.com') -ArgumentList (Join-Path $binDir 'view.png') -PassThru -NoNewWindow
                $null = $p.Handle
                $returned = $p.WaitForExit(10000)
                Check ($returned -and $p.ExitCode -eq 0) 'given a picture, the launcher returns at once while the window stays open'
                if (-not $returned) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
                $viewer = $null
                $deadline = (Get-Date).AddSeconds(10)
                while (-not $viewer -and (Get-Date) -lt $deadline) {
                    $viewer = Get-Process pikna -ErrorAction SilentlyContinue |
                        Where-Object { $_.Path -and $_.Path -like '*\pikna-smoke-bin\pikna.exe' } | Select-Object -First 1
                    if (-not $viewer) { Start-Sleep -Milliseconds 100 }
                }
                Check ($null -ne $viewer) 'the window (pikna.exe) is still running after the launcher has gone'
                if ($viewer) { Stop-Process -Id $viewer.Id -Force -ErrorAction SilentlyContinue; [void]$viewer.WaitForExit(5000) }

                # A pin through the launcher: the command returns once the pin is up, and a pipe that captures its output is
                # not held by the pin process. (A handle the child inherited would make `$x = pikna pin ...` wait until the
                # pin is closed, hence the job with a time limit: a hang must fail the check, not the whole run.)
                $pinJob = Start-Job -ArgumentList $binDir, (Join-Path $binDir 'view.png') -ScriptBlock {
                    param($dir, $picture)
                    $env:PATH = "$dir;$env:PATH"
                    $said = & pikna pin $picture --at 40,40 2>&1
                    "$LASTEXITCODE"
                }
                $pinDone = Wait-Job $pinJob -Timeout 30
                $pinCode = if ($pinDone) { Receive-Job $pinJob | Select-Object -Last 1 } else { 'timed out' }
                Check ($null -ne $pinDone -and "$pinCode" -eq '0') "pin through the launcher returns with its output in a pipe ($pinCode)"
                Remove-Job $pinJob -Force -ErrorAction SilentlyContinue
                $pinHost = @(Get-CimInstance Win32_Process -Filter "Name='pikna.exe'" -ErrorAction SilentlyContinue |
                    Where-Object { $_.CommandLine -like '*__pin*' -and $_.ExecutablePath -like '*\pikna-smoke-bin\pikna.exe' })
                Check ($pinHost.Count -ge 1) 'the pin (pikna.exe __pin) is still running after the command has returned'
                $pinHost | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
            } else {
                Write-Output 'skip  window launch check (no desktop session)'
            }
        } finally {
            $env:PATH = $savedPath
            $ErrorActionPreference = $savedEap
            Remove-Item $binDir -Recurse -ErrorAction SilentlyContinue
        }
    }

    # 1n. Single-file textures and a stereo photo. red.astc and etc1.pkm carry the very blocks of two Khronos test files
    #     (r8g8b8a8_srgb_mip_astc.ktx2, etc1.ktx) under the 16-byte header of their own format, so each must show exactly
    #     what its KTX twin shows. ARM's reference encoder wrote the footprint_*.astc files and its reference decoder the
    #     BMPs next to them (stored bottom-up, hence the flip; the two decoders round differently, so 1 level is allowed).
    #     quad.mpo is two JPEGs one after the other: the first is what shows.
    $loosePng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-loose.png'
    $twinPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-twin.png'
    foreach ($case in @(@('red.astc', 'r8g8b8a8_srgb_mip_astc.ktx2'), @('etc1.pkm', 'etc1.ktx'))) {
        $loose, $twin = $case
        Remove-Item $loosePng, $twinPng -ErrorAction SilentlyContinue
        $l = Invoke-Pikna @('convert', (Join-Path $ktxDir $loose), '-o', $loosePng)
        $t = Invoke-Pikna @('convert', (Join-Path $ktxDir $twin), '-o', $twinPng)
        if ($l.Code -eq 0 -and $t.Code -eq 0 -and (Test-Path $loosePng) -and (Test-Path $twinPng)) {
            $worst = Get-WorstDifference $loosePng $twinPng
            Check ($worst -eq 0) "$loose shows what $twin shows (worst difference $worst, allowed 0)"
        } else {
            Check $false "convert opens $loose and $twin (exit $($l.Code), $($t.Code))"
        }
    }
    foreach ($name in 'footprint_4x4', 'footprint_6x5', 'footprint_12x12') {
        Remove-Item $loosePng -ErrorAction SilentlyContinue
        $f = Invoke-Pikna @('convert', (Join-Path $ktxDir "astc\$name.astc"), '-o', $loosePng)
        Check ($f.Code -eq 0 -and (Test-Path $loosePng)) "convert opens $name.astc (exit $($f.Code))"
        if (Test-Path $loosePng) {
            $worst = Get-WorstDifference $loosePng (Join-Path $ktxDir "astc\$name.bmp") -FlipSecond
            Check ($worst -le 1) "$name.astc agrees with ARM's reference decoder (worst difference $worst, allowed 1)"
        }
    }
    Remove-Item $loosePng -ErrorAction SilentlyContinue
    $mpo = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad.mpo'), '-o', $loosePng)
    Check ($mpo.Code -eq 0 -and (Test-Path $loosePng) -and (Get-PngSize $loosePng) -eq '16x8') "convert shows the first picture of an MPO (exit $($mpo.Code))"
    Remove-Item $loosePng, $twinPng -ErrorAction SilentlyContinue

    # 1o. DPX and Cineon (film stills), each next to a picture taken out independently. ImageMagick wrote the 7x5
    #     gradients (8/10/12/16-bit, big and little endian, rows that do not end on a 32-bit word) from odd-rgb.png and
    #     odd-gray.png, so they must come back exactly. nuke-bars.dpx and nuke-alpha.dpx are crops of two 10-bit DPX files
    #     Nuke wrote (OpenImageIO-images) and checker.cin a crop of a Cineon file from the same place, each next to
    #     the picture ImageMagick shows for it; ImageMagick rounds 10 bits down to 8 where this rounds to nearest
    #     (1 level in the alpha file), and its log curve is implemented differently (up to 3 levels).
    #     A truncated file is refused with a reason.
    $filmDir = Join-Path $fixtures 'film'
    $filmPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-film.png'
    foreach ($case in @(
            @('im-odd8.dpx', 'odd-rgb.png', 0), @('im-odd10.dpx', 'odd-rgb.png', 0), @('im-odd12-le.dpx', 'odd-rgb.png', 0),
            @('im-odd16.dpx', 'odd-rgb.png', 0), @('im-odd-gray16.dpx', 'odd-gray.png', 0),
            @('nuke-bars.dpx', 'nuke-bars.png', 0), @('nuke-alpha.dpx', 'nuke-alpha.png', 1), @('checker.cin', 'checker.png', 3))) {
        $film, $reference, $allowed = $case
        Remove-Item $filmPng -ErrorAction SilentlyContinue
        $fm = Invoke-Pikna @('convert', (Join-Path $filmDir $film), '-o', $filmPng)
        Check ($fm.Code -eq 0 -and (Test-Path $filmPng)) "convert opens $film (exit $($fm.Code))"
        if (Test-Path $filmPng) {
            $worst = Get-WorstDifference $filmPng (Join-Path $filmDir $reference)
            Check ($worst -le $allowed) "$film agrees with the picture taken out separately (worst difference $worst, allowed $allowed)"
        }
    }
    $cutDpx = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.dpx'
    [IO.File]::WriteAllBytes($cutDpx, [byte[]]([IO.File]::ReadAllBytes((Join-Path $filmDir 'im-odd10.dpx'))[0..8299]))
    Remove-Item $filmPng -ErrorAction SilentlyContinue
    $cutF = Invoke-Pikna @('convert', $cutDpx, '-o', $filmPng)
    Check ($cutF.Code -ne 0 -and (($cutF.Out + $cutF.Err) -match 'DPX')) "a truncated DPX is refused with a reason (exit $($cutF.Code))"
    Remove-Item $filmPng, $cutDpx -ErrorAction SilentlyContinue

    # 1p. GIMP brushes (GBR) and patterns (PAT): a block of raw pixels behind a big-endian header. quad.pat and quad-a.pat
    #     (RGB, RGBA) and quad.gbr and quad-v1.gbr (RGBA, versions 2 and 1) were written from quad.png and quad-a.png to
    #     GIMP's documentation (Pillow and a pure Python reader, gimpformats, read them back the same); recessed.pat,
    #     warning.pat and stripes2px.pat (grey, RGB, RGBA) are files GIMP itself ships (gimp-data), each next to what
    #     gimpformats reads out of it. Every one must come back exactly. A grey brush is a mask, drawn as black ink: only
    #     its size is checked here (the unit tests check its pixels). A truncated file is refused with a reason.
    $gimpDir = Join-Path $fixtures 'gimp-data'
    $gimpPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-gimp.png'
    foreach ($case in @(
            @($fixtures, 'quad.pat', 'quad.png'), @($fixtures, 'quad-a.pat', 'quad-a.png'),
            @($fixtures, 'quad.gbr', 'quad-a.png'), @($fixtures, 'quad-v1.gbr', 'quad-a.png'),
            @($gimpDir, 'recessed.pat', 'recessed.png'), @($gimpDir, 'warning.pat', 'warning.png'),
            @($gimpDir, 'stripes2px.pat', 'stripes2px.png'))) {
        $folder, $gimp, $reference = $case
        Remove-Item $gimpPng -ErrorAction SilentlyContinue
        $gm = Invoke-Pikna @('convert', (Join-Path $folder $gimp), '-o', $gimpPng)
        Check ($gm.Code -eq 0 -and (Test-Path $gimpPng)) "convert opens $gimp (exit $($gm.Code))"
        if (Test-Path $gimpPng) {
            $worst = Get-WorstDifference $gimpPng (Join-Path $folder $reference)
            Check ($worst -eq 0) "$gimp agrees with the picture taken out separately (worst difference $worst)"
        }
    }
    Remove-Item $gimpPng -ErrorAction SilentlyContinue
    $gm = Invoke-Pikna @('convert', (Join-Path $fixtures 'mask.gbr'), '-o', $gimpPng)
    Check ($gm.Code -eq 0 -and (Test-Path $gimpPng) -and (Get-PngSize $gimpPng) -eq '16x8') "convert opens a grey brush (exit $($gm.Code))"
    $cutGbr = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.gbr'
    [IO.File]::WriteAllBytes($cutGbr, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures 'quad.gbr'))[0..299]))
    Remove-Item $gimpPng -ErrorAction SilentlyContinue
    $cutG = Invoke-Pikna @('convert', $cutGbr, '-o', $gimpPng)
    Check ($cutG.Code -ne 0 -and (($cutG.Out + $cutG.Err) -match 'GBR')) "a truncated GBR is refused with a reason (exit $($cutG.Code))"
    Remove-Item $gimpPng, $cutGbr -ErrorAction SilentlyContinue

    # 1q. Valve VTF textures (Source engine). The sample_*.vtf files are srctools' own samples (one per pixel format, each
    #     next to the picture its tests expect); the others were written by srctools from four-quadrant pictures: several
    #     frames, cube maps, resource tables of versions 7.3 to 7.5. Every one must come back exactly (the bump-map formats
    #     are shown without opacity, and their references say so). A truncated file is refused with a reason.
    $vtfDir = Join-Path $fixtures 'vtf'
    $vtfPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-vtf.png'
    foreach ($vtf in 'sample_a8', 'sample_bgr565', 'sample_bgra4444', 'sample_dxt1', 'sample_dxt5', 'sample_ia88',
        'sample_rgb888_bluescreen', 'sample_uvwq8888', 'anim3', 'cube6', 'cube7', 'v73-dxt5', 'v75-dxt1') {
        Remove-Item $vtfPng -ErrorAction SilentlyContinue
        $v = Invoke-Pikna @('convert', (Join-Path $vtfDir "$vtf.vtf"), '-o', $vtfPng)
        Check ($v.Code -eq 0 -and (Test-Path $vtfPng)) "convert opens $vtf.vtf (exit $($v.Code))"
        if (Test-Path $vtfPng) {
            $worst = Get-WorstDifference $vtfPng (Join-Path $vtfDir "$vtf.png")
            Check ($worst -eq 0) "$vtf.vtf agrees with the reference picture (worst difference $worst)"
        }
    }
    $cutVtf = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.vtf'
    [IO.File]::WriteAllBytes($cutVtf, [byte[]]([IO.File]::ReadAllBytes((Join-Path $vtfDir 'sample_dxt1.vtf'))[0..999]))
    Remove-Item $vtfPng -ErrorAction SilentlyContinue
    $cutV = Invoke-Pikna @('convert', $cutVtf, '-o', $vtfPng)
    Check ($cutV.Code -ne 0 -and (($cutV.Out + $cutV.Err) -match 'VTF')) "a truncated VTF is refused with a reason (exit $($cutV.Code))"
    Remove-Item $vtfPng, $cutVtf -ErrorAction SilentlyContinue

    # 1r. Blizzard BLP textures (Warcraft III, World of Warcraft). The samples come from three independent implementations
    #     (Pillow, War3Net, warcraft-rs), each next to the picture it decoded or was made from. Palette storage and the DXT5
    #     with solid blocks must come back exactly; JPEG and DXT1 are lossy or rounded differently by other decoders, so
    #     they get the tolerance their reference needs. A truncated file is refused with a reason.
    $blpDir = Join-Path $fixtures 'blp'
    $blpPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-blp.png'
    foreach ($case in @(
            @('blp2_raw', 'blp2_raw', 0), @('colorPalettedMip8Blp1', 'color', 0), @('colorPalettedMip8Blp2', 'color', 0),
            @('colorDxtMip8Blp2', 'color', 0), @('test_simple_with_alpha', 'test_image_source', 0),
            @('test_rect_with_alpha', 'test_image_source_rect', 0), @('blp1_jpeg', 'blp1_jpeg', 3), @('map101', 'map101', 3),
            @('blp2_dxt1', 'blp2_dxt1', 8), @('blp2_dxt1a', 'blp2_dxt1a', 8))) {
        $blp, $reference, $allowed = $case
        Remove-Item $blpPng -ErrorAction SilentlyContinue
        $b = Invoke-Pikna @('convert', (Join-Path $blpDir "$blp.blp"), '-o', $blpPng)
        Check ($b.Code -eq 0 -and (Test-Path $blpPng)) "convert opens $blp.blp (exit $($b.Code))"
        if (Test-Path $blpPng) {
            $worst = Get-WorstDifference $blpPng (Join-Path $blpDir "$reference.png")
            Check ($worst -le $allowed) "$blp.blp agrees with $reference.png (worst difference $worst, allowed $allowed)"
        }
    }
    $cutBlp = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.blp'
    [IO.File]::WriteAllBytes($cutBlp, [byte[]]([IO.File]::ReadAllBytes((Join-Path $blpDir 'blp2_raw.blp'))[0..999]))
    Remove-Item $blpPng -ErrorAction SilentlyContinue
    $cutB = Invoke-Pikna @('convert', $cutBlp, '-o', $blpPng)
    Check ($cutB.Code -ne 0 -and (($cutB.Out + $cutB.Err) -match 'BLP')) "a truncated BLP is refused with a reason (exit $($cutB.Code))"
    Remove-Item $blpPng, $cutBlp -ErrorAction SilentlyContinue

    # 1s. Old bitmap formats: XWD (X screenshots), PlayStation TIM, Windows 1/2 MSP, MacPaint. The 16x8 files must give
    #     quad.png exactly: the XWD files were taken by xwd on an Xvfb screen of each depth (plain and with -xy planes)
    #     or hand-made after Xlib's rules, the TIM files were written to the specification and read back by ImageMagick.
    #     imagemagick-input.xwd is ImageMagick's own test file, stripes-rle.msp a hand-made run-length MSP and
    #     dither.mac a MacPaint file netpbm wrote, each next to the picture an independent reader made of it.
    #     A truncated file is refused with a reason.
    $oldPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-old.png'
    foreach ($case in @(
            @('quad.xwd', 'quad.png'), @('quad-16.xwd', 'quad.png'), @('quad-8.xwd', 'quad.png'), @('quad-xy.xwd', 'quad.png'),
            @('quad-4bit.xwd', 'quad.png'), @('quad-direct.xwd', 'quad.png'), @('imagemagick-input.xwd', 'imagemagick-input-xwd-ref.png'),
            @('quad-4bit.tim', 'quad.png'), @('quad-8bit.tim', 'quad.png'), @('quad-16bit.tim', 'quad.png'),
            @('quad-24bit.tim', 'quad.png'), @('stripes-rle.msp', 'stripes-rle-msp-ref.png'),
            @('dither.mac', 'dither-mac-ref.png'))) {
        $old, $reference = $case
        Remove-Item $oldPng -ErrorAction SilentlyContinue
        $o = Invoke-Pikna @('convert', (Join-Path $fixtures $old), '-o', $oldPng)
        Check ($o.Code -eq 0 -and (Test-Path $oldPng)) "convert opens $old (exit $($o.Code))"
        if (Test-Path $oldPng) {
            $worst = Get-WorstDifference $oldPng (Join-Path $fixtures $reference)
            Check ($worst -eq 0) "$old agrees with $reference (worst difference $worst)"
        }
    }
    foreach ($case in @(@('quad.xwd', 'XWD'), @('quad-8bit.tim', 'TIM'), @('stripes-rle.msp', 'MSP'), @('dither.mac', 'MacPaint'))) {
        $old, $name = $case
        $cutOld = Join-Path ([IO.Path]::GetTempPath()) "pikna-smoke-cut$([IO.Path]::GetExtension($old))"
        $oldBytes = [IO.File]::ReadAllBytes((Join-Path $fixtures $old))
        [IO.File]::WriteAllBytes($cutOld, [byte[]]($oldBytes[0..($oldBytes.Length - 20)]))
        Remove-Item $oldPng -ErrorAction SilentlyContinue
        $cutO = Invoke-Pikna @('convert', $cutOld, '-o', $oldPng)
        Check ($cutO.Code -ne 0 -and (($cutO.Out + $cutO.Err) -match $name)) "a truncated $name file is refused with a reason (exit $($cutO.Code))"
        Remove-Item $oldPng, $cutOld -ErrorAction SilentlyContinue
    }

    # 1t. Amiga IFF pictures. The plain ones (2-plane palette with and without ByteRun1, 24-bit, PBM from Deluxe Paint on the
    #     PC, a 4-bit palette stored shifted into the high nibble, the first frame of an ANIM) must give quad.png exactly:
    #     netpbm's ppmtoilbm wrote the first three, the rest were made by a small script after the specification. HAM6, HAM8,
    #     Extra Half-Brite and a 13x5 picture are each compared with the picture an independent reader made of it
    #     (netpbm's ilbmtoppm, or a decoder written separately for HAM). A truncated file is refused with a reason.
    $iffPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-iff.png'
    foreach ($case in @(
            @('quad.iff', 'quad.png'), @('quad-raw.iff', 'quad.png'), @('quad-24bit.iff', 'quad.png'),
            @('quad-pbm.iff', 'quad.png'), @('quad-pbm-raw.iff', 'quad.png'), @('quad-shifted.iff', 'quad.png'),
            @('frames.anim', 'quad.png'), @('gradient-ham6.iff', 'gradient-ham6-ref.png'),
            @('gradient-ham8.iff', 'gradient-ham8-ref.png'), @('ham6-hand.iff', 'ham6-hand-ref.png'),
            @('ehb-all.iff', 'ehb-all-ref.png'), @('odd-width.iff', 'odd-width-ref.png'))) {
        $iff, $reference = $case
        Remove-Item $iffPng -ErrorAction SilentlyContinue
        $i = Invoke-Pikna @('convert', (Join-Path $fixtures $iff), '-o', $iffPng)
        Check ($i.Code -eq 0 -and (Test-Path $iffPng)) "convert opens $iff (exit $($i.Code))"
        if (Test-Path $iffPng) {
            $worst = Get-WorstDifference $iffPng (Join-Path $fixtures $reference)
            Check ($worst -eq 0) "$iff agrees with $reference (worst difference $worst)"
        }
    }
    foreach ($iff in @('quad.iff', 'quad-pbm.iff')) {
        $cutIff = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.iff'
        $iffBytes = [IO.File]::ReadAllBytes((Join-Path $fixtures $iff))
        [IO.File]::WriteAllBytes($cutIff, [byte[]]($iffBytes[0..($iffBytes.Length - 20)]))
        Remove-Item $iffPng -ErrorAction SilentlyContinue
        $cutI = Invoke-Pikna @('convert', $cutIff, '-o', $iffPng)
        Check ($cutI.Code -ne 0 -and (($cutI.Out + $cutI.Err) -match 'IFF')) "a truncated $iff is refused with a reason (exit $($cutI.Code))"
        Remove-Item $iffPng, $cutIff -ErrorAction SilentlyContinue
    }

    # 1u. FITS (astronomy) pictures. The RGB ones (three planes, 16-bit and 8-bit) must give quad.png exactly; the made-up
    #     starfield (float32 with noise and a few bright stars, which goes through the automatic stretch) must give the
    #     picture numpy computed on its own from astropy's reading of the file. A truncated file and a tile-compressed one
    #     are refused with a reason.
    $fitsPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-fits.png'
    foreach ($case in @(@('quad-rgb.fits', 'quad.png'), @('quad-rgb-8bit.fits', 'quad.png'), @('starfield.fits', 'starfield-ref.png'))) {
        $fits, $reference = $case
        Remove-Item $fitsPng -ErrorAction SilentlyContinue
        $f = Invoke-Pikna @('convert', (Join-Path $fixtures $fits), '-o', $fitsPng)
        Check ($f.Code -eq 0 -and (Test-Path $fitsPng)) "convert opens $fits (exit $($f.Code))"
        if (Test-Path $fitsPng) {
            $worst = Get-WorstDifference $fitsPng (Join-Path $fixtures $reference)
            Check ($worst -eq 0) "$fits agrees with $reference (worst difference $worst)"
        }
    }
    $cutFits = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.fits'
    [IO.File]::WriteAllBytes($cutFits, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures 'quad-16bit.fits'))[0..3000]))
    Remove-Item $fitsPng -ErrorAction SilentlyContinue
    $cutF = Invoke-Pikna @('convert', $cutFits, '-o', $fitsPng)
    Check ($cutF.Code -ne 0 -and (($cutF.Out + $cutF.Err) -match 'FITS')) "a truncated FITS is refused with a reason (exit $($cutF.Code))"
    Remove-Item $fitsPng -ErrorAction SilentlyContinue
    $zipF = Invoke-Pikna @('convert', (Join-Path $fixtures 'compressed.fits'), '-o', $fitsPng)
    Check ($zipF.Code -ne 0 -and (($zipF.Out + $zipF.Err) -match 'FITS')) "a tile-compressed FITS is refused with a reason (exit $($zipF.Code))"
    Remove-Item $fitsPng, $cutFits -ErrorAction SilentlyContinue

    # 1v. PVR (PowerVR textures, as the iPhone-era games, cocos2d and the PowerVR SDK use them) and the CCZ cocos2d wraps
    #     around them. The PVRTC files (both bit rates, PVR 3 and the old header, with and without alpha), the plain RGBA one
    #     and the CCZ must give the picture an independent reader made of them exactly (the PowerVR SDK's own decompressor
    #     compiled unchanged, texture2ddecoder, zlib); text-fri.pvr and rocks.pvr say their rows run bottom-up, so they must
    #     come out turned over. PVRTC2 is refused by name; a truncated PVR and a truncated CCZ are refused with a reason.
    $pvrDir = Join-Path $fixtures 'ktx\pvr'
    $pvrPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-pvr.png'
    foreach ($case in @(
            @('test_image_pvrtc4bpp_v3.pvr', 'reference-pvrtc4bpp.png'), @('test_image_pvrtc2bpp_v3.pvr', 'reference-pvrtc2bpp.png'),
            @('test_image_pvrtc4bpp.pvr', 'reference-test_image_pvrtc4bpp.png'),
            @('test_image_pvrtc2bpp.pvr', 'reference-test_image_pvrtc2bpp.png'), @('rocks.pvr', 'reference-rocks.png'),
            @('text-fri.pvr', 'reference-text-fri.png'), @('fire_rgba8888.pvr', 'reference-fire_rgba8888.png'),
            @('nonencryptedAtlas.pvr.ccz', 'reference-nonencryptedAtlas.png'))) {
        $pvr, $reference = $case
        Remove-Item $pvrPng -ErrorAction SilentlyContinue
        $p = Invoke-Pikna @('convert', (Join-Path $pvrDir $pvr), '-o', $pvrPng)
        Check ($p.Code -eq 0 -and (Test-Path $pvrPng)) "convert opens $pvr (exit $($p.Code))"
        if (Test-Path $pvrPng) {
            $worst = Get-WorstDifference $pvrPng (Join-Path $pvrDir $reference)
            Check ($worst -eq 0) "$pvr agrees with $reference (worst difference $worst)"
        }
    }
    Remove-Item $pvrPng -ErrorAction SilentlyContinue
    $pvr2 = Invoke-Pikna @('convert', (Join-Path $pvrDir 'test_image_pvrtcii2bpp_v3.pvr'), '-o', $pvrPng)
    Check ($pvr2.Code -ne 0 -and (($pvr2.Out + $pvr2.Err) -match 'PVRTC2')) "a PVRTC2 file is refused by name (exit $($pvr2.Code))"
    foreach ($cutName in @('test_image_pvrtc4bpp_v3.pvr', 'nonencryptedAtlas.pvr.ccz')) {
        $cutPvr = Join-Path ([IO.Path]::GetTempPath()) "pikna-smoke-cut-$cutName"
        [IO.File]::WriteAllBytes($cutPvr, [byte[]]([IO.File]::ReadAllBytes((Join-Path $pvrDir $cutName))[0..99]))
        Remove-Item $pvrPng -ErrorAction SilentlyContinue
        $cutP = Invoke-Pikna @('convert', $cutPvr, '-o', $pvrPng)
        Check ($cutP.Code -ne 0 -and (($cutP.Out + $cutP.Err) -match 'PVR')) "a truncated $cutName is refused with a reason (exit $($cutP.Code))"
        Remove-Item $pvrPng, $cutPvr -ErrorAction SilentlyContinue
    }

    # 1w. Mac PICT pictures. The palette ones (ImageMagick 7 and netpbm's ppmtopict wrote them) and the pixel layouts no tool
    #     writes (2-bit, unpacked 4-bit, wide row counts, 16-bit, raw 32-bit, 24-bit without the pad byte, no 512-byte preface;
    #     a small script made them after the specification) must give quad.png exactly; the 24-bit gradient ImageMagick wrote
    #     must give the PNG it was written from. The JPEG one (a QuickTime JPEG followed by a blank bitmap that must not paint
    #     over it) is lossy, so it only has to land near quad.png. A truncated file is refused with a reason.
    $pictPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-pict.png'
    foreach ($case in @(
            @('quad.pict', 'quad.png'), @('quad-netpbm.pict', 'quad.png'), @('hand-2bit.pict', 'quad.png'),
            @('hand-4bit-raw.pict', 'quad.png'), @('hand-8bit-wide.pict', 'quad.png'), @('hand-16bit.pict', 'quad.png'),
            @('hand-16bit-raw.pict', 'quad.png'), @('hand-32bit-raw.pict', 'quad.png'),
            @('hand-24bit-packed.pict', 'quad.png'), @('hand-24bit-nohdr.pict', 'quad.png'),
            @('gradient-24bit.pict', 'gradient-pict-ref.png'))) {
        $pict, $reference = $case
        Remove-Item $pictPng -ErrorAction SilentlyContinue
        $pc = Invoke-Pikna @('convert', (Join-Path $fixtures $pict), '-o', $pictPng)
        Check ($pc.Code -eq 0 -and (Test-Path $pictPng)) "convert opens $pict (exit $($pc.Code))"
        if (Test-Path $pictPng) {
            $worst = Get-WorstDifference $pictPng (Join-Path $fixtures $reference)
            Check ($worst -eq 0) "$pict agrees with $reference (worst difference $worst)"
        }
    }
    Remove-Item $pictPng -ErrorAction SilentlyContinue
    $pj = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad-jpeg.pict'), '-o', $pictPng)
    Check ($pj.Code -eq 0 -and (Test-Path $pictPng)) "convert opens quad-jpeg.pict (exit $($pj.Code))"
    if (Test-Path $pictPng) {
        $worst = Get-WorstDifference $pictPng (Join-Path $fixtures 'quad.png')
        Check ($worst -le 6) "quad-jpeg.pict is near quad.png, the blank bitmap after the JPEG did not paint over it (worst difference $worst)"
    }
    foreach ($case in @(@('quad.pict', 700), @('quad-jpeg.pict', 800))) {
        $cutName, $keep = $case
        $cutPict = Join-Path ([IO.Path]::GetTempPath()) "pikna-smoke-cut-$cutName"
        [IO.File]::WriteAllBytes($cutPict, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures $cutName))[0..($keep - 1)]))
        Remove-Item $pictPng -ErrorAction SilentlyContinue
        $cutC = Invoke-Pikna @('convert', $cutPict, '-o', $pictPng)
        Check ($cutC.Code -ne 0 -and (($cutC.Out + $cutC.Err) -match 'PICT')) "a truncated $cutName is refused with a reason (exit $($cutC.Code))"
        Remove-Item $pictPng, $cutPict -ErrorAction SilentlyContinue
    }

    # 1x. Kodak Photo CD. hopper.pcd (a real Base-only file from Pillow's tests) must come out as 768x512, and the 96x64 block
    #     at (224,96) that --crop cuts out of it must be the golden crop an independent implementation computed, pixel for
    #     pixel. A file cut after a smaller level still opens as that level (192x128 or 384x256; the info bar carries the
    #     note, the command line does not print it); one cut before even the smallest level is refused with a reason.
    #     An OVERVIEW.PCD (header PCD_OPA) is refused with an explanation; PCL's point cloud with the same extension is
    #     not taken for a Photo CD.
    $pcdPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-pcd.png'
    Remove-Item $pcdPng -ErrorAction SilentlyContinue
    $pcd = Invoke-Pikna @('convert', (Join-Path $fixtures 'hopper.pcd'), '-o', $pcdPng)
    Check ($pcd.Code -eq 0 -and (Test-Path $pcdPng) -and (Get-PngSize $pcdPng) -eq '768x512') "convert opens hopper.pcd at 768x512 (exit $($pcd.Code))"
    Remove-Item $pcdPng -ErrorAction SilentlyContinue
    $pcdCrop = Invoke-Pikna @('convert', (Join-Path $fixtures 'hopper.pcd'), '-o', $pcdPng, '--crop', '224,96,96,64')
    Check ($pcdCrop.Code -eq 0 -and (Test-Path $pcdPng)) "convert crops hopper.pcd (exit $($pcdCrop.Code))"
    if (Test-Path $pcdPng) {
        $worst = Get-WorstDifference $pcdPng (Join-Path $fixtures 'hopper-pcd-crop.png')
        Check ($worst -eq 0) "hopper.pcd agrees with the golden crop (worst difference $worst)"
    }
    foreach ($case in @(@(196608, '384x256'), @(45056, '192x128'))) {
        $keep, $size = $case
        $cutPcd = Join-Path ([IO.Path]::GetTempPath()) "pikna-smoke-cut-$keep.pcd"
        [IO.File]::WriteAllBytes($cutPcd, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures 'hopper.pcd'))[0..($keep - 1)]))
        Remove-Item $pcdPng -ErrorAction SilentlyContinue
        $cutD = Invoke-Pikna @('convert', $cutPcd, '-o', $pcdPng)
        Check ($cutD.Code -eq 0 -and (Test-Path $pcdPng) -and (Get-PngSize $pcdPng) -eq $size) "hopper.pcd cut to $keep bytes still opens as $size (exit $($cutD.Code))"
        Remove-Item $pcdPng, $cutPcd -ErrorAction SilentlyContinue
    }
    $cutPcd = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut-small.pcd'
    [IO.File]::WriteAllBytes($cutPcd, [byte[]]([IO.File]::ReadAllBytes((Join-Path $fixtures 'hopper.pcd'))[0..19999]))
    $cutE = Invoke-Pikna @('convert', $cutPcd, '-o', $pcdPng)
    Check ($cutE.Code -ne 0 -and (($cutE.Out + $cutE.Err) -match 'PCD')) "a Photo CD cut before its smallest level is refused with a reason (exit $($cutE.Code))"
    Remove-Item $pcdPng, $cutPcd -ErrorAction SilentlyContinue
    $overview = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-overview.pcd'
    $overviewBytes = New-Object byte[] 16384
    [Text.Encoding]::ASCII.GetBytes('PCD_OPA').CopyTo($overviewBytes, 0)
    [IO.File]::WriteAllBytes($overview, $overviewBytes)
    $ov = Invoke-Pikna @('convert', $overview, '-o', $pcdPng)
    Check ($ov.Code -ne 0 -and (($ov.Out + $ov.Err) -match 'OVERVIEW') -and -not (Test-Path $pcdPng)) "an OVERVIEW.PCD is refused with an explanation (exit $($ov.Code))"
    $cloud = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cloud.pcd'
    [IO.File]::WriteAllText($cloud, "# .PCD v0.7 - Point Cloud Data file format`nVERSION 0.7`nFIELDS x y z`n")
    $pc2 = Invoke-Pikna @('convert', $cloud, '-o', $pcdPng)
    Check ($pc2.Code -ne 0 -and -not (Test-Path $pcdPng)) "a PCL point cloud named .pcd is not taken for a Photo CD (exit $($pc2.Code))"
    Remove-Item $pcdPng, $overview, $cloud -ErrorAction SilentlyContinue

    # 1y. Autodesk FLIC animations and Quake II WAL textures. convert writes the first frame of an animation, so each FLIC is
    #     compared with the first frame of its reference strip (the frames side by side, drawn by the generating script, not by
    #     a decoder). A FLIC cut inside its last frame still opens, one cut inside its first frame is refused with a reason.
    #     A WAL has no palette of its own: next to colormap.pcx (a made-up one here: indices 1 to 4 are red, blue, green and
    #     white) or inside a Quake II folder tree it must give quad.png exactly, and with no palette near it is refused with
    #     a reason that names colormap.pcx.
    $flicPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-flic.png'
    $flicRef = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-flic-ref.png'
    foreach ($case in @(@('delta-lc.fli', 'delta-lc-fli-ref.png', '0,0,40,12'), @('delta-ss2.flc', 'delta-ss2-flc-ref.png', '0,0,37,9'))) {
        $flic, $strip, $first = $case
        Remove-Item $flicPng, $flicRef -ErrorAction SilentlyContinue
        $f = Invoke-Pikna @('convert', (Join-Path $fixtures $flic), '-o', $flicPng)
        Check ($f.Code -eq 0 -and (Test-Path $flicPng)) "convert opens $flic (exit $($f.Code))"
        $r = Invoke-Pikna @('convert', (Join-Path $fixtures $strip), '-o', $flicRef, '--crop', $first)
        Check ($r.Code -eq 0 -and (Test-Path $flicRef)) "convert cuts the first frame out of $strip (exit $($r.Code))"
        if ((Test-Path $flicPng) -and (Test-Path $flicRef)) {
            $worst = Get-WorstDifference $flicPng $flicRef
            Check ($worst -eq 0) "$flic agrees with the first frame of $strip (worst difference $worst)"
        }
    }
    $flicBytes = [IO.File]::ReadAllBytes((Join-Path $fixtures 'delta-lc.fli'))
    $cutFlic = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-cut.fli'
    [IO.File]::WriteAllBytes($cutFlic, [byte[]]($flicBytes[0..($flicBytes.Length - 21)]))
    Remove-Item $flicPng -ErrorAction SilentlyContinue
    $cutLate = Invoke-Pikna @('convert', $cutFlic, '-o', $flicPng)
    Check ($cutLate.Code -eq 0 -and (Test-Path $flicPng)) "a FLIC cut inside its last frame still opens (exit $($cutLate.Code))"
    [IO.File]::WriteAllBytes($cutFlic, [byte[]]($flicBytes[0..139]))
    Remove-Item $flicPng -ErrorAction SilentlyContinue
    $cutEarly = Invoke-Pikna @('convert', $cutFlic, '-o', $flicPng)
    Check ($cutEarly.Code -ne 0 -and (($cutEarly.Out + $cutEarly.Err) -match 'FLIC') -and -not (Test-Path $flicPng)) "a FLIC cut inside its first frame is refused with a reason (exit $($cutEarly.Code))"
    Remove-Item $flicPng, $flicRef, $cutFlic -ErrorAction SilentlyContinue
    $walPng = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-wal.png'
    Remove-Item $walPng -ErrorAction SilentlyContinue
    $wal = Invoke-Pikna @('convert', (Join-Path $fixtures 'quad.wal'), '-o', $walPng)
    Check ($wal.Code -eq 0 -and (Test-Path $walPng)) "convert opens quad.wal next to its colormap.pcx (exit $($wal.Code))"
    if (Test-Path $walPng) {
        $worst = Get-WorstDifference $walPng (Join-Path $fixtures 'quad.png')
        Check ($worst -eq 0) "quad.wal agrees with quad.png (worst difference $worst)"
    }
    $q2 = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-q2'
    $q2Lonely = Join-Path ([IO.Path]::GetTempPath()) 'pikna-smoke-q2-lonely'
    Remove-Item $q2, $q2Lonely -Recurse -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path (Join-Path $q2 'baseq2\pics'), (Join-Path $q2 'baseq2\textures\e1u1'), $q2Lonely | Out-Null
    Copy-Item (Join-Path $fixtures 'colormap.pcx') (Join-Path $q2 'baseq2\pics\colormap.pcx')
    Copy-Item (Join-Path $fixtures 'quad.wal') (Join-Path $q2 'baseq2\textures\e1u1\quad.wal')
    Copy-Item (Join-Path $fixtures 'quad.wal') (Join-Path $q2Lonely 'quad.wal')
    Remove-Item $walPng -ErrorAction SilentlyContinue
    $walTree = Invoke-Pikna @('convert', (Join-Path $q2 'baseq2\textures\e1u1\quad.wal'), '-o', $walPng)
    Check ($walTree.Code -eq 0 -and (Test-Path $walPng)) "a WAL in a Quake II folder tree finds the palette in baseq2\pics (exit $($walTree.Code))"
    if (Test-Path $walPng) {
        $worst = Get-WorstDifference $walPng (Join-Path $fixtures 'quad.png')
        Check ($worst -eq 0) "the WAL in the folder tree agrees with quad.png (worst difference $worst)"
    }
    Remove-Item $walPng -ErrorAction SilentlyContinue
    $walLonely = Invoke-Pikna @('convert', (Join-Path $q2Lonely 'quad.wal'), '-o', $walPng)
    Check ($walLonely.Code -ne 0 -and (($walLonely.Out + $walLonely.Err) -match 'colormap\.pcx') -and -not (Test-Path $walPng)) "a WAL with no palette near it is refused, and the reason names colormap.pcx (exit $($walLonely.Code))"
    Remove-Item $walPng, $q2, $q2Lonely -Recurse -ErrorAction SilentlyContinue

    # 1z. text recognition: the system engine runs in a helper (Windows PowerShell 5.1) and reads a sample of
    #     big block letters. A machine with no OCR language installed refuses with exit 1 -- the installer
    #     of the runner decides that, not us -- so then only the refusal itself is checked. Nothing may be
    #     left behind in the temp folder either way.
    $ocrSample = Join-Path $fixtures 'ocr-hello.png'
    $ocrTemp = [IO.Path]::GetTempPath()
    $ocrBefore = @(Get-ChildItem $ocrTemp -Directory -Filter 'pikna-ocr-*' -ErrorAction SilentlyContinue | ForEach-Object Name)
    $ocrLangs = Invoke-Pikna @('ocr', '--list-languages', '--engine', 'system')
    if ($ocrLangs.Code -eq 0) {
        $ocrRead = Invoke-Pikna @('ocr', $ocrSample, '--engine', 'system', '--json')
        Check ($ocrRead.Code -eq 0 -and $ocrRead.Out -match '"text":"hello"') "ocr reads the block letters of ocr-hello.png (exit $($ocrRead.Code))"
        Check ($ocrRead.Out -match '"words":\[\{"text":"hello","x":') "ocr --json gives the box of each word, so single characters can be picked"
        $ocrPlain = Invoke-Pikna @('ocr', $ocrSample, '--engine', 'system')
        Check ($ocrPlain.Code -eq 0 -and $ocrPlain.Out.Trim() -eq 'HELLO') "ocr prints the text alone when asked for plain output (got '$($ocrPlain.Out.Trim())')"
    } else {
        Check ($ocrLangs.Code -eq 1 -and $ocrLangs.Err -match 'pikna:') "ocr --list-languages says why this machine cannot read text (exit $($ocrLangs.Code))"
        $ocrRefused = Invoke-Pikna @('ocr', $ocrSample, '--engine', 'system')
        Check ($ocrRefused.Code -eq 1 -and $ocrRefused.Out.Trim() -eq '') "ocr without an OCR language refuses and prints nothing (exit $($ocrRefused.Code))"
    }
    $ocrNone = Invoke-Pikna @('ocr', (Join-Path $ocrTemp 'pikna-smoke-no-such-image.png'))
    Check ($ocrNone.Code -eq 2) "ocr of a file that is not there is a usage error (exit $($ocrNone.Code))"
    $ocrAfter = @(Get-ChildItem $ocrTemp -Directory -Filter 'pikna-ocr-*' -ErrorAction SilentlyContinue | ForEach-Object Name)
    $ocrLeft = @($ocrAfter | Where-Object { $ocrBefore -notcontains $_ })
    Check ($ocrLeft.Count -eq 0) "ocr leaves no temporary folder behind ($($ocrLeft.Count) left)"

    # 1za. a pin is a window of its own, kept by a second process (this exe started with a hidden argument). What can be
    #      checked without a desktop are the refusals that come before any window: wrong usage is exit 2. (The pin itself
    #      is checked with the launcher in 1m, where there is a desktop session.)
    $pinGone = Join-Path $ocrTemp 'pikna-smoke-no-such-image.png'
    $pinNone = Invoke-Pikna @('pin')
    Check ($pinNone.Code -eq 2 -and $pinNone.Err -match 'pikna:') "pin with nothing to pin is a usage error (exit $($pinNone.Code))"
    $pinOpacity = Invoke-Pikna @('pin', '--opacity', '5', $pinGone)
    Check ($pinOpacity.Code -eq 2) "pin with an opacity out of range is a usage error (exit $($pinOpacity.Code))"
    $pinMissing = Invoke-Pikna @('pin', $pinGone)
    Check ($pinMissing.Code -eq 2) "pin of a file that is not there is a usage error (exit $($pinMissing.Code))"

    # 1zb. every frame of an animation as a file of its own: anim.gif has three 8x8 frames, so a folder spin-frames appears
    #      next to the copy holding spin-1.png to spin-3.png. A second run opens 'spin-frames (2)' instead of writing into
    #      the first one, and a still picture is skipped (nothing exported at all is exit 1, and no folder is made for it).
    $frameDir = Join-Path $ocrTemp 'pikna-smoke-frames'
    Remove-Item $frameDir -Recurse -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Path $frameDir | Out-Null
    Copy-Item (Join-Path $fixtures 'anim.gif') (Join-Path $frameDir 'spin.gif')
    $frameRun = Invoke-Pikna @('frames', (Join-Path $frameDir 'spin.gif'))
    Check ($frameRun.Code -eq 0) "frames exports an animated GIF (exit $($frameRun.Code))"
    $made = Get-PageFiles "$frameDir\spin-frames"
    Check ($made -eq 'spin-1.png,spin-2.png,spin-3.png') "the frames are written as numbered files (got $made)"
    if ($made -eq 'spin-1.png,spin-2.png,spin-3.png') {
        $sizes = (1, 2, 3 | ForEach-Object { Get-PngSize "$frameDir\spin-frames\spin-$_.png" }) -join ','
        Check ($sizes -eq '8x8,8x8,8x8') "every frame came out at the size of the animation (got $sizes)"
    }
    $frameAgain = Invoke-Pikna @('frames', (Join-Path $frameDir 'spin.gif'))
    $madeFirst = Get-PageFiles "$frameDir\spin-frames"
    $madeSecond = Get-PageFiles "$frameDir\spin-frames (2)"
    Check ($frameAgain.Code -eq 0 -and $madeFirst -eq 'spin-1.png,spin-2.png,spin-3.png' -and $madeSecond -eq 'spin-1.png,spin-2.png,spin-3.png') "a second run goes into a new folder and leaves the first alone (exit $($frameAgain.Code), first $madeFirst, second $madeSecond)"
    $frameStill = Invoke-Pikna @('frames', (Join-Path $fixtures 'still.gif'), '-o', "$frameDir\still")
    Check ($frameStill.Code -eq 1 -and -not (Test-Path "$frameDir\still")) "a still picture is skipped, and with nothing exported the exit code is 1 (exit $($frameStill.Code))"
    Remove-Item $frameDir -Recurse -ErrorAction SilentlyContinue

    # 2. version info, icon, manifest (all embedded by build.rs)
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Exe)
    Check ($info.FileDescription -eq 'pikna - image viewer') "version info: FileDescription = '$($info.FileDescription)'"
    Check ($info.ProductName -eq 'pikna') "version info: ProductName = '$($info.ProductName)'"
    Check ($info.FileVersion -match '^\d+\.\d+\.\d+$') "version info: FileVersion = '$($info.FileVersion)'"
    $icons = [Pikna.Native]::ExtractIconEx($Exe, -1, $null, $null, 0)
    Check ($icons -ge 1) "the exe carries an icon ($icons icon group)"
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Exe))
    foreach ($needle in 'asInvoker', 'PerMonitorV2', 'longPathAware') {
        Check ($text.Contains($needle)) "manifest mentions $needle"
    }

    # 3. register -> the registry has what Windows looks for -> unregister -> nothing left
    Check (-not (Test-Registered)) 'nothing of pikna is registered before the test'
    $r = Invoke-Pikna @('register', '--no-settings')
    Check ($r.Code -eq 0) "register --no-settings succeeds (exit $($r.Code))"
    Check (Test-Path 'HKCU:\Software\pikna\Capabilities\FileAssociations') 'Capabilities\FileAssociations exists'
    $listed = (Get-ItemProperty 'HKCU:\Software\RegisteredApplications' -Name pikna -ErrorAction SilentlyContinue).pikna
    Check ($listed -eq 'Software\pikna\Capabilities') 'RegisteredApplications points at the capabilities'
    $command = (Get-Item 'HKCU:\Software\Classes\pikna.png\shell\open\command' -ErrorAction SilentlyContinue).GetValue('')
    Check ($command -like "*$Exe*%1*") "the PNG open command runs this exe: $command"
    $withProgids = Get-Item 'HKCU:\Software\Classes\.png\OpenWithProgids' -ErrorAction SilentlyContinue
    Check ($null -ne $withProgids -and $withProgids.GetValueNames() -contains 'pikna.png') '.png OpenWithProgids offers pikna'

    $again = Invoke-Pikna @('register', '--no-settings')
    Check ($again.Code -eq 0) 'registering twice is fine'

    $u = Invoke-Pikna @('unregister')
    Check ($u.Code -eq 0) "unregister succeeds (exit $($u.Code))"
    Check (-not (Test-Registered)) 'nothing of pikna is left after unregister'

    # 4. the experimental one-click default: it takes, or says why not and falls back to `register`.
    #    Either exit is fine (the machine decides); what must hold is that --undo leaves nothing half done.
    $userChoice = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.png\UserChoice'
    $before = (Get-ItemProperty $userChoice -ErrorAction SilentlyContinue).ProgId
    $list = Invoke-Pikna @('set-default', '--list')
    Check ($list.Code -eq 0 -and $list.Out -match 'photos' -and $list.Out -match 'comic') "set-default --list names the presets (exit $($list.Code))"
    $unknown = Invoke-Pikna @('set-default', 'not-a-format', '--no-settings')
    Check ($unknown.Code -eq 2 -and -not (Test-Registered)) "set-default refuses a format it does not know, before writing anything (exit $($unknown.Code))"
    $claim = Invoke-Pikna @('set-default', 'png', '--no-settings')
    Check ($claim.Code -eq 0 -or $claim.Code -eq 1) "set-default png takes, or says why not (exit $($claim.Code))"
    Write-Output "      set-default png said: $((($claim.Out + $claim.Err) -replace '\s+', ' ').Trim())"
    if ($claim.Code -eq 0) {
        $now = (Get-ItemProperty $userChoice -ErrorAction SilentlyContinue).ProgId
        Check ($now -eq 'pikna.png') ".png's default program is pikna.png after a claim that said it took (is '$now')"
    }
    $undo = Invoke-Pikna @('set-default', '--undo')
    Check ($undo.Code -eq 0) "set-default --undo succeeds (exit $($undo.Code))"
    $after = (Get-ItemProperty $userChoice -ErrorAction SilentlyContinue).ProgId
    Check ($after -eq $before) ".png's default program is back to '$before' after --undo (is '$after')"
    Check ($null -eq (Get-Item 'HKCU:\Software\pikna\DefaultBackup' -ErrorAction SilentlyContinue)) 'no backup is left after --undo'
    [void](Invoke-Pikna @('unregister'))
    Check (-not (Test-Registered)) 'nothing of pikna is left after the experimental default'
} finally {
    # leave the machine as we found it, whatever happened above
    if (Test-Registered) { [void](Invoke-Pikna @('unregister')) }
    Remove-Item $png, $broken -ErrorAction SilentlyContinue
}

if ($failures.Count -gt 0) {
    Write-Output ''
    Write-Output "$($failures.Count) check(s) failed."
    exit 1
}
Write-Output ''
Write-Output 'all smoke checks passed.'
# Say "success" explicitly. GitHub Actions' pwsh wrapper ends every step with `exit $LASTEXITCODE`, and
# $LASTEXITCODE keeps the code of the last native command run directly above (1m runs commands that are
# supposed to fail), which would turn a passing run into a failed step.
exit 0
