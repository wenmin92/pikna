//! 叠在画面上的提示：左下角的信息条、居中的说明/错误面板。
//!
//! 尺寸都以“em”（正文字号的像素数）为单位换算，随 DPI 一起缩放。
//! 没有可用字体时什么也不画（调用方仍有窗口标题可用）。

use super::canvas::Canvas;
use super::text::Text;

const BAR_BG: u32 = 0xD0141414;
const BAR_FG: u32 = 0xFFF2F2F2;
const BAR_BG_ERROR: u32 = 0xE0561414;
const BAR_FG_ERROR: u32 = 0xFFFFE0DC;
const PANEL_BG: u32 = 0xF0333333;
const PANEL_FG: u32 = 0xFFD8D8D8;

/// 面板标题的强调色。
pub const ACCENT_ERROR: u32 = 0xFFFF8A80;
pub const ACCENT_INFO: u32 = 0xFF8AB4F8;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

/// 信息条的语气：平时的说明，或出了问题。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Normal,
    Error,
}

/// 左下角的一行信息条；放不下时把中间省略。
pub fn info_bar(c: &mut Canvas, text: &mut Text, em: u32, s: &str, tone: Tone) {
    if s.is_empty() || !text.available() {
        return;
    }
    let (bg, fg) = match tone {
        Tone::Normal => (BAR_BG, BAR_FG),
        Tone::Error => (BAR_BG_ERROR, BAR_FG_ERROR),
    };
    let (margin, pad_x, pad_y) = (scaled(em, 0.6), scaled(em, 0.7), scaled(em, 0.4));
    let max_w = c.w as i32 - 2 * (margin + pad_x);
    if max_w <= 0 {
        return;
    }
    let s = text.ellipsize(s, em, max_w);
    let w = text.width(&s, em) + 2 * pad_x;
    let h = text.line_height(em) + 2 * pad_y;
    let (x, y) = (margin, c.h as i32 - margin - h);
    c.fill_round_rect(x, y, w as usize, h as usize, scaled(em, 0.35) as usize, bg);
    text.draw(c, x + pad_x, y + pad_y, &s, em, fg);
}

/// 窗口正中的说明面板：一行标题（强调色）加折行的正文。
pub fn notice(c: &mut Canvas, text: &mut Text, em: u32, title: &str, body: &str, accent: u32) {
    if !text.available() {
        return;
    }
    let (margin, pad) = (scaled(em, 0.8), scaled(em, 1.0));
    let max_w = c.w as i32 - 2 * (margin + pad);
    if max_w <= 0 {
        return;
    }
    let lh = text.line_height(em);
    let gap = scaled(em, 0.5);
    let title = text.ellipsize(title, em, max_w);
    let mut lines = text.wrap(body, em, max_w);
    // 窗口矮时只留放得下的行，最后一行换成省略号
    let max_lines = ((c.h as i32 - 2 * (margin + pad) - lh - gap) / lh).max(0) as usize;
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    let mut widest = text.width(&title, em);
    for l in &lines {
        widest = widest.max(text.width(l, em));
    }
    let w = widest + 2 * pad;
    let body_h = if lines.is_empty() {
        0
    } else {
        gap + lines.len() as i32 * lh
    };
    let h = lh + body_h + 2 * pad;
    let x = (c.w as i32 - w) / 2;
    let y = (c.h as i32 - h) / 2;
    c.fill_round_rect(
        x,
        y,
        w as usize,
        h as usize,
        scaled(em, 0.5) as usize,
        PANEL_BG,
    );
    let mut ty = y + pad;
    text.draw(c, x + pad, ty, &title, em, accent);
    ty += lh + gap;
    for l in &lines {
        text.draw(c, x + pad, ty, l, em, PANEL_FG);
        ty += lh;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(buf: &[u32]) -> usize {
        buf.iter().filter(|&&p| p != 0xFF000000).count()
    }

    #[test]
    fn overlays_draw_inside_the_canvas_and_survive_tiny_windows() {
        let mut text = Text::new();
        if !text.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let (w, h) = (320usize, 200usize);
        let mut buf = vec![0xFF000000u32; w * h];
        info_bar(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            "photo.jpg  3/27  JPEG 6000×4000  26%",
            Tone::Normal,
        );
        assert!(lit(&buf) > 500, "信息条应画出内容");
        // 信息条在左下角
        assert_eq!(buf[0], 0xFF000000);
        assert_ne!(buf[(h - 14) * w + 12], 0xFF000000);

        // 出错的语气底色偏红（红分量明显高于绿、蓝），平时的底色是中性深灰
        let mut err = vec![0xFF000000u32; w * h];
        info_bar(
            &mut Canvas::new(&mut err, w, h),
            &mut text,
            14,
            "保存失败",
            Tone::Error,
        );
        let at = (h - 14) * w + 12;
        let (n, e) = (buf[at], err[at]);
        let red = |p: u32| ((p >> 16) & 0xFF) as i32 - ((p >> 8) & 0xFF) as i32;
        assert!(red(e) > 20 && red(n) < 10, "{n:08X} / {e:08X}");

        let mut buf = vec![0xFF000000u32; w * h];
        notice(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            "无法打开 photo.heic",
            "系统缺少 HEVC 解码器：请在 Microsoft Store 安装“HEVC 视频扩展”",
            ACCENT_ERROR,
        );
        assert!(lit(&buf) > 1000);
        assert_eq!(buf[0], 0xFF000000, "面板居中，四角不画");
        assert_ne!(buf[(h / 2) * w + w / 2], 0xFF000000, "面板底色盖住了中心");

        // 极小的窗口：不 panic、不越界
        for (w, h) in [(1usize, 1usize), (10, 10), (40, 20), (160, 120)] {
            let mut buf = vec![0xFF000000u32; w * h];
            info_bar(
                &mut Canvas::new(&mut buf, w, h),
                &mut text,
                14,
                "x".repeat(200).as_str(),
                Tone::Error,
            );
            notice(
                &mut Canvas::new(&mut buf, w, h),
                &mut text,
                14,
                "标题",
                &"很长的正文 ".repeat(40),
                ACCENT_INFO,
            );
        }
    }
}
