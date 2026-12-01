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
}

impl Format {
    /// 图已经在内存里，编码成这种格式另外还要用大约每像素多少字节
    /// （实测一亿像素的图：JPEG、PNG、BMP 约 2，TIFF 约 6，WebP 约 9；取整并留一点余量）。
    fn extra_bytes_per_pixel(self) -> u64 {
        match self {
            Format::Png | Format::Jpeg | Format::Bmp => 4,
            #[cfg(feature = "gif")]
            Format::Gif => 4,
            #[cfg(feature = "tiff")]
            Format::Tiff => 8,
            #[cfg(feature = "webp")]
            Format::Webp => 12,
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
    ];

    /// 对话框里显示的名字。
    pub fn label(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            #[cfg(feature = "webp")]
            Format::Webp => tr("WebP（无损）"),
            #[cfg(feature = "gif")]
            Format::Gif => "GIF",
            #[cfg(feature = "tiff")]
            Format::Tiff => "TIFF",
            Format::Bmp => "BMP",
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
    let first = frames.first().ok_or(tr("没有可保存的图像"))?;
    let bmp = first.bmp;
    if bmp.w == 0 || bmp.h == 0 {
        return Err(tr("图像尺寸为 0").into());
    }
    // 编码要另外用不少内存；不够就不动手（申请失败整个程序就没了，见 `crate::memory`）
    memory::ensure(
        (bmp.w as u64)
            .saturating_mul(bmp.h as u64)
            .saturating_mul(format.extra_bytes_per_pixel()),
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
        let bytes = match &opts.comment {
            Some(text) => lossless::with_comment(&out.data, text)
                .map_err(|e| tr_fmt!("无法写入注释：{e}", e = e))?,
            None => out.data,
        };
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
mod tests {
    use super::*;
    use crate::codec;

    /// 平滑渐变加几块纯色，带可选的透明度：既像照片又有硬边。
    fn sample(w: usize, h: usize, alpha: bool) -> Bitmap {
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let (mut r, mut g, mut b) = (
                    (x * 255 / w.max(1)) as u8,
                    (y * 255 / h.max(1)) as u8,
                    ((x + y) * 255 / (w + h).max(1)) as u8,
                );
                if (x / 8 + y / 8) % 5 == 0 {
                    (r, g, b) = (250, 30, 30);
                }
                let a = if alpha {
                    (255 - (x * 255 / w.max(1))) as u8
                } else {
                    255
                };
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
        Bitmap::from_rgba8(w, h, &rgba)
    }

    /// 逐段走过 JPEG，读出帧头（SOF0）里的颜色分量数。
    fn component_count(jpeg: &[u8]) -> u8 {
        let mut i = 2;
        while i + 4 <= jpeg.len() {
            assert_eq!(jpeg[i], 0xFF, "段起点应是标记");
            let marker = jpeg[i + 1];
            let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
            if marker == 0xC0 {
                // 段长度之后依次是：精度 1 字节、高 2、宽 2，然后才是分量数
                return jpeg[i + 4 + 5];
            }
            i += 2 + len;
        }
        panic!("没有找到 SOF0");
    }

    /// 每个像素颜色都不同的不透明图（逼编码器走真彩色路径，而不是索引色）。
    fn distinct(w: usize, h: usize) -> Bitmap {
        assert!(w * h > 256);
        let px = (0..w * h)
            .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
            .collect();
        Bitmap::from_argb(w, h, px, true)
    }

    fn still(bmp: &Bitmap) -> Vec<Frame<'_>> {
        vec![Frame {
            bmp,
            delay: Duration::ZERO,
        }]
    }

    fn roundtrip(bmp: &Bitmap, format: Format, opts: &Options) -> Bitmap {
        let bytes = encode(&still(bmp), format, opts).unwrap();
        let name = format!("x.{}", format.exts()[0]);
        let d = codec::load_bytes(&bytes, &name).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert_eq!(d.frames.len(), 1);
        d.frames.into_iter().next().unwrap().bmp
    }

    fn assert_same(a: &Bitmap, b: &Bitmap, what: &str) {
        assert_eq!((a.w, a.h), (b.w, b.h), "{what}: 尺寸");
        assert_eq!(a.px, b.px, "{what}: 像素");
    }

    #[test]
    fn png_is_lossless_for_every_representation() {
        let o = Options::default();
        // RGBA、RGB
        for alpha in [true, false] {
            let b = sample(70, 41, alpha);
            assert_same(&b, &roundtrip(&b, Format::Png, &o), "photo-like");
        }
        // 灰度
        let g = Bitmap::from_gray8(5, 3, &(0..15).map(|i| i * 17).collect::<Vec<u8>>());
        assert_same(&g, &roundtrip(&g, Format::Png, &o), "gray");
        // 索引色（含半透明）
        let px: Vec<u32> = (0..64u32)
            .map(|i| match i % 4 {
                0 => 0xFF_FF0000,
                1 => 0xFF_00FF00,
                2 => 0,
                _ => 0x80_400000,
            })
            .collect();
        let ix = Bitmap::from_argb(8, 8, px, false);
        assert_same(&ix, &roundtrip(&ix, Format::Png, &o), "indexed");
    }

    #[test]
    fn indexed_png_is_much_smaller_than_truecolor() {
        let px: Vec<u32> = (0..128 * 128u32)
            .map(|i| {
                if (i / 7) % 3 == 0 {
                    0xFF_FFFFFF
                } else {
                    0xFF_204080
                }
            })
            .collect();
        let b = Bitmap::from_argb(128, 128, px, true);
        let bytes = encode(&still(&b), Format::Png, &Options::default()).unwrap();
        assert!(bytes.len() < 128 * 128 / 2, "{}", bytes.len());
    }

    fn jpeg_at(quality: u8) -> Options {
        Options {
            jpeg_quality: quality,
            ..Options::default()
        }
    }

    /// 两张同样大小的图，平均每个颜色分量差多少（0..=255）。
    fn mean_error(a: &Bitmap, b: &Bitmap) -> f64 {
        assert_eq!((a.w, a.h), (b.w, b.h), "尺寸");
        let total: u64 = a
            .px
            .iter()
            .zip(&b.px)
            .map(|(&p, &q)| {
                [16, 8, 0]
                    .iter()
                    .map(|&s| (((p >> s) & 0xFF) as i64 - ((q >> s) & 0xFF) as i64).unsigned_abs())
                    .sum::<u64>()
            })
            .sum();
        total as f64 / (a.px.len() * 3) as f64
    }

    /// 逐段走过 JPEG，返回每一段扫描（SOS）里的分量数。
    fn scans(jpeg: &[u8]) -> Vec<u8> {
        let mut found = Vec::new();
        let mut i = 2;
        while i + 4 <= jpeg.len() {
            assert_eq!(jpeg[i], 0xFF, "段起点应是标记（位置 {i}）");
            let marker = jpeg[i + 1];
            if marker == 0xD9 {
                break;
            }
            let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
            i += 2 + len;
            if marker == 0xDA {
                found.push(jpeg[i - len + 2]);
                // 跳过熵编码的数据：一直到下一个既不是 FF00（填充）也不是 RSTn 的标记
                while i + 1 < jpeg.len() {
                    let (a, b) = (jpeg[i], jpeg[i + 1]);
                    if a == 0xFF && b != 0 && !(0xD0..=0xD7).contains(&b) {
                        break;
                    }
                    i += 1;
                }
            }
        }
        found
    }

    #[test]
    fn jpeg_stays_close_and_quality_changes_size() {
        let b = sample(96, 64, false);
        let big = encode(&still(&b), Format::Jpeg, &jpeg_at(95)).unwrap();
        let small = encode(&still(&b), Format::Jpeg, &jpeg_at(20)).unwrap();
        assert!(small.len() < big.len(), "{} vs {}", small.len(), big.len());
        let back = roundtrip(&b, Format::Jpeg, &jpeg_at(95));
        assert_eq!((back.w, back.h), (96, 64));
        assert!(back.opaque);
        // 高质量下平均误差很小
        let mean = mean_error(&b, &back);
        assert!(mean < 4.0, "平均误差 {mean}");
    }

    #[test]
    fn jpeg_is_written_as_one_interleaved_scan() {
        // 每个分量各占一段扫描的“非交错”写法合乎规范，却有不少解码器读不对
        // （包括本程序用的那个：宽度不是 16 的倍数的 4:2:0 图会出满屏绿色条纹），
        // 所以只写人人都认的交错单扫描
        for (w, h) in [(96, 64), (97, 61)] {
            for q in [20, 95] {
                let bytes =
                    encode(&still(&sample(w, h, false)), Format::Jpeg, &jpeg_at(q)).unwrap();
                assert_eq!(scans(&bytes), vec![3], "{w}×{h} 质量 {q}");
            }
        }
        let gray = Bitmap::from_gray8(
            33,
            17,
            &(0..33 * 17).map(|i| (i % 251) as u8).collect::<Vec<u8>>(),
        );
        let bytes = encode(&still(&gray), Format::Jpeg, &jpeg_at(50)).unwrap();
        assert_eq!(scans(&bytes), vec![1]);
    }

    #[test]
    fn jpeg_decodes_back_faithfully_at_every_quality_and_awkward_size() {
        // 宽高不是 16 的整数倍时，色度子采样（质量低于 90 就会用）的块排布最容易出错
        for (w, h) in [
            (97, 61),
            (33, 17),
            (16, 16),
            (17, 1),
            (1, 17),
            (130, 9),
            (200, 120),
        ] {
            let b = sample(w, h, false);
            for (q, limit) in [(10, 30.0), (50, 14.0), (75, 10.0), (95, 6.0)] {
                let back = roundtrip(&b, Format::Jpeg, &jpeg_at(q));
                let mean = mean_error(&b, &back);
                assert!(mean < limit, "{w}×{h} 质量 {q}：平均误差 {mean}");
            }
        }
    }

    #[test]
    fn optimized_huffman_tables_change_only_the_file_size() {
        // 优化表只换了熵编码这一层：量化后的系数一模一样，两份文件解出来必须逐像素相同。
        // 子采样（质量低于 90）、4:4:4、灰度，加上宽高不是 MCU 整数倍的各种尺寸，都要走一遍
        let gray = |w: usize, h: usize| {
            Bitmap::from_gray8(
                w,
                h,
                &(0..w * h)
                    .map(|i| ((i % w) * 3 + (i / w) * 5) as u8)
                    .collect::<Vec<u8>>(),
            )
        };
        let mut pictures = vec![gray(33, 17), gray(8, 8)];
        for (w, h) in [(97, 61), (16, 16), (17, 1), (1, 17), (130, 9), (200, 120)] {
            pictures.push(sample(w, h, false));
        }
        let load = |bytes: &[u8]| {
            let picture = codec::load_bytes(bytes, "x.jpg").unwrap();
            picture.frames.into_iter().next().unwrap().bmp
        };
        let qualities = [5, 50, 89, 90, 100];
        let mut smaller = 0;
        for b in &pictures {
            for q in qualities {
                let opts = jpeg_at(q);
                let optimized = encode(&still(b), Format::Jpeg, &opts).unwrap();
                let standard = jpeg::encode_with_standard_tables(b, &opts).unwrap();
                let what = format!("{}×{} 质量 {q}", b.w, b.h);
                assert_eq!(scans(&optimized), scans(&standard), "{what}：扫描结构");
                assert_same(&load(&optimized), &load(&standard), &what);
                smaller += usize::from(optimized.len() < standard.len());
            }
        }
        // 表按图像做，省下体积才是做这件事的理由（极小的图里 DHT 段本身占大头，不强求每份都变小）
        let total = pictures.len() * qualities.len();
        assert!(
            smaller * 4 >= total * 3,
            "{total} 份里只有 {smaller} 份变小了"
        );
    }

    #[test]
    fn optimized_huffman_tables_pay_off_on_a_photo_like_picture() {
        let b = sample(400, 300, false);
        for q in [30, 60, 85] {
            let opts = jpeg_at(q);
            let optimized = encode(&still(&b), Format::Jpeg, &opts).unwrap();
            let standard = jpeg::encode_with_standard_tables(&b, &opts).unwrap();
            assert!(
                optimized.len() * 100 < standard.len() * 98,
                "质量 {q}：优化后 {} 字节，标准表 {} 字节",
                optimized.len(),
                standard.len()
            );
        }
    }

    #[test]
    fn jpeg_flattens_transparency_onto_the_background() {
        let b = Bitmap::from_rgba8(16, 16, &[0u8; 16 * 16 * 4]);
        for (bg, want) in [(0xFFFFFF, 255u32), (0x000000, 0)] {
            let o = Options {
                background: bg,
                ..Options::default()
            };
            let back = roundtrip(&b, Format::Jpeg, &o);
            let c = (back.px[0] >> 8) & 0xFF;
            assert!(c.abs_diff(want) <= 3, "背景 {bg:06X} 得到 {c}");
        }
    }

    #[test]
    fn jpeg_gray_is_single_channel() {
        let g = Bitmap::from_gray8(
            32,
            32,
            &(0..1024).map(|i| (i % 251) as u8).collect::<Vec<u8>>(),
        );
        let bytes = encode(&still(&g), Format::Jpeg, &Options::default()).unwrap();
        assert_eq!(component_count(&bytes), 1, "灰度图只有一个分量");
        let back = roundtrip(&g, Format::Jpeg, &Options::default());
        assert!(back.is_gray());
    }

    #[test]
    fn jpeg_rejects_oversize_images() {
        let b = Bitmap::from_argb(70_000, 1, vec![0xFF000000; 70_000], true);
        let e = encode(&still(&b), Format::Jpeg, &Options::default()).unwrap_err();
        assert!(e.contains("65535"), "{e}");
    }

    #[cfg(feature = "legacy")]
    #[test]
    fn bmp_roundtrips_in_24_bit_with_every_row_padding() {
        let o = Options::default();
        // 行宽 ×3 字节除以 4 的余数依次为 3、1、3、0：把各种填充都走一遍
        for (w, h) in [(37usize, 9usize), (13, 25), (1, 300), (4, 80)] {
            let b = distinct(w, h);
            assert_same(&b, &roundtrip(&b, Format::Bmp, &o), &format!("{w}x{h}"));
        }
    }

    #[cfg(feature = "legacy")]
    #[test]
    fn bmp_uses_8_bit_for_gray_and_small_palettes_and_flattens_transparency() {
        let o = Options::default();
        let g = Bitmap::from_gray8(9, 4, &(0..36).map(|i| i * 7).collect::<Vec<u8>>());
        assert_same(&g, &roundtrip(&g, Format::Bmp, &o), "gray 8-bit");
        let bytes = encode(&still(&g), Format::Bmp, &o).unwrap();
        assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 8, "每像素位数");
        // 带透明：叠到白色背景上，结果不透明
        let t = Bitmap::from_rgba8(2, 1, &[255, 0, 0, 0, 0, 0, 255, 255]);
        let back = roundtrip(&t, Format::Bmp, &o);
        assert!(back.opaque);
        assert_eq!(back.px, vec![0xFFFFFFFF, 0xFF0000FF]);
    }

    #[test]
    fn bmp_headers_are_consistent() {
        // 5 像素宽，每行 15 字节补到 16；60 行
        let b = distinct(5, 60);
        let bytes = encode(&still(&b), Format::Bmp, &Options::default()).unwrap();
        assert_eq!(&bytes[..2], b"BM");
        let le = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(le(2), bytes.len(), "文件长度字段");
        assert_eq!(le(10), 54, "像素数据偏移");
        assert_eq!(le(34), 16 * 60, "像素数据长度");
        assert_eq!(bytes.len(), 54 + 16 * 60);
    }

    #[cfg(feature = "tiff")]
    #[test]
    fn tiff_is_lossless_with_and_without_alpha() {
        let o = Options::default();
        for alpha in [false, true] {
            let b = sample(33, 17, alpha);
            assert_same(&b, &roundtrip(&b, Format::Tiff, &o), "tiff");
        }
        let g = Bitmap::from_gray8(6, 2, &(0..12).map(|i| i * 20).collect::<Vec<u8>>());
        assert_same(&g, &roundtrip(&g, Format::Tiff, &o), "tiff gray");
    }

    #[cfg(feature = "webp")]
    #[test]
    fn webp_lossless_roundtrips_and_checks_limits() {
        let o = Options::default();
        for alpha in [false, true] {
            let b = sample(40, 30, alpha);
            assert_same(&b, &roundtrip(&b, Format::Webp, &o), "webp");
        }
        let g = Bitmap::from_gray8(6, 2, &(0..12).map(|i| i * 20).collect::<Vec<u8>>());
        assert_same(&g, &roundtrip(&g, Format::Webp, &o), "webp gray");
        let wide = Bitmap::from_argb(20_000, 1, vec![0xFF000000; 20_000], true);
        let e = encode(&still(&wide), Format::Webp, &o).unwrap_err();
        assert!(e.contains("16384"), "{e}");
    }

    #[cfg(feature = "gif")]
    #[test]
    fn gif_keeps_small_palettes_exactly_including_transparency() {
        let px: Vec<u32> = (0..100u32)
            .map(|i| match i % 3 {
                0 => 0xFF_FF0000,
                1 => 0,
                _ => 0xFF_0000FF,
            })
            .collect();
        let b = Bitmap::from_argb(10, 10, px, false);
        assert_same(&b, &roundtrip(&b, Format::Gif, &Options::default()), "gif");
    }

    #[cfg(feature = "gif")]
    #[test]
    fn gif_quantizes_photos_to_something_close() {
        let b = sample(64, 48, false);
        let back = roundtrip(&b, Format::Gif, &Options::default());
        assert_eq!((back.w, back.h), (64, 48));
        let err: u64 = b
            .px
            .iter()
            .zip(&back.px)
            .map(|(&p, &q)| {
                [16, 8, 0]
                    .iter()
                    .map(|&s| (((p >> s) & 0xFF) as i64 - ((q >> s) & 0xFF) as i64).unsigned_abs())
                    .sum::<u64>()
            })
            .sum();
        let mean = err as f64 / (64.0 * 48.0 * 3.0);
        assert!(mean < 12.0, "平均误差 {mean}");
    }

    #[cfg(feature = "gif")]
    #[test]
    fn gif_writes_every_frame_with_its_delay() {
        let a = Bitmap::from_argb(4, 4, vec![0xFF_FF0000; 16], true);
        let b = Bitmap::from_argb(4, 4, vec![0xFF_00FF00; 16], true);
        let frames = [
            Frame {
                bmp: &a,
                delay: Duration::from_millis(120),
            },
            Frame {
                bmp: &b,
                delay: Duration::from_millis(250),
            },
        ];
        let bytes = encode(&frames, Format::Gif, &Options::default()).unwrap();
        let d = codec::load_bytes(&bytes, "x.gif").unwrap();
        assert_eq!(d.frames.len(), 2);
        assert_eq!(d.frames[0].bmp.px[0], 0xFF_FF0000);
        assert_eq!(d.frames[1].bmp.px[0], 0xFF_00FF00);
        assert_eq!(d.frames[0].delay, Duration::from_millis(120));
        assert_eq!(d.frames[1].delay, Duration::from_millis(250));
    }

    #[cfg(feature = "gif")]
    #[test]
    fn gif_rejects_mismatched_frame_sizes() {
        let a = Bitmap::from_argb(4, 4, vec![0xFF_FF0000; 16], true);
        let b = Bitmap::from_argb(5, 4, vec![0xFF_00FF00; 20], true);
        let frames = [
            Frame {
                bmp: &a,
                delay: Duration::ZERO,
            },
            Frame {
                bmp: &b,
                delay: Duration::ZERO,
            },
        ];
        assert!(encode(&frames, Format::Gif, &Options::default()).is_err());
    }

    #[test]
    fn static_formats_use_only_the_first_frame() {
        let a = Bitmap::from_argb(3, 2, vec![0xFF_102030; 6], true);
        let b = Bitmap::from_argb(9, 9, vec![0xFF_FFFFFF; 81], true);
        let frames = [
            Frame {
                bmp: &a,
                delay: Duration::ZERO,
            },
            Frame {
                bmp: &b,
                delay: Duration::ZERO,
            },
        ];
        let bytes = encode(&frames, Format::Png, &Options::default()).unwrap();
        let d = codec::load_bytes(&bytes, "x.png").unwrap();
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (3, 2));
        assert_eq!(d.frames.len(), 1);
    }

    #[test]
    fn empty_input_is_an_error() {
        assert!(encode(&[], Format::Png, &Options::default()).is_err());
    }

    #[test]
    fn every_format_reckons_with_memory_for_encoding() {
        for format in Format::ALL {
            // 至少要有一份转成各格式像素排布的拷贝；没有哪种格式会估成“不要内存”
            assert!(format.extra_bytes_per_pixel() >= 4, "{format:?}");
        }
    }

    #[test]
    fn formats_are_found_by_extension() {
        assert_eq!(Format::from_ext("PNG"), Some(Format::Png));
        assert_eq!(Format::from_ext("jpeg"), Some(Format::Jpeg));
        assert_eq!(Format::from_ext("JFIF"), Some(Format::Jpeg));
        assert_eq!(Format::from_ext("dib"), Some(Format::Bmp));
        assert_eq!(Format::from_ext("txt"), None);
        assert_eq!(Format::from_ext(""), None);
        #[cfg(feature = "tiff")]
        assert_eq!(
            Format::from_path(Path::new("C:/a/b.Tif")),
            Some(Format::Tiff)
        );
        assert_eq!(Format::from_path(Path::new("noext")), None);
    }

    #[test]
    fn every_format_lists_unique_lowercase_extensions_that_map_back() {
        let mut seen: Vec<&str> = Vec::new();
        for &f in Format::ALL {
            assert!(!f.exts().is_empty() && !f.label().is_empty());
            for &e in f.exts() {
                assert_eq!(e, e.to_ascii_lowercase());
                assert!(!seen.contains(&e), "{e} 重复");
                seen.push(e);
                assert_eq!(Format::from_ext(e), Some(f));
            }
        }
        assert_eq!(
            Format::ALL.iter().filter(|f| f.animated()).count(),
            usize::from(cfg!(feature = "gif"))
        );
    }

    #[test]
    fn written_formats_are_all_readable_by_this_build() {
        // 能写的格式，自己必须读得回来：扩展名清单要对得上
        for &f in Format::ALL {
            for &e in f.exts() {
                // BMP 的写出器是自带的，读取却要 legacy 特性
                if e == "bmp" && !cfg!(feature = "legacy") {
                    continue;
                }
                assert!(codec::is_image_ext(e), "{e} 写得出却读不了");
            }
        }
    }

    #[test]
    fn unused_path_skips_existing_names() {
        let dir = std::env::temp_dir().join(format!("pikna-encode-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(unused_path(&dir, "pic", "png"), dir.join("pic.png"));
        fs::write(dir.join("pic.png"), b"x").unwrap();
        assert_eq!(unused_path(&dir, "pic", "png"), dir.join("pic (2).png"));
        fs::write(dir.join("pic (2).png"), b"x").unwrap();
        assert_eq!(unused_path(&dir, "pic", "png"), dir.join("pic (3).png"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// 不做任何事的“顶替之前”回调。
    fn nothing(_: &Path) -> io::Result<()> {
        Ok(())
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn write_file_replaces_atomically_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("pikna-write-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        write_file_with(&path, b"first", nothing).unwrap();
        write_file_with(&path, b"second, longer", nothing).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second, longer");
        assert_eq!(names_in(&dir), ["out.bin"], "不应残留临时文件");
        // 目录不存在：报错且不留东西
        assert!(write_file_with(&dir.join("nope").join("x.bin"), b"x", nothing).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_old_file_is_offered_before_it_is_replaced_and_only_if_it_exists() {
        let dir = std::env::temp_dir().join(format!("pikna-keep-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        // 目标还不存在：不调用
        let mut calls = 0;
        write_file_with(&path, b"first", |_| {
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 0);
        // 已存在：调用一次，那时旧内容还在原处、新内容已经写好在临时文件里
        let seen = std::cell::RefCell::new(None);
        write_file_with(&path, b"second", |old| {
            let temp: Vec<String> = names_in(&dir)
                .into_iter()
                .filter(|n| n.starts_with(".pikna-"))
                .collect();
            *seen.borrow_mut() = Some((old.to_path_buf(), fs::read(old)?, temp));
            Ok(())
        })
        .unwrap();
        let (old, content, temp) = seen.into_inner().unwrap();
        assert_eq!(old, path);
        assert_eq!(content, b"first", "顶替之前旧内容还在");
        assert_eq!(temp.len(), 1, "新内容此时已经完整写在临时文件里");
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refusal_to_replace_keeps_the_old_file_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("pikna-refuse-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        fs::write(&path, b"precious").unwrap();
        let err = write_file_with(&path, b"new", |_| {
            Err(io::Error::other("无法把旧文件放进回收站"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("回收站"));
        assert_eq!(fs::read(&path).unwrap(), b"precious", "旧文件原样留着");
        assert_eq!(names_in(&dir), ["out.bin"], "临时文件清掉了");
        let _ = fs::remove_dir_all(&dir);
    }
}
