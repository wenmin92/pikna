# 安装指南

Pikna 还没有发布正式版本。当前的预发布版在 GitHub Releases 上，没有安装包。可以[下载预发布版](#下载预发布版)，或者[自己编译](#自己编译)。想要最新的开发构建，[从 CI 的构建产物下载](#从-ci-的构建产物下载)。

- [下载预发布版](#下载预发布版)
    - [macOS 上第一次打开](#macos-上第一次打开)
- [从 CI 的构建产物下载](#从-ci-的构建产物下载)
- [自己编译](#自己编译)
- [系统依赖](#系统依赖)
- [文字识别（OCR）需要的东西](#文字识别ocr需要的东西)
- [放在哪里，怎么在终端里用](#放在哪里怎么在终端里用)
- [设成默认看图软件](#设成默认看图软件)
- [确认装好了](#确认装好了)
- [卸载](#卸载)

## 下载预发布版

1. 打开仓库的 [Releases 页面](https://github.com/wenmin92/pikna/releases)，下载和你的系统对应的文件：

   | 系统 | 文件 | 里面有什么 |
   | --- | --- | --- |
   | Windows 64 位 | `pikna-0.1.0-rc.2-windows-x86_64.zip` | `pikna.exe`、`pikna.com`、`README.txt`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | Linux 64 位（x86_64） | `pikna-0.1.0-rc.2-linux-x86_64.tar.gz` | `pikna`、`README.txt`、`pikna.desktop`、`pikna.png`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | Linux ARM64 | `pikna-0.1.0-rc.2-linux-aarch64.tar.gz` | `pikna`、`README.txt`、`pikna.desktop`、`pikna.png`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | macOS（Apple 芯片） | `pikna-0.1.0-rc.2-macos-aarch64.zip` | 应用包 `Pikna.app` |

2. 解压到一个固定的文件夹。Windows 的 zip 根目录就是这些文件；Linux 的 tar.gz 里面是一个以包名命名的目录；macOS 的 zip 里面是应用包 `Pikna.app`。
3. 想核对下载有没有坏，把 `SHA256SUMS` 也下载下来，用 `Get-FileHash <文件>`（PowerShell / `pwsh`）、`sha256sum <文件>`（Linux）或 `shasum -a 256 <文件>`（macOS）算出你那份文件的校验和，对照里面的那一行。

说明：

- **macOS** 只有 Apple 芯片（M 系列）的一份，没有 Intel Mac 的；Intel Mac 请[自己编译](#自己编译)。
- **Linux** 的成品照 glibc 2.28 编（用 zig 把成品要求的 glibc 符号版本钉在 2.28，流水线里有检查），系统的 glibc 不低于 2.28 就满足要求：Debian 10、Ubuntu 18.10、RHEL 8 及更新的都是；更老的（Ubuntu 18.04、Debian 9、CentOS 7）启动时会报 ``version `GLIBC_2.28' not found`` 之类，请[自己编译](#自己编译)。`ldd --version` 能看到系统的 glibc 版本。**验证到的**：x86_64 的 CI 成品在 Debian 10 与 Rocky Linux 8（glibc 都是 2.28）、Debian 12、Ubuntu 20.04 的最小根文件系统里（用 `chroot`）跑过冒烟测试，含窗口与贴图（窗口开在 Xvfb 上），全部通过；Ubuntu 22.04 上只跑了命令行的部分，24.04 上只确认了能启动。**没有验证过**的：真的那么老的机器（`chroot` 里用的是 WSL 的内核，不是那个发行版自己的）、ARM64 的成品在 2.28 上（ARM64 的 CI 机器是新系统），以及真实的桌面（Wayland、GNOME、KDE）。
- 成品没有代码签名。Windows 上第一次运行时，SmartScreen 可能提示“Windows 已保护你的电脑”，点“更多信息”，再点“仍要运行”；macOS 的办法见下一节。

### macOS 上第一次打开

1. 双击 `pikna-0.1.0-rc.2-macos-aarch64.zip` 解出 `Pikna.app`，拖进“应用程序”文件夹。
2. 双击打开。成品没有 Apple 的开发者证书、没有经过公证，只做了临时签名（让系统认得出这个包没被改过，不代表开发者是谁），系统会因为无法验证开发者而拦下它。照 [Apple 的说明](https://support.apple.com/guide/mac-help/open-a-mac-app-from-an-unidentified-developer-mh40616/mac)：到“系统设置 → 隐私与安全性”，拉到“安全性”一栏，点“仍要打开”，再输入登录密码。这个按钮只在刚被拦下之后的一小时左右里有；只需要做一次。Apple 提醒，绕过安全设置是 Mac 感染恶意软件最常见的途径，所以只对确认来路的包这么做（比如你自己从这个仓库的 Releases 页下载的，或自己编译的）。
3. 嫌设置页麻烦的话，也可以在终端里摘掉下载时系统给文件打的隔离标记：`xattr -dr com.apple.quarantine /Applications/Pikna.app`。这条没有在真实的 Mac 上试过。

## 从 CI 的构建产物下载

每次推送，CI 都会构建并保存成品。它们是开发中的构建，不是发布版，**只保留 1 天**（见下面的说明）。

1. 打开仓库的 [Actions 页面](https://github.com/wenmin92/pikna/actions/workflows/ci.yml)，点进最近一次成功（绿色对勾）的运行。
2. 拉到页面最下面的 **Artifacts**，下载和你的系统对应的压缩包：

   | 系统 | 产物 | 里面有什么 |
   | --- | --- | --- |
   | Windows 64 位 | `pikna-windows-x86_64` | `pikna.exe`、`pikna.com`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | Linux 64 位（x86_64） | `pikna-linux-x86_64` | `pikna`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | Linux ARM64 | `pikna-linux-aarch64` | `pikna`、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |
   | macOS（Apple 芯片） | `pikna-macos-aarch64` | `Pikna-macos-aarch64.zip`（里面是应用包 `Pikna.app`）、`LICENSE`、`THIRD-PARTY-NOTICES.txt` |

3. 解压到一个固定的文件夹。macOS 要解两次：GitHub 把产物包成一个 zip，里面的 `Pikna-macos-aarch64.zip` 再解一次才是应用包（应用包得装在 zip 里才保得住里面程序的可执行权限）。

说明：

- 下载产物要先登录 GitHub；没有账号的话，请[自己编译](#自己编译)。
- 产物只保留 **1 天**（GitHub 免费账号的存储额度只有 500 MB，每次构建都存会很快占满）。过期之后运行页面下面就没有 Artifacts 了：在 Actions 页面点 “Run workflow” 现跑一次（Linux ARM64 那份要二十几分钟），或者[自己编译](#自己编译)。
- 各系统的说明与第一次运行的警告，和发布版的成品一样，见[下载预发布版](#下载预发布版)。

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
- **macOS**：只需要 Rust，再加系统自带的 `plutil`、`codesign` 与 `ditto`（打应用包用）。`cargo build --release` 之后，`bash tools/make-macos-app.sh` 把成品打成 `target/macos/Pikna.app`（带 Info.plist、图标与临时签名）和同一个文件夹里的 `Pikna-macos-<架构>.zip`；`bash tools/smoke-macos.sh` 再检查一遍包的结构。自己编译的包没有下载来的隔离标记，一般不会被系统拦。直接用 `target/release/pikna` 这个裸的可执行文件也行，只是访达的“打开方式”里没有它。

想要更小的成品，可以在构建时裁掉不用的格式，比如 `cargo build --release --no-default-features --features "gif,webp,legacy,tiff"`，见[体积](size.md#怎么得到更小的成品)。

## 系统依赖

| 系统 | 需要什么 |
| --- | --- |
| Windows | 什么都不用装。HEIC 要在微软商店装“HEIF 图像扩展”和“HEVC 视频扩展”；AVIF 要装“HEIF 图像扩展”和“AV1 视频扩展”。缺什么，打开失败的提示里会写明。 |
| Linux | 键盘库 `libxkbcommon`（X11 桌面再加 `libxkbcommon-x11`，以及窗口用到的 `libx11-6`、`libx11-xcb1`、`libxcursor1`、`libxi6`、`libxrandr2`：桌面系统一般都带，最小化安装的系统可能没有，缺了会停在 `Failed to load one of xlib's shared libraries`，并说出该装哪几个包）；一款支持中文的字体，否则界面里的汉字是方块；HEIC 与 AVIF 需要 `libheif` 和 HEVC、AV1 的解码插件；剪贴板靠 `wl-copy`（Wayland）或 `xclip`（X11）；X11 上要让贴图半透明，还要有 `xprop`。 |
| macOS | 不需要额外安装，HEIC 与 AVIF 由系统的 ImageIO 解码。 |

在 Debian 或 Ubuntu 上：

```text
sudo apt install libxkbcommon0 libxkbcommon-x11-0 fonts-noto-cjk
sudo apt install libx11-6 libx11-xcb1 libxcursor1 libxi6 libxrandr2        # 最小化安装的系统上，X11 桌面要用的窗口库
sudo apt install libheif1 libheif-plugin-libde265 libheif-plugin-aomdec    # 需要 HEIC 与 AVIF 时
sudo apt install xclip                                                    # X11 桌面上要用剪贴板时
sudo apt install x11-utils                                                # X11 桌面上要让贴图半透明时（带 xprop）
```

Fedora 与 Arch 装 `libxkbcommon` 与 `libxkbcommon-x11`。最小化安装的 RHEL 一族系统（在 Rocky Linux 8 上试过）还要 `libX11`、`libX11-xcb`、`libXcursor`、`libXi`、`libXrandr`；Fedora 与 Arch 上窗口库的包名没有验证过。贴图的限制见[已知的限制](limitations.md#贴图)。

## 文字识别（OCR）需要的东西

识别文字（窗口里的“识别文字…”与命令行 `pikna ocr`，用法见[使用说明](usage.md#识别文字ctrlshiftt)）用的是各系统本来就有的引擎，Pikna 自己不带识别模型，所以不装也不影响别的功能。

- **Windows**：用系统自带的识别，要认哪种语言就得装哪种语言的“光学字符识别”（OCR）语言功能。到“设置 → 时间和语言 → 语言和区域”，点“首选语言”旁边的“添加语言”，选好语言（比如“中文（简体，中国）”），在“安装语言功能”那一页确认勾着“光学字符识别”，点“安装”；不必把它设成显示语言。也可以用管理员身份打开 PowerShell（`pwsh`）：`Get-WindowsCapability -Online | Where-Object { $_.Name -Like 'Language.OCR*' }` 列出有哪些，`Get-WindowsCapability -Online | Where-Object { $_.Name -Like 'Language.OCR*zh-CN*' } | Add-WindowsCapability -Online` 安装（把 `zh-CN` 换成要的语言；可能要几分钟）。列表里没有的语言，Windows 就没有它的识别。装好后 `pikna ocr --list-languages` 能看到。
- **macOS**：用系统自带的 Vision，不用装。能认哪些语言随系统版本而定，`pikna ocr --list-languages` 能列出来。
- **Linux**：没有系统自带的，装 tesseract 和要用的语言的数据。Debian 与 Ubuntu：`sudo apt install tesseract-ocr tesseract-ocr-chi-sim`（语言数据的包叫 `tesseract-ocr-<语言>`）；别的发行版装它们的 `tesseract` 包。
- **任何系统都可以另装 tesseract**：Windows 上 `winget install UB-Mannheim.TesseractOCR`（安装程序里勾上要的语言），macOS 上 `brew install tesseract tesseract-lang`。Pikna 先看设置 `ocr.tesseract` 写的位置，再找 `PATH`，再找常见的安装位置（Windows 是 `C:\Program Files\Tesseract-OCR\`，macOS 是 Homebrew 的目录），所以装完一般不用再设。系统自带的引擎不能用、或者你想用 tesseract 时，把设置 `ocr.engine` 改成 `tesseract`。

## 放在哪里，怎么在终端里用

- **Windows**：把 `pikna.exe` 与 `pikna.com` 放进同一个文件夹，比如 `C:\Tools\pikna\`。想在任何地方的终端里敲 `pikna`，把这个文件夹加进 `PATH`（“设置 → 系统 → 关于 → 高级系统设置 → 环境变量”）。`pikna.com` 必须和 `pikna.exe` 在同一个文件夹，原因同上。
- **Linux**：把 `pikna` 放进 `PATH` 里的某个目录，比如 `~/.local/bin/`，并确保它可执行：`chmod +x ~/.local/bin/pikna`。
- **macOS**：把 `Pikna.app` 拖进“应用程序”。想在终端里敲 `pikna`，做个指向包里程序的链接：`sudo ln -s /Applications/Pikna.app/Contents/MacOS/pikna /usr/local/bin/pikna`（`/usr/local/bin` 在默认的 `PATH` 里；目录不存在就先 `sudo mkdir -p /usr/local/bin`）。链接指到的就是包里的同一个程序，命令行的用法都一样。
- **便携模式**：在可执行文件旁边放一个 `pikna.toml`，就改用它当配置文件，状态存进旁边的 `pikna-state.toml`。整个文件夹拷走就行，见[使用说明](usage.md#配置文件在哪里)。

## 设成默认看图软件

命令行 `pikna register`，或者窗口里右键菜单的“更多 → 设为默认看图软件”，做的是同一件事。只改当前用户的设置，不需要管理员权限。

**Windows**：先试试省事的办法：右键菜单的“更多 → 设为默认看图软件…”会打开设置窗口的“默认程序”页，勾上要设的格式（常用图片、相机原片等几组，或者自己写），点“设为默认（实验性）”。Pikna 直接写系统记“用户选了谁”的那一项，写完立刻问系统认不认，不认就撤回，页面里写明原因，再退回到下面的做法；“恢复原来的”（或 `pikna set-default --undo`）能换回原来的默认程序。较新的 Windows 11 会忽略这种写法，那就走下面的办法。细节与保险见[使用说明](usage.md#windows-上一键设为默认实验性)。

下面是原来的办法：登记之后还差一步，得你自己在系统设置里点一下。Windows 10 与 11 都不允许程序把自己设成默认（系统给用户的选择加了校验），Pikna 能做的是把自己登记成“可选的默认程序”，再替你打开设置页。怎么点最省事，看系统版本：

- **Windows 10**：设置页里点“照片查看器”，选 Pikna。JPG、PNG、BMP、GIF、TIFF 等常见格式大多一次就换好；没换到的，在同一页最下面的“按文件类型选择默认应用”里逐个选。
- **Windows 11**：设置页会直接定位到 Pikna，它名下每种类型一行：点一行，选 Pikna 并确认。Windows 11 没有“全部设为默认”的按钮（只有浏览器有），只能逐个来；常用的几种（JPG、PNG、WebP、GIF……）做完就行，其余的用到时右键“打开方式”也能选。

**Linux**：`pikna register` 写三个文件（都在你自己的目录下）：`~/.local/share/applications/pikna.desktop`、图标、`~/.config/mimeapps.list`，把 Pikna 排到各图像类型的最前面，原来的默认程序留在后面当备选。登记完就设好了。

**macOS**：默认程序归访达管，Pikna 替你选不了。要用应用包（裸的可执行文件不在访达的“打开方式”里），然后照 [Apple 的说明](https://support.apple.com/guide/mac-help/choose-an-app-to-open-a-file-on-mac-mh35597/mac)：在访达里选中一张图片，按 `⌘I`（文件 → 显示简介），把“打开方式”选成 Pikna，再点“全部更改…”，这一种格式的文件就都用 Pikna 打开了。别的格式照样各来一遍。`pikna register` 与右键菜单的“更多 → 设为默认看图软件”只是把这几步说一遍。应用包里每一种能读的格式都声明了，但等级是“备选”，所以装上之后不会自己顶掉“预览”这类原来的默认程序。这条路没有人在真实的桌面上走过，[详见](limitations.md#默认程序与应用包macos)。

“默认应用”里列给你选的是图片类的格式。PDF、Illustrator 与 EPS、各种设计软件的工程文件等另有它们自己的默认程序，不列在那里，免得误把它们的默认程序换成 Pikna；这些格式在右键“打开方式”里照常有 Pikna。详见[使用说明](usage.md#11-登记为默认看图软件)。

## 确认装好了

```text
pikna --version
pikna 照片.jpg
```

第一条打印版本号；第二条打开一张图，第一次启动会自动弹出一页操作一览，按 `Esc` 关掉，再按 `F1` 可以随时唤出。接下来看[五分钟上手](quickstart.md)。

## 卸载

1. 如果登记过默认看图软件，先撤销：`pikna unregister`，登记写进去的东西都摘掉，原来的默认程序恢复。macOS 上没有登记过什么，要换回原来的默认程序，在访达里重新选一遍。
2. 删掉可执行文件（Windows 上是 `pikna.exe` 与 `pikna.com`；macOS 上把 `Pikna.app` 拖进废纸篓，做过链接的再删掉那个链接）。
3. 想连设置一起清掉，删掉配置文件夹：Windows 是 `%APPDATA%\pikna\`，macOS 是 `~/Library/Application Support/pikna/`，Linux 是 `~/.config/pikna/`。
