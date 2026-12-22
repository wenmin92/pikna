<p align="center">
  <a href="README.md">English</a> · 简体中文
</p>

<p align="center">
  <img src="docs/images/logo.svg" width="120" alt="Pikna 的图标：一只蝴蝶">
</p>

<h1 align="center">Pikna</h1>

<p align="center">
  小巧、快、不挡路的看图软件，也是格式转换器。<br>
  Windows · Linux · macOS，一个可执行文件，Windows 与 macOS 不用另装。
</p>

<p align="center">
  <a href="https://github.com/wenmin92/pikna/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/wenmin92/pikna/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="许可：MPL-2.0" src="https://img.shields.io/badge/license-MPL--2.0-blue"></a>
  <img alt="状态：0.1.0-rc.2 预发布" src="https://img.shields.io/badge/status-0.1.0--rc.2%20%E9%A2%84%E5%8F%91%E5%B8%83-orange">
</p>

<p align="center">
  <a href="#安装">安装</a> ·
  <a href="docs/quickstart.md">五分钟上手</a> ·
  <a href="docs/README.md">文档</a> ·
  <a href="docs/usage.md">使用说明</a> ·
  <a href="CONTRIBUTING.zh-CN.md">参与贡献</a> ·
  <a href="https://github.com/wenmin92/pikna/discussions">讨论区</a>
</p>

![Pikna 正在看一张风景照：整个窗口都是画面，没有标题栏，也没有常驻的工具栏](docs/images/viewer.jpg)

## 它是什么

Pikna 想让“看一张图”回到本来的样子：双击，图就出来；整个窗口都是画面，没有标题栏，也没有占地方的工具栏。

它的灵感来自 Windows 上的免费看图软件 Vieas。Pikna 想把那种“右键、滚轮、拖动就能做完大多数事”的手感带到 Windows、Linux、macOS 上，再补上较新的格式（HEIC、AVIF、JPEG XL、相机原片、动图）与色彩管理。

它是独立重写的，与 Vieas 及其作者没有关系。

> **状态**：0.1.0-rc.2（预发布），还没有发布正式版本；源码已经公开，欢迎试用与反馈。想现在就用，见[安装](#安装)；接下来做什么，见[路线图](docs/roadmap.md)。

## 特点

- **小**：一个可执行文件，Windows 版约 11 MiB，Windows 与 macOS 上不用另装任何东西（Linux 上要用桌面系统本来就有的键盘库与窗口库）；按需裁掉不用的格式，最小只有 2 MiB 多。详见[体积](docs/size.md)。
- **快**：解码全在后台线程，翻页时先留着旧图、新图好了再换；相邻的图提前解码。
- **顺手**：滚轮缩放，右键拖动滚动图像，左键拖动移动窗口；每个按键、鼠标动作都能重新绑定。不知道怎么操作，按 `F1`；想不起命令在哪，按 `Ctrl+Shift+P` 打开命令面板，键入几个字就筛。
- **能挑图**：`Shift+T` 在窗口底部排出一条缩略图条，点哪张看哪张；`Shift+G` 把整个窗口铺成一面缩略图墙，方向键挪、回车打开，`Ctrl`+滚轮调缩略图的大小，`Delete` 把选中的那一格放进回收站，边看边清掉不要的；`G` 的文件列表里键入几个字就筛。缩略图在后台生成，不卡界面。
- **格式多**：四十多类、一百六十多种扩展名：PNG、JPEG、WebP、HEIC、AVIF、JPEG XL、PSD、相机原片、SVG、PDF……见[支持的格式](#支持的格式)。
- **矢量图不糊**：SVG、PDF、AI 放大时按眼前的倍数重新渲染，线条与文字始终清晰。
- **能编辑**：旋转（能在图上拉一条线拉直）、裁剪、透视校正、调色（含色阶）、滤镜，带撤销；按 `Tab` 进编辑视图，顶上是编辑用的工具栏、底下是状态栏、调参数的面板钉在右边一列，都不盖在图上，随时能和原图对比（编辑后、原图、左右分屏）；JPEG 的旋转与翻转直接改压缩数据，画质零损失。
- **看细节**：`K` 取色（HEX、RGB、HSL、HSV、CMYK 随你选，点一下复制），`X` 只看红、绿、蓝中的一个通道，`Shift+D` 定一张参照图，一路翻着和它对比，还能看逐点相减的差异。
- **能转换**：保存成 PNG、JPEG、WebP、GIF、TIFF、BMP；批量转换整个文件夹，命令行也行；动画还能把每一帧各存成一个文件（右键菜单“图像 → 导出全部帧…”，命令行是 `pikna frames`）。
- **能整理**：`Shift+F2` 批量重命名（模板、序号、查找替换，先预览再改，能撤销）；`Ctrl+X` 剪切文件（到文件管理器里粘贴时才移动，各系统的差别见[使用说明](docs/usage.md#6-剪贴板壁纸打印重命名与删除)），`Alt+Enter` 打开系统的文件属性窗口；能按拍摄日期排序，`Ctrl+PgUp` `Ctrl+PgDn` 跳到上一个、下一个文件夹。
- **能识别文字**：`Ctrl+Shift+T` 把图里的字认出来，在图上框出每一行，像在文档里那样逐字拖选，复制或存成文本；用系统自带的识别（Windows、macOS）或另装的 tesseract，在本机做，不自带模型。命令行是 `pikna ocr`。
- **能贴图**：`F3` 把图（裁剪时是框出的那一块）钉在屏幕最上层，浮在别的窗口前面，拖到哪儿留在哪儿，能缩放、调不透明度、缩成缩略图；`Shift+F3` 贴剪贴板里的截图。贴出来的小窗口自成一个进程，看图窗口关了它们还在。命令行是 `pikna pin`。
- **稳**：打开的常常是来路不明的文件，所以做了模糊测试、隔离进程、内存预估。详见[质量与稳健性](docs/quality.md)。
- **中英文都有**：界面、命令行帮助与文档都有中文和英文两种；语言跟着系统走，也可以在设置里选，或者用环境变量 `PIKNA_LANG` 指定。

## 截图

<table>
  <tr>
    <td width="50%"><img src="docs/images/gallery.jpg" alt="画廊：整个窗口是一面缩略图墙，选中的那一格带着亮框，每格下面是文件名，底栏写着选中那张的名字、像素尺寸、文件大小、修改时间与第几张"><br><sub><b>画廊</b>：<code>Shift+G</code>，方向键挪、回车打开，<code>Ctrl</code>+滚轮调缩略图的大小。</sub></td>
    <td width="50%"><img src="docs/images/strip.jpg" alt="缩略图条：图的下面一排缩略图，正看着的那一张带着亮框"><br><sub><b>缩略图条</b>：<code>Shift+T</code>，点哪张看哪张，不盖在图上。</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/guide.jpg" alt="新手引导：左上角列出所有鼠标操作与快捷键"><br><sub><b>新手引导</b>：按 <code>F1</code> 随时唤出，第一次带着图启动时自动弹出一次。</sub></td>
    <td width="50%"><img src="docs/images/info.jpg" alt="详细信息面板：文件、直方图、相机与拍摄参数"><br><sub><b>详细信息</b>：按 <code>E</code>，有 EXIF、直方图、色彩配置。</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/convert.jpg" alt="批量转换面板：格式、质量、色度采样、大小上限等选项"><br><sub><b>批量转换</b>：按 <code>T</code>，整个文件夹一次转完。</sub></td>
    <td width="50%"><img src="docs/images/settings.jpg" alt="设置窗口：左边是导航树，顶上的搜索框键入 ctrl，每一页、每一组右边写着命中几项，右边的列表按组分着标题，每个命令后面是它现在绑的键"><br><sub><b>设置</b>：<code>Ctrl+,</code>，独立的窗口，左边导航、顶上搜索；窗口、命令行、配置文件三条路改的是同一份。</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/images/palette.jpg" alt="命令面板：键入 rot，只剩向左旋转、向右旋转、任意角度旋转，右边是各自的快捷键"><br><sub><b>命令面板</b>：<code>Ctrl+Shift+P</code>，键入几个字筛命令，回车执行。</sub></td>
    <td width="50%"><img src="docs/images/edit-view.jpg" alt="编辑视图：顶上是编辑用的工具栏，右边一列是调参数的面板，底下是状态栏"><br><sub><b>编辑视图</b>：按 <code>Tab</code>，工具栏、面板、状态栏都不盖在图上，<code>D</code> 随时对比原图。</sub></td>
  </tr>
</table>

![左边是整张矢量图缩到 38%，右边是放大到 612%，线条依然锐利](docs/images/vector.jpg)

## 安装

Pikna 还没有发布正式版本。当前的预发布版是 GitHub Releases 上的 0.1.0-rc.2；也可以自己编译。

**Windows**

1. 从 [GitHub Releases](https://github.com/wenmin92/pikna/releases) 下载 `pikna-0.1.0-rc.2-windows-x86_64.zip`（或[自己编译](docs/install.md#自己编译)），解压出来。
2. 让 `pikna.exe` 与 `pikna.com` 留在同一个文件夹，比如 `C:\Tools\pikna\`；双击 `pikna.exe`，或把一张图拖到它上面。
3. 想设成默认看图软件：右键菜单里的“更多 → 设为默认看图软件…”，勾上要设的格式（几组常见的，也可以自己写），点“设为默认（实验性）”；命令行是 `pikna set-default`。系统不收（较新的 Windows 11 会忽略这种写法）就退回到 `pikna register`，在随后打开的系统设置里自己点选 Pikna，[怎么点最省事](docs/install.md#设成默认看图软件)。

**Linux**

1. 从 [GitHub Releases](https://github.com/wenmin92/pikna/releases) 下载和你的机器对应的 Linux 包（或[自己编译](docs/install.md#自己编译)），解压，把 `pikna` 放进 `PATH` 里的某个目录，比如 `~/.local/bin/`，并确保它可执行。
2. 要显示中文需要装一款支持中文的字体；需要 `libxkbcommon`，[详见](docs/install.md#系统依赖)。
3. 运行 `pikna register` 登记为默认看图软件，不需要 root。

**macOS**（Apple 芯片）

1. 从 [GitHub Releases](https://github.com/wenmin92/pikna/releases) 下载 `pikna-0.1.0-rc.2-macos-aarch64.zip`，解出应用包 `Pikna.app`（或者[自己编译](docs/install.md#自己编译)后用 `bash tools/make-macos-app.sh` 打包）。
2. 拖进“应用程序”。成品没有 Apple 的开发者证书，第一次打开要在“系统设置 → 隐私与安全性”里点“仍要打开”，[怎么做](docs/install.md#macos-上第一次打开)。
3. 想设成默认看图软件：在访达里选中一张图片，按 `⌘I`，把“打开方式”选成 Pikna，再点“全部更改…”。
4. 在终端里用：`pikna 照片.jpg`（要先做个链接，[见安装指南](docs/install.md#放在哪里怎么在终端里用)）。

访达与 Dock 这条路没有人在真实的桌面上走过，[详见](docs/limitations.md#默认程序与应用包macos)。

逐步的说明、系统依赖、卸载的办法，见 **[安装指南](docs/install.md)**。

## 使用

1. **打开**：`pikna 照片.jpg`，或者把文件、文件夹、压缩包拖进窗口，或者按 `O`。同一个文件夹里的其他图可以翻页。
2. **翻页**：`←` `→`，或鼠标的前进后退键、`PgUp` `PgDn`。
3. **挑图**：`Shift+T` 开关底部的缩略图条，`Shift+G` 开关缩略图墙（画廊）；`G` 打开文件列表，键入几个字筛，回车转到那一张。
4. **缩放**：滚轮，以指针所在的点为中心；`F` 在“适应窗口”与“实际大小”之间切换。
5. **移动与滚动**：左键拖动移动窗口；图比窗口大时，**按住右键拖动**滚动图像。
6. **不知道怎么操作**：按 `F1`，左上角列出现在生效的所有鼠标操作与快捷键。右键弹出的菜单里，命令按用途分好了组；`Ctrl+Shift+P` 的命令面板更快：键入几个字筛出命令，回车执行。
7. **编辑与保存**：`Tab` 进编辑视图（`D` 对比原图）；`L` `R` 旋转，`C` 裁剪，`A` 调色，`Ctrl+Z` 撤销，`Ctrl+S` 另存为。
8. **批量转换与批量重命名**：按 `T` 转格式，按 `Shift+F2` 改名；命令行是 `pikna convert 相册\ -o 小图\ --fit 1920 -f jpg` 与 `pikna rename`。
9. **识别文字**：`Ctrl+Shift+T`；命令行是 `pikna ocr 截图.png`（要装什么见[安装指南](docs/install.md#文字识别ocr需要的东西)）。
10. **贴图**：`F3` 把眼前的图钉在屏幕最上层，`Shift+F3` 贴剪贴板里的图；滚轮缩放，`Ctrl`+滚轮调不透明度，中键复位，`M` 缩成缩略图，双击或 `Esc` 关掉；命令行是 `pikna pin 图.png`。
11. **退出**：`Esc` 或双击。

更详细的上手步骤见 **[五分钟上手](docs/quickstart.md)**，每一项功能见 **[使用说明](docs/usage.md)**。

## 支持的格式

| 类别 | 格式 |
| --- | --- |
| 常见图像 | PNG（含 APNG）、JPEG（含 MPO）、GIF、WebP、BMP、ICO / CUR / ANI、ICNS、TGA、PNM、QOI、TIFF（含多页） |
| 新格式 | JPEG XL、JPEG 2000、HEIC / AVIF（借系统的解码器）、JPEG XR（仅 Windows） |
| 矢量与文档 | SVG / SVGZ、PDF、Illustrator 的 AI、EPS（预览图）、EMF / WMF（仅 Windows） |
| 设计软件 | PSD / PSB、GIMP 的 XCF、Aseprite、OpenRaster、Krita、Procreate、Sketch、Adobe XD、Figma、CorelDRAW、Affinity、Paint.NET、Clip Studio、InDesign（后面这些取文件里存好的预览图） |
| 相机与 HDR | 三十多种相机原片、Radiance HDR、PFM、OpenEXR |
| 游戏与三维 | DDS、Valve 的 VTF、Blizzard 的 BLP、Quake II 的 WAL（要旁边有游戏的调色板）、KTX / KTX2、ASTC、PKM、PVR / CCZ、Basis Universal、Blender 的缩略图 |
| 影视与科学 | DPX、Cineon、FITS |
| 老格式 | PCX / DCX、SGI、Sun Raster、XBM、XPM、WBMP、XWD、PlayStation 的 TIM、MSP、MacPaint、PICT、Amiga 的 IFF、柯达 Photo CD、Autodesk 的 FLI / FLC 动画 |
| 压缩包 | ZIP / CBZ、RAR / CBR、7z / CB7、TAR（含 gzip、xz、zstd 压缩的），里面的图像像翻文件夹一样翻 |

每种格式读到什么程度、有哪些取舍，见[使用说明的“支持的格式”](docs/usage.md#12-支持的格式)与[已知的限制](docs/limitations.md)。

## 平台与验证程度

| 平台 | 验证到哪一步 |
| --- | --- |
| Windows | 主平台。自动化测试之外，还用脚本驱动真实的窗口检查过面板、按键、输入法输入、剪贴板、改名、设置、默认程序登记等。没有人长期日常使用过，拖动与缩放的“手感”还待检验；实验性的一键设为默认，校验算法对照过系统自己写下的值，但系统是否采纳新写进去的值，没有在多个 Windows 版本上实际检验过。 |
| Linux | CI 上编译、跑全部测试，并在虚拟显示器里启动、检查窗口、登记与撤销默认程序（x86_64 与 ARM64 各有一台自托管的机器，每次推送都跑）；另在 WSLg 里试过窗口、剪贴板、文字输入。X11 与 Wayland 都能编译，真实桌面上的使用不充分。 |
| macOS | CI 在一台真实的 Mac 上编译、静态检查、跑全部测试，再打出 `Pikna.app` 并检查它的结构（Info.plist、图标、签名，包里的程序能转一张图）；但**没有人在上面实际用过图形界面**：窗口、访达与 Dock 打开文件、“打开方式”里选 Pikna，都没有试过，也没有驱动窗口的冒烟测试。只有 Apple 芯片的一份，没有开发者证书与公证。 |

设为壁纸没有在任何平台上实际设过（命令与路径由单元测试核对）；打印在 Windows 上确认了向导会打开，Linux 与 macOS 没有试过。

没做到的、做得有取舍的地方，集中写在[已知的限制](docs/limitations.md)里。

## 文档

从[文档首页](docs/README.md)读起，它按你的情况指路；文档也有[英文版](docs/en/README.md)。

| 文档 | 内容 |
| --- | --- |
| [五分钟上手](docs/quickstart.md) | 第一次用：打开、翻页、缩放、挑图、编辑、转换，带截图 |
| [安装指南](docs/install.md) | 下载或编译、系统依赖、设成默认看图软件、卸载 |
| [常用场景](docs/howto.md) | 按“我想做什么”找办法：转格式、压缩体积、批量改名、识别文字…… |
| [使用说明](docs/usage.md) | 全部功能、按键表、命令行、设置、支持的格式 |
| [疑难解答](docs/troubleshooting.md) | 打不开、不灵了、报错了怎么办，怎样提一份有用的问题报告 |
| [隐私与安全](docs/privacy.md) | 它会碰哪些东西、怎么对待不可信的文件 |
| [体积](docs/size.md) | 为什么是这个大小、每个格式花多少、怎么裁剪 |
| [质量与稳健性](docs/quality.md) | 测试、模糊测试、内存、隔离 |
| [已知的限制](docs/limitations.md) | 没做到的与有取舍的 |
| [路线图](docs/roadmap.md) | 接下来做什么、0.1.0 的发布门槛、待拍板的事 |
| [参与贡献](CONTRIBUTING.zh-CN.md) | 开发环境、代码规范、提交与 Pull Request |

## 参与贡献

欢迎一起把 Pikna 做好，不一定要写代码：

- **在自己的电脑上用一用**：macOS 与 Linux 桌面最缺这个，哪里卡、哪里别扭，告诉我们就是帮大忙。
- **给出样本**：各种格式的真实文件（版权要清楚），是检验解码器的最好材料。
- **改文档**：哪里看不懂、写错了，直接改。
- **修缺陷、加功能**：认领一个 [Issue](https://github.com/wenmin92/pikna/issues)，或者先在[讨论区](https://github.com/wenmin92/pikna/discussions)聊聊你的想法。

开发环境、构建与测试命令、代码规范、提交约定、怎么添加一种新格式，都在 **[参与贡献](CONTRIBUTING.zh-CN.md)** 里。

## 交流与反馈

- **提问与求助**：[讨论区的“Q&A”](https://github.com/wenmin92/pikna/discussions/categories/q-a)。
- **想法与建议**：[讨论区的“Ideas”](https://github.com/wenmin92/pikna/discussions/categories/ideas)。
- **展示你的用法**：[讨论区的“Show and tell”](https://github.com/wenmin92/pikna/discussions/categories/show-and-tell)。
- **报告缺陷、请求功能**：用 [Issues](https://github.com/wenmin92/pikna/issues/new/choose) 里的模板。打不开的文件，请附上能复现的样本。

Issue、合并请求与讨论区，用中文或英文写都可以。

## 许可

Pikna 自己写的部分以 [MPL-2.0](LICENSE) 许可发布。`vendor/` 下的是第三方代码的修补版，各自保留原来的许可证；链进成品的第三方库的许可证列在随成品发布的 `THIRD-PARTY-NOTICES.txt` 里。
