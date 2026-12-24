<!-- 中英文两份成对：改了这一份，把 CONTRIBUTING.md 一起改（tools/site/build.py 核对结构） -->
[English](CONTRIBUTING.md) | 简体中文 <!-- github-only -->

# 参与贡献

谢谢你愿意帮 Pikna 变得更好。不一定要写代码：把用起来哪里别扭说出来、帮忙在自己的电脑上试一试、补一份文档里写错的地方，都是实实在在的贡献。

## 最需要的帮助

- **在自己的电脑上用**：macOS 上 CI 只编译、检查并跑测试，没有人实际用过它的窗口；Linux 桌面（X11 与 Wayland）的真实使用也不充分，Windows 11 没有在实机上验证过。哪里卡、哪里别扭，请告诉我们。
- **提供样本**：各种格式的真实文件（版权要清楚，能公开更好），是验证解码器的最好材料。
- **改进文档**：使用说明、安装步骤哪里看不懂、写错了，直接改就行。
- **修缺陷、补功能**：先看 [Issues](https://github.com/wenmin92/pikna/issues)，认领你感兴趣的。

## 动手之前

- 小改动（错别字、文档、明显的缺陷）直接提 Pull Request 就好。
- 较大的改动（新功能、新格式、改界面或键位）请先在 [Discussions](https://github.com/wenmin92/pikna/discussions) 或 Issue 里聊一聊，免得做完才发现方向不合。
- Pikna 想保持“小而专”：图库与相册管理、AI 修图、内置播放器不做（理由见[已知的限制](docs/limitations.md#不做的事)）。体积也是个约束，见下面的[体积](#体积)。

## 开发环境

只需要 Rust 1.92 或更新。

| 系统 | 说明 |
| --- | --- |
| Windows | CI 与体积门用 GNU 工具链：`rustup toolchain install stable-x86_64-pc-windows-gnu`，再装 MinGW-w64 的 `gcc` 与 `windres`（MSYS2 里的 `mingw-w64-x86_64-gcc`）。x86_64 上还要 `nasm`（MSYS2 里的 `mingw-w64-x86_64-nasm`）：AVIF 输出的 rav1e 汇编靠它编。MSVC 工具链没有验证过。 |
| Linux | 不需要安装开发包，窗口系统与键盘的库是运行时才加载的。x86_64 上编译要 `nasm`（AVIF 输出的 rav1e 汇编；aarch64 用 gcc 自带的 gas 汇编器）。要在本机跑起来，得装 `libxkbcommon`（X11 桌面再加 `libxkbcommon-x11`）和一款支持中文的字体。 |
| macOS | 只需要 Rust。 |

## 代码结构

```text
crates/pikna          主程序：窗口与交互、解码、编辑、保存、命令行、设置
crates/pikna-raster   像素热循环：缩放、绘制、滤镜、量化；不依赖窗口系统
crates/pikna-com      Windows 的控制台入口 pikna.com：在终端里等 pikna.exe 做完
vendor/               修补过的第三方库（jpeg-encoder、jxl-oxide、rar-codec、exr、hayro-jpeg2000、basisu），各自带着许可证
tools/                体积门、冒烟测试、第三方许可证检查与声明生成、图标生成、网站生成（tools/site）、语言包迁移与术语表（tools/i18n）、截图脚本（tools/shots，只在 Windows 上跑）
docs/                 文档（上手、使用说明、常用场景、疑难解答、隐私、体积、质量、已知的限制、路线图；中文在 docs/，英文在 docs/en/）
```

## 构建与测试

```text
cargo build --release                          成品在 target/release/
cargo test --locked --workspace                全部测试（慢：Windows 上约十来分钟）
cargo test -p pikna --bins -- 名字里的字        只跑名字匹配的测试
```

提交之前，请把 CI 会跑的几项在本地过一遍：

```text
cargo fmt --all -- --check
python tools/i18n/migrate.py selftest
python tools/i18n/migrate.py check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked --workspace --all-targets --no-default-features -- -D warnings
cargo test --locked --workspace
```

- 默认特性与 `--no-default-features` 两种组合的 clippy 都要过，后者专门防止“某个格式关掉之后编不过”。
- 给用户看的文字（界面、提示、命令行输出）有中英文两种：原文写中文，包上 `tr("…")`（带参数的用 `tr_fmt!`，随数量变的用 `trn!`，`const` 表里写 `n_("…")`、用的地方再 `.tr()`），英文写进 `crates/pikna/i18n/en.tsv`（一行：原文、制表符、译文，美式拼写）。`migrate.py check` 会查：没包上的、缺英文的、没人用的条目都会失败；它还按术语表 `tools/i18n/glossary.tsv` 查用词，同一个概念只许一种说法（比如 Expand canvas、Fullscreen、default app）。有意不翻译的，在同一行行尾写 `// i18n: keep`。不写中文的话，在 Pull Request 里给出英文，维护者会补上中文原文。
- 改了命令、按键、设置或命令行帮助：使用说明里有四段由程序生成的内容（命令表、命令行帮助、设置表、默认程序的组合表），中英文两份各由测试核对。过期了就重新生成：`PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- docs_tests`（PowerShell 里先 `$env:PIKNA_UPDATE_DOCS = 1`），然后看一眼 diff。
- 改了界面：请在 Pull Request 里附一张截图。
- 改了文档：网站是由 `docs/` 里的文档生成的，不另写一份。`pip install markdown-it-py` 之后运行 `python tools/site/build.py --selftest` 与 `python tools/site/build.py`，后者会检查站内的链接、锚点与图片，有断的就报错退出；生成的网站在 `target/site/`，想在本机看看，运行 `python -m http.server 8000 --directory target/site`，再打开 `http://127.0.0.1:8000/`。中文页与英文页成对：改了 `docs/` 里的页面，就把 `docs/en/` 里的对应页一起改；仓库根的 `README.zh-CN.md` 与 `README.md`、`CONTRIBUTING.zh-CN.md` 与 `CONTRIBUTING.md` 也各是一对（标题、表格、代码块、图片、列表项的个数要对得上；缺英文页或结构对不上，建站会失败）。英文页末尾的 `<!-- translated-from: … -->` 记着它是照哪一版中文译的，中文改了而英文没跟上，建站会提醒；对着改好之后运行 `python tools/site/build.py --stamp` 重新盖戳。英文用美式拼写，用词以术语表 `tools/i18n/glossary.tsv` 为准；英文页里不许留汉字（链接指向中文页也算；像语言切换的链接那样有意留的，在行尾写 `<!-- i18n: keep -->`），这两项由 `python tools/i18n/migrate.py check` 查。

## 代码规范

- **格式与静态检查**：`cargo fmt`（`rustfmt.toml` 里只有 `newline_style = "Unix"`），clippy 的警告当错误处理。最低支持的 Rust 是 1.92，所以不用 let-chains，写嵌套的 `if let`。
- **注释用中文**：注释讲“为什么”而不是复述代码做了什么；给用户看的错误信息要说清原因，能给办法就给办法（文字怎么包、英文放哪里，见上面“构建与测试”）。不写中文也没关系：用英文写注释，在 Pull Request 里说一声，维护者审阅时会帮着译。
- **尽量不用 `unsafe`**：现有的都在与操作系统打交道的地方（Win32 与 COM、macOS 的 ImageIO、动态加载的库、内存映射文件），外面包一层安全的接口，并写明为什么安全；解码、编辑、界面逻辑用安全代码写。
- **文件是别人给的，按不可信的数据对待**：先核对长度与尺寸，再去申请内存（用 `memory` 模块估算）；不要让一份损坏的文件造成 panic、死循环或吃光内存。新的解码器要接进模糊测试（`codec/fuzz_tests.rs`，用法见 `crates/pikna/src/fuzz.rs` 的开头）。
- **测试跟着代码走**：单元测试放在同一模块旁边的 `tests.rs` 里；样本文件放在 `crates/pikna/tests/fixtures/`，每一份都要有许可说明（`LICENSE-*.txt`），不能放进仓库的就用测试代码自己造。
- **不要增加不必要的依赖**：每个依赖都会进成品。能用标准库或几十行代码解决的，不引入新库；要引入就用 `default-features = false`，只开用得上的特性。链进成品的第三方库的许可证要在白名单里（`python tools/gen-notices.py` 会检查）。
- **`vendor/` 里是改过的第三方代码**：改动写在各自的 `README.md` 或源码开头，并保留原来的许可证。

## 体积

成品是一个可执行文件，体积是软目标：功能优先，但每一次增长都应该是有意识的决定。

- CI 里有体积门：Windows 12 MiB、Linux 14 MiB、macOS 9 MiB，超出就失败。预算写在 [`tools/size-gate.ps1`](tools/size-gate.ps1)。
- 重量级的解码器各是一个可选的 Cargo 特性，[`tools/size-matrix.ps1`](tools/size-matrix.ps1) 能量出每个格式多花多少。
- 需要抬高预算时，在同一个提交里改数字，并在提交信息里写明量到的代价与换来了什么。

详见[体积](docs/size.md)。

## 添加一种图像格式

照着最近加的格式（比如 Mac PICT、Basis Universal 的提交）做，一般要动这些地方：

1. `crates/pikna/Cargo.toml`：加一个可选特性（已有的特性能容下就并进去），并写进 `default`；`tools/size-matrix.ps1` 里加一行，量出体积代价。
2. `crates/pikna/src/codec/`：写解码器与它的测试，在 `codec/kind.rs` 里让 `sniff` 按文件头认出它（扩展名只做辅助），再在 `codec/mod.rs` 里接进解码分发。
3. `crates/pikna/src/platform/assoc.rs`：在 `FAMILIES` 里登记扩展名与 MIME 类型。扩展名与别的软件的文件撞名、或另有专用软件的格式，放进 `OPEN_WITH_ONLY`，只出现在“打开方式”里，不去抢默认程序。macOS 应用包的 `crates/pikna/resources/macos/Info.plist`（类型名是英文）与 `zh-Hans.lproj/InfoPlist.strings`（对应的中文名）是从这张表生成的：改完表（包括类别的 `label`，它的英文译文要先写进 `crates/pikna/i18n/en.tsv`），运行 `PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle` 重新生成并一起提交（PowerShell 里先 `$env:PIKNA_UPDATE_DOCS = "1"`），不一致时测试会失败。
4. 样本与许可说明放进 `crates/pikna/tests/fixtures/`；二进制样本在 `.gitattributes` 里标成 binary。
5. 文档（中文与英文两份）：[使用说明](docs/usage.md)第 12 节的格式表、有取舍的地方写进[已知的限制](docs/limitations.md)、体积代价写进[体积](docs/size.md)。
6. 冒烟脚本 `tools/smoke-windows.ps1` 与 `tools/smoke-linux.sh`：照相邻格式的写法各加一段，用打好包的可执行文件打开样本、与参考图比对，再试一个被截断的文件是不是被拒绝并说出原因。

## 提交与 Pull Request

- **提交信息**用约定式写法：`feat:`、`fix:`、`perf:`、`docs:`、`test:`、`refactor:`、`chore:`，可以带范围，比如 `feat(assoc): ……`。说明用中文写最好，英文也行；一个提交只做一件事，正文写清楚“为什么这样改”。
- **Pull Request** 请小而聚焦，描述里写明动机、怎么验证的；改了界面附截图，加了格式附样本的来源与许可；CI 全绿再请人看。
- 有问题随时在 Pull Request 里问，没有人会因为“第一次提”而被为难。

## 版本号与更新日志

- **版本号**是 `主.次.修订`，只在一个地方定：根 `Cargo.toml` 的 `workspace.package`。主版本号还是 0 的时候，次版本号变（0.1 → 0.2）可以带不兼容的改动：命令行选项、配置键、快捷键、状态文件里的东西；修订号变（0.1.0 → 0.1.1）只修缺陷，不改用法。预发布版写成 `0.1.0-rc.1`；发版就是在 `main` 上打一个 `v` 加版本号的 git 标签，比如 `v0.1.0`。
- **配置与状态文件**：0.1.0 起，在 `config.toml` 或 `state.toml` 里改键名、去掉键，要有迁移（旧键仍然读得进来），并写进更新日志，免得升级之后有人的设置悄悄失效。
- **更新日志**是 `CHANGELOG.md`：每个版本一节，按“新增、变更、修复、已知问题”分类，写给用 Pikna 的人看，不照搬提交说明（那是中文长段）。发版前整理，Release 的说明取自那一版的那一节。用户会注意到的改动（新选项、改了的键、他们可能撞上过的缺陷）值得写一行，重构不值得。
- **改版本号**的那个提交：改 `Cargo.toml`（与 `Cargo.lock`）里的版本，打标签的就是它。正式版同时把 `CHANGELOG.md` 里“未发布”的标题换成新版本与日期；预发布版不换这个标题，因为它的说明取自基础版本（比如 `0.1.0`）那一节，正式版还没发。
- **发版**：把改版本号的提交推到 `main`，等它的 CI 全绿，再打标签（`git tag v0.1.0`，`git push origin v0.1.0`）。其余由 `Release` 工作流（`.github/workflows/release.yml`）在 GitHub 托管的 runner 上做：核对标签与 `Cargo.toml` 里的版本一致、提交在 `main` 上且 CI 通过、`CHANGELOG.md` 里有这一版；用与 CI 相同的几道门为 Windows、Linux（x86_64 与 ARM64）、macOS 各出一个包；再连同 `SHA256SUMS` 与更新日志里的说明发成 GitHub Release（`0.1.0-rc.1` 这样的版本发成预发布）。在 Actions 页点 “Run workflow” 是演练：编译、检查样样做，但不发布。

## 报告问题

- Issue、Pull Request 与讨论区，用中文或英文写都可以。
- 缺陷与功能建议请用 [Issues](https://github.com/wenmin92/pikna/issues/new/choose) 里的模板。打不开的文件，请尽量附上（或说明去哪里能找到）一个能复现的样本。
- 提问、讨论、想法请去 [Discussions](https://github.com/wenmin92/pikna/discussions)。
- 涉及安全的问题（比如用一个特制的文件让程序崩溃或吃光内存）：**不要**开公开的 Issue，请照[安全策略](SECURITY.md)私下报告。

## 行为准则

在 Issue、Pull Request 与讨论区里，请遵守[行为准则](CODE_OF_CONDUCT.md)（Contributor Covenant 2.1，英文）。遇到不妥的言行，请照里面写的办法告诉维护者。

## 许可

提交贡献即表示你同意以 [MPL-2.0](LICENSE) 许可发布你的代码。别人的代码请保留原来的许可证与来源说明。
