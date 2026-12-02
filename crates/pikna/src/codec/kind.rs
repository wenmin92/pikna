//! 认出文件是什么格式：按文件头（扩展名只做辅助）给出 [`Kind`]，以及各格式的扩展名清单
//! （对话框的过滤器与列目录共用同一份，见 [`image_exts`]）。解码本身在各格式自己的模块里。

// 各格式的模块按特性编译：特性全关时一个都用不上
#[allow(unused_imports)]
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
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

/// 相机原片：多为 TIFF 容器，内置 TIFF 解码器只会读到缩略图，所以单独处理：
/// 取内嵌的 JPEG 预览，或交给系统解码器。
pub(crate) const RAW_EXTS: &[&str] = &[
    "3fr", "ari", "arw", "bay", "cap", "cr2", "cr3", "crw", "dcr", "dcs", "dng", "drf", "eip",
    "erf", "fff", "iiq", "k25", "kdc", "mdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "ori",
    "pef", "ptx", "pxn", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

/// HEIF 家族：只有系统解码器能处理，但各平台都有——Windows 的 WIC、macOS 的 ImageIO、
/// 其他系统上运行时加载的 libheif。
pub(super) const HEIF_EXTS: &[&str] = &["heic", "heif", "hif", "avif", "avifs"];

/// JPEG XR：只有 Windows 的系统解码器认得。
pub(super) const JXR_EXTS: &[&str] = &["jxr", "wdp", "hdp"];

pub(super) fn is_raw_ext(ext: &str) -> bool {
    RAW_EXTS.contains(&ext)
}

pub(super) fn is_system_ext(ext: &str) -> bool {
    is_raw_ext(ext) || HEIF_EXTS.contains(&ext) || JXR_EXTS.contains(&ext)
}

/// TGA 没有文件头，要靠扩展名认；ICB、VDA、VST 是 Truevision 各款采集卡用的别名。
#[cfg(feature = "legacy")]
pub(super) const TGA_EXTS: &[&str] = &["tga", "icb", "vda", "vst"];

pub(super) const LEGACY_EXTS: &[&str] = &[
    "bmp", "dib", "ico", "cur", "ani", "icns", "tga", "icb", "vda", "vst", "pbm", "pgm", "ppm",
    "pnm", "pam", "qoi",
];

/// 老式位图（见 [`retro`]）：PCX 与多页的 DCX、SGI（含 .rgb / .bw）、Sun Raster、XBM、XPM、WBMP、
/// X 的截图 XWD、PlayStation 的 TIM、Windows 1.x 与 2.x 的 MSP、经典 Mac 的 MacPaint（.mac / .pntg）、
/// Amiga 的 IFF（.iff / .lbm / .ilbm；ANIM 动画的 .anim 与 Unity 的动画文件撞名，不列，按内容照样认）、
/// 经典 Mac 的 PICT（.pict / .pct；.pic 还是 Softimage、Radiance、PC Paint 等一堆格式的扩展名，不列，按内容照样认）、
/// Autodesk 的 FLI 与 FLC 动画、Quake II 的 WAL 贴图（WAL 没有魔数，只认文件头像样的 .wal，列目录时可能混进同名的别的文件）。
pub(super) const RETRO_EXTS: &[&str] = &[
    "pcx", "dcx", "sgi", "bw", "rgb", "rgba", "ras", "sun", "xbm", "xpm", "wbmp", "xwd", "tim",
    "msp", "mac", "pntg", "iff", "lbm", "ilbm", "pict", "pct", "pcd", "fli", "flc", "wal",
];

/// 设计软件的工程文件（见 [`project`]）：OpenRaster、Krita、Procreate、Sketch、Adobe XD、Figma、CorelDRAW、
/// Affinity（照片、设计、出版）、Paint.NET、Clip Studio Paint、InDesign（文档、模板）。
pub(super) const PROJECT_EXTS: &[&str] = &[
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

pub(super) const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
pub(super) const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8, 0xFF];
#[cfg(feature = "jxl")]
pub(super) const JXL_BOX_MAGIC: &[u8] = &[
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
pub(super) fn sniff(data: &[u8], ext: Option<&str>) -> Option<Kind> {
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
