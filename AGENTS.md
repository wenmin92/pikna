# AGENTS.md

给在这个仓库里干活的 AI 助手，也给新来的人：先读这一页。

跨项目默认约定在 devcon 插件里；本文件只保留 pikna 的项目层约束、项目级实现细节与登记在案的偏离。两边冲突时，以本文件的显式规定为准。

## 索引

1. [这是什么](#这是什么)——项目定位与路径边界
2. [接下来做什么](#接下来做什么)——路线图、里程碑与 issue 队列
3. [硬约束](#硬约束)——体积、渲染、安全、依赖与诚实
4. [构建与测试](#构建与测试windowspowershell)——本地验证、生成文档、网站与界面检查
5. [语言、注释与 i18n](#语言注释与-i18n)——devcon 决策下的项目规则与偏离
6. [提交约定](#提交约定)——直提 main 的边界、提交格式与测试摆放
7. [记录与追踪](#记录与追踪)——issue 中心的工作记录
8. [本机知识](#本机知识)——EVO-X1Pro 的机器层档案入口
9. [CI 与发布](#ci-与发布)——runner 拓扑、安全闸门、zig/glibc 与 release 链
10. [偏离登记](#偏离登记相对-devcon)——相对 devcon 试行决策的显式差异

## 这是什么

Pikna 是一款小而快、不挡路的看图与格式转换软件，Rust 写的，Windows、Linux、macOS 三个系统一个体验。灵感来自 Windows 上的 Vieas，但是独立重写，与 Vieas 的作者无关。MPL-2.0，当前预发布版是 0.1.0-rc.2，仓库（`wenmin92/pikna`）已公开。

**项目叫 pikna，不叫 vieas。** `E:\GitHub\vieas` 是另一个仓库（看图软件的调研资料）：只读参考，不在那里改东西，也不在那里推进 Pikna 的开发。对话从 `C:\Users\wenmi\Documents\GitHub\pikna` 里开始；旧写法 `E:\GitHub\pikna` 在本机已不成立。

## 接下来做什么

先读 [`docs/roadmap.md`](docs/roadmap.md)：方向、里程碑、0.1.0 的发布门槛、待决事项。具体待办在 GitHub 的里程碑与 Issue 里，需要维护者拍板的带 `needs-decision` 标签。

受众已定：**面向全球用户公开发布**，所以英文界面与文档在 0.1.0 的范围内。

## 硬约束

- 体积是软目标，但 CI 有体积门：Windows 14.5 MiB、Linux 17 MiB、macOS 12 MiB（`tools/size-gate.ps1`），余量很薄，现状见 [`docs/size.md`](docs/size.md)。会让成品变大的改动要量一下，写进提交说明。
- 渲染是纯 CPU（winit + softbuffer，没有 GPU），界面全部自绘，没有界面框架。字形的栅格化：Windows 上交给系统的 GDI（字体自带的提示、ClearType，字宽与行高同原生程序，见 `ui/text/gdi.rs`），缺字体或缺字时回到 `ab_glyph`；Linux 与 macOS 一直是 `ab_glyph` + 系统字体（没有提示，比系统自己的程序软一些，Issue #54）。环境变量 `PIKNA_TEXT`（`gray`、`builtin`）可以换画法对照。窗口之外的系统界面（文件对话框、消息框、文件“属性”窗口）仍是系统自带的。
- 文件按不可信的数据对待：先核对尺寸再申请内存（`memory` 模块），解码器要接进模糊测试。
- 尽量不用 `unsafe`；不增加不必要的依赖（`default-features = false`）；许可证要在白名单里（`python tools/gen-notices.py`）。
- 最低支持 Rust 1.92：不用 let-chains。
- 没有人在真机上用过的，就如实写“没有验证过”。macOS 与 Linux 的图形界面至今如此。

## 构建与测试（Windows，PowerShell）

### 工具链与 shell

- **PowerShell 统一固定为最新版 PowerShell 7+（`pwsh`）**：仓库内所有 `.ps1` 脚本均声明 `#Requires -Version 7.0`，一律通过 `pwsh -NoProfile -File ...` / `pwsh -NoProfile -Command ...` 调用，禁止使用系统默认的 Windows PowerShell 5.1（`powershell.exe`）。
- 工具链是 GNU：`stable-x86_64-pc-windows-gnu`，另需 MinGW-w64（`C:\msys64\mingw64\bin` 在 `PATH` 里）与 nasm（x86_64 上 rav1e 的汇编要用；MSYS2 包 `mingw-w64-x86_64-nasm`，Linux x86_64 用发行版的 `nasm` 包，aarch64 走 gas 不需要）。
- PowerShell 里用 `;` 串联命令，不用 `&&`（或者用 `pwsh` 7+ 并留意旧宿主差异）；带引号的参数当心被拆开。

### 提交前的本地检查

提交之前把 CI 会跑的几项在本地过一遍。全量测试在维护者那台 Windows 上约六分钟（模糊测试占大头，不含首次编译），平时先跑相关的：

```text
cargo fmt --all -- --check
python tools/i18n/migrate.py selftest
python tools/i18n/migrate.py check
python tools/release.py --selftest
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings
cargo test --locked --workspace
cargo test --locked -p pikna --bins -- 名字里的字
```

### 生成文档、网站与双语文档

- 改了命令、按键、设置或命令行帮助：使用说明里四段由程序生成的内容（命令表、命令行帮助、设置表、默认程序的组合表，中英文两份各一套）要重新生成：`$env:PIKNA_UPDATE_DOCS = 1; cargo test -p pikna --bins -- docs_tests`，再看一眼 diff。
- 网站由 `docs/` 生成，英文版在 `docs/en/`；根目录的 `README.md`、`CONTRIBUTING.md` 是英文的，中文版是 `README.zh-CN.md`、`CONTRIBUTING.zh-CN.md`；界面上的字取自 `crates/pikna/i18n/en.tsv`，美式拼写。
- 改了文档：提交前运行 `python tools/site/build.py --selftest` 与 `python tools/site/build.py`（依赖用 `pip install --proxy 127.0.0.1:7890 -r tools/site/requirements.txt` 装）。它检查站内的链接、锚点与图片，有断的就失败；还核对中英文页成对（`docs/` 与 `docs/en/`，以及根目录的 `README.zh-CN.md` 与 `README.md`、`CONTRIBUTING.zh-CN.md` 与 `CONTRIBUTING.md`）：缺英文页（没登记在 `PENDING_EN` 里的）、标题/表格/代码块/图片/列表项的个数对不上，都失败。
- 英文页末尾的 `<!-- translated-from: … -->` 记着它照的是哪一版中文；中文改了而英文没跟上会提醒，对着改好之后 `python tools/site/build.py --stamp` 重新盖戳。
- 英文页里不许留汉字（链接指向中文页也算；有意留的行，在那一行里写 `<!-- i18n: keep -->`；还没译完的文件登记在 `tools/i18n/glossary.py` 的 `HAN_PENDING` 里），这一项由 `migrate.py check` 查。`PENDING_EN` 与 `HAN_PENDING` 现在都是空的，只许缩短，别往里加。
- 行里带 `<!-- github-only -->` 的（根目录文档开头的语言切换）只给 GitHub 上的读者看，网站生成时去掉。
- 网站已经上线（`https://wenmin92.github.io/pikna/`，2026-12-03）：Pages 的部署由仓库变量 `PAGES_DEPLOY`（现在是 `true`）控制，推送到 `main` 且动了 `docs/` 等文件就会重新部署；撤下网站是维护者的事，别替他关（Issue #45）。

### 界面与构建陷阱

- 改了界面：用最新代码实际启动一次、截图验证，别只凭读代码。试用时用独立的配置目录（环境变量 `PIKNA_CONFIG_DIR`），不要动 `%APPDATA%\pikna` 里的真实配置；用完把自己启动的进程关掉（维护者自己的 `target\release\pikna.exe` 可能正开着，别误杀）。
- 为了对照体积，用 `git worktree` 另检出一份来构建时，别让两份共用同一个 `CARGO_TARGET_DIR`：构建脚本的输出目录（里面有语言包）路径是一样的，后建的那份会沿用先建的语言包，改了 `en.tsv` 的那份就带着旧语言包出去（实测过：英文界面里冒出中文）。各用各的目录，或者构建前把 `crates/pikna/i18n/en.tsv` 的修改时间摸一下。

## 语言、注释与 i18n

### 注释与文档语言

- 新写的代码注释（doc comment 与行内注释）用**英文**，这是 devcon `decisions/0001` 的试行规则。提交说明、面向维护者的设计文档与本文件仍用中文。
- pikna 的存量中文注释**不改写、不机翻充数**；碰到的旧代码顺手翻成英文是允许而非义务。这个存量差异是登记在案的偏离，不是违规。
- Issue、合并请求、讨论区中英文都收，回复用对方用的语言。
- 对外的文档以英文为先：根目录的 `README.md`、`CONTRIBUTING.md` 是英文的，中文版是 `README.zh-CN.md`、`CONTRIBUTING.zh-CN.md`；`docs/` 里中文是原文、英文在 `docs/en/`。中文是原文，改了中文就把英文一起改，改完运行 `python tools/site/build.py --stamp`。英文用美式拼写，用词以 `tools/i18n/glossary.tsv` 为准（同一个概念只许一种说法；加词、改词都改这张表，`python tools/i18n/migrate.py check` 会按它查语言包与英文文档）。

### 用户可见文字的 tr() 体系

- devcon `decisions/0002` 的方向是用户可见文字英文为先；pikna 的 `tr()` + `en.tsv` 体系以**中文原文为键**，这是有意识的、长期的**项目级实现偏离**：2,530 条存量与整套静态/动态工具链已经建成，回溯迁移成本大于收益。别自己另起炉灶，来龙去脉在 Issue #7、#8、#9 与路线图。
- 给用户看的文字（界面、提示、命令行输出）有中英文两种：原文写中文，包上 `tr("…")`（带参数的用 `tr_fmt!`，随数量变的用 `trn!`，`const` / `static` 表里写 `n_("…")` 再在用处 `.tr()`），英文写进 `crates/pikna/i18n/en.tsv`（一行：原文 TAB 译文）；有意不翻译的，在同一行行尾写 `// i18n: keep`。
- CI 的 `migrate.py check` 查整个 `crates`：没包上 `tr()` 的中文提示语、没有英文译文的条目、语言包里没人用的条目（改了原文的字，旧条目要删），都会失败。英文界面不留汉字另有动态测试与截图扫残余；术语表强制一个概念一种说法。
- `pikna-com` 是例外：它没有语言包，自带中英文两套说法。
- 语言解析顺序是设置里的固定语言 > `PIKNA_LANG` 环境变量 > 跟随系统（见 `crates/pikna/src/i18n.rs`），与 devcon 的“设置项 > 环境变量 > 跟随系统”一致；设置为“自动”或未固定时，有效的 `PIKNA_LANG` 才压过系统。`pikna-com` 启动器不读配置，自己的几句提示仍是 `PIKNA_LANG` > 系统，这是启动器无设置上下文的项目边界；它转交给 `pikna.exe` 的命令行输出与窗口界面按主程序顺序。

## 提交约定

- 交互式维护会话直接提交到 `main`（目前没有分支与合并请求的流程）；云端 automation worker 例外，必须按 `.devin/automation/session-prompt.txt` 创建任务分支与 PR，不直提 main、不合自己的 PR。
- 提交格式遵循 devcon 通用约定：`类型(模块): 中文说明`，比如 `feat(gallery): ……`、`docs(readme): ……`；一个提交只做一件事，正文写“为什么这样改”和“验证到了哪一步”。有对应的 Issue 就在正文里写 `Refs #N` 或 `Closes #N`。
- 测试放在模块旁边的 `tests.rs` 里；样本放进 `crates/pikna/tests/fixtures/`，并带许可说明。
- 不要自己新建总结、说明、修复之类的文档；要写文档先问。

## 记录与追踪

凡在对话里讨论、调查、决定、解决的问题与特性，都要在 GitHub Issue 里留下记录，别只留在对话里——对话会丢，issue 不会。通用方法见 devcon 的 `/devcon:issue-tracking`，本仓细则见 `.devin/skills/issue-tracking/`；要点：

- **开工之前先有 issue**（没有就建）；调查的过程、证据、测量数据与结论写成评论，阶段性进展也记进去（#42 那样的执行日志）。
- **提交与 issue 互相勾连**：提交说明里写 `Refs #N` 或 `Closes #N`；先提交后补建 issue 的，在 issue 里写明解决它的提交号。
- **排查完没改代码的也要记**：“不是 bug”“按设计如此”“暂不修”，结论与证据同样进 issue——不记录的排查等于没做。
- **补登**：做完了才发现没建 issue 的，补建一个写全来龙去脉（现象、测量、根因、决策、实施、验证），关联提交后关闭。范例：#55。
- 需要维护者拍板的挂 `needs-decision` 标签；纯琐事（typo、格式化）可以不建。
- 对无人值守自动化来说，issue 队列与标签本身就是接力棒；过程证据写在 issue 评论里，不再另建巨型状态文件。

## 本机知识

开发这台电脑（EVO-X1Pro）本身的下载、网络、SmartScreen、Windows 窗口自动化、WSL/WSLg 半真机验证与子进程测试床门道，已迁到 devcon 机器层：`machines/evo-x1pro-windows.md`（索引技能 `/devcon:machine-environments`；devcon 目前是维护者的私有仓库）。做本机真机验证、下载链验证、窗口输入投递、WSL 测试床或“只在这台机器上发生”的排查时先读它；那些事实只适用于 EVO-X1Pro，不代表 CI runner、云 session 或其他机器。

归属边界：本机 WSL 里名为 `gha-runner` 的发行版就是本仓库 Linux x86_64 的自托管 runner（GitHub runner 名 `EVO-X1PRO-WSL`，2026-12-24 已核实 `/actions-runner/runsvc.sh` 在跑）；它是生产 CI 环境，别进里面做实验、别停它的进程。它只是 EVO-X1Pro 的机器事实，细节在 devcon 机器层。本仓库认可的 runner 拓扑以下节为准。

## CI 与发布

### Runner 拓扑与安全闸门

- CI 的四个成品任务跑在自托管的 runner 上：Windows（GNU 工具链）、Linux arm64、Linux x86_64（在 Windows 那台电脑的 WSL 里）、macOS（Apple 芯片）。Windows 与 WSL 是**同一台电脑**，出口带宽总共约 1 MB/s：别设计需要大量下载的流程，也别让这两个任务同时跑。
- `ci.yml` 另有两条 GitHub 托管 runner 上的后备检查：`hosted-linux` 与 `hosted-windows`（Issue #38）。它们在推送、同仓库合并请求与手动运行时检查格式、i18n、clippy 与测试，不跑体积门与冒烟、不上传产物，所以不能替代自托管的成品门。手动运行 `ci.yml` 时把 `backup_only` 选成 `true`，可以只演练这两条后备检查，不占自托管 runner。
- 开发用的这台电脑就是 Windows 与 Linux x86_64 两条腿的自托管 runner（2026-12-23 迁来，2026-12-24 核实）：Windows 侧是 `C:\actions-runner` 与 Windows 服务 `actions.runner.wenmin92-pikna.EVO-X1PRO`；Linux x86_64 侧是 WSL 发行版 `gha-runner` 里的 `/actions-runner`（agent `EVO-X1PRO-WSL`）。因此 CI 的文件锁、进程残留、PowerShell/AMSI 这类问题可以在本机直接取证；反过来说，别把这两个目录/发行版当普通实验场，别结束 `Runner*` 进程或清 `_work`。
- runner 掉线、卡 shell、重装与磁盘/缓存处理先看 [`docs/runner-recovery.md`](docs/runner-recovery.md)（英文 [`docs/en/runner-recovery.md`](docs/en/runner-recovery.md)）：原则是先检查、不先重装；令牌与凭据不进文档。
- 仓库是公开的，而 CI 的成品任务跑在自托管的 runner 上，所以分叉来的合并请求的工作流**必须先由维护者批准**才会跑：仓库设置 Settings → Actions → General → Fork pull request workflows 里选 “Require approval for all external contributors”，别关。`ci.yml` 里已经让分叉来的合并请求不上自托管 runner，并另配了一个跑在 GitHub 托管 runner 上的轻量任务（`fork-pr`，还没在真实的分叉合并请求上跑过），但这些条件不是安全边界（合并请求跑的是它自己那份 ci.yml），真正的闸门是那条批准设置。批准别人的工作流之前，先看 `.github/workflows/`、`build.rs` 与依赖有没有被改。清单与验收在 Issue #18。

### 盯 CI 的运维方法

- 推送之后盯 CI 的做法（都在 PowerShell 里试过）：同一分支上一次推送的运行还没跑完就再推，会把它取消（`ci.yml` 里的 `concurrency`），所以先等它跑完。只重跑失败的任务要等整个运行结束，嫌慢就先 `POST repos/wenmin92/pikna/actions/runs/<运行号>/cancel`，再 `POST …/rerun-failed-jobs`（被取消的也算失败的，依赖它们的任务会一起重跑）。
- `backup_only=true` 的手动演练虽然只占 GitHub 托管 runner，仍与同一 ref 的推送运行共用一个 concurrency 组：在推送 CI 进行中发起会把自托管腿取消。演练前先看 Actions 是否空闲；若自托管腿已经卡死，取消也许正是想要的，但要知道会发生（2026-12-24 实测）。
- 读日志：整个运行结束后可用 `gh run view --job <作业号> --log`；单个 job 已结束但整个运行还在进行时它也会拒绝，改用 `gh api --allow-escape-sequences repos/wenmin92/pikna/actions/jobs/<作业号>/logs` 重定向落盘（Git Bash 里端点不要前导斜杠，必要时加 `MSYS_NO_PATHCONV=1`）。job 本身还在跑时日志 blob 尚未生成，这个接口会 404 `BlobNotFound`，此时先用 jobs API 看 step 状态，别当成仓库或权限错误。`--json` 的逗号列表要加引号。出口走本地代理时 `gh` 的 `EOF` 与日志存储连接怪癖已记入 devcon 机器层。

### Linux 成品的 zig/glibc 链

- 两个 Linux 的 CI 成品用 zig 编，把成品要求的 glibc 符号版本钉在 2.28（Issue #14：环境变量 `PIKNA_GLIBC_FLOOR`，`tools/ci-install-zig.sh` 装 zig 与 cargo-zigbuild，`tools/glibc-gate.sh` 检查；2026-12-07 两个 Linux 都在 CI 上通过）。两个 Linux runner 的系统很新（Ubuntu 26.04），不用 zig、直接 `cargo build` 出来的成品要求 glibc 2.43，在 Ubuntu 24.04 上起不来（已实测）：别绕过 zig 去出 Linux 成品，也别悄悄抬高下限。
- zig 与 cargo-zigbuild 装在 runner 账号的 `~/.local` 里，只下载一次（下载断了会续传：x86_64 的 WSL 第一次花了约 16 分钟，第一次尝试超时、续传补完，之后不再下载）；换 zig 版本要连校验和一起改。
- 验证到的：x86_64 的 CI 成品在 Debian 10 与 Rocky Linux 8（glibc 都是 2.28）、Debian 12、Ubuntu 20.04 的最小根文件系统里（`chroot`，开在 Xvfb 上的窗口也试了）跑通了 `tools/smoke-linux.sh`（2026-12-07）。没有验证过：真的那么老的机器（`chroot` 用的是 WSL 的内核）、ARM64 的成品在 2.28 上、真实的桌面。

### 发布链

- **发布走 `.github/workflows/release.yml`**（Issue #13；步骤在 `CONTRIBUTING.md`）：推送 `v*` 标签触发，**全部跑在 GitHub 托管的 runner 上**，不用上面那几台自托管的：自己的电脑不出发布包，以后申请 SignPath 的免费签名也要求这样。
- plan 任务先核对：标签与 `Cargo.toml` 的版本一致、标签在 `main` 上、这个提交的 `ci.yml` 已经成功、`CHANGELOG.md` 有这一版的一节；四个平台的包都出来了 publish 才发（`SHA256SUMS`、取自更新日志的说明、预发布版 `-rc.N` 发成预发布）。在 Actions 页点 “Run workflow” 是演练，什么也不发布。
- `v0.1.0-rc.1` 已在 2026-12-09 真跑通过（[运行 48266696833](https://github.com/wenmin92/pikna/actions/runs/48266696833)）：plan 在标签上的核对与 publish 都成功，Release 建成预发布，四个平台包与 `SHA256SUMS` 都在；Windows zip 下载后核对过校验和、文件清单、`README.txt`、`pikna.com --version` 与 `pikna.exe --version`。**没有验证过**：浏览器下载后 SmartScreen 究竟怎么提示、真实 Mac 的 Gatekeeper、同一标签重发。改了 `release.yml` 之后先演练一遍；别绕开它在自托管的 runner 上出发布包。
- 产物只留 1 天；下载要登录 GitHub。

## 偏离登记（相对 devcon）

| 决策 | pikna 的状态 | 收敛方向 |
|---|---|---|
| `decisions/0001` 新写代码注释英文 | 存量中文注释不改写、不机翻；新写的代码起用英文注释 | 渐进收敛；碰到旧代码时允许顺手翻译，但不批量机翻 |
| `decisions/0002` 用户可见文字英文为先 | `tr()` 以中文原文为键 + `en.tsv` 语言包，是长期项目级实现偏离 | 保留现有体系；若未来加第三种界面语言，届时重评是否上抽象键 |
| `decisions/0002` 语言解析顺序：设置项 > 环境变量 > 系统 | 已对齐：固定设置 > `PIKNA_LANG` > 系统；`pikna-com` 因不读配置保持 `PIKNA_LANG` > 系统（无设置上下文的边界） | 主程序无偏离；若未来启动器能低成本读取同一份设置，再评估一致化 |
