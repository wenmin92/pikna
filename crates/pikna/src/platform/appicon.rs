//! 程序图标：窗口、任务栏与切换窗口时显示的那个。
//!
//! Windows 的图标在可执行文件的资源里（`build.rs` 嵌进去的），运行时按系统此刻要的尺寸取：
//! 图标里各档尺寸都是单独画好的，不靠缩放。Linux 的 X11 靠窗口属性带图标，用内嵌的 PNG；
//! Wayland 不收窗口图标，靠桌面入口文件（见 `assoc`）认出程序。macOS 的图标属于应用包，这里不管。

use std::io::Cursor;

#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXICON, SM_CXSMICON, SYSTEM_METRICS_INDEX,
};
#[cfg(windows)]
use winit::dpi::PhysicalSize;
#[cfg(windows)]
use winit::platform::windows::IconExtWindows;
use winit::window::Icon;

/// 窗口要挂的两个图标。
#[derive(Default)]
pub struct Icons {
    /// 小的：窗口的角落（Windows），或唯一的那个（Linux）。
    pub window: Option<Icon>,
    /// 大的：任务栏与切换窗口时（只有 Windows 分两档）。
    #[cfg_attr(not(windows), allow(dead_code))]
    pub taskbar: Option<Icon>,
}

/// `build.rs` 嵌进可执行文件的图标资源的编号。
#[cfg(windows)]
const RESOURCE_ID: u16 = 1;

/// 256 像素的图标（`tools/make-icon.py` 生成）：Linux 拿它当窗口图标，也装进用户的图标目录；
/// 各系统的空窗口里，欢迎卡片上的图标也是它缩出来的（见 [`pixels`]）。
pub const PNG: &[u8] = include_bytes!("../../resources/pikna-256.png");

/// 取程序图标；取不到（资源缺失等）就没有图标，不影响使用。
#[cfg(windows)]
pub fn load() -> Icons {
    let sized = |metric: SYSTEM_METRICS_INDEX| {
        // SAFETY: 只读一个系统度量值，不涉及指针。
        let side = u32::try_from(unsafe { GetSystemMetrics(metric) }).unwrap_or(0);
        let size = (side > 0).then(|| PhysicalSize::new(side, side));
        Icon::from_resource(RESOURCE_ID, size).ok()
    };
    Icons {
        window: sized(SM_CXSMICON),
        taskbar: sized(SM_CXICON),
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn load() -> Icons {
    Icons {
        window: decode(PNG).and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok()),
        taskbar: None,
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
pub fn load() -> Icons {
    Icons::default()
}

/// 程序图标缩成 `side`×`side` 的像素（`0xAARRGGBB`，alpha 是不透明度、非预乘），给界面里画图标用；
/// 内嵌的图标解不开就没有。比 256 小的边长按面积平均缩，边缘的半透明也算数，不会发黑；
/// 比 256 大的只是放大（用不到那么大的图标）。
pub fn pixels(side: usize) -> Option<Vec<u32>> {
    if side == 0 {
        return None;
    }
    let (rgba, w, h) = decode(PNG)?;
    Some(shrink(&rgba, w as usize, h as usize, side))
}

/// 8 位 RGBA（非预乘）的 `w`×`h` 图缩成 `side`×`side`：每个目标像素取它盖住的那一块源像素按透明度加权的平均。
fn shrink(rgba: &[u8], w: usize, h: usize, side: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(side * side);
    for oy in 0..side {
        let y0 = oy * h / side;
        let y1 = ((oy + 1) * h / side).max(y0 + 1).min(h);
        for ox in 0..side {
            let x0 = ox * w / side;
            let x1 = ((ox + 1) * w / side).max(x0 + 1).min(w);
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &rgba[(y * w + x) * 4..][..4];
                    let alpha = u32::from(p[3]);
                    r += u32::from(p[0]) * alpha;
                    g += u32::from(p[1]) * alpha;
                    b += u32::from(p[2]) * alpha;
                    a += alpha;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let alpha = (a + n / 2) / n;
            let px = if a == 0 {
                0
            } else {
                let avg = |sum: u32| (sum + a / 2) / a;
                alpha << 24 | avg(r) << 16 | avg(g) << 8 | avg(b)
            };
            out.push(px);
        }
    }
    out
}

/// PNG 解成窗口库要的 8 位 RGBA（非预乘）；不是 RGBA 的 PNG 不收。
fn decode(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some((buf, info.width, info.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_icon_decodes_to_square_rgba_with_transparent_corners() {
        let (rgba, w, h) = decode(PNG).expect("内嵌的图标应当是 8 位 RGBA 的 PNG");
        assert_eq!((w, h), (256, 256));
        assert_eq!(rgba.len(), 256 * 256 * 4);
        assert_eq!(rgba[3], 0, "左上角应当透明");
        let centre = (128 * 256 + 128) * 4;
        assert_eq!(rgba[centre + 3], 255, "中心应当不透明");
        // 窗口库自己也认这份数据
        assert!(Icon::from_rgba(rgba, w, h).is_ok());
    }

    #[test]
    fn broken_or_non_rgba_images_are_not_taken() {
        assert!(decode(b"not a png").is_none());
        assert!(decode(&PNG[..PNG.len() / 2]).is_none());
        // 灰度图没有 alpha，不收
        let mut gray = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut gray, 2, 2);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[0, 85, 170, 255]).unwrap();
        }
        assert!(decode(&gray).is_none());
    }

    #[test]
    fn the_icon_shrinks_to_any_side_keeping_its_transparent_corners() {
        for side in [32usize, 50, 64, 100] {
            let px = pixels(side).expect("内嵌的图标应当能缩");
            assert_eq!(px.len(), side * side);
            assert_eq!(px[0] >> 24, 0, "左上角应当透明（边长 {side}）");
            assert_eq!(
                px[(side / 2) * side + side / 2] >> 24,
                0xFF,
                "中心应当不透明"
            );
        }
        assert!(pixels(0).is_none());
    }

    #[test]
    fn shrinking_to_the_same_size_changes_nothing() {
        let (rgba, w, h) = decode(PNG).unwrap();
        let same = shrink(&rgba, w as usize, h as usize, 256);
        let expect: Vec<u32> = rgba
            .chunks_exact(4)
            .map(|p| {
                if p[3] == 0 {
                    0
                } else {
                    u32::from(p[3]) << 24
                        | u32::from(p[0]) << 16
                        | u32::from(p[1]) << 8
                        | u32::from(p[2])
                }
            })
            .collect();
        assert_eq!(same, expect);
    }

    #[test]
    fn a_half_transparent_edge_does_not_darken_when_shrunk() {
        // 2×2：左列两个不透明的白像素，右列两个全透明（颜色是黑的）。缩成 1×1 应当是半透明的白，不是灰
        let rgba = [
            255, 255, 255, 255, 0, 0, 0, 0, //
            255, 255, 255, 255, 0, 0, 0, 0,
        ];
        assert_eq!(shrink(&rgba, 2, 2, 1), vec![0x80FF_FFFF]);
    }
}
