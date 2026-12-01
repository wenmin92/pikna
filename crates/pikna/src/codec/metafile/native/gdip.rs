//! GDI+：把 EMF 画成位图。
//!
//! 不直接用 GDI 的 `PlayEnhMetaFile`，是因为 GDI+ 画出来更好，而且画得了更多：Office 与 .NET 存的 EMF+
//! 带着半透明、渐变与抗锯齿，只认 GDI 的重放要么丢掉这些，要么（纯 EMF+ 的文件）画出一片空白；
//! 同样的文件，GDI+ 画出来和 Office、资源管理器的缩略图一样。
//!
//! gdiplus.dll 到要画的时候才加载（只从系统目录找），而且只在画图元文件的那个进程里：
//! 直接链接的话，每次启动、每张图都要付出加载它与它依赖的一串库的代价，绝大多数图用不着。
//! 所以函数是运行时按名字取的，签名写在 [`gdiplus!`] 里，与系统头文件一一对应。
//! 启动后不再关闭：进程退出时系统会收拾，反复启动关闭只会白费时间，还怕多个线程互相踩。

use std::mem;
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::Graphics::Gdi::{DeleteEnhMetaFile, SetEnhMetaFileBits, HENHMETAFILE};
use windows_sys::Win32::Graphics::GdiPlus::{
    GdiplusStartupInput, GdiplusStartupOutput, GpBitmap, GpGraphics, GpImage, GpMetafile, Status,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::codec::isolated::Rendered;
use crate::codec::{check_size, Error};

use super::super::target_size;
use crate::i18n::{tr, tr_fmt};

/// 像素格式：每像素 32 位，没有 alpha（`PixelFormat32bppRGB`）。画在不透明的白底上，不需要 alpha。
const PIXEL_FORMAT_32BPP_RGB: i32 = 0x0002_2009;
/// `SmoothingModeAntiAlias`。
const SMOOTHING_ANTI_ALIAS: i32 = 4;
/// `InterpolationModeHighQualityBicubic`：图元文件里嵌的位图缩放时用。
const INTERPOLATION_HIGH_QUALITY_BICUBIC: i32 = 7;
/// `PixelOffsetModeHalf`：抗锯齿的几何图形对准像素的中心。
const PIXEL_OFFSET_HALF: i32 = 4;
/// `TextRenderingHintAntiAlias`：灰度抗锯齿（ClearType 会在边缘留下彩色的边）。
const TEXT_ANTI_ALIAS: i32 = 4;
/// `FlushIntentionSync`：等绘制全部做完再返回。
const FLUSH_SYNC: i32 = 1;
/// 白，不透明。
const WHITE: u32 = 0xFFFF_FFFF;

/// 声明要从 gdiplus.dll 取的函数：字段名、导出名、签名。
macro_rules! gdiplus {
    ($($field:ident = $name:literal : fn($($arg:ty),*) -> $ret:ty;)*) => {
        /// gdiplus.dll 里要用的函数。
        struct Api {
            $($field: unsafe extern "system" fn($($arg),*) -> $ret,)*
        }

        impl Api {
            /// 按名字取齐全部函数；缺一个就是系统的 GDI+ 不对劲，说出缺的是谁。
            ///
            /// # Safety
            /// `module` 要是加载好的 gdiplus.dll，下面写的签名要与它导出的一致。
            unsafe fn resolve(module: HMODULE) -> Result<Self, String> {
                Ok(Self {
                    $($field: {
                        // SAFETY: 名字以 NUL 结尾；`module` 由调用者保证有效。
                        let found = unsafe { GetProcAddress(module, concat!($name, "\0").as_ptr()) };
                        let found = found.ok_or_else(|| tr_fmt!("gdiplus.dll 里没有 {name}", name = $name))?;
                        // SAFETY: 同一个函数指针换个签名，签名与系统导出的一致（调用者保证）。
                        unsafe {
                            mem::transmute::<
                                unsafe extern "system" fn() -> isize,
                                unsafe extern "system" fn($($arg),*) -> $ret,
                            >(found)
                        }
                    },)*
                })
            }
        }
    };
}

gdiplus! {
    startup = "GdiplusStartup": fn(*mut usize, *const GdiplusStartupInput, *mut GdiplusStartupOutput) -> Status;
    create_metafile = "GdipCreateMetafileFromEmf": fn(HENHMETAFILE, i32, *mut *mut GpMetafile) -> Status;
    create_bitmap = "GdipCreateBitmapFromScan0": fn(i32, i32, i32, i32, *const u8, *mut *mut GpBitmap) -> Status;
    graphics_of = "GdipGetImageGraphicsContext": fn(*mut GpImage, *mut *mut GpGraphics) -> Status;
    clear = "GdipGraphicsClear": fn(*mut GpGraphics, u32) -> Status;
    smoothing = "GdipSetSmoothingMode": fn(*mut GpGraphics, i32) -> Status;
    interpolation = "GdipSetInterpolationMode": fn(*mut GpGraphics, i32) -> Status;
    pixel_offset = "GdipSetPixelOffsetMode": fn(*mut GpGraphics, i32) -> Status;
    text_hint = "GdipSetTextRenderingHint": fn(*mut GpGraphics, i32) -> Status;
    draw_image = "GdipDrawImageRectI": fn(*mut GpGraphics, *mut GpImage, i32, i32, i32, i32) -> Status;
    flush = "GdipFlush": fn(*mut GpGraphics, i32) -> Status;
    delete_graphics = "GdipDeleteGraphics": fn(*mut GpGraphics) -> Status;
    dispose_image = "GdipDisposeImage": fn(*mut GpImage) -> Status;
}

/// 加载 gdiplus.dll 并启动 GDI+。整个进程只做一次，结果（连同失败）记下来。
fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(Clone::clone)
}

fn load() -> Result<Api, String> {
    let name: Vec<u16> = "gdiplus.dll\0".encode_utf16().collect();
    // SAFETY: 名字以 NUL 结尾；只从系统目录找，不会加载到当前目录或程序目录里冒名的同名文件。
    let module =
        unsafe { LoadLibraryExW(name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(tr("找不到系统的 GDI+（gdiplus.dll）").into());
    }
    // SAFETY: `module` 刚加载成功；签名见 `gdiplus!`。
    let api = unsafe { Api::resolve(module)? };
    let input = GdiplusStartupInput {
        GdiplusVersion: 1,
        DebugEventCallback: 0,
        SuppressBackgroundThread: 0,
        SuppressExternalCodecs: 0,
    };
    let mut token = 0usize;
    // SAFETY: 参数都有效；输出参数可以是空（后台线程没有被抑制）。
    let status = unsafe { (api.startup)(&mut token, &input, ptr::null_mut()) };
    check(status, tr("启动 GDI+"))?;
    Ok(api)
}

/// GDI+ 的状态码，用人话说。
fn check(status: Status, what: &str) -> Result<(), String> {
    let why = match status {
        0 => return Ok(()),
        1 => tr("一般性错误"),
        2 => tr("参数不对"),
        3 => tr("内存不足"),
        4 => tr("对象正忙"),
        6 => tr("不支持"),
        7 => tr("系统调用失败"),
        8 => tr("状态不对"),
        9 => tr("被中止"),
        11 => tr("数值溢出"),
        13 => tr("不认识的图像格式"),
        17 => tr("GDI+ 的版本不对"),
        18 => tr("GDI+ 没有启动"),
        other => {
            return Err(tr_fmt!(
                "{what}失败（GDI+ 状态码 {other}）",
                what = what,
                other = other
            ))
        }
    };
    Err(tr_fmt!("{what}失败：{why}", what = what, why = why))
}

/// GDI+ 的图像对象（图元文件或位图）：离开时释放。
struct Image {
    api: &'static Api,
    raw: *mut GpImage,
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: 对象由 GDI+ 创建，只在这里释放一次。
        unsafe { (self.api.dispose_image)(self.raw) };
    }
}

/// GDI+ 的画布：离开时释放。
struct Canvas {
    api: &'static Api,
    raw: *mut GpGraphics,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: 对象由 GDI+ 创建，只在这里释放一次。
        unsafe { (self.api.delete_graphics)(self.raw) };
    }
}

/// 把 EMF 画成位图。`frame` 是图的画面大小（0.01 毫米），只用它的比例定输出的尺寸。
pub(in super::super) fn draw(emf: &[u8], frame: (i64, i64)) -> Result<Rendered, String> {
    let api = api()?;
    let (out_w, out_h) = target_size(frame.0 as f64, frame.1 as f64).ok_or(tr("图的尺寸不对"))?;
    check_size(out_w, out_h).map_err(|e| match e {
        Error::Failed(why) => why,
        Error::Unrecognized => tr("尺寸不对").into(),
    })?;
    let metafile = load_metafile(api, emf)?;

    // 画在自己的缓冲区里：GDI+ 直接往这块内存里写，不必再复制一遍
    let mut pixels = vec![0u8; out_w * out_h * 4];
    {
        let width = i32::try_from(out_w).map_err(|_| tr("尺寸不对").to_string())?;
        let height = i32::try_from(out_h).map_err(|_| tr("尺寸不对").to_string())?;
        let mut raw = ptr::null_mut();
        // SAFETY: 缓冲区有 `width * height * 4` 字节，步长正好是一行的字节数；位图在缓冲区之前释放。
        let status = unsafe {
            (api.create_bitmap)(
                width,
                height,
                width * 4,
                PIXEL_FORMAT_32BPP_RGB,
                pixels.as_mut_ptr(),
                &mut raw,
            )
        };
        check(status, tr("创建画布"))?;
        let bitmap = Image {
            api,
            raw: raw.cast(),
        };
        let canvas = canvas_of(api, &bitmap)?;
        paint(api, &canvas, &metafile, width, height)?;
    }

    // GDI+ 的像素是 B、G、R、X：换成 R、G、B，X 写成不透明
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Ok(Rendered {
        width: out_w,
        height: out_h,
        rgba: pixels,
        note: None,
        pages: 1,
    })
}

/// 让 GDI+ 读进 EMF。
fn load_metafile(api: &'static Api, emf: &[u8]) -> Result<Image, String> {
    let len = u32::try_from(emf.len()).map_err(|_| tr("EMF 太大").to_string())?;
    // SAFETY: `emf` 在调用期间有效，`len` 就是它的长度。
    let handle = unsafe { SetEnhMetaFileBits(len, emf.as_ptr()) };
    if handle.is_null() {
        return Err(tr("系统不认这份 EMF（头或记录有问题）").into());
    }
    let mut raw = ptr::null_mut();
    // SAFETY: 句柄有效；第二个参数为真，是把句柄交给 GDI+ 管，对象释放时它一并释放。
    let status = unsafe { (api.create_metafile)(handle, 1, &mut raw) };
    if status != 0 || raw.is_null() {
        // 没接手：自己的句柄自己释放
        // SAFETY: 句柄是上面 `SetEnhMetaFileBits` 给的，GDI+ 没有接手，没有别人会释放它。
        unsafe { DeleteEnhMetaFile(handle) };
        check(status, tr("读取图元文件"))?;
        return Err(tr("读取图元文件失败").into());
    }
    Ok(Image {
        api,
        raw: raw.cast(),
    })
}

fn canvas_of(api: &'static Api, bitmap: &Image) -> Result<Canvas, String> {
    let mut raw = ptr::null_mut();
    // SAFETY: 位图有效；输出的画布对象由 `Canvas` 负责释放。
    let status = unsafe { (api.graphics_of)(bitmap.raw, &mut raw) };
    check(status, tr("取得画布"))?;
    Ok(Canvas { api, raw })
}

/// 铺白底，把图元文件画满整个画布。
fn paint(
    api: &Api,
    canvas: &Canvas,
    metafile: &Image,
    width: i32,
    height: i32,
) -> Result<(), String> {
    let graphics = canvas.raw;
    // SAFETY: 画布与图元文件对象都有效，参数是 GDI+ 文档里的取值。
    unsafe {
        check((api.clear)(graphics, WHITE), tr("铺白底"))?;
        // 画质设置不成也不影响出图，不检查
        (api.smoothing)(graphics, SMOOTHING_ANTI_ALIAS);
        (api.interpolation)(graphics, INTERPOLATION_HIGH_QUALITY_BICUBIC);
        (api.pixel_offset)(graphics, PIXEL_OFFSET_HALF);
        (api.text_hint)(graphics, TEXT_ANTI_ALIAS);
        check(
            (api.draw_image)(graphics, metafile.raw, 0, 0, width, height),
            tr("绘制"),
        )?;
        check((api.flush)(graphics, FLUSH_SYNC), tr("完成绘制"))
    }
}
