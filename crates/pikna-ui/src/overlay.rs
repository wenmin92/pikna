//! 叠在画面上的提示：左下角的信息条、居中的说明/错误面板。
//!
//! 尺寸都以“em”（正文字号的像素数）为单位换算，随 DPI 一起缩放。
//! 没有可用字体时什么也不画（调用方仍有窗口标题可用）。

use super::canvas::Canvas;
use super::text::Text;

/// 信息条离窗口边缘的空隙、左右与上下的内边距（单位 em）。
const BAR_MARGIN: f32 = 0.6;
const BAR_PAD_X: f32 = 0.7;
const BAR_PAD_Y: f32 = 0.4;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

/// 单行信息条从窗口底边往上占的高度（含它离底边的空隙）：别的叠加层要避开这一块。
pub fn bar_clearance(em: u32, line_h: i32) -> i32 {
    scaled(em, BAR_MARGIN) + line_h + 2 * scaled(em, BAR_PAD_Y)
}

/// 信息条里一行字最多有多少像素：窗口宽 `window_w` 去掉两边的空隙与内边距。
pub fn bar_text_room(window_w: i32, em: u32) -> i32 {
    window_w - 2 * (scaled(em, BAR_MARGIN) + scaled(em, BAR_PAD_X))
}

/// 信息条的语气：平时的说明，或出了问题。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Normal,
    Error,
}

/// 出问题的提示最多折成几行。
const MAX_ERROR_LINES: usize = 6;

/// 左下角的信息条。平时是一行，放不下时把中间省略（文件名的扩展名与缩放比例留在两头）；
/// 出问题的提示是要读的，放不下就折行（窗口矮就少留几行，最后一行以省略号收尾）。
pub fn info_bar(c: &mut Canvas, text: &mut Text, em: u32, s: &str, tone: Tone) {
    if s.is_empty() || !text.available() {
        return;
    }
    let theme = c.theme;
    let (bg, fg) = match tone {
        Tone::Normal => (theme.overlay.bar_bg, theme.overlay.bar_fg),
        Tone::Error => (theme.overlay.bar_bg_error, theme.overlay.bar_fg_error),
    };
    let (margin, pad_x, pad_y) = (
        scaled(em, BAR_MARGIN),
        scaled(em, BAR_PAD_X),
        scaled(em, BAR_PAD_Y),
    );
    let max_w = bar_text_room(c.w as i32, em);
    if max_w <= 0 {
        return;
    }
    let lh = text.line_height(em);
    let lines = match tone {
        Tone::Normal => vec![text.ellipsize(s, em, max_w)],
        Tone::Error => {
            let cap =
                (((c.h as i32 - 2 * (margin + pad_y)) / lh).max(1) as usize).min(MAX_ERROR_LINES);
            let mut lines = text.wrap(s, em, max_w);
            if lines.len() > cap {
                lines.truncate(cap);
                if let Some(last) = lines.last_mut() {
                    last.push('…');
                }
            }
            lines
        }
    };
    if lines.is_empty() {
        return;
    }
    let widest = lines.iter().map(|l| text.width(l, em)).max().unwrap_or(0);
    let w = widest + 2 * pad_x;
    let h = lines.len() as i32 * lh + 2 * pad_y;
    let (x, y) = (margin, c.h as i32 - margin - h);
    c.fill_round_rect(x, y, w as usize, h as usize, scaled(em, 0.35) as usize, bg);
    for (i, line) in lines.iter().enumerate() {
        text.draw(c, x + pad_x, y + pad_y + i as i32 * lh, line, em, fg);
    }
}

/// 画面一角的小标签（“原图”“编辑后”这类）占的宽与高。
pub fn chip_size(text: &mut Text, em: u32, s: &str) -> (i32, i32) {
    (
        text.width(s, em) + 2 * scaled(em, BAR_PAD_X),
        text.line_height(em) + 2 * scaled(em, BAR_PAD_Y),
    )
}

/// Paint a Snipaste-style high-contrast compact HUD badge (e.g. `大小: 120%` or
/// two-line `大小: 100%` / `不透明度: 100%`) at `at` inside `c`, clamped to stay visible.
pub fn hud_badge(c: &mut Canvas, text: &mut Text, em: u32, at: (i32, i32), lines: &[&str]) {
    if lines.is_empty() || !text.available() || lines.iter().all(|l| l.is_empty()) {
        return;
    }
    let tip_em = tooltip_em(em);
    let lh = text.line_height(tip_em);
    let pad_x = scaled(em, 0.45).max(6);
    let pad_y = scaled(em, 0.22).max(3);
    let line_gap = 2;
    let widest = lines
        .iter()
        .map(|l| text.width(l, tip_em))
        .max()
        .unwrap_or(0);
    let w = widest + 2 * pad_x;
    let h = lines.len() as i32 * lh + (lines.len().saturating_sub(1) as i32) * line_gap + 2 * pad_y;
    if w <= 0 || h <= 0 {
        return;
    }
    let max_x = (c.w as i32 - w - 2).max(2);
    let max_y = (c.h as i32 - h - 2).max(2);
    let x = at.0.clamp(2, max_x);
    let y = at.1.clamp(2, max_y);
    let bg = 0xFFF9_F9F9; // theme: semantic
    let edge = 0xFF9A_A0A6; // theme: semantic
    let fg = 0xFF1E_1E1E; // theme: semantic
    c.fill_round_rect(x, y, w as usize, h as usize, 2, bg);
    c.stroke_round_rect(x, y, w as usize, h as usize, 2, 1, edge);
    for (i, line) in lines.iter().enumerate() {
        text.draw(
            c,
            x + pad_x,
            y + pad_y + i as i32 * (lh + line_gap),
            line,
            tip_em,
            fg,
        );
    }
}

/// 在 `(x, y)`（标签的左上角）画一枚小标签：圆角深底、浅色字，和信息条一个样子。
/// 没有可用字体时什么也不画。
pub fn chip(c: &mut Canvas, text: &mut Text, em: u32, x: i32, y: i32, s: &str) {
    if s.is_empty() || !text.available() {
        return;
    }
    let theme = c.theme;
    let (w, h) = chip_size(text, em, s);
    c.fill_round_rect(
        x,
        y,
        w as usize,
        h as usize,
        scaled(em, 0.35) as usize,
        theme.overlay.bar_bg,
    );
    text.draw(
        c,
        x + scaled(em, BAR_PAD_X),
        y + scaled(em, BAR_PAD_Y),
        s,
        em,
        theme.overlay.bar_fg,
    );
}

/// 取色时跟在指针旁的色卡：`side` 见方，镶一圈白一圈黑的边（深浅的底上都看得清）。
/// `color` 是（不带不透明度的 `0xFFRRGGBB`，不透明度）：半透明的颜色，左半边是颜色本身，
/// 右半边是它盖在 `behind`（窗口底色）上的样子。
pub fn swatch(c: &mut Canvas, at: (i32, i32), side: usize, color: (u32, u8), behind: u32) {
    // 两圈边加上里面至少要剩一点颜色
    if side < 6 {
        return;
    }
    let (x, y) = at;
    let (solid, alpha) = color;
    c.fill_rect(x, y, side, side, 0xFFFF_FFFF); // theme: semantic
    c.fill_rect(x + 1, y + 1, side - 2, side - 2, 0xFF00_0000); // theme: semantic
    let (ix, iy, inner) = (x + 2, y + 2, side - 4);
    if alpha == 255 {
        c.fill_rect(ix, iy, inner, inner, solid);
        return;
    }
    let left = inner / 2;
    c.fill_rect(ix, iy, left, inner, solid);
    let right = (ix + left as i32, inner - left);
    c.fill_rect(
        right.0,
        iy,
        right.1,
        inner,
        0xFF00_0000 | behind & 0x00FF_FFFF,
    );
    c.fill_rect(
        right.0,
        iy,
        right.1,
        inner,
        u32::from(alpha) << 24 | solid & 0x00FF_FFFF,
    );
}

/// Split a trailing `" (shortcut)"` suffix so tooltips can render the shortcut
/// hint in a muted/accent tone while keeping the primary label crisp.
fn split_tooltip_shortcut(label: &str) -> (&str, Option<&str>) {
    if let Some(rest) = label.strip_suffix(')') {
        if let Some(idx) = rest.rfind(" (") {
            let main = &label[..idx];
            let key = &label[idx..];
            if !main.is_empty() && key.len() > 3 {
                return (main, Some(key));
            }
        }
    }
    (label, None)
}

/// Font size used for hover tooltips (slightly smaller than body text).
pub fn tooltip_em(em: u32) -> u32 {
    scaled(em, 0.90).max(11) as u32
}

/// Outer dimensions `(w, h)` of a hover tooltip pill for `label`.
pub fn tooltip_size(text: &mut Text, em: u32, label: &str) -> (i32, i32) {
    if label.is_empty() || !text.available() {
        return (0, 0);
    }
    let tip_em = tooltip_em(em);
    let pad_x = scaled(em, 0.55).max(6);
    let pad_y = scaled(em, 0.30).max(4);
    let w = text.width(label, tip_em) + 2 * pad_x;
    let h = text.line_height(tip_em) + 2 * pad_y;
    (w, h)
}

/// Paint a hover tooltip card at explicit top-left `(x, y)` inside `c`.
/// When `rounded` is false (e.g. an opaque rectangular OS popup window), draws
/// crisp square corners with a 1px edge so no corner pixels bleed outside.
pub fn tooltip_at(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    x: i32,
    y: i32,
    label: &str,
    rounded: bool,
) {
    if label.is_empty() || !text.available() {
        return;
    }
    let theme = c.theme;
    let tip_em = tooltip_em(em);
    let pad_x = scaled(em, 0.55).max(6);
    let pad_y = scaled(em, 0.30).max(4);
    let (w, h) = tooltip_size(text, em, label);
    if rounded {
        let radius = scaled(em, 0.3).max(3) as usize;
        c.fill_round_rect(x, y, w as usize, h as usize, radius, theme.menu.panel_bg);
        c.stroke_round_rect(x, y, w as usize, h as usize, radius, 1, theme.panel_edge);
    } else {
        c.fill_rect(x, y, w as usize, h as usize, theme.menu.panel_bg);
        c.fill_rect(x, y, w as usize, 1, theme.panel_edge);
        c.fill_rect(x, y + h - 1, w as usize, 1, theme.panel_edge);
        c.fill_rect(x, y, 1, h as usize, theme.panel_edge);
        c.fill_rect(x + w - 1, y, 1, h as usize, theme.panel_edge);
    }
    let ty = y + pad_y;
    match split_tooltip_shortcut(label) {
        (main, Some(key)) => {
            text.draw(c, x + pad_x, ty, main, tip_em, theme.text);
            let mw = text.width(main, tip_em);
            text.draw(c, x + pad_x + mw, ty, key, tip_em, theme.muted);
        }
        (whole, None) => {
            text.draw(c, x + pad_x, ty, whole, tip_em, theme.text);
        }
    }
}

/// Paint a hover tooltip anchored near `anchor = (ax, ay, aw, ah)`:
/// prefers placing below the anchor and flips above if that would clip past
/// the bottom edge, while clamping horizontally inside the canvas.
pub fn tooltip(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    anchor: (i32, i32, i32, i32),
    label: &str,
) {
    if label.is_empty() || !text.available() {
        return;
    }
    let (tw, th) = tooltip_size(text, em, label);
    if tw <= 0 || th <= 0 {
        return;
    }
    let gap = scaled(em, 0.35).max(4);
    let margin = 4;
    let (ax, ay, aw, ah) = anchor;
    let max_x = (c.w as i32 - tw - margin).max(margin);
    let x = (ax + (aw - tw) / 2).clamp(margin, max_x);
    let below = ay + ah + gap;
    let y = if below + th <= c.h as i32 - margin {
        below
    } else {
        (ay - th - gap).max(margin)
    };
    tooltip_at(c, text, em, x, y, label, true);
}

/// 窗口正中的说明面板：一行标题（强调色）加折行的正文。
pub fn notice(c: &mut Canvas, text: &mut Text, em: u32, title: &str, body: &str, accent: u32) {
    if !text.available() {
        return;
    }
    let theme = c.theme;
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
        theme.overlay.panel_bg,
    );
    let mut ty = y + pad;
    text.draw(c, x + pad, ty, &title, em, accent);
    ty += lh + gap;
    for l in &lines {
        text.draw(c, x + pad, ty, l, em, theme.overlay.panel_fg);
        ty += lh;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DARK;

    fn lit(buf: &[u32]) -> usize {
        buf.iter().filter(|&&p| p != 0xFF000000).count()
    }

    /// 画面上第一行有内容的像素在第几行（没有内容就是行数）。
    fn top_row(buf: &[u32], w: usize) -> usize {
        buf.iter()
            .position(|&p| p != 0xFF000000)
            .map_or(buf.len() / w, |i| i / w)
    }

    #[test]
    fn a_long_problem_is_wrapped_so_it_can_be_read_but_the_usual_bar_stays_one_line() {
        let mut text = Text::new();
        if !text.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let (w, h) = (200usize, 240usize);
        let message = "配置文件有问题：第 3 行：不认识的命令“nope”（在命令行运行 pikna keys 可以看到全部命令）";
        let mut bar = |tone: Tone, s: &str| {
            let mut buf = vec![0xFF000000u32; w * h];
            info_bar(&mut Canvas::new(&mut buf, w, h), &mut text, 14, s, tone);
            top_row(&buf, w)
        };
        let one_line = bar(Tone::Normal, "一句话");
        let usual = bar(Tone::Normal, message);
        let error = bar(Tone::Error, message);
        assert_eq!(usual, one_line, "平时的信息条再长也只占一行（省略中间）");
        assert!(
            error + 20 < usual,
            "出问题的提示折成了几行：{error} vs {usual}"
        );
        // 折出来的行数有上限：再长的话也不会铺满整个窗口
        let endless = bar(Tone::Error, &message.repeat(30));
        let lh = text.line_height(14);
        let capped =
            h as i32 - scaled(14, 0.6) - (MAX_ERROR_LINES as i32 * lh + 2 * scaled(14, 0.4));
        assert_eq!(endless as i32, capped);
    }

    #[test]
    fn a_problem_bar_in_a_short_window_keeps_at_least_one_line() {
        let mut text = Text::new();
        if !text.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let (w, h) = (200usize, 50usize);
        let mut buf = vec![0xFF000000u32; w * h];
        let message = "很长的原因 ".repeat(20);
        info_bar(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            &message,
            Tone::Error,
        );
        assert!(lit(&buf) > 100, "矮窗口里也要画出一行");
        assert!(top_row(&buf, w) < h, "{}", top_row(&buf, w));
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
            DARK.accent_error,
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
                DARK.accent,
            );
        }
    }

    #[test]
    fn a_chip_is_a_small_box_at_the_given_corner_and_nothing_outside_it() {
        let mut text = Text::new();
        if !text.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let (w, h) = (200usize, 100usize);
        let (cw, ch) = chip_size(&mut text, 14, "原图");
        assert!(cw > text.width("原图", 14), "两边有内边距");
        assert!(ch > text.line_height(14), "上下有内边距");
        let mut buf = vec![0xFF000000u32; w * h];
        chip(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            30,
            20,
            "原图",
        );
        let inside = |x: usize, y: usize| {
            (30..30 + cw as usize).contains(&x) && (20..20 + ch as usize).contains(&y)
        };
        let mut drawn = 0;
        for y in 0..h {
            for x in 0..w {
                if buf[y * w + x] != 0xFF000000 {
                    drawn += 1;
                    assert!(inside(x, y), "标签之外的像素被画了：({x},{y})");
                }
            }
        }
        assert!(drawn > (cw * ch) as usize / 2, "底色铺满了标签");
        // 角落的像素有圆角：不是整块矩形
        assert_eq!(buf[20 * w + 30], 0xFF000000);
        // 放在窗口之外、空字符串：什么也不画也不出错
        let mut buf = vec![0xFF000000u32; w * h];
        chip(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            -500,
            -500,
            "原图",
        );
        chip(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            5000,
            5000,
            "原图",
        );
        chip(&mut Canvas::new(&mut buf, w, h), &mut text, 14, 10, 10, "");
        assert_eq!(lit(&buf), 0);
    }

    const SWATCH_BG: u32 = 0xFF20_4060;

    fn swatch_buf(w: usize, h: usize) -> Vec<u32> {
        vec![0xFF00_0000; w * h]
    }

    #[test]
    fn an_opaque_swatch_is_the_colour_in_a_white_and_black_frame() {
        let (w, h) = (40usize, 40usize);
        let mut buf = swatch_buf(w, h);
        swatch(
            &mut Canvas::new(&mut buf, w, h),
            (10, 12),
            20,
            (0xFF3A_7BD5, 255),
            SWATCH_BG,
        );
        let at = |x: usize, y: usize| buf[y * w + x];
        // 最外一圈白、再一圈黑、里面整块是颜色
        assert_eq!(at(10, 12), 0xFFFF_FFFF);
        assert_eq!(at(29, 31), 0xFFFF_FFFF);
        assert_eq!(at(11, 13), 0xFF00_0000);
        assert_eq!(at(12, 14), 0xFF3A_7BD5);
        assert_eq!(at(27, 29), 0xFF3A_7BD5);
        assert_eq!(at(28, 30), 0xFF00_0000);
        // 色卡之外一个像素也没动
        for y in 0..h {
            for x in 0..w {
                if !((10..30).contains(&x) && (12..32).contains(&y)) {
                    assert_eq!(at(x, y), 0xFF00_0000, "({x},{y})");
                }
            }
        }
    }

    #[test]
    fn a_translucent_swatch_shows_the_colour_and_what_it_looks_like_over_the_background() {
        let (w, h) = (40usize, 40usize);
        let mut buf = swatch_buf(w, h);
        // 半透明的纯红盖在窗口底色上
        swatch(
            &mut Canvas::new(&mut buf, w, h),
            (0, 0),
            20,
            (0xFFFF_0000, 128),
            SWATCH_BG,
        );
        let at = |x: usize, y: usize| buf[y * w + x];
        // 内部从 (2,2) 到 (17,17)，宽 16：左半（2..10）是颜色本身，右半（10..18）是盖在底色上的
        assert_eq!(at(2, 2), 0xFFFF_0000);
        assert_eq!(at(9, 17), 0xFFFF_0000);
        let over = at(10, 2);
        assert_eq!(over, at(17, 17), "右半边是同一种颜色");
        assert_ne!(over, 0xFFFF_0000);
        assert_ne!(over, SWATCH_BG);
        // 红通道在底色（0x20）与纯红（0xFF）之间，绿蓝两个通道比底色（0x40、0x60）暗
        let (r, g, b) = ((over >> 16) & 0xFF, (over >> 8) & 0xFF, over & 0xFF);
        assert!(r > 0x20 && r < 0xFF, "{r:#x}");
        assert!(g < 0x40 && b < 0x60, "{g:#x} {b:#x}");
        assert_eq!(over >> 24, 0xFF, "画出来的永远不透明");
    }

    #[test]
    fn a_swatch_too_small_for_its_frame_or_off_the_canvas_draws_nothing_wrong() {
        let (w, h) = (40usize, 40usize);
        let mut buf = swatch_buf(w, h);
        // 连两圈边都放不下
        swatch(
            &mut Canvas::new(&mut buf, w, h),
            (5, 5),
            5,
            (0xFFFF_FFFF, 255),
            SWATCH_BG,
        );
        assert_eq!(lit(&buf), 0);
        // 压着窗口边缘、整个在窗口外：不越界、不出错
        for at in [(-10, -10), (35, 35), (-500, 20), (20, 5000)] {
            swatch(
                &mut Canvas::new(&mut buf, w, h),
                at,
                20,
                (0xFF3A_7BD5, 255),
                SWATCH_BG,
            );
            swatch(
                &mut Canvas::new(&mut buf, w, h),
                at,
                20,
                (0xFF3A_7BD5, 10),
                SWATCH_BG,
            );
        }
    }

    #[test]
    fn tooltip_splits_shortcut_suffix_and_clamps_inside_canvas() {
        assert_eq!(split_tooltip_shortcut("标注 (F4)"), ("标注", Some(" (F4)")));
        assert_eq!(split_tooltip_shortcut("纯标签"), ("纯标签", None));
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let (tw, th) = tooltip_size(&mut text, 14, "退出 (Esc)");
        assert!(tw > 20 && th > 14);
        // Right-edge anchor clamps horizontally and bottom-edge anchor flips above without panicking.
        for anchor in [(0, 0, 36, 36), (185, 0, 36, 36), (10, 185, 36, 15)] {
            let mut buf = vec![0xFF00_0000u32; 220 * 200];
            let mut c = Canvas::with_theme(&mut buf, 220, 200, &DARK);
            tooltip(&mut c, &mut text, 14, anchor, "退出 (Esc)");
            assert!(lit(&buf) > 100);
        }
    }

    #[test]
    fn hud_badge_renders_single_and_two_line_cards_clamped_in_canvas() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let mut single = vec![0xFF20_2020u32; 220 * 120];
        let mut c = Canvas::with_theme(&mut single, 220, 120, &DARK);
        hud_badge(&mut c, &mut text, 14, (6, 6), &["大小: 120%"]);
        assert!(single.contains(&0xFFF9_F9F9));
        assert!(single.contains(&0xFF9A_A0A6));

        let mut two = vec![0xFF20_2020u32; 220 * 120];
        let mut c2 = Canvas::with_theme(&mut two, 220, 120, &DARK);
        hud_badge(
            &mut c2,
            &mut text,
            14,
            (500, 500),
            &["大小: 100%", "不透明度: 100%"],
        );
        assert!(two.contains(&0xFFF9_F9F9));

        // Tiny canvas and empty input do not panic.
        let mut tiny = vec![0u32; 8 * 8];
        let mut ct = Canvas::with_theme(&mut tiny, 8, 8, &DARK);
        hud_badge(&mut ct, &mut text, 14, (4, 4), &["大小: 120%"]);
        hud_badge(&mut ct, &mut text, 14, (4, 4), &[]);
    }
}
