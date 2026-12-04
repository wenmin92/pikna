//! 解码入口：按文件头（扩展名只做辅助）识别格式，输出预乘 ARGB 位图，可含多帧（动画）。
//! 带 ICC 配置文件的图像在出口处统一换成 sRGB，后面的显示、编辑、保存都只面对 sRGB。
//!
//! 内置解码器是纯 Rust 实现，按特性开关编译，不依赖系统库；内置覆盖不到、
//! 或内置解码失败时，交给系统的解码器：Windows 的 WIC（HEIC / AVIF / 相机原片 / JPEG XR 等，
//! 取决于系统里装了哪些编解码器），macOS 的 ImageIO 与其他系统上运行时加载的 libheif
//! （只管 HEIC / AVIF）。HEVC 与 AV1 的解码器背着专利、体积也大，不放进成品。

#[cfg(feature = "legacy")]
mod ani;
mod anim;
#[cfg(feature = "aseprite")]
mod aseprite;
#[cfg(feature = "blend")]
mod blend;
#[cfg(feature = "dds")]
mod blp;
mod comment;
#[cfg(feature = "dds")]
mod dds;
#[cfg(feature = "eps")]
mod eps;
pub(crate) mod exif;
#[cfg(feature = "exr")]
mod exr;
#[cfg(feature = "film")]
mod film;
#[cfg(feature = "fits")]
mod fits;
#[cfg(feature = "gif")]
mod gif;
#[cfg(feature = "xcf")]
mod gimpdata;
#[cfg(any(
    feature = "svg",
    feature = "metafile",
    feature = "xcf",
    feature = "blend"
))]
mod gzip;
#[cfg(feature = "hdr")]
mod hdr;
#[cfg(all(unix, not(target_os = "macos")))]
mod heif;
pub(crate) mod icc;
#[cfg(feature = "legacy")]
mod icns;
#[cfg(target_os = "macos")]
mod imageio;
#[cfg(feature = "isolated")]
mod isolated;
#[cfg(feature = "jp2")]
mod jp2;
pub(crate) mod jpeg;
#[cfg(feature = "jxl")]
mod jxl;
mod kind;
#[cfg(feature = "ktx")]
mod ktx;
#[cfg(feature = "legacy")]
mod legacy;
#[cfg(feature = "metafile")]
mod metafile;
#[cfg(feature = "pdf")]
mod pdf;
mod png;
#[cfg(any(feature = "eps", feature = "projects"))]
mod preview;
#[cfg(feature = "projects")]
mod project;
#[cfg(feature = "psd")]
mod psd;
#[cfg(feature = "raw")]
mod raw;
#[cfg(feature = "retro")]
mod retro;
#[cfg(feature = "svg")]
mod svg;
#[cfg(feature = "tiff")]
mod tiff;
mod tile;
#[cfg(any(feature = "psd", feature = "hdr", feature = "dds", feature = "exr"))]
mod tonemap;
#[cfg(feature = "dds")]
mod vtf;
#[cfg(feature = "webp")]
mod webp;
#[cfg(windows)]
mod wic;
#[cfg(feature = "xcf")]
mod xcf;
/// Zstandard 解压：Blender、KTX2 与 `.tar.zst` 压缩包（见 `archive::tar`）共用。
#[cfg(feature = "zstd")]
pub(crate) mod zstd;

#[cfg(test)]
mod describe_tests;
#[cfg(test)]
mod fixture_tests;
#[cfg(test)]
mod fuzz_tests;

use std::fmt;
use std::path::Path;
use std::time::Duration;

use pikna_raster::Bitmap;

use crate::memory;
use crate::meta::Metadata;

pub(crate) use kind::RAW_EXTS;
use kind::*;
pub use kind::{image_exts, is_image_ext};
pub use tile::{Tile, Vector};

/// 单张图像像素数上限，防止损坏文件申请超大内存（约 2.7 亿像素）。
pub(crate) const MAX_PIXELS: usize = 1 << 28;

use crate::i18n::{reason, tr, tr_fmt};
/// 本进程是不是被主进程拉起来替它做一件有风险的活（见 [`isolated`]）：是就做完，返回退出码；
/// 不是返回 `None`，照常启动。
#[cfg(feature = "isolated")]
pub(crate) use isolated::serve as serve_isolated;

/// 没有需要另起进程的格式：谁也不会被这样拉起来。
#[cfg(not(feature = "isolated"))]
pub(crate) fn serve_isolated(_args: &[std::ffi::OsString]) -> Option<i32> {
    None
}

pub struct Frame {
    pub bmp: Bitmap,
    /// 本帧显示时长；静态图像无意义。
    pub delay: Duration,
}

/// 逐页渲染的文档（PDF、AI）里的一页：文档一次只渲一页，翻页时再去要另一页（见 [`load_page`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocPage {
    /// 这一页的页码，从 0 数起。
    pub index: usize,
    /// 文档一共几页（至少 2：只有一页的文档没有页可翻）。
    pub count: usize,
}

pub struct Decoded {
    /// 至少一帧；多于一帧即动画，除非 `paged`。
    pub frames: Vec<Frame>,
    /// 这些帧是文档的各页（多页 TIFF），不是动画：不自动播放，翻页按页算。
    pub paged: bool,
    /// 逐页渲染的文档才有：这张图是其中的哪一页、共几页（此时 `frames` 里只有这一页，`paged` 也为真）。
    /// 多页 TIFF 把各页都解出来放进 `frames`，不走这里。
    pub doc: Option<DocPage>,
    /// 给人看的格式名（“PNG”“JPEG”……）；空串是没有格式可说（粘贴来的图，见 [`crate::source::Source::decode`]）。
    pub format: &'static str,
    /// 需要告知用户的情况（例如动画被截断）。
    pub note: Option<String>,
    /// 文件自带的 EXIF 与 ICC 配置文件（支持的格式才有）；保存、转换时可以原样带上。
    pub meta: Metadata,
    /// 这些像素是直接从一个 JPEG 文件的系数解出来的，并按这个 EXIF 方向（1..=8，没有标签当 1）摆正过：
    /// 存回 JPEG 时可以不经过像素，直接在系数上重做（见 [`crate::lossless`]）。
    /// 别的格式、系统解码器解的 JPEG 都是 `None`。
    pub jpeg_orientation: Option<u8>,
    /// 这些像素是矢量内容（SVG、PDF）按一个固定尺寸渲出来的：留着内容，放大之后好按当前倍率再渲清晰的一块
    /// （见 `codec/tile.rs`）。别的格式、太大的文件是 `None`。
    pub vector: Option<Vector>,
}

impl Decoded {
    /// 一段解码结果。不带元数据：需要的话，解码器随后自己填 `meta`。
    pub(crate) fn of(frames: Vec<Frame>, format: &'static str, note: Option<String>) -> Self {
        Self {
            frames,
            paged: false,
            doc: None,
            format,
            note,
            meta: Metadata::default(),
            jpeg_orientation: None,
            vector: None,
        }
    }

    fn still(format: &'static str, bmp: Bitmap) -> Self {
        Self::of(
            vec![Frame {
                bmp,
                delay: Duration::ZERO,
            }],
            format,
            None,
        )
    }
}

#[derive(Debug)]
pub enum Error {
    /// 文件头不属于任何已启用的内置格式。
    Unrecognized,
    /// 格式已识别，但解码失败（文件损坏，或用到了不支持的特性）。
    Failed(String),
}

impl Error {
    /// 给人看的原因：解码失败是原话，没认出格式是统一的一句。
    /// 套着别的解码器的格式（ICNS 里的 PNG、ANI 里的图标）拿它把内层的话转述出来；
    /// 按页取文档（PDF、TIFF）时，失败的原因也是这样交给调用方的。
    #[cfg(any(
        feature = "legacy",
        feature = "pdf",
        feature = "tiff",
        feature = "retro"
    ))]
    pub(crate) fn reason(&self) -> &str {
        match self {
            Error::Failed(text) => text,
            Error::Unrecognized => tr("不是能识别的图像"),
        }
    }
}

/// `map_err(fail("PNG"))`：给底层错误加上格式名。底层库的原话是英文的，先换成界面语言（见 [`reason::decoder`]）。
pub(crate) fn fail<E: fmt::Display>(format: &'static str) -> impl FnOnce(E) -> Error {
    move |e| Error::Failed(format!("{format}: {}", reason::decoder(&e.to_string())))
}

/// 同 [`fail`]，用于只实现了 `Debug` 的错误类型。
pub(crate) fn fail_debug<E: fmt::Debug>(format: &'static str) -> impl FnOnce(E) -> Error {
    move |e| Error::Failed(format!("{format}: {}", reason::decoder(&format!("{e:?}"))))
}

/// 校验尺寸，避免申请超大内存：超过 [`MAX_PIXELS`] 不收；没超，但眼下的可用内存装不下的也不收
/// （申请失败会让整个程序被直接结束，见 [`crate::memory`]）。
pub(crate) fn check_size(w: usize, h: usize) -> Result<(), Error> {
    check_size_within(w, h, memory::available())
}

/// [`check_size`] 的内核：可用内存由调用方给，方便测试。
fn check_size_within(w: usize, h: usize, available: Option<u64>) -> Result<(), Error> {
    if w == 0 || h == 0 {
        return Err(Error::Failed(tr("图像尺寸为 0").into()));
    }
    let pixels = w
        .checked_mul(h)
        .filter(|&n| n <= MAX_PIXELS)
        .ok_or_else(|| Error::Failed(tr("图像尺寸过大").into()))?;
    memory::check(
        pixels as u64 * memory::DECODE_BYTES_PER_PIXEL,
        available,
        &tr_fmt!("打开这张 {w}×{h} 的图", w = w, h = h),
    )
    .map_err(Error::Failed)
}

/// 校验尺寸与缓冲区长度，避免位图构造时越界。
pub(crate) fn check(w: usize, h: usize, channels: usize, len: usize) -> Result<(), Error> {
    check_size(w, h)?;
    if len < w * h * channels {
        return Err(Error::Failed(tr("解码数据不完整").into()));
    }
    Ok(())
}

/// 内嵌预览长边达到这个像素数才算“够看”，不够就改用系统解码器解完整图像。
const USABLE_PREVIEW_EDGE: usize = 1000;

fn decode_hint(data: &[u8], ext: Option<&str>) -> Result<Decoded, Error> {
    match sniff(data, ext).ok_or(Error::Unrecognized)? {
        Kind::Png => png::decode(data),
        Kind::Jpeg => jpeg::decode(data),
        #[cfg(feature = "gif")]
        Kind::Gif => gif::decode(data),
        #[cfg(feature = "webp")]
        Kind::Webp => webp::decode(data),
        #[cfg(feature = "legacy")]
        Kind::Legacy(format) => legacy::decode(data, format),
        #[cfg(feature = "legacy")]
        Kind::Icns => icns::decode(data),
        #[cfg(feature = "legacy")]
        Kind::Ani => ani::decode(data),
        #[cfg(feature = "tiff")]
        Kind::Tiff => tiff::decode(data),
        #[cfg(feature = "jxl")]
        Kind::Jxl => jxl::decode(data),
        #[cfg(feature = "psd")]
        Kind::Psd => psd::decode(data),
        #[cfg(feature = "hdr")]
        Kind::Hdr => hdr::decode(data),
        #[cfg(feature = "dds")]
        Kind::Dds => dds::decode(data),
        #[cfg(feature = "dds")]
        Kind::Vtf => vtf::decode(data),
        #[cfg(feature = "dds")]
        Kind::Blp => blp::decode(data),
        #[cfg(feature = "ktx")]
        Kind::Ktx => ktx::decode(data),
        #[cfg(feature = "exr")]
        Kind::Exr => exr::decode(data),
        #[cfg(feature = "film")]
        Kind::Film(format) => film::decode(data, format),
        #[cfg(feature = "fits")]
        Kind::Fits => fits::decode(data),
        #[cfg(feature = "jp2")]
        Kind::Jp2 => jp2::decode(data),
        #[cfg(feature = "retro")]
        Kind::Retro(format) => retro::decode(data, format),
        #[cfg(feature = "svg")]
        Kind::Svg => svg::decode(data),
        #[cfg(feature = "pdf")]
        Kind::Pdf => pdf::decode(data, ext, 0),
        #[cfg(feature = "eps")]
        Kind::Eps => eps::decode(data),
        #[cfg(feature = "metafile")]
        Kind::Metafile => metafile::decode(data),
        #[cfg(feature = "xcf")]
        Kind::Xcf => xcf::decode(data),
        #[cfg(feature = "xcf")]
        Kind::GimpData(format) => gimpdata::decode(data, format),
        #[cfg(feature = "aseprite")]
        Kind::Aseprite => aseprite::decode(data),
        #[cfg(feature = "blend")]
        Kind::Blend => blend::decode(data),
        #[cfg(feature = "projects")]
        Kind::Project(project) => project::decode(data, project),
        Kind::System => Err(Error::Unrecognized),
    }
}

/// 只用内置解码器解码内存中的数据。
#[cfg(test)]
fn decode(data: &[u8]) -> Result<Decoded, Error> {
    decode_hint(data, None)
}

#[cfg(windows)]
fn system(path: &Path) -> Result<Decoded, String> {
    wic::decode(path)
}

/// 非 Windows：只有 HEIF 家族有系统解码器。相机原片与 JPEG XR 都没有，也就不必白读一遍文件。
#[cfg(not(windows))]
fn system(path: &Path) -> Result<Decoded, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if !ext.as_deref().is_some_and(|e| HEIF_EXTS.contains(&e)) {
        return Err(tr("无法识别的图像格式").into());
    }
    let data = read_file(path)?;
    system_bytes(&data, ext.as_deref())
}

#[cfg(windows)]
fn system_bytes(data: &[u8], ext: Option<&str>) -> Result<Decoded, String> {
    wic::decode_bytes(data, ext)
}

/// 非 Windows：按文件头认 HEIF 家族，其余的系统解码器也不认识。
#[cfg(not(windows))]
fn system_bytes(data: &[u8], _ext: Option<&str>) -> Result<Decoded, String> {
    match heif_codec(data) {
        Some(codec) => system_heif(data, codec),
        None => Err(tr("无法识别的图像格式").into()),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_heif(data: &[u8], codec: HeifCodec) -> Result<Decoded, String> {
    heif::decode(data, codec)
}

#[cfg(target_os = "macos")]
fn system_heif(data: &[u8], codec: HeifCodec) -> Result<Decoded, String> {
    imageio::decode(data, codec)
}

/// 内置解码器没能解开 `path`（内容已经读进了 `data`）之后，回退到系统解码器。
#[cfg(windows)]
fn system_fallback(path: &Path, _data: &[u8], _ext: Option<&str>) -> Result<Decoded, String> {
    wic::decode(path)
}

#[cfg(not(windows))]
fn system_fallback(_path: &Path, data: &[u8], ext: Option<&str>) -> Result<Decoded, String> {
    system_bytes(data, ext)
}

/// 相机原片：内嵌预览够大就直接用（瞬间打开，各平台一致）；太小或没有，
/// 就让系统解码器去解完整图像；系统解码器也不行，再退回那张小预览。
fn pick_raw(
    preview: Result<Decoded, Error>,
    system: impl FnOnce() -> Result<Decoded, String>,
) -> Result<Decoded, String> {
    match preview {
        Ok(d) if d.frames[0].bmp.w.max(d.frames[0].bmp.h) >= USABLE_PREVIEW_EDGE => Ok(d),
        Ok(small) => Ok(system().unwrap_or(small)),
        Err(first) => system().map_err(|sys| match first {
            // 取不到预览：系统给出的原因更有参考价值
            Error::Unrecognized => sys,
            // 预览存在但解不开：具体原因更有参考价值
            Error::Failed(msg) => msg,
        }),
    }
}

fn load_raw_bytes(data: &[u8], ext: Option<&str>) -> Result<Decoded, String> {
    #[cfg(feature = "raw")]
    let preview = raw::decode_bytes(data);
    #[cfg(not(feature = "raw"))]
    let preview = Err(Error::Unrecognized);
    pick_raw(preview, || system_bytes(data, ext))
}

fn load_raw(path: &Path) -> Result<Decoded, String> {
    #[cfg(feature = "raw")]
    let preview = raw::decode(path);
    #[cfg(not(feature = "raw"))]
    let preview = Err(Error::Unrecognized);
    pick_raw(preview, || system(path))
}

/// 色彩管理：带着 ICC 配置文件、而且不是 sRGB 的图像（手机照片的 Display P3、相机的 Adobe RGB 等）
/// 在这里换成 sRGB。此后显示、编辑、保存都当它是 sRGB，所以也不再带那份配置文件。
///
/// 配置文件本来就是 sRGB、或者是认不出的（查找表型、CMYK 等），像素原样放过，配置文件仍跟着图走。
/// 无损 JPEG 保存拷贝的是原文件的数据段，不经过这里的像素，不受影响。
fn into_srgb(mut d: Decoded) -> Decoded {
    let Some(conv) = d.meta.icc.as_deref().and_then(icc::to_srgb) else {
        return d;
    };
    for frame in &mut d.frames {
        conv.apply(&mut frame.bmp);
    }
    // 配置文件不再跟着图走，但看图的人想知道它原来是什么（空串：没有名字）
    d.meta.converted_from = d
        .meta
        .icc
        .take()
        .map(|p| icc::description(&p).unwrap_or_default());
    d
}

/// 读取并解码一个文件，颜色统一换成 sRGB（见 [`into_srgb`]）。
///
/// 相机原片见 [`pick_raw`]；HEIF / AVIF 等内置解码不了的格式直接交给系统解码器；
/// 其余先用内置解码器，内置不认识或解码失败时再回退到系统解码器。
pub fn load(path: &Path) -> Result<Decoded, String> {
    load_as_is(path).map(into_srgb)
}

/// 把整个文件读进内存。先看装不装得下：装不下，分配失败会让整个程序被直接结束（见 [`crate::memory`]）；
/// 拿错文件（几 GiB 的视频改了扩展名之类）并不少见，这时候只该说一句内存不足。
fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    read_file_within(path, memory::available())
}

/// [`read_file`] 的内核：可用内存由调用方给，方便测试。
fn read_file_within(path: &Path, available: Option<u64>) -> Result<Vec<u8>, String> {
    if let Ok(meta) = std::fs::metadata(path) {
        memory::check(meta.len(), available, tr("读入这个文件"))?;
    }
    std::fs::read(path).map_err(|e| tr_fmt!("读取失败: {e}", e = e))
}

/// 路径的小写扩展名。
fn path_ext(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

/// 条目名（可能带目录，用 `/` 分隔）的小写扩展名。
fn name_ext(name: &str) -> Option<String> {
    name.rsplit('/')
        .next()
        .and_then(|file| file.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
}

fn load_as_is(path: &Path) -> Result<Decoded, String> {
    let ext = path_ext(path);
    let ext = ext.as_deref();
    if ext.is_some_and(is_raw_ext) {
        return load_raw(path);
    }
    if ext.is_some_and(is_system_ext) {
        return system(path);
    }
    // 场景文件可以有几 GiB，要的缩略图却在最前面：直接从文件里读，不整个读进内存
    #[cfg(feature = "blend")]
    if ext == Some("blend") {
        match blend::load(path) {
            // 开头不是 .blend 的任何一种样子（改了扩展名的别的文件）：往下照常处理
            Err(Error::Unrecognized) => {}
            Ok(decoded) => return Ok(decoded),
            Err(Error::Failed(why)) => return Err(why),
        }
    }
    // Quake II 的 WAL 不带调色板，要到文件周围去找 colormap.pcx，所以得知道文件在哪儿，不走按字节解码的通路
    #[cfg(feature = "retro")]
    if ext == Some("wal") {
        match retro::load_wal(path) {
            // 内容不像 WAL（改了扩展名的别的文件）：往下照常处理
            Err(Error::Unrecognized) => {}
            Ok(decoded) => return Ok(decoded),
            Err(Error::Failed(why)) => return Err(why),
        }
    }
    let data = read_file(path)?;
    match decode_hint(&data, ext) {
        Ok(d) => Ok(d),
        Err(first) => match system_fallback(path, &data, ext) {
            Ok(d) => Ok(d),
            Err(sys) => Err(match first {
                // 内置不认识：系统给出的原因更有参考价值
                Error::Unrecognized => sys,
                // 已识别但失败：内置的具体原因更有参考价值
                Error::Failed(msg) => msg,
            }),
        },
    }
}

/// 解码已经在内存里的数据（例如压缩包里读出的条目）。
///
/// `name` 只用来取扩展名做辅助判断，路由规则与 [`load`] 相同；颜色同样统一换成 sRGB。
pub fn load_bytes(data: &[u8], name: &str) -> Result<Decoded, String> {
    load_bytes_as_is(data, name).map(into_srgb)
}

fn load_bytes_as_is(data: &[u8], name: &str) -> Result<Decoded, String> {
    let ext = name_ext(name);
    let ext = ext.as_deref();
    if ext.is_some_and(is_raw_ext) {
        return load_raw_bytes(data, ext);
    }
    if ext.is_some_and(is_system_ext) {
        return system_bytes(data, ext);
    }
    match decode_hint(data, ext) {
        Ok(d) => Ok(d),
        Err(first) => system_bytes(data, ext).map_err(|sys| match first {
            Error::Unrecognized => sys,
            Error::Failed(msg) => msg,
        }),
    }
}

/// 读取并解码文档（PDF、AI、多页 TIFF、DCX）的第 `page` 页（从 0 数起）。PDF、AI 与 DCX 一次只解一页，翻页就是再要另一页；
/// 多页 TIFF 平时是一次载入各页的（见 [`load`]），这里只解要的那一页，画布是那一页自己的大小。
/// 别的格式没有页可翻，当作错误。
pub fn load_page(path: &Path, page: usize) -> Result<Decoded, String> {
    let ext = path_ext(path);
    decode_page(&read_file(path)?, ext.as_deref(), page)
}

/// 同 [`load_page`]，数据已经在内存里（例如压缩包里读出的条目）；`name` 只用来取扩展名。
pub fn load_bytes_page(data: &[u8], name: &str, page: usize) -> Result<Decoded, String> {
    decode_page(data, name_ext(name).as_deref(), page)
}

/// 读一张图的第一帧（命令行上的识别、贴图这类只要一幅画面的用处）。`page` 是文档的哪一页
/// （从 0 数起；没有页的格式只认第一页，`None` 也是第一页）。
pub fn load_first_frame(path: &Path, page: Option<usize>) -> Result<Bitmap, String> {
    let paged = path_ext(path).as_deref().is_some_and(is_paged_ext);
    let decoded = match page {
        Some(page) if paged || page > 0 => load_page(path, page)?,
        _ => load(path)?,
    };
    first_frame(decoded)
}

/// 解码结果里的第一帧；一帧也没有（不该发生）当作错误。
pub fn first_frame(decoded: Decoded) -> Result<Bitmap, String> {
    decoded
        .frames
        .into_iter()
        .next()
        .map(|frame| frame.bmp)
        .ok_or_else(|| tr("图里没有画面").to_string())
}

/// 这个扩展名的文件可能分页：只有 PDF、AI、TIFF 与 DCX 有“页”，别的格式（一张图、一段动画）不必去数。
pub fn is_paged_ext(ext: &str) -> bool {
    matches!(ext, "pdf" | "ai" | "tif" | "tiff" | "dcx")
}

/// 文件一共几页：PDF、AI、多页 TIFF 与 DCX 有页，别的格式算 1 页（不读文件）。
/// 数不出来（文件坏了、设了打开密码的 PDF……）是 `Err`，附原因。
pub fn page_count(path: &Path) -> Result<usize, String> {
    let ext = path_ext(path);
    if !ext.as_deref().is_some_and(is_paged_ext) {
        return Ok(1);
    }
    count_pages(&read_file(path)?, ext.as_deref())
}

/// 同 [`page_count`]，数据已经在内存里（例如压缩包里读出的条目）；`name` 只用来取扩展名。
pub fn page_count_bytes(data: &[u8], name: &str) -> Result<usize, String> {
    let ext = name_ext(name);
    if !ext.as_deref().is_some_and(is_paged_ext) {
        return Ok(1);
    }
    count_pages(data, ext.as_deref())
}

/// 只有认得出是分页的文档，才有页：相机原片（多半是 TIFF 的壳）与 HEIF 之类交给系统解码的格式，不是。
fn paged_kind(data: &[u8], ext: Option<&str>) -> Option<Kind> {
    if ext.is_some_and(is_system_ext) {
        None
    } else {
        sniff(data, ext)
    }
}

fn count_pages(data: &[u8], ext: Option<&str>) -> Result<usize, String> {
    match paged_kind(data, ext) {
        #[cfg(feature = "pdf")]
        Some(Kind::Pdf) => pdf::page_count(data),
        #[cfg(feature = "tiff")]
        Some(Kind::Tiff) => tiff::page_count(data).map_err(|e| e.reason().to_owned()),
        #[cfg(feature = "retro")]
        Some(Kind::Retro(retro::Format::Dcx)) => {
            retro::page_count(data).map_err(|e| e.reason().to_owned())
        }
        _ => Ok(1),
    }
}

fn decode_page(data: &[u8], ext: Option<&str>, page: usize) -> Result<Decoded, String> {
    match paged_kind(data, ext) {
        #[cfg(feature = "pdf")]
        Some(Kind::Pdf) => pdf::decode(data, ext, page).map_err(|e| e.reason().to_owned()),
        #[cfg(feature = "tiff")]
        Some(Kind::Tiff) => tiff::decode_page(data, page)
            .map(into_srgb)
            .map_err(|e| e.reason().to_owned()),
        #[cfg(feature = "retro")]
        Some(Kind::Retro(retro::Format::Dcx)) => {
            retro::decode_page(data, page).map_err(|e| e.reason().to_owned())
        }
        _ => {
            let _ = page;
            Err(tr("这个文件不是分页的文档").into())
        }
    }
}

/// 测试用：在 JPEG 的 SOI 之后插入一个只含方向标签的 EXIF APP1 段。
#[cfg(test)]
pub(crate) fn jpeg_with_orientation(jpeg: &[u8], orientation: u16) -> Vec<u8> {
    let mut tiff = vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0,
    ];
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]); // 值字段补齐 + 下一个 IFD 偏移
    let mut seg = b"Exif\0\0".to_vec();
    seg.extend(tiff);
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend(((seg.len() + 2) as u16).to_be_bytes());
    out.extend(seg);
    out.extend(&jpeg[2..]);
    out
}

#[cfg(test)]
mod tests;
