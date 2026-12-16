# AGENTS.md

给在这个仓库里干活的 AI 助手，也给新来的人：先读这一页。

## 这是什么

Pikna 是一款小而快、不挡路的看图与格式转换软件，Rust 写的，Windows、Linux、macOS 三个系统一个体验。灵感来自 Windows 上的 Vieas，但是独立重写，与 Vieas 的作者无关。MPL-2.0，当前预发布版是 0.1.0-rc.1，仓库（`wenmin92/pikna`）已公开。

**项目叫 pikna，不叫 vieas。** `E:\GitHub\vieas` 是另一个仓库（看图软件的调研资料）：只读参考，不在那里改东西，也不在那里推进 Pikna 的开发。对话从 `E:\GitHub\pikna` 里开始。

## 接下来做什么

先读 [`docs/roadmap.md`](docs/roadmap.md)：方向、里程碑、0.1.0 的发布门槛、待决事项。具体待办在 GitHub 的里程碑与 Issue 里，需要维护者拍板的带 `needs-decision` 标签。

受众已定：**面向全球用户公开发布**，所以英文界面与文档在 0.1.0 的范围内。

## 硬约束

- 体积是软目标，但 CI 有体积门：Windows 12 MiB、Linux 14 MiB、macOS 9 MiB（`tools/size-gate.ps1`），余量很薄，现状见 [`docs/size.md`](docs/size.md)。会让成品变大的改动要量一下，写进提交说明。
- 渲染是纯 CPU（winit + softbuffer，没有 GPU），界面全部自绘，没有界面框架。字形的栅格化：Windows 上交给系统的 GDI（字体自带的提示、ClearType，字宽与行高同原生程序，见 `ui/text/gdi.rs`），缺字体或缺字时回到 `ab_glyph`；Linux 与 macOS 一直是 `ab_glyph` + 系统字体（没有提示，比系统自己的程序软一些，Issue #54）。环境变量 `PIKNA_TEXT`（`gray`、`builtin`）可以换画法对照。窗口之外的系统界面（文件对话框、消息框、文件“属性”窗口）仍是系统自带的。
- 文件按不可信的数据对待：先核对尺寸再申请内存（`memory` 模块），解码器要接进模糊测试。
- 尽量不用 `unsafe`；不增加不必要的依赖（`default-features = false`）；许可证要在白名单里（`python tools/gen-notices.py`）。
- 最低支持 Rust 1.92：不用 let-chains。
- 没有人在真机上用过的，就如实写“没有验证过”。macOS 与 Linux 的图形界面至今如此。

## 构建与测试（Windows，PowerShell）

- 工具链是 GNU：`stable-x86_64-pc-windows-gnu`，另需 MinGW-w64（`C:\msys64\mingw64\bin` 在 `PATH` 里）。
- PowerShell 里用 `;` 串联命令，不用 `&&`；带引号的参数当心被拆开。
- 提交之前把 CI 会跑的几项在本地过一遍。全量测试在维护者那台 Windows 上约六分钟（模糊测试占大头，不含首次编译），平时先跑相关的：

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

- 改了命令、按键、设置或命令行帮助：使用说明里四段由程序生成的内容（命令表、命令行帮助、设置表、默认程序的组合表，中英文两份各一套）要重新生成：`$env:PIKNA_UPDATE_DOCS = 1; cargo test -p pikna --bins -- docs_tests`，再看一眼 diff。
- 改了文档：网站由 `docs/` 生成（英文版在 `docs/en/`；根目录的 `README.md`、`CONTRIBUTING.md` 是英文的，中文版是 `README.zh-CN.md`、`CONTRIBUTING.zh-CN.md`；界面上的字取自 `crates/pikna/i18n/en.tsv`，美式拼写）。提交前运行 `python tools/site/build.py --selftest` 与 `python tools/site/build.py`（依赖用 `pip install --proxy 127.0.0.1:7890 -r tools/site/requirements.txt` 装），它检查站内的链接、锚点与图片，有断的就失败；还核对中英文页成对（`docs/` 与 `docs/en/`，以及根目录的 `README.zh-CN.md` 与 `README.md`、`CONTRIBUTING.zh-CN.md` 与 `CONTRIBUTING.md`）：缺英文页（没登记在 `PENDING_EN` 里的）、标题/表格/代码块/图片/列表项的个数对不上，都失败；英文页末尾的 `<!-- translated-from: … -->` 记着它照的是哪一版中文，中文改了而英文没跟上会提醒，对着改好之后 `python tools/site/build.py --stamp` 重新盖戳。英文页里不许留汉字（链接指向中文页也算；有意留的行，在那一行里写 `<!-- i18n: keep -->`；还没译完的文件登记在 `tools/i18n/glossary.py` 的 `HAN_PENDING` 里），这一项由 `migrate.py check` 查。`PENDING_EN` 与 `HAN_PENDING` 现在都是空的，只许缩短，别往里加。行里带 `<!-- github-only -->` 的（根目录文档开头的语言切换）只给 GitHub 上的读者看，网站生成时去掉。网站已经上线（`https://wenmin92.github.io/pikna/`，2026-12-03）：Pages 的部署由仓库变量 `PAGES_DEPLOY`（现在是 `true`）控制，推送到 `main` 且动了 `docs/` 等文件就会重新部署；撤下网站是维护者的事，别替他关（Issue #45）。
- 改了界面：用最新代码实际启动一次、截图验证，别只凭读代码。试用时用独立的配置目录（环境变量 `PIKNA_CONFIG_DIR`），不要动 `%APPDATA%\pikna` 里的真实配置；用完把自己启动的进程关掉（维护者自己的 `target\release\pikna.exe` 可能正开着，别误杀）。
- 为了对照体积，用 `git worktree` 另检出一份来构建时，别让两份共用同一个 `CARGO_TARGET_DIR`：构建脚本的输出目录（里面有语言包）路径是一样的，后建的那份会沿用先建的语言包，改了 `en.tsv` 的那份就带着旧语言包出去（实测过：英文界面里冒出中文）。各用各的目录，或者构建前把 `crates/pikna/i18n/en.tsv` 的修改时间摸一下。

## 提交约定

- 直接提交到 `main`（目前没有分支与合并请求的流程）。提交信息：`类型(模块): 中文说明`，比如 `feat(gallery): ……`、`docs(readme): ……`；一个提交只做一件事，正文写“为什么这样改”和“验证到了哪一步”。有对应的 Issue 就在正文里写 `Refs #N` 或 `Closes #N`。
- 注释是中文。给用户看的文字（界面、提示、命令行输出）有中英文两种（Issue #8、#9）：原文写中文，包上 `tr("…")`（带参数的用 `tr_fmt!`，随数量变的用 `trn!`，`const` / `static` 表里写 `n_("…")` 再在用处 `.tr()`），英文写进 `crates/pikna/i18n/en.tsv`（一行：原文 TAB 译文）；有意不翻译的，在同一行行尾写 `// i18n: keep`。CI 的 `migrate.py check` 查整个 `crates`：没包上 `tr()` 的中文提示语、没有英文译文的条目、语言包里没人用的条目（改了原文的字，旧条目要删），都会失败。`pikna-com` 是例外：它没有语言包，自带中英文两套说法。来龙去脉在 Issue #7、#8、#9 与路线图，别自己另起炉灶。
- 语言约定（2026-12-04 定，进度见 Issue #42）：代码注释、提交说明、`AGENTS.md` 用中文；Issue、合并请求、讨论区中英文都收，回复用对方用的语言；对外的文档以英文为先——根目录的 `README.md`、`CONTRIBUTING.md` 是英文的，中文版是 `README.zh-CN.md`、`CONTRIBUTING.zh-CN.md`；`docs/` 里中文是原文、英文在 `docs/en/`。中文是原文，改了中文就把英文一起改，改完运行 `python tools/site/build.py --stamp`。英文用美式拼写，用词以 `tools/i18n/glossary.tsv` 为准（同一个概念只许一种说法；加词、改词都改这张表，`python tools/i18n/migrate.py check` 会按它查语言包与英文文档）。
- 测试放在模块旁边的 `tests.rs` 里；样本放进 `crates/pikna/tests/fixtures/`，并带许可说明。
- 不要自己新建总结、说明、修复之类的文档；要写文档先问。

## 记录与追踪

凡在对话里讨论、调查、决定、解决的问题与特性，都要在 GitHub Issue 里留下记录，别只留在对话里——对话会丢，issue 不会：

- **开工之前先有 issue**（没有就建）；调查的过程、证据、测量数据与结论写成评论，阶段性进展也记进去（#42 那样的执行日志）。具体写法见 `.devin/skills/issue-tracking/`。
- **提交与 issue 互相勾连**：提交说明里写 `Refs #N` 或 `Closes #N`；先提交后补建 issue 的，在 issue 里写明解决它的提交号。
- **排查完没改代码的也要记**："不是 bug""按设计如此""暂不修"，结论与证据同样进 issue——不记录的排查等于没做。
- **补登**：做完了才发现没建 issue 的，补建一个写全来龙去脉（现象、测量、根因、决策、实施、验证），关联提交后关闭。范例：#55。
- 需要维护者拍板的挂 `needs-decision` 标签；纯琐事（typo、格式化）可以不建。
- 机器与环境的持久知识（路径、配置、怪癖）记在下文"机器与 CI"一节里，那不是 issue 的材料。

## 机器与 CI

- CI 全部跑在自托管的 runner 上：Windows（GNU 工具链）、Linux arm64、Linux x86_64（在 Windows 那台电脑的 WSL 里）、macOS（Apple 芯片）。Windows 与 WSL 是**同一台电脑**，出口带宽总共约 1 MB/s：别设计需要大量下载的流程，也别让这两个任务同时跑。
- 开发用的这台电脑和 runner 不是同一台：Windows 的 runner 在另一台电脑（与它的 WSL）上，`C:\actions-runner` 在那边，本机没有这个目录。本机看不到 runner 的进程与文件，CI 出了问题只能读日志，或请维护者去那台机器上看。别凭印象假定“这台就是 runner”，先看一眼有没有 `C:\actions-runner`。
- 开发这台电脑本身的怪癖（2026-12-16 #23 真机验证实测）：**装了 IDM 类下载管理器，会接管浏览器的下载**，落盘在 `C:\Users\wenmi\Downloads\Compressed\` 等按类型分的目录（对话框里显示的路径可能是不存在的过期配置，落盘时自动回默认）；IDM 下载的文件不写 `Zone.Identifier`——做下载链验证时，要么接受无 MOTW 的 IDM 路径，要么用 `msedge.exe --user-data-dir=<临时目录> --proxy-server=127.0.0.1:7890 --no-first-run` 起独立配置的 Edge 绕开它。直连 GitHub 时好时坏：首页偶尔 200、发布资产 CDN 常常超时，`127.0.0.1:7890` 的代理也会间歇性挂掉——浏览器报 ERR_TIMED_OUT 未必是纯网络问题，IDM 截胡导航也会这样。系统是 Windows 11 Insider build 26300：SmartScreen 的应用与文件检查实测不在工作状态（无注册表键、无事件日志、带 MOTW 的未签名 exe 直接运行），别拿这台机器的 SmartScreen 表现代表普遍情况。这台机器的 Python 里 `ctypes.WINFUNCTYPE` 包 `EnumWindows` 回调会报类型错（`expected WinFunctionType instance instead of WinFunctionType`），枚举窗口改用 `tools/shots/winctl.py` 的 `windows_of(pid)`。
- 真机界面自动化的两条门道（2026-12-16 #23 批次 I 实测）：**UWP 应用（系统设置等）的窗口挂在 `ApplicationFrameHost.exe` 进程下**，不在应用自己的进程（`SystemSettings.exe`）里——在应用进程里枚举不到窗口时先看 ApplicationFrameHost，别急着杀"没反应"的缓存实例（它多半好好的）。本机已装 `comtypes`（pip）：壁纸幻灯片这类系统状态要备份/还原时走 `IDesktopWallpaper` COM（`GetSlideshow`/`SetSlideshow`），把幻灯片数组的引用攥在同一个进程里测完就还原，比注册表层面的恢复可靠（注册表恢复幻灯片是不可靠的脏路）。
- 本机有 WSL2，可做 Linux 半真机验证（2026-12-16 #22 第一批实测）：发行版 **Ubuntu-26.04**（另有 `docker-desktop` 与一个在跑的 `gha-runner`——别碰后者，它与"runner 在另一台机器"的说法并存，到底什么角色没核实过）。Ubuntu-26.04 里已装 rustup（cargo 在 `~/.cargo/bin`，非登录 shell 没 PATH）、gcc、libheif；**没装** tesseract、CJK 字体、wl-copy、`libxkbcommon-x11-0`——恰好是缺库提示类测试的天然床。门道：WSL 里 crates.io 直连 403，cargo 要配 rsproxy 稀疏镜像（`sparse+https://rsproxy.cn/index/`）；没有 sudo 密码时缺库用 `apt-get download` + `dpkg -x` 解进家目录再 `LD_LIBRARY_PATH`（dlopen 找无后缀 `.so`，运行包只有 `.so.0`，自己 `ln -s`）；发行版的 `/tmp` 会被清理，文件放家目录；`wsl.exe bash -c` 里启 GUI 要 `setsid -f` 才活得下来；`pkill -f` 会误杀路径里带关键词的脚本自己，用 `pkill -x`。WSLg 窗口在 Windows 侧按标题枚举（带发行版后缀），**锁屏后 PrintWindow 截图与 PostMessage 投递键盘仍然有效**（锁屏只挡屏幕直采与 SendInput）；右键投递没触发菜单，键盘（Shift+F10 等）通。验证脚手架在 `%TEMP%\pikna-verify22\`。窗口匹配的门道（2026-12-16 踩过）：**必须精确匹配标题后缀 `- pikna (Ubuntu-26.04)`**——宽匹配含 "pikna" 会吃到 Devin/IDE 自己的窗口（标题里带项目名），键就全发到错误的窗口去了；错误态窗口是**前缀**格式（`pikna - Cannot open …`），与正常态后缀格式不同，两种都要兼容。投递键盘对字母、方向键、功能键都有效，偶尔不生效先查是不是模态面板初始化吞了键（虚惊过一次，别急着报 bug）。**原生 Windows 窗口的不一样**（2026-12-16 菜单字母跳转踩过）：PostMessage 直投窗口队列绕过 TranslateMessage，字母键不产生 WM_CHAR——方向键、功能键照投，字母要用 `winctl.post_char`；WSLg 窗口没这个问题（RDP 层做了转换）。WSLg 的 weston 不支持 virtual-keyboard 协议，`wtype` 不可用。投递输入经 WSLg 的 RDP 链**不可靠**（2026-12-17 凌晨踩过）：F1、方向键投了没反应（RDP 链按焦点状态转发，锁屏下键根本到不了 Linux 侧），而 VK_APPS（菜单键）投过去竟把 **debug 版** pikna 干掉了——winit 0.30 的 Wayland 键盘路径给键码加 8 时溢出 panic（`seat/keyboard/mod.rs` 的 `key + 8`）：RDP 链给合成键造了畸形大键码，debug 版开溢出检查才崩，release 版回绕成垃圾键无害——自动化假象，非产品缺陷。教训：锁屏 unattended 下 WSLg 的键盘端到端基本走不通，菜单驱动要么别锁屏用 SendInput，要么在 config.toml 里把 menu 绑到无修饰的功能键（`"F9" = "menu"`）再投。**启动 pikna 子进程一定要 `stdout/stderr=DEVNULL`**：不然它退出后仍占着管道，外层捕获永远等不到 EOF，表现为脚本'卡住'（其实早跑完了）。pikna 的窗口初始尺寸跟着首张图走（16×8 的图开出 160×120 的窗），验证菜单类用例要准备大图（800×600 以上），state.toml 里的几何也会带过来。文件对话框的集成测试可以用假 zenity 桩（shell 脚本仿命令行契约放进 PATH，记录 argv、按需输出路径或退 1）——能验 pikna 一侧的参数构造、stdout 解析与取消路径。别再重复验证：Ubuntu 20.04/22.04 的 chroot 冒烟 2026-12-07 已做过。
- 推送之后盯 CI 的做法（都在 PowerShell 里试过）：同一分支上一次推送的运行还没跑完就再推，会把它取消（`ci.yml` 里的 `concurrency`），所以先等它跑完。只重跑失败的任务要等整个运行结束，嫌慢就先 `POST repos/wenmin92/pikna/actions/runs/<运行号>/cancel`，再 `POST …/rerun-failed-jobs`（被取消的也算失败的，依赖它们的任务会一起重跑）。出口走本地代理，`gh` 偶尔报 `EOF` 或连不上日志存储：重试，或者把 `gh run view` 换成 `gh api`；读日志用 `gh run view --job <作业号> --log`；`--json` 的逗号列表要加引号。
- 仓库是公开的，而 CI 跑在自托管的 runner 上，所以分叉来的合并请求的工作流**必须先由维护者批准**才会跑：仓库设置 Settings → Actions → General → Fork pull request workflows 里选 “Require approval for all external contributors”，别关。`ci.yml` 里已经让分叉来的合并请求不上自托管 runner，并另配了一个跑在 GitHub 托管 runner 上的轻量任务（`fork-pr`，还没在真实的分叉合并请求上跑过），但这些条件不是安全边界（合并请求跑的是它自己那份 ci.yml），真正的闸门是那条批准设置。批准别人的工作流之前，先看 `.github/workflows/`、`build.rs` 与依赖有没有被改。清单与验收在 Issue #18。
- 两个 Linux 的 CI 成品用 zig 编，把成品要求的 glibc 符号版本钉在 2.28（Issue #14：环境变量 `PIKNA_GLIBC_FLOOR`，`tools/ci-install-zig.sh` 装 zig 与 cargo-zigbuild，`tools/glibc-gate.sh` 检查；2026-12-07 两个 Linux 都在 CI 上通过）。两个 Linux runner 的系统很新（Ubuntu 26.04），不用 zig、直接 `cargo build` 出来的成品要求 glibc 2.43，在 Ubuntu 24.04 上起不来（已实测）：别绕过 zig 去出 Linux 成品，也别悄悄抬高下限。zig 与 cargo-zigbuild 装在 runner 账号的 `~/.local` 里，只下载一次（下载断了会续传：x86_64 的 WSL 第一次花了约 16 分钟，第一次尝试超时、续传补完，之后不再下载）；换 zig 版本要连校验和一起改。验证到的：x86_64 的 CI 成品在 Debian 10 与 Rocky Linux 8（glibc 都是 2.28）、Debian 12、Ubuntu 20.04 的最小根文件系统里（`chroot`，开在 Xvfb 上的窗口也试了）跑通了 `tools/smoke-linux.sh`（2026-12-07）。没有验证过：真的那么老的机器（`chroot` 用的是 WSL 的内核）、ARM64 的成品在 2.28 上、真实的桌面。
- **发布走 `.github/workflows/release.yml`**（Issue #13；步骤在 `CONTRIBUTING.md`）：推送 `v*` 标签触发，**全部跑在 GitHub 托管的 runner 上**，不用上面那几台自托管的：自己的电脑不出发布包，以后申请 SignPath 的免费签名也要求这样。plan 任务先核对：标签与 `Cargo.toml` 的版本一致、标签在 `main` 上、这个提交的 `ci.yml` 已经成功、`CHANGELOG.md` 有这一版的一节；四个平台的包都出来了 publish 才发（`SHA256SUMS`、取自更新日志的说明、预发布版 `-rc.N` 发成预发布）。在 Actions 页点 “Run workflow” 是演练，什么也不发布。`v0.1.0-rc.1` 已在 2026-12-09 真跑通过（[运行 48266696833](https://github.com/wenmin92/pikna/actions/runs/48266696833)）：plan 在标签上的核对与 publish 都成功，Release 建成预发布，四个平台包与 `SHA256SUMS` 都在；Windows zip 下载后核对过校验和、文件清单、`README.txt`、`pikna.com --version` 与 `pikna.exe --version`。**没有验证过**：浏览器下载后 SmartScreen 究竟怎么提示、真实 Mac 的 Gatekeeper、同一标签重发。改了 `release.yml` 之后先演练一遍；别绕开它在自托管的 runner 上出发布包。
- 产物只留 1 天；下载要登录 GitHub。
