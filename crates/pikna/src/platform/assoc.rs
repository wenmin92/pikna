//! 默认看图软件：把 pikna 登记成系统里“可选的默认看图软件”，或撤销登记。
//!
//! 各系统的办法不同，见各自的子模块：Windows 写当前用户的注册表（[`windows`]），
//! Linux / BSD 写当前用户的桌面入口与默认程序表（[`xdg`]）。
//! macOS 的“打开方式”靠应用包里的 `Info.plist` 声明（见 [`bundle`]），默认程序归访达管，
//! 这里只告诉用户在访达里怎么设置。
//!
//! 文件类型按“类别”分组（[`FAMILIES`]）：同一类别的几个扩展名共用一个 ProgID 与显示名，
//! 所以 pikna 成了默认程序之后，资源管理器的“类型”一栏仍写“PNG 图像”“JPEG 图像”，而不是千篇一律的“pikna”。
//! Linux 不看扩展名而看 MIME 类型，每个类别也带着自己的那几个。

// macOS 上没有登记的做法（`Info.plist` 由类别表生成，只在测试里），下面的类别表在那里用不上
#![cfg_attr(
    not(any(windows, all(unix, not(target_os = "macos")))),
    allow(dead_code)
)]

// macOS 应用包的 Info.plist 由这张类别表生成并由测试核对（见该模块）
#[cfg(test)]
mod bundle;
pub mod choice;
mod report;
// 校验哈希是纯函数，各系统上都能测；真正用它的只有 Windows
#[cfg(windows)]
mod claim;
#[cfg(windows)]
mod regkit;
#[cfg(all(windows, test))]
mod sandbox;
#[cfg(any(windows, test))]
mod userchoice;
#[cfg(windows)]
mod windows;
// Windows 上这个模块只为让纯函数的测试能在开发机上跑，真正的入口用不到
#[cfg(any(all(unix, not(target_os = "macos")), test))]
mod xdg;

#[cfg(windows)]
pub use claim::{backed_up, claim, restore};
#[cfg(windows)]
pub use windows::{last_step_hint, open_settings, register, retranslate, unregister};
#[cfg(all(unix, not(target_os = "macos")))]
pub use xdg::{register, unregister};

/// 界面语言变了：已登记的话，把登记文字里随界面语言写的几项重写成现在的语言。
/// 只有 Windows 要这件事：Linux 的桌面入口两种语言都写在里面（`GenericName[zh_CN]`），
/// macOS 的类型名由应用包的 `InfoPlist.strings` 本地化，系统按用户的语言自己挑。
#[cfg(not(windows))]
pub fn retranslate() {}

#[cfg(not(windows))]
use report::{Claimed, Restored};

use crate::archive;
use crate::codec;
#[cfg(not(windows))]
use crate::i18n::tr;
#[cfg(any(target_os = "macos", test))]
use crate::i18n::tr_fmt;
use crate::i18n::{n_, Msg};

/// 一类文件：共用同一个 ProgID（`pikna.<id>`）与显示名的几个扩展名。
pub struct Family {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub id: &'static str,
    /// 资源管理器“类型”一栏显示的名字。只有 Windows 用得上。
    /// 登记（写进注册表）时按当时的界面语言取字；换了语言由 [`retranslate`] 重写，不用重新登记。
    #[cfg_attr(not(windows), allow(dead_code))]
    pub label: Msg,
    /// 小写、不含点；包含当前构建不一定打得开的（登记时会筛掉，撤销时要全部清掉）。
    pub exts: &'static [&'static str],
    /// 这一类文件的 MIME 类型：shared-mime-info 里的正式名字，加上常见的旧别名。
    /// 写进去而系统不认识的名字没有坏处，所以宁可多列。只有 Linux / BSD 用得上。
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    pub mimes: &'static [&'static str],
}

/// 相机原片的 MIME 类型：先是通用的，再是各家的（系统里各有各的名字）。
const RAW_MIMES: &[&str] = &[
    "image/x-dcraw",
    "image/x-adobe-dng",
    "image/x-canon-cr2",
    "image/x-canon-cr3",
    "image/x-canon-crw",
    "image/x-nikon-nef",
    "image/x-nikon-nrw",
    "image/x-sony-arw",
    "image/x-sony-sr2",
    "image/x-sony-srf",
    "image/x-olympus-orf",
    "image/x-panasonic-raw",
    "image/x-panasonic-rw2",
    "image/x-pentax-pef",
    "image/x-fuji-raf",
    "image/x-kodak-dcr",
    "image/x-kodak-k25",
    "image/x-kodak-kdc",
    "image/x-minolta-mrw",
    "image/x-epson-erf",
    "image/x-samsung-srw",
    "image/x-sigma-x3f",
];

/// 只列进“打开方式”、不去抢成默认程序的类别：PDF、Illustrator 与 EPS 文件，以及设计软件的工程文件
/// （OpenRaster、Krita、Procreate、Sketch、XD、Figma、CorelDRAW、Affinity、Paint.NET、Clip Studio、InDesign、GIMP、
/// Aseprite、Blender）有它们自己的阅读器与编辑器，pikna 只把 PDF 一页页画成位图，或者只显示文件里事先存好的预览图
/// （GIMP 的 XCF 与 Aseprite 的文件没有预览图，是自己把图层叠出来的；Blender 的场景只能显示文件头里存的缩略图），当预览用，
/// 不该因为用户登记了默认看图软件就把它们的默认程序顶掉；Windows 的动画光标（ANI）是装进系统当鼠标指针的，
/// 看一眼可以，也不该被抢走默认程序；FLI 与 FLC 是动画，视频播放器也认；WAL 贴图要靠旁边的 Quake II 调色板才显示得出来；
/// CCZ 是游戏引擎给各种资源套的压缩，不都是图片；`.basis` 同时是量子化学基组文件的扩展名。
/// 两个系统都照这张表办：Linux / BSD 不把它们排进默认程序表，Windows 不把它们写进 `Capabilities`
/// （设置“默认应用”里 pikna 名下的类型少了这些，要逐个去点的也就少了）；“打开方式”里它们照常都有。
pub const OPEN_WITH_ONLY: &[&str] = &[
    "ani",
    "pdf",
    "ai",
    "eps",
    "ora",
    "kra",
    "procreate",
    "sketch",
    "xd",
    "fig",
    "cdr",
    "affinity",
    "pdn",
    "clip",
    "indd",
    "xcf",
    "gbr",
    "pat",
    "vtf",
    "blp",
    "tim",
    "msp",
    "macpaint",
    "flic",
    "wal",
    "fits",
    "pcd",
    "aseprite",
    "blender",
    "ccz",
    "basis",
];

/// 全部类别。新增格式时要把它的扩展名归到这里的某一类（`every_openable_extension_has_a_family` 会提醒）。
pub const FAMILIES: &[Family] = &[
    Family {
        id: "png",
        label: n_("PNG 图像"),
        exts: &["png", "apng"],
        mimes: &["image/png", "image/apng"],
    },
    Family {
        id: "jpeg",
        label: n_("JPEG 图像"),
        exts: &["jpg", "jpeg", "jpe", "jfif", "jif", "jfi", "mpo", "tbi"],
        mimes: &["image/jpeg"],
    },
    Family {
        id: "gif",
        label: n_("GIF 图像"),
        exts: &["gif"],
        mimes: &["image/gif"],
    },
    Family {
        id: "webp",
        label: n_("WebP 图像"),
        exts: &["webp"],
        mimes: &["image/webp"],
    },
    Family {
        id: "bmp",
        label: n_("BMP 图像"),
        exts: &["bmp", "dib"],
        mimes: &["image/bmp", "image/x-bmp"],
    },
    Family {
        id: "ico",
        label: n_("图标与光标"),
        exts: &["ico", "cur"],
        mimes: &[
            "image/vnd.microsoft.icon",
            "image/x-icon",
            "image/x-win-bitmap",
        ],
    },
    Family {
        id: "icns",
        label: n_("macOS 图标"),
        exts: &["icns"],
        mimes: &["image/x-icns"],
    },
    // 动画光标只进“打开方式”（见 OPEN_WITH_ONLY）：它是装进系统当鼠标指针的，不该被抢走默认程序，
    // 所以首项写成 application/ 开头的名字（同名测试用“首项是 image/”来认图片类别）
    Family {
        id: "ani",
        label: n_("动画光标"),
        exts: &["ani"],
        mimes: &["application/x-navi-animation"],
    },
    Family {
        id: "tga",
        label: n_("TGA 图像"),
        exts: &["tga", "icb", "vda", "vst"],
        mimes: &["image/x-tga", "image/x-targa"],
    },
    Family {
        id: "pnm",
        label: n_("PNM 图像"),
        exts: &["pbm", "pgm", "ppm", "pnm", "pam"],
        mimes: &[
            "image/x-portable-anymap",
            "image/x-portable-bitmap",
            "image/x-portable-graymap",
            "image/x-portable-pixmap",
            "image/x-portable-arbitrarymap",
        ],
    },
    Family {
        id: "qoi",
        label: n_("QOI 图像"),
        exts: &["qoi"],
        mimes: &["image/qoi", "image/x-qoi"],
    },
    Family {
        id: "tiff",
        label: n_("TIFF 图像"),
        exts: &["tif", "tiff"],
        mimes: &["image/tiff"],
    },
    Family {
        id: "jxl",
        label: n_("JPEG XL 图像"),
        exts: &["jxl"],
        mimes: &["image/jxl"],
    },
    Family {
        id: "heif",
        label: n_("HEIF 图像"),
        exts: &["heic", "heif", "hif"],
        mimes: &[
            "image/heic",
            "image/heif",
            "image/heic-sequence",
            "image/heif-sequence",
        ],
    },
    Family {
        id: "avif",
        label: n_("AVIF 图像"),
        exts: &["avif", "avifs"],
        mimes: &["image/avif", "image/avif-sequence"],
    },
    Family {
        id: "jxr",
        label: n_("JPEG XR 图像"),
        exts: &["jxr", "wdp", "hdp"],
        mimes: &["image/jxr", "image/vnd.ms-photo"],
    },
    Family {
        id: "jpx",
        label: n_("JPEG 2000 图像"),
        exts: &["jp2", "j2k", "j2c", "jpc", "jpf", "jpx"],
        mimes: &["image/jp2", "image/jpx", "image/x-jp2-codestream"],
    },
    Family {
        id: "psd",
        label: n_("Photoshop 文档"),
        exts: &["psd", "psb", "psdt", "pdd"],
        mimes: &[
            "image/vnd.adobe.photoshop",
            "image/x-psd",
            "image/photoshop",
            "application/photoshop",
            "application/x-photoshop",
        ],
    },
    Family {
        id: "hdr",
        label: n_("HDR 图像"),
        exts: &["hdr", "pic", "pfm"],
        mimes: &["image/vnd.radiance", "image/x-hdr", "image/x-pfm"],
    },
    Family {
        id: "dds",
        label: n_("DDS 贴图"),
        exts: &["dds"],
        mimes: &["image/vnd.ms-dds", "image/x-dds"],
    },
    Family {
        id: "ktx",
        label: n_("KTX 贴图"),
        exts: &["ktx", "ktx2"],
        mimes: &["image/ktx", "image/ktx2"],
    },
    // 下面两类 shared-mime-info 里没有登记，名字是照惯例起的
    Family {
        id: "astc",
        label: n_("ASTC 贴图"),
        exts: &["astc"],
        mimes: &["image/x-astc"],
    },
    Family {
        id: "pkm",
        label: n_("PKM 贴图"),
        exts: &["pkm"],
        mimes: &["image/x-pkm"],
    },
    // PVR（PowerVR 的贴图容器）：shared-mime-info 里没有登记，名字也是照惯例起的
    Family {
        id: "pvr",
        label: n_("PVR 贴图"),
        exts: &["pvr"],
        mimes: &["image/x-pvr"],
    },
    // CCZ 是 cocos2d 游戏引擎给资源文件套的 zlib 压缩（贴图的 .pvr.ccz，也有 .plist.ccz、.tmx.ccz）：
    // 扩展名不专属于图片，所以只进“打开方式”（见 OPEN_WITH_ONLY），首项写成 application/ 开头的名字
    Family {
        id: "ccz",
        label: n_("CCZ 压缩贴图"),
        exts: &["ccz"],
        mimes: &["application/x-ccz", "image/x-pvr-ccz"],
    },
    // Basis Universal 的 .basis（KTX2 之前的老容器）：量子化学的基组文件也叫 .basis，所以同样只进“打开方式”
    // （见 OPEN_WITH_ONLY），首项写成 application/ 开头的名字；shared-mime-info 里没有登记，名字是照惯例起的
    Family {
        id: "basis",
        label: n_("Basis Universal 贴图"),
        exts: &["basis"],
        mimes: &["application/x-basis-universal", "image/x-basis"],
    },
    Family {
        id: "exr",
        label: n_("OpenEXR 图像"),
        exts: &["exr"],
        mimes: &["image/aces", "image/x-exr"],
    },
    // DPX 与 Cineon：shared-mime-info 里没有登记，名字也是照惯例起的
    Family {
        id: "dpx",
        label: n_("DPX 图像"),
        exts: &["dpx"],
        mimes: &["image/x-dpx"],
    },
    Family {
        id: "cineon",
        label: n_("Cineon 图像"),
        exts: &["cin", "cineon"],
        mimes: &["image/x-cineon"],
    },
    Family {
        id: "pcx",
        label: n_("PCX 图像"),
        exts: &["pcx"],
        mimes: &["image/vnd.zbrush.pcx", "image/x-pcx"],
    },
    // DCX（多页的 PCX，传真软件用的）：shared-mime-info 里没有登记，名字也是照惯例起的
    Family {
        id: "dcx",
        label: n_("DCX 图像"),
        exts: &["dcx"],
        mimes: &["image/x-dcx"],
    },
    Family {
        id: "sgi",
        label: n_("SGI 图像"),
        exts: &["sgi", "bw", "rgb", "rgba"],
        mimes: &["image/x-sgi", "image/sgi", "image/x-rgb"],
    },
    Family {
        id: "sun",
        label: n_("Sun 光栅图像"),
        exts: &["ras", "sun"],
        mimes: &["image/x-cmu-raster", "image/x-sun-raster"],
    },
    Family {
        id: "xbm",
        label: n_("XBM 图像"),
        exts: &["xbm"],
        mimes: &["image/x-xbitmap", "image/x-xbm"],
    },
    Family {
        id: "xpm",
        label: n_("XPM 图像"),
        exts: &["xpm"],
        mimes: &["image/x-xpixmap", "image/x-xpm"],
    },
    Family {
        id: "wbmp",
        label: n_("WBMP 图像"),
        exts: &["wbmp"],
        mimes: &["image/vnd.wap.wbmp"],
    },
    // X 窗口的截图：shared-mime-info 里的正式名字是 image/x-xwindowdump
    Family {
        id: "xwd",
        label: n_("XWD 截图"),
        exts: &["xwd"],
        mimes: &["image/x-xwindowdump", "image/x-xwd"],
    },
    // Amiga 的 IFF（ILBM 与 PBM 两种图）：shared-mime-info 里的正式名字是 image/x-ilbm（别名 image/x-iff），
    // 按内容里的 ILBM 或 PBM 认；.iff 也是 IFF 音频等别的 IFF 文件的扩展名，登记成默认程序时系统会先看内容
    Family {
        id: "ilbm",
        label: n_("Amiga IFF 图像"),
        exts: &["iff", "lbm", "ilbm"],
        mimes: &["image/x-ilbm", "image/x-iff"],
    },
    // 经典 Mac 的 PICT：shared-mime-info 里的正式名字是 image/x-pict（扩展名还有 .pict1、.pict2，太冷门，不认）。
    // pikna 只画里面的位图，纯矢量的 PICT 会说明画不出来；但 Windows 与 Linux 上几乎没有别的看图软件认它，所以照常列成默认
    Family {
        id: "pict",
        label: n_("Mac PICT 图像"),
        exts: &["pict", "pct"],
        mimes: &["image/x-pict"],
    },
    // FITS（天文学的图像格式）只进“打开方式”（见 OPEN_WITH_ONLY）：天文软件各有自己的默认程序，pikna 只是把数值
    // 拉伸成能看的亮度，当预览用；.fit 又和 Garmin 的运动记录撞名。shared-mime-info 里的正式名字就是
    // application/fits（别名 image/fits、image/x-fits），按文件头的 SIMPLE  = 认，与 pikna 自己的判断一致
    Family {
        id: "fits",
        label: n_("FITS 天文图像"),
        exts: &["fits", "fit", "fts"],
        mimes: &["application/fits", "image/fits", "image/x-fits"],
    },
    // 柯达的 Photo CD 只进“打开方式”（见 OPEN_WITH_ONLY）：.pcd 又是 PCL 点云文件的扩展名，不该被抢走默认程序；
    // 名字是照惯例起的（ImageMagick 的 PCD 用 image/x-photo-cd）
    Family {
        id: "pcd",
        label: n_("Photo CD 图像"),
        exts: &["pcd"],
        mimes: &["application/x-photo-cd", "image/x-photo-cd"],
    },
    Family {
        id: "svg",
        label: n_("SVG 矢量图"),
        exts: &["svg", "svgz"],
        mimes: &["image/svg+xml", "image/svg+xml-compressed"],
    },
    // 只有 Windows 打得开（借系统的 GDI+），别的系统上这一类不会登记
    Family {
        id: "emf",
        label: n_("Windows 图元文件"),
        exts: &["emf", "wmf", "emz", "wmz"],
        mimes: &[
            "image/emf",
            "image/x-emf",
            "image/wmf",
            "image/x-wmf",
            "image/x-emz",
            "image/x-wmz",
            "application/x-msmetafile",
        ],
    },
    Family {
        id: "pdf",
        label: n_("PDF 文档"),
        exts: &["pdf"],
        mimes: &["application/pdf", "application/x-pdf"],
    },
    Family {
        id: "ai",
        label: n_("Illustrator 文档"),
        exts: &["ai"],
        mimes: &[
            "application/illustrator",
            "application/vnd.adobe.illustrator",
        ],
    },
    Family {
        id: "eps",
        label: n_("EPS 图像"),
        exts: &["eps", "epsf", "epsi"],
        // 这一类只进“打开方式”（见 OPEN_WITH_ONLY），所以首项写成 application/ 开头的别名：
        // 同名测试用“首项是 image/”来认图片类别，EPS 不算在内
        mimes: &[
            "application/eps",
            "application/x-eps",
            "image/eps",
            "image/x-eps",
        ],
    },
    // 下面这些设计软件的工程文件都只进“打开方式”（见 OPEN_WITH_ONLY），所以首项写成 application/ 开头的别名：
    // 同名测试用“首项是 image/”来认图片类别，它们不算在内。shared-mime-info 里没有登记的，名字是照惯例起的
    Family {
        id: "ora",
        label: n_("OpenRaster 图像"),
        exts: &["ora"],
        mimes: &["application/x-openraster", "image/openraster"],
    },
    Family {
        id: "kra",
        label: n_("Krita 文档"),
        exts: &["kra"],
        mimes: &["application/x-krita", "application/vnd.krita"],
    },
    Family {
        id: "procreate",
        label: n_("Procreate 作品"),
        exts: &["procreate"],
        mimes: &["application/x-procreate", "application/vnd.procreate"],
    },
    Family {
        id: "sketch",
        label: n_("Sketch 文档"),
        exts: &["sketch"],
        mimes: &["application/x-sketch", "application/vnd.sketch"],
    },
    Family {
        id: "xd",
        label: n_("Adobe XD 文档"),
        exts: &["xd"],
        mimes: &["application/vnd.adobe.xd", "application/x-adobe-xd"],
    },
    Family {
        id: "fig",
        label: n_("Figma 文档"),
        exts: &["fig"],
        mimes: &["application/x-figma", "application/vnd.figma"],
    },
    Family {
        id: "cdr",
        label: n_("CorelDRAW 文档"),
        exts: &["cdr", "cdt"],
        mimes: &[
            "application/vnd.corel-draw",
            "application/coreldraw",
            "application/x-coreldraw",
            "application/x-cdr",
            "image/x-coreldraw",
            "image/x-cdr",
        ],
    },
    Family {
        id: "affinity",
        label: n_("Affinity 文档"),
        exts: &["afphoto", "afdesign", "afpub"],
        mimes: &[
            "application/x-affinity-photo",
            "application/x-affinity-designer",
            "application/x-affinity-publisher",
        ],
    },
    Family {
        id: "pdn",
        label: n_("Paint.NET 图像"),
        exts: &["pdn"],
        mimes: &["application/x-paintdotnet", "image/x-paintnet"],
    },
    Family {
        id: "clip",
        label: n_("Clip Studio 文档"),
        exts: &["clip"],
        mimes: &[
            "application/x-clip-studio-paint",
            "application/vnd.celsys.clip",
        ],
    },
    Family {
        id: "indd",
        label: n_("InDesign 文档"),
        exts: &["indd", "indt"],
        mimes: &["application/x-indesign", "application/vnd.adobe.indesign"],
    },
    Family {
        id: "xcf",
        label: n_("GIMP 图像"),
        exts: &["xcf", "xcfgz"],
        // shared-mime-info 里的正式名字是 image/x-xcf 与 image/x-compressed-xcf；同上，首项写成 application/ 开头的别名
        mimes: &["application/x-xcf", "image/x-xcf", "image/x-compressed-xcf"],
    },
    // GIMP 的笔刷与图案：shared-mime-info 里的正式名字是 image/x-gimp-gbr 与 image/x-gimp-pat；
    // 同上，只进“打开方式”，首项写成 application/ 开头的别名
    Family {
        id: "gbr",
        label: n_("GIMP 笔刷"),
        exts: &["gbr"],
        mimes: &["application/x-gimp-gbr", "image/x-gimp-gbr"],
    },
    Family {
        id: "pat",
        label: n_("GIMP 图案"),
        exts: &["pat"],
        mimes: &["application/x-gimp-pat", "image/x-gimp-pat"],
    },
    // Valve 的 VTF（Source 引擎的贴图）：shared-mime-info 里没有登记，名字是照惯例起的；
    // 同上，只进“打开方式”（做 Source 模组的人有自己的 VTFEdit），首项写成 application/ 开头的别名
    Family {
        id: "vtf",
        label: n_("Valve VTF 贴图"),
        exts: &["vtf"],
        mimes: &["application/x-vtf", "image/x-vtf"],
    },
    // Blizzard 的 BLP（魔兽争霸 III 与魔兽世界的贴图）：同样没有登记，也只进“打开方式”；
    // 注意 .blp 也是 GNOME 的 Blueprint 界面描述文件的扩展名，更不该抢成默认
    Family {
        id: "blp",
        label: n_("Blizzard BLP 贴图"),
        exts: &["blp"],
        mimes: &["application/x-blp", "image/x-blp"],
    },
    // PlayStation 的 TIM（游戏贴图，做 PS1 游戏与模组的人有自己的工具）、Windows 1.x/2.x 的 MSP
    // （.msp 在 Windows 上更常见的是 Windows Installer 的补丁）与经典 Mac 的 MacPaint
    // （.mac 也是 Maxima 脚本的扩展名）：都没有在 shared-mime-info 登记（MacPaint 的 image/x-macpaint 除外），
    // 也都只进“打开方式”，首项写成 application/ 开头的别名，名字是照惯例起的
    Family {
        id: "tim",
        label: n_("PlayStation TIM 贴图"),
        exts: &["tim"],
        mimes: &["application/x-tim", "image/x-tim"],
    },
    Family {
        id: "msp",
        label: n_("Windows 画图 MSP"),
        exts: &["msp"],
        mimes: &["application/x-msp-paint", "image/x-msp"],
    },
    Family {
        id: "macpaint",
        label: n_("MacPaint 图像"),
        exts: &["mac", "pntg"],
        mimes: &["application/x-macpaint", "image/x-macpaint"],
    },
    // Autodesk 的 FLI 与 FLC 动画：视频播放器也认，所以只进“打开方式”；shared-mime-info 里的正式名字是 video/x-flic，
    // 同上，首项写成 application/ 开头的别名（video/x-fli 与 video/x-flc 是常见的旧写法）
    Family {
        id: "flic",
        label: n_("Autodesk FLIC 动画"),
        exts: &["fli", "flc"],
        mimes: &[
            "application/x-flic",
            "video/x-flic",
            "video/x-fli",
            "video/x-flc",
        ],
    },
    // Quake II 的 WAL 贴图：没有登记过的名字，照惯例起的；贴图不带调色板（要到旁边找 Quake II 的 colormap.pcx），
    // 只进“打开方式”
    Family {
        id: "wal",
        label: n_("Quake II WAL 贴图"),
        exts: &["wal"],
        mimes: &["application/x-quake2-wal", "image/x-quake2-wal"],
    },
    Family {
        id: "aseprite",
        label: n_("Aseprite 像素画"),
        exts: &["ase", "aseprite"],
        // shared-mime-info 里没有登记；同上，首项写成 application/ 开头的别名，名字是照惯例起的
        mimes: &["application/x-aseprite", "image/x-aseprite"],
    },
    Family {
        id: "blender",
        label: n_("Blender 场景"),
        exts: &["blend"],
        // shared-mime-info 里的正式名字就是 application/x-blender
        mimes: &["application/x-blender"],
    },
    Family {
        id: "raw",
        label: n_("相机原片"),
        exts: codec::RAW_EXTS,
        mimes: RAW_MIMES,
    },
    Family {
        id: "comic",
        label: n_("漫画压缩包"),
        exts: &["cbz", "cbr", "cb7", "cbt"],
        mimes: &[
            "application/vnd.comicbook+zip",
            "application/vnd.comicbook-rar",
            "application/x-cbz",
            "application/x-cbr",
            "application/x-cb7",
            "application/x-cbt",
        ],
    },
];

/// 这个构建打得开、因此该登记的扩展名，按类别分好；一个也没有的类别不出现。
/// 漫画压缩包只登记 CBZ / CBR / CB7 / CBT——ZIP、RAR、7z、TAR 通常另有归属，不去抢。
pub fn enabled_families() -> Vec<(&'static Family, Vec<&'static str>)> {
    let comics = archive::archive_exts().filter(|e| e.starts_with("cb"));
    let enabled: Vec<&'static str> = codec::image_exts().chain(comics).collect();
    FAMILIES
        .iter()
        .filter_map(|family| {
            let exts: Vec<&'static str> = family
                .exts
                .iter()
                .copied()
                .filter(|e| enabled.contains(e))
                .collect();
            (!exts.is_empty()).then_some((family, exts))
        })
        .collect()
}

/// 访达在“打开方式”里认的是应用包，不是可执行文件，所以没有什么要登记的；默认程序也是用户在访达里选。
/// 这里把怎么选说出来（登记成功返回的第一行是一句话的结果）。
#[cfg(target_os = "macos")]
pub fn register(exe: &std::path::Path) -> Result<String, String> {
    Ok(format!("{}\n", finder_steps(exe)))
}

#[cfg(target_os = "macos")]
pub fn unregister() -> Result<String, String> {
    Ok(
        tr("macOS 上没有登记过什么，也就没有要撤销的；要换回原来的默认程序，在访达里重新选一遍。\n")
            .to_string(),
    )
}

/// 其他没有对应做法的系统：登记与撤销都不支持。
#[cfg(not(any(windows, unix)))]
pub fn register(_exe: &std::path::Path) -> Result<String, String> {
    Err(unsupported())
}

#[cfg(not(any(windows, unix)))]
pub fn unregister() -> Result<String, String> {
    Err(unsupported())
}

/// 只有 Windows 有最后一步要用户去点的设置页；其他系统没有什么要打开的。
#[cfg(not(windows))]
pub fn open_settings() -> Result<(), String> {
    Ok(())
}

/// 登记完、设置页打开之后，信息条上该说的那一句：最后一步怎么点。
/// Windows 与 macOS 有这一步（macOS 是在访达里点），Linux 等登记就是设好了，返回 `None`。
#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn last_step_hint() -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
pub fn last_step_hint() -> Option<String> {
    std::env::current_exe().ok().map(|exe| finder_steps(&exe))
}

/// 一键设为默认只有 Windows 有（别的系统没有“写一个校验值就算用户选过”这回事）。
pub const CAN_CLAIM: bool = cfg!(windows);

/// 其他系统没有一键设为默认。
#[cfg(not(windows))]
pub fn claim(_exe: &std::path::Path, _chosen: &choice::Selection) -> Result<Claimed, String> {
    Err(claim_unsupported())
}

#[cfg(not(windows))]
pub fn restore() -> Result<Restored, String> {
    Err(claim_unsupported())
}

#[cfg(not(windows))]
pub fn backed_up() -> usize {
    0
}

#[cfg(not(windows))]
fn claim_unsupported() -> String {
    tr("一键设为默认只有 Windows 上有").into()
}

#[cfg(not(any(windows, unix)))]
fn unsupported() -> String {
    tr("这个系统暂不支持登记默认程序").into()
}

/// 可执行文件所在的应用包（`X.app/Contents/MacOS/pikna` 里的 `X.app`）；不在应用包里是 `None`。
#[cfg(any(target_os = "macos", test))]
fn bundle_of(exe: &std::path::Path) -> Option<&std::path::Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app")
        .then_some(bundle)
}

/// macOS 上怎么把 pikna 设成默认看图软件：默认程序归访达管，pikna 没法替用户选。
#[cfg(any(target_os = "macos", all(test, unix)))]
fn finder_steps(exe: &std::path::Path) -> String {
    // 从 /usr/local/bin/pikna 这样指向应用包里的符号链接启动时，要看链接指到哪里：
    // macOS 上 `current_exe` 给的是启动时用的那个路径，不会替我们解开链接
    let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    steps(bundle_of(&real).is_some())
}

#[cfg(any(target_os = "macos", test))]
fn steps(in_bundle: bool) -> String {
    const STEPS: Msg =
        n_("在访达里选中一张图片，按 ⌘I 打开“显示简介”，把“打开方式”选成 Pikna，再点“全部更改…”");
    if in_bundle {
        tr_fmt!("macOS 的默认程序由访达来设：{STEPS}", STEPS = STEPS)
    } else {
        tr_fmt!("现在运行的是裸的可执行文件，访达的“打开方式”里没有它；要先用应用包（见安装指南），再{STEPS}", STEPS = STEPS)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn every_openable_extension_has_a_family() {
        let comics = archive::archive_exts().filter(|e| e.starts_with("cb"));
        for ext in codec::image_exts().chain(comics) {
            let owners = FAMILIES.iter().filter(|f| f.exts.contains(&ext)).count();
            assert_eq!(owners, 1, "扩展名 {ext} 应当恰好属于一个类别");
        }
    }

    #[test]
    fn family_ids_and_extensions_are_unique_and_well_formed() {
        let mut ids = HashSet::new();
        let mut exts = HashSet::new();
        for family in FAMILIES {
            assert!(ids.insert(family.id), "类别 id {} 重复", family.id);
            assert!(
                family.id.chars().all(|c| c.is_ascii_lowercase()),
                "ProgID 后缀要用小写字母：{}",
                family.id
            );
            assert!(!family.label.zh().is_empty());
            for ext in family.exts {
                assert!(exts.insert(*ext), "扩展名 {ext} 出现在不止一个类别里");
                assert!(
                    ext.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
                    "扩展名要小写、不含点：{ext}"
                );
            }
        }
    }

    #[test]
    fn enabled_families_cover_exactly_what_the_build_can_open() {
        let listed: HashSet<&str> = enabled_families()
            .into_iter()
            .flat_map(|(_, exts)| exts)
            .collect();
        let comics = archive::archive_exts().filter(|e| e.starts_with("cb"));
        let openable: HashSet<&str> = codec::image_exts().chain(comics).collect();
        assert_eq!(listed, openable);
        // 压缩包本身（ZIP、RAR、7z、TAR）不在其中
        for ext in ["zip", "rar", "7z", "tar", "tgz", "txz"] {
            assert!(!listed.contains(ext), "{ext}");
        }
    }

    #[test]
    fn the_bundle_is_found_only_when_the_exe_sits_in_one() {
        use std::path::Path;
        assert_eq!(
            bundle_of(Path::new("/Applications/Pikna.app/Contents/MacOS/pikna")),
            Some(Path::new("/Applications/Pikna.app"))
        );
        for bare in [
            "/usr/local/bin/pikna",
            "/Users/me/pikna",
            "/Applications/Pikna.app/pikna",
            "/Applications/Pikna.app/Contents/pikna",
            "/Applications/Pikna/Contents/MacOS/pikna",
            "pikna",
        ] {
            assert_eq!(bundle_of(Path::new(bare)), None, "{bare}");
        }
    }

    #[test]
    fn the_finder_steps_differ_for_a_bundle_and_a_bare_binary() {
        let inside = steps(true);
        let bare = steps(false);
        for text in [&inside, &bare] {
            assert!(text.contains("⌘I") && text.contains("全部更改"), "{text}");
            assert!(!text.contains('\n'), "要能放进一行信息条：{text}");
        }
        assert!(!inside.contains("裸的"), "{inside}");
        assert!(bare.contains("裸的") && bare.contains("应用包"), "{bare}");
    }

    #[test]
    fn the_finder_steps_read_in_english_too() {
        with_lang(Lang::En, || {
            let inside = steps(true);
            let bare = steps(false);
            for text in [&inside, &bare] {
                assert!(text.contains("⌘I") && text.contains("Change All"), "{text}");
                assert!(!text.contains('\n'), "要能放进一行信息条：{text}");
                assert!(!has_cjk(text), "{text}");
            }
            assert!(
                inside.starts_with("On macOS the default app is set in Finder: select an image"),
                "{inside}"
            );
            assert!(!inside.contains("bare"), "{inside}");
            assert!(
                bare.contains("bare executable") && bare.contains("app bundle"),
                "{bare}"
            );
            // 两句里的步骤是同一句，接在不同的前半句后面
            assert!(bare.ends_with("click “Change All…”"), "{bare}");
        });
    }

    #[test]
    fn every_family_has_its_own_english_name_without_chinese_in_it() {
        with_lang(Lang::En, || {
            let mut seen = HashSet::new();
            for family in FAMILIES {
                let label = family.label.tr();
                assert!(
                    !label.is_empty() && !has_cjk(label),
                    "{}：{label}",
                    family.id
                );
                assert!(seen.insert(label), "英文名重复：{label}");
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_into_the_bundle_counts_as_being_in_it() {
        let root = std::env::temp_dir().join(format!("pikna-assoc-link-{}", std::process::id()));
        let macos = root.join("Pikna.app/Contents/MacOS");
        let bin = root.join("bin");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(macos.join("pikna"), b"").unwrap();
        std::os::unix::fs::symlink(macos.join("pikna"), bin.join("pikna")).unwrap();

        let through_link = finder_steps(&bin.join("pikna"));
        let nowhere = finder_steps(&root.join("nowhere/pikna"));
        std::fs::remove_dir_all(&root).ok();

        assert!(!through_link.contains("裸的"), "{through_link}");
        assert!(nowhere.contains("裸的"), "{nowhere}");
    }

    #[test]
    fn only_listed_families_are_real_families() {
        for id in OPEN_WITH_ONLY {
            assert!(FAMILIES.iter().any(|f| f.id == *id), "{id} 不是个类别");
        }
        // 图片的类别不在其中：登记默认看图软件就是为了它们
        for family in FAMILIES.iter().filter(|f| f.mimes[0].starts_with("image/")) {
            assert!(!OPEN_WITH_ONLY.contains(&family.id), "{}", family.id);
        }
    }

    #[test]
    fn mime_types_are_well_formed_and_not_shared_between_families() {
        let mut seen = HashSet::new();
        for family in FAMILIES {
            assert!(
                !family.mimes.is_empty(),
                "类别 {} 没有 MIME 类型",
                family.id
            );
            for mime in family.mimes {
                let (kind, subtype) = mime
                    .split_once('/')
                    .unwrap_or_else(|| panic!("MIME 类型缺少斜杠：{mime}"));
                assert!(
                    !kind.is_empty() && !subtype.is_empty(),
                    "MIME 类型不完整：{mime}"
                );
                assert!(
                    mime.chars().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || "/+.-".contains(c)),
                    "MIME 类型要小写，且不含空格与分号：{mime}"
                );
                assert!(seen.insert(*mime), "MIME 类型 {mime} 出现在不止一个类别里");
            }
        }
    }
}
