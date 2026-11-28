# Pikna

小巧、快、手感直接的看图软件，同时是一个格式转换器。Windows、Linux、macOS 都能用；一个可执行文件，免安装（Windows 上不需要装任何运行库）。

> 状态：0.0.1，开发中，还没有发布正式版本，仓库暂时保持私有。

Pikna 的灵感来自 Windows 上的免费看图软件 Vieas：窗口小、启动快、整个窗口都是画面，右键、滚轮、拖动就能做完大多数事。Pikna 想把这种手感带到更多系统上，再补上它没有的东西：HEIC、AVIF、JPEG XL、相机原片、动图这些较新的格式，以及色彩管理。它是独立重写的，与 Vieas 及其作者没有关系。

## 目标

- **小**（尽量控制，但功能优先）：一个可执行文件，Windows 版现在 10.42 MiB；Linux 的 x86_64 版天生更大（栈展开信息与重定位表更占地方，又带了 X11 与 Wayland 两套窗口后端），现在是 12.70 MiB（CI 里量的 arm64 版是 10.51 MiB）；macOS（Apple 芯片）最小，是 8.03 MiB（HEIF 与 AVIF 走系统自带的 ImageIO，也没有两套窗口后端）。最初定的 4 MiB 上限后来放宽了：设计师与图形工作者要用的格式（矢量图、PDF、OpenEXR 之类）值得多花体积——SVG 约 +1.7 MiB，PDF 与 AI 约 +3.6 MiB（这是在完整版里关掉它量出的差；两者共用一部分代码，只带 SVG 的话它约 +2.2 MiB），OpenEXR 约 +0.5 MiB，DDS 的 BC6H 约 +9 KB，EPS 的预览约 +5.5 KB，设计软件工程文件（Clip Studio、Krita 之类）的预览约 +30 KB，EMF/WMF 图元文件约 +22 KB（Windows；它借系统自带的 GDI+ 画，所以几乎不占体积），GIMP 的 XCF（自己把图层叠出来）约 +58 KB，Aseprite 约 +31 KB，Blender 的缩略图约 +94 KB（含 zstd 解压），KTX 与 KTX2 贴图约 +46 KB（zstd 解压与 Blender 共用，单独开 KTX 要连它一起算，约 +110 KB），DPX 与 Cineon 约 +12 KB，DCX、GIMP 的笔刷与图案（GBR、PAT）、Valve 的 VTF 三样加起来约 +16 KB，Blizzard 的 BLP 约 +8 KB，XWD、TIM、MSP 与 MacPaint 四样加起来让两个版本分别多了 0.01 与 0.02 MiB（取整后的差），Amiga 的 IFF（含 HAM 与 EHB）Windows 版约 +8.5 KB、Linux 版约 +10 KB，FITS 天文图像 Windows 版约 +20.5 KB、Linux 版约 +25.6 KB，PVR 与 CCZ 贴图（含 PVRTC 的自写解码）Windows 版约 +16.5 KB、Linux 版约 +17.3 KB，Mac 的 PICT（里面的 QuickTime JPEG 与 PNG 借现成的解码器）Windows 版约 +24.5 KB、Linux 版约 +27.0 KB，柯达的 Photo CD（自写）Windows 版约 +10.5 KB、Linux 版约 +13.3 KB，Basis Universal（ETC1S 与 UASTC 的转码器，是上游纯 Rust 移植的精简版，去掉了转成各种 GPU 格式的那部分）Windows 版约 +38.5 KB、Linux 版约 +42.2 KB、macOS 版约 +32.4 KB。CI 里的体积门不是目标而是绊线（Windows 11 MiB、Linux 13 MiB、macOS 9 MiB），超出就失败，逼着每一次增长都是有意识的决定；重量级的解码器各是一个可选的 Cargo 特性，`tools/size-matrix.ps1` 量得出每个值多少。
- **快**：解码全在后台线程，翻页时先留着旧图、新图好了再换；相邻的图提前解码；缩放、滤镜这类像素热循环单独按速度优化。
- **灵活**：每个按键、鼠标动作、滚轮都能重新绑定，还有 8 个外部工具槽；设置有窗口、命令行、配置文件三条路，改的是同一份文件。
- **强**：格式多、能编辑、能无损保存 JPEG、能批量转换。

## 现在能做什么

- **看图**：滚轮缩放（以指针为中心）、拖动、适应窗口、全屏、幻灯片、动画的暂停与逐帧（多页的 TIFF、PDF 按页翻）、导航小窗、窗口置顶、多显示器。窗口没有标题栏，工具栏平时不显示，指针碰到顶边才出来。
- **格式**：PNG（含 APNG）、JPEG（含立体照片的 MPO，只显示主图）、GIF、WebP、BMP/ICO/CUR/ANI/ICNS/TGA/PNM/QOI、TIFF（含调色板与多页）、JPEG XL、JPEG 2000、SVG/SVGZ 矢量图、PDF（含 PDF 兼容的 Illustrator AI 文件）与 EMF/WMF 图元文件（含压缩的 EMZ、WMZ；借系统自带的 GDI+ 画，仅 Windows）都渲染成位图再显示、EPS 与设计软件的工程文件（OpenRaster、Krita、Procreate、Sketch、Adobe XD、Figma、CorelDRAW、Affinity、Paint.NET、Clip Studio、InDesign，都只显示文件里存好的预览图）、Photoshop 的 PSD/PSB（含模板 PSDT 与 PhotoDeluxe 的 PDD；读合成图）、GIMP 的 XCF（含 XCFGZ；另认 GIMP 的笔刷 GBR 与图案 PAT；文件里没有合成好的图，自己把图层叠出来，逐像素对照过 GIMP 3.2.8）、Aseprite 的 ASE/ASEPRITE（像素画，同样自己叠图层，多帧当动画；与 Aseprite 导出的画面逐像素一致）、Blender 的 BLEND（场景画不出来，只取文件开头存好的缩略图；gzip 与 zstd 压缩的也认，只解开头一小段）、Radiance HDR 与 PFM、OpenEXR、DPX 与 Cineon（电影行业的静帧）、FITS（天文图像，数值范围很宽，自动拉伸亮度后显示）、DDS 贴图、Valve 的 VTF 贴图（Source 引擎的游戏用）与 Blizzard 的 BLP 贴图（魔兽争霸 III 与魔兽世界用）、KTX/KTX2 贴图与单个文件的 ASTC、PKM、PVR（含 cocos2d 的 CCZ 压缩）贴图（BC、ETC2、EAC、ASTC、PVRTC 与各种未压缩的像素格式；PVRTC2 不支持）、Basis Universal 的 `.basis` 与 KTX2 里的 ETC1S、UASTC 贴图（转码成 RGBA 显示，逐字节对照过官方转码器）、PCX（含多页的 DCX）/SGI/Sun Raster/XBM/XPM/WBMP、X 窗口的 XWD 截图、PlayStation 的 TIM 贴图、Windows 1.x 与 2.x 的 MSP、经典 Mac 的 MacPaint 与 PICT（PICT 只画里面的位图，矢量绘图指令不画）、Amiga 的 IFF（含 HAM 与 EHB）、柯达的 Photo CD（PCD，取文件里最大的一份清晰度）这些老格式、三十多种相机原片、HEIC/AVIF（走系统的解码器）、JPEG XR（仅 Windows）。带 ICC 配置文件的图统一换算到 sRGB 再显示。
- **压缩包**：直接打开 ZIP/CBZ、RAR/CBR、7z/CB7、TAR（含 gzip、xz 与 zstd 压缩的），里面的图像和文件夹里的一样翻页、预读。
- **详细信息**：EXIF、XMP、IPTC、厂商 MakerNote（Canon、Nikon、Fujifilm、Panasonic、Sony、Olympus）、GPS、PNG 文字块与 JPEG 注释、RGB 直方图与颜色数。
- **编辑**：旋转（含任意角度）、翻转、裁剪、缩放、扩展画布、色彩校正、模糊、锐化、降噪、柔焦、油画、扩散、马赛克、色调分离、颜色滤镜、替换颜色、黑白、棕褐色、反色、均衡化、浮雕、提取边缘；带撤销与重做，调参数时实时预览。
- **保存与转换**：保存成 PNG、JPEG、WebP（无损）、GIF、TIFF、BMP，面板里直接看到压缩后的样子与真实的文件大小；JPEG 的旋转与翻转直接在 DCT 系数上做，**不重新压缩，画质零损失**；批量转换整个文件夹；命令行 `pikna convert` 做同样的事。
- **其他**：复制图像或文件、从剪贴板打开、设为壁纸、打印、重命名、删除（进回收站）、登记为默认看图软件（Windows 与 Linux）。

逐项的用法见 **[使用说明](docs/usage.md)**。

## 快速上手

Pikna 目前没有发布包。CI 每次构建都会产出 Windows 与 Linux 的成品（Actions 页面里的 artifacts，同一个压缩包里带着许可证与第三方声明），或者自己编译，见下一节。然后：

```text
pikna 照片.jpg                     看图；同一文件夹里的其他图用方向键翻页
pikna 相册.zip                     直接看压缩包里的图
pikna convert 照片.png -o 照片.jpg -q 85
pikna convert 相册\ -o 小图\ --fit 1920 -f jpg --strip
pikna convert 报告.pdf -o 页面\ --page all -f png      PDF 的每一页转成一个文件（报告-1.png ……）
pikna keys                         列出每个命令现在绑着的按键与鼠标动作
pikna config set view.background "#202020"
pikna register                     登记为默认看图软件（Windows、Linux）
pikna --help
```

在窗口里：拖动图像移动窗口，右键拖动滚动图像，滚轮缩放，中键在“适应窗口”与“实际大小”之间切换，右键弹出菜单（里面有全部命令与它们的快捷键），`Esc` 或双击退出，`E` 看详细信息，`Ctrl+S` 另存为，`T` 批量转换，`F5` 幻灯片。完整的按键表见使用说明。

## 构建

只需要 Rust（1.92 或更新）：

```text
cargo build --release
```

成品在 `target/release/`。Linux 不需要安装任何开发包：窗口系统与键盘的库是运行时才加载的。Windows 上 CI 与体积门槛用的是 GNU 工具链（`x86_64-pc-windows-gnu`，需要 MinGW-w64 的 `gcc` 与 `windres`），成品只依赖系统自带的 DLL；MSVC 工具链没有验证过。

按特性可以裁掉不需要的格式，默认全开：`gif`、`webp`、`legacy`（BMP/ICO/CUR/ANI/ICNS/TGA/PNM/QOI）、`tiff`、`jxl`、`psd`、`hdr`（HDR 与 PFM）、`dds`（DDS、Valve 的 VTF 与 Blizzard 的 BLP）、`jp2`（JPEG 2000）、`svg`（SVG；`svg-text` 再加上里面的文字）、`pdf`（PDF 与 AI）、`eps`（EPS 的预览图，依赖 `tiff`）、`metafile`（EMF/WMF/EMZ/WMZ，只在 Windows 上起作用）、`projects`（设计软件工程文件的预览图，依赖 `legacy`）、`exr`（OpenEXR）、`film`（DPX 与 Cineon）、`fits`（FITS 天文图像）、`retro`（PCX/DCX/SGI/Sun Raster/XBM/XPM/WBMP/XWD/TIM/MSP/MacPaint/IFF/PICT/PCD）、`xcf`（GIMP 的 XCF 与 XCFGZ，以及笔刷 GBR、图案 PAT）、`aseprite`（Aseprite 的 ASE 与 ASEPRITE）、`blend`（Blender 的 BLEND 缩略图，含 gzip 与 zstd 压缩的）、`ktx`（KTX、KTX2，里面的 Basis Universal 与单独的 `.basis`，以及单个文件的 ASTC、PKM、PVR 贴图，依赖 `dds`）、`zstd`（Zstandard 解压，`blend` 与 `ktx` 要用它，`.tar.zst` 压缩包也靠它）、`raw`、`rar`、`sevenz`。

运行时的系统依赖：

- **Linux**：键盘库 `libxkbcommon`（X11 桌面再加 `libxkbcommon-x11`）；界面文字用系统字体，要显示中文得装一款支持中文的字体；HEIC/AVIF 需要 `libheif` 和 HEVC、AV1 的解码插件；剪贴板靠 `wl-copy` 或 `xclip`。
- **Windows**：HEIC 要在微软商店装“HEIF 图像扩展”和“HEVC 视频扩展”，AVIF 要装“HEIF 图像扩展”和“AV1 视频扩展”；缺什么，打开失败的提示里会写明。
- **macOS**：HEIC/AVIF 由系统的 ImageIO 解码，不用另外装。

## 平台与验证程度

| 平台 | 验证到哪一步 |
| --- | --- |
| Windows | 开发与测试的主平台。除了自动化测试，还用脚本驱动真实的窗口，检查过面板、按键、输入法输入、剪贴板、改名、设置、默认程序登记等。没有人长期日常使用过，拖动与缩放的“手感”还待检验 |
| Linux | CI（Ubuntu）上编译、静态检查、全部测试，并在虚拟显示器（Xvfb）里启动、检查窗口、登记与撤销默认程序；另在 WSLg 里试过窗口、剪贴板、文字输入。X11 与 Wayland 都能编译，真实桌面上的使用不充分 |
| macOS | 只在 CI 的虚拟机上编译、静态检查与跑过测试；**没有在真机上用过**。没有“登记为默认看图软件”（在访达里手动设置） |

设为壁纸没有在任何平台的真机上实际设过（命令与路径由单元测试核对）；打印在 Windows 上确认了向导会打开，Linux 与 macOS 没有试过。

## 质量

这是一个要打开各种来路不明的文件的程序，所以稳健性单独做了功夫：

- **自动化测试**：近两千个，Windows、Linux、macOS 三平台的 CI 每次推送都跑；另外有格式检查、静态检查（`clippy -D warnings`，含关掉全部可选特性的组合）、体积门、成品的冒烟测试（能启动、图标与版本信息在、登记与撤销在真实的注册表里来回一趟）、第三方许可证白名单检查。
- **模糊测试**：自带一个确定性的变异引擎（截断、翻位、拼接、插入格式关键字……），对每个解码器、压缩包读取器、无损 JPEG 读写器、EXIF/XMP/IPTC/MakerNote 解析器、配置文件、命令行与通配符、剪贴板数据都跑过，要求坏数据只返回错误：不 panic、不卡住、不吃掉不成比例的内存。它挖出并已修掉的有：详细信息面板文字里混进控制字符；WebP 元数据块头被改成 4 GiB，解码库就照着申请 4 GiB；JPEG 头里的尺寸造假（三个字节的损坏就让一份几十 KB 的文件占到 1.2 GiB）；通配符匹配的一个判断错误；改配置时自检的平方级慢路径；命令行转换缺少内存检查。用法与环境变量见 [`crates/pikna/src/fuzz.rs`](crates/pikna/src/fuzz.rs) 的开头。
- **内存**：打开、编辑、保存、转换每一步动手之前先估算要多少内存，和机器眼下可用的比，不够就如实说“内存不足”，而不是让进程被系统结束、连没保存的修改一起丢（Windows 与 Linux；macOS 读不到可用内存，没有这道检查）。
- **隔离**：解码库在坏数据上偶尔会 panic，每个把文件交给解码器的工作线程都有兜底，坏图只影响这一个文件，预读时遇到坏图也一样。SVG、PDF 与图元文件这类“要执行的描述”兜不住（几十 KB 的文件就能让渲染库递归到栈溢出、吃掉几十 GB 内存、算上几分钟；图元文件交给系统的 GDI+ 重放，系统的解析代码同样不该和界面同生共死），所以它们在 Pikna 自己的另一个进程里渲染：那个进程有内存上限与时限，出了事只是它没了，主进程收到一句原因，翻到别的图时没画完的也当场放弃；不读它们引用的任何外部文件，不执行脚本，内嵌的图片先量尺寸再解码；图元文件在交给系统之前，每条记录都先过一遍，只放行画图与改画图状态的，会读外部文件（色彩配置文件、嵌着的图元文件）、碰打印机与 OpenGL 的一概丢掉。
- **文档**：使用说明里的命令表、命令行帮助和设置表由程序生成，测试核对；程序改了、文档没跟着改，测试会失败。

## 已知的限制

- **Windows 的终端与脚本**：发布版的 `pikna.exe` 是图形程序（不然从资源管理器打开会闪一下黑窗口），cmd 与 PowerShell 不会等图形程序做完。所以成品里另附一个只有 324 KiB 的控制台程序 `pikna.com`，要和 `pikna.exe` 放在同一个文件夹：Windows 按 PATHEXT 的顺序找命令，`.com` 排在 `.exe` 前面，在终端里敲 `pikna` 先找到的是它。命令行用法（`convert`、`keys`、`config`、`--help` 等）它交给 `pikna.exe` 并等做完，输出、管道、重定向与退出码（`$LASTEXITCODE`、`%errorlevel%`）都照常；打开图片则让窗口自己去跑，提示符立刻回来。只有 `pikna.exe` 的话（从源码构建时，启动器要另外用 `cargo build --release -p pikna-com` 构建，把 `target/release/pikna-com.exe` 改名为 `pikna.com`），命令不会等结果，办法见使用说明。经 cmd 的 `start pikna 图片` 打开时，控制台窗口会一闪而过；直接写 `pikna 图片` 没有这个现象。
- **固实压缩包**：7z 与 RAR 常常是固实的，看靠后的一张得从头解压，几百 MiB 的包可能要等几十秒（界面不会卡住）。
- **大小上限**：单张图最多约 2.7 亿像素；能编辑的最多约 1.2 亿像素、边长不超过 32768；无损 JPEG 变换最多 8000 万像素。
- **格式**：带密码的压缩包与 bzip2 压缩的 TAR 不支持；GIF 是唯一能保存多帧动画的格式；WebP 只能保存无损的。SVG 先渲染成位图再显示（长边 2048 到 4096 像素），放大来看时会按眼前的倍数补渲一块清晰的（PDF 与 AI 同样），也不执行脚本与动画；PDF 与 AI 一次渲染一页（按页翻；批量转换与命令行默认只转第一页，`--page` 与面板里的“页码”可以选页），设了打开密码的打不开，没嵌入文件的字体换成自带的替代字体（里面没有汉字，那些字画不出来，信息条会说明）；没有 PostScript 解释器，所以 EPS 与 PostScript 型的 AI 只能显示文件里事先存好的预览图（位图，放大会糊），没带预览的（Inkscape、LaTeX 导出的多半如此）打不开；EMF/WMF 图元文件靠 Windows 的 GDI 与 GDI+ 才画得准，所以只有 Windows 打得开（别的系统认得出文件，会明说画不了），底色是不透明的白色（图元文件没有透明底的概念），EPS 里的 WMF 预览同理；设计软件的工程文件同样只取文件里存好的预览图，看不到图层：有的只是缩略图（放大会糊，信息条会说明），InDesign 的文件要在首选项里勾了“总是存储文档预览图像”才带预览，老式的二进制 Figma 文件没有预览；SAI、PSP 这类要合成图层才看得到的格式没有做（GIMP 的 XCF 与 Aseprite 做了，限制见下一条）；CAD 图纸没有做。
- **读得出但有取舍的格式**：PSD 只读文件末尾那张合成图、不碰图层，Photoshop 没勾“最大兼容”的文件只能显示它存的缩略图（很小，信息条会说明）；HDR、PFM、OpenEXR 与浮点的 DDS（含 BC6H）要把亮度压缩进屏幕范围才能显示，看到的不是原始数值；OpenEXR 一个文件里有很多层与通道时只显示“看起来是图”的那一组（信息条会说明），深度（deep）图像不支持；DPX 与 Cineon 里标着对数或线性的样本要先换算成屏幕色才能显示（信息条会说明，看到的不是原始码值），一个文件里有几个图像元素时只显示第一个，RLE 压缩、有符号、紧密排列的 10 位与 12 位、浮点、分平面与 YCbCr 色彩的不支持，单通道的 Cineon 没有真实文件可对照；Valve 的 VTF 只认 7.0 到 7.5 版，动画只显示第一帧、立方体贴图只显示第一个面、体积纹理只显示第一层（信息条会说明），带调色板的 P8、16 位整数、32 位浮点与深度缓冲这几种像素格式不支持（打不开时会说明是哪一种），半精度浮点的 HDR 格式与 DDS 一样要压缩亮度范围；Blizzard 的 BLP 只显示最大的第一级，魔兽争霸 III 测试版的 BLP0（各级 mipmap 放在旁边的文件里）与 BLP2 的 JPEG 型读不了（会说明），`.blp` 同时是 GNOME 的 Blueprint 界面描述文件的扩展名（那样的文本文件会说认不出），未压缩的 BGRA 与 1 位、4 位的透明度板没有真实文件可对照；PlayStation 的 TIM 里 0x0000 的颜色画成透明（与 PS1 的硬件一致，ImageMagick 之类的工具画成黑色），半透明位当不透明，有多套调色板的只用第一套，“混合”型不支持；XWD 不支持版本 7 以外的文件与每像素 2 位，4 位的没有真实服务器写的样本；MSP 与 MacPaint 没有找到 Windows 或 Mac 本身存的真实文件，只对照过 Pillow、netpbm 与 ImageMagick，`.msp`（Windows Installer 的补丁）与 `.mac`（Maxima 的脚本）与别的软件撞名，内容不对的会说认不出；Amiga 的 IFF 里每行换调色板的（PCHG、SHAM、CTBL）只按文件头的调色板画（颜色会有偏差，信息条会提醒），直接色（DCOL）、各位面分开存放的 ACBM 与 ByteRun1 以外的压缩不支持，ANIM 动画只显示第一帧，像素不是正方形的不拉伸，带透明度的 32 位图没有第三方的真实文件可对照，`.iff` 也是 IFF 音频等别的文件的扩展名；Mac 的 PICT 只画里面的位图，线、形状、文字这些矢量绘图指令不画（信息条会说明，一个位图也没有的会说画不了），传输模式、剪裁区域与图案不管，QuickTime 压缩图只认 JPEG 与 PNG 两种编码，只有一个真实的 24 位文件对照过，没有 Mac 本身存的调色板型或 JPEG 型的真实文件，几种像素排列只有手写的样本，`.pic` 不列入扩展名（内容是第二版 PICT 的照样认）；柯达的 Photo CD 只显示文件里最大的一份清晰度（一般是 3072×2048 的 16Base），4Base 与 16Base 里读不出来的行留在低一级放大的样子（信息条会说明），亮度在 188 以上的高光按柯达的公式削成纯白，Pro Photo CD 的 64Base 不读，光盘上的总览文件 OVERVIEW.PCD 只有缩略图（会说明）；十七个真实文件（十一个带 16Base）逐像素对照过另写的参照实现（其中数据中间有损坏的 maddog 改与 ImageMagick 读出的分量比：2048 行里 2039 行相同，不同的 9 行在损坏处），仓库里只带得了一个 Base 级的，没有 Pro 版的真实文件，转 180° 与顺时针 90° 的也只有手写的样本，`.pcd` 还是 PCL 点云的扩展名（内容不是 Photo CD 的会说认不出）；FITS 的数值范围很宽，要自动拉伸亮度才看得清，看到的不是原始数值（信息条会说明），分块压缩的（`.fz`）、随机组与外面套着 gzip 的 `.fits.gz` 不支持，多层的数据只显示第一层，拜耳阵列的原始数据按灰度显示，不画 WCS 的世界坐标，`.fit` 也是 Garmin 运动记录的扩展名；JPEG 2000 比别的格式慢得多（本机实测发布版：1500×1000 的无损图约 0.7 秒，6000×4000 的有损图约 4.5 秒），只取第一张图；多页 TIFF 看图时一次全部载入，合计超过约 512 MiB 就只载入前面一部分（批量转换与命令行一页页取，不受这个限制，每页按自己的尺寸转，`--page all` 转全部页）；GIMP 的 XCF 是自己把图层叠成一张位图（每个通道与 GIMP 3.2.8 相差不超过 2/255），GIMP 3 的非破坏性图层滤镜没有画（信息条会说明），“溶解”模式的随机点阵与 GIMP 不同，线性精度的图不套内嵌的色彩配置（统一按 sRGB 显示），路径、选区、通道不读，保存时是合成后的位图、不能存回 XCF；Aseprite 的文件同样自己叠图层（与 Aseprite 导出的画面逐像素一致），参考图层不画，索引色文件里半透明的图层按真彩色合成（Aseprite 会去调色板里找最接近的颜色，所以半透明的边缘略有不同），链接到别的文件的图块集读不了，标签与切片不读，保存时是合成后的位图（动画可存成 GIF）、不能存回 Aseprite 格式；Blender 的文件只显示文件头部存好的缩略图（很小，一般 128 像素上下，放大会糊，信息条会说明），2.5 以前的老文件与存盘时没带缩略图的文件打不开，Blender 5.0 起的新式文件头没有真实文件可对照（照 Blender 源码里的定义造的样本测过），保存时存的就是这张缩略图；KTX 与 KTX2 只显示第一张图的最大一级（立方体贴图、纹理数组、三维纹理只显示第一个面、第一张、第一层，信息条会说明），浮点格式要把亮度压缩进屏幕范围，PVRTC2、ATC、HDR 的 ASTC 与三维的 ASTC 不支持，保存时存的是位图、不能存回 KTX；Basis Universal（KTX2 里的 ETC1S 与 UASTC LDR，以及单独的 `.basis`）转成 RGBA 显示，同样只显示第一张图的最大一级，UASTC HDR 与 XUASTC（新版 Basis Universal 才有的）、引用全局码本的 `.basis`、`.basis` 里的 HDR 与 ASTC 不支持，ETC1S 视频只显示第一帧（后面的帧要靠上一帧，不画），UASTC 的 zlib 超压缩没有官方的样本可对照（只验证过重新打包后画面不变），`.basis` 还是量子化学基组文件的扩展名（内容不对的会说认不出）；单独的 ASTC 文件（`.astc`）不说自己是 LDR 还是 HDR，一律按 LDR 解，三维的不支持，PKM 里早期版本的 ETC2 RGBA 也不支持；PVR（`.pvr`，含 cocos2d 的 `.pvr.ccz`）同样只显示第一张图的最大一级，朝向按文件里写的翻正，PVRTC2、YUV、1 位黑白、边长不是 2 的幂的 PVRTC、大端字节序的与第一代（44 字节头）的旧文件、带密钥加密的 CCZ 不支持，Dreamcast 的 `.pvr`（`GBIX`/`PVRT`，另一种格式）也不认，`.ccz` 扩展名还有 `.plist.ccz` 之类别的资源在用，所以打开时看内容、不是 PVR 的会说明；没有内嵌预览的相机原片（比如 GoPro 的 GPR，里面只有压缩过的传感器数据）读不了，没有收录。
- **不做的事**：图库与相册管理、AI 修图、内置播放器。它们会把“小而专”变成“大而全”。

## 目录

```text
crates/pikna          主程序：窗口与交互、解码、编辑、保存、命令行、设置
crates/pikna-raster   像素热循环：缩放、绘制、滤镜、量化；不依赖窗口系统
crates/pikna-com      Windows 的控制台入口 pikna.com：在终端里等 pikna.exe 做完（见“已知的限制”）
vendor/               修补过的第三方库（jpeg-encoder、jxl-oxide、rar-codec、exr、hayro-jpeg2000、basisu），各自带着许可证
tools/                体积门、冒烟测试、第三方许可证检查与声明生成
docs/usage.md         使用说明
```

## 开发

```text
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

- 体积门：`tools/size-gate.ps1`（预算写在脚本里：Windows 11 MiB，Linux 13 MiB，macOS 9 MiB）；`tools/size-matrix.ps1` 逐个关掉可选特性，量出每个格式的体积代价。
- 第三方许可证：`python tools/gen-notices.py` 检查链进成品的每个 crate 的许可证都在白名单里，并生成随成品发布的 `THIRD-PARTY-NOTICES.txt`。
- 使用说明里生成的段落过期了，测试会告诉你（只在 Windows 上比对，默认键位以 Windows 版为准）；更新用 `PIKNA_UPDATE_DOCS=1 cargo test docs_tests`（PowerShell 里先设 `$env:PIKNA_UPDATE_DOCS = 1`）。
- 提交信息用约定式写法：`feat:`、`fix:`、`test:`、`refactor:`、`chore:`。

## 许可

Pikna 自己写的部分以 [MPL-2.0](LICENSE) 许可发布。`vendor/` 下的是第三方代码的修补版，各自保留原来的许可证；链进成品的第三方库的许可证列在随成品发布的 `THIRD-PARTY-NOTICES.txt` 里。
