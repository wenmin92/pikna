<#
  Release-exe smoke test (Windows).

  Checks what unit tests cannot see: the shipped exe starts at all (a broken manifest makes Windows
  refuse to load it), it carries its icon, version info and manifest, and `register` / `unregister`
  round-trip through the real registry. Only HKCU\Software\imago, HKCU\Software\Classes\imago.* and the
  entries `register` itself writes are touched, and everything is removed again at the end.

  Usage:
    powershell -ExecutionPolicy Bypass -File tools/smoke-windows.ps1
    powershell -ExecutionPolicy Bypass -File tools/smoke-windows.ps1 -Exe path\to\imago.exe
#>
param(
    [string]$Exe = (Join-Path (Split-Path -Parent $PSScriptRoot) 'target\release\imago.exe')
)

$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) { throw "binary not found: $Exe" }
$Exe = (Resolve-Path $Exe).Path

Add-Type -Namespace Imago -Name Native -MemberDefinition @'
[DllImport("shell32.dll", CharSet = CharSet.Unicode)]
public static extern uint ExtractIconEx(string file, int index, IntPtr[] large, IntPtr[] small, uint count);
'@

$failures = New-Object System.Collections.Generic.List[string]
function Check([bool]$ok, [string]$what) {
    if ($ok) { Write-Output "ok    $what" } else { Write-Output "FAIL  $what"; $failures.Add($what) }
}

# A GUI-subsystem exe does not make PowerShell wait for it: use Start-Process -Wait and collect
# the output through files.
function Invoke-Imago([string[]]$Arguments) {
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
    (Test-Path 'HKCU:\Software\imago') -or (Test-Path 'HKCU:\Software\Classes\imago.png') -or
    (Test-Path 'HKCU:\Software\Classes\Applications\imago.exe') -or
    ($null -ne (Get-ItemProperty 'HKCU:\Software\RegisteredApplications' -Name imago -ErrorAction SilentlyContinue))
}

try {
    # 1. starts, and says what it is
    $v = Invoke-Imago @('--version')
    Check ($v.Code -eq 0 -and $v.Out -match 'imago') "--version starts and answers (exit $($v.Code))"

    # 2. version info, icon, manifest (all embedded by build.rs)
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Exe)
    Check ($info.FileDescription -eq 'imago - image viewer') "version info: FileDescription = '$($info.FileDescription)'"
    Check ($info.ProductName -eq 'imago') "version info: ProductName = '$($info.ProductName)'"
    Check ($info.FileVersion -match '^\d+\.\d+\.\d+$') "version info: FileVersion = '$($info.FileVersion)'"
    $icons = [Imago.Native]::ExtractIconEx($Exe, -1, $null, $null, 0)
    Check ($icons -ge 1) "the exe carries an icon ($icons icon group)"
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Exe))
    foreach ($needle in 'asInvoker', 'PerMonitorV2', 'longPathAware') {
        Check ($text.Contains($needle)) "manifest mentions $needle"
    }

    # 3. register -> the registry has what Windows looks for -> unregister -> nothing left
    Check (-not (Test-Registered)) 'nothing of imago is registered before the test'
    $r = Invoke-Imago @('register', '--no-settings')
    Check ($r.Code -eq 0) "register --no-settings succeeds (exit $($r.Code))"
    Check (Test-Path 'HKCU:\Software\imago\Capabilities\FileAssociations') 'Capabilities\FileAssociations exists'
    $listed = (Get-ItemProperty 'HKCU:\Software\RegisteredApplications' -Name imago -ErrorAction SilentlyContinue).imago
    Check ($listed -eq 'Software\imago\Capabilities') 'RegisteredApplications points at the capabilities'
    $command = (Get-Item 'HKCU:\Software\Classes\imago.png\shell\open\command' -ErrorAction SilentlyContinue).GetValue('')
    Check ($command -like "*$Exe*%1*") "the PNG open command runs this exe: $command"
    $withProgids = Get-Item 'HKCU:\Software\Classes\.png\OpenWithProgids' -ErrorAction SilentlyContinue
    Check ($null -ne $withProgids -and $withProgids.GetValueNames() -contains 'imago.png') '.png OpenWithProgids offers imago'

    $again = Invoke-Imago @('register', '--no-settings')
    Check ($again.Code -eq 0) 'registering twice is fine'

    $u = Invoke-Imago @('unregister')
    Check ($u.Code -eq 0) "unregister succeeds (exit $($u.Code))"
    Check (-not (Test-Registered)) 'nothing of imago is left after unregister'
} finally {
    # leave the machine as we found it, whatever happened above
    if (Test-Registered) { [void](Invoke-Imago @('unregister')) }
}

if ($failures.Count -gt 0) {
    Write-Output ''
    Write-Output "$($failures.Count) check(s) failed."
    exit 1
}
Write-Output ''
Write-Output 'all smoke checks passed.'
