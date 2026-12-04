//! Windows 系统解码器（WIC）回退。
//!
//! 内置解码器不认识、或解码失败时使用：HEIC / AVIF / 各家相机原片 / JPEG XR 等，
//! 能解什么取决于系统里装了哪些编解码器（Microsoft Store 的 HEIF / AV1 / RAW 图像扩展，
//! 或相机厂商自带的 WIC 编解码器）。只取第一帧，统一转成预乘 BGRA，
//! 与内置解码器的输出一致。

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::{w, Error, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    E_OUTOFMEMORY, GENERIC_READ, WINCODEC_ERR_BADHEADER, WINCODEC_ERR_BADIMAGE,
    WINCODEC_ERR_BADSTREAMDATA, WINCODEC_ERR_COMPONENTINITIALIZEFAILURE,
    WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_FRAMEMISSING, WINCODEC_ERR_IMAGESIZEOUTOFRANGE,
    WINCODEC_ERR_STREAMREAD, WINCODEC_ERR_UNKNOWNIMAGEFORMAT, WINCODEC_ERR_UNSUPPORTEDOPERATION,
    WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatAdng, GUID_ContainerFormatBmp,
    GUID_ContainerFormatDds, GUID_ContainerFormatGif, GUID_ContainerFormatHeif,
    GUID_ContainerFormatIco, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_ContainerFormatTiff, GUID_ContainerFormatWebp, GUID_ContainerFormatWmp,
    GUID_WICPixelFormat32bppPBGRA, IWICBitmapFrameDecode, IWICColorContext, IWICImagingFactory,
    IWICMetadataQueryReader, IWICPalette, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
    WICColorContextProfile, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VT_UI2;
use windows::Win32::UI::Shell::SHCreateMemStream;

use pikna_raster::Bitmap;

use super::icc::MAX_PROFILE;
use super::{check_size, is_raw_ext, Decoded};
use crate::i18n::{tr, tr_fmt};
use crate::platform::com::Apartment;

thread_local! {
    /// 每个线程第一次用 WIC 前初始化 COM，线程退出时配对反初始化。
    static COM: Apartment = Apartment::enter();
}

/// ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND / ERROR_ACCESS_DENIED 的 HRESULT 形式。
const FILE_NOT_FOUND: HRESULT = HRESULT(0x8007_0002_u32 as i32);
const PATH_NOT_FOUND: HRESULT = HRESULT(0x8007_0003_u32 as i32);
const ACCESS_DENIED: HRESULT = HRESULT(0x8007_0005_u32 as i32);
/// MF_E_TOPO_CODEC_NOT_FOUND：HEIF 容器认得，但里面的 HEVC / AV1 视频编码没有解码器。
const NO_VIDEO_CODEC: HRESULT = HRESULT(0xC00D_5212_u32 as i32);
/// MF_E_INVALID_FILE_FORMAT：被截断、改坏的 HEIC / AVIF 在 Media Foundation 里是这个错误
/// （系统的描述是“The file does not conform to the relevant file format specification”）。
const INVALID_FILE_FORMAT: HRESULT = HRESULT(0xC00D_36BE_u32 as i32);

/// 解码的输入：磁盘上的文件，或已经在内存里的数据（压缩包里的条目）。
enum Input<'a> {
    Path(&'a Path),
    Memory(&'a [u8]),
}

pub fn decode(path: &Path) -> Result<Decoded, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    decode_input(Input::Path(path), ext.as_deref())
}

/// `ext` 是小写扩展名（可无），只用来区分相机原片并给出针对性的错误提示。
pub fn decode_bytes(data: &[u8], ext: Option<&str>) -> Result<Decoded, String> {
    decode_input(Input::Memory(data), ext)
}

fn decode_input(input: Input, ext: Option<&str>) -> Result<Decoded, String> {
    COM.with(|_| ());
    run(input, ext).map_err(|e| describe(e.code(), ext, &e.message()))
}

fn run(input: Input, ext: Option<&str>) -> windows::core::Result<Decoded> {
    // SAFETY: 传入的指针都指向本函数内仍然有效的局部数据；COM 对象的引用计数由
    // windows 封装负责。
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = match input {
            Input::Path(path) => {
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                factory.CreateDecoderFromFilename(
                    PCWSTR(wide.as_ptr()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )?
            }
            Input::Memory(data) => {
                // 内存流会复制一份数据，之后解码器不再依赖调用方的缓冲区
                let stream = SHCreateMemStream(Some(data)).ok_or(Error::from(E_OUTOFMEMORY))?;
                factory.CreateDecoderFromStream(
                    &stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnDemand,
                )?
            }
        };
        let container = decoder.GetContainerFormat()?;
        let frame = decoder.GetFrame(0)?;

        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let (w, h) = (w as usize, h as usize);
        check_size(w, h).map_err(|_| Error::from(WINCODEC_ERR_IMAGESIZEOUTOFRANGE))?;

        // 任何像素格式（调色板、CMYK、16 位、浮点……）都交给 WIC 转成预乘 BGRA。
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut px = vec![0u32; w * h];
        // 内存里的字节序是 B、G、R、A，小端 u32 即 0xAARRGGBB，正好是位图的像素格式。
        let bytes = std::slice::from_raw_parts_mut(px.as_mut_ptr().cast::<u8>(), px.len() * 4);
        converter.CopyPixels(std::ptr::null(), (w * 4) as u32, bytes)?;

        let opaque = px.iter().all(|p| p >> 24 == 0xFF);
        let bmp = Bitmap::from_argb(w, h, px, opaque);
        // HEIF / AVIF 的旋转与镜像记在容器变换里，系统解码器已经应用，不能再按 EXIF 转一次。
        let orientation = if container == GUID_ContainerFormatHeif {
            1
        } else {
            orientation(&frame)
        };
        let ext_is_raw = ext.is_some_and(is_raw_ext);
        let mut decoded = Decoded::still(
            format_name(&container, ext_is_raw),
            bmp.oriented(orientation),
        );
        // WIC 的格式转换不做色彩管理；配置文件交给 `codec::load` 去换算
        decoded.meta.icc = icc_profile(&factory, &frame);
        Ok(decoded)
    }
}

/// 一帧最多读几个颜色上下文。通常只有一个。
const MAX_COLOR_CONTEXTS: u32 = 8;

/// 帧里嵌的 ICC 配置文件（WIC 叫“颜色上下文”）。只在 EXIF 里标了 sRGB 或 Adobe RGB 的
/// 没有配置文件的字节，不算。
fn icc_profile(factory: &IWICImagingFactory, frame: &IWICBitmapFrameDecode) -> Option<Vec<u8>> {
    // SAFETY: 缓冲区都是本函数里的局部变量，长度与传给 WIC 的一致；COM 对象由 windows 封装管理。
    unsafe {
        let mut count = 0u32;
        frame.GetColorContexts(&mut [], &mut count).ok()?;
        if !(1..=MAX_COLOR_CONTEXTS).contains(&count) {
            return None;
        }
        let mut contexts: Vec<Option<IWICColorContext>> = (0..count)
            .map(|_| factory.CreateColorContext().ok())
            .collect();
        let mut filled = 0u32;
        frame.GetColorContexts(&mut contexts, &mut filled).ok()?;
        contexts
            .iter()
            .take(filled as usize)
            .flatten()
            .find_map(|context| profile_bytes(context))
    }
}

/// 颜色上下文里的配置文件内容；不是 ICC 配置文件的上下文（EXIF 色彩空间枚举）给 `None`。
///
/// # Safety
/// 只能在 WIC 可用的线程（COM 已初始化）上调用。
unsafe fn profile_bytes(context: &IWICColorContext) -> Option<Vec<u8>> {
    // SAFETY: 缓冲区与长度对应；先问大小、再按大小取。
    unsafe {
        (context.GetType().ok()? == WICColorContextProfile).then_some(())?;
        // 先给个空缓冲区：WIC 报“缓冲区不够”，同时把需要的大小写进 `len`
        let mut len = 0u32;
        let _ = context.GetProfileBytes(&mut [], &mut len);
        if len == 0 || len as usize > MAX_PROFILE {
            return None;
        }
        let mut bytes = vec![0u8; len as usize];
        context.GetProfileBytes(&mut bytes, &mut len).ok()?;
        bytes.truncate(len as usize);
        Some(bytes)
    }
}

/// 容器格式的显示名；认不出的相机原片统一叫 RAW，其余叫 WIC。
fn format_name(container: &GUID, is_raw: bool) -> &'static str {
    let known = [
        (GUID_ContainerFormatHeif, "HEIF"),
        (GUID_ContainerFormatWmp, "JPEG XR"),
        (GUID_ContainerFormatAdng, "DNG"),
        (GUID_ContainerFormatTiff, "TIFF"),
        (GUID_ContainerFormatJpeg, "JPEG"),
        (GUID_ContainerFormatPng, "PNG"),
        (GUID_ContainerFormatBmp, "BMP"),
        (GUID_ContainerFormatGif, "GIF"),
        (GUID_ContainerFormatIco, "ICO"),
        (GUID_ContainerFormatWebp, "WebP"),
        (GUID_ContainerFormatDds, "DDS"),
    ];
    known
        .iter()
        .find(|(g, _)| g == container)
        .map(|&(_, name)| name)
        .unwrap_or(if is_raw { "RAW" } else { "WIC" })
}

/// 读取 EXIF 方向（1..=8）；读不到按 1（不变换）。
fn orientation(frame: &IWICBitmapFrameDecode) -> u8 {
    // SAFETY: 只在本函数内使用元数据读取器；PROPVARIANT 读完立刻 PropVariantClear。
    unsafe {
        let Ok(reader) = frame.GetMetadataQueryReader() else {
            return 1;
        };
        // 先走系统的照片属性（JPEG / TIFF / RAW 通用），再退回各容器的 EXIF 路径。
        [
            w!("System.Photo.Orientation"),
            w!("/app1/ifd/{ushort=274}"),
            w!("/ifd/{ushort=274}"),
        ]
        .into_iter()
        .find_map(|name| read_u16(&reader, name))
        .filter(|o| (1..=8).contains(o))
        .map_or(1, |o| o as u8)
    }
}

/// 读取一个 16 位无符号整数元数据项。
///
/// # Safety
/// `name` 必须是以 NUL 结尾的有效宽字符串。
unsafe fn read_u16(reader: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u16> {
    let mut value = PROPVARIANT::default();
    // SAFETY: `value` 是有效的输出缓冲，下面用完即清；联合体只在 vt 标明为 UI2 时读取 uiVal。
    unsafe {
        reader.GetMetadataByName(name, &mut value).ok()?;
        let inner = &value.Anonymous.Anonymous;
        let found = (inner.vt == VT_UI2).then(|| inner.Anonymous.uiVal);
        let _ = PropVariantClear(&mut value);
        found
    }
}

/// 把系统的错误码翻译成给用户看的话；认不出的附上系统描述与十六进制码。
fn describe(code: HRESULT, ext: Option<&str>, detail: &str) -> String {
    match code {
        WINCODEC_ERR_UNKNOWNIMAGEFORMAT => tr("无法识别的图像格式").into(),
        WINCODEC_ERR_COMPONENTNOTFOUND => unrecognized(ext),
        NO_VIDEO_CODEC => missing_video_codec(ext),
        WINCODEC_ERR_BADIMAGE
        | WINCODEC_ERR_BADHEADER
        | WINCODEC_ERR_BADSTREAMDATA
        | WINCODEC_ERR_FRAMEMISSING
        | WINCODEC_ERR_STREAMREAD
        | INVALID_FILE_FORMAT => tr("文件已损坏或不完整").into(),
        // 容器解码器接手了这个文件却起不来：常见于被截断的 CR3 等 ISO 容器
        WINCODEC_ERR_COMPONENTINITIALIZEFAILURE => {
            tr("系统解码器无法打开该文件（文件可能已损坏）").into()
        }
        WINCODEC_ERR_IMAGESIZEOUTOFRANGE => tr("图像尺寸过大").into(),
        WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT | WINCODEC_ERR_UNSUPPORTEDOPERATION => {
            tr("系统解码器不支持该图像的像素格式").into()
        }
        FILE_NOT_FOUND | PATH_NOT_FOUND => tr("找不到文件").into(),
        ACCESS_DENIED => tr("没有权限读取文件").into(),
        _ => tr_fmt!(
            "系统解码器失败: {detail} (0x{code})",
            detail = detail.trim(),
            code = format!("{:08X}", code.0 as u32)
        ),
    }
}

/// 容器认得、里面的视频编码却没有解码器：HEIC 缺 HEVC 扩展，AVIF 缺 AV1 扩展。
fn missing_video_codec(ext: Option<&str>) -> String {
    match ext {
        Some("heic" | "heif" | "hif") => {
            tr("系统缺少 HEVC 解码器：请在 Microsoft Store 安装“HEVC 视频扩展”").into()
        }
        Some("avif" | "avifs") => {
            tr("系统缺少 AV1 解码器：请在 Microsoft Store 安装“AV1 视频扩展”").into()
        }
        _ => tr("系统缺少解码该图像所需的组件").into(),
    }
}

/// WIC 里没有任何解码器认得这个文件：可能根本不是图像，也可能缺少对应的解码组件，
/// 两种情况错误码相同，所以只能按扩展名补一句安装提示。
fn unrecognized(ext: Option<&str>) -> String {
    let hint = match ext {
        Some("heic" | "heif" | "hif") => {
            tr("HEIC 需要 Microsoft Store 的“HEIF 图像扩展”和“HEVC 视频扩展”")
        }
        Some("avif" | "avifs") => tr("AVIF 需要 Microsoft Store 的“HEIF 图像扩展”和“AV1 视频扩展”"),
        Some(e) if is_raw_ext(e) => {
            tr("相机原片需要 Microsoft Store 的“RAW 图像扩展”或相机厂商的 WIC 编解码器")
        }
        _ => return tr("无法识别的图像格式").into(),
    };
    tr_fmt!(
        "无法识别：文件不是有效图像，或系统缺少解码组件（{hint}）",
        hint = hint
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    use super::*;
    use crate::codec::{decode_hint, load};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    fn builtin(name: &str) -> Bitmap {
        let path = fixture(name);
        let ext = path.extension().and_then(|e| e.to_str());
        let data = std::fs::read(&path).unwrap();
        let mut d = decode_hint(&data, ext).unwrap();
        assert_eq!(d.frames.len(), 1, "{name}");
        d.frames.remove(0).bmp
    }

    fn system(name: &str) -> Bitmap {
        let mut d = decode(&fixture(name)).unwrap();
        assert_eq!(d.frames.len(), 1, "{name}");
        d.frames.remove(0).bmp
    }

    /// 两张位图尺寸相同、每个通道相差不超过 `tol`。
    fn assert_close(name: &str, a: &Bitmap, b: &Bitmap, tol: i32) {
        assert_eq!((a.w, a.h), (b.w, b.h), "{name}: 尺寸");
        let worst = a
            .px
            .iter()
            .zip(&b.px)
            .flat_map(|(&p, &q)| {
                (0..4).map(move |i| ((p >> (8 * i)) & 0xFF) as i32 - ((q >> (8 * i)) & 0xFF) as i32)
            })
            .map(i32::abs)
            .max()
            .unwrap_or(0);
        assert!(worst <= tol, "{name}: 最大通道差 {worst} 超过 {tol}");
        assert_eq!(a.opaque, b.opaque, "{name}: opaque");
    }

    /// 测试用临时文件，离开作用域即删除。每个文件独占一个文件夹：测试是并行跑的，
    /// 共用文件夹的话，一个测试收尾时删掉文件夹，可能正好落在另一个测试刚建好文件夹、还没写文件的间隙里。
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, data: &[u8]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "pikna-wic-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, data).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = self.0.parent().map(std::fs::remove_dir);
        }
    }

    /// 16x8 的四象限图：左上红、右上蓝、左下绿、右下白。
    fn assert_quadrants(b: &Bitmap) {
        assert_eq!((b.w, b.h), (16, 8));
        let at = |x: usize, y: usize| b.px[y * b.w + x];
        assert_eq!(at(4, 2), 0xFFFF_0000);
        assert_eq!(at(12, 2), 0xFF00_00FF);
        assert_eq!(at(4, 6), 0xFF00_FF00);
        assert_eq!(at(12, 6), 0xFFFF_FFFF);
    }

    #[test]
    fn png_matches_builtin_including_alpha() {
        for name in ["quad.png", "quad-a.png"] {
            assert_close(name, &system(name), &builtin(name), 1);
        }
    }

    #[test]
    #[cfg(feature = "legacy")]
    fn bmp_matches_builtin() {
        for name in ["24bit.bmp", "8bit.bmp"] {
            assert_close(name, &system(name), &builtin(name), 1);
        }
    }

    #[test]
    #[cfg(feature = "tiff")]
    fn tiff_matches_builtin() {
        for name in ["deflate.tif", "lzw.tif"] {
            assert_close(name, &system(name), &builtin(name), 1);
        }
    }

    #[test]
    fn jpeg_is_close_to_builtin() {
        // 两边的 IDCT 与色度上采样实现不同，允许小幅差异。
        let name = "gradient.jpg";
        assert_close(name, &system(name), &builtin(name), 8);
    }

    #[test]
    fn jpeg_exif_orientation_is_applied() {
        let plain = std::fs::read(fixture("gradient.jpg")).unwrap();
        let rotated = TempFile::new("rot6.jpg", &crate::codec::jpeg_with_orientation(&plain, 6));
        let b = decode(&rotated.0).unwrap().frames.remove(0).bmp;
        // 16x8 带方向 6（顺时针 90°），显示尺寸应为 8x16
        assert_eq!((b.w, b.h), (8, 16));
    }

    /// 嵌着的配置文件原样取出来，没有的就是没有——不会把 WIC 为“没标色彩”编造的上下文当配置文件。
    #[test]
    fn embedded_profiles_are_handed_over_as_they_are() {
        let p3: &[u8] = include_bytes!("../../tests/fixtures/icc/DisplayP3-v4.icc");
        let names = [
            "p3.png",
            "p3.jpg",
            #[cfg(feature = "tiff")]
            "p3.tif",
        ];
        for name in names {
            let d = decode(&fixture(name)).unwrap();
            assert_eq!(d.meta.icc.as_deref(), Some(p3), "{name}");
        }
        for name in ["quad.png", "gradient.jpg"] {
            assert_eq!(decode(&fixture(name)).unwrap().meta.icc, None, "{name}");
        }
    }

    /// 经 `load` 之后，系统解码器解出来的 P3 图像与内置解码器的结果一致：都换成了 sRGB。
    #[test]
    fn system_decoded_p3_images_are_converted_too() {
        let direct = decode(&fixture("p3.png")).unwrap();
        assert!(direct.meta.icc.is_some());
        let converted = crate::codec::into_srgb(direct);
        assert!(converted.meta.icc.is_none());
        let builtin = load(&fixture("p3.png")).unwrap();
        assert_close(
            "p3.png",
            &converted.frames[0].bmp,
            &builtin.frames[0].bmp,
            1,
        );
    }

    #[test]
    fn palette_tiff_is_decoded_by_system_decoder() {
        // 内置 TIFF 解码器不支持调色板，`load` 应当回退到系统解码器。
        assert_quadrants(&system("palette.tif"));
        let d = load(&fixture("palette.tif")).unwrap();
        assert_quadrants(&d.frames[0].bmp);
    }

    #[test]
    fn raw_extension_goes_straight_to_system_decoder() {
        // 相机原片多是 TIFF 容器，内置 TIFF 解码器只会读到缩略图，所以按扩展名直接交给系统；
        // WIC 按内容而不是扩展名识别，这里用 BMP 冒充一个 .dng 来验证这条路径能走通。
        let data = std::fs::read(fixture("24bit.bmp")).unwrap();
        let fake = TempFile::new("fake.dng", &data);
        let d = load(&fake.0).unwrap();
        assert_eq!(d.format, "BMP");
        assert_quadrants(&d.frames[0].bmp);
    }

    #[test]
    fn unrecognized_and_missing_files_report_readable_errors() {
        let text = TempFile::new("notes.bin", b"this is not an image");
        let err = decode(&text.0).err().expect("文本文件不该解码成功");
        assert_eq!(err, "无法识别的图像格式");

        let missing = std::env::temp_dir().join("pikna-no-such-file.heic");
        let err = decode(&missing).err().expect("不存在的文件不该解码成功");
        assert_eq!(err, "找不到文件");
    }

    #[test]
    fn decoding_leaves_the_thread_ready_for_winit_ole_init() {
        // 回归：曾把 COM 初始化成多线程套间，之后 winit 的 OleInitialize 因
        // RPC_E_CHANGED_MODE 而 panic。OleInitialize 内部就是以单线程套间初始化 COM。
        assert!(decode(&fixture("24bit.bmp")).is_ok(), "BMP 应当解码成功");
        // SAFETY: 无指针参数；成功时与下面的 CoUninitialize 配对。
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert!(hr.is_ok(), "{hr:?}");
        // SAFETY: 与上面成功的 CoInitializeEx 配对。
        unsafe { CoUninitialize() };
    }

    #[test]
    fn describe_maps_known_codes() {
        let d = |c: HRESULT, ext| describe(c, ext, "detail");
        assert_eq!(
            d(WINCODEC_ERR_UNKNOWNIMAGEFORMAT, None),
            "无法识别的图像格式"
        );
        // 没有解码器认得：带安装提示的只有系统才有的格式，其余就是认不出
        assert!(d(WINCODEC_ERR_COMPONENTNOTFOUND, Some("heic")).contains("HEVC"));
        assert!(d(WINCODEC_ERR_COMPONENTNOTFOUND, Some("avif")).contains("AV1"));
        assert!(d(WINCODEC_ERR_COMPONENTNOTFOUND, Some("cr2")).contains("RAW"));
        assert_eq!(
            d(WINCODEC_ERR_COMPONENTNOTFOUND, Some("png")),
            "无法识别的图像格式"
        );
        // 容器认得但缺视频解码器（本机装了 HEIF 扩展、没装 HEVC / AV1 扩展时的真实错误码）
        assert!(d(NO_VIDEO_CODEC, Some("heic")).contains("HEVC"));
        assert!(d(NO_VIDEO_CODEC, Some("avif")).contains("AV1"));
        assert_eq!(
            d(NO_VIDEO_CODEC, Some("dng")),
            "系统缺少解码该图像所需的组件"
        );
        assert_eq!(d(WINCODEC_ERR_BADHEADER, None), "文件已损坏或不完整");
        // 被改坏的 HEIC / AVIF：系统只肯用英文说“文件不符合格式规范”，这里说成同一句人话
        assert_eq!(d(INVALID_FILE_FORMAT, None), "文件已损坏或不完整");
        assert!(d(WINCODEC_ERR_COMPONENTINITIALIZEFAILURE, None).contains("已损坏"));
        assert_eq!(d(ACCESS_DENIED, None), "没有权限读取文件");
        // 认不出的错误码保留系统描述与十六进制码
        let other = d(HRESULT(0x8000_4005_u32 as i32), None);
        assert!(
            other.contains("detail") && other.contains("0x80004005"),
            "{other}"
        );
    }

    #[test]
    fn format_names_prefer_container_then_raw_then_generic() {
        assert_eq!(format_name(&GUID_ContainerFormatHeif, false), "HEIF");
        assert_eq!(format_name(&GUID::from_u128(1), true), "RAW");
        assert_eq!(format_name(&GUID::from_u128(1), false), "WIC");
    }
}
