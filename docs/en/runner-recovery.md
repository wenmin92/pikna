# Recovering the self-hosted runners

This page is for the repository maintainers: what to check first, and how to recover, when a self-hosted CI runner is offline or stuck, or when its machine has been rebuilt. It is not user documentation; people who only use Pikna do not need any of this.

- [When to use this page](#when-to-use-this-page)
- [Topology and boundaries](#topology-and-boundaries)
- [Check before reinstalling](#check-before-reinstalling)
- [The Windows runner](#the-windows-runner)
- [The Linux x86_64 runner (WSL)](#the-linux-x86_64-runner-wsl)
- [Disk space and caches](#disk-space-and-caches)
- [Fallback and drills](#fallback-and-drills)
- [The AMSI incident of December 2026](#the-amsi-incident-of-december-2026)

## When to use this page

Use this page when one of these happens:

- A self-hosted runner is offline in the repository’s Settings → Actions → Runners list.
- A self-hosted job stays queued while the GitHub-hosted backup checks have already finished.
- A job hangs in a `pwsh` or `bash` step, and the same shell cannot start on the runner machine either.
- The machine has rebooted, the system has been restored, or the machine has been replaced, and the runner has to be registered again.

If you only want to confirm formatting, i18n, clippy and the tests, run `ci.yml` manually in Actions with `backup_only` set to `true`. It uses only GitHub-hosted runners, but it does not run the size gate or the smoke tests and does not upload the builds, so it is not a complete replacement.

## Topology and boundaries

| Runner | Where it is | Service or directory | CI job |
| --- | --- | --- | --- |
| `EVO-X1PRO` | Windows on EVO-X1Pro | `C:\actions-runner`; service `actions.runner.wenmin92-pikna.EVO-X1PRO` | Windows (GNU) |
| `EVO-X1PRO-WSL` | The `gha-runner` WSL distribution on the same machine | `/actions-runner`; systemd service `actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service` | Linux (x86_64) |
| `OracleA1` | A Linux ARM64 runner named `OracleA1` | Not verified for this version of the page | Linux (arm64) |
| `zhuzideMacBook-Pro` | The maintainer’s Mac | Not verified for this version of the page | macOS |

The boundaries come first:

- The Windows and WSL runners are both on the development machine and are production CI infrastructure. Do not use them as experiment sandboxes, and do not end `Runner*` processes or empty `_work` just to try something.
- Use registration and removal tokens immediately after receiving them from the GitHub page or API. Never write them into documentation, issues, chat logs or the repository. Do not copy `.credentials` or `.credentials_rsaparams` into a public place either.
- Pull requests from forks must never reach the self-hosted runners. The maintainer-approval setting in the repository is the security boundary; the conditions in `ci.yml` only optimize scheduling.
- The recovery steps for `OracleA1` and `zhuzideMacBook-Pro` have no real-machine evidence yet. After the next verified reinstall or recovery, using [GitHub’s official documentation](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners), add the reusable parts to this page.

## Check before reinstalling

1. First check what state GitHub thinks the runner is in (repository administration permission is required):

   ```powershell
   gh api repos/wenmin92/pikna/actions/runners --jq '.runners[] | [.name,.os,.status,.busy] | @tsv'
   ```

2. For the Windows runner, check the service and the processes:

   ```powershell
   Get-Service actions.runner.wenmin92-pikna.EVO-X1PRO
   Get-Process Runner.Listener,Runner.Worker -ErrorAction SilentlyContinue
   ```

3. For the WSL runner, check the systemd service and the processes:

   ```powershell
   wsl.exe -d gha-runner -- systemctl is-active actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service
   wsl.exe -d gha-runner -- sh -c 'ps -eo args | grep Runner | grep -v grep'
   ```

4. Then read the diagnostic logs. On Windows they are in `C:\actions-runner\_diag`; in WSL they are in `/actions-runner/_diag`. Start with the newest `Runner_*.log` and `Worker_*.log`, and do not paste a whole log into a public issue without checking it first.
5. If even a minimal `pwsh -NoProfile -NonInteractive -Command "Get-Date"` does not exit on Windows, the problem is outside the runner. Collect evidence using the AMSI incident index below before reinstalling anything.

## The Windows runner

### The service is stopped

If only the service is stopped, start it from an elevated PowerShell window and check it again:

```powershell
Start-Service actions.runner.wenmin92-pikna.EVO-X1PRO
Get-Service actions.runner.wenmin92-pikna.EVO-X1PRO
```

If the service starts and the runner is online in GitHub again, stop here; do not continue into a reinstall.

### Registering it again

Register the runner again only when the machine has been rebuilt, the configuration is broken, or the service repeatedly cannot start:

1. Preserve the evidence that matters first: the relevant logs in `_diag`, and `.env`. Do not back up `.credentials` or `.credentials_rsaparams` into a public or synchronized folder.
2. Get a fresh removal token from the repository’s runner settings page, then unregister the runner in an elevated PowerShell window:

   ```powershell
   cd C:\actions-runner
   .\config.cmd remove --token <REMOVAL_TOKEN>
   ```

3. After unregistering it, rename or remove the old directory first, then download and extract the current Windows x64 runner shown on the GitHub page into `C:\actions-runner`; do not delete the directory while the service is still registered. The lesson from December 2026: Windows service installation was broken in `2.339.0` and fixed in `2.339.1`; do not pin an old version forever.
4. Register it again with a fresh registration token. The current name, work folder and service account are:

   ```powershell
   .\config.cmd --url https://github.com/wenmin92/pikna --token <REGISTRATION_TOKEN> --name EVO-X1PRO --work _work --unattended --runasservice --windowslogonaccount "NT AUTHORITY\NETWORK SERVICE"
   ```

5. Restore `.env` before starting the service. As of 2026-12-24, `.env` contains at least these machine-local facts: `CARGO_HOME=C:\rust\cargo`, `RUSTUP_HOME=C:\rust\rustup`, a `PATH` containing PowerShell 7, Git, Python, Rust, dotnet and WSL, `http_proxy` and `https_proxy` pointing to `http://127.0.0.1:7890`, and `no_proxy` set to `localhost,127.0.0.1`. If the proxy port changes, update this file; do not work around it in CI scripts.

## The Linux x86_64 runner (WSL)

### The service is stopped

Restart the service and check it again first:

```powershell
wsl.exe -d gha-runner -u root -- systemctl restart actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service
wsl.exe -d gha-runner -u root -- systemctl is-active actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service
```

If the service starts and the runner is online in GitHub again, stop here.

### Registering it again

1. Preserve `_diag`, `.env` and the systemd drop-ins first: `/etc/systemd/system/actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service.d/override.conf` restarts the service 15 seconds after it exits; `proxy.conf` in the same directory writes the proxy environment through `/usr/local/sbin/gha-runner-proxy`. They are not part of the runner package.
2. Stop and uninstall the service, then unregister the runner:

   ```bash
   cd /actions-runner
   sudo ./svc.sh stop
   sudo ./svc.sh uninstall
   ./config.sh remove --token <REMOVAL_TOKEN>
   ```

3. After unregistering it, rename or remove the old directory first, then download and extract the current Linux x64 runner shown on the GitHub page into `/actions-runner`. The directory must belong to the `runner` user; if you extract it as root, run `chown -R runner:runner /actions-runner`. Then register it again:

   ```bash
   ./config.sh --url https://github.com/wenmin92/pikna --token <REGISTRATION_TOKEN> --name EVO-X1PRO-WSL --work _work --unattended
   sudo ./svc.sh install runner
   ```

4. Restore `.env` and the two systemd drop-ins, then start it:

   ```bash
   sudo systemctl daemon-reload
   sudo ./svc.sh start
   ```

5. As of 2026-12-24, `.env` has only three lines: `LANG=C.UTF-8`, `CARGO_NET_RETRY=20` and `RUSTUP_MAX_RETRIES=30`. Do not use this distribution as a normal WSL experiment bed; use another distribution for experiments.

## Disk space and caches

- On Windows, `target` is a compilation cache kept across CI runs, not a build artifact. The existing growth curve uses the **file length summed by directory entry**: hard-linked copies made by cargo count once for every name. The six points are 15,550,178,762 at `166d9b2`, 15,550,178,850 at `312a518`, 15,550,178,938 at `7814998`, 15,550,179,026 at `d705a2a`, 15,550,375,700 at `7018699`, and 21,002,773,588 bytes at `afb2509`+`56d3de1` (after each Windows leg). The first three increments were +88 each; the fifth point came from a commit that changed the Rust test construction and grew by a net 196,674; **the sixth point is a step jump of +5,452,397,888 — the AVIF batch’s new dependencies explain only about 194 MiB, and the bulk is the wholesale recompilation caused by the Rust 1.101 rollover in the same window (the rustc version is part of the fingerprint, and cargo never reclaims previous-generation artifacts in target)**. At the sixth point, deduplicating by inode gives 20,461,139,814 bytes, with 541,633,774 duplicate bytes, 20,247 directory entries, 20,239 unique inodes and 0 unreadable files; the fifth point deduplicated to 15,075,137,471 bytes (14.04 GiB) with 475,238,229 duplicate bytes. That deduplicated series only starts at the third point and cannot be projected backward.
- In WSL, the existing `target` curve uses **file bytes deduplicated by inode**: the six points are 10,874,257,253 at `166d9b2`, 10,874,257,341 at `312a518`, 10,874,257,429 at `7814998`, 10,874,257,517 at `d705a2a`, 10,874,298,981 at `7018699`, and 16,869,318,633 bytes at `afb2509`+`56d3de1`. The first three increments were +88 each; the fifth point grew by a net 41,464; the sixth point grew by a net 5,995,019,652 in the same generation step. At the sixth point, summing by directory entry instead gives 17,435,481,545 bytes, 566,162,912 more, with 14,263 directory entries, 14,256 unique inodes and 0 unreadable files; at the fifth point the directory-entry figure was 11,380,287,157 bytes with 505,988,176 duplicate bytes. Do not compare the Windows directory-entry series sideways with the deduplicated WSL series. Linux `du -sh` displays 10.13 GiB as `11G`; record bytes or GiB, not that one-digit `G` value.
- The conclusion from the six points is that ordinary pushes with unchanged toolchains and dependencies grow by only about +88 bytes per run; a feature batch that adds dependencies costs hundreds of MiB each time; **the curve’s slope is dominated by the Rust release cadence — every stable rollover is a one-time step of about 5 GiB, even when not a single line of code changes**. On 2026-12-25, drive C: had 313,355,235,328 bytes (291.8 GiB) free, and `C:\wsl\gha-runner\ext4.vhdx` occupied 23,591,911,424 bytes (21.97 GiB) on the host, so there is still no disk pressure; if a cleanup threshold is ever set, the trigger should watch the previous-generation artifacts after a toolchain rollover (the only part guaranteed never to be linked again), not ordinary pushes. On 2026-12-24 the maintainer decided based on this curve (see #38): keep the cache — no cleanup, no threshold — and keep measuring push batch by push batch; if sustained abnormal growth shows up, the discussion returns to #38. Do not clean merely because one measurement looks large; cleaning turns the next CI run into a full rebuild.
- Any cleanup may happen only while the runner is idle and no `Runner.Worker` exists, and it must be written into an issue first. A busy `target\release\pikna.exe` has already made the Windows size-gate link step fail; cleanup itself can create the same kind of file lock.
- The Cargo registry and toolchain caches are not part of this `target` account: on Windows they are in `C:\rust\cargo` and `C:\rust\rustup`; in WSL they are in the runner user’s home directory. Count them separately when accounting for disk space.

## Fallback and drills

- `backup_only=true` has been verified to run only the GitHub-hosted Linux and Windows checks; the four self-hosted jobs (Windows, Linux arm64, Linux x86_64 and macOS) and fork-pr are skipped. It verifies formatting, i18n, clippy and the tests, but not the size gate, smoke tests or artifact upload.
- This manual drill shares one concurrency group with push CI on the same ref. Starting it while push CI is still running cancels the self-hosted jobs. Check whether Actions is idle before the drill, unless cancellation is exactly what you want.
- When every self-hosted runner is broken, the hosted backup can show whether the code still builds and passes tests, but it cannot provide the conclusions of the artifact jobs; write down exactly which jobs are missing in the issue.
- The release pipeline does not depend on these self-hosted runners; `release.yml` runs entirely on GitHub-hosted runners. Do not use this machine’s runner to produce a release package temporarily.

## The AMSI incident of December 2026

- At 17:46:54Z on 2026-12-23, Windows Defender security intelligence updated to `1.467.136.0`; after 17:47:29Z, newly started `powershell.exe` and `pwsh.exe` processes hung before executing any command.
- The main thread stack of a hung pwsh process stopped in the P/Invoke for `System.Management.Automation.AmsiUtils.WinCloseSession()`. This explains why the Windows CI leg hung in pwsh steps rather than failing a test assertion.
- Two Proxifier scheduled tasks kept starting PowerShell and amplified the orphan processes to more than 440. They were an amplifier, not a proven root cause.
- After the reboot on 2026-12-24, the security intelligence version was already `1.467.146.0`, and a minimal PowerShell command exited in about one second. Whether the recovery came from the reboot or the new signature version was not proven separately.
- If it happens again, save a minimal reproduction, process creation times and a dump stack before cleaning up or disabling any automation. The fuller machine-level evidence is in the maintainer’s private devcon machine archive; public records should contain only the conclusion and shareable evidence.

<!-- translated-from: e8ca158dc68e -->
