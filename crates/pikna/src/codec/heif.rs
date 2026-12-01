//! HEIF / AVIF 的系统解码（Linux 等非 macOS 的类 Unix 系统）：运行时才去加载系统里的 libheif。
//!
//! 像 Windows 上的 WIC 一样，把它当作“系统提供的解码器”：不链接、也不自带。
//! HEVC 的解码器背着专利，AV1 的又太大（远超我们的体积预算），而 libheif 加上它的解码插件
//! 是各发行版的标配（图像查看器、缩略图程序都在用）。没装，或者缺了某种编码的解码插件，
//! 就如实告诉用户该装什么。
//!
//! 环境变量 `PIKNA_LIBHEIF` 可以指定要用的 libheif 文件：装在非标准位置时用，测试也靠它。
//!
//! 输出与内置解码器一致：只取主图像，转成预乘 ARGB。旋转与镜像记在容器的变换里，
//! 由 libheif 解码时做完；EXIF 里的方向标签对 HEIF 无效，不能再转一次，
//! 也不能原样带走（[`exif::portable`] 会把它改成 1）。

use std::ffi::{c_char, c_int, c_void, CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use pikna_raster::Bitmap;

use super::{check_size, exif, Decoded, Error, HeifCodec};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::meta::Metadata;

/// 依次尝试的库文件名：带版本号的是各发行版装的运行库，不带的通常只在装了开发包时才有。
const LIBRARY_NAMES: [&str; 2] = ["libheif.so.1", "libheif.so"];

/// 用户指定库文件的环境变量。
const OVERRIDE_VAR: &str = "PIKNA_LIBHEIF";

const NOT_INSTALLED: Msg = n_("没有找到 libheif：打开 HEIC / AVIF 要靠它解码\
（Debian / Ubuntu：sudo apt install libheif1；Fedora：sudo dnf install libheif）");

/// 元数据（EXIF、ICC）的大小上限：超过的当作不存在，防止损坏的文件申请巨量内存。
const MAX_METADATA: usize = 16 << 20;

// libheif 的枚举值（heif.h、heif_error.h）。
const COLORSPACE_RGB: c_int = 1;
const CHROMA_INTERLEAVED_RGBA: c_int = 11;
const CHANNEL_INTERLEAVED: c_int = 10;
/// 错误码（heif_error_code）。
const ERR_INVALID_INPUT: c_int = 2;
const ERR_UNSUPPORTED_FILETYPE: c_int = 3;
const ERR_UNSUPPORTED_FEATURE: c_int = 4;
const ERR_MEMORY: c_int = 6;
const ERR_PLUGIN_LOADING: c_int = 11;
/// 子错误码：缺这种编码的解码插件。1.17 及以前报“不支持的编码”，较新的版本有专门的错误。
const SUB_UNSUPPORTED_CODEC: c_int = 3000;
const SUB_NO_MATCHING_DECODER: c_int = 6003;
/// 配置文件类型（heif_color_profile_type）是四个字符拼成的整数：整份 ICC 是 `prof` 或 `rICC`，
/// `nclx` 只是几个编号，没有可带走的配置文件。
const PROFILE_PROF: u32 = u32::from_be_bytes(*b"prof");
const PROFILE_RICC: u32 = u32::from_be_bytes(*b"rICC");

/// libheif 的 `heif_error`，按值返回。
#[repr(C)]
#[derive(Clone, Copy)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    /// 指向 libheif 里的静态字符串。
    message: *const c_char,
}

/// libheif 的对象都是不透明指针；释放函数在 C 里收的是 `const` 或非 `const` 指针，调用约定上没有差别。
type Object = *mut c_void;
type Release = unsafe extern "C" fn(Object);

/// 读取元数据用的几个函数。老版本的 libheif 里可能缺，缺了就不带元数据，图像照样能解。
struct MetaApi {
    ids: unsafe extern "C" fn(Object, *const c_char, *mut u32, c_int) -> c_int,
    size: unsafe extern "C" fn(Object, u32) -> usize,
    data: unsafe extern "C" fn(Object, u32, *mut c_void) -> HeifError,
    profile_type: unsafe extern "C" fn(Object) -> u32,
    profile_size: unsafe extern "C" fn(Object) -> usize,
    profile_data: unsafe extern "C" fn(Object, *mut c_void) -> HeifError,
}

/// 用到的 libheif 函数。库句柄不保存也不关闭：加载一次，用到进程结束。
struct Api {
    context_alloc: unsafe extern "C" fn() -> Object,
    context_free: Release,
    read_from_memory:
        unsafe extern "C" fn(Object, *const c_void, usize, *const c_void) -> HeifError,
    primary_handle: unsafe extern "C" fn(Object, *mut Object) -> HeifError,
    handle_release: Release,
    handle_width: unsafe extern "C" fn(Object) -> c_int,
    handle_height: unsafe extern "C" fn(Object) -> c_int,
    /// 颜色是否已经乘过 alpha；老版本里没有，没有就按没乘过处理。
    handle_premultiplied: Option<unsafe extern "C" fn(Object) -> c_int>,
    decode: unsafe extern "C" fn(Object, *mut Object, c_int, c_int, *const c_void) -> HeifError,
    image_release: Release,
    image_width: unsafe extern "C" fn(Object, c_int) -> c_int,
    image_height: unsafe extern "C" fn(Object, c_int) -> c_int,
    image_plane: unsafe extern "C" fn(Object, c_int, *mut c_int) -> *const u8,
    meta: Option<MetaApi>,
}

/// 解码失败的原因。“系统里没有库、缺解码插件”与“文件本身有问题”要分得开：
/// 前者是环境问题（测试里据此跳过），后者才是缺陷。
#[derive(Debug, PartialEq, Eq)]
enum Failure {
    /// 没有 libheif，或装的不能用。
    NoLibrary(String),
    /// 有 libheif，但缺这种编码的解码插件。
    NoDecoder(String),
    /// 其他：文件损坏、用到了不支持的特性……
    Other(String),
}

impl Failure {
    fn into_message(self) -> String {
        match self {
            Failure::NoLibrary(m) | Failure::NoDecoder(m) | Failure::Other(m) => m,
        }
    }
}

/// 解码一段 HEIF / AVIF 数据。
pub fn decode(data: &[u8], codec: HeifCodec) -> Result<Decoded, String> {
    decode_detailed(data, codec).map_err(Failure::into_message)
}

fn decode_detailed(data: &[u8], codec: HeifCodec) -> Result<Decoded, Failure> {
    run(api()?, data, codec)
}

/// 取（第一次用时加载）libheif。加载失败不记住：用户照提示装好之后，下一次打开就能用，不必重启。
fn api() -> Result<&'static Api, Failure> {
    static API: OnceLock<Api> = OnceLock::new();
    if let Some(api) = API.get() {
        return Ok(api);
    }
    let requested = std::env::var_os(OVERRIDE_VAR).filter(|v| !v.is_empty());
    let api = open_library(requested.as_deref())
        .and_then(load)
        .map_err(Failure::NoLibrary)?;
    Ok(API.get_or_init(|| api))
}

/// 打开 libheif 的库文件：指定了就只试指定的，没指定就依次试 [`LIBRARY_NAMES`]。
fn open_library(requested: Option<&OsStr>) -> Result<*mut c_void, String> {
    if let Some(path) = requested {
        return dlopen(path).map_err(|why| {
            tr_fmt!(
                "{var} 指定的 {path} 打不开：{why}",
                path = Path::new(path).display(),
                var = OVERRIDE_VAR,
                why = why
            )
        });
    }
    LIBRARY_NAMES
        .iter()
        .find_map(|name| dlopen(OsStr::new(name)).ok())
        .ok_or_else(|| NOT_INSTALLED.to_string())
}

fn dlopen(name: &OsStr) -> Result<*mut c_void, String> {
    let name = CString::new(name.as_bytes()).map_err(|_| tr("路径里有 NUL 字符").to_string())?;
    // SAFETY: `name` 是以 NUL 结尾的有效字符串；dlopen 对任何这样的输入都是安全的。
    let lib = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if lib.is_null() {
        return Err(dlerror());
    }
    Ok(lib)
}

fn dlerror() -> String {
    // SAFETY: dlerror 返回 NUL 结尾的字符串，或空指针；字符串在下一次 dl* 调用之前有效，这里立刻复制。
    unsafe {
        let text = libc::dlerror();
        if text.is_null() {
            tr("未知错误").to_string()
        } else {
            CStr::from_ptr(text).to_string_lossy().into_owned()
        }
    }
}

/// 在 `lib` 里找一个函数。`T` 必须是与它的 C 签名一致的函数指针类型。
fn symbol<T: Copy>(lib: *mut c_void, name: &CStr) -> Result<T, String> {
    const { assert!(size_of::<T>() == size_of::<*mut c_void>()) };
    // SAFETY: `lib` 是 dlopen 返回的有效句柄，`name` 以 NUL 结尾。
    let found = unsafe { libc::dlsym(lib, name.as_ptr()) };
    if found.is_null() {
        return Err(tr_fmt!("libheif 版本太旧，缺少 {}", name.to_string_lossy()));
    }
    // SAFETY: 调用处保证 `T` 是该符号的函数指针类型；大小已在上面断言与数据指针相同。
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&found) })
}

fn load_meta(lib: *mut c_void) -> Result<MetaApi, String> {
    Ok(MetaApi {
        ids: symbol(lib, c"heif_image_handle_get_list_of_metadata_block_IDs")?,
        size: symbol(lib, c"heif_image_handle_get_metadata_size")?,
        data: symbol(lib, c"heif_image_handle_get_metadata")?,
        profile_type: symbol(lib, c"heif_image_handle_get_color_profile_type")?,
        profile_size: symbol(lib, c"heif_image_handle_get_raw_color_profile_size")?,
        profile_data: symbol(lib, c"heif_image_handle_get_raw_color_profile")?,
    })
}

fn load(lib: *mut c_void) -> Result<Api, String> {
    let api = Api {
        context_alloc: symbol(lib, c"heif_context_alloc")?,
        context_free: symbol(lib, c"heif_context_free")?,
        read_from_memory: symbol(lib, c"heif_context_read_from_memory_without_copy")?,
        primary_handle: symbol(lib, c"heif_context_get_primary_image_handle")?,
        handle_release: symbol(lib, c"heif_image_handle_release")?,
        handle_width: symbol(lib, c"heif_image_handle_get_width")?,
        handle_height: symbol(lib, c"heif_image_handle_get_height")?,
        handle_premultiplied: symbol(lib, c"heif_image_handle_is_premultiplied_alpha").ok(),
        decode: symbol(lib, c"heif_decode_image")?,
        image_release: symbol(lib, c"heif_image_release")?,
        image_width: symbol(lib, c"heif_image_get_width")?,
        image_height: symbol(lib, c"heif_image_get_height")?,
        image_plane: symbol(lib, c"heif_image_get_plane_readonly")?,
        meta: load_meta(lib).ok(),
    };
    // 1.13 起要求先初始化（载入解码插件）；更老的版本没有这个函数，也不需要。
    if let Ok(init) = symbol::<unsafe extern "C" fn(*const c_void) -> HeifError>(lib, c"heif_init")
    {
        // SAFETY: 参数传空指针表示默认参数。返回的错误无关紧要：真有问题，后面的解码会报出来。
        let _ = unsafe { init(ptr::null()) };
    }
    Ok(api)
}

/// 离开作用域时释放一个 libheif 对象。
struct Owned {
    ptr: Object,
    release: Release,
}

impl Owned {
    /// 空指针（调用失败）返回 `None`，不会去调释放函数。
    ///
    /// 不能写成 `(!ptr.is_null()).then_some(Self { .. })`：`then_some` 的参数先算好，条件不成立时
    /// 那个对象会被当场丢弃，丢弃就是一次释放。libheif 碰巧容忍空指针，换成别的库就是崩溃。
    fn new(ptr: Object, release: Release) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self { ptr, release })
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `ptr` 非空，且是 libheif 交出来、尚未释放的对象；每个对象只在这里释放一次。
        unsafe { (self.release)(self.ptr) }
    }
}

/// 缺解码插件时告诉用户该装什么。libheif 只在启动后第一次用的时候载入插件，所以装完要重新打开 pikna。
fn missing_decoder(codec: HeifCodec) -> String {
    let (problem, hint) = match codec {
        HeifCodec::Hevc => (
            tr("libheif 缺少 HEVC 解码插件，打不开 HEIC"),
            tr("Debian / Ubuntu：sudo apt install libheif-plugin-libde265；Fedora：从 RPM Fusion 装 libheif-freeworld"),
        ),
        HeifCodec::Av1 => (
            tr("libheif 缺少 AV1 解码插件，打不开 AVIF"),
            tr("Debian / Ubuntu：sudo apt install libheif-plugin-aomdec 或 libheif-plugin-dav1d"),
        ),
        HeifCodec::Other => (
            tr("libheif 缺少解码这种图像编码的插件"),
            tr("到系统的软件仓库里找 libheif 的对应插件"),
        ),
    };
    tr_fmt!(
        "{problem}（{hint}；装好后要重新打开 pikna）",
        problem = problem,
        hint = hint
    )
}

/// 把 libheif 的错误翻成给用户看的话。
fn classify(code: c_int, subcode: c_int, message: &str, codec: HeifCodec) -> Failure {
    match (code, subcode) {
        (ERR_UNSUPPORTED_FEATURE, SUB_UNSUPPORTED_CODEC)
        | (ERR_PLUGIN_LOADING, SUB_NO_MATCHING_DECODER) => {
            Failure::NoDecoder(missing_decoder(codec))
        }
        (ERR_UNSUPPORTED_FILETYPE, _) => Failure::Other(tr("无法识别的图像格式").into()),
        (ERR_INVALID_INPUT, _) => Failure::Other(tr("文件已损坏或不完整").into()),
        (ERR_MEMORY, _) => Failure::Other(tr("内存不足，无法解码这张图像").into()),
        _ => Failure::Other(tr_fmt!(
            "HEIF: {message}（错误 {code}.{subcode}）",
            message = message.trim(),
            code = code,
            subcode = subcode
        )),
    }
}

/// 检查 libheif 的返回值。
fn check(err: HeifError, codec: HeifCodec) -> Result<(), Failure> {
    if err.code == 0 {
        return Ok(());
    }
    let message = if err.message.is_null() {
        String::new()
    } else {
        // SAFETY: libheif 的错误信息是静态的、NUL 结尾的字符串。
        unsafe { CStr::from_ptr(err.message) }
            .to_string_lossy()
            .into_owned()
    };
    Err(classify(err.code, err.subcode, &message, codec))
}

/// 尺寸不合理（零、过大）时的失败。
fn refuse(e: Error) -> Failure {
    Failure::Other(match e {
        Error::Unrecognized => tr("无法识别的图像格式").into(),
        Error::Failed(msg) => msg,
    })
}

fn dimension(n: c_int) -> usize {
    usize::try_from(n).unwrap_or(0)
}

fn run(api: &Api, data: &[u8], codec: HeifCodec) -> Result<Decoded, Failure> {
    // SAFETY（本函数里的 unsafe 块）：指针都来自 libheif 刚交出来的对象，并由 `Owned` 在离开
    // 作用域时按相反的顺序释放；`data` 在整个解码期间有效（libheif 不复制，只借用，`ctx` 先于它释放）。
    let ctx = unsafe { Owned::new((api.context_alloc)(), api.context_free) }
        .ok_or_else(|| Failure::Other(tr("内存不足，无法解码这张图像").into()))?;
    check(
        unsafe { (api.read_from_memory)(ctx.ptr, data.as_ptr().cast(), data.len(), ptr::null()) },
        codec,
    )?;
    let mut raw = ptr::null_mut();
    check(unsafe { (api.primary_handle)(ctx.ptr, &mut raw) }, codec)?;
    let handle = Owned::new(raw, api.handle_release)
        .ok_or_else(|| Failure::Other(tr("文件里没有主图像").into()))?;

    // 先看尺寸再解码：libheif 自己的上限比我们宽得多，不拦的话一个畸形文件能要走几个 GB。
    let (w, h) = unsafe {
        (
            (api.handle_width)(handle.ptr),
            (api.handle_height)(handle.ptr),
        )
    };
    check_size(dimension(w), dimension(h)).map_err(refuse)?;

    let mut raw = ptr::null_mut();
    let decoded = unsafe {
        (api.decode)(
            handle.ptr,
            &mut raw,
            COLORSPACE_RGB,
            CHROMA_INTERLEAVED_RGBA,
            ptr::null(),
        )
    };
    check(decoded, codec)?;
    let image = Owned::new(raw, api.image_release)
        .ok_or_else(|| Failure::Other(tr("解码没有产生图像").into()))?;
    let (w, h) = unsafe {
        (
            dimension((api.image_width)(image.ptr, CHANNEL_INTERLEAVED)),
            dimension((api.image_height)(image.ptr, CHANNEL_INTERLEAVED)),
        )
    };
    check_size(w, h).map_err(refuse)?;

    let mut stride: c_int = 0;
    let plane = unsafe { (api.image_plane)(image.ptr, CHANNEL_INTERLEAVED, &mut stride) };
    let stride = dimension(stride);
    if plane.is_null() || stride < w * 4 {
        return Err(Failure::Other(tr("解码结果缺少像素数据").into()));
    }
    // 最后一行后面的补齐字节不一定属于这块内存，所以只借到最后一行的像素末尾。
    let len = stride
        .checked_mul(h - 1)
        .and_then(|rows| rows.checked_add(w * 4))
        .ok_or_else(|| Failure::Other(tr("图像尺寸过大").into()))?;
    // SAFETY: libheif 给的平面至少有 `stride * (h - 1) + w * 4` 字节，在 `image` 释放之前有效。
    let rgba = unsafe { std::slice::from_raw_parts(plane, len) };
    let premultiplied = api
        .handle_premultiplied
        .is_some_and(|f| unsafe { f(handle.ptr) } != 0);
    let bmp = Bitmap::from_rgba8_rows(w, h, stride, rgba, premultiplied);

    let mut decoded = Decoded::still(
        match codec {
            HeifCodec::Av1 => "AVIF",
            HeifCodec::Hevc | HeifCodec::Other => "HEIF",
        },
        bmp,
    );
    if let Some(m) = &api.meta {
        decoded.meta = Metadata {
            exif: read_exif(m, handle.ptr),
            icc: read_icc(m, handle.ptr),
            ..Metadata::default()
        };
    }
    Ok(decoded)
}

/// 图像的 EXIF：整理成能随图带走的一份（方向标签已改成 1，见 [`exif::portable`]）。
fn read_exif(m: &MetaApi, handle: Object) -> Option<Vec<u8>> {
    let mut ids = [0u32; 4];
    // SAFETY: `handle` 是有效的图像句柄；缓冲区能放下传给 libheif 的个数。
    let found = unsafe {
        (m.ids)(
            handle,
            c"Exif".as_ptr(),
            ids.as_mut_ptr(),
            ids.len() as c_int,
        )
    };
    if found < 1 {
        return None;
    }
    // SAFETY: 缓冲区的长度正是 libheif 报出的大小。
    let item = unsafe {
        let len = (m.size)(handle, ids[0]);
        if len == 0 || len > MAX_METADATA {
            return None;
        }
        let mut item = vec![0u8; len];
        ((m.data)(handle, ids[0], item.as_mut_ptr().cast()).code == 0).then_some(item)?
    };
    exif::portable(exif_data(&item)?)
}

/// HEIF 里的 Exif 项：前 4 个字节（大端）说明 TIFF 数据从其后的第几个字节开始。
fn exif_data(item: &[u8]) -> Option<&[u8]> {
    let offset = u32::from_be_bytes(item.get(..4)?.try_into().ok()?) as usize;
    item.get(4..)?.get(offset..)
}

/// 图像自带的 ICC 配置文件（只有整份配置文件才算，`nclx` 之类的编号不算）。
fn read_icc(m: &MetaApi, handle: Object) -> Option<Vec<u8>> {
    // SAFETY: `handle` 是有效的图像句柄；缓冲区的长度正是 libheif 报出的大小。
    unsafe {
        let kind = (m.profile_type)(handle);
        if kind != PROFILE_PROF && kind != PROFILE_RICC {
            return None;
        }
        let size = (m.profile_size)(handle);
        if size == 0 || size > MAX_METADATA {
            return None;
        }
        let mut icc = vec![0u8; size];
        ((m.profile_data)(handle, icc.as_mut_ptr().cast()).code == 0).then_some(icc)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::codec::fixture_tests::{
        assert_quads, near, still, BLUE, GREEN, OPAQUE, RED, WHITE, WITH_ALPHA,
    };
    use crate::codec::{heif_codec, load, load_bytes};

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../tests/fixtures/", $name)) as &[u8]
        };
    }

    /// 设了它，缺库、缺解码插件就算失败（CI 里装齐了依赖，不该悄悄跳过）；没设就跳过那一项测试。
    const REQUIRE_VAR: &str = "PIKNA_REQUIRE_HEIF";

    /// 有损压缩的色差上限。
    const TOLERANCE: u32 = 8;

    fn codec_of(data: &[u8]) -> HeifCodec {
        heif_codec(data).expect("样本应当是 HEIF 家族的文件")
    }

    /// 用 libheif 解码；系统缺库或缺插件时返回 `None`（测试跳过），设了 [`REQUIRE_VAR`] 则直接失败。
    fn decode_or_skip(data: &[u8]) -> Option<Decoded> {
        match decode_detailed(data, codec_of(data)) {
            Ok(d) => Some(d),
            Err(Failure::NoLibrary(why) | Failure::NoDecoder(why))
                if std::env::var_os(REQUIRE_VAR).is_none() =>
            {
                eprintln!("跳过：{why}");
                None
            }
            Err(e) => panic!("解码失败: {e:?}"),
        }
    }

    /// 调用失败返回的空指针既不能包成 `Owned`，也不能交给释放函数：`bool::then_some` 的参数先算好，
    /// 条件不成立时对象会被当场丢弃，丢弃就是一次释放。libheif 碰巧容忍空指针，换成别的库（比如
    /// macOS 的 `CFRelease`）就是崩溃，所以把行为钉住。
    #[test]
    fn a_null_pointer_is_never_released() {
        static RELEASED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn count(_: Object) {
            RELEASED.fetch_add(1, Ordering::SeqCst);
        }

        assert!(Owned::new(ptr::null_mut(), count).is_none());
        assert_eq!(RELEASED.load(Ordering::SeqCst), 0, "空指针被释放了");

        // 对照：非空的指针离开作用域时释放一次（它只是个记号，`count` 不会去碰它）
        drop(Owned::new(ptr::dangling_mut::<c_void>(), count));
        assert_eq!(RELEASED.load(Ordering::SeqCst), 1);
    }

    fn fixture_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    #[test]
    fn avif_four_quadrants() {
        let Some(d) = decode_or_skip(fixture!("quad.avif")) else {
            return;
        };
        assert_eq!(d.format, "AVIF");
        let b = still(d);
        assert!(b.opaque);
        assert_quads(&b, OPAQUE, TOLERANCE);
    }

    #[test]
    fn avif_alpha_comes_out_premultiplied() {
        let Some(d) = decode_or_skip(fixture!("quad-a.avif")) else {
            return;
        };
        let b = still(d);
        assert!(!b.opaque);
        assert_quads(&b, WITH_ALPHA, TOLERANCE);
    }

    #[test]
    fn heic_four_quadrants() {
        let Some(d) = decode_or_skip(fixture!("quad.heic")) else {
            return;
        };
        assert_eq!(d.format, "HEIF");
        assert_quads(&still(d), OPAQUE, TOLERANCE);
    }

    #[test]
    fn the_container_rotation_is_applied_exactly_once() {
        // 样本是 16x8 的四象限图，容器里记了 `irot`，显示出来是 8x16：libheif 已经转好，
        // 这里不能再按 EXIF 转一次
        let Some(d) = decode_or_skip(fixture!("rot6.heic")) else {
            return;
        };
        let b = still(d);
        assert_eq!((b.w, b.h), (8, 16));
        let at = |x: usize, y: usize| b.px[y * b.w + x];
        let corners = [at(1, 2), at(6, 2), at(1, 13), at(6, 13)];
        for (got, want) in corners.iter().zip([GREEN, RED, WHITE, BLUE]) {
            assert!(
                near(*got, want, TOLERANCE),
                "得到 {got:#010X}，期望 {want:#010X}"
            );
        }
    }

    #[test]
    fn exif_and_icc_travel_with_the_image() {
        let Some(d) = decode_or_skip(fixture!("meta.heic")) else {
            return;
        };
        let exif = d.meta.exif.as_deref().expect("应带 EXIF");
        assert!(
            exif.windows(5).any(|w| w == b"pikna"),
            "EXIF 里的 Make 标签"
        );
        assert_eq!(exif::orientation(exif), Some(1));
        let icc = d.meta.icc.as_deref().expect("应带 ICC 配置文件");
        assert_eq!(icc.len(), 588);
        assert_eq!(&icc[36..40], b"acsp", "ICC 头里的签名");
    }

    #[test]
    fn a_file_without_metadata_has_none() {
        let Some(d) = decode_or_skip(fixture!("quad.avif")) else {
            return;
        };
        assert_eq!((d.meta.exif, d.meta.icc), (None, None));
    }

    #[test]
    fn the_entry_points_route_to_libheif() {
        if decode_or_skip(fixture!("quad.avif")).is_none() {
            return;
        }
        let from_bytes = load_bytes(fixture!("quad.avif"), "photos/quad.avif").unwrap();
        assert_eq!(from_bytes.format, "AVIF");
        let from_disk = load(&fixture_path("quad.avif")).unwrap();
        assert_eq!(from_disk.format, "AVIF");
        // 扩展名不对也认得出（内置解码器不认识，再回退到系统解码器）
        let disguised = load_bytes(fixture!("quad.avif"), "photos/quad.jpg").unwrap();
        assert_eq!(disguised.format, "AVIF");
    }

    #[test]
    fn a_truncated_file_is_reported_as_broken() {
        let data = &fixture!("quad.avif")[..200];
        match decode_detailed(data, HeifCodec::Av1).err() {
            Some(Failure::Other(msg)) => assert_eq!(msg, "文件已损坏或不完整"),
            Some(Failure::NoLibrary(why)) if std::env::var_os(REQUIRE_VAR).is_none() => {
                eprintln!("跳过：{why}");
            }
            other => panic!("得到 {other:?}"),
        }
    }

    /// 每个长度的截断、每个位置上的单字节改动：只能得到错误或一张图，不能崩溃、卡死。
    fn survives_damage(data: &[u8]) {
        let codec = codec_of(data);
        for len in 0..data.len() {
            let _ = decode_detailed(&data[..len], codec);
        }
        let mut damaged = data.to_vec();
        for i in 0..data.len() {
            damaged[i] ^= 0xFF;
            let _ = decode_detailed(&damaged, codec);
            damaged[i] ^= 0xFF;
        }
    }

    #[test]
    fn damaged_files_never_crash_the_decoder() {
        for data in [fixture!("quad.avif"), fixture!("quad-a.avif")] {
            if decode_or_skip(data).is_some() {
                survives_damage(data);
            }
        }
        for data in [fixture!("quad.heic"), fixture!("meta.heic")] {
            if decode_or_skip(data).is_some() {
                survives_damage(data);
            }
        }
    }

    #[test]
    fn a_missing_decoder_is_told_apart_from_a_broken_file() {
        let missing = |code, sub| classify(code, sub, "", HeifCodec::Hevc);
        // 1.17 的实测：HEVC 没有解码插件，报 4.3000；较新的版本报 11.6003
        for failure in [missing(4, 3000), missing(11, 6003)] {
            let Failure::NoDecoder(msg) = failure else {
                panic!("应当是缺解码插件");
            };
            assert!(msg.contains("HEVC") && msg.contains("libheif-plugin-libde265"));
        }
        let Failure::NoDecoder(msg) = classify(4, 3000, "", HeifCodec::Av1) else {
            panic!("应当是缺解码插件");
        };
        assert!(msg.contains("AV1") && msg.contains("libheif-plugin-aomdec"));

        let other = |code, sub| classify(code, sub, "文本\n", HeifCodec::Hevc);
        // 实测：没有 ftyp 盒、没有 meta 盒，都是 2.xxx
        assert_eq!(other(2, 102), Failure::Other("文件已损坏或不完整".into()));
        assert_eq!(other(2, 104), Failure::Other("文件已损坏或不完整".into()));
        assert_eq!(other(3, 0), Failure::Other("无法识别的图像格式".into()));
        assert_eq!(
            other(6, 1000),
            Failure::Other("内存不足，无法解码这张图像".into())
        );
        // 不认得的，带上 libheif 自己的说法（去掉末尾换行）与错误码
        assert_eq!(other(7, 5), Failure::Other("HEIF: 文本（错误 7.5）".into()));
        // 别的子错误码不能误当成缺插件
        assert!(matches!(other(4, 3001), Failure::Other(_)));
        assert!(matches!(other(11, 6000), Failure::Other(_)));
    }

    #[test]
    fn the_metadata_item_header_gives_the_tiff_offset() {
        // 偏移 0：TIFF 数据紧跟在 4 字节头后面
        assert_eq!(exif_data(&[0, 0, 0, 0, b'I', b'I']), Some(&b"II"[..]));
        // 偏移 6：中间夹着 "Exif\0\0"
        let mut item = vec![0, 0, 0, 6];
        item.extend_from_slice(b"Exif\0\0MM");
        assert_eq!(exif_data(&item), Some(&b"MM"[..]));
        // 偏移刚好指到末尾：没有数据；超出：不存在
        assert_eq!(exif_data(&[0, 0, 0, 2, 1, 2]), Some(&b""[..]));
        assert_eq!(exif_data(&[0, 0, 0, 3, 1, 2]), None);
        assert_eq!(exif_data(&[0, 0, 0]), None);
        assert_eq!(exif_data(&[]), None);
        // 偏移大到会让 usize 溢出的写法也不能 panic
        assert_eq!(exif_data(&[0xFF, 0xFF, 0xFF, 0xFF, 1]), None);
    }

    #[test]
    fn a_library_that_cannot_be_opened_is_explained() {
        let why = open_library(Some(OsStr::new("/nonexistent/libheif.so.1"))).unwrap_err();
        assert!(why.contains(OVERRIDE_VAR), "{why}");
        assert!(why.contains("/nonexistent/libheif.so.1"), "{why}");
        // 路径里有 NUL 字符：libc 的接口装不下，也不能 panic
        let why = open_library(Some(OsStr::from_bytes(b"a\0b"))).unwrap_err();
        assert!(why.contains("NUL"), "{why}");
    }

    #[test]
    fn a_library_without_the_functions_is_reported_as_too_old() {
        // 当前进程自己：里面不会有 libheif 的函数（没人链接它）
        // SAFETY: dlopen(NULL) 返回主程序的句柄，随时有效。
        let me = unsafe { libc::dlopen(ptr::null(), libc::RTLD_NOW) };
        assert!(!me.is_null());
        let Err(why) = super::load(me) else {
            panic!("不该加载成功");
        };
        assert_eq!(why, "libheif 版本太旧，缺少 heif_context_alloc");
    }
}
