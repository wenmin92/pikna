# 体积

Pikna 想小，但**功能优先**：设计师与图形工作者要用的格式（矢量图、PDF、OpenEXR 之类）值得多花一点体积。所以它不追求“绝对最小”，而是做到两点：每一块体积都有交代；用不上的格式可以在构建时裁掉。

- [现在多大](#现在多大)
- [为什么是这个大小](#为什么是这个大小)
- [每个格式花多少](#每个格式花多少)
- [怎么得到更小的成品](#怎么得到更小的成品)
- [体积门](#体积门)
- [为什么各平台不一样大](#为什么各平台不一样大)
- [试过的省法](#试过的省法)

## 现在多大

| 平台 | 文件 | 大小 | 预算 |
| --- | --- | --- | --- |
| Windows x86_64 | `pikna.exe` | 11.63 MiB | 12 MiB |
| Windows 终端入口 | `pikna.com` | 323 KiB | 400 KB |
| Linux x86_64 | `pikna` | 13.97 MiB | 14.5 MiB |
| Linux ARM64 | `pikna` | 11.52 MiB | 14.5 MiB |
| macOS（Apple 芯片） | `pikna` | 9.03 MiB | 9.5 MiB |

表里的数字都是 CI 的体积门量到的（取自 2026-12-16 提交 `afaa752` 那次运行，已经含英文界面）。各平台离预算还有多远：Windows 0.37 MiB，Linux x86_64 0.53 MiB（预算已抬），Linux ARM64 2.98 MiB，macOS 0.47 MiB。从 `ec8881e` 到 `0b41cda` 这一批（键位预设底座与 Alt+左键拖动移窗口）：Windows 多 1,536 字节（12,180,992 变成 12,182,528），Linux x86_64 多 2,112（14,633,656 变成 14,635,768，余量落到 44,296 字节），ARM64 多 2,048，macOS 没变（9,463,872 逐字节相同）。从 `ffff4aa` 到 `ec8881e` 这一批（并排对比）：Windows 多 18,432 字节（12,162,560 变成 12,180,992），Linux x86_64 多 21,728，ARM64 多 17,056，macOS 多 16,576。从 `0b41cda` 到 `dc0b62b` 这一批（首启键位预设一问）：Windows 多 10,240 字节（12,182,528 变成 12,192,768），Linux x86_64 多 8,160（14,635,768 变成 14,643,928），ARM64 多 7,680，macOS 多 48。这一批把 Linux 预算抬到了 14.5 MiB：抬的当晚本地量出 +53,248 字节、以为必顶门，CI 实测却只有十分之一——**教训：本地构建没做源码路径重映射（约 18 KB），本地数与 CI 数不能混着比**；余量留给切片 5 的浮动顶条（中等件）。从 `dc0b62b` 到 `880b232` 这一批（设置窗口的键位预设下拉，预设升为正规设置）：Windows 少 512 字节（12,192,768 变成 12,192,256），Linux x86_64 多 256（14,643,928 变成 14,644,184，余量 560,168 字节），ARM64 多 576，macOS 多 32——拆掉的 `keys.preset` 特殊机关与新增的设置接线大体相抵。从 `880b232` 到 `afaa752` 这一批（窗口控制并入工具栏：最小化钮、全屏挪进右端聚簇、条身拖动把手）：Windows 多 1,024 字节（12,192,256 变成 12,193,280），Linux x86_64 多 1,280（14,644,184 变成 14,645,464，余量 558,888 字节），ARM64 多 640，macOS 没变（9,463,904 逐字节相同——第二次零增长：多一个命令与一个图标，抵不过对齐噪声）。从 `afaa752` 到 `bb111b9` 这一批（检查更新：菜单与命令面板开 Releases 页）：Windows 多 512 字节（12,193,280 变成 12,193,792，余量 389,120 字节），Linux x86_64 多 704（14,645,464 变成 14,646,168，余量 558,184 字节），macOS 第三次零增长（9,463,904 逐字节相同）；ARM64 量到 12,084,496，上一次运行的日志取不到、差值待下批补。见[路线图](roadmap.md)里的“体积口径”。从 `3e1bfc6` 到 `569958a` 这一批（箭头标注的预览与落笔统一几何，另有两个纯文档提交）：Windows 逐字节没变（12,212,224），Linux x86_64 多 64（14,662,232 变成 14,662,296，余量 542,056 字节），ARM64 多 32（12,098,192 变成 12,098,224），macOS 少 16（9,480,512 变成 9,480,496，余量 480,976 字节）——预览画法换个几何，对齐噪声都算不上。从 `9ec8d0f` 到 `3e1bfc6` 这一批（打开管线异步化：列目录进后台线程，网络盘不再冻结窗口，Issue #63）：Windows 多 3,584 字节（12,208,640 变成 12,212,224，余量 370,688 字节），Linux x86_64 多 4,864（14,657,368 变成 14,662,232，余量 542,120 字节），ARM64 多 4,448（12,093,744 变成 12,098,192），macOS 多 32（9,480,480 变成 9,480,512，余量 480,960 字节——又贴近零增长：这一批主要是既有逻辑的搬家，探测线程、票据失效与过渡闪现加起来的真代码不多）；无新依赖。从 `bb111b9` 到 `9ec8d0f` 这一批（检查更新改程序内联：请系统 curl 查 GitHub 并比对版本）：Windows 多 14,848 字节（12,193,792 变成 12,208,640，余量 374,272 字节），Linux x86_64 多 11,200（14,646,168 变成 14,657,368，余量 546,984 字节），ARM64 多 9,248（12,084,496 变成 12,093,744），macOS 多 16,576（9,463,904 变成 9,480,480，余量 480,992 字节——三连零增长终结：curl 编排、模态提问与版本比较都是真代码）；无新依赖，TLS 未进成品。从 `11e74df` 到 `ffff4aa` 那一批（缩略图角标、缩略图落盘缓存）：Windows 多 26,624 字节（12,135,936 变成 12,162,560），Linux x86_64 多 32,592，ARM64 多 23,016，macOS 多 33,248。macOS 的预算在这一批里从 9 MiB 抬到 9.5 MiB（与落盘缓存同一个提交）：抬之前角标落完它的余量只剩 6,624 字节，按 Issue #30 的口径给平台噪声留余地，而不是从功能上削字节。从 `3a21dce` 到 `11e74df` 那一批（主题与浅色主题、画廊多选与批量操作、撤销删除）：Windows 多了 245,760 字节（11,890,176 变成 12,135,936），Linux x86_64 多 264,920，ARM64 多 207,520，macOS 多 182,576。Linux 的两份是用 zig 钉在 glibc 2.28 编的（Issue #14）：改用 zig 的那一批提交里，x86_64 从 14,289,624 字节变成 14,312,592 字节，ARM64 从 11,811,952 字节变成 11,823,816 字节，这里面也有同一批提交本身的增量（同一批里 Windows 多了 3,072 字节）；单独量 zig 的代价，一次试验里是多 25 KiB。再往后到 `3a21dce`（Windows 上改用系统的文字光栅化器画字、右键菜单收紧、缺 X 库时说出该装哪几个包）：Windows 多了 9,216 字节（11,880,960 变成 11,890,176），Linux x86_64 多了 1,824 字节，ARM64 多了 1,536 字节，macOS 没变。Linux 的预算（14 MiB）是照 x86_64 定的：它先是超出了旧预算（13 MiB）约 28 KB，所以抬了一档；ARM64 的成品小两 MiB 多。

**英文界面花了多少**（Issue #7～#9，上表已经包含它；这一段是本机 Windows 量的，办法同体积门）：`pikna.exe` 从 11.13 MiB 变成 11.27 MiB，多 140 KiB，其中英文语言包（量的时候是 2,473 条，压缩后）占 54.3 KiB，其余是调用处取字的代码；现在语言包有 2,530 条，压缩后 55.6 KiB。第一次用英文才解压，中文界面不碰语言包。`pikna.com` 多出的约 4 KiB 是它自带的中英文两套提示（它不用语言包）。再多加一种界面语言，要再加约 56 KiB。

“预算”是[体积门](#体积门)的上限，不是目标。成品都是一个文件：不需要安装程序，也不带数据文件（界面文字用系统字体）；Windows 与 macOS 上不用另装运行库，Linux 上要用桌面系统本来就有的键盘库与窗口库（最小化安装的系统可能没有，见[安装](install.md)）。Windows 上另有一个只做终端入口的小程序 `pikna.com`，原因见[已知的限制](limitations.md#终端与脚本windows)。

## 为什么是这个大小

最初的目标是 4 MiB 以内，当时是硬指标。后来改成“尽量控制，功能优先”：想让看图软件对设计师与图形工作者也够用，就得带上矢量图、PDF、OpenEXR 这类格式，它们的解码器本身就不小，硬卡 4 MiB 只能把它们统统砍掉。预算随之一档档抬高，每一次的理由见[体积门](#体积门)。

体积大体分三块：

- **骨架，约 2.1 MiB**：窗口与界面（自己绘制，不依赖界面框架）、PNG 与 JPEG 的解码与编码、编辑与滤镜、批量转换、ZIP 与 TAR 压缩包、EXIF 读写。构建时一个格式都不选，得到的就是它（见[怎么得到更小的成品](#怎么得到更小的成品)）。
- **几个大块**：PDF、SVG、JPEG XL、OpenEXR 四样，是完整版的大头：在完整版里去掉它们，各省 3.60、1.71、0.93、0.48 MiB。单独加在最小版上还要更多（PDF 要 4.07 MiB，SVG 连文字要 2.05 MiB），因为它们与别的格式共用一部分代码。
- **一大批小块**：每种格式十几到几百 KiB，主要是图像库与自己写的解码器。

HEIC 与 AVIF 不占这里的体积：它们交给系统的解码器（Windows 的 WIC、Linux 的 libheif、macOS 的 ImageIO），Windows 上系统认得的别的格式（比如 JPEG XR）也一样。

## 每个格式花多少

下表由 [`tools/size-matrix.ps1`](../tools/size-matrix.ps1) 量出：每一行是一次独立的发布构建（fat LTO），在最小版（只有 PNG 与 JPEG，2.09 MiB）上只打开这一个特性，看成品多出多少。Windows，GNU 工具链。这些构建不重映射源码路径，成品比体积门量的大一些（这台机器上完整版大 52 KiB，路径越长差得越多），要看的是行与行之间的差。两张表量于 11 月下旬，之后又加了几项功能，完整版已经比下面写的 10.58 MiB 大；行与行之间的差不受影响。

| 特性 | 里面有什么 | 多出 | 备注 |
| --- | --- | --- | --- |
| `pdf` | PDF，以及 PDF 兼容的 Illustrator AI | 4.07 MiB | 最大的一块 |
| `svg-text` | SVG 里的文字（排版、字体表、系统字体） | 2.05 MiB | 含下一行的 `svg`；文字本身净多 0.95 MiB |
| `svg` | SVG / SVGZ 矢量图（画不出 `<text>`） | 1.10 MiB | |
| `jxl` | JPEG XL | 967 KiB | |
| `exr` | OpenEXR | 499 KiB | |
| `eps` | EPS 与 PostScript 型的老 AI（只取预览） | 267 KiB | 含 `tiff`；自己净多 7 KiB |
| `tiff` | TIFF（多页、调色板、LZW、Deflate、JPEG、传真压缩） | 260 KiB | |
| `ktx` | KTX、KTX2、ASTC、PKM、PVR、CCZ、Basis Universal | 237 KiB | 含 `dds` 与 `zstd`；自己净多 113 KiB |
| `jp2` | JPEG 2000 | 237 KiB | |
| `projects` | 设计软件工程文件的预览（Krita、Procreate、Sketch、Clip Studio 等） | 179 KiB | 含 `legacy`；自己净多 32 KiB |
| `webp` | WebP（含动图） | 148 KiB | |
| `legacy` | BMP、ICO、CUR、TGA、PNM、QOI、ICNS、ANI | 147 KiB | |
| `blend` | Blender 的缩略图 | 114 KiB | 含 `zstd`；自己净多 43 KiB |
| `retro` | PCX、SGI、Sun Raster、XBM、XPM、XWD、TIM、MSP、MacPaint、Amiga IFF、PICT、Photo CD、FLIC、Quake II WAL 等老格式 | 92 KiB | |
| `rar` | RAR / CBR | 82.5 KiB | |
| `xcf` | GIMP 的 XCF，连同笔刷与图案 | 71 KiB | 自己把图层叠出来 |
| `zstd` | Zstandard 解压 | 70.5 KiB | `.tar.zst`、Blender、KTX2 共用 |
| `sevenz` | 7z / CB7、`.tar.xz` | 67.5 KiB | |
| `metafile` | EMF / WMF 图元文件 | 66 KiB | 只有 Windows 上画得出；含在别的进程里渲染的机制，SVG 与 PDF 也用它 |
| `dds` | DDS，连同 Valve 的 VTF 与 Blizzard 的 BLP | 54 KiB | |
| `gif` | GIF（含动图） | 38.5 KiB | |
| `aseprite` | Aseprite | 33.5 KiB | |
| `fits` | FITS 天文图像 | 20.5 KiB | |
| `hdr` | Radiance HDR 与 PFM | 18 KiB | |
| `psd` | Photoshop 的 PSD / PSB | 17 KiB | |
| `raw` | 相机原片（取内嵌的预览） | 14 KiB | |
| `film` | DPX 与 Cineon | 11 KiB | |

单项相加会比完整版大，因为格式之间共用代码。更接近实情的是反过来量：在完整版（10.58 MiB，同样没有重映射）里去掉一项，少多少。

| 去掉 | 少 | 备注 |
| --- | --- | --- |
| `pdf` | 3.60 MiB | 完整版剩 6.98 MiB |
| `svg`（连带 `svg-text`） | 1.71 MiB | 比单独量的 2.05 MiB 少：PDF 等别的格式与它共用一部分代码 |
| `svg-text` | 762 KiB | 只去掉 SVG 里的文字，SVG 本身留着 |
| `jxl` | 957 KiB | |
| `exr` | 493 KiB | |
| `jp2` | 14 KiB | 几乎不省：PDF 里内嵌的 JPEG 2000 图像用的是同一个解码器 |

四个大块（PDF、SVG、JPEG XL、OpenEXR）在完整版里合起来是 6.72 MiB，约占完整版的六成多。

## 怎么得到更小的成品

每个格式是一个 Cargo 特性（名字见上表，全部列在 [`crates/pikna/Cargo.toml`](../crates/pikna/Cargo.toml)），默认全开。要裁剪，关掉默认，再挑要的：

```text
# 最小：只有 PNG 与 JPEG（Windows 上约 2.1 MiB）
cargo build --release --no-default-features

# 常见格式：再加 GIF、WebP、BMP/ICO/TGA 之类、TIFF（约 2.7 MiB）
cargo build --release --no-default-features --features "gif,webp,legacy,tiff"

# 完整版去掉 PDF（约 6.9 MiB）
cargo build --release --no-default-features --features "gif,webp,legacy,tiff,jxl,psd,hdr,dds,jp2,svg,svg-text,eps,projects,exr,film,fits,retro,raw,metafile,xcf,aseprite,blend,ktx,zstd,rar,sevenz,shaping"
```

Cargo 没有“默认里去掉某几项”的写法，所以第三条是把默认的特性列出来、删掉不要的。默认的全部特性是：`gif`、`webp`、`legacy`、`tiff`、`jxl`、`psd`、`hdr`、`dds`、`jp2`、`svg`、`svg-text`、`pdf`、`eps`、`projects`、`exr`、`film`、`fits`、`retro`、`raw`、`metafile`、`xcf`、`aseprite`、`blend`、`ktx`、`zstd`、`rar`、`sevenz`、`shaping`。

裁掉的格式，Pikna 就当不认识：打开它们得到“无法识别的图像格式”。HEIC 与 AVIF 这类走系统解码器的不受影响，界面、编辑、转换也都在。

体积门用的那种发布版（源码路径重映射：panic 信息里带着每个依赖的源码路径，不重映射的话成品里就嵌着构建者的家目录，还要大几十 KB），用 `powershell -ExecutionPolicy Bypass -File tools/size-gate.ps1` 构建，它也会把结果和预算比一比。

Pikna 没有运行时的插件机制：格式是编译时选的，没选的不进成品，也就没有任何运行时的代价。

## 体积门

CI 每次推送都在三个平台上构建发布版并量一遍，超出预算就失败。预算写在 [`tools/size-gate.ps1`](../tools/size-gate.ps1) 里，现在是：

| 平台 | 预算 |
| --- | --- |
| Windows | 12 MiB |
| Linux | 14 MiB |
| macOS | 9.5 MiB |
| `pikna.com` | 400 KB |

它是绊线，不是目标：作用是让每一次增长都是有意识的决定。一个功能需要更多空间时，在同一个提交里抬高预算，并在提交信息里写明量到的代价与换来了什么。抬过的几次（每组数字依次是 Windows、Linux 的预算）：

- 4 MiB（最初的硬指标）→ 6、8 MiB：SVG；同时体积从硬指标改成软目标。
- → 10、12 MiB：PDF 与 AI（Windows 上 5.85 → 9.29 MiB，多 3.45 MiB）。
- → 11、13 MiB：OpenEXR（Windows 上 9.44 → 9.90 MiB，多 0.46 MiB；原来的预算只剩 0.10 MiB）。
- macOS 单独定为 9 MiB：CI 第一次量它时是 7.68 MiB，和另两个平台一样留了约 1.3 MiB 的余地。
- → 12、14 MiB：设置面板、编辑视图、文字识别、一键默认与贴图一起（Windows 上 10.52 → 10.77 MiB，多 0.25 MiB，只剩 0.23 MiB；Linux x86_64 本机量 12.79 → 13.03 MiB，超了旧预算 28 KB）。接下来的逐字选字与贴图补全还要用空间，门已经红了或几乎红了，只会挡路。
- macOS 9 → 9.5 MiB：缩略图落盘缓存（#28 切片 2，Windows 上量多 23,552 字节；macOS 在缩略图角标之后只剩 23 KiB 余地，同一份代码到了 macOS 门就红）。按 #30 的口径抬：给平台噪声留余地，而不是从功能上削字节。

## 为什么各平台不一样大

同样的代码，Linux 的可执行文件天生比 Windows 的大 2 MiB 以上：

- ELF 的栈展开信息（`.eh_frame` 等）约 0.8 MiB，PE 的只有约 0.25 MiB。
- 位置无关代码的重定位表约 0.25 MiB，PE 的紧凑得多。
- Linux 同时带 X11 与 Wayland 两套窗口后端（库在运行时才加载，不依赖装了哪个），又多约 0.5 MiB。

macOS 最小：HEIC 与 AVIF 走系统的 ImageIO，也没有两套窗口后端。所以三个平台各有自己的预算，免得一个平台的余地掩盖另一个平台的增长。

## 试过的省法

发布版的配置在根目录的 [`Cargo.toml`](../Cargo.toml)：`opt-level = "z"`、fat LTO、单个代码生成单元、`strip`。其余的取舍都写在那里的注释里，摘几条：

- 热点库按速度优化，其余仍按体积：像素运算、常见格式的解码、SVG 与 PDF 的栅格化、LZMA、JPEG 2000 与 OpenEXR。实测解码快 2 到 3 倍、SVG 与 PDF 的栅格化快 3 倍上下，合起来多约 0.6 MiB；“打开图片要好几秒”的根子在这里。JPEG XL 也试过：快约 27%，却要多 0.5 MiB，而这种文件远比 JPEG、PNG 少见，所以没改。
- `panic = "abort"` 能省约 350 KB，但不用：第三方解码库遇到损坏的文件偶尔会 panic，现在的做法是让这一个文件打不开，改成 abort 就变成预读到一张坏图整个程序退出。
- `opt-level = "s"` 比 `"z"` 大约 270 KB；把日志宏编译掉只省 1 KB。都不值得。
- 第三方库用 `vendor/` 里的精简版：JPEG XL 去掉附加盒子与 JPEG 重建（约 250 KB），Basis Universal 去掉转成各种 GPU 格式的那部分（约 0.9 MiB），改了什么写在各自的 `README.md` 里。
- 依赖尽量 `default-features = false`，只开用得上的特性。

给 Pikna 加一种新格式时：在 `tools/size-matrix.ps1` 里加一行，把量到的代价写进上面的表与提交信息，见[参与贡献](../CONTRIBUTING.zh-CN.md#添加一种图像格式)。
