<#
  Size gate: build the release binary and fail if it exceeds the budget.

  Size is a soft goal. Pikna wants to stay small, but functionality comes first: formats that designers
  and other graphics people need (vector graphics, PDF, ...) are worth their weight. The budget below is a
  tripwire, not a target: it exists so that growth is a conscious decision. When a feature needs more room,
  raise the number in the same commit and write the measured cost in the commit message. Every heavy codec is
  an optional Cargo feature, so `tools/size-matrix.ps1` can tell what each one costs.

  The release build is made with the registry source paths remapped (see Get-RemapFlags): panic
  messages embed the source path of every crate, and without the remap they carry the builder's
  home directory (including the user name) and cost ~18 KB. Ship the binary this script produces.

  Usage:
    powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1
    powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1 -NoBuild
    powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1 -Limit 3145728
    PIKNA_GLIBC_FLOOR=2.28 pwsh tools/size-gate.ps1     (Linux: build with zig for glibc 2.28, see below)
#>
param(
    # 0 = the budget for this platform (below). Pass bytes, not "5MB": Windows PowerShell 5.1 does not accept
    # the suffix on the command line.
    [int64]$Limit = 0,
    [switch]$NoBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# Budgets in bytes. The same code is larger on Linux than on Windows (ELF carries ~0.8 MiB of unwind tables where
# PE carries ~0.25 MiB, position-independent code adds a relocation table, and Linux ships both an X11 and a
# Wayland window backend), so Linux gets its own, higher, number. The Windows budget covers the code both share;
# the Linux one catches what is specific to it. macOS (8.36 MiB on the CI Mac, against 10.77 MiB for Windows and
# 10.76 MiB on the arm64 Linux runner) is the smallest: HEIF/AVIF go through the system's ImageIO and there is no
# window-system pair to carry, so it has its own, lower, number and does not hide growth behind Linux's headroom.
# The Linux budget was set for x86_64, which measured 12.70 MiB on CI before the hosted runner's quota ran out and
# 13.03 MiB in a local WSL build (with the remap) after OCR, the edit view, the one-click default and pin; the arm64
# runner measures 10.76 MiB, so it is the x86_64 number that decides this budget.
#
# History (each raise is a decision, with the measured cost in the commit message):
#   4 MiB (the original hard goal) -> 6 / 8 MiB (SVG) -> 10 / 12 MiB (PDF/AI: Windows 5.85 -> 9.29 MiB, +3.45 MiB)
#   -> 11 / 13 MiB (OpenEXR: Windows 9.44 -> 9.90 MiB, +0.46 MiB; the old budget had 0.10 MiB left, and the next
#   formats (BC6H, EPS previews, project-file previews) need room).
#   macOS got its own 9 MiB when CI first measured it (7.68 MiB, 1.32 MiB of headroom, like the other two).
#   -> 12 / 14 MiB (the settings panel, edit view, OCR, one-click default and pin together: Windows 10.52 -> 10.77 MiB,
#   +0.25 MiB, 0.23 MiB left; Linux x86_64 12.79 -> 13.03 MiB, 28 KB over; character-level OCR selection and the next
#   pin features need room, and a gate that is already red or nearly so only gets in their way).
#   macOS 9 -> 9.5 MiB (the on-disk thumbnail cache, #28: Windows +23,552 B measured, macOS had only 23 KiB of
#   headroom left after the thumbnail badges, so the gate would have gone red on the same code; the raise follows
#   the #30 policy of budgeting headroom for platform noise instead of shaving bytes off features).
#   Linux 14 -> 14.5 MiB (the first-run keymap preset chooser, #29 slice 3: Windows +53,248 B measured;
#   x86_64 had only 44,296 B of headroom left after slices 1+2, so the same code would have gone red there.
#   Same #30 policy; the remaining preset slices are small, but the floating title bar planned next is not,
#   and a nearly-red gate only gets in its way).
#   Windows 12 -> 12.5 MiB (the accessibility work, #35: ten batches measured in docs/size.md together cost
#   ~60 KiB and left 67,072 B of headroom, so even a small fix could trip the gate. Per the maintainer's
#   directive on #30 — loosen the budget a bit when it does not fit, rather than shaving features — the
#   raise lands ahead of the next batch, and only for the platform under pressure; Linux and macOS keep
#   their headroom).
#   Windows 12.5 -> 14.5, Linux 14.5 -> 17, macOS 9.5 -> 12 MiB (AVIF output, #24/#30: the maintainer
#   decided to raise the budget and embed ravif with threading and assembly; measured cost on the
#   MSYS2 toolchain with the path remap: Windows 12,515,840 -> 14,670,336 bytes, +2,154,496 ≈ +2.05 MiB
#   — the nasm-built rav1e assembly is what makes encoding speeds practical. Linux and macOS are raised
#   in proportion per the #30 decision; their CI measurements are recorded in docs/size.md and the
#   numbers tightened if the real cost comes out smaller).
$windowsBudget = 14.5MB
$macBudget = 12MB
$otherBudget = 17MB

# Windows ships a second, tiny file next to pikna.exe: pikna.com, the console entry point (crates/pikna-com).
# pikna.exe is a GUI program, so a terminal neither waits for it nor hands back its exit code; the launcher
# (found first, because .COM comes before .EXE in PATHEXT) runs the command-line verbs in the terminal and
# waits for them. It is almost all Rust std (measured: 324 KiB); the number is a tripwire against it growing.
$launcherBudget = 400KB

# Linux release for older systems (Issue #14). With PIKNA_GLIBC_FLOOR set (CI sets it, to 2.28), the binary is built by
# `cargo zigbuild --target <cpu>-unknown-linux-gnu.<floor>`, which pins the glibc symbol versions at or below the
# floor. A plain `cargo build` asks for whatever glibc the build machine has: GLIBC_2.43 once on the CI runners, which
# no released distribution could start. The result then lands in target/<cpu>-unknown-linux-gnu/release/ instead of
# target/release/, and tools/glibc-gate.sh is the check that the floor held. Needs zig and cargo-zigbuild (CI gets
# them from tools/ci-install-zig.sh). Not set: a plain build, as on Windows and macOS.
$glibcFloor = $env:PIKNA_GLIBC_FLOOR
$releaseDir = Join-Path $root 'target/release'
if ($glibcFloor) {
    if ($env:OS -eq 'Windows_NT' -or $IsMacOS) { throw 'PIKNA_GLIBC_FLOOR only applies to Linux builds' }
    $cpu = switch ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture) {
        'X64' { 'x86_64' }
        'Arm64' { 'aarch64' }
        default { throw "no zigbuild target for $_" }
    }
    $triple = "$cpu-unknown-linux-gnu"
    $releaseDir = Join-Path $root "target/$triple/release"
}

# `--remap-path-prefix` for every crates.io index checkout (`$CARGO_HOME/registry/src/index.crates.io-<hash>/`),
# so `...\registry\src\index.crates.io-<hash>\fax-0.2.7\src\maps.rs` becomes `fax-0.2.7\src\maps.rs`.
function Get-RemapFlags {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo' }
    $src = Join-Path $cargoHome 'registry/src'
    if (-not (Test-Path $src)) {
        # A fresh machine (a GitHub-hosted runner, a new clone) has not downloaded the dependencies yet, and the paths
        # to remap are those of the downloaded sources: fetch them first, or the flags come out empty and the binary
        # keeps the builder's home directory in its panic messages.
        cargo fetch --locked --quiet
        if ($LASTEXITCODE -ne 0) { throw 'cargo fetch failed' }
    }
    if (-not (Test-Path $src)) { return @() }
    $sep = [IO.Path]::DirectorySeparatorChar
    Get-ChildItem $src -Directory | ForEach-Object { "--remap-path-prefix=$($_.FullName)$sep=" }
}

if ($Limit -le 0) {
    # $IsMacOS exists in PowerShell 7 only; Windows PowerShell 5.1 (Windows only) never gets that far
    $Limit = if ($env:OS -eq 'Windows_NT') { $windowsBudget } elseif ($IsMacOS) { $macBudget } else { $otherBudget }
}

if (-not $NoBuild) {
    # CARGO_ENCODED_RUSTFLAGS (0x1f-separated) copes with spaces in paths, unlike RUSTFLAGS
    $flags = @(Get-RemapFlags)
    if ($flags.Count -gt 0) { $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f }
    if ($glibcFloor) {
        cargo zigbuild --release --target "$triple.$glibcFloor"
        if ($LASTEXITCODE -ne 0) { throw 'cargo zigbuild --release failed' }
    } else {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
    }
    # not a default member: the launcher is only shipped on Windows
    if ($env:OS -eq 'Windows_NT') {
        cargo build --release -p pikna-com
        if ($LASTEXITCODE -ne 0) { throw 'cargo build --release -p pikna-com failed' }
    }
}

$name = if ($env:OS -eq 'Windows_NT') { 'pikna.exe' } else { 'pikna' }
$exe = Join-Path $releaseDir $name
if (-not (Test-Path $exe)) { throw "binary not found: $exe" }

$size = (Get-Item $exe).Length
$mib = { param($n) '{0:N2} MiB' -f ($n / 1MB) }
$line = '{0}: {1:N0} bytes ({2}) / budget {3:N0} bytes ({4})' -f $name, $size, (& $mib $size), $Limit, (& $mib $Limit)

if ($size -gt $Limit) {
    Write-Output "FAIL  $line"
    Write-Output ('      over budget by {0:N0} bytes' -f ($size - $Limit))
    Write-Output '      raise the budget in tools/size-gate.ps1 on purpose (and say what the growth buys), or trim'
    exit 1
}
Write-Output "OK    $line"
Write-Output ('      headroom {0:N0} bytes ({1})' -f ($Limit - $size), (& $mib ($Limit - $size)))
if ($glibcFloor) { Write-Output "      built with zig for glibc $glibcFloor, in $releaseDir (check it with tools/glibc-gate.sh)" }

if ($env:OS -eq 'Windows_NT') {
    $com = Join-Path $root (Join-Path 'target' (Join-Path 'release' 'pikna-com.exe'))
    if (-not (Test-Path $com)) { throw "launcher not found: $com" }
    $comSize = (Get-Item $com).Length
    $comLine = 'pikna.com: {0:N0} bytes ({1}) / budget {2:N0} bytes ({3})' -f $comSize, (& $mib $comSize), $launcherBudget, (& $mib $launcherBudget)
    if ($comSize -gt $launcherBudget) {
        Write-Output "FAIL  $comLine"
        Write-Output ('      over budget by {0:N0} bytes' -f ($comSize - $launcherBudget))
        exit 1
    }
    Write-Output "OK    $comLine"
}
