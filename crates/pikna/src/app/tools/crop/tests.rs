use super::*;
use crate::ui::form::{Key, Mods};

const IMG: (usize, usize) = (200, 100);

/// 图像放大 2 倍，左上角在窗口 (10, 20)：窗口里图像占 (10,20)–(410,220)。
fn view() -> View {
    View {
        zoom: 2.0,
        ox: 10.0,
        oy: 20.0,
    }
}

const EM: u32 = 14;

fn setup() -> (State, Form) {
    build(IMG)
}

fn press(st: &mut State, form: &mut Form, key: Key, shift: bool) -> Outcome {
    let ev = form.key(
        key,
        Mods {
            shift,
            ..Mods::default()
        },
    );
    st.on_event(form, ev)
}

fn type_in(st: &mut State, form: &mut Form, text: &str) {
    for c in text.chars() {
        press(st, form, Key::Char(c), false);
    }
}

fn click(st: &mut State, form: &mut Form, id: &'static str) -> Outcome {
    st.on_event(form, Event::Button(id))
}

/// 图像坐标 → 窗口坐标。
fn at(x: f64, y: f64) -> (f64, f64) {
    (10.0 + x * 2.0, 20.0 + y * 2.0)
}

fn fields(form: &Form) -> (i64, i64, i64, i64) {
    (
        form.number(X),
        form.number(Y),
        form.number(W),
        form.number(H),
    )
}

fn result_text(form: &Form) -> String {
    match form.field(RESULT) {
        Some(Field::Text(t)) => t.clone(),
        _ => panic!("结果行丢了"),
    }
}

fn sel(x: usize, y: usize, w: usize, h: usize) -> Sel {
    Sel { x, y, w, h }
}

#[test]
fn opens_with_the_whole_image_and_nothing_to_apply() {
    let (mut st, mut form) = setup();
    assert_eq!(st.sel, Sel::full(IMG));
    assert_eq!(fields(&form), (0, 0, 200, 100));
    assert!(result_text(&form).contains("相同"));
    // 没有可裁的：确定和回车都不执行
    assert!(matches!(click(&mut st, &mut form, "ok"), Outcome::Stay));
    assert!(matches!(
        press(&mut st, &mut form, Key::Enter, false),
        Outcome::Stay
    ));
}

#[test]
fn typing_the_edges_cuts_that_many_pixels_off() {
    let (mut st, mut form) = setup();
    // 焦点在“左边”：输入 50 → 从左边裁掉 50 像素
    type_in(&mut st, &mut form, "50");
    assert_eq!(st.sel, sel(50, 0, 150, 100));
    assert_eq!(fields(&form), (50, 0, 150, 100));
    press(&mut st, &mut form, Key::Tab, false);
    type_in(&mut st, &mut form, "20");
    assert_eq!(st.sel, sel(50, 20, 150, 80));
    // 宽度、高度从左上角往右下量
    press(&mut st, &mut form, Key::Tab, false);
    type_in(&mut st, &mut form, "100");
    press(&mut st, &mut form, Key::Tab, false);
    type_in(&mut st, &mut form, "40");
    assert_eq!(st.sel, sel(50, 20, 100, 40));
    assert_eq!(fields(&form), (50, 20, 100, 40));
    assert!(
        result_text(&form).contains("100 × 40"),
        "{}",
        result_text(&form)
    );
    match click(&mut st, &mut form, "ok") {
        Outcome::Apply(EditOp::Crop { x, y, w, h }) => assert_eq!((x, y, w, h), (50, 20, 100, 40)),
        _ => panic!("应当裁剪"),
    }
}

#[test]
fn typing_multiple_digits_is_not_interrupted_by_the_write_back() {
    let (mut st, mut form) = setup();
    press(&mut st, &mut form, Key::Tab, false);
    press(&mut st, &mut form, Key::Tab, false);
    // 宽度输入 1、12、123：每一位都应当累积，不会因为同步表单而重新开始
    type_in(&mut st, &mut form, "123");
    assert_eq!(form.number(W), 123);
    assert_eq!(st.sel.w, 123);
}

#[test]
fn numbers_that_do_not_fit_are_clamped_into_the_image() {
    let (mut st, mut form) = setup();
    press(&mut st, &mut form, Key::Tab, false);
    press(&mut st, &mut form, Key::Tab, false);
    // 宽度输入 999：输入过程中超范围的数不被采用，离开输入框时收到图宽
    type_in(&mut st, &mut form, "999");
    assert_eq!(st.sel.w, 99);
    press(&mut st, &mut form, Key::Tab, false);
    assert_eq!(st.sel.w, 200);
    assert_eq!(form.number(W), 200, "表单里的数字也被改回去");
    // 先把左边裁到 150，再要宽度 100：只剩 50
    let (mut st, mut form) = setup();
    type_in(&mut st, &mut form, "150");
    press(&mut st, &mut form, Key::Tab, false);
    press(&mut st, &mut form, Key::Tab, false);
    type_in(&mut st, &mut form, "100");
    assert_eq!(
        st.sel,
        sel(150, 0, 50, 100),
        "宽度 100 放不下，收窄到右边界"
    );
}

#[test]
fn choosing_a_ratio_reshapes_the_selection_around_its_center() {
    let (mut st, mut form) = setup();
    // 焦点移到“比例”，向右选“原图”以外的 1:1
    for _ in 0..4 {
        press(&mut st, &mut form, Key::Tab, false);
    }
    press(&mut st, &mut form, Key::Right, false); // 原图：与整图同比例，不变
    assert_eq!(st.sel, Sel::full(IMG));
    press(&mut st, &mut form, Key::Right, false); // 1:1
    assert_eq!(st.sel, sel(50, 0, 100, 100), "1:1：取最大正方形并居中");
    assert_eq!(fields(&form), (50, 0, 100, 100));
    assert!(st.ratio.is_some_and(|r| (r - 1.0).abs() < 1e-9));
    // 竖向（对 1:1 没有变化），再选 4:3
    press(&mut st, &mut form, Key::Right, false);
    assert!(st.ratio.is_some_and(|r| (r - 4.0 / 3.0).abs() < 1e-9));
    assert!(st.sel.w as f64 / st.sel.h as f64 > 1.3);
    // 回到“自由”：选区保持，不再受比例约束
    for _ in 0..4 {
        press(&mut st, &mut form, Key::Left, false);
    }
    assert_eq!(st.ratio, None);
}

#[test]
fn portrait_swaps_the_ratio() {
    let (mut st, mut form) = setup();
    for _ in 0..4 {
        press(&mut st, &mut form, Key::Tab, false);
    }
    for _ in 0..3 {
        press(&mut st, &mut form, Key::Right, false); // 4:3
    }
    let landscape = st.sel;
    press(&mut st, &mut form, Key::Tab, false); // 竖向
    press(&mut st, &mut form, Key::Space, false);
    assert!(form.checked(PORTRAIT));
    assert!(st.ratio.is_some_and(|r| (r - 0.75).abs() < 1e-9));
    assert!(st.sel.h > st.sel.w, "竖向：{:?} → {:?}", landscape, st.sel);
}

#[test]
fn editing_a_side_with_a_fixed_ratio_keeps_the_ratio() {
    let (mut st, mut form) = setup();
    for _ in 0..4 {
        press(&mut st, &mut form, Key::Tab, false);
    }
    press(&mut st, &mut form, Key::Right, false);
    press(&mut st, &mut form, Key::Right, false); // 1:1 → (50,0,100,100)
                                                  // 从“比例”往回两格是“宽度”：改成 60 → 高度也 60
    for _ in 0..2 {
        press(&mut st, &mut form, Key::Tab, true);
    }
    type_in(&mut st, &mut form, "60");
    assert_eq!((st.sel.w, st.sel.h), (60, 60));
}

#[test]
fn clicking_the_buttons_applies_or_cancels() {
    let (mut st, mut form) = setup();
    assert!(matches!(
        click(&mut st, &mut form, "cancel"),
        Outcome::Close
    ));
    assert!(matches!(
        st.on_event(&mut form, Event::Cancel),
        Outcome::Close
    ));
    assert!(matches!(
        press(&mut st, &mut form, Key::Escape, false),
        Outcome::Close
    ));
}

#[test]
fn the_pin_button_hands_over_the_selection_and_keeps_the_panel_open() {
    let (mut st, mut form) = setup();
    // 什么都没框：贴整张图（就算“没有可裁的”，贴图照样能用）
    assert!(matches!(
        click(&mut st, &mut form, "pin"),
        Outcome::Pin((0, 0, 200, 100))
    ));
    // 框了一块：贴这一块，选区与输入框原样留着，接着还能调、能裁
    st.sel = sel(40, 30, 100, 50);
    st.refresh(&mut form);
    assert!(matches!(
        click(&mut st, &mut form, "pin"),
        Outcome::Pin((40, 30, 100, 50))
    ));
    assert_eq!(st.sel, sel(40, 30, 100, 50));
    assert_eq!(fields(&form), (40, 30, 100, 50));
}

#[test]
fn only_the_crop_panel_offers_its_selection_for_pinning() {
    let pic = crate::picture::blank(200, 100);
    let mut crop = open(&pic);
    assert_eq!(crop.crop_selection(), Some((0, 0, 200, 100)));
    // 在面板里改了选区，贴的就是改后的
    match &mut crop.state {
        super::super::State::Crop(state) => state.sel = sel(40, 30, 100, 50),
        _ => panic!("打开的应该是裁剪面板"),
    }
    assert_eq!(crop.crop_selection(), Some((40, 30, 100, 50)));
    // 别的面板没有“框出的一块”：贴整张
    assert_eq!(super::super::rotate::open(&pic).crop_selection(), None);
}

#[test]
fn dragging_on_the_picture_makes_a_selection_and_updates_the_numbers() {
    let (mut st, mut form) = setup();
    let v = view();
    st.press(at(40.0, 30.0), &v, EM);
    assert!(st.dragging());
    // 还没走出几个像素：选区不变
    assert!(st.drag_to((at(40.0, 30.0).0 + 1.0, at(40.0, 30.0).1), &v, &mut form));
    assert_eq!(st.sel, Sel::full(IMG));
    assert!(st.drag_to(at(140.0, 80.0), &v, &mut form));
    assert_eq!(st.sel, sel(40, 30, 100, 50));
    assert_eq!(fields(&form), (40, 30, 100, 50));
    assert!(st.release(&mut form));
    assert!(!st.dragging());
    assert_eq!(st.sel, sel(40, 30, 100, 50), "松开后选区留着");
    assert!(result_text(&form).contains("100 × 50"));
}

#[test]
fn a_click_outside_the_selection_without_dragging_clears_it() {
    let (mut st, mut form) = setup();
    let v = view();
    st.sel = sel(40, 30, 100, 50);
    st.refresh(&mut form);
    // 点在选区外、没拖动
    st.press(at(10.0, 10.0), &v, EM);
    st.release(&mut form);
    assert_eq!(st.sel, Sel::full(IMG));
    assert_eq!(fields(&form), (0, 0, 200, 100));
    // 选区撑满全图时点一下：保持不变
    st.press(at(100.0, 50.0), &v, EM);
    st.release(&mut form);
    assert_eq!(st.sel, Sel::full(IMG));
}

#[test]
fn dragging_inside_moves_and_dragging_a_handle_resizes() {
    let (mut st, mut form) = setup();
    let v = view();
    st.sel = sel(40, 30, 100, 50);
    st.refresh(&mut form);
    // 从选区中间拖：平移（向右 20、向下 10 个图像像素）
    st.press(at(90.0, 55.0), &v, EM);
    st.drag_to(at(110.0, 65.0), &v, &mut form);
    st.release(&mut form);
    assert_eq!(st.sel, sel(60, 40, 100, 50));
    // 平移到图外会被挡住
    st.press(at(110.0, 65.0), &v, EM);
    st.drag_to(at(500.0, 500.0), &v, &mut form);
    st.release(&mut form);
    assert_eq!((st.sel.x, st.sel.y, st.sel.w, st.sel.h), (100, 50, 100, 50));
    // 拖右下角的句柄：对角固定
    let br = at(200.0, 100.0);
    st.press(br, &v, EM);
    st.drag_to(at(150.0, 90.0), &v, &mut form);
    st.release(&mut form);
    assert_eq!(st.sel, sel(100, 50, 50, 40));
    assert_eq!(fields(&form), (100, 50, 50, 40));
}

#[test]
fn dragging_with_a_fixed_ratio_keeps_the_ratio() {
    let (mut st, mut form) = setup();
    let v = view();
    st.ratio = Some(2.0);
    st.press(at(20.0, 20.0), &v, EM);
    st.drag_to(at(120.0, 40.0), &v, &mut form);
    assert_eq!((st.sel.w, st.sel.h), (100, 50));
    st.release(&mut form);
}

#[test]
fn hit_testing_prefers_corners_then_edges_then_the_inside() {
    let rect = (100.0, 100.0, 300.0, 200.0);
    let tol = 8.0;
    let corner = hit_test(rect, (102.0, 98.0), tol);
    assert_eq!(
        corner,
        Hit::Handle(Edges {
            left: true,
            top: true,
            ..Edges::default()
        })
    );
    let edge = hit_test(rect, (300.0, 150.0), tol);
    assert_eq!(
        edge,
        Hit::Handle(Edges {
            right: true,
            ..Edges::default()
        })
    );
    // 整条边都能抓，不只是中点
    assert!(matches!(
        hit_test(rect, (130.0, 195.0), tol),
        Hit::Handle(Edges { bottom: true, .. })
    ));
    assert_eq!(hit_test(rect, (200.0, 150.0), tol), Hit::Inside);
    assert_eq!(hit_test(rect, (50.0, 150.0), tol), Hit::Outside);
    assert_eq!(hit_test(rect, (200.0, 260.0), tol), Hit::Outside);
    // 很小的选区：中间仍然抓得到“内部”
    let tiny = (100.0, 100.0, 118.0, 118.0);
    assert_eq!(hit_test(tiny, (109.0, 109.0), tol), Hit::Inside);
}

#[test]
fn cursors_follow_what_is_under_the_pointer() {
    let (mut st, mut form) = setup();
    let v = view();
    // 全图选区：内部是“拖出新选区”，不是移动
    assert_eq!(st.cursor(at(100.0, 50.0), &v, EM), CursorIcon::Crosshair);
    st.sel = sel(40, 30, 100, 50);
    st.refresh(&mut form);
    assert_eq!(st.cursor(at(90.0, 55.0), &v, EM), CursorIcon::Move);
    assert_eq!(st.cursor(at(40.0, 30.0), &v, EM), CursorIcon::NwseResize);
    assert_eq!(st.cursor(at(140.0, 30.0), &v, EM), CursorIcon::NeswResize);
    assert_eq!(st.cursor(at(40.0, 55.0), &v, EM), CursorIcon::EwResize);
    assert_eq!(st.cursor(at(90.0, 80.0), &v, EM), CursorIcon::NsResize);
    assert_eq!(st.cursor(at(5.0, 5.0), &v, EM), CursorIcon::Crosshair);
}

#[test]
fn painting_dims_only_the_picture_outside_the_selection() {
    let (mut st, _form) = setup();
    st.sel = sel(40, 30, 100, 50);
    let v = view();
    let (cw, ch) = (480usize, 260usize);
    let base = 0xFF808080u32;
    let mut buf = vec![base; cw * ch];
    let mut canvas = Canvas::new(&mut buf, cw, ch);
    st.paint(&mut canvas, &v, EM);
    let px = |x: f64, y: f64| {
        let (sx, sy) = at(x, y);
        buf[sy as usize * cw + sx as usize]
    };
    // 选区里（避开线和句柄）保持原样
    assert_eq!(px(60.0, 40.0), base);
    // 选区外、图里：变暗
    assert!(px(10.0, 10.0) < base);
    assert!(px(180.0, 90.0) < base);
    // 图外面：没有被压暗
    assert_eq!(buf[5 * cw + 5], base, "图像左上方的空白不该被动");
    assert_eq!(buf[(ch - 2) * cw + (cw - 2)], base);
    // 选区边框是白的
    let (bx, by) = at(40.0, 30.0);
    assert_eq!(
        buf[by as usize * cw + bx as usize + 40],
        0xFFFFFFFF,
        "上边线"
    );
}

#[test]
fn painting_survives_tiny_canvases_and_extreme_views() {
    let (mut st, _form) = setup();
    st.sel = sel(0, 0, 1, 1);
    for (cw, ch) in [(1usize, 1usize), (7, 3), (64, 64)] {
        for zoom in [0.05, 1.0, 40.0] {
            let v = View {
                zoom,
                ox: -300.0,
                oy: 500.0,
            };
            let mut buf = vec![0xFF000000u32; cw * ch];
            let mut canvas = Canvas::new(&mut buf, cw, ch);
            st.paint(&mut canvas, &v, EM);
        }
    }
}
