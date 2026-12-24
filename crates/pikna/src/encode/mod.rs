//! 编码出口：把位图写成各种图像格式的字节，与 `codec`（解码）对称。
//!
//! 输入是预乘 ARGB 的 [`Bitmap`]（已按 EXIF 方向摆正的显示像素），输出是文件内容。
//! 不支持透明的格式（JPEG、BMP）把透明处叠到背景色上；颜色不超过 256 种的画面
//! 在 PNG / GIF / BMP 里自动改用索引色，用户也可以指定颜色数（[`Options::colors`]），
//! 颜色更多的画面减到那么多再存。GIF / WebP / TIFF 按特性开关编译，和各自的解码器同生同灭。
//!
//! 元数据：[`Options::meta`] 给了 EXIF 或 ICC 配置文件，JPEG、PNG、WebP 会原样写进去
//! （EXIF 里的方向在解码时已改成 1，像素也已摆正）；GIF、BMP、TIFF 装不下，就不带。
//! 注释（JPEG、PNG、GIF 装得下）另有 [`Options::comment`]：可以写一段新的，也可以跟着元数据带走原来的。

#[cfg(feature = "avif-out")]
mod avif;
mod bmp;
#[cfg(feature = "gif")]
mod gif;
mod jpeg;
mod measure;
mod palette;
mod png;
#[cfg(feature = "tiff")]
mod tiff;
#[cfg(feature = "webp")]
mod webp;

use std::borrow::Cow;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use pikna_raster::Bitmap;

pub use self::measure::{changes_pixels, measure, Measured};
pub use self::png::PngLevel;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::lossless;
use crate::memory;
use crate::meta::Metadata;
use crate::picture::Picture;

/// 能写出的图像格式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Png,
    Jpeg,
    #[cfg(feature = "webp")]
    Webp,
    #[cfg(feature = "gif")]
    Gif,
    #[cfg(feature = "tiff")]
    Tiff,
    Bmp,
    #[cfg(feature = "avif-out")]
    Avif,
}

impl Format {
    /// 图已经在内存里，编码成这种格式另外还要用大约每像素多少字节
    /// （实测一亿像素的图：JPEG、PNG、BMP 约 2，TIFF 约 6，无损 WebP 约 9；
    /// 有损 WebP 的 VP8 编码器要留着逐宏块的率失真结果与几份 YUV 平面，随机透明图在质量 100 下
    /// 测到约 14.4；都取整并留一点余量）。
    fn extra_bytes_per_pixel(self, opts: &Options) -> u64 {
        #[cfg(not(feature = "webp"))]
        let _ = opts;
        match self {
            Format::Png | Format::Jpeg | Format::Bmp => 4,
            #[cfg(feature = "gif")]
            Format::Gif => 4,
            #[cfg(feature = "tiff")]
            Format::Tiff => 8,
            #[cfg(feature = "webp")]
            Format::Webp if opts.webp_lossless => 12,
            #[cfg(feature = "webp")]
            Format::Webp => 16,
            // rav1e 要留参考帧、重建帧与率失真搜索的缓冲；16MP 实测峰值折算每像素十几字节，取 20 留余量
            #[cfg(feature = "avif-out")]
            Format::Avif => 20,
        }
    }

    /// 当前构建能写的全部格式，按保存对话框里的顺序排列。
    pub const ALL: &'static [Format] = &[
        Format::Png,
        Format::Jpeg,
        #[cfg(feature = "webp")]
        Format::Webp,
        #[cfg(feature = "gif")]
        Format::Gif,
        #[cfg(feature = "tiff")]
        Format::Tiff,
        Format::Bmp,
        #[cfg(feature = "avif-out")]
        Format::Avif,
    ];

    /// 对话框里显示的名字。
    pub fn label(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            #[cfg(feature = "webp")]
            Format::Webp => "WebP",
            #[cfg(feature = "gif")]
            Format::Gif => "GIF",
            #[cfg(feature = "tiff")]
            Format::Tiff => "TIFF",
            Format::Bmp => "BMP",
            #[cfg(feature = "avif-out")]
            Format::Avif => "AVIF",
        }
    }

    /// 常用扩展名（小写、不含点），第一个是写出文件时用的。
    pub fn exts(self) -> &'static [&'static str] {
        match self {
            Format::Png => &["png"],
            Format::Jpeg => &["jpg", "jpeg"],
            #[cfg(feature = "webp")]
            Format::Webp => &["webp"],
            #[cfg(feature = "gif")]
            Format::Gif => &["gif"],
            #[cfg(feature = "tiff")]
            Format::Tiff => &["tif", "tiff"],
            Format::Bmp => &["bmp"],
            #[cfg(feature = "avif-out")]
            Format::Avif => &["avif"],
        }
    }

    /// 由扩展名（不分大小写、不含点）认格式；除 [`Format::exts`] 外也认几个别名。
    pub fn from_ext(ext: &str) -> Option<Format> {
        let ext = ext.to_ascii_lowercase();
        let ext = match ext.as_str() {
            "jpe" | "jfif" | "jif" | "jfi" => "jpg",
            "dib" => "bmp",
            other => other,
        };
        Self::ALL.iter().copied().find(|f| f.exts().contains(&ext))
    }

    pub fn from_path(path: &Path) -> Option<Format> {
        Self::from_ext(path.extension()?.to_str()?)
    }

    /// 是不是 WebP（特性关掉时没有这个变体；界面与命令行据此决定有没有无损/有损选择）。
    pub fn is_webp(self) -> bool {
        match self {
            #[cfg(feature = "webp")]
            Format::Webp => true,
            _ => false,
        }
    }

    /// 是不是 AVIF（特性关掉时没有这个变体；面板据此决定质量滑块显不显示）。
    pub fn is_avif(self) -> bool {
        match self {
            #[cfg(feature = "avif-out")]
            Format::Avif => true,
            _ => false,
        }
    }

    /// 能保存多帧动画。
    pub fn animated(self) -> bool {
        match self {
            #[cfg(feature = "gif")]
            Format::Gif => true,
            Format::Png | Format::Jpeg | Format::Bmp => false,
            #[cfg(feature = "webp")]
            Format::Webp => false,
            #[cfg(feature = "tiff")]
            Format::Tiff => false,
            #[cfg(feature = "avif-out")]
            Format::Avif => false,
        }
    }

    /// 有索引色的存法：颜色数、抖动（[`Options::colors`]、[`Options::dither`]）对它管用。
    pub fn indexed(self) -> bool {
        match self {
            Format::Png | Format::Bmp => true,
            #[cfg(feature = "gif")]
            Format::Gif => true,
            Format::Jpeg => false,
            #[cfg(feature = "webp")]
            Format::Webp => false,
            #[cfg(feature = "tiff")]
            Format::Tiff => false,
            #[cfg(feature = "avif-out")]
            Format::Avif => false,
        }
    }

    /// 装得下 EXIF 与 ICC 配置文件（见 [`Options::meta`]）；装不下的格式给了也不会写。
    pub fn keeps_metadata(self) -> bool {
        match self {
            Format::Png | Format::Jpeg => true,
            #[cfg(feature = "webp")]
            Format::Webp => true,
            #[cfg(feature = "gif")]
            Format::Gif => false,
            #[cfg(feature = "tiff")]
            Format::Tiff => false,
            Format::Bmp => false,
            // ravif 装得下 EXIF 但装不下 ICC 配置文件（见 encode/avif.rs）；有 ICC 的图照样写 EXIF
            #[cfg(feature = "avif-out")]
            Format::Avif => true,
        }
    }

    /// 装得下注释（见 [`Options::comment`]）：JPEG 的 COM 段、PNG 的文字块、GIF 的注释扩展块；
    /// 别的格式给了也不会写。
    pub fn keeps_comment(self) -> bool {
        match self {
            Format::Png | Format::Jpeg => true,
            #[cfg(feature = "gif")]
            Format::Gif => true,
            #[cfg(feature = "webp")]
            Format::Webp => false,
            #[cfg(feature = "tiff")]
            Format::Tiff => false,
            Format::Bmp => false,
            #[cfg(feature = "avif-out")]
            Format::Avif => false,
        }
    }

    /// 装得下原图带来的别的文字块（作者、标题、描述……，见 [`crate::meta::Metadata::texts`]）：
    /// 只有 PNG 有这样的文字块；别的格式给了也不会写。和 EXIF、ICC 一样，要带着元数据
    /// （[`Options::meta`]）才写。
    pub fn keeps_texts(self) -> bool {
        match self {
            Format::Png => true,
            Format::Jpeg => false,
            #[cfg(feature = "webp")]
            Format::Webp => false,
            #[cfg(feature = "gif")]
            Format::Gif => false,
            #[cfg(feature = "tiff")]
            Format::Tiff => false,
            Format::Bmp => false,
            #[cfg(feature = "avif-out")]
            Format::Avif => false,
        }
    }
}

/// JPEG 的色度采样：颜色（Cb、Cr）比亮度粗多少。眼睛对颜色的细节不敏感，缩减颜色能让文件
/// 小一大截；代价是红与蓝、文字与彩色底这类细小的彩边会发糊。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sampling {
    /// 质量低于 90 用 4:2:0，否则 4:4:4（多数编码器的做法）。
    #[default]
    Auto,
    /// 4:4:4：颜色一点不缩减。
    Full,
    /// 4:2:2：颜色的宽度减半。
    Half,
    /// 4:2:0：颜色的宽、高都减半，文件最小。
    Quarter,
}

impl Sampling {
    /// 面板上选项的顺序。
    pub const ALL: [Sampling; 4] = [
        Sampling::Auto,
        Sampling::Full,
        Sampling::Half,
        Sampling::Quarter,
    ];

    /// 界面上与命令行里的写法。
    pub fn label(self) -> &'static str {
        match self {
            Sampling::Auto => tr("自动"),
            Sampling::Full => "4:4:4",
            Sampling::Half => "4:2:2",
            Sampling::Quarter => "4:2:0",
        }
    }

    /// 要翻译的叫法（别的几种是比例，不翻译），[`Sampling::parse`] 用来认名字。
    fn name(self) -> Option<Msg> {
        (self == Sampling::Auto).then(|| n_("自动"))
    }

    /// 存进状态文件、命令行里敲的写法（不含冒号，省得转义）。
    pub fn key(self) -> &'static str {
        match self {
            Sampling::Auto => "auto",
            Sampling::Full => "444",
            Sampling::Half => "422",
            Sampling::Quarter => "420",
        }
    }

    /// 认 [`Sampling::key`] 的写法，也认带冒号的 `4:4:4` 与“自动”（中文，或眼下界面语言里的叫法）；
    /// 不分大小写。
    pub fn parse(text: &str) -> Option<Sampling> {
        let text = text.trim().to_lowercase().replace(':', "");
        Self::ALL
            .into_iter()
            .find(|s| s.key() == text || s.name().is_some_and(|name| name.matches(&text)))
    }
}

/// 编码参数。各格式只取自己用得上的。
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// JPEG 质量，1..=100。设了 [`Options::jpeg_max_bytes`] 时这是质量的上限。
    pub jpeg_quality: u8,
    /// 有损 WebP 质量，1..=100（只在 [`Options::webp_lossless`] 关掉时用）。
    pub webp_quality: u8,
    /// WebP 用无损（VP8L）保存。关掉改用有损（VP8）：照片类的图小得多，但像素会变。
    pub webp_lossless: bool,
    /// AVIF 质量，1..=100（ravif 的量化尺，与 JPEG 的不是同一套，见 issue #24 的测量）。
    #[cfg(feature = "avif-out")]
    pub avif_quality: u8,
    /// AVIF 编码速度，1..=10（rav1e 的 speed：越大越快、文件越大；6 是体积与速度的折中）。
    #[cfg(feature = "avif-out")]
    pub avif_speed: u8,
    /// JPEG 的色度采样。
    pub jpeg_sampling: Sampling,
    /// 渐进式 JPEG：先出整幅的模糊轮廓，再逐步清晰（网页上边下边看）；文件通常也小几个百分点。
    pub jpeg_progressive: bool,
    /// JPEG 文件大小的上限（字节）：在不超出它的前提下取尽量高的质量（不高于 `jpeg_quality`）。
    /// 连最低质量也超出时照最低质量写，由调用方拿结果的大小去比（见 [`Encoded::quality`]）。
    pub jpeg_max_bytes: Option<u64>,
    /// 索引色图像（PNG、GIF、BMP）的调色板至多这么多项，2..=256：画面颜色比它多就减到这么多——有损，
    /// 画面会变。`None` 是不限：PNG 与 BMP 在颜色不超过 256 种时自动用索引色（一个像素不变），
    /// 更多就存全彩；GIF 总是至多 256 色。
    pub colors: Option<u16>,
    /// 减色时用抖动（误差扩散）：渐变不至于断成色带，代价是文件更大、边缘带点杂色。
    pub dither: bool,
    /// PNG 的压缩力度。
    pub png_level: PngLevel,
    /// 目标格式没有透明度时，透明处叠上这个颜色（`0xRRGGBB`）。
    pub background: u32,
    /// 要随图写进去的 EXIF、ICC 配置文件，存成 PNG 时还有别的文字块（注释另有 [`Options::comment`]）；
    /// `None` 就一概不写。
    pub meta: Option<Arc<Metadata>>,
    /// 注释（JPEG、PNG、GIF，见 [`Format::keeps_comment`]）：`Some(文字)` 写这一段（空串是“不要注释”），
    /// `None` 就跟着元数据走——带着元数据（[`Options::meta`]）时原图的注释也带上，否则没有注释。
    /// 无损保存时 `None` 是原文件里的注释原样留着。别的格式不理它。
    pub comment: Option<String>,
    /// 存 JPEG 时不重新压缩：回头读原来的 JPEG 文件，在 DCT 系数上重做旋转与翻转（见 [`Picture::origin`]）。
    /// 只对带来源的图、存成 JPEG 时才算数；质量、`background` 都用不上，
    /// 原文件里的 EXIF、ICC 等一律带走（不看 `meta`）。
    pub lossless: bool,
    /// 去掉位置信息（EXIF 的 GPS、XMP 与 IPTC 的地点字段）：重编码时在元数据副本上抹，
    /// 无损时在序列化好的段上抹，都保长度。分享照片前的隐私防线，见 #39。
    pub strip_location: bool,
}

impl Options {
    /// 要把颜色减到几种（[`Options::colors`] 限制在 2..=256）；没要求就是 `None`。
    pub fn palette_limit(&self) -> Option<usize> {
        self.colors.map(|n| usize::from(n).clamp(2, 256))
    }

    /// 要写进文件的注释（见 [`Options::comment`]）：明说了的用明说的，没说就用元数据带着的；
    /// 没有或是空的就不写。去掉 NUL（文件格式里装不下），太长的在字符边界上截断，
    /// 不超过 [`lossless::MAX_COMMENT_BYTES`]——JPEG 的一个注释段至多装这么多，三种格式用同一个上限，
    /// 来回转换时才不会各截各的。
    pub(crate) fn comment_to_write(&self) -> Option<Cow<'_, str>> {
        let text = self
            .comment
            .as_deref()
            .or_else(|| self.meta.as_ref()?.comment.as_deref())?;
        let mut text = if text.contains('\0') {
            Cow::Owned(text.replace('\0', ""))
        } else {
            Cow::Borrowed(text)
        };
        if text.len() > lossless::MAX_COMMENT_BYTES {
            let mut end = lossless::MAX_COMMENT_BYTES;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.to_mut().truncate(end);
        }
        (!text.is_empty()).then_some(text)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            jpeg_quality: 90,
            webp_quality: 90,
            webp_lossless: true,
            #[cfg(feature = "avif-out")]
            avif_quality: 80,
            #[cfg(feature = "avif-out")]
            avif_speed: 6,
            jpeg_sampling: Sampling::Auto,
            jpeg_progressive: false,
            jpeg_max_bytes: None,
            colors: None,
            dither: false,
            png_level: PngLevel::Normal,
            background: 0xFF_FFFF,
            meta: None,
            comment: None,
            lossless: false,
            strip_location: false,
        }
    }
}

/// 一帧：位图加显示时长（动画才用到时长）。
pub struct Frame<'a> {
    pub bmp: &'a Bitmap,
    /// 只有 GIF 编码器会读；没有 GIF 的构建里它就是个摆设。
    #[cfg_attr(not(feature = "gif"), allow(dead_code))]
    pub delay: Duration,
}

/// 把 `frames` 编码成 `format`。静态格式只取第一帧，要存哪一帧由调用方切片；
/// 只有 GIF 会写出全部帧。
pub fn encode(frames: &[Frame<'_>], format: Format, opts: &Options) -> Result<Vec<u8>, String> {
    encode_frames(frames, format, opts).map(|(bytes, _)| bytes)
}

/// [`encode`]，另外交回 JPEG 实际用的质量（只有设了 [`Options::jpeg_max_bytes`] 才有）。
fn encode_frames(
    frames: &[Frame<'_>],
    format: Format,
    opts: &Options,
) -> Result<(Vec<u8>, Option<u8>), String> {
    // 去掉位置信息：在元数据的副本上抹，原图那份不动（详细信息面板还看着）
    let stripped;
    let opts = if opts.strip_location && opts.meta.is_some() {
        stripped = Options {
            meta: opts.meta.as_ref().map(|m| Arc::new(m.without_location())),
            ..opts.clone()
        };
        &stripped
    } else {
        opts
    };
    let first = frames.first().ok_or(tr("没有可保存的图像"))?;
    let bmp = first.bmp;
    if bmp.w == 0 || bmp.h == 0 {
        return Err(tr("图像尺寸为 0").into());
    }
    // 编码要另外用不少内存；不够就不动手（申请失败整个程序就没了，见 `crate::memory`）
    memory::ensure(
        (bmp.w as u64)
            .saturating_mul(bmp.h as u64)
            .saturating_mul(format.extra_bytes_per_pixel(opts)),
        tr("保存这张图"),
    )?;
    let plain = |bytes: Result<Vec<u8>, String>| bytes.map(|b| (b, None));
    match format {
        Format::Png => plain(png::encode(bmp, opts)),
        Format::Jpeg => jpeg::encode(bmp, opts),
        Format::Bmp => plain(bmp::encode(bmp, opts)),
        #[cfg(feature = "webp")]
        Format::Webp => plain(webp::encode(bmp, opts)),
        #[cfg(feature = "gif")]
        Format::Gif => plain(gif::encode(frames, opts)),
        #[cfg(feature = "tiff")]
        Format::Tiff => plain(tiff::encode(bmp, opts)),
        #[cfg(feature = "avif-out")]
        Format::Avif => plain(avif::encode(bmp, opts)),
    }
}

/// 不重新压缩的 JPEG：回头读 `pic` 的来源文件，在系数上重做它走过的旋转与翻转。
pub fn lossless_jpeg(pic: &Picture) -> Result<lossless::Output, String> {
    let origin = pic
        .origin
        .as_ref()
        .ok_or(tr("这张图不是只经过旋转、翻转的 JPEG"))?;
    origin.render((pic.w as usize, pic.h as usize))
}

/// 编码出来的成品。
pub struct Encoded {
    pub bytes: Vec<u8>,
    /// 无损保存时，为了让变换不留破绽而切掉的宽、高（像素，按画面上看到的方向，见 [`lossless::Output::cut`]）；
    /// 没切，或者根本不是无损保存，就是 `None`。
    pub cut: Option<(usize, usize)>,
    /// 设了 JPEG 大小上限（[`Options::jpeg_max_bytes`]）时实际用的质量；不超出上限的最高质量，
    /// 连 1 也超出就是 1（此时 `bytes` 比上限大）。没设上限，或者不是重新压缩的 JPEG，是 `None`。
    pub quality: Option<u8>,
}

/// 一次保存的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Written {
    /// 写出的字节数。
    pub bytes: u64,
    /// 无损保存时切掉了边缘：画面上的图比写出的文件多一圈。
    pub trimmed: bool,
    /// 写进文件的注释与这张图带着的不一样（改了、加了或删了）。
    pub commented: bool,
}

/// 把显示着的 `pic` 编码成 `format`。动画只在目标格式也能存动画时整段保存，
/// 否则只存 `frame` 那一帧（帧号越界就取最后一帧）。
/// 要求无损（[`Options::lossless`]）而且存成 JPEG 时，不看像素，走 [`lossless_jpeg`]。
pub fn encode_picture(
    pic: &Picture,
    frame: usize,
    format: Format,
    opts: &Options,
) -> Result<Encoded, String> {
    if opts.lossless && format == Format::Jpeg {
        let out = lossless_jpeg(pic)?;
        let cut = out.cut();
        // 没明说要改注释就让原文件里的原样留着；改了，只动注释段，画面不重新压缩
        let mut bytes = match &opts.comment {
            Some(text) => lossless::with_comment(&out.data, text)
                .map_err(|e| tr_fmt!("无法写入注释：{e}", e = e))?,
            None => out.data,
        };
        // 无损把原文件的元数据段原样带走，位置信息在序列化好的段上原地抹掉
        if opts.strip_location {
            lossless::strip_location(&mut bytes);
        }
        return Ok(Encoded {
            bytes,
            cut,
            quality: None,
        });
    }
    let pick = |i: usize| Frame {
        bmp: pic.frames[i].pyr.base(),
        delay: pic.frames[i].delay,
    };
    let frames: Vec<Frame> = if format.animated() && pic.animated() {
        (0..pic.frames.len()).map(pick).collect()
    } else {
        vec![pick(frame.min(pic.frames.len().saturating_sub(1)))]
    };
    let (bytes, quality) = encode_frames(&frames, format, opts)?;
    Ok(Encoded {
        bytes,
        cut: None,
        quality,
    })
}

/// 写文件：先写同目录下的临时文件再改名，写到一半断电或出错也不会弄坏原有的同名文件。
///
/// 目标已经存在时，在改名顶替它之前（新内容已经完整写进临时文件）先调用 `before_replace`
/// ——给旧文件留后路用（放进回收站）。它返回错误就不顶替：临时文件清掉，旧文件原样留着。
pub fn write_file_with(
    path: &Path,
    bytes: &[u8],
    before_replace: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, tr("没有文件名")))?;
    let mut tmp_name = std::ffi::OsString::from(".pikna-");
    tmp_name.push(name);
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if path.exists() {
            before_replace(path)?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// 在 `dir` 里找一个还不存在的名字：`stem.ext`，已有就依次试 `stem (2).ext`、`stem (3).ext`……
pub fn unused_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .expect("总能找到没用过的名字")
}

#[cfg(test)]
mod comment_tests;
#[cfg(test)]
mod jpeg_options_tests;
#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod palette_options_tests;
#[cfg(test)]
mod text_tests;

#[cfg(test)]
mod tests;
