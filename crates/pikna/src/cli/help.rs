//! `pikna --help` 的全文。

use super::*;

/// `pikna --help` 的全文。一节一条译文（改了哪一节的字，只需要重翻那一节），
/// 节与节之间空一行；中文与原来的整块文字逐字相同。
pub(crate) fn help() -> String {
    [
        tr("pikna：小巧的看图与转换工具\n"),
        tr("\
用法：
  pikna [选项] [图像或压缩包]       打开窗口看图（选项见下面的“看图的选项”）
  pikna convert [选项] <输入>...    转换格式，可顺带编辑
  pikna ocr [选项] <图像>...        识别图里的文字并打印出来（用系统自带的识别，或已装的 tesseract）
  pikna frames [选项] <动画>...     把动画（GIF、APNG、动画 WebP 等）的每一帧各存成一个文件
  pikna pin [选项] <图像>...        把图钉在屏幕最上层（贴图），也可以贴剪贴板里的（--clipboard）
  pikna rename [选项] <输入>...     批量改名（规则同窗口里的“批量重命名”；--dry-run 只预览不改）
  pikna keys                        列出每个命令现在绑定的按键与鼠标动作
  pikna config [--init]             显示配置文件的位置并检查内容；--init 在还没有时建一份带说明的
  pikna config list                 列出每个设置现在的值，以及你写的按键与外部工具
  pikna config get <名字>           看一个设置的值
  pikna config set <名字> <值>      改一个设置，写进配置文件（保留你写的注释与排版）
  pikna config unset <名字>         取消一个设置，回到默认
  pikna config path | edit          只打印配置文件的路径 | 用文本编辑器打开它
  pikna register [--no-settings]    登记为默认看图软件，只改当前用户的设置；
                                    Windows 上还会打开设置页让你点选，--no-settings 则不打开
  pikna unregister                  撤销登记，原来的默认程序恢复
  pikna set-default [格式…]         把这些格式设成默认程序（实验性，仅 Windows）：写组合名、格式名或扩展名，
                                    如 photos heic -gif（- 是去掉）；不写就用配置里的 default_app.formats。
                                    系统不收就撤回，退回到 register（--no-settings 则不打开设置页）
  pikna set-default --list | --undo 列出能写的组合与格式 | 换回设成默认之前的程序
  pikna --help | --version
"),
        tr("convert 的输入可以是文件、文件夹（其中所有图像）或带 * ? 的通配符。\n"),
        tr("\
设置有三条路，改的是同一份配置文件，回到窗口就生效：窗口里菜单的“设置…”、
pikna config set，或者直接用文本编辑器改。设置的名字：
  single_instance  view.background  slideshow.interval  slideshow.loop
  keys.<按键或鼠标动作>   值是命令名（pikna keys 可查），写 \"\" 是取消默认绑定
  tool.<序号>.name|run|key  外部工具（序号从 1 数起，unset tool.<序号> 删掉整个工具）
例：pikna config set view.background '#202020'   pikna config set keys.Ctrl+G grayscale
"),
        tr("\
看图的选项（放在路径前后都行；路径本身以 -- 开头时，写在单独的 -- 之后）：
      --fullscreen      一开始就全屏
      --slideshow       一开始就放幻灯片（自己会进全屏；文件夹里至少要有两张图）
      --edit            一开始就进编辑视图
      --gallery         一开始就开画廊（缩略图墙；编辑视图与幻灯片开着时不开）
                        开着单实例（single_instance）时，这四个选项也会交给已经开着的窗口。
      --new-window      另开一个窗口：开着单实例时也不交给已经开着的那一个（窗口里的“新窗口”就是这样开的）
                        Windows 上还认 Vieas 的写法：/f 全屏、/a 幻灯片、/s 编辑、/v 普通窗口
"),
        tr("\
输出：
  -o, --output <路径>   输出文件（只转一张时）或输出文件夹（以 / 结尾或已存在的文件夹）；
                        省略则写在输入文件旁边，不会覆盖已有文件，重名就加 (2)
  -f, --format <格式>   png jpg webp gif tif bmp avif；省略时看 -o 的扩展名，再看输入的格式
  -q, --quality <1-100> JPEG、有损 WebP 与 AVIF 的质量，默认 90
      --webp-lossy      WebP 用有损压缩（默认无损）；质量取 -q
      --avif-speed <1-10> AVIF 的编码速度，默认 6：越大越快、文件越大
      --max-size <大小> JPEG 不超过这个大小：写 200k、1.5m 或字节数（k 是 1024 字节）；
                        在不超过 -q 的前提下取尽量高的质量，质量降到 1 也超出的会提示
      --sampling <采样> JPEG 色度采样：auto 444 422 420，默认 auto（质量低于 90 用 420）
      --progressive     JPEG 存成渐进式（先模糊后清晰）
      --comment <文字>  给输出的 JPEG、PNG、GIF 写这段注释，换掉原图的；写 --comment= 是不要注释。
                        省略时原图的注释跟着 EXIF 一起带走（--strip 则不带）
      --colors <2-256>  PNG、GIF、BMP 减色：颜色数不超过这个值；省略则不限（GIF 总是至多 256）
      --dither          减色时用抖动，渐变过渡更平滑，代价是文件略大
      --png-level <力度> PNG 压缩力度：fast normal best，默认 normal；只改耗时与文件大小，画面不变
      --overwrite       允许覆盖已有的输出文件
      --skip-existing   输出已存在的就不转了（中断后可以接着转）
      --strip           不带 EXIF、色彩配置文件与 PNG 的作者、标题等文字（默认会带上，输出格式装得下的话）
      --strip-location  带上，但抹掉拍摄地点（GPS 坐标、城市名等）；--strip 则什么都不带
      --page <页码>     转 PDF、AI、多页 TIFF 与 DCX 的哪几页（从 1 数起）：3 | 2-5 | 4- | all | 1,3,5-8，默认只转第一页；
                        转几页就写几个文件，名字是“文档名-页码”（页码补零，如 book-08.png）；
                        范围超出文档就取到最后一页，点名的页文档里没有则那一页算失败
  -j, --jobs <个数>     同时转几张，默认按处理器核数（最多 8）
"),
        tr("\
编辑（按出现的顺序依次进行）：
      --resize <规格>   800x600 | 800x | x600 | 50%，末尾可加 :nearest|bilinear|bicubic|lanczos（默认 lanczos）
      --fit <像素>      最长边缩到不超过这个值，小图不放大；同样可加 :算法
      --crop <x,y,宽,高>
      --expand <边距[:填充]>   扩展画布：边距写 N（四边相同）、纵,横 或 上,右,下,左（像素）；
                        填充写 transparent white black gray edge（复制边缘）或 #RRGGBB[AA]，默认 white
      --pad <宽x高[:填充]>    把画布补成这个宽高比，如 1x1、16x9：只加不减、居中；竖图按竖的算（4x3 即 3x4）
      --rotate <角度[:画布[:填充]]>   顺时针转这么多度（负数逆时针，可带小数）：整 90° 的倍数只挪动像素，
                        别的角度用双三次取样。画布写 expand（默认，放大到装下整张图）、keep（大小不变）
                        或 crop（裁成里面最大的同比例矩形，不留空白，拉直照片用）；填充同 --expand
      --flip <h|v>      水平 | 垂直翻转
      --brightness <-100..100>  --contrast <-100..100>  --gamma <0.1..3>
      --saturation <-100..100>  --hue <-180..180>
      --levels <黑点,白点[,伽马[,通道]]>
                                色阶：黑点 0..254、白点 1..255（黑点要比白点小），伽马 0.1..3（默认 1），
                                通道写 all red green blue（也可写 a r g b，默认 all），各通道可以分开调
      --auto-levels             自动色阶：红、绿、蓝各自把最暗与最亮的 0.5% 以外的范围拉满，偏色一并纠正
      --shadows <-100..100>  --highlights <-100..100>
                                明暗域：分别调暗部与亮部的明度，正数提亮、负数压暗
      --balance <青红[,洋红绿[,黄蓝]]>
                                色彩平衡：各项 -100..100（默认 0），正数偏红、偏绿、偏蓝，至少改一项
      --blur <半径>             0.1..50 像素
      --sharpen <数量[,半径[,阈值]]>   数量 1..500（%），半径默认 1.0，阈值默认 0
      --gray  --sepia  --invert  --emboss  --edges
      --pixelate <方块边长>     2..256
      --posterize <色阶数>      2..255
      --equalize                均衡化：把明暗的分布拉匀
      --denoise <半径[,强度]>    降噪（中值滤波）：半径 1..16 像素，强度 1..100（%，默认 100）
      --soft-focus <半径[,强度]> 柔焦：半径 0.1..100 像素，强度 1..100（%，默认 60）
      --diffuse <距离>          扩散：1..100 像素
      --oil-paint <笔触[,层次]>  油画：笔触 1..16 像素，层次 2..64（默认 24）
      --tint <色相[,浓度]>       颜色滤镜：色相 0..360 度，浓度 1..100（%，默认 25），明暗不变
      --replace-color <目标色相,范围,偏移[,饱和度[,明度]]>
                                替换颜色：色相 0..360、范围 1..180、色相偏移 -180..180（度），
                                饱和度与明度 -100..100，偏移、饱和度、明度至少改一项
      --watermark-text <文字>  --watermark-image <文件>
                                加水印：文字（\\n 换行）或一张图片（只许一种），逐张按输出图的实际尺寸定位与缩放；
                                这族选项合成一步，放在 --watermark-text 或 --watermark-image 第一次出现的位置
      --watermark-position <位置>   tl tc tr lc cc rc bl bc br，默认 br（右下）
      --watermark-opacity <1-100>   不透明度（%，默认 40）
      --watermark-margin <像素>     距所在边的距离 0..4096（默认 16）
      --watermark-font-size <像素>  文字大小 4..256（默认 32，只对文字）
      --watermark-color <颜色>      red yellow blue green white black 或 #rrggbb（默认 white，只对文字）
      --watermark-scale <1-400>     图片宽度占底图宽度的百分比，缺省按原始尺寸（只对图片）
"),
        tr("\
识别文字（pikna ocr；输入同 convert，识别好几张时每张前面带一行 ==> 文件 <==）：
  -l, --lang <语言>     认哪些语言，先写的优先：zh-Hans,en（tesseract 的 chi_sim+eng 也行）；
                        省略则按设置 ocr.languages，再按系统的语言
      --engine <引擎>   auto（系统自带的优先，不行换 tesseract）、system、tesseract；省略则按设置 ocr.engine
      --tesseract <路径>  tesseract 的位置；省略则按设置 ocr.tesseract，再到 PATH 与常见的安装位置里找
      --page <页码>     识别 PDF、AI、多页 TIFF 与 DCX 的哪一页（从 1 数起），默认第 1 页
      --single          各行并成一段，不保留换行
      --json            每张图一行 JSON：文件、引擎、语言、全文，以及每一行的文字与外框（x、y、w、h，像素）；
                        每一行里还有 words，引擎给了每个词的外框时，列出各个词的文字与外框
  -o, --output <文件>   结果写进这个文件而不是打印；已有的文件要加 --overwrite 才覆盖
      --list-languages  列出各引擎能认的语言
  识别的结果在退出码里：0 全部识别了，1 有图没能识别或引擎用不了，2 用法不对。
"),
        tr("\
导出动画的帧（pikna frames；输入同 convert，不是动画的跳过；多页文档的页用 convert --page）：
  -o, --output <文件夹>  在这个文件夹里新建“名字-frames”来放帧；省略则建在动画文件旁边，
                         已有同名的（不论文件夹还是文件）就改叫“名字-frames (2)”，从不写进已有的
  -f, --format <格式>    png jpg webp gif tif bmp avif，默认 png；每个文件只有一帧（gif 也一样）
  -q, --quality <1-100>  JPEG、有损 WebP 与 AVIF 的质量，默认 90
      --webp-lossy       WebP 用有损压缩（默认无损）；质量取 -q
  文件叫“名字-帧号.扩展名”，帧号从 1 数起、补零到最后一帧的位数（cat-08.png），按名字排序就是帧的顺序。
  退出码：0 导出了而且没有失败的，1 有失败的或一个也没导出，2 用法不对。
"),
        tr("\
贴图（pikna pin；输入同 convert，一次最多 32 张）：
  -c, --clipboard       贴剪贴板里的图（截图、网页上“复制图片”，或文件管理器里复制的图像文件），可以和文件一起写
      --toggle          显示/隐藏所有活着的贴图（没有活着的贴图时恢复最近关闭的贴图）
      --restore         恢复最近关闭的贴图（保留全部可编辑标注）
      --page <页码>     贴 PDF、AI、多页 TIFF 与 DCX 的哪一页（从 1 数起），默认第 1 页
      --at <x,y>        窗口左上角在屏幕上的位置（像素，副屏在左边或上边时可以是负数）；
                        省略则放在屏幕中间，好几张时依次错开
      --zoom <百分数>   倍率，如 50 或 150%（2～3200）；省略则原大小，屏幕放不下就缩到放得下
      --opacity <10-100> 不透明度（百分数）；省略则按设置 pin.opacity
      --border | --no-border   画不画边框；省略则按设置 pin.border
      --top | --no-top         总不总在最前；省略则按设置 pin.on_top
  贴出来之后命令就返回，贴图在单独的进程里，一直开着直到你把它关掉：左键拖动、滚轮缩放、
  Ctrl+滚轮调不透明度、中键复位、M 变缩略图、Space 开关标注工具条、双击或 Esc 关掉（保留至可恢复历史）、
  Shift+Esc 销毁；全部按键见文档。退出码：0 全部贴了，1 有图没能贴，2 用法不对。
"),
        tr("\
批量改名（pikna rename；输入同 convert，按所在文件夹分批、各批的序号各自从头数）：
      --pattern <模板>  新名字的模板：{name} 原名、{n} 序号、{date} {time} 文件的修改日期与时间、
                        {folder} 所在文件夹的名字，要写花括号本身就写成 {{ 或 }}；
                        省略则按设置 files.rename_pattern（默认 {name}，即原名不动）
      --find <文字>     先把原名里的这段文字（只看扩展名之前的部分，分大小写）……
      --replace <文字>  ……换成这段；省略就是删掉（写 --replace= 也是空）
      --start <数>      序号从几开始，0..999999；省略则按设置 files.rename_start（默认 1）
      --digits <位数>   序号补零到几位，1..9；省略则按设置 files.rename_digits（默认 3）
      --ext <写法>      扩展名的大小写：keep（照旧）lower（小写）upper（大写）；
                        省略则按设置 files.rename_ext（默认 keep）
  -n, --dry-run         只列出每个文件会改成什么，不动文件
  文件夹与通配符展开出来的按名字的自然顺序排（img2 在 img10 前面），点名的文件保持你写的顺序。
  新名字撞了别的文件、不合规矩，就一个也不改；从不覆盖已有的文件，两个文件对调名字、首尾相接也行。
  退出码：0 改了（或没有要改的，或只是预览），1 有文件改不了、一个也没改，2 用法不对。
"),
        tr("\
示例：
  pikna convert photo.png -o photo.jpg -q 85
  pikna convert photo.png -o photo.jpg --max-size 300k --progressive
  pikna convert shots\\ -o web\\ -f jpg --comment \"© 2026 某某摄影\"
  pikna convert logo.png -o logo16.png --colors 16 --dither
  pikna convert shots\\ -o small\\ --fit 1920 -f jpg --strip
  pikna convert report.pdf -o pages\\ --page all -f jpg
  pikna convert *.png --gray --blur 1.5
  pikna ocr screenshot.png
  pikna ocr scan.png -l zh-Hans,en -o scan.txt
  pikna ocr shots\\ --json
  pikna frames spinner.gif
  pikna frames *.gif -o frames\\ -f jpg -q 85
  pikna pin screenshot.png --zoom 50 --at 100,100
  pikna pin --clipboard --opacity 80
  pikna rename shots\\ --pattern \"trip-{n}\" --dry-run
  pikna rename *.jpg --pattern \"{date}_{n}\" --digits 4
  pikna rename shots\\ --find IMG_ --replace holiday- --ext lower
"),
    ]
    .join("\n")
}
