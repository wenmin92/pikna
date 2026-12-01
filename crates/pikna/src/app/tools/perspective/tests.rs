use std::time::Duration;

use pikna_raster::Bitmap;
use winit::window::CursorIcon;

use super::*;
use crate::codec::{Decoded, Frame};
use crate::edit::corner_fractions;
use crate::i18n::{with_lang, Lang};
use crate::picture;
use crate::ui::form::layout::fits_a_note_line;

const EM: u32 = 14;

/// 图左上角贴着窗口左上角、不缩放的视图。
const VIEW: View = View {
    zoom: 1.0,
    ox: 0.0,
    oy: 0.0,
};

fn open_for(w: usize, h: usize) -> Tool {
    open(&picture::blank(w, h))
}

fn click(tool: &mut Tool, id: &'static str) -> Outcome {
    tool.on_event(Event::Button(id))
}

/// 点“校正”：能执行就返回那步编辑。
fn applied(tool: &mut Tool) -> Option<EditOp> {
    match click(tool, "ok") {
        Outcome::Apply(op) => Some(op),
        Outcome::Stay => None,
        _ => panic!("点“校正”只会执行或留着"),
    }
}

fn result_text(tool: &Tool) -> String {
    match tool.form.field(RESULT) {
        Some(Field::Text(t)) => t.clone(),
        _ => panic!("结果行丢了"),
    }
}

fn state(tool: &Tool) -> &State {
    match &tool.state {
        super::super::State::Perspective(s) => s,
        _ => panic!("不是透视校正工具"),
    }
}

/// 选中某一行里的第 `k` 个选项，并通知工具。
fn choose(tool: &mut Tool, field: usize, k: usize) {
    tool.form.set_selected(field, k);
    tool.on_event(Event::Changed(field));
}

/// 图宽（图高）`len` 里的 `x`，换成角位置的整数单位。
fn units(x: f64, len: f64) -> i32 {
    (x / len * f64::from(CORNER_UNIT)).round() as i32
}

/// 在 `view` 里按住 `from` 处的角，拖到 `to`，松手。
fn drag_in(tool: &mut Tool, view: &View, from: (f64, f64), to: (f64, f64)) {
    assert!(
        tool.canvas_press(from, view, EM, 1, false),
        "{from:?} 处该有一个角"
    );
    assert!(tool.canvas_dragging());
    assert!(tool.canvas_drag(to, view));
    assert!(tool.canvas_release());
    assert!(!tool.canvas_dragging());
}

fn drag(tool: &mut Tool, from: (f64, f64), to: (f64, f64)) {
    drag_in(tool, &VIEW, from, to);
}

/// 带一个半透明像素的图。
fn translucent() -> Picture {
    Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(2, 1, vec![0xFF808080, 0x40101010], false),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    ))
}

fn valid(tool: &Tool, img: (usize, usize)) -> bool {
    is_valid_quad(&corner_fractions(state(tool).corners), img)
}

// ---------- 打开 ----------

#[test]
fn it_opens_with_the_four_corners_in_place_and_nothing_to_apply() {
    let mut tool = open_for(600, 400);
    assert_eq!(state(&tool).corners, CORNERS_IN_PLACE);
    assert_eq!(result_text(&tool), IN_PLACE.tr());
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(tool.form.button_enabled("reset"), Some(false));
    assert_eq!(applied(&mut tool), None);
    assert_eq!(tool.preview_warp(), None, "没挪过角就不必预览");
    assert!(tool.edits_picture() && tool.needs_picture());
    assert!(!tool.canvas_dragging());
}

#[test]
fn the_defaults_are_a_white_fill_unless_the_picture_has_transparency_and_bicubic() {
    let tool = open_for(4, 4);
    assert_eq!(FILLS[tool.form.selected(FILL)].1, Fill::WHITE);
    assert_eq!(Filter::ALL[tool.form.selected(FILTER)], Filter::Bicubic);
    assert!(tool.form.checked(GRID), "网格默认开着，好对着横平竖直");
    assert!(tool.form.checked(PREVIEW));
    let glass = open(&translucent());
    assert_eq!(FILLS[glass.form.selected(FILL)].1, Fill::TRANSPARENT);
}

// ---------- 拖角 ----------

#[test]
fn dragging_a_corner_moves_only_that_corner_and_the_edit_carries_it() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (60.0, 40.0));
    let moved = (units(60.0, 600.0), units(40.0, 400.0));
    let mut want = CORNERS_IN_PLACE;
    want[0] = moved;
    assert_eq!(state(&tool).corners, want);
    assert_eq!(result_text(&tool), "挪过的角：左上");
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    assert_eq!(tool.form.button_enabled("reset"), Some(true));
    let warp = tool.preview_warp().expect("挪过角，预览开着");
    assert_eq!(warp.corners, want);
    assert_eq!(
        applied(&mut tool),
        Some(EditOp::Perspective {
            corners: want,
            fill: Fill::WHITE,
            filter: Filter::Bicubic,
        })
    );
}

#[test]
fn every_corner_can_be_grabbed_where_it_is_drawn() {
    for (i, (from, to)) in [
        ((0.0, 0.0), (30.0, 20.0)),
        ((600.0, 0.0), (570.0, 25.0)),
        ((600.0, 400.0), (560.0, 380.0)),
        ((0.0, 400.0), (40.0, 370.0)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut tool = open_for(600, 400);
        drag(&mut tool, from, to);
        let corners = state(&tool).corners;
        for (k, corner) in corners.iter().enumerate() {
            assert_eq!(*corner != CORNERS_IN_PLACE[k], k == i, "拖的是第 {i} 个角");
        }
        assert_eq!(corners[i], (units(to.0, 600.0), units(to.1, 400.0)));
        assert_eq!(result_text(&tool), format!("挪过的角：{}", NAMES[i]));
    }
}

#[test]
fn a_corner_keeps_its_offset_from_the_pointer_and_does_not_jump_when_grabbed_off_centre() {
    let mut tool = open_for(600, 400);
    // 抓在离左上角偏右下 (5, 4) 的地方：在够得着的范围里
    drag(&mut tool, (5.0, 4.0), (65.0, 44.0));
    assert_eq!(
        state(&tool).corners[0],
        (units(60.0, 600.0), units(40.0, 400.0)),
        "指针挪了 (60, 40)，角也挪 (60, 40)"
    );
    // 按下去的一刻角还没动
    let mut tool = open_for(600, 400);
    assert!(tool.canvas_press((5.0, 4.0), &VIEW, EM, 1, false));
    assert_eq!(state(&tool).corners, CORNERS_IN_PLACE);
    assert_eq!(result_text(&tool), IN_PLACE.tr());
}

#[test]
fn a_press_away_from_every_corner_is_not_taken_so_the_picture_can_be_panned() {
    let mut tool = open_for(600, 400);
    assert!(!tool.canvas_press((300.0, 200.0), &VIEW, EM, 1, false));
    assert!(!tool.canvas_press((60.0, 60.0), &VIEW, EM, 1, false));
    assert!(!tool.canvas_dragging());
    assert!(
        !tool.canvas_drag((310.0, 210.0), &VIEW),
        "没抓着角，移动不算拖角"
    );
    assert!(!tool.canvas_release(), "没抓着角，松开没什么可结束的");
    assert_eq!(state(&tool).corners, CORNERS_IN_PLACE);
    assert_eq!(tool.cursor((300.0, 200.0), &VIEW, EM), CursorIcon::Default);
}

#[test]
fn when_two_corners_are_both_in_reach_the_nearer_one_is_grabbed() {
    // 10×10 的小图不缩放：右上角离左上角只有 10 像素，两个都在 8.4 的范围里
    let mut tool = open_for(10, 10);
    assert!(tool.canvas_press((7.0, 0.0), &VIEW, EM, 1, false));
    assert_eq!(
        state(&tool).grab.map(|g| g.corner),
        Some(1),
        "离右上角 3、左上角 7"
    );
    assert!(tool.canvas_release());
    assert!(tool.canvas_press((2.0, 0.0), &VIEW, EM, 1, false));
    assert_eq!(state(&tool).grab.map(|g| g.corner), Some(0));
}

#[test]
fn a_corner_stays_inside_the_picture() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (-10.0, 100.0));
    assert_eq!(
        state(&tool).corners[0],
        (0, units(100.0, 400.0)),
        "x 被挡在图的左边"
    );
    drag(&mut tool, (600.0, 400.0), (900.0, 300.0));
    assert_eq!(
        state(&tool).corners[2],
        (CORNER_UNIT, units(300.0, 400.0)),
        "x 被挡在图的右边"
    );
    // 往图外拖到头也不会越过边
    let mut tool = open_for(600, 400);
    drag(&mut tool, (600.0, 0.0), (5000.0, -5000.0));
    assert_eq!(state(&tool).corners, CORNERS_IN_PLACE);
    assert_eq!(result_text(&tool), IN_PLACE.tr(), "拖不出去：还在原处");
}

#[test]
fn dragging_a_corner_back_to_where_it_was_counts_as_unmoved() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (60.0, 40.0));
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    drag(&mut tool, (60.0, 40.0), (0.0, 0.0));
    assert_eq!(state(&tool).corners, CORNERS_IN_PLACE);
    assert_eq!(result_text(&tool), IN_PLACE.tr());
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(tool.preview_warp(), None);
}

#[test]
fn a_drag_that_would_break_the_quad_slides_along_the_edge_towards_the_pointer() {
    // 左上角拖向右上角附近、稍低一点的地方：直接到那里，左上角就越过了左下角到右上角的连线，四边形成了凹的。
    // 角贴着上边，一直走到再走就凹了的地方为止，不会跳到别处
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (590.0, 20.0));
    assert!(valid(&tool, (600, 400)));
    let (x, y) = state(&tool).corners[0];
    assert!(x > units(540.0, 600.0), "沿着边走得很远：{x}");
    assert!(y <= units(20.0, 400.0), "没有越过指针的高度：{y}");
}

#[test]
fn a_drag_that_would_flatten_the_quad_stops_short_of_the_breaking_point() {
    // 左上角沿对角线拖向右下：过了中心（右上、左下两角的连线）就凹了
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (590.0, 390.0));
    assert!(valid(&tool, (600, 400)));
    let (x, y) = state(&tool).corners[0];
    assert!(
        x > units(100.0, 600.0) && y > units(60.0, 400.0),
        "能走的路都走了：{x} {y}"
    );
    assert!(
        x < units(330.0, 600.0) && y < units(215.0, 400.0),
        "不会越过中心：{x} {y}"
    );
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
}

#[test]
fn the_corner_never_leaps_while_the_pointer_keeps_moving_past_the_limit() {
    // 指针一路拖进“不能去”的区域：角每一步只在原处附近挪动，不会突然跳到别处
    let mut tool = open_for(600, 400);
    assert!(tool.canvas_press((0.0, 0.0), &VIEW, EM, 1, false));
    let mut before = state(&tool).corner_px(0);
    for step in 0..=59 {
        let t = f64::from(step) / 59.0;
        assert!(tool.canvas_drag((590.0 * t, 390.0 * t), &VIEW));
        let now = state(&tool).corner_px(0);
        let jump = (now.0 - before.0).hypot(now.1 - before.1);
        assert!(jump < 60.0, "第 {step} 步跳了 {jump} 像素");
        before = now;
    }
    assert!(tool.canvas_release());
    assert!(valid(&tool, (600, 400)));
}

#[test]
fn no_sequence_of_drags_ever_leaves_an_unusable_quad() {
    let (w, h) = (300usize, 200usize);
    let mut tool = open_for(w, h);
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |limit: f64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64 * limit
    };
    for _ in 0..400 {
        let corner = (next(4.0) as usize).min(3);
        let from = {
            let c = state(&tool).corner_px(corner);
            (c.0, c.1)
        };
        // 目标可以在图外
        let to = (
            next(w as f64 * 1.6) - w as f64 * 0.3,
            next(h as f64 * 1.6) - h as f64 * 0.3,
        );
        assert!(
            tool.canvas_press(from, &VIEW, EM, 1, false),
            "{corner} 号角在 {from:?}"
        );
        tool.canvas_drag(to, &VIEW);
        assert!(tool.canvas_release());
        assert!(valid(&tool, (w, h)), "{:?}", state(&tool).corners);
        for &(x, y) in &state(&tool).corners {
            assert!((0..=CORNER_UNIT).contains(&x) && (0..=CORNER_UNIT).contains(&y));
        }
    }
}

#[test]
fn a_very_small_picture_is_handled_without_trouble() {
    for (w, h) in [(1, 1), (2, 2), (1, 50), (50, 1)] {
        let mut tool = open_for(w, h);
        let at = state(&tool).corner_px(2);
        let big = View {
            zoom: 40.0,
            ox: 0.0,
            oy: 0.0,
        };
        let from = (at.0 * 40.0, at.1 * 40.0);
        assert!(tool.canvas_press(from, &big, EM, 1, false));
        tool.canvas_drag((from.0 / 2.0, from.1 / 2.0), &big);
        assert!(tool.canvas_release());
        assert!(valid(&tool, (w, h)), "{w}×{h}");
    }
}

// ---------- 随视图 ----------

#[test]
fn the_corners_follow_the_view_when_the_picture_is_zoomed_and_panned() {
    let view = View {
        zoom: 0.5,
        ox: 100.0,
        oy: 50.0,
    };
    let mut tool = open_for(600, 400);
    // 缩到一半、挪到 (100, 50)：左上角在窗口 (100, 50)，右下角在 (400, 250)
    drag_in(&mut tool, &view, (100.0, 50.0), (160.0, 90.0));
    assert_eq!(
        state(&tool).corners[0],
        (units(120.0, 600.0), units(80.0, 400.0)),
        "窗口里挪 (60, 40)，图里是 (120, 80)"
    );
    drag_in(&mut tool, &view, (400.0, 250.0), (370.0, 240.0));
    assert_eq!(
        state(&tool).corners[2],
        (units(540.0, 600.0), units(380.0, 400.0))
    );
    // 放大到 2 倍：同一个角换了一处画
    let zoomed = View {
        zoom: 2.0,
        ox: -50.0,
        oy: -30.0,
    };
    let at = state(&tool).corner_at(0, &zoomed);
    // 角的位置按 1/65536 取整，差不到千分之一个像素
    assert!((at.0 - (-50.0 + 120.0 * 2.0)).abs() < 0.01, "{at:?}");
    assert!((at.1 - (-30.0 + 80.0 * 2.0)).abs() < 0.01, "{at:?}");
    assert_eq!(tool.cursor(at, &zoomed, EM), CursorIcon::Grab);
}

// ---------- 面板 ----------

#[test]
fn reset_puts_the_corners_back_and_disables_the_buttons() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (60.0, 40.0));
    drag(&mut tool, (600.0, 400.0), (540.0, 380.0));
    assert_eq!(result_text(&tool), "挪过的角：左上、右下");
    click(&mut tool, "reset");
    assert_eq!(state(&tool).corners, CORNERS_IN_PLACE);
    assert_eq!(result_text(&tool), IN_PLACE.tr());
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(tool.form.button_enabled("reset"), Some(false));
    assert_eq!(tool.preview_warp(), None);
    assert!(!tool.canvas_dragging());
}

#[test]
fn cancel_and_escape_close_the_panel_and_changing_nothing() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (60.0, 40.0));
    assert!(matches!(click(&mut tool, "cancel"), Outcome::Close));
    assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
    assert!(matches!(tool.on_event(Event::None), Outcome::Stay));
}

#[test]
fn the_preview_checkbox_only_decides_what_the_picture_shows_not_what_is_applied() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (60.0, 40.0));
    assert!(tool.preview_warp().is_some());
    tool.form.set_checked(PREVIEW, false);
    tool.on_event(Event::Changed(PREVIEW));
    assert_eq!(tool.preview_warp(), None, "关了预览，画面上还是原图");
    assert!(applied(&mut tool).is_some(), "不预览也能校正");
}

#[test]
fn the_fill_and_the_algorithm_go_into_both_the_preview_and_the_edit() {
    let mut tool = open_for(600, 400);
    drag(&mut tool, (0.0, 0.0), (60.0, 40.0));
    let black = FILLS.iter().position(|&(l, _)| l.tr() == "黑色").unwrap();
    let lanczos = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Lanczos)
        .unwrap();
    choose(&mut tool, FILL, black);
    choose(&mut tool, FILTER, lanczos);
    let warp = tool.preview_warp().unwrap();
    assert_eq!((warp.fill, warp.filter), (Fill::BLACK, Filter::Lanczos));
    assert_eq!(
        applied(&mut tool),
        Some(EditOp::Perspective {
            corners: state(&tool).corners,
            fill: Fill::BLACK,
            filter: Filter::Lanczos,
        })
    );
    assert_eq!(warp.op(), applied(&mut tool).unwrap());
}

#[test]
fn the_edit_warps_a_picture_without_changing_its_size() {
    let p = picture::blank(60, 40);
    let mut tool = open(&p);
    drag(&mut tool, (60.0, 0.0), (45.0, 6.0));
    let op = applied(&mut tool).unwrap();
    let out = op.apply_to(&p);
    assert_eq!((out.w, out.h), (60.0, 40.0));
    let bmp = out.frames[0].pyr.base();
    assert_eq!(bmp.px[59], 0xFFFF_FFFF, "右上角被拉进去，露出补的白");
    assert_eq!(bmp.px[20 * 60 + 20], 0xFF80_8080, "中间还是图");
}

#[test]
fn every_line_of_the_panel_fits_on_one_line() {
    // 说明文字不换行，写长了会被从中间省略掉；各句都只占一行，面板的高度也就不会跟着跳。
    // 英文比中文长，两种语言都得放得下
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, every_line_fits);
    }
}

fn every_line_fits() {
    let mut tool = open_for(600, 400);
    let mut seen = vec![HINT.to_string(), result_text(&tool)];
    for (i, (from, to)) in [
        ((0.0, 0.0), (30.0, 20.0)),
        ((600.0, 0.0), (570.0, 25.0)),
        ((600.0, 400.0), (560.0, 380.0)),
        ((0.0, 400.0), (40.0, 370.0)),
    ]
    .into_iter()
    .enumerate()
    {
        drag(&mut tool, from, to);
        seen.push(result_text(&tool));
        assert!(
            result_text(&tool).matches(crate::i18n::list_sep()).count() == i,
            "{}",
            result_text(&tool)
        );
    }
    let all_four = NAMES.map(|name| name.tr()).join(crate::i18n::list_sep());
    assert!(seen.iter().any(|s| s.contains(&all_four)), "{seen:?}");
    let too_long: Vec<&String> = seen
        .iter()
        .filter(|s| !fits_a_note_line(s) || s.lines().count() != 1)
        .collect();
    assert!(too_long.is_empty(), "一行放不下：{too_long:#?}");
}

// ---------- 光标 ----------

#[test]
fn the_cursor_is_a_hand_over_a_corner_and_a_closed_hand_while_it_is_held() {
    let mut tool = open_for(600, 400);
    assert_eq!(tool.cursor((600.0, 0.0), &VIEW, EM), CursorIcon::Grab);
    assert_eq!(tool.cursor((594.0, 5.0), &VIEW, EM), CursorIcon::Grab);
    assert_eq!(tool.cursor((560.0, 40.0), &VIEW, EM), CursorIcon::Default);
    assert!(tool.canvas_press((600.0, 0.0), &VIEW, EM, 1, false));
    assert_eq!(tool.cursor((300.0, 300.0), &VIEW, EM), CursorIcon::Grabbing);
    assert!(tool.canvas_release());
    assert_eq!(tool.cursor((300.0, 300.0), &VIEW, EM), CursorIcon::Default);
}

// ---------- 叠加层 ----------

/// 把叠加层画在 800×600 的深灰底上；图在窗口里 (100, 100) 起、不缩放。
fn painted(tool: &Tool, view: &View) -> Vec<u32> {
    let (w, h) = (800usize, 600usize);
    let mut buf = vec![0xFF30_3030u32; w * h];
    state(tool).paint(&mut Canvas::new(&mut buf, w, h), view, EM, &tool.form);
    buf
}

const PLACED: View = View {
    zoom: 1.0,
    ox: 100.0,
    oy: 100.0,
};

#[test]
fn the_four_corners_are_drawn_as_squares_and_the_held_one_in_colour() {
    let mut tool = open_for(600, 400);
    let at = |buf: &[u32], x: usize, y: usize| buf[y * 800 + x];
    let buf = painted(&tool, &PLACED);
    for (x, y) in [(100, 100), (700, 100), (700, 500), (100, 500)] {
        assert_eq!(at(&buf, x, y), 0xFFFF_FFFF, "({x}, {y}) 处是白色方块");
    }
    assert_eq!(
        at(&buf, 410, 310),
        0xFF30_3030,
        "图中间什么也没画（网格线不经过这里）"
    );
    // 抓住左上角：它变色，另外三个还是白的
    assert!(tool.canvas_press((100.0, 100.0), &PLACED, EM, 1, false));
    let buf = painted(&tool, &PLACED);
    assert_eq!(at(&buf, 100, 100), 0xFF5A_A0FF);
    assert_eq!(at(&buf, 700, 100), 0xFFFF_FFFF);
}

#[test]
fn the_outline_follows_the_moved_corners_and_the_grid_is_drawn_only_when_asked() {
    let mut tool = open_for(600, 400);
    let at = |buf: &[u32], x: usize, y: usize| buf[y * 800 + x];
    // 网格：图较长的一边 600 分八格，竖线在 175、250……；横线在 175、250……（y 从 100 起）
    let with_grid = painted(&tool, &PLACED);
    assert_ne!(at(&with_grid, 175, 300), 0xFF30_3030, "竖的网格线");
    assert_ne!(at(&with_grid, 400, 175), 0xFF30_3030, "横的网格线");
    tool.form.set_checked(GRID, false);
    tool.on_event(Event::Changed(GRID));
    let plain = painted(&tool, &PLACED);
    assert_eq!(at(&plain, 175, 300), 0xFF30_3030);
    assert_eq!(at(&plain, 400, 175), 0xFF30_3030);
    // 没挪过角：轮廓就是图的四条边
    assert_eq!(at(&plain, 400, 100), 0xFFFF_FFFF, "上边");
    assert_eq!(at(&plain, 100, 300), 0xFFFF_FFFF, "左边");
    // 把右上角拉到 (400, 100)：上边只剩一半，原来的右边没了，斜着的新边出现
    drag_in(&mut tool, &PLACED, (700.0, 100.0), (400.0, 100.0));
    let moved = painted(&tool, &PLACED);
    assert_eq!(at(&moved, 250, 100), 0xFFFF_FFFF, "上边还在左半");
    assert_eq!(at(&moved, 550, 100), 0xFF30_3030, "右半的上边没了");
    assert_eq!(at(&moved, 700, 300), 0xFF30_3030, "右边也不在原处了");
    let (x, y) = (550usize, 300usize);
    assert_ne!(
        at(&moved, x, y),
        0xFF30_3030,
        "右边斜着从 (400, 100) 连到 (700, 500)：{x}, {y}"
    );
}
