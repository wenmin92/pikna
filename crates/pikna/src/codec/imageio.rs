//! HEIF / AVIF 的系统解码（macOS）：交给系统自带的 ImageIO。
//!
//! 能解开什么取决于系统版本：HEVC 与 AV1 的解码器在系统里，不放进我们的成品。
//! ImageIO 不替调用方转正图像，只把方向记在属性里（HEIF 容器里的旋转与镜像也折算进去），
//! 所以和内置的 JPEG 解码器一样，这里按它报的方向转正。
//!
//! 画进一块 sRGB 的位图：颜色由系统换算成 sRGB，位图里的像素与常规图像一致，不带 ICC。
//! ImageIO 不提供原始的 EXIF 字节，所以不带元数据（和 Windows 的系统解码器一样）。
//!
//! 这份代码只在 CI 的 Mac 上跑过测试（解码确实跑了），没有人在窗口里用它打开过 HEIF / AVIF 文件。

use std::ffi::c_void;
use std::ptr;

use pikna_raster::Bitmap;

use super::{check_size, Decoded, Error, HeifCodec};
use crate::i18n::tr;

/// Core Foundation 与 Core Graphics 的对象，一律当不透明指针用。
type CfRef = *const c_void;
/// `CFIndex`：有符号的指针宽度整数。
type CfIndex = isize;

/// `kCFNumberSInt32Type`。
const CF_NUMBER_SINT32: CfIndex = 3;
/// `kCGImageAlphaPremultipliedLast`：内存里依次是 R、G、B、A，颜色已乘 alpha。
const ALPHA_PREMULTIPLIED_LAST: u32 = 1;

#[repr(C)]
struct CgPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
struct CgSize {
    width: f64,
    height: f64,
}

#[repr(C)]
struct CgRect {
    origin: CgPoint,
    size: CgSize,
}

#[allow(non_upper_case_globals)]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorNull: CfRef;
    fn CFDataCreateWithBytesNoCopy(
        allocator: CfRef,
        bytes: *const u8,
        length: CfIndex,
        bytes_deallocator: CfRef,
    ) -> CfRef;
    fn CFDictionaryGetValue(dict: CfRef, key: CfRef) -> CfRef;
    fn CFNumberGetValue(number: CfRef, kind: CfIndex, value: *mut c_void) -> u8;
    fn CFRelease(object: CfRef);
}

#[allow(non_upper_case_globals)]
#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImagePropertyOrientation: CfRef;
    fn CGImageSourceCreateWithData(data: CfRef, options: CfRef) -> CfRef;
    fn CGImageSourceCreateImageAtIndex(source: CfRef, index: usize, options: CfRef) -> CfRef;
    fn CGImageSourceCopyPropertiesAtIndex(source: CfRef, index: usize, options: CfRef) -> CfRef;
}

#[allow(non_upper_case_globals)]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: CfRef;
    fn CGColorSpaceCreateWithName(name: CfRef) -> CfRef;
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CfRef,
        bitmap_info: u32,
    ) -> CfRef;
    fn CGContextDrawImage(context: CfRef, rect: CgRect, image: CfRef);
    fn CGImageGetWidth(image: CfRef) -> usize;
    fn CGImageGetHeight(image: CfRef) -> usize;
}

/// 离开作用域时释放一个 Core Foundation 对象（Core Graphics 的对象同样用 `CFRelease` 释放）。
struct Owned(CfRef);

impl Owned {
    /// 空指针（调用失败）返回 `None`。
    ///
    /// 不能写成 `(!object.is_null()).then_some(Self(object))`：`then_some` 的参数先算好，
    /// 条件不成立时那个 `Self` 会被当场丢弃，丢弃就是对空指针调用 `CFRelease`，
    /// Core Foundation 会直接 trap，整个进程随之退出（在 macOS CI 上抓到过）。
    fn new(object: CfRef) -> Option<Self> {
        if object.is_null() {
            None
        } else {
            Some(Self(object))
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: 指针非空，且是我们持有一份引用的 Core Foundation 对象；每个对象只在这里释放一次。
        unsafe { CFRelease(self.0) }
    }
}

fn cannot_decode(codec: HeifCodec) -> String {
    match codec {
        HeifCodec::Av1 => tr(
            "系统的 ImageIO 解不开这张 AVIF 图像（较老的 macOS 不支持 AVIF，也可能是文件已损坏）",
        ),
        HeifCodec::Hevc | HeifCodec::Other => {
            tr("系统的 ImageIO 解不开这张 HEIC / HEIF 图像（文件可能已损坏）")
        }
    }
    .into()
}

/// 尺寸不合理（零、过大）时的失败信息。
fn refuse(e: Error) -> String {
    match e {
        Error::Unrecognized => tr("无法识别的图像格式").into(),
        Error::Failed(msg) => msg,
    }
}

/// 解码一段 HEIF / AVIF 数据（主图像）。
pub fn decode(data: &[u8], codec: HeifCodec) -> Result<Decoded, String> {
    let cannot = || cannot_decode(codec);
    let length = CfIndex::try_from(data.len()).map_err(|_| tr("文件过大").to_string())?;
    // SAFETY（本函数里的 unsafe 块）：对象都由 `Owned` 持有、离开作用域时释放；`data` 在
    // 整个解码期间有效（CFData 只借用不复制，释放器是 `kCFAllocatorNull`，不会去释放它；
    // 它先于 `data` 释放）。
    let (bmp, orientation) = unsafe {
        let cf_data = Owned::new(CFDataCreateWithBytesNoCopy(
            ptr::null(),
            data.as_ptr(),
            length,
            kCFAllocatorNull,
        ))
        .ok_or_else(cannot)?;
        let source =
            Owned::new(CGImageSourceCreateWithData(cf_data.0, ptr::null())).ok_or_else(cannot)?;
        let image = Owned::new(CGImageSourceCreateImageAtIndex(source.0, 0, ptr::null()))
            .ok_or_else(cannot)?;
        let (w, h) = (CGImageGetWidth(image.0), CGImageGetHeight(image.0));
        check_size(w, h).map_err(refuse)?;

        let space = Owned::new(CGColorSpaceCreateWithName(kCGColorSpaceSRGB))
            .ok_or(tr("系统的 sRGB 色彩空间不可用"))?;
        let mut rgba = vec![0u8; w * h * 4];
        {
            let context = Owned::new(CGBitmapContextCreate(
                rgba.as_mut_ptr().cast(),
                w,
                h,
                8,
                w * 4,
                space.0,
                ALPHA_PREMULTIPLIED_LAST,
            ))
            .ok_or(tr("内存不足，无法解码这张图像"))?;
            let rect = CgRect {
                origin: CgPoint { x: 0.0, y: 0.0 },
                size: CgSize {
                    width: w as f64,
                    height: h as f64,
                },
            };
            CGContextDrawImage(context.0, rect, image.0);
        }
        (
            Bitmap::from_premul_rgba8(w, h, &rgba),
            read_orientation(source.0),
        )
    };
    Ok(Decoded::still(
        match codec {
            HeifCodec::Av1 => "AVIF",
            HeifCodec::Hevc | HeifCodec::Other => "HEIF",
        },
        bmp.oriented(orientation),
    ))
}

/// 图像的方向（1..=8）；属性里没有或不合法时按 1（不变换）。
///
/// # Safety
/// `source` 必须是有效的 `CGImageSourceRef`。
unsafe fn read_orientation(source: CfRef) -> u8 {
    // SAFETY: 见函数的前置条件；属性字典与其中的数字由字典持有，在字典释放之前有效。
    unsafe {
        let Some(properties) =
            Owned::new(CGImageSourceCopyPropertiesAtIndex(source, 0, ptr::null()))
        else {
            return 1;
        };
        let number = CFDictionaryGetValue(properties.0, kCGImagePropertyOrientation);
        let mut value: i32 = 0;
        if number.is_null()
            || CFNumberGetValue(number, CF_NUMBER_SINT32, ptr::from_mut(&mut value).cast()) == 0
        {
            return 1;
        }
        u8::try_from(value)
            .ok()
            .filter(|v| (1..=8).contains(v))
            .unwrap_or(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::fixture_tests::{
        assert_quads, near, still, BLUE, GREEN, OPAQUE, RED, WHITE, WITH_ALPHA,
    };
    use crate::codec::{heif_codec, load_bytes};

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../tests/fixtures/", $name)) as &[u8]
        };
    }

    /// 设了它，系统解不开就算失败（CI 上应当全部能解）；没设就跳过那一项测试（较老的系统没有 AVIF）。
    const REQUIRE_VAR: &str = "PIKNA_REQUIRE_HEIF";

    /// 有损压缩的色差上限。
    const TOLERANCE: u32 = 8;

    fn decode_or_skip(data: &[u8]) -> Option<Decoded> {
        let codec = heif_codec(data).expect("样本应当是 HEIF 家族的文件");
        match decode(data, codec) {
            Ok(d) => Some(d),
            Err(why) if std::env::var_os(REQUIRE_VAR).is_none() => {
                eprintln!("跳过：{why}");
                None
            }
            Err(why) => panic!("解码失败: {why}"),
        }
    }

    #[test]
    fn avif_four_quadrants() {
        let Some(d) = decode_or_skip(fixture!("quad.avif")) else {
            return;
        };
        assert_eq!(d.format, "AVIF");
        assert_quads(&still(d), OPAQUE, TOLERANCE);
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
    fn the_container_rotation_ends_up_applied_exactly_once() {
        // 样本是 16x8 的四象限图，容器里记了 `irot`，显示出来是 8x16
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
    fn the_entry_point_routes_to_imageio() {
        if decode_or_skip(fixture!("quad.heic")).is_none() {
            return;
        }
        let d = load_bytes(fixture!("quad.heic"), "photos/quad.heic").unwrap();
        assert_eq!(d.format, "HEIF");
        // 扩展名不对也认得出
        let d = load_bytes(fixture!("quad.heic"), "photos/quad.jpg").unwrap();
        assert_eq!(d.format, "HEIF");
    }

    /// ImageIO 调用失败会返回空指针，那时既不能包成 `Owned`，更不能去释放：
    /// 对空指针调用 `CFRelease` 会直接 trap（`then_some` 曾经就是这样把进程带走的）。
    #[test]
    fn a_null_object_is_not_wrapped_or_released() {
        assert!(Owned::new(ptr::null()).is_none());
    }

    #[test]
    fn broken_files_fail_instead_of_crashing() {
        let avif = fixture!("quad.avif");
        for cut in [avif.len() / 2, 200, 40] {
            let result = decode(&avif[..cut], HeifCodec::Av1);
            assert!(result.is_err(), "截到 {cut} 字节");
        }
        assert!(decode(&[0; 64], HeifCodec::Other).is_err());
        assert!(decode(&[], HeifCodec::Other).is_err());
    }
}
