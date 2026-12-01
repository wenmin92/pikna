//! 命令行：`pikna convert` 批量转换格式，顺带做缩放、裁剪、旋转与滤镜。
//!
//! 第一个参数不是子命令（比如是一张图的路径）就不归这里管，照常打开窗口看图。
//! 处理按命令行上出现的先后顺序依次进行（和 ImageMagick 一样）：`--crop … --resize …`
//! 与 `--resize … --crop …` 结果不同。色彩校正的几个选项合成一步，放在第一个出现的位置。

mod canvas;
mod commands;
mod effects;
mod frames;
mod ocr;
mod pin;
mod rename;
mod settings;

pub use settings::ConfigCmd;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use pikna_raster::{Adjust, Filter, Fx};

use crate::batch::{self, Conflict, Event, Item, Pages, Pool, Summary, Target};
use crate::codec;
use crate::config::{JpegPrefs, Settings};
use crate::convert::{Dim, Request, Step};
use crate::edit::{EditOp, MAX_SIDE};
use crate::encode::{Format, Options, PngLevel, Sampling};
use crate::i18n::{comma_sep, tr, tr_fmt};
use crate::keymap::{self, Keymap};
use crate::lossless;
use crate::platform::assoc::choice;
use crate::platform::{self, assoc};
use crate::source::Source;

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
  single_instance  view.background  view.border  slideshow.interval  slideshow.loop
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
  -f, --format <格式>   png jpg webp gif tif bmp；省略时看 -o 的扩展名，再看输入的格式
  -q, --quality <1-100> JPEG 质量，默认 90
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
  -f, --format <格式>    png jpg webp gif tif bmp，默认 png；每个文件只有一帧（gif 也一样）
  -q, --quality <1-100>  JPEG 质量，默认 90
  文件叫“名字-帧号.扩展名”，帧号从 1 数起、补零到最后一帧的位数（cat-08.png），按名字排序就是帧的顺序。
  退出码：0 导出了而且没有失败的，1 有失败的或一个也没导出，2 用法不对。
"),
        tr("\
贴图（pikna pin；输入同 convert，一次最多 32 张）：
  -c, --clipboard       贴剪贴板里的图（截图、网页上“复制图片”，或文件管理器里复制的图像文件），可以和文件一起写
      --page <页码>     贴 PDF、AI、多页 TIFF 与 DCX 的哪一页（从 1 数起），默认第 1 页
      --at <x,y>        窗口左上角在屏幕上的位置（像素，副屏在左边或上边时可以是负数）；
                        省略则放在屏幕中间，好几张时依次错开
      --zoom <百分数>   倍率，如 50 或 150%（2～3200）；省略则原大小，屏幕放不下就缩到放得下
      --opacity <10-100> 不透明度（百分数）；省略则按设置 pin.opacity
      --border | --no-border   画不画边框；省略则按设置 pin.border
      --top | --no-top         总不总在最前；省略则按设置 pin.on_top
  贴出来之后命令就返回，贴图在单独的进程里，一直开着直到你把它关掉：左键拖动、滚轮缩放、
  Ctrl+滚轮调不透明度、中键复位、M 变缩略图、双击或 Esc 关掉；全部按键见文档。退出码：0 全部贴了，1 有图没能贴，2 用法不对。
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

/// 解析出的命令。
#[derive(Debug)]
pub enum Command {
    Help,
    Version,
    Convert(Job),
    /// 识别图里的文字。
    Ocr(ocr::Job),
    /// 把动画的每一帧各存成一个文件。
    Frames(frames::Job),
    /// 把图钉在屏幕最上层。
    Pin(pin::Job),
    /// 批量改名。
    Rename(rename::Job),
    /// 列出命令与按键绑定。
    Keys,
    /// 查看、修改配置文件。
    Config(ConfigCmd),
    /// 登记为默认看图软件；`open_settings` 为真时再打开系统里完成最后一步的设置页。
    Register {
        open_settings: bool,
    },
    /// 撤销登记。
    Unregister,
    /// 把格式设成默认程序（实验性，仅 Windows），或换回去、列出能写的名字。
    /// `open_settings`：试不成而退回到登记时，要不要打开系统里的设置页。
    SetDefault {
        action: DefaultAction,
        open_settings: bool,
    },
}

/// `set-default` 要做的事。
#[derive(Debug, PartialEq, Eq)]
pub enum DefaultAction {
    /// 把这份格式表达式（已规范化）里的格式设成默认程序；`None` 用配置里的 `default_app.formats`。
    Claim(Option<String>),
    /// `--undo`：换回设成默认之前的程序。
    Undo,
    /// `--list`：列出能写的组合与格式名。
    List,
}

/// `convert` 的全部设置。
#[derive(Debug)]
pub struct Job {
    pub inputs: Vec<OsString>,
    pub target: Target,
    pub format: Option<Format>,
    pub quality: u8,
    /// JPEG 的色度采样、渐进式、大小上限（字节）；只对输出成 JPEG 的有用。
    pub sampling: Sampling,
    pub progressive: bool,
    pub max_bytes: Option<u64>,
    /// 给输出的 JPEG、PNG、GIF 写的注释：`Some("")` 是不要注释，`None` 跟着元数据走（见 [`Options::comment`]）。
    pub comment: Option<String>,
    /// PNG、GIF、BMP 的颜色数上限、抖动、PNG 压缩力度；`None` 是不限颜色数。
    pub colors: Option<u16>,
    pub dither: bool,
    pub png_level: PngLevel,
    pub steps: Vec<Step>,
    pub conflict: Conflict,
    /// 文档（PDF、AI、多页 TIFF、DCX）转哪几页；默认只转第一页。
    pub pages: Pages,
    /// 不把原图的 EXIF、色彩配置文件与 PNG 的别的文字块带进输出。
    pub strip: bool,
    /// 同时做几个；`None` 按处理器核数。
    pub jobs: Option<usize>,
}

impl Job {
    /// 每个文件都要做的处理与编码参数。
    fn request(&self) -> Request {
        Request {
            steps: self.steps.clone(),
            options: Options {
                jpeg_quality: self.quality,
                jpeg_sampling: self.sampling,
                jpeg_progressive: self.progressive,
                jpeg_max_bytes: self.max_bytes,
                comment: self.comment.clone(),
                colors: self.colors,
                dither: self.dither,
                png_level: self.png_level,
                ..Options::default()
            },
            keep_meta: !self.strip,
            // 命令行是脚本用法：--overwrite 就是直接覆盖
            recycle_old: false,
        }
    }
}

fn number(name: &str, text: &str, lo: f64, hi: f64) -> Result<f64, String> {
    let v: f64 = text
        .trim()
        .parse()
        .map_err(|_| tr_fmt!("{name}：“{text}”不是数字", name = name, text = text))?;
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(tr_fmt!(
            "{name}：{text} 超出范围 {lo}～{hi}",
            name = name,
            text = text,
            lo = lo,
            hi = hi
        ))
    }
}

fn integer(name: &str, text: &str, lo: i64, hi: i64) -> Result<i64, String> {
    let v: i64 = text
        .trim()
        .parse()
        .map_err(|_| tr_fmt!("{name}：“{text}”不是整数", name = name, text = text))?;
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(tr_fmt!(
            "{name}：{text} 超出范围 {lo}～{hi}",
            name = name,
            text = text,
            lo = lo,
            hi = hi
        ))
    }
}

/// `200k`、`1.5m`、`150000`：不带单位是字节；k、m 按 1024 算（`kb`、`kib`、`mb`、`mib` 也行，不分大小写）。
fn parse_size(name: &str, text: &str) -> Result<u64, String> {
    let lower = text.trim().to_ascii_lowercase();
    let (digits, unit) = lower.split_at(
        lower
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(lower.len()),
    );
    let unit: f64 = match unit.trim() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        other => {
            return Err(tr_fmt!(
                "{name}：“{other}”不是大小的单位（可用 k、m，不写就是字节）",
                name = name,
                other = other
            ))
        }
    };
    let count: f64 = digits.parse().map_err(|_| {
        tr_fmt!(
            "{name}：“{text}”不是大小，应写成 200k、1.5m 或 150000",
            name = name,
            text = text
        )
    })?;
    let bytes = (count * unit).round();
    let most = u64::from(JpegPrefs::MAX_KB) * 1024;
    if bytes < 1.0 || bytes > most as f64 {
        return Err(tr_fmt!(
            "{name}：{text} 超出范围（1 字节～{max} KB）",
            max = JpegPrefs::MAX_KB,
            name = name,
            text = text
        ));
    }
    Ok(bytes as u64)
}

/// 注释最长就是一个 JPEG 注释段装得下的（PNG、GIF 也守这个上限，转来转去才不会各截各的）：
/// 太长就报错，不悄悄截断。
fn parse_comment(name: &str, text: String) -> Result<String, String> {
    if text.len() > lossless::MAX_COMMENT_BYTES {
        return Err(tr_fmt!(
            "{name}：注释太长（{len} 字节，最多 {max}）",
            len = text.len(),
            max = lossless::MAX_COMMENT_BYTES,
            name = name
        ));
    }
    Ok(text)
}

fn parse_pages(name: &str, text: &str) -> Result<Pages, String> {
    Pages::parse(text).map_err(|why| tr_fmt!("{name}：{why}", name = name, why = why))
}

fn parse_sampling(name: &str, text: &str) -> Result<Sampling, String> {
    Sampling::parse(text).ok_or_else(|| {
        let all: Vec<&str> = Sampling::ALL.iter().map(|s| s.key()).collect();
        tr_fmt!(
            "{name}：不认识的采样“{text}”（可用：{all}）",
            all = all.join(" "),
            name = name,
            text = text
        )
    })
}

fn parse_png_level(name: &str, text: &str) -> Result<PngLevel, String> {
    PngLevel::parse(text).ok_or_else(|| {
        let all: Vec<&str> = PngLevel::ALL.iter().map(|l| l.key()).collect();
        tr_fmt!(
            "{name}：不认识的压缩力度“{text}”（可用：{all}）",
            all = all.join(" "),
            name = name,
            text = text
        )
    })
}

fn parse_filter(option: &str, name: &str) -> Result<Filter, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "nearest" => Ok(Filter::Nearest),
        "bilinear" => Ok(Filter::Bilinear),
        "bicubic" => Ok(Filter::Bicubic),
        "lanczos" => Ok(Filter::Lanczos),
        other => Err(tr_fmt!(
            "{option}：不认识的算法“{other}”（可用：nearest bilinear bicubic lanczos）",
            option = option,
            other = other
        )),
    }
}

/// `规格[:算法]`：冒号后面是重采样算法，省略用 Lanczos。
fn with_filter<'a>(option: &str, spec: &'a str) -> Result<(&'a str, Filter), String> {
    match spec.split_once(':') {
        Some((size, f)) => Ok((size, parse_filter(option, f)?)),
        None => Ok((spec, Filter::Lanczos)),
    }
}

fn parse_fit(spec: &str) -> Result<Step, String> {
    let (size, filter) = with_filter("--fit", spec)?;
    let max = integer("--fit", size, 1, MAX_SIDE as i64)? as usize;
    Ok(Step::Fit { max, filter })
}

fn parse_resize(spec: &str) -> Result<Step, String> {
    let (size, filter) = with_filter("--resize", spec)?;
    if let Some(percent) = size.strip_suffix('%') {
        let v = number("--resize", percent, 0.1, 10_000.0)?;
        return Ok(Step::Resize {
            w: Dim::Percent(v),
            h: Dim::Percent(v),
            filter,
        });
    }
    let side = |t: &str| -> Result<Dim, String> {
        let t = t.trim();
        if t.is_empty() {
            return Ok(Dim::Auto);
        }
        Ok(Dim::Px(integer("--resize", t, 1, MAX_SIDE as i64)? as usize))
    };
    let (w, h) = size.split_once(['x', 'X', '×']).ok_or_else(|| {
        tr_fmt!(
            "--resize：“{size}”应写成 800x600、800x、x600 或 50%",
            size = size
        )
    })?;
    let (w, h) = (side(w)?, side(h)?);
    if w == Dim::Auto && h == Dim::Auto {
        return Err(tr("--resize：宽和高不能都省略").into());
    }
    Ok(Step::Resize { w, h, filter })
}

fn parse_crop(spec: &str) -> Result<Step, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    let [x, y, w, h] = parts[..] else {
        return Err(tr_fmt!("--crop：“{spec}”应写成 x,y,宽,高", spec = spec));
    };
    let max = MAX_SIDE as i64;
    Ok(Step::Edit(EditOp::Crop {
        x: integer("--crop", x, 0, max)? as usize,
        y: integer("--crop", y, 0, max)? as usize,
        w: integer("--crop", w, 1, max)? as usize,
        h: integer("--crop", h, 1, max)? as usize,
    }))
}

fn parse_flip(spec: &str) -> Result<Step, String> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "h" | "horizontal" => Ok(Step::Edit(EditOp::FlipH)),
        "v" | "vertical" => Ok(Step::Edit(EditOp::FlipV)),
        other => Err(tr_fmt!(
            "--flip：“{other}”应是 h（水平）或 v（垂直）",
            other = other
        )),
    }
}

fn parse_sharpen(spec: &str) -> Result<Step, String> {
    let mut parts = spec.split(',');
    let amount = integer(tr("--sharpen 数量"), parts.next().unwrap_or(""), 1, 500)?;
    let radius = match parts.next() {
        Some(t) => number(tr("--sharpen 半径"), t, 0.1, 20.0)?,
        None => 1.0,
    };
    let threshold = match parts.next() {
        Some(t) => integer(tr("--sharpen 阈值"), t, 0, 255)?,
        None => 0,
    };
    if parts.next().is_some() {
        return Err(tr_fmt!(
            "--sharpen：“{spec}”最多写三项：数量,半径,阈值",
            spec = spec
        ));
    }
    Ok(Step::Edit(EditOp::Effect(Fx::Sharpen {
        amount: amount as u32,
        radius: (radius * 10.0).round() as u32,
        threshold: threshold as u32,
    })))
}

/// 取选项的参数：`--opt=值` 里等号后面的，否则是下一个参数。
fn take(
    args: &[OsString],
    at: &mut usize,
    name: &str,
    inline: Option<&str>,
) -> Result<OsString, String> {
    if let Some(v) = inline {
        return Ok(OsString::from(v));
    }
    let v = args
        .get(*at)
        .ok_or_else(|| tr_fmt!("{name} 后面缺少参数", name = name))?;
    *at += 1;
    Ok(v.clone())
}

fn as_text<'a>(name: &str, v: &'a OsStr) -> Result<&'a str, String> {
    v.to_str()
        .ok_or_else(|| tr_fmt!("{name}：参数不是有效的文字", name = name))
}

/// `-o` 的参数是文件夹（以分隔符结尾或已存在）还是文件。
fn target_from(v: &OsStr) -> Target {
    let path = PathBuf::from(v);
    let text = v.to_string_lossy();
    if text.ends_with(['/', '\\']) || path.is_dir() {
        Target::Dir(path)
    } else {
        Target::File(path)
    }
}

fn effect(fx: Fx) -> Step {
    Step::Edit(EditOp::Effect(fx))
}

/// `keys` 的参数：只认 `-h`。
fn parse_keys_command(rest: &[OsString]) -> Result<Command, String> {
    match rest.first() {
        None => Ok(Command::Keys),
        Some(arg) if matches!(arg.to_str(), Some("-h" | "--help")) => Ok(Command::Help),
        Some(arg) => Err(tr_fmt!("keys：不认识的参数“{}”", arg.to_string_lossy())),
    }
}

/// `register` 与 `unregister` 的参数：只认 `-h`，`register` 另认 `--no-settings`。
fn parse_register_command(name: &str, rest: &[OsString]) -> Result<Command, String> {
    let mut open_settings = true;
    for arg in rest {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("--no-settings") if name == "register" => open_settings = false,
            _ => {
                let shown = arg.to_string_lossy();
                return Err(tr_fmt!(
                    "{name}：不认识的参数“{shown}”",
                    name = name,
                    shown = shown
                ));
            }
        }
    }
    Ok(if name == "register" {
        Command::Register { open_settings }
    } else {
        Command::Unregister
    })
}

/// `set-default` 的参数：格式（组合名、格式名或扩展名，前面加 - 是去掉），或者 `--undo`、`--list`、
/// `--no-settings`。带 - 的词也是格式，所以只有这几个选项名是选项，别的一律当格式读（读不懂就说不认识）。
fn parse_set_default_command(rest: &[OsString]) -> Result<Command, String> {
    let (mut undo, mut list, mut open_settings) = (false, false, true);
    let mut words: Vec<&str> = Vec::new();
    for arg in rest {
        let Some(text) = arg.to_str() else {
            return Err(tr_fmt!("set-default：看不懂“{}”", arg.to_string_lossy()));
        };
        match text {
            "-h" | "--help" => return Ok(Command::Help),
            "--undo" => undo = true,
            "--list" => list = true,
            "--no-settings" => open_settings = false,
            // 格式前面只有一个 -（去掉）；两个 - 的只可能是写错的选项
            word if word.starts_with("--") => {
                return Err(tr_fmt!(
                    "set-default：不认识的选项“{word}”（词前面一个 - 是去掉某个格式，如 -gif）",
                    word = word
                ))
            }
            word => words.push(word),
        }
    }
    let action = match (undo, list) {
        (true, true) => return Err(tr("set-default：--undo 与 --list 不能一起用").into()),
        (true, false) | (false, true) if !words.is_empty() => {
            let option = if undo { "--undo" } else { "--list" };
            return Err(tr_fmt!(
                "set-default：{option} 后面不用写格式",
                option = option
            ));
        }
        (true, false) => DefaultAction::Undo,
        (false, true) => DefaultAction::List,
        (false, false) if words.is_empty() => DefaultAction::Claim(None),
        (false, false) => {
            let expr = words.join(" ");
            choice::parse(&expr).map_err(|why| tr_fmt!("set-default：{why}", why = why))?;
            DefaultAction::Claim(Some(choice::normalize(&expr)))
        }
    };
    Ok(Command::SetDefault {
        action,
        open_settings,
    })
}

/// 解析整条命令行（含第一个参数，即子命令）。
pub fn parse(args: &[OsString]) -> Result<Command, String> {
    match args.first().and_then(|a| a.to_str()) {
        Some("convert") => {}
        Some("ocr") => return ocr::parse(&args[1..]),
        Some("frames") => return frames::parse(&args[1..]),
        Some("pin") => return pin::parse(&args[1..]),
        Some("rename") => return rename::parse(&args[1..]),
        Some("keys") => return parse_keys_command(&args[1..]),
        Some("config") => return settings::parse(&args[1..]),
        Some(name @ ("register" | "unregister")) => {
            return parse_register_command(name, &args[1..])
        }
        Some("set-default") => return parse_set_default_command(&args[1..]),
        Some("help" | "-h" | "--help") => return Ok(Command::Help),
        Some("-V" | "--version") => return Ok(Command::Version),
        _ => return Err(tr("不认识的命令（用 pikna --help 查看用法）").into()),
    }
    let mut job = Job {
        inputs: Vec::new(),
        target: Target::Beside,
        format: None,
        quality: Options::default().jpeg_quality,
        sampling: Sampling::default(),
        progressive: false,
        max_bytes: None,
        comment: None,
        colors: None,
        dither: false,
        png_level: PngLevel::default(),
        steps: Vec::new(),
        conflict: Conflict::Rename,
        pages: Pages::default(),
        strip: false,
        jobs: None,
    };
    let (mut overwrite, mut skip_existing) = (false, false);
    // 色彩校正的各选项合成一步，占第一个出现的位置
    let mut adjust = Adjust::NEUTRAL;
    let mut adjust_at: Option<usize> = None;
    // 明暗域的两个选项（阴影、高光）同样合成一步
    let (mut shadows, mut highlights) = (0, 0);
    let mut tone_at: Option<usize> = None;
    let mut at = 1;
    let mut only_inputs = false;
    while at < args.len() {
        let arg = &args[at];
        at += 1;
        let text = arg.to_str().filter(|t| t.len() > 1 && t.starts_with('-'));
        let Some(text) = text.filter(|_| !only_inputs) else {
            job.inputs.push(arg.clone());
            continue;
        };
        if text == "--" {
            only_inputs = true;
            continue;
        }
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (text, None),
        };
        // 取出参数文字（每个要参数的选项都会走到这里）
        macro_rules! arg_text {
            () => {{
                let v = take(args, &mut at, name, inline)?;
                as_text(name, &v)?.to_string()
            }};
        }
        match name {
            "-h" | "--help" => return Ok(Command::Help),
            "-o" | "--output" => job.target = target_from(&take(args, &mut at, name, inline)?),
            "-f" | "--format" => {
                let t = arg_text!();
                job.format = Some(Format::from_ext(&t).ok_or_else(|| {
                    let all: Vec<&str> = Format::ALL.iter().map(|f| f.exts()[0]).collect();
                    tr_fmt!(
                        "-f：不认识的格式“{t}”（可用：{all}）",
                        all = all.join(" "),
                        t = t
                    )
                })?);
            }
            "-q" | "--quality" => job.quality = integer(name, &arg_text!(), 1, 100)? as u8,
            "--max-size" => job.max_bytes = Some(parse_size(name, &arg_text!())?),
            "--sampling" => job.sampling = parse_sampling(name, &arg_text!())?,
            "--progressive" => job.progressive = true,
            "--comment" => job.comment = Some(parse_comment(name, arg_text!())?),
            "--colors" => job.colors = Some(integer(name, &arg_text!(), 2, 256)? as u16),
            "--dither" => job.dither = true,
            "--png-level" => job.png_level = parse_png_level(name, &arg_text!())?,
            "--overwrite" => overwrite = true,
            "--skip-existing" => skip_existing = true,
            "--strip" => job.strip = true,
            "--page" => job.pages = parse_pages(name, &arg_text!())?,
            "-j" | "--jobs" => job.jobs = Some(integer(name, &arg_text!(), 1, 64)? as usize),
            "--resize" => job.steps.push(parse_resize(&arg_text!())?),
            "--fit" => job.steps.push(parse_fit(&arg_text!())?),
            "--crop" => job.steps.push(parse_crop(&arg_text!())?),
            "--rotate" => job.steps.extend(canvas::parse_rotate(&arg_text!())?),
            "--flip" => job.steps.push(parse_flip(&arg_text!())?),
            "--blur" => {
                let r = number(name, &arg_text!(), 0.1, 50.0)?;
                job.steps.push(effect(Fx::Blur {
                    radius: (r * 10.0).round() as u32,
                }));
            }
            "--sharpen" => job.steps.push(parse_sharpen(&arg_text!())?),
            "--brightness" | "--contrast" | "--gamma" | "--saturation" | "--hue" => {
                let t = arg_text!();
                match name {
                    "--brightness" => adjust.brightness = integer(name, &t, -100, 100)? as i32,
                    "--contrast" => adjust.contrast = integer(name, &t, -100, 100)? as i32,
                    "--gamma" => {
                        adjust.gamma = (number(name, &t, 0.1, 3.0)? * 100.0).round() as u32
                    }
                    "--saturation" => adjust.saturation = integer(name, &t, -100, 100)? as i32,
                    _ => adjust.hue = integer(name, &t, -180, 180)? as i32,
                }
                if adjust_at.is_none() {
                    adjust_at = Some(job.steps.len());
                    job.steps.push(effect(Fx::Adjust(Adjust::NEUTRAL)));
                }
            }
            "--gray" | "--grey" => job.steps.push(effect(Fx::Grayscale)),
            "--sepia" => job.steps.push(effect(Fx::Sepia)),
            "--invert" => job.steps.push(effect(Fx::Invert)),
            "--emboss" => job.steps.push(effect(Fx::Emboss)),
            "--edges" => job.steps.push(effect(Fx::Edges)),
            "--pixelate" => {
                let block = integer(name, &arg_text!(), 2, 256)? as u32;
                job.steps.push(effect(Fx::Pixelate { block }));
            }
            "--posterize" => {
                let levels = integer(name, &arg_text!(), 2, 255)? as u32;
                job.steps.push(effect(Fx::Posterize { levels }));
            }
            "--expand" => job.steps.push(canvas::parse_expand(&arg_text!())?),
            "--pad" => job.steps.push(canvas::parse_pad(&arg_text!())?),
            "--equalize" => job.steps.push(effect(Fx::Equalize)),
            "--denoise" => job.steps.push(effects::parse_denoise(&arg_text!())?),
            "--soft-focus" => job.steps.push(effects::parse_soft_focus(&arg_text!())?),
            "--diffuse" => job.steps.push(effects::parse_diffuse(&arg_text!())?),
            "--oil-paint" => job.steps.push(effects::parse_oil_paint(&arg_text!())?),
            "--tint" => job.steps.push(effects::parse_tint(&arg_text!())?),
            "--replace-color" => job.steps.push(effects::parse_replace_color(&arg_text!())?),
            "--levels" => job.steps.push(effects::parse_levels(&arg_text!())?),
            "--auto-levels" => job.steps.push(effect(Fx::AutoLevels)),
            "--shadows" | "--highlights" => {
                let v = integer(name, &arg_text!(), -100, 100)? as i32;
                if name == "--shadows" {
                    shadows = v;
                } else {
                    highlights = v;
                }
                if tone_at.is_none() {
                    tone_at = Some(job.steps.len());
                    job.steps.push(effect(Fx::Tone {
                        shadows: 0,
                        highlights: 0,
                    }));
                }
            }
            "--balance" => job.steps.push(effects::parse_balance(&arg_text!())?),
            other => {
                return Err(tr_fmt!(
                    "不认识的选项 {other}（用 pikna --help 查看用法）",
                    other = other
                ))
            }
        }
    }
    if let Some(i) = adjust_at {
        job.steps[i] = effect(Fx::Adjust(adjust));
    }
    if let Some(i) = tone_at {
        job.steps[i] = effect(Fx::Tone {
            shadows,
            highlights,
        });
    }
    job.conflict = match (overwrite, skip_existing) {
        (true, true) => return Err(tr("--overwrite 与 --skip-existing 不能同时使用").into()),
        (true, false) => Conflict::Overwrite,
        (false, true) => Conflict::Skip,
        (false, false) => Conflict::Rename,
    };
    if job.inputs.is_empty() {
        return Err(tr("没有指定输入文件（用 pikna --help 查看用法）").into());
    }
    Ok(Command::Convert(job))
}

/// `*` 与 `?` 通配（不分大小写）。
fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    // 最近一个 `*` 的位置，以及它当前吞到了名字的哪里
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        // `*` 先于逐字比较：名字里本来就有 `*`（Linux、macOS 的文件名允许）时，模式里的 `*` 仍是通配
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// 目录里的文件（不含子目录），按名字排序；`keep` 决定留哪些。
fn files_in(dir: &Path, keep: impl Fn(&str) -> bool) -> Result<Vec<PathBuf>, String> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = fs::read_dir(dir)
        .map_err(|e| tr_fmt!("无法读取 {dir}：{e}", dir = dir.display(), e = e))?;
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| keep(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    found.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    Ok(found)
}

/// 输入参数展开成文件列表：文件夹取其中的全部图像，带通配符的按名字匹配。
fn expand_inputs(raw: &[OsString]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for item in raw {
        let path = PathBuf::from(item);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if path.is_dir() {
            out.extend(files_in(&path, |n| {
                Path::new(n)
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(codec::is_image_ext)
            })?);
        } else if path.exists() {
            out.push(path);
        } else if let Some(pattern) = name.filter(|n| n.contains(['*', '?'])) {
            let dir = path.parent().unwrap_or(Path::new(""));
            let found = files_in(dir, |n| wildcard_match(&pattern, n))?;
            if found.is_empty() {
                return Err(tr_fmt!("没有文件匹配 {}", path.display()));
            }
            out.extend(found);
        } else {
            return Err(tr_fmt!("找不到 {path}", path = path.display()));
        }
    }
    Ok(out)
}

/// 多线程各做各的，结果到达的先后不定；这里把它们攒起来，按输入的顺序一条条打印。
#[derive(Default)]
struct Report {
    /// 一共要做几个（排好计划之后才知道）。
    total: usize,
    /// 下一条该打印的序号。
    next: usize,
    waiting: BTreeMap<usize, Item>,
}

impl Report {
    fn push(&mut self, item: Item) {
        self.waiting.insert(item.index, item);
        while let Some(item) = self.waiting.remove(&self.next) {
            self.show(&item);
            self.next += 1;
        }
    }

    fn show(&self, item: &Item) {
        let progress = format!("[{}/{}]", item.index + 1, self.total);
        let file = item
            .source
            .container()
            .map_or_else(|| item.source.label(), |p| p.display().to_string());
        // 转的是文档的某一页：写明第几页，失败时才知道是哪一页
        let input = match item.page {
            Some(page) => tr_fmt!("{file} 第 {page} 页", page = page + 1, file = file),
            None => file,
        };
        match &item.result {
            Ok(done) => println!("{}", done_line(&progress, &input, done)),
            Err(e) => eprintln!(
                "{}",
                tr_fmt!(
                    "{progress} 失败 {input}：{e}",
                    progress = progress,
                    input = input,
                    e = e
                )
            ),
        }
    }
}

/// 转成功的那一行：序号、输入、输出、前后的尺寸、字节数，大小超限时再加一句附注。
fn done_line(progress: &str, input: &str, done: &batch::Converted) -> String {
    let (from, to) = (done.done.from, done.done.to);
    let note = if done.done.over_limit {
        tr("（压到最低质量仍超出 --max-size）")
    } else {
        ""
    };
    let line = tr_fmt!(
        "{progress} {input} → {output}  {w1}×{h1} → {w2}×{h2}  {bytes} 字节{note}",
        progress = progress,
        input = input,
        output = done.output.display(),
        w1 = from.0,
        h1 = from.1,
        w2 = to.0,
        h2 = to.1,
        bytes = done.done.bytes,
        note = note
    );
    // 没有附注时，译文里隔开附注的那个空格不能留在行尾
    line.trim_end().to_string()
}

fn summary_line(s: &Summary) -> String {
    let mut parts = vec![tr_fmt!("成功 {ok} 个", ok = s.ok)];
    if s.failed > 0 {
        parts.push(tr_fmt!("失败 {failed} 个", failed = s.failed));
    }
    if s.skipped > 0 {
        parts.push(tr_fmt!(
            "跳过 {skipped} 个（输出已存在）",
            skipped = s.skipped
        ));
    }
    if s.over_limit > 0 {
        parts.push(tr_fmt!(
            "{over} 个压到最低质量仍超出大小上限",
            over = s.over_limit
        ));
    }
    tr_fmt!("完成：{}", parts.join(comma_sep()))
}

fn convert_all(job: &Job) -> i32 {
    let inputs = match expand_inputs(&job.inputs) {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => {
            eprintln!("{}", tr("pikna: 没有找到可转换的图像"));
            return 2;
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            return 2;
        }
    };
    if let Target::Dir(dir) = &job.target {
        if let Err(e) = fs::create_dir_all(dir) {
            eprintln!(
                "{}",
                tr_fmt!("pikna: 无法创建 {dir}：{e}", dir = dir.display(), e = e)
            );
            return 2;
        }
    }
    let batch = batch::Job {
        sources: inputs.into_iter().map(Source::file).collect(),
        pages: job.pages.clone(),
        target: job.target.clone(),
        format: job.format,
        conflict: job.conflict,
        request: job.request(),
        pool: Pool {
            workers: job.jobs.unwrap_or_else(batch::default_workers),
            gentle: false,
        },
    };
    let report = Mutex::new(Report::default());
    let outcome = Mutex::new(None);
    // 命令行没有“取消”：Ctrl+C 直接结束进程（写文件先写临时文件再改名，不会留下半个输出）
    let never = AtomicBool::new(false);
    batch::execute(&batch, &never, &|event| {
        let mut report = report.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            Event::Planned { total } => report.total = total,
            Event::Item(item) => report.push(item),
            Event::Done(result) => {
                *outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            }
        }
    });
    match outcome.into_inner().unwrap_or_else(PoisonError::into_inner) {
        Some(Ok(summary)) => {
            println!("{}", summary_line(&summary));
            i32::from(summary.failed > 0)
        }
        Some(Err(why)) => {
            eprintln!("pikna: {why}");
            2
        }
        None => {
            eprintln!("{}", tr("pikna: 内部错误：转换没有给出结果"));
            1
        }
    }
}

/// `pikna keys` 的输出，以及配置里读不懂的地方（按键表是默认设置加上配置文件里的改动）。
fn keys_report(settings: &Settings) -> (String, Vec<String>) {
    let (keymap, problems) = Keymap::from_config(&settings.config);
    (keymap::listing(&keymap), problems)
}

/// `pikna register`：登记为默认看图软件，并（要求时）打开系统里完成最后一步的设置页。
fn register_command(open_settings: bool) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("{}", tr_fmt!("pikna: 找不到程序自己的位置：{e}", e = e));
            return 1;
        }
    };
    match platform::assoc::register(&exe) {
        Ok(text) => {
            print!("{text}");
            if open_settings {
                if let Err(e) = platform::assoc::open_settings() {
                    eprintln!("pikna: {e}");
                }
            }
            0
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            1
        }
    }
}

/// `pikna set-default`：见 [`Command::SetDefault`]。
fn set_default_command(action: DefaultAction, open_settings: bool) -> i32 {
    match action {
        DefaultAction::List => {
            print!("{}", choice::listing());
            0
        }
        DefaultAction::Undo => match assoc::restore() {
            Ok(done) => {
                print!("{}", done.report());
                0
            }
            Err(e) => {
                eprintln!("pikna: {e}");
                1
            }
        },
        DefaultAction::Claim(formats) => claim_command(formats, open_settings),
    }
}

/// 把格式设成默认程序；系统不收（或不是 Windows）就说原因，Windows 上再退回到 `register` 的做法。
/// 没能一键设好都是退出码 1：脚本里能看出来还差用户点选。
fn claim_command(formats: Option<String>, open_settings: bool) -> i32 {
    if !assoc::CAN_CLAIM {
        eprintln!(
            "{}",
            tr("pikna: 一键设为默认只有 Windows 上有；这个系统请运行 pikna register")
        );
        return 1;
    }
    let formats = formats.unwrap_or_else(|| {
        Settings::load()
            .config
            .default_formats
            .unwrap_or_else(|| choice::DEFAULT_FORMATS.to_string())
    });
    let chosen = match choice::parse(&formats) {
        Ok(chosen) => chosen,
        Err(why) => {
            eprintln!("pikna: {why}");
            return 2;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("{}", tr_fmt!("pikna: 找不到程序自己的位置：{e}", e = e));
            return 1;
        }
    };
    match assoc::claim(&exe, &chosen) {
        Ok(done) => {
            print!("{}", done.report());
            0
        }
        Err(why) => {
            eprintln!("{}", tr_fmt!("pikna: 实验性做法没成：{why}", why = why));
            eprintln!("{}", tr("退回到登记，由你在系统设置页里点选："));
            register_command(open_settings);
            1
        }
    }
}

/// `pikna unregister`：撤销登记。
fn unregister_command() -> i32 {
    match platform::assoc::unregister() {
        Ok(text) => {
            print!("{text}");
            0
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            1
        }
    }
}

/// 版本号，后面跟着编出这一版的提交（括号里；取不到提交就只有版本号，见 `build.rs`）。
/// 报缺陷时贴这一行，就知道是哪一版。
fn version_label(commit: Option<&str>) -> String {
    match commit {
        Some(commit) => format!("{} ({commit})", env!("CARGO_PKG_VERSION")),
        None => env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// `--version` 的输出：版本号，再交代许可证与源码在哪里取
/// （MPL-2.0 第 3.2 条：发布可执行文件要告诉收到的人源码的获取方式）。
fn version_text() -> String {
    tr_fmt!(
        "pikna {version}\n\
         以 MPL-2.0 许可发布；源码：{source}\n\
         第三方组件的许可证见随程序发布的 THIRD-PARTY-NOTICES.txt\n",
        version = version_label(option_env!("PIKNA_COMMIT")),
        source = env!("CARGO_PKG_REPOSITORY")
    )
}

/// 命令行模式的入口：不是命令行用法就返回 `None`（该开窗口了），否则做完事返回退出码。
pub fn run(args: &[OsString]) -> Option<i32> {
    let first = args.first()?.to_str()?;
    if !commands::is_command(first) {
        return None;
    }
    platform::attach_console();
    Some(match parse(args) {
        Ok(Command::Help) => {
            print!("{}", help());
            0
        }
        Ok(Command::Version) => {
            print!("{}", version_text());
            0
        }
        Ok(Command::Keys) => {
            let (text, problems) = keys_report(&Settings::load());
            print!("{text}");
            for problem in &problems {
                eprintln!(
                    "{}",
                    tr_fmt!("pikna: 配置文件有问题：{problem}", problem = problem)
                );
            }
            0
        }
        Ok(Command::Config(cmd)) => {
            let done = settings::execute(cmd, &mut Settings::load());
            print!("{}", done.out);
            eprint!("{}", done.err);
            done.code
        }
        Ok(Command::Register { open_settings }) => register_command(open_settings),
        Ok(Command::Unregister) => unregister_command(),
        Ok(Command::SetDefault {
            action,
            open_settings,
        }) => set_default_command(action, open_settings),
        Ok(Command::Convert(job)) => convert_all(&job),
        Ok(Command::Ocr(job)) => ocr::run(&job, Settings::load().config.ocr_prefs()),
        Ok(Command::Frames(job)) => frames::run(&job),
        Ok(Command::Pin(job)) => pin::run(&job, Settings::load().config.pin_options()),
        Ok(Command::Rename(job)) => rename::run(&job, &Settings::load().config.rename_rule()),
        Err(e) => {
            eprintln!("pikna: {e}");
            2
        }
    })
}

#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod tests;
