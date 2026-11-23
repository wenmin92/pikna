//! 程序图标：窗口、任务栏与切换窗口时显示的那个。
//!
//! Windows 的图标在可执行文件的资源里（`build.rs` 嵌进去的），运行时按系统此刻要的尺寸取：
//! 图标里各档尺寸都是单独画好的，不靠缩放。Linux 的 X11 靠窗口属性带图标，用内嵌的 PNG；
//! Wayland 不收窗口图标，靠桌面入口文件（见 `assoc`）认出程序。macOS 的图标属于应用包，这里不管。

#[cfg(any(all(unix, not(target_os = "macos")), test))]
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

/// 256 像素的图标（`tools/make-icon.py` 生成），Linux 拿它当窗口图标，也装进用户的图标目录。
#[cfg(any(all(unix, not(target_os = "macos")), test))]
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

/// PNG 解成窗口库要的 8 位 RGBA（非预乘）；不是 RGBA 的 PNG 不收。
#[cfg(any(all(unix, not(target_os = "macos")), test))]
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
}
