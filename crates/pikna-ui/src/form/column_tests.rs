//! 钉在一列上的面板（编辑视图右边那一列）：贴着列的上沿、左右各留边距、列宽与面板宽度对得上、
//! 标题栏不再能拖着面板走，放开之后回到浮着的样子。

use super::layout::button_rects;
use super::*;

const W: i32 = 1000;
const H: i32 = 700;
const EM: u32 = 14;
/// 窗口顶上那条工具栏的高度（列从它下面开始）。
const TOP: i32 = 36;

fn form_of() -> Form {
    let mut f = Form::new(
        "裁剪",
        vec![
            Field::text("拖动画面上的框"),
            Field::input("宽", "100", 6),
            Field::buttons(vec![Button::new("ok", "应用", Role::Primary)]),
        ],
    );
    f.layout(W, H, EM);
    f
}

/// 钉在窗口右边、从 [`TOP`] 往下的一列上。
fn pinned(f: &mut Form, em: u32) -> Rect {
    let w = f.column_width(em);
    let column = Rect::new(W - w, TOP, w, H - TOP - 27);
    f.set_column(Some(column));
    f.layout(W, H, em);
    column
}

#[test]
fn a_pinned_panel_sits_at_the_top_of_its_column_with_a_margin_on_each_side() {
    let mut f = form_of();
    let column = pinned(&mut f, EM);
    let margin = Metrics::new(EM).margin;
    let panel = f.rect();
    assert_eq!(panel.x, column.x + margin);
    assert_eq!(panel.y, column.y + margin, "贴着列的上沿，不是上下居中");
    assert_eq!(panel.right(), W - margin, "右边也留一份边距");
    assert!(panel.bottom() <= column.bottom(), "放得进这一列：{panel:?}");
}

#[test]
fn the_column_is_exactly_as_wide_as_the_panel_and_its_margins() {
    for compact in [false, true] {
        for em in [14, 20, 28] {
            for width_em in [None, Some(30.0)] {
                let mut f = form_of();
                f.set_compact(compact);
                if let Some(width) = width_em {
                    f.set_width(width);
                }
                f.layout(W, H, em);
                let m = if compact {
                    Metrics::compact(em)
                } else {
                    Metrics::new(em)
                };
                assert_eq!(
                    f.column_width(em),
                    f.rect().w + 2 * m.margin,
                    "紧凑 {compact}、字号 {em}、宽 {width_em:?}"
                );
            }
        }
    }
}

#[test]
fn a_pinned_panel_stays_put_when_its_title_is_pressed_and_dragged() {
    let mut f = form_of();
    pinned(&mut f, EM);
    let at = f.rect();
    let title = (at.x + at.w / 2, at.y + 3);
    assert!(f.title_rect().contains(title.0, title.1));
    assert_eq!(f.mouse_down(title.0, title.1), Event::None);
    assert!(!f.captures_mouse(), "没有拖动的东西按着");
    f.mouse_move(title.0 - 300, title.1 + 200);
    f.layout(W, H, EM);
    assert_eq!(f.rect(), at, "面板没有跟着走");
    f.mouse_up(title.0 - 300, title.1 + 200);
}

#[test]
fn a_floating_panel_still_follows_its_title_and_remembers_where_it_was_put() {
    // 对照：没钉住的面板，按着标题拖得动
    let mut f = form_of();
    let at = f.rect();
    let title = (at.x + at.w / 2, at.y + 3);
    f.mouse_down(title.0, title.1);
    assert!(f.captures_mouse());
    f.mouse_move(title.0 - 120, title.1 + 40);
    f.layout(W, H, EM);
    f.mouse_up(title.0 - 120, title.1 + 40);
    assert_eq!(f.rect().x, at.x - 120);
    assert_eq!(f.rect().y, at.y + 40);
    // 钉到列上之后听列的，不再听拖出来的位置
    let column = pinned(&mut f, EM);
    assert_eq!(f.rect().y, column.y + Metrics::new(EM).margin);
    // 放开：回到拖出来的位置（浮着的面板记着）
    f.set_column(None);
    f.layout(W, H, EM);
    assert_eq!(f.rect().x, at.x - 120);
    assert_eq!(f.rect().y, at.y + 40);
}

#[test]
fn the_controls_of_a_pinned_panel_still_work() {
    let mut f = form_of();
    pinned(&mut f, EM);
    // 按钮：按下不触发，在上面松开才触发（位置按钉在列里之后的来算）
    let rects = button_rects(f.rows[2], &["应用"], &f.m);
    let (x, y) = (rects[0].x + 3, rects[0].y + 3);
    assert!(f.contains(x, y));
    assert_eq!(f.mouse_down(x, y), Event::None);
    assert_eq!(f.mouse_up(x, y), Event::Button("ok"));
}

#[test]
fn setting_the_same_column_again_changes_nothing() {
    let mut f = form_of();
    let column = pinned(&mut f, EM);
    let before = (f.rect(), f.rows.clone());
    f.set_column(Some(column));
    assert_eq!((f.rect(), f.rows.clone()), before);
}
