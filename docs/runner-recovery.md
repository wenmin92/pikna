# 自托管 runner 恢复

这一页给仓库维护者看：CI 的自托管 runner 离线、卡住，或者机器重装之后，怎么先诊断、再恢复。它不是用户文档；普通使用 Pikna 的人不需要这些操作。

- [什么时候用](#什么时候用)
- [拓扑与边界](#拓扑与边界)
- [先检查，不先重装](#先检查不先重装)
- [Windows runner](#windows-runner)
- [Linux x86_64 runner（WSL）](#linux-x86_64-runnerwsl)
- [磁盘与缓存](#磁盘与缓存)
- [降级与演练](#降级与演练)
- [2026-12 的 AMSI 事故](#2026-12-的-amsi-事故)

## 什么时候用

遇到这些情况才进这一页：

- 仓库 Settings → Actions → Runners 里，某个自托管 runner 是 offline。
- 自托管的 job 一直 queued，而 GitHub 托管的后备检查已经跑完。
- job 在 `pwsh` 或 `bash` 步骤里挂住，runner 机器上同一个 shell 也起不来。
- 机器重启、系统恢复或换机之后，需要重新登记 runner。

只想先确认格式、i18n、clippy 与测试，就在 Actions 里手动运行 `ci.yml`，把 `backup_only` 选成 `true`。它只占 GitHub 托管 runner，但不跑体积门、冒烟，也不上传成品，所以不是完整的替代品。

## 拓扑与边界

| Runner | 在哪里 | 服务或目录 | 对应任务 |
| --- | --- | --- | --- |
| `EVO-X1PRO` | EVO-X1Pro 的 Windows | `C:\actions-runner`；服务 `actions.runner.wenmin92-pikna.EVO-X1PRO` | Windows (GNU) |
| `EVO-X1PRO-WSL` | 同一台机器的 WSL 发行版 `gha-runner` | `/actions-runner`；systemd 服务 `actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service` | Linux (x86_64) |
| `OracleA1` | 名为 `OracleA1` 的 Linux ARM64 runner | 这一版手册没有核实 | Linux (arm64) |
| `zhuzideMacBook-Pro` | 维护者的 Mac | 这一版手册没有核实 | macOS |

边界先写清楚：

- Windows 与 WSL 这两个 runner 都在开发机上，是生产 CI 环境；不要把它们当实验场，不要为了“试试看”结束 `Runner*` 进程或清空 `_work`。
- 注册令牌与移除令牌只在 GitHub 页面或 API 里现取现用，不写进文档、issue、聊天记录或仓库；`.credentials` 与 `.credentials_rsaparams` 也不能复制进公开位置。
- 分叉来的合并请求永远不该上自托管 runner；仓库设置的维护者批准才是安全闸门，`ci.yml` 里的条件只是调度优化。
- `OracleA1` 与 `zhuzideMacBook-Pro` 的恢复步骤还没有真机证据；下一次重装或恢复时按 [GitHub 的官方文档](https://docs.github.com/en/actions/how-tos/manage-runners/self-hosted-runners/add-runners)做完，再把可复用部分补进这一页。

## 先检查，不先重装

1. 先看 GitHub 认为 runner 是什么状态（需要仓库管理权限）：

   ```powershell
   gh api repos/wenmin92/pikna/actions/runners --jq '.runners[] | [.name,.os,.status,.busy] | @tsv'
   ```

2. Windows runner 看服务与进程：

   ```powershell
   Get-Service actions.runner.wenmin92-pikna.EVO-X1PRO
   Get-Process Runner.Listener,Runner.Worker -ErrorAction SilentlyContinue
   ```

3. WSL runner 看 systemd 服务与进程：

   ```powershell
   wsl.exe -d gha-runner -- systemctl is-active actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service
   wsl.exe -d gha-runner -- sh -c 'ps -eo args | grep Runner | grep -v grep'
   ```

4. 再看诊断日志。Windows 在 `C:\actions-runner\_diag`，WSL 在 `/actions-runner/_diag`；先看最新的 `Runner_*.log` 与 `Worker_*.log`，不要把整份日志不检查就贴进公开 issue。
5. 如果 Windows 上连最小的 `pwsh -NoProfile -NonInteractive -Command "Get-Date"` 都不退出，问题在 runner 之外；先按下面的 AMSI 事故索引取证，不要急着重装 runner。

## Windows runner

### 服务停了

如果只是服务停了，用管理员 PowerShell 启动并复查状态：

```powershell
Start-Service actions.runner.wenmin92-pikna.EVO-X1PRO
Get-Service actions.runner.wenmin92-pikna.EVO-X1PRO
```

服务能起来、GitHub 上重新 online，就到这里为止；不要继续重装。

### 重新登记

只有机器重装、配置损坏或服务反复起不来时才重新登记：

1. 先保留要留的证据：`_diag` 里相关日志，以及 `.env`。不要备份 `.credentials` 与 `.credentials_rsaparams` 到公开或同步目录。
2. 在 GitHub 的 runner 设置页取一个新的移除令牌，然后在管理员 PowerShell 里解除登记：

   ```powershell
   cd C:\actions-runner
   .\config.cmd remove --token <REMOVAL_TOKEN>
   ```

3. 解除登记之后，先把旧目录改名或清掉，再按 GitHub 页面给出的当前版本下载并解包 Windows x64 runner 到 `C:\actions-runner`；不要在服务仍登记时直接删目录。2026-12 的教训：`2.339.0` 的 Windows 服务安装坏了，`2.339.1` 已修复；不要长期钉在旧版。
4. 用新的注册令牌重新登记。现状的名字、工作目录与服务账户是：

   ```powershell
   .\config.cmd --url https://github.com/wenmin92/pikna --token <REGISTRATION_TOKEN> --name EVO-X1PRO --work _work --unattended --runasservice --windowslogonaccount "NT AUTHORITY\NETWORK SERVICE"
   ```

5. 恢复 `.env` 再启动服务。2026-12-24 的 `.env` 至少包含这些机器本地事实：`CARGO_HOME=C:\rust\cargo`、`RUSTUP_HOME=C:\rust\rustup`、`PATH` 里有 PowerShell 7、Git、Python、Rust、dotnet 与 WSL，`http_proxy` 与 `https_proxy` 指向 `http://127.0.0.1:7890`，`no_proxy` 是 `localhost,127.0.0.1`。代理端口变了就改这里，不要改 CI 脚本去绕。

## Linux x86_64 runner（WSL）

### 服务停了

先重启服务并复查：

```powershell
wsl.exe -d gha-runner -u root -- systemctl restart actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service
wsl.exe -d gha-runner -u root -- systemctl is-active actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service
```

服务能起来、GitHub 上重新 online，就到这里为止。

### 重新登记

1. 先保留 `_diag`、`.env` 与 systemd drop-in：`/etc/systemd/system/actions.runner.wenmin92-pikna.EVO-X1PRO-WSL.service.d/override.conf` 让服务退出 15 秒后重启；同目录的 `proxy.conf` 通过 `/usr/local/sbin/gha-runner-proxy` 写入代理环境。它们不是 runner 安装包自带的。
2. 停止并卸载服务，再解除登记：

   ```bash
   cd /actions-runner
   sudo ./svc.sh stop
   sudo ./svc.sh uninstall
   ./config.sh remove --token <REMOVAL_TOKEN>
   ```

3. 解除登记之后，先把旧目录改名或清掉，再按 GitHub 页面给出的当前版本下载并解包 Linux x64 runner 到 `/actions-runner`。目录要属于 `runner` 用户；用 root 解包就补 `chown -R runner:runner /actions-runner`。然后重新登记：

   ```bash
   ./config.sh --url https://github.com/wenmin92/pikna --token <REGISTRATION_TOKEN> --name EVO-X1PRO-WSL --work _work --unattended
   sudo ./svc.sh install runner
   ```

4. 恢复 `.env` 与两个 systemd drop-in，再启动：

   ```bash
   sudo systemctl daemon-reload
   sudo ./svc.sh start
   ```

5. 2026-12-24 的 `.env` 只有三行：`LANG=C.UTF-8`、`CARGO_NET_RETRY=20`、`RUSTUP_MAX_RETRIES=30`。别把这个发行版当普通 WSL 实验床；要实验就用别的发行版。

## 磁盘与缓存

- Windows 的 `target` 是跨 CI 运行保留的编译缓存，不是成品。现有增长曲线用的是**按目录项累加的文件长度**：cargo 复制成品用的硬链接会按每个名字各计一次。六个点是 `166d9b2` 的 15,550,178,762、`312a518` 的 15,550,178,850、`7814998` 的 15,550,178,938、`d705a2a` 的 15,550,179,026、`7018699` 的 15,550,375,700、`afb2509`+`56d3de1` 的 21,002,773,588 字节（分别对应 Windows 腿结束后）。前三次增量都是 +88；第五点来自改 Rust 测试构造的提交，净增 196,674；**第六点是阶跃 +5,452,397,888——AVIF 批新增依赖只解释约 194 MiB，大头是同窗口 Rust 1.101 换代导致的全量重编（rustc 版本进指纹，cargo 不回收 target 里的旧代构件）**。第六点按 inode 去重后是 20,461,139,814 字节，重复计 541,633,774，20,247 个目录项、20,239 个唯一 inode，unreadable 0；第五点的去重数是 15,075,137,471（14.04 GiB），重复计 475,238,229。去重数从第三点才开始有，不能倒推前两点。
- WSL 的 `target` 现有曲线用的是**按 inode 去重后的文件字节数**：六个点是 `166d9b2` 的 10,874,257,253、`312a518` 的 10,874,257,341、`7814998` 的 10,874,257,429、`d705a2a` 的 10,874,257,517、`7018699` 的 10,874,298,981、`afb2509`+`56d3de1` 的 16,869,318,633 字节。前三次增量都是 +88；第五点净增 41,464；第六点随同一代际阶跃净增 5,995,019,652。第六点若按目录项累加是 17,435,481,545 字节，多 566,162,912；14,263 个目录项、14,256 个唯一 inode，unreadable 0；第五点的目录项数是 11,380,287,157，重复计 505,988,176。不要把 Windows 的目录项口径和 WSL 的去重口径横着比。Linux 的 `du -sh` 会把 10.13 GiB 显示成 `11G`，记录时写字节数或 GiB，不抄那个一位宽度的 `G`。
- 六点的结论：普通推送（不换工具链/依赖）每轮只有 +88 B 量级；加依赖的功能批每次数百 MiB；**曲线斜率由 Rust 发版节奏主导——每次 stable 换代是一次 5 GiB 量级的一次性阶跃，即使一行代码不改也会发生**。2026-12-25 量到 C 盘空闲 313,355,235,328 字节（291.8 GiB），`gha-runner` 的 `C:\wsl\gha-runner\ext4.vhdx` 在宿主机上占 23,591,911,424 字节（21.97 GiB），仍无磁盘压力；若哪天要定清理阈值，触发线该盯「换代后的旧代构件」（唯一确定不会再被链接的部分），而不是普通推送。2026-12-24 维护者已按这条曲线拍板（见 #38）：保留缓存，不清理、不设阈值，继续逐轮测量观察；若出现持续异常增长，再回到 #38 重开讨论。不要因为一次看着大就清，清掉会把下一次 CI 变成全量重编。
- 任何清理都只能在 runner 空闲、没有 `Runner.Worker` 时做，并且先写进 issue；Windows 的 `target\release\pikna.exe` 被占用曾让体积门链接步骤失败，清理本身也可能制造同一种文件锁。
- Cargo registry 与工具链缓存不在这条 `target` 账里：Windows 在 `C:\rust\cargo` 与 `C:\rust\rustup`，WSL 在 runner 用户的 home。要算磁盘账时分开算。

## 降级与演练

- `backup_only=true` 已验证只跑 GitHub 托管的 Linux 与 Windows 检查；Windows、Linux arm64、Linux x86_64、macOS 四个自托管任务与 fork-pr 都跳过。它验证格式、i18n、clippy 与测试，不验证体积门、冒烟与 artifact 上传。
- 这个手动演练与同一 ref 的推送 CI 共用一个 concurrency 组；在推送 CI 还在跑时发起，会把自托管任务取消。演练前先看 Actions 是否空闲，除非取消正是目的。
- 自托管 runner 全坏时，托管后备能给“代码还能不能编与测”的信号，但不能给成品门结论；issue 里要写清缺了哪几条。
- 发布链不依赖这些自托管 runner；`release.yml` 全部跑在 GitHub 托管 runner 上。不要用本机 runner 临时出发布包。

## 2026-12 的 AMSI 事故

- 2026-12-23 17:46:54Z，Windows Defender 安全情报更新到 `1.467.136.0`；17:47:29Z 之后，新启动的 `powershell.exe` 与 `pwsh.exe` 在执行任何命令前卡死。
- 卡死 pwsh 的主线程栈停在 `System.Management.Automation.AmsiUtils.WinCloseSession()` 的 P/Invoke；这解释了 Windows CI 腿为什么挂在 pwsh 步骤，而不是测试断言失败。
- Proxifier 的两个计划任务不断启动 PowerShell，把孤儿进程放大到 440 个以上；它是放大器，不是已证明的根因。
- 2026-12-24 重启后，安全情报已是 `1.467.146.0`，最小 PowerShell 命令约 1 秒退出。恢复究竟来自重启还是新签名，没有分开证明。
- 复发时先保存一条最小复现、进程创建时间与 dump 栈，再考虑清理或禁用任何自动化。更完整的本机取证在维护者私有的 devcon 机器档案里；公开记录只写结论与可分享的证据。
