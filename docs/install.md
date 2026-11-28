# 安装指南

Pikna 还没有发布正式版本，所以暂时没有安装包。现在有两条路：[从 CI 的构建产物下载](#从-ci-的构建产物下载)，或者[自己编译](#自己编译)。

- [从 CI 的构建产物下载](#从-ci-的构建产物下载)
- [自己编译](#自己编译)
- [系统依赖](#系统依赖)
- [放在哪里，怎么在终端里用](#放在哪里怎么在终端里用)
- [设成默认看图软件](#设成默认看图软件)
- [确认装好了](#确认装好了)
- [卸载](#卸载)

## 从 CI 的构建产物下载

每次推送，CI 都会构建并保存成品，**只保留 1 天**（见下面的说明）。

1. 打开仓库的 [Actions 页面](https://github.com/wenmin92/pikna/actions/workflows/ci.yml)，点进最近一次成功（绿色对勾）的运行。
2. 拉到页面最下面的 **Artifacts**，下载和你的系统对应的压缩包：

   | 系统 | 产物 | 里面有什么 |
   | --- | --- | --- |
   | Windows 64 位 | `pikna-windows-x86_64` | `pikna.exe`、`pikna.com`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | Linux ARM64 | `pikna-linux-aarch64` | `pikna`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |

3. 解压到一个固定的文件夹。

说明：

- 下载产物要登录 GitHub，并且对仓库有读取权限（仓库目前是私有的）。
- 产物只保留 **1 天**（GitHub 免费账号的存储额度只有 500 MB，每次构建都存会很快占满）。过期之后运行页面下面就没有 Artifacts 了：在 Actions 页面点 “Run workflow” 现跑一次（Linux ARM64 那份要二十几分钟），或者[自己编译](#自己编译)。
- **Linux 64 位（x86_64）** 的产物在另一个工作流里：打开 [“CI (Linux x86_64)”](https://github.com/wenmin92/pikna/actions/workflows/ci-linux-x86_64.yml)，点进最近一次成功的运行，下载 `pikna-linux-x86_64`（里面也是 `pikna`、`LICENSE`、`THIRD-PARTY-NOTICES.txt`）。它不是每次推送都跑：GitHub 托管的 runner 计入免费额度，所以每天凌晨构建一次，想要最新的，在那个页面点 “Run workflow” 现跑一次（十来分钟）。这条工作流还没有成功跑完过一次（GitHub 托管 runner 的额度暂时用完了，job 起不来）；在那之前，Linux x86_64 请[自己编译](#自己编译)。
- macOS 暂时没有现成的产物，请[自己编译](#自己编译)。
- 成品没有代码签名。Windows 上第一次运行时，SmartScreen 可能提示“Windows 已保护你的电脑”，点“更多信息”，再点“仍要运行”。

## 自己编译

只需要 Rust 1.92 或更新（从 [rustup.rs](https://rustup.rs) 安装）。

1. 取得源码：

   ```text
   git clone https://github.com/wenmin92/pikna.git
   cd pikna
   ```

2. 构建：

   ```text
   cargo build --release
   ```

3. 成品在 `target/release/` 里：Windows 是 `pikna.exe`，Linux 与 macOS 是 `pikna`。

各系统的细节：

- **Windows**：CI 与体积门用的是 GNU 工具链（`x86_64-pc-windows-gnu`），成品只依赖系统自带的 DLL，不需要装 VC++ 运行库。MSVC 工具链没有验证过。
  1. `rustup toolchain install stable-x86_64-pc-windows-gnu`，再 `rustup default stable-x86_64-pc-windows-gnu`。
  2. 装 MinGW-w64 的 `gcc` 与 `windres`：用 [MSYS2](https://www.msys2.org) 执行 `pacman -S mingw-w64-x86_64-gcc`，再把 `C:\msys64\mingw64\bin` 加进 `PATH`。
  3. 另外构建终端里用的启动器：`cargo build --release -p pikna-com`，把 `target\release\pikna-com.exe` 改名为 `pikna.com`，与 `pikna.exe` 放在同一个文件夹。用它的原因见[已知的限制](limitations.md#终端与脚本windows)。
- **Linux**：不需要安装任何开发包，窗口系统与键盘的库是运行时才加载的。
- **macOS**：只需要 Rust。成品是一个裸的可执行文件，不是 `.app` 应用包。

想要更小的成品，可以在构建时裁掉不用的格式，比如 `cargo build --release --no-default-features --features "gif,webp,legacy,tiff"`，见[体积](size.md#怎么得到更小的成品)。

## 系统依赖

| 系统 | 需要什么 |
| --- | --- |
| Windows | 什么都不用装。HEIC 要在微软商店装“HEIF 图像扩展”和“HEVC 视频扩展”；AVIF 要装“HEIF 图像扩展”和“AV1 视频扩展”。缺什么，打开失败的提示里会写明。 |
| Linux | 键盘库 `libxkbcommon`（X11 桌面再加 `libxkbcommon-x11`）；一款支持中文的字体，否则界面里的汉字是方块；HEIC 与 AVIF 需要 `libheif` 和 HEVC、AV1 的解码插件；剪贴板靠 `wl-copy`（Wayland）或 `xclip`（X11）。 |
| macOS | 不需要额外安装，HEIC 与 AVIF 由系统的 ImageIO 解码。 |

在 Debian 或 Ubuntu 上：

```text
sudo apt install libxkbcommon0 libxkbcommon-x11-0 fonts-noto-cjk
sudo apt install libheif1 libheif-plugin-libde265 libheif-plugin-aomdec    # 需要 HEIC 与 AVIF 时
sudo apt install xclip                                                    # X11 桌面上要用剪贴板时
```

Fedora 与 Arch 装 `libxkbcommon` 与 `libxkbcommon-x11`。

## 放在哪里，怎么在终端里用

- **Windows**：把 `pikna.exe` 与 `pikna.com` 放进同一个文件夹，比如 `C:\Tools\pikna\`。想在任何地方的终端里敲 `pikna`，把这个文件夹加进 `PATH`（“设置 → 系统 → 关于 → 高级系统设置 → 环境变量”）。`pikna.com` 必须和 `pikna.exe` 在同一个文件夹，原因同上。
- **Linux**：把 `pikna` 放进 `PATH` 里的某个目录，比如 `~/.local/bin/`，并确保它可执行：`chmod +x ~/.local/bin/pikna`。
- **便携模式**：在可执行文件旁边放一个 `pikna.toml`，就改用它当配置文件，状态存进旁边的 `pikna-state.toml`。整个文件夹拷走就行，见[使用说明](usage.md#配置文件在哪里)。

## 设成默认看图软件

命令行 `pikna register`，或者窗口里右键菜单的“设为默认看图软件”，做的是同一件事。只改当前用户的设置，不需要管理员权限。

**Windows**：先试试省事的办法：右键菜单的“设为默认看图软件…”会打开设置面板的“默认程序”页，勾上要设的格式（常用图片、相机原片等几组，或者自己写），点“设为默认（实验性）”。Pikna 直接写系统记“用户选了谁”的那一项，写完立刻问系统认不认，不认就撤回，面板里写明原因，再退回到下面的做法；“恢复原来的”（或 `pikna set-default --undo`）能换回原来的默认程序。较新的 Windows 11 会忽略这种写法，那就走下面的办法。细节与保险见[使用说明](usage.md#windows-上一键设为默认实验性)。

下面是原来的办法：登记之后还差一步，得你自己在系统设置里点一下。Windows 10 与 11 都不允许程序把自己设成默认（系统给用户的选择加了校验），Pikna 能做的是把自己登记成“可选的默认程序”，再替你打开设置页。怎么点最省事，看系统版本：

- **Windows 10**：设置页里点“照片查看器”，选 Pikna。JPG、PNG、BMP、GIF、TIFF 等常见格式大多一次就换好；没换到的，在同一页最下面的“按文件类型选择默认应用”里逐个选。
- **Windows 11**：设置页会直接定位到 Pikna，它名下每种类型一行：点一行，选 Pikna 并确认。Windows 11 没有“全部设为默认”的按钮（只有浏览器有），只能逐个来；常用的几种（JPG、PNG、WebP、GIF……）做完就行，其余的用到时右键“打开方式”也能选。

**Linux**：`pikna register` 写三个文件（都在你自己的目录下）：`~/.local/share/applications/pikna.desktop`、图标、`~/.config/mimeapps.list`，把 Pikna 排到各图像类型的最前面，原来的默认程序留在后面当备选。登记完就设好了。

**macOS**：暂时没有。成品还不是 `.app` 应用包，访达的“打开方式”里很可能选不到它（没有人在 Mac 上试过）。

“默认应用”里列给你选的是图片类的格式。PDF、Illustrator 与 EPS、各种设计软件的工程文件等另有它们自己的默认程序，不列在那里，免得误把它们的默认程序换成 Pikna；这些格式在右键“打开方式”里照常有 Pikna。详见[使用说明](usage.md#11-登记为默认看图软件)。

## 确认装好了

```text
pikna --version
pikna 照片.jpg
```

第一条打印版本号；第二条打开一张图，第一次启动会自动弹出一页操作一览，按 `Esc` 关掉，再按 `F1` 可以随时唤出。接下来看[五分钟上手](quickstart.md)。

## 卸载

1. 如果登记过默认看图软件，先撤销：`pikna unregister`，登记写进去的东西都摘掉，原来的默认程序恢复。
2. 删掉可执行文件（Windows 上是 `pikna.exe` 与 `pikna.com`）。
3. 想连设置一起清掉，删掉配置文件夹：Windows 是 `%APPDATA%\pikna\`，macOS 是 `~/Library/Application Support/pikna/`，Linux 是 `~/.config/pikna/`。
