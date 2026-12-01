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

pub use tile::{Tile, Vector};

/// 单张图像像素数上限，防止损坏文件申请超大内存（约 2.7 亿像素）。
pub(crate) const MAX_PIXELS: usize = 1 << 28;

use crate::i18n::{tr, tr_fmt};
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

/// `map_err(fail("PNG"))`：给底层错误加上格式名。
pub(crate) fn fail<E: fmt::Display>(format: &'static str) -> impl FnOnce(E) -> Error {
    move |e| Error::Failed(format!("{format}: {e}"))
}

/// 同 [`fail`]，用于只实现了 `Debug` 的错误类型。
pub(crate) fn fail_debug<E: fmt::Debug>(format: &'static str) -> impl FnOnce(E) -> Error {
    move |e| Error::Failed(format!("{format}: {e:?}"))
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Png,
    Jpeg,
    #[cfg(feature = "gif")]
    Gif,
    #[cfg(feature = "webp")]
    Webp,
    #[cfg(feature = "legacy")]
    Legacy(legacy::Format),
    /// macOS 的图标文件：一个文件里有好几个尺寸，取最大的。
    #[cfg(feature = "legacy")]
    Icns,
    /// Windows 的动画光标：一串 ICO / CUR 当各帧。
    #[cfg(feature = "legacy")]
    Ani,
    #[cfg(feature = "tiff")]
    Tiff,
    #[cfg(feature = "jxl")]
    Jxl,
    #[cfg(feature = "psd")]
    Psd,
    #[cfg(feature = "hdr")]
    Hdr,
    #[cfg(feature = "dds")]
    Dds,
    /// Valve 的 VTF（Source 引擎的贴图）：与 DDS 同属 `dds` 特性，共用块解码。
    #[cfg(feature = "dds")]
    Vtf,
    /// Blizzard 的 BLP（魔兽争霸 III 与魔兽世界的贴图）：同样属于 `dds` 特性。
    #[cfg(feature = "dds")]
    Blp,
    /// KTX 与 KTX2（Khronos 的 GPU 贴图容器，含里面的 Basis Universal）：只取第一张图的最大那一级；
    /// 单个文件的 ASTC、PKM（ETC）、PVR 与 Basis Universal 的 `.basis` 贴图也在这里，它们只有一张图
    /// （`.basis` 里有好几张的只取第一张）。
    #[cfg(feature = "ktx")]
    Ktx,
    #[cfg(feature = "exr")]
    Exr,
    /// DPX 与 Cineon（电影行业的静帧，常见于胶片扫描与后期制作）。
    #[cfg(feature = "film")]
    Film(film::Format),
    /// FITS（天文学的图像格式）：数值范围很宽，自动拉伸亮度后显示。
    #[cfg(feature = "fits")]
    Fits,
    #[cfg(feature = "jp2")]
    Jp2,
    #[cfg(feature = "retro")]
    Retro(retro::Format),
    #[cfg(feature = "svg")]
    Svg,
    /// PDF，以及 PDF 兼容的 Illustrator 文件。
    #[cfg(feature = "pdf")]
    Pdf,
    /// EPS（以及 PostScript 型的老 Illustrator 文件）：只取文件里存好的预览。
    #[cfg(feature = "eps")]
    Eps,
    /// Windows 图元文件（EMF、WMF，以及压缩的 EMZ、WMZ）：借 Windows 的 GDI+ 画，别的系统只说明画不了。
    #[cfg(feature = "metafile")]
    Metafile,
    /// GIMP 的 XCF（含压缩的 .xcfgz）：自己把图层合成出来。
    #[cfg(feature = "xcf")]
    Xcf,
    /// GIMP 的笔刷（GBR）与图案（PAT）：一小块没有压缩的像素。
    #[cfg(feature = "xcf")]
    GimpData(gimpdata::Format),
    /// Aseprite 的像素画文件：自己把图层合成出来，多帧是动画。
    #[cfg(feature = "aseprite")]
    Aseprite,
    /// Blender 的场景文件（含 gzip、zstd 压缩的）：场景画不了，只取文件头部存好的缩略图。
    #[cfg(feature = "blend")]
    Blend,
    /// 设计软件的工程文件（ORA、KRA、Procreate、Sketch、XD、Figma、CorelDRAW、Affinity、Paint.NET、
    /// Clip Studio、InDesign）：只取文件里存好的预览。
    #[cfg(feature = "projects")]
    Project(project::Project),
    /// 内置解码器处理不了、只能交给系统解码器的格式（HEIF / AVIF / JPEG XR）。
    System,
}

/// 内嵌预览长边达到这个像素数才算“够看”，不够就改用系统解码器解完整图像。
const USABLE_PREVIEW_EDGE: usize = 1000;

/// 相机原片：多为 TIFF 容器，内置 TIFF 解码器只会读到缩略图，所以单独处理：
/// 取内嵌的 JPEG 预览，或交给系统解码器。
pub(crate) const RAW_EXTS: &[&str] = &[
    "3fr", "ari", "arw", "bay", "cap", "cr2", "cr3", "crw", "dcr", "dcs", "dng", "drf", "eip",
    "erf", "fff", "iiq", "k25", "kdc", "mdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "ori",
    "pef", "ptx", "pxn", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

/// HEIF 家族：只有系统解码器能处理，但各平台都有——Windows 的 WIC、macOS 的 ImageIO、
/// 其他系统上运行时加载的 libheif。
const HEIF_EXTS: &[&str] = &["heic", "heif", "hif", "avif", "avifs"];

/// JPEG XR：只有 Windows 的系统解码器认得。
const JXR_EXTS: &[&str] = &["jxr", "wdp", "hdp"];

fn is_raw_ext(ext: &str) -> bool {
    RAW_EXTS.contains(&ext)
}

fn is_system_ext(ext: &str) -> bool {
    is_raw_ext(ext) || HEIF_EXTS.contains(&ext) || JXR_EXTS.contains(&ext)
}

/// TGA 没有文件头，要靠扩展名认；ICB、VDA、VST 是 Truevision 各款采集卡用的别名。
#[cfg(feature = "legacy")]
const TGA_EXTS: &[&str] = &["tga", "icb", "vda", "vst"];

const LEGACY_EXTS: &[&str] = &[
    "bmp", "dib", "ico", "cur", "ani", "icns", "tga", "icb", "vda", "vst", "pbm", "pgm", "ppm",
    "pnm", "pam", "qoi",
];

/// 老式位图（见 [`retro`]）：PCX 与多页的 DCX、SGI（含 .rgb / .bw）、Sun Raster、XBM、XPM、WBMP、
/// X 的截图 XWD、PlayStation 的 TIM、Windows 1.x 与 2.x 的 MSP、经典 Mac 的 MacPaint（.mac / .pntg）、
/// Amiga 的 IFF（.iff / .lbm / .ilbm；ANIM 动画的 .anim 与 Unity 的动画文件撞名，不列，按内容照样认）、
/// 经典 Mac 的 PICT（.pict / .pct；.pic 还是 Softimage、Radiance、PC Paint 等一堆格式的扩展名，不列，按内容照样认）、
/// Autodesk 的 FLI 与 FLC 动画、Quake II 的 WAL 贴图（WAL 没有魔数，只认文件头像样的 .wal，列目录时可能混进同名的别的文件）。
const RETRO_EXTS: &[&str] = &[
    "pcx", "dcx", "sgi", "bw", "rgb", "rgba", "ras", "sun", "xbm", "xpm", "wbmp", "xwd", "tim",
    "msp", "mac", "pntg", "iff", "lbm", "ilbm", "pict", "pct", "pcd", "fli", "flc", "wal",
];

/// 设计软件的工程文件（见 [`project`]）：OpenRaster、Krita、Procreate、Sketch、Adobe XD、Figma、CorelDRAW、
/// Affinity（照片、设计、出版）、Paint.NET、Clip Studio Paint、InDesign（文档、模板）。
const PROJECT_EXTS: &[&str] = &[
    "ora",
    "kra",
    "procreate",
    "sketch",
    "xd",
    "fig",
    "cdr",
    "cdt",
    "afphoto",
    "afdesign",
    "afpub",
    "pdn",
    "clip",
    "indd",
    "indt",
];

/// 当前构建能打开的全部扩展名（小写）：对话框过滤器与列目录共用同一份清单。
/// 某个特性被关掉，对应格式的扩展名就不在里面；HEIF / AVIF 各平台都列（有没有解码器是运行时的事，
/// 缺什么由打开时的错误提示说明）；Windows 上系统解码器另外带来 JPEG XR 以及全部相机原片格式。
pub fn image_exts() -> impl Iterator<Item = &'static str> {
    let groups: [(&[&str], bool); 26] = [
        // TBI 是淘宝图片：本质是改了后缀的 JPEG，认文件头就能打开，这里只让它进得了文件夹的列表；
        // MPO 是相机拍立体照片的容器（几张 JPEG 首尾相接，第一张是主图），JIF 与 JFI 是 JFIF 的老扩展名
        (
            &[
                "png", "apng", "jpg", "jpeg", "jpe", "jfif", "jif", "jfi", "mpo", "tbi",
            ],
            true,
        ),
        (&["gif"], cfg!(feature = "gif")),
        (&["webp"], cfg!(feature = "webp")),
        (LEGACY_EXTS, cfg!(feature = "legacy")),
        (&["tif", "tiff"], cfg!(feature = "tiff")),
        (&["jxl"], cfg!(feature = "jxl")),
        // PSDT 是 Photoshop 的模板，PDD 是 Adobe PhotoDeluxe 的文档：文件头都和 PSD 一样
        (&["psd", "psb", "psdt", "pdd"], cfg!(feature = "psd")),
        (&["hdr", "pic", "pfm"], cfg!(feature = "hdr")),
        // VTF 是 Source 引擎的贴图，BLP 是魔兽争霸 III 与魔兽世界的贴图：都与 DDS 同属 `dds` 特性（共用块解码）；
        // BLP 的扩展名也是 GNOME 的 Blueprint 界面描述文件的，列目录时会混进来，打开时看文件头
        (&["dds", "vtf", "blp"], cfg!(feature = "dds")),
        // ASTC、PKM 与 PVR 是别家的 GPU 贴图容器，与 KTX 同属 `ktx` 特性（共用块解码）；
        // CCZ 是 cocos2d 引擎给 PVR 套的压缩（`.pvr.ccz`），它也套别的资源（`.plist.ccz`、`.tmx.ccz`），列目录时会混进来，打开时看内容；
        // BASIS 是 Basis Universal 的老容器（KTX2 之前的），量子化学里的基组文件也叫 `.basis`，同样打开时看内容
        (
            &["ktx", "ktx2", "astc", "pkm", "pvr", "ccz", "basis"],
            cfg!(feature = "ktx"),
        ),
        (&["exr"], cfg!(feature = "exr")),
        (&["dpx", "cin", "cineon"], cfg!(feature = "film")),
        // .fit 也是 Garmin 运动记录的扩展名，列目录时会混进来，打开时看文件头
        (&["fits", "fit", "fts"], cfg!(feature = "fits")),
        (
            &["jp2", "j2k", "j2c", "jpc", "jpf", "jpx"],
            cfg!(feature = "jp2"),
        ),
        (RETRO_EXTS, cfg!(feature = "retro")),
        (&["svg", "svgz"], cfg!(feature = "svg")),
        (&["pdf", "ai"], cfg!(feature = "pdf")),
        (&["eps", "epsf", "epsi"], cfg!(feature = "eps")),
        // 图元文件只有 Windows 画得了（借系统的 GDI+）：别的系统不列，免得文件夹里全是打不开的
        (
            &["emf", "wmf", "emz", "wmz"],
            cfg!(all(windows, feature = "metafile")),
        ),
        // GBR 是 GIMP 的笔刷，PAT 是它的图案
        (&["xcf", "xcfgz", "gbr", "pat"], cfg!(feature = "xcf")),
        (&["ase", "aseprite"], cfg!(feature = "aseprite")),
        (&["blend"], cfg!(feature = "blend")),
        (PROJECT_EXTS, cfg!(feature = "projects")),
        (RAW_EXTS, cfg!(feature = "raw") || cfg!(windows)),
        (HEIF_EXTS, true),
        (JXR_EXTS, cfg!(windows)),
    ];
    groups
        .into_iter()
        .filter(|(_, on)| *on)
        .flat_map(|(list, _)| list.iter().copied())
}

/// 列目录时是否把该扩展名当作图像（打开时仍以文件头为准）。
pub fn is_image_ext(ext: &str) -> bool {
    image_exts().any(|e| e.eq_ignore_ascii_case(ext))
}

const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8, 0xFF];
#[cfg(feature = "jxl")]
const JXL_BOX_MAGIC: &[u8] = &[
    0, 0, 0, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

/// HEIF 家族的图像用哪种编码压缩：缺解码插件时，据此提示该装哪一个。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeifCodec {
    /// HEVC（H.265）：HEIC。
    Hevc,
    /// AV1：AVIF。
    Av1,
    /// 其他（JPEG、JPEG 2000……），或者从品牌看不出来。
    Other,
}

/// 文件头是 HEIF 家族的 `ftyp` 盒子（主品牌属于图像家族）就给出它的编码，不是就 `None`。
/// 编码看主品牌，也看后面列出的兼容品牌：有的 AVIF 主品牌是通用的 `mif1`，`avif` 只在兼容品牌里。
pub(crate) fn heif_codec(data: &[u8]) -> Option<HeifCodec> {
    const HEVC: &[&[u8; 4]] = &[
        b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs",
    ];
    const AV1: &[&[u8; 4]] = &[b"avif", b"avis"];
    const GENERIC: &[&[u8; 4]] = &[b"mif1", b"msf1"];
    let is = |list: &[&[u8; 4]], brand: &[u8]| list.iter().any(|b| &b[..] == brand);

    if data.get(4..8) != Some(b"ftyp") {
        return None;
    }
    let major = data.get(8..12)?;
    if !(is(HEVC, major) || is(AV1, major) || is(GENERIC, major)) {
        return None;
    }
    // 盒子的前 16 个字节是大小、`ftyp`、主品牌与次版本号，其后每 4 个字节一个兼容品牌
    let size = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let compatible = data.get(16..size.min(data.len())).unwrap_or_default();
    let brands = || std::iter::once(major).chain(compatible.chunks_exact(4));
    Some(if brands().any(|b| is(AV1, b)) {
        HeifCodec::Av1
    } else if brands().any(|b| is(HEVC, b)) {
        HeifCodec::Hevc
    } else {
        HeifCodec::Other
    })
}

/// 按文件头识别格式；TGA 没有文件头，只能参考扩展名。
#[cfg_attr(not(feature = "legacy"), allow(unused_variables))]
fn sniff(data: &[u8], ext: Option<&str>) -> Option<Kind> {
    if data.starts_with(PNG_MAGIC) {
        return Some(Kind::Png);
    }
    if data.starts_with(JPEG_MAGIC) {
        return Some(Kind::Jpeg);
    }
    #[cfg(feature = "gif")]
    {
        if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
            return Some(Kind::Gif);
        }
    }
    #[cfg(feature = "webp")]
    {
        if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
            return Some(Kind::Webp);
        }
    }
    // GIMP 的笔刷与图案：头长是第一个字，长到一定程度会像 ICO 的魔数，所以排在 legacy 前面
    #[cfg(feature = "xcf")]
    {
        if let Some(format) = gimpdata::sniff(data, ext) {
            return Some(Kind::GimpData(format));
        }
    }
    #[cfg(feature = "legacy")]
    {
        use legacy::Format;
        if data.starts_with(b"BM") {
            return Some(Kind::Legacy(Format::Bmp));
        }
        // 图标：00 00 01 00；光标：00 00 02 00（与 TGA 头撞车，须由扩展名确认）
        if data.starts_with(&[0, 0, 1, 0])
            || (data.starts_with(&[0, 0, 2, 0]) && ext == Some("cur"))
        {
            return Some(Kind::Legacy(Format::Ico));
        }
        if data.starts_with(b"qoif") {
            return Some(Kind::Legacy(Format::Qoi));
        }
        if icns::is_icns(data) {
            return Some(Kind::Icns);
        }
        if ani::is_ani(data) {
            return Some(Kind::Ani);
        }
        if let [b'P', b'1'..=b'7', sep, ..] = data {
            if matches!(sep, b' ' | b'\t' | b'\n' | b'\r') {
                return Some(Kind::Legacy(Format::Pnm));
            }
        }
        if ext.is_some_and(|e| TGA_EXTS.contains(&e)) {
            return Some(Kind::Legacy(Format::Tga));
        }
    }
    #[cfg(feature = "tiff")]
    {
        // 经典 TIFF 与 BigTIFF
        if matches!(
            data.get(..4),
            Some(b"II*\0" | b"MM\0*" | b"II+\0" | b"MM\0+")
        ) {
            return Some(Kind::Tiff);
        }
    }
    #[cfg(feature = "jxl")]
    {
        if data.starts_with(&[0xFF, 0x0A]) || data.starts_with(JXL_BOX_MAGIC) {
            return Some(Kind::Jxl);
        }
    }
    #[cfg(feature = "psd")]
    {
        if data.starts_with(b"8BPS") {
            return Some(Kind::Psd);
        }
    }
    #[cfg(feature = "hdr")]
    {
        if hdr::is_radiance(data) || hdr::is_pfm(data) {
            return Some(Kind::Hdr);
        }
    }
    #[cfg(feature = "dds")]
    {
        if dds::is_dds(data) {
            return Some(Kind::Dds);
        }
        if vtf::is_vtf(data) {
            return Some(Kind::Vtf);
        }
        if blp::is_blp(data) {
            return Some(Kind::Blp);
        }
    }
    #[cfg(feature = "ktx")]
    {
        if ktx::is_ktx(data) {
            return Some(Kind::Ktx);
        }
    }
    #[cfg(feature = "exr")]
    {
        if exr::is_exr(data) {
            return Some(Kind::Exr);
        }
    }
    #[cfg(feature = "film")]
    {
        if let Some(format) = film::sniff(data) {
            return Some(Kind::Film(format));
        }
    }
    #[cfg(feature = "fits")]
    {
        if fits::is_fits(data) {
            return Some(Kind::Fits);
        }
    }
    #[cfg(feature = "jp2")]
    {
        if jp2::is_jp2(data) {
            return Some(Kind::Jp2);
        }
    }
    #[cfg(feature = "retro")]
    {
        if let Some(format) = retro::sniff(data, ext) {
            return Some(Kind::Retro(format));
        }
    }
    #[cfg(feature = "pdf")]
    {
        if pdf::is_pdf(data) {
            return Some(Kind::Pdf);
        }
    }
    #[cfg(feature = "eps")]
    {
        if eps::is_eps(data) {
            return Some(Kind::Eps);
        }
    }
    #[cfg(feature = "metafile")]
    {
        if metafile::is_metafile(data, ext) {
            return Some(Kind::Metafile);
        }
    }
    #[cfg(feature = "xcf")]
    {
        if xcf::is_xcf(data, ext) {
            return Some(Kind::Xcf);
        }
    }
    #[cfg(feature = "aseprite")]
    {
        if aseprite::is_aseprite(data) {
            return Some(Kind::Aseprite);
        }
    }
    #[cfg(feature = "blend")]
    {
        if blend::is_blend(data, ext) {
            return Some(Kind::Blend);
        }
    }
    #[cfg(feature = "projects")]
    {
        if let Some(project) = project::sniff(data, ext) {
            return Some(Kind::Project(project));
        }
    }
    #[cfg(feature = "svg")]
    {
        if svg::is_svg(data, ext) {
            return Some(Kind::Svg);
        }
    }
    // ISO BMFF：HEIC / HEIF / AVIF
    if heif_codec(data).is_some() {
        return Some(Kind::System);
    }
    // JPEG XR
    if data.starts_with(&[b'I', b'I', 0xBC]) {
        return Some(Kind::System);
    }
    None
}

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
mod tests {
    use super::*;
    use crate::encode::{self, Format, Options, Sampling};

    fn one(d: Decoded) -> Bitmap {
        assert_eq!(d.frames.len(), 1);
        d.frames.into_iter().next().unwrap().bmp
    }

    #[test]
    fn jpeg_decodes_gradient() {
        let b = one(decode(include_bytes!("../../tests/fixtures/gradient.jpg")).unwrap());
        assert_eq!((b.w, b.h), (16, 8));
        assert!(b.opaque);
    }

    #[test]
    fn jpeg_exif_orientation_rotates_dimensions() {
        let plain = include_bytes!("../../tests/fixtures/gradient.jpg");
        // 16x8 的图像带 EXIF 方向 6（顺时针 90°），显示尺寸应为 8x16
        let b = one(decode(&jpeg_with_orientation(plain, 6)).unwrap());
        assert_eq!((b.w, b.h), (8, 16));
        // 方向 1 保持原样
        let b = one(decode(&jpeg_with_orientation(plain, 1)).unwrap());
        assert_eq!((b.w, b.h), (16, 8));
    }

    #[test]
    fn a_decoded_jpeg_says_which_orientation_it_was_turned_upright_by() {
        let plain = include_bytes!("../../tests/fixtures/gradient.jpg");
        let orientation = |data: &[u8]| decode(data).unwrap().jpeg_orientation;
        // 没有方向标签就是 1；有就是标签上写的
        assert_eq!(orientation(plain), Some(1));
        assert_eq!(orientation(&jpeg_with_orientation(plain, 6)), Some(6));
        assert_eq!(orientation(&jpeg_with_orientation(plain, 3)), Some(3));
        // 渐进式的也一样
        let progressive = include_bytes!("../../tests/fixtures/gradient-prog.jpg");
        assert_eq!(orientation(progressive), Some(1));
        // 非法的方向值当作没写：画面没转，来源认的也是“不变”（两边得一致，不然无损保存会转错）
        let odd = jpeg_with_orientation(plain, 9);
        assert_eq!(orientation(&odd), Some(1));
        assert_eq!(one(decode(&odd).unwrap()).w, 16);
        // 别的格式没有这回事；TIFF 里夹的 JPEG 也不算（文件本身不是 JPEG）
        for other in [
            &include_bytes!("../../tests/fixtures/quad.png")[..],
            include_bytes!("../../tests/fixtures/jpeg.tif"),
        ] {
            assert_eq!(decode(other).unwrap().jpeg_orientation, None);
        }
    }

    #[test]
    fn a_size_is_checked_against_the_limit_and_against_the_memory_left() {
        let message = |outcome: Result<(), Error>| match outcome {
            Err(Error::Failed(why)) => why,
            other => panic!("应当失败：{other:?}"),
        };
        let gib = 1u64 << 30;
        // 尺寸本身：0、超过像素上限、乘法溢出，不管内存多得很
        assert!(message(check_size_within(0, 5, None)).contains("为 0"));
        assert!(message(check_size_within(20_000, 20_000, Some(99 * gib))).contains("过大"));
        assert!(message(check_size_within(usize::MAX, 2, None)).contains("过大"));
        // 最大的合法尺寸（1<<28 像素）按每像素 8 字节要 2 GiB：可用内存 1 GiB 就拒绝，并说清楚
        let why = message(check_size_within(16384, 16384, Some(gib)));
        assert!(memory::is_shortage(&why), "{why}");
        assert!(
            why.contains("16384×16384") && why.contains("2048 MiB"),
            "{why}"
        );
        // 内存够，或者读不到可用内存，照常放行；小图在内存紧张时也不受影响
        assert!(check_size_within(16384, 16384, Some(3 * gib)).is_ok());
        assert!(check_size_within(16384, 16384, None).is_ok());
        assert!(check_size_within(640, 480, Some(64 << 20)).is_ok());
    }

    #[test]
    fn a_file_too_big_for_the_memory_left_is_not_read() {
        let path = std::env::temp_dir().join(format!("pikna-read-file-{}.bin", std::process::id()));
        std::fs::write(&path, vec![7u8; 3 << 20]).unwrap();
        let tight = read_file_within(&path, Some(1 << 20));
        let roomy = read_file_within(&path, Some(64 << 20));
        let unknown = read_file_within(&path, None);
        std::fs::remove_file(&path).unwrap();
        let why = tight.unwrap_err();
        assert!(memory::is_shortage(&why) && why.contains("3 MiB"), "{why}");
        assert_eq!(roomy.unwrap().len(), 3 << 20);
        assert_eq!(unknown.unwrap().len(), 3 << 20);
        // 文件不在：说的是读不了，不是内存
        let gone = read_file_within(&path, Some(1 << 20)).unwrap_err();
        assert!(
            gone.starts_with("读取失败") && !memory::is_shortage(&gone),
            "{gone}"
        );
    }

    /// 把 JPEG 里 SOF 段声称的宽高改掉（逐段走，不会撞上别的段里碰巧出现的 FF Cx）。
    fn with_declared_size(jpeg: &[u8], w: u16, h: u16) -> Vec<u8> {
        let mut out = jpeg.to_vec();
        let mut at = 2;
        while at + 4 <= out.len() {
            let marker = out[at + 1];
            if matches!(marker, 0xC0..=0xC2) {
                out[at + 5..at + 7].copy_from_slice(&h.to_be_bytes());
                out[at + 7..at + 9].copy_from_slice(&w.to_be_bytes());
                return out;
            }
            at += 2 + usize::from(u16::from_be_bytes([out[at + 2], out[at + 3]]));
        }
        panic!("没找到 SOF 段");
    }

    #[test]
    fn a_jpeg_claiming_far_more_pixels_than_its_data_could_hold_is_refused_cheaply() {
        for name in ["gradient.jpg", "gradient-prog.jpg"] {
            let plain: &[u8] = match name {
                "gradient.jpg" => include_bytes!("../../tests/fixtures/gradient.jpg"),
                _ => include_bytes!("../../tests/fixtures/gradient-prog.jpg"),
            };
            // 几百字节的文件声称有 2.56 亿像素（尺寸本身在上限之内）：还没分配就该拒绝
            let patched = with_declared_size(plain, 16_000, 16_000);
            let (outcome, peak) = crate::fuzz::measure(|| decode(&patched));
            assert!(
                matches!(&outcome, Err(Error::Failed(why)) if why.contains("损坏")),
                "{name}：{:?}",
                outcome.map(|d| d.frames.len())
            );
            assert!(
                peak < 32 << 20,
                "{name}：拒绝它不该分配大块内存，实际 {peak}"
            );
        }
    }

    #[test]
    fn jpegs_that_compress_extremely_well_are_not_mistaken_for_corrupt_ones() {
        // 纯色图是 JPEG 能压到的极限（每个块只剩直流系数与块尾标记）；比这更小的真文件不存在
        let flat = |w: usize, h: usize| Bitmap::from_argb(w, h, vec![0xFFFF_FFFF; w * h], true);
        for (w, h) in [(2048, 2048), (4096, 64), (64, 4096), (8, 8)] {
            for (sampling, progressive) in [
                (Sampling::Quarter, false),
                (Sampling::Quarter, true),
                (Sampling::Full, false),
            ] {
                let bmp = flat(w, h);
                let bytes = encode::encode(
                    &[encode::Frame {
                        bmp: &bmp,
                        delay: std::time::Duration::ZERO,
                    }],
                    Format::Jpeg,
                    &Options {
                        jpeg_quality: 50,
                        jpeg_sampling: sampling,
                        jpeg_progressive: progressive,
                        ..Options::default()
                    },
                )
                .unwrap();
                assert!(
                    w * h / bytes.len() < jpeg::MAX_PIXELS_PER_BYTE / 2,
                    "{w}×{h} {sampling:?}：{} 字节，已经压到比预想还小",
                    bytes.len()
                );
                let b = one(decode(&bytes).unwrap_or_else(|e| {
                    panic!("{w}×{h} {sampling:?} progressive={progressive}：{e:?}")
                }));
                assert_eq!((b.w, b.h), (w, h));
            }
        }
    }
    #[test]
    fn rejects_unknown_and_truncated() {
        assert!(matches!(decode(b"not an image"), Err(Error::Unrecognized)));
        assert!(matches!(decode(&PNG_MAGIC[..4]), Err(Error::Unrecognized)));
        assert!(matches!(decode(PNG_MAGIC), Err(Error::Failed(_))));
        assert!(matches!(
            decode(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Err(Error::Failed(_))
        ));
        assert!(matches!(decode(&[]), Err(Error::Unrecognized)));
    }

    #[test]
    fn heif_family_is_routed_to_system_decoder() {
        let mut heic = vec![0, 0, 0, 0x18];
        heic.extend_from_slice(b"ftypheic");
        assert_eq!(sniff(&heic, None), Some(Kind::System));
        let mut avif = vec![0, 0, 0, 0x1C];
        avif.extend_from_slice(b"ftypavif");
        assert_eq!(sniff(&avif, None), Some(Kind::System));
        // 内置解码器明确放弃，交给系统
        assert!(matches!(decode(&heic), Err(Error::Unrecognized)));
        // 其他 ftyp 品牌（如 MP4）不是图像
        let mut mp4 = vec![0, 0, 0, 0x18];
        mp4.extend_from_slice(b"ftypisom");
        assert_eq!(sniff(&mp4, None), None);
    }

    /// 一个只有 `ftyp` 盒子的文件头：主品牌与兼容品牌。
    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let mut b = ((16 + 4 * compatible.len()) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(b"ftyp");
        b.extend_from_slice(major);
        b.extend_from_slice(&[0; 4]);
        for brand in compatible {
            b.extend_from_slice(*brand);
        }
        b
    }

    #[test]
    fn heif_codec_comes_from_the_brands() {
        let hevc = Some(HeifCodec::Hevc);
        let av1 = Some(HeifCodec::Av1);
        assert_eq!(heif_codec(&ftyp(b"heic", &[b"mif1", b"heic"])), hevc);
        assert_eq!(heif_codec(&ftyp(b"avif", &[b"mif1", b"miaf"])), av1);
        // 主品牌是通用的 mif1 / msf1：编码要看兼容品牌
        assert_eq!(heif_codec(&ftyp(b"mif1", &[b"miaf", b"avif"])), av1);
        assert_eq!(heif_codec(&ftyp(b"msf1", &[b"hevc"])), hevc);
        // 看不出编码
        assert_eq!(
            heif_codec(&ftyp(b"mif1", &[b"miaf"])),
            Some(HeifCodec::Other)
        );
        assert_eq!(heif_codec(&ftyp(b"msf1", &[])), Some(HeifCodec::Other));
        // 主品牌不属于图像家族（MP4、QuickTime……）：兼容品牌再像也不算
        assert_eq!(heif_codec(&ftyp(b"isom", &[b"avif"])), None);
        assert_eq!(heif_codec(&ftyp(b"qt  ", &[])), None);
    }

    #[test]
    fn heif_codec_survives_malformed_headers() {
        assert_eq!(heif_codec(b""), None);
        assert_eq!(heif_codec(b"\0\0\0\x10ftyp"), None);
        let intact = ftyp(b"heic", &[b"mif1"]);
        // 盒子大小比数据长、比头还短、或是 0 / 1（“延伸到文件末尾”“64 位大小”的写法）：
        // 只认主品牌与实际存在的兼容品牌，不越界
        for size in [u32::MAX, 0xFFFF, 2, 0, 1] {
            let mut data = intact.clone();
            data[..4].copy_from_slice(&size.to_be_bytes());
            assert_eq!(heif_codec(&data), Some(HeifCodec::Hevc), "大小 {size}");
        }
        // 兼容品牌区末尾不足 4 字节的零头直接丢掉
        let mut ragged = ftyp(b"mif1", &[b"avif"]);
        ragged.push(b'x');
        ragged[..4].copy_from_slice(&21u32.to_be_bytes());
        assert_eq!(heif_codec(&ragged), Some(HeifCodec::Av1));
    }

    fn blank(w: usize, h: usize, format: &'static str) -> Decoded {
        Decoded::still(
            format,
            Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true),
        )
    }

    #[test]
    fn raw_policy_prefers_usable_preview_then_system_then_small_preview() {
        // 够大的预览：根本不碰系统解码器
        let d = pick_raw(Ok(blank(1620, 1080, "预览")), || {
            panic!("不该调用系统解码器")
        })
        .unwrap();
        assert_eq!(d.format, "预览");
        // 太小：系统解码器能解就用系统的完整图像
        let d = pick_raw(Ok(blank(160, 120, "预览")), || Ok(blank(60, 40, "系统"))).unwrap();
        assert_eq!(d.format, "系统");
        // 太小且系统解码器也不行：退回小预览
        let d = pick_raw(Ok(blank(160, 120, "预览")), || Err("没有解码器".into())).unwrap();
        assert_eq!(d.format, "预览");
        // 没有预览：用系统解码器的结果或错误
        let d = pick_raw(Err(Error::Unrecognized), || Ok(blank(60, 40, "系统"))).unwrap();
        assert_eq!(d.format, "系统");
        let e = pick_raw(Err(Error::Unrecognized), || Err("系统说不行".into()));
        assert_eq!(e.err().unwrap(), "系统说不行");
        // 预览存在但损坏：报预览的具体原因
        let e = pick_raw(Err(Error::Failed("预览坏了".into())), || {
            Err("系统说不行".into())
        });
        assert_eq!(e.err().unwrap(), "预览坏了");
    }

    #[test]
    fn extension_lists_cover_raw_and_system_formats() {
        for e in ["png", "JPG", "jpeg", "apng"] {
            assert!(is_image_ext(e), "{e}");
        }
        assert!(!is_image_ext("txt"));
        assert!(!is_image_ext(""));
        // 相机原片靠内嵌预览（raw 特性）或系统解码器；HEIF 家族各平台都有系统解码器，
        // JPEG XR 只有 Windows 有
        assert_eq!(is_image_ext("dng"), cfg!(windows) || cfg!(feature = "raw"));
        for e in ["HEIC", "heif", "avif", "avifs"] {
            assert!(is_image_ext(e), "{e}");
        }
        assert_eq!(is_image_ext("jxr"), cfg!(windows));
        assert!(is_system_ext("cr2") && is_system_ext("avif") && !is_system_ext("jpg"));
        assert!(is_system_ext("jxr") && is_system_ext("hif"));
    }

    #[test]
    fn image_exts_are_lowercase_unique_and_agree_with_the_predicate() {
        let all: Vec<&str> = image_exts().collect();
        assert!(all.contains(&"png") && all.contains(&"jpg"));
        let mut sorted = all.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), all.len(), "扩展名清单里有重复项");
        for e in &all {
            assert_eq!(*e, e.to_ascii_lowercase());
            assert!(is_image_ext(e) && is_image_ext(&e.to_ascii_uppercase()));
        }
    }
}
