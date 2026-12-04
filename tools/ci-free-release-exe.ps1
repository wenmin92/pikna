<#
  ASCII only on purpose: Windows PowerShell 5.1 reads BOM-less files as ANSI.

  CI, before the size gate: make the old binaries in target\release deletable, and say who holds them if not.

  Why: `cargo build --release` deletes the old target\release\pikna.exe before it links a new one. On Windows an
  exe that is running, or mapped by another program, cannot be deleted ("Access is denied", os error 5), and the
  whole size gate fails. That happened on 2026-12-03 and again on 2026-12-04; the self-hosted runner is on another
  computer and nobody could tell what held the file.

  It does three things, and only in CI (not inside size-gate.ps1: on a developer's machine a pikna.exe that is
  open on purpose must not be killed by a size check):
    1. Every pikna*.exe process whose image is under <repo>\target\ is listed (id, parent, start time, command
       line) and stopped. Other processes under target\ are listed and left alone.
    2. target\release\pikna.exe and pikna-com.exe are deleted (retried a few times if locked). cargo links a fresh
       one when the file is missing, even if the build is up to date.
    3. If one still cannot be deleted, the Restart Manager is asked who holds it and the answer goes to the log.

  This is cleanup and evidence only: every failure is printed, none fails the step, the exit code is always 0
  (if the file stays locked, the build after it fails as before, but the log now says why).

  Usage:
    pwsh -File tools/ci-free-release-exe.ps1
    pwsh -File tools/ci-free-release-exe.ps1 -Root D:\some\checkout -Tries 3 -WaitSeconds 1
#>
param(
    [string]$Root = (Split-Path -Parent $PSScriptRoot),
    [int]$Tries = 5,
    [int]$WaitSeconds = 3
)

$ErrorActionPreference = 'Continue'
$target = Join-Path $Root 'target'
$prefix = $target.TrimEnd('\') + '\'
$release = Join-Path $target 'release'

Write-Output ('root     {0}' -f $Root)
try {
    Write-Output ('session  user {0}, session id {1}, interactive {2}' -f [Environment]::UserName, (Get-Process -Id $PID).SessionId, [Environment]::UserInteractive)
} catch {
    Write-Output ('session  unknown: {0}' -f $_.Exception.Message)
}

# 1. Processes still running from target\
try {
    $running = @(Get-CimInstance -ClassName Win32_Process -ErrorAction Stop |
        Where-Object { $_.ExecutablePath -and $_.ProcessId -ne $PID -and $_.ExecutablePath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) })
    if ($running.Count -eq 0) {
        Write-Output 'procs    nothing is running from target\'
    }
    foreach ($p in $running) {
        $cmd = if ($p.CommandLine) { $p.CommandLine } else { '' }
        if ($cmd.Length -gt 200) { $cmd = $cmd.Substring(0, 200) + '...' }
        $started = if ($p.CreationDate) { $p.CreationDate.ToString('yyyy-MM-dd HH:mm:ss') } else { '?' }
        $parent = Get-Process -Id $p.ParentProcessId -ErrorAction SilentlyContinue
        $parentText = if ($parent) { '{0} {1}' -f $p.ParentProcessId, $parent.ProcessName } else { '{0} (gone)' -f $p.ParentProcessId }
        $what = '{0} (pid {1}, parent {2}, started {3}): {4}' -f $p.Name, $p.ProcessId, $parentText, $started, $cmd
        if ($p.Name -like 'pikna*') {
            try {
                Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop
                Wait-Process -Id $p.ProcessId -Timeout 10 -ErrorAction SilentlyContinue
            } catch {
                Write-Output ('warn     could not stop {0}: {1}' -f $what, $_.Exception.Message)
                continue
            }
            if (Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue) {
                Write-Output ('warn     still running after Stop-Process: {0}' -f $what)
            } else {
                Write-Output ('stopped  {0}' -f $what)
            }
        } else {
            Write-Output ('left     {0}' -f $what)
        }
    }
} catch {
    Write-Output ('warn     could not list processes: {0}' -f $_.Exception.Message)
}

# The Restart Manager answers "who holds this file". The C# is written to compile under Windows PowerShell 5.1
# too (no ?. and no string interpolation).
$restartManager = @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace PiknaCi {
    public static class FileLockers {
        [StructLayout(LayoutKind.Sequential)]
        struct RM_UNIQUE_PROCESS {
            public int dwProcessId;
            public System.Runtime.InteropServices.ComTypes.FILETIME ProcessStartTime;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct RM_PROCESS_INFO {
            public RM_UNIQUE_PROCESS Process;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string strAppName;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string strServiceShortName;
            public int ApplicationType;
            public uint AppStatus;
            public uint TSSessionId;
            [MarshalAs(UnmanagedType.Bool)] public bool bRestartable;
        }

        [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)]
        static extern int RmStartSession(out uint pSessionHandle, int dwSessionFlags, StringBuilder strSessionKey);

        [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)]
        static extern int RmRegisterResources(uint pSessionHandle, uint nFiles, string[] rgsFilenames,
            uint nApplications, IntPtr rgApplications, uint nServices, string[] rgsServiceNames);

        [DllImport("rstrtmgr.dll")]
        static extern int RmGetList(uint dwSessionHandle, out uint pnProcInfoNeeded, ref uint pnProcInfo,
            [In, Out] RM_PROCESS_INFO[] rgAffectedApps, ref uint lpdwRebootReasons);

        [DllImport("rstrtmgr.dll")]
        static extern int RmEndSession(uint pSessionHandle);

        const int ERROR_MORE_DATA = 234;

        // The programs holding the file, as "id name"; an empty list when nobody does; throws on an API error.
        public static List<string> Of(string file) {
            uint session;
            StringBuilder key = new StringBuilder(33);
            int rc = RmStartSession(out session, 0, key);
            if (rc != 0) throw new Exception("RmStartSession failed: " + rc);
            try {
                rc = RmRegisterResources(session, 1, new string[] { file }, 0, IntPtr.Zero, 0, null);
                if (rc != 0) throw new Exception("RmRegisterResources failed: " + rc);
                uint needed = 0, count = 0, reasons = 0;
                rc = RmGetList(session, out needed, ref count, null, ref reasons);
                List<string> result = new List<string>();
                if (rc == 0) return result;
                if (rc != ERROR_MORE_DATA) throw new Exception("RmGetList failed: " + rc);
                RM_PROCESS_INFO[] infos = new RM_PROCESS_INFO[needed];
                count = needed;
                rc = RmGetList(session, out needed, ref count, infos, ref reasons);
                if (rc != 0) throw new Exception("RmGetList failed: " + rc);
                for (int i = 0; i < count; i++) {
                    result.Add(string.Format("{0} {1}", infos[i].Process.dwProcessId, infos[i].strAppName));
                }
                return result;
            } finally {
                RmEndSession(session);
            }
        }
    }
}
'@

function Write-Lockers([string]$path) {
    try {
        if (-not ('PiknaCi.FileLockers' -as [type])) { Add-Type -TypeDefinition $restartManager -Language CSharp }
        $holders = @([PiknaCi.FileLockers]::Of($path))
        if ($holders.Count -eq 0) {
            Write-Host '         Restart Manager reports no process holding it (an antivirus scan, or a mapped view it cannot see?)'
        }
        foreach ($h in $holders) { Write-Host ('         held by: {0}' -f $h) }
    } catch {
        Write-Host ('         Restart Manager unavailable: {0}' -f $_.Exception.Message)
    }
}

# 2 and 3. Delete the old binaries; if one cannot be deleted, ask who holds it
foreach ($name in 'pikna.exe', 'pikna-com.exe') {
    $path = Join-Path $release $name
    if (-not (Test-Path -LiteralPath $path)) {
        Write-Output ('exe      release\{0} is not there (nothing built yet)' -f $name)
        continue
    }
    $removed = $false
    $attempt = 0
    $message = ''
    while ($attempt -lt $Tries -and -not $removed) {
        $attempt++
        try {
            Remove-Item -LiteralPath $path -Force -ErrorAction Stop
            $removed = $true
        } catch {
            $message = $_.Exception.Message
            if (-not (Test-Path -LiteralPath $path)) {
                $removed = $true
            } elseif ($attempt -lt $Tries) {
                Start-Sleep -Seconds $WaitSeconds
            }
        }
    }
    if ($removed -and $attempt -eq 1) {
        Write-Output ('exe      removed release\{0}; the build links a fresh one' -f $name)
    } elseif ($removed) {
        Write-Output ('warn     removed release\{0} only on try {1} of {2}; it was locked before: {3}' -f $name, $attempt, $Tries, $message)
    } else {
        Write-Output ('FAIL     release\{0} is still locked after {1} tries: {2}' -f $name, $Tries, $message)
        Write-Lockers $path
    }
}

exit 0
