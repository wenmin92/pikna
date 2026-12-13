//! 编辑视图底部的状态栏：左边是信息（刚发生的事、这张图的信息），右边是编辑的状态
//! （改没改、能撤销几步、在对比什么）。通栏、不透明，像工具栏一样是窗口的一部分，不盖在图上。

use super::canvas::Canvas;
use super::overlay::Tone;
use super::text::Text;

/// 状态栏的高度：一行字加上下的留白。
pub fn height(em: u32) -> i32 {
    (em as f32 * 1.9).round() as i32
}

/// 左右的留白，也是两段文字之间最少隔开的距离。
fn pad(em: u32) -> i32 {
    (em as f32 * 0.8).round() as i32
}

/// 状态栏上要显示的两段文字。
pub struct Line<'a> {
    /// 左边：信息（可能很长，放不下就从中间省略）。
    pub left: &'a str,
    /// 左边这段的语气：出错的提示用强调色。
    pub tone: Tone,
    /// 右边：编辑状态（一小段，靠右）。
    pub right: &'a str,
}

/// 两段文字各自能占多宽（像素）：右边的编辑状态按需要给，但最多占去一半；剩下的全归左边。
/// `width` 是状态栏的宽，`pad` 是左右的留白（也是两段之间的空隙），`right_w` 是右边那段完整的宽度。
fn room(width: i32, pad: i32, right_w: i32) -> (i32, i32) {
    let inner = (width - 3 * pad).max(0);
    let right = right_w.min(inner / 2).max(0);
    (inner - right, right)
}

/// 在窗口 `y` 行起、`width` 宽的地方画状态栏（高度见 [`height`]）。没有可用的字体时只画底。
pub fn draw(c: &mut Canvas, text: &mut Text, em: u32, (y, width): (i32, i32), line: &Line) {
    let theme = c.theme;
    let h = height(em);
    c.fill_rect(
        0,
        y,
        width.max(0) as usize,
        h.max(0) as usize,
        theme.chrome_bg,
    );
    c.fill_rect(0, y, width.max(0) as usize, 1, theme.chrome_rule);
    if !text.available() {
        return;
    }
    let pad = pad(em);
    let ty = y + (h - text.line_height(em)) / 2;
    let right_w = text.width(line.right, em);
    let (left_room, right_room) = room(width, pad, right_w);
    if left_room > 0 && !line.left.is_empty() {
        let shown = text.ellipsize(line.left, em, left_room);
        let color = match line.tone {
            Tone::Normal => theme.status.fg,
            Tone::Error => theme.accent_error,
        };
        text.draw(c, pad, ty, &shown, em, color);
    }
    if right_room > 0 && !line.right.is_empty() {
        let shown = text.ellipsize(line.right, em, right_room);
        let x = width - pad - text.width(&shown, em);
        text.draw(c, x, ty, &shown, em, theme.status.fg_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{Theme, DARK};

    const ALT: Theme = Theme {
        chrome_bg: 0xFF12_3456,
        ..DARK
    };

    #[test]
    fn the_bar_is_a_little_taller_than_a_line_of_text_and_scales_with_the_font() {
        assert_eq!(height(14), 27);
        assert!(height(14) > 14);
        assert!(height(28) > height(14) * 3 / 2);
    }

    #[test]
    fn the_state_on_the_right_gets_what_it_needs_and_the_message_gets_the_rest() {
        // 宽 800、留白 10：两边的留白与中间的空隙共 30，剩 770 给两段文字
        assert_eq!(room(800, 10, 100), (670, 100));
        assert_eq!(room(800, 10, 0), (770, 0));
    }

    #[test]
    fn a_long_state_never_takes_more_than_half_and_a_tiny_bar_never_goes_negative() {
        assert_eq!(room(800, 10, 700), (385, 385));
        let (left, right) = room(20, 10, 50);
        assert_eq!((left, right), (0, 0));
        assert_eq!(room(0, 10, 50), (0, 0));
    }

    #[test]
    fn drawing_paints_the_whole_strip_opaque_even_without_any_text() {
        let (w, h) = (200usize, 60usize);
        let mut buf = vec![0xFF112233u32; w * h];
        let mut text = Text::new();
        let mut c = Canvas::new(&mut buf, w, h);
        let line = Line {
            left: "",
            tone: Tone::Normal,
            right: "",
        };
        draw(&mut c, &mut text, 14, (30, 200), &line);
        let bar = height(14) as usize;
        // 状态栏盖住的行：不透明的底（最上面一行是细线）
        assert_eq!(buf[30 * w + 5], DARK.chrome_rule);
        for y in 31..(30 + bar).min(h) {
            assert_eq!(buf[y * w + 5], DARK.chrome_bg, "第 {y} 行");
            assert_eq!(buf[y * w + w - 1], DARK.chrome_bg, "第 {y} 行的最右一格");
        }
        // 它以上的画面原样
        assert_eq!(buf[29 * w + 5], 0xFF112233);
    }

    #[test]
    fn the_colors_come_from_the_theme_the_canvas_carries() {
        let (w, h) = (100usize, 50usize);
        let mut buf = vec![0xFF00_0000u32; w * h];
        let mut text = Text::new();
        let mut c = Canvas::with_theme(&mut buf, w, h, &ALT);
        let line = Line {
            left: "",
            tone: Tone::Normal,
            right: "",
        };
        draw(&mut c, &mut text, 14, (20, 100), &line);
        assert_eq!(buf[21 * w + 5], ALT.chrome_bg);
        assert_eq!(
            buf[20 * w + 5],
            DARK.chrome_rule,
            "没换的颜色仍来自同一张表"
        );
    }
}
