//! 会话核心的脱离 GUI 测试:输入手势、操作表、撤销重放、活动图案调整、文字录入。

use super::*;

/// 假的文字栅格化器:每字符 8×16 一格,覆盖率全满,行高 16。
struct FakeRaster;

impl TextRaster for FakeRaster {
    fn rasterize(&mut self, text: &str, size: u32) -> Option<(Vec<u8>, usize, usize, i32, i32)> {
        if text.is_empty() {
            return None;
        }
        let lines: Vec<&str> = text.split('\n').collect();
        let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        if cols == 0 {
            return None;
        }
        let cw = (size as usize / 2).max(1);
        let lh = size as usize;
        let (w, h) = (cols * cw, lines.len() * lh);
        Some((vec![200u8; w * h], w, h, 0, 0))
    }
}

fn session() -> Session {
    Session::new((100, 80))
}

fn base() -> Bitmap {
    Bitmap::from_rgb8(100, 80, &vec![128u8; 100 * 80 * 3])
}

fn raster() -> FakeRaster {
    FakeRaster
}

/// 拖一笔的快捷方式:按下、走几步(够容差)、松手。
fn drag_stroke(s: &mut Session, from: (f64, f64), to: (f64, f64)) {
    let b = base();
    s.press(from, 6.0, &mut raster());
    let steps = 8;
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        let moved = (at.0 - from.0).hypot(at.1 - from.1);
        s.drag_to(at, moved + 10.0);
    }
    s.release(&b);
}

#[test]
fn a_dragged_pen_stroke_lands_in_ink_and_ops() {
    let mut s = session();
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 10.0));
    assert!(!s.is_empty());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0), "墨水层上有墨");
    assert!(s.pending_scratch().is_none(), "画笔松手即定稿,没有活动图案");
}

#[test]
fn a_mere_click_draws_nothing() {
    let mut s = session();
    let b = base();
    s.press((10.0, 10.0), 6.0, &mut raster());
    s.drag_to((10.5, 10.5), 1.0);
    s.release(&b);
    assert!(s.is_empty(), "没走出容差的轻点不落笔");
}

#[test]
fn a_shape_stays_pending_after_release_until_finalized() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    assert!(s.pending_scratch().is_some(), "形状松手后还是活动图案");
    assert!(
        s.ink_layer().px.iter().all(|&p| p == 0),
        "活动图案还没进墨水层"
    );
    assert!(s.pending_scratch().is_some(), "活动图案有 scratch 预览");
    s.right_click();
    assert!(s.pending_scratch().is_none());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0), "定稿后进墨水层");
}

#[test]
fn starting_a_new_stroke_finalizes_the_pending_shape() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    assert!(s.pending_scratch().is_some());
    s.set_tool(Tool::Pen);
    drag_stroke(&mut s, (50.0, 50.0), (70.0, 50.0));
    assert!(s.pending_scratch().is_none(), "新的一笔开始,上一图案已定稿");
}

#[test]
fn dragging_the_body_moves_the_shape() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    // 按住本体(中心)拖到别处
    let b = base();
    s.press((25.0, 20.0), 6.0, &mut raster());
    s.drag_to((35.0, 30.0), 15.0);
    s.release(&b);
    let Some(Pending::Shape { ink, .. }) = s.pending() else {
        panic!("图案应该还在活动态");
    };
    let (x, y, _, _) = ink.bounds();
    assert!((x - 18.0).abs() < 2.5, "矩形跟着挪动:{x}");
    assert!((y - 18.0).abs() < 2.5, "矩形跟着挪动:{y}");
}

#[test]
fn dragging_a_corner_handle_resizes_the_shape() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    // 右下角手柄(2 号)往外拖
    let b = base();
    s.press((40.0, 30.0), 6.0, &mut raster());
    s.drag_to((50.0, 45.0), 18.0);
    s.release(&b);
    let Some(Pending::Shape { ink, .. }) = s.pending() else {
        panic!("图案应该还在活动态");
    };
    if let Ink::Rect { w, h, .. } = ink {
        assert!((w - 40.0).abs() < 2.0, "宽拉大了:{w}");
        assert!((h - 35.0).abs() < 2.0, "高拉大了:{h}");
    } else {
        panic!("还是矩形");
    }
}

#[test]
fn undo_drops_pending_first_then_ops_and_redo_walks_back() {
    let mut s = session();
    drag_stroke(&mut s, (5.0, 5.0), (20.0, 5.0));
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (30.0, 30.0), (50.0, 50.0));
    // 活动图案先撤
    assert!(s.undo());
    assert!(s.pending_scratch().is_none(), "撤销先吃掉活动图案");
    assert!(s.undo());
    assert!(s.ink_layer().px.iter().all(|&p| p == 0), "再撤销墨水也退了");
    assert!(!s.undo() || s.is_empty());
    // 重做走回来
    assert!(s.redo());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
}

#[test]
fn eraser_punches_holes_only_in_ink() {
    let mut s = session();
    drag_stroke(&mut s, (10.0, 40.0), (80.0, 40.0));
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
    s.set_tool(Tool::Eraser);
    drag_stroke(&mut s, (40.0, 40.0), (50.0, 40.0));
    // 中段被擦穿,两头还在
    let mid = s.ink_layer().px[40 * 100 + 45];
    assert_eq!(mid, 0, "擦过的地方墨水清零");
    let left = s.ink_layer().px[40 * 100 + 12];
    assert_ne!(left, 0, "没擦到的地方还在");
}

#[test]
fn undoing_an_erase_restores_the_ink() {
    let mut s = session();
    drag_stroke(&mut s, (10.0, 40.0), (80.0, 40.0));
    let before = s.ink_layer().px.clone();
    s.set_tool(Tool::Eraser);
    drag_stroke(&mut s, (40.0, 40.0), (50.0, 40.0));
    assert!(s.undo());
    assert_eq!(s.ink_layer().px, before, "撤销擦除,墨水按操作表重铺回原样");
}

#[test]
fn mosaic_creates_a_patch_without_touching_ink() {
    let mut s = session();
    s.set_tool(Tool::Mosaic);
    drag_stroke(&mut s, (10.0, 10.0), (30.0, 30.0));
    let patches: Vec<_> = s.patches().collect();
    assert_eq!(patches.len(), 1, "一块马赛克补丁");
    let (x, y, _) = patches[0];
    assert_eq!((x, y), (10, 10));
    assert!(s.ink_layer().px.iter().all(|&p| p == 0), "马赛克不进墨水层");
    assert!(s.undo(), "马赛克可以撤销");
    assert_eq!(s.patches().count(), 0);
}

#[test]
fn typing_text_rasterizes_the_pending_object() {
    let mut s = session();
    s.set_tool(Tool::Text);
    let b = base();
    s.press((20.0, 20.0), 6.0, &mut raster());
    assert!(s.text_editing());
    s.text_insert("你好", &mut raster());
    let Some(Pending::Text { ink, .. }) = s.pending() else {
        panic!("文字在活动态");
    };
    if let Ink::Text { w, h, .. } = ink {
        assert!(*w > 0 && *h > 0, "蒙版有了尺寸");
    } else {
        panic!("是文字");
    }
    let _ = b;
}

#[test]
fn multiline_text_caret_moves_across_lines() {
    let mut t = TextSession::new((0.0, 0.0));
    t.insert("ab");
    t.newline();
    t.insert("cd");
    assert_eq!(t.caret_line_col(), (1, 2));
    t.move_line(-1);
    assert_eq!(t.caret_line_col(), (0, 2), "上移一行,列保持(第一行也够长)");
    t.move_caret(-1);
    t.move_line(1);
    assert_eq!(t.caret_line_col(), (1, 1), "列尽量保持");
}

#[test]
fn escape_with_content_finalizes_text_and_empty_drops() {
    let mut s = session();
    s.set_tool(Tool::Text);
    s.press((20.0, 20.0), 6.0, &mut raster());
    // 空文字框:Esc 撤掉
    assert!(s.escape());
    assert!(s.pending_scratch().is_none());
    assert!(s.is_empty());
    // 有内容的:Esc 定稿留下
    s.press((20.0, 20.0), 6.0, &mut raster());
    s.text_insert("hi", &mut raster());
    assert!(s.escape());
    assert!(s.pending_scratch().is_none(), "定稿后不再活动");
    assert!(!s.is_empty(), "内容留下了");
}

#[test]
fn polyline_accumulates_clicks_and_enter_finishes() {
    let mut s = session();
    s.set_tool(Tool::Polyline);
    let b = base();
    for p in [(10.0, 10.0), (30.0, 10.0), (30.0, 30.0)] {
        s.press(p, 6.0, &mut raster());
        s.release(&b);
    }
    assert!(s.polyline_so_far().is_some(), "点串在 accumulating");
    assert!(s.ink_layer().px.iter().all(|&p| p == 0), "还没落墨");
    s.enter();
    assert!(s.polyline_so_far().is_none());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0), "收尾后落墨");
}

#[test]
fn dragging_with_polyline_tool_draws_a_single_line() {
    let mut s = session();
    s.set_tool(Tool::Polyline);
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 10.0));
    assert!(s.polyline_so_far().is_none(), "拖起来就不是折线点串");
    assert!(s.pending_scratch().is_some(), "是活动的直线");
}

#[test]
fn color_change_recolors_pending_but_keeps_its_alpha() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    s.pick_color(2);
    let Some(Pending::Shape { ink, .. }) = s.pending() else {
        panic!();
    };
    if let Ink::Rect { color, .. } = ink {
        assert_eq!(*color & 0x00FF_FFFF, COLORS[2] & 0x00FF_FFFF);
        assert_eq!(*color >> 24, 0xFF, "形状原本不透明,还是不透明");
    } else {
        panic!();
    }
}

#[test]
fn param_step_walks_the_width_ladder_and_reparams_pending() {
    let mut s = session();
    let w0 = s.width();
    s.param_step(1);
    assert!(s.width() > w0);
    s.param_step(-5);
    assert_eq!(s.width(), WIDTHS[0], "到底停住");
    s.set_tool(Tool::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    s.param_step(3);
    let Some(Pending::Shape { ink, .. }) = s.pending() else {
        panic!();
    };
    if let Ink::Rect { width, .. } = ink {
        assert_eq!(*width, s.width(), "活动形状跟着新粗细");
    } else {
        panic!();
    }
}

#[test]
fn marker_ink_is_translucent() {
    let mut s = session();
    s.set_tool(Tool::Marker);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 10.0));
    let alpha = s.ink_layer().px.iter().map(|p| p >> 24).max().unwrap_or(0);
    assert!(alpha > 50 && alpha < 200, "记号笔的墨是半透明:{alpha}");
}

#[test]
fn pressing_a_handle_of_a_line_moves_just_that_endpoint() {
    let mut s = session();
    s.set_tool(Tool::Line);
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 10.0));
    let b = base();
    // 按住终点(1 号手柄)拖走
    s.press((50.0, 10.0), 6.0, &mut raster());
    s.drag_to((50.0, 40.0), 32.0);
    s.release(&b);
    let Some(Pending::Shape { ink, .. }) = s.pending() else {
        panic!();
    };
    if let Ink::Line { from, to, .. } = ink {
        assert_eq!(*from, (10.0, 10.0), "起点没动");
        assert!((to.1 - 40.0).abs() < 1.0, "终点跟着走");
    } else {
        panic!();
    }
}

#[test]
fn tools_come_from_digit_keys_in_order() {
    assert_eq!(Tool::from_digit(1), Some(Tool::Pen));
    assert_eq!(Tool::from_digit(2), Some(Tool::Marker));
    assert_eq!(Tool::from_digit(5), Some(Tool::Polyline));
    assert_eq!(Tool::from_digit(9), Some(Tool::Text));
    assert_eq!(Tool::from_digit(0), Some(Tool::Eraser));
    assert_eq!(Tool::from_digit(10), None);
    assert!(Tool::Pen.uses_width());
    assert!(!Tool::Text.uses_width());
    assert!(!Tool::Mosaic.uses_width());
}

#[test]
fn cycling_colors_walks_the_palette_and_reports_the_index() {
    let mut s = session();
    assert_eq!(s.palette_index(), Some(0));
    assert_eq!(s.color(), COLORS[0]);
    s.cycle_color();
    assert_eq!(s.color(), COLORS[1]);
    for _ in 0..COLORS.len() {
        s.cycle_color();
    }
    assert_eq!(s.color(), COLORS[1], "到底回到开头再来");
}

#[test]
fn custom_color_replaces_palette_and_half_state_is_askable() {
    let mut s = session();
    s.set_custom_color(0xFF12_3456);
    assert_eq!(s.color(), 0xFF12_3456);
    assert_eq!(s.palette_index(), None, "自定义开着,调色板没有高亮格");
    assert_eq!(s.custom_color(), 0xFF12_3456);
    s.pick_color(3);
    assert_eq!(s.color(), COLORS[3], "点回调色板,自定义让位");
}

#[test]
fn ladder_rungs_are_reported_for_the_toolbar() {
    let s = session();
    assert_eq!(s.width_rungs().1, WIDTHS.len());
    assert_eq!(s.size_rungs().1, SIZES.len());
    assert_eq!(s.block_rungs().1, BLOCKS.len());
    assert_eq!(s.dims(), (100, 80));
    assert_eq!(s.tool(), Tool::Pen);
}

#[test]
fn can_undo_and_redo_track_the_session() {
    let mut s = session();
    assert!(!s.can_undo());
    assert!(!s.can_redo());
    drag_stroke(&mut s, (5.0, 5.0), (20.0, 5.0));
    assert!(s.can_undo());
    s.undo();
    assert!(s.can_redo());
}

#[test]
fn text_keys_edit_the_session_and_preedit_shows_in_mask() {
    let mut s = session();
    s.set_tool(Tool::Text);
    s.press((20.0, 20.0), 6.0, &mut raster());
    s.text_insert("abc", &mut raster());
    use super::gesture::TextKey;
    assert!(s.text_key(TextKey::Left, &mut raster()));
    assert!(s.text_key(TextKey::Backspace, &mut raster()));
    let Some(session) = s.text_session() else {
        panic!();
    };
    assert_eq!(session.text(), "ac", "退格删掉了光标前的 b");
    s.text_preedit("输");
    let Some(session) = s.text_session() else {
        panic!();
    };
    assert_eq!(session.preedit(), "输");
    assert_eq!(session.shown(), "a输c", "未定稿在光标处");
    // 录入中键盘是文字的,不是快捷键;光标键、Home/End、删除都走一遍
    assert!(s.text_key(TextKey::Home, &mut raster()));
    assert!(s.text_key(TextKey::End, &mut raster()));
    assert!(s.text_key(TextKey::Delete, &mut raster()));
    assert!(s.text_key(TextKey::Up, &mut raster()));
    assert!(s.text_key(TextKey::Down, &mut raster()));
    assert!(s.text_key(TextKey::Right, &mut raster()));
    assert!(s.text_key(TextKey::Enter, &mut raster()));
}

#[test]
fn handles_are_reported_for_the_pending_shape() {
    let mut s = session();
    s.set_tool(Tool::Rect);
    assert!(s.pending_handles().is_empty());
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    assert_eq!(s.pending_handles().len(), 8, "矩形四角四边八个手柄");
    s.right_click();
    assert!(s.pending_handles().is_empty(), "定稿后没有手柄");
}

#[test]
fn mosaic_rubber_band_is_visible_while_dragging() {
    let mut s = session();
    s.set_tool(Tool::Mosaic);
    let b = base();
    s.press((10.0, 10.0), 6.0, &mut raster());
    s.drag_to((30.0, 30.0), 30.0);
    assert!(s.mosaic_rubber_band().is_some(), "拖着的时候有橡皮筋");
    s.release(&b);
    assert!(s.mosaic_rubber_band().is_none(), "松手就没了");
}

#[test]
fn param_step_text_rerasterizes_pending_text() {
    let mut s = session();
    s.set_tool(Tool::Text);
    s.press((20.0, 20.0), 6.0, &mut raster());
    s.text_insert("ab", &mut raster());
    let size_before = match s.pending() {
        Some(Pending::Text {
            ink: Ink::Text { size, .. },
            ..
        }) => *size,
        _ => panic!(),
    };
    s.param_step_text(2, &mut raster());
    let size_after = match s.pending() {
        Some(Pending::Text {
            ink: Ink::Text { size, .. },
            ..
        }) => *size,
        _ => panic!(),
    };
    assert!(size_after > size_before, "字号梯子往上走,活动文字跟着变大");
}

#[test]
fn redoing_an_erase_punches_the_hole_again() {
    let mut s = session();
    drag_stroke(&mut s, (10.0, 40.0), (80.0, 40.0));
    s.set_tool(Tool::Eraser);
    drag_stroke(&mut s, (40.0, 40.0), (50.0, 40.0));
    assert!(s.undo());
    assert_ne!(s.ink_layer().px[40 * 100 + 45], 0, "撤销后墨水回来");
    assert!(s.redo());
    assert_eq!(s.ink_layer().px[40 * 100 + 45], 0, "重做又擦掉");
}

#[test]
fn stroke_preview_exists_while_drawing_but_nothing_is_in_ink_yet() {
    let mut s = session();
    let b = base();
    s.press((10.0, 10.0), 6.0, &mut raster());
    s.drag_to((30.0, 10.0), 25.0);
    assert!(s.pending_scratch().is_some(), "画笔输入途中有 scratch 预览");
    assert!(
        s.ink_layer().px.iter().all(|&p| p == 0),
        "松手前墨水层还是干净的"
    );
    s.release(&b);
    assert!(s.ink_layer().px.iter().any(|&p| p != 0), "松手落墨");
}

/// 画完一个形状没手动定稿（没右键、没画下一笔）就关闭：它是画面上看得见的图案，
/// 铺平必须把它带上——看得见的东西关闭时消失是丢用户的工作。
#[test]
fn flatten_commits_the_pending_shape() {
    let mut s = session();
    s.set_tool(Tool::Arrow);
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 50.0));
    assert!(s.pending_scratch().is_some(), "松手后箭头还是活动图案");
    let Some(flattened) = s.flatten() else {
        panic!("有活动图案的会话铺平不该是空的");
    };
    let (_, _, ink) = flattened.ink.expect("箭头是墨水，铺平该有墨水层");
    assert!(
        ink.px.iter().any(|&px| px >> 24 != 0),
        "活动箭头该被铺进墨水层，不该随关闭丢掉"
    );
}

/// 连了一半的折线（两个以上顶点）关闭时也算数：定稿收尾进成果。
#[test]
fn flatten_commits_an_unfinished_polyline() {
    let mut s = session();
    s.set_tool(Tool::Polyline);
    let b = base();
    for at in [(10.0, 10.0), (40.0, 10.0), (40.0, 40.0)] {
        s.press(at, 6.0, &mut raster());
        s.release(&b);
    }
    assert!(s.polyline_so_far().is_some(), "三个顶点在串里");
    let flattened = s.flatten().expect("折线该进铺平");
    let (_, _, ink) = flattened.ink.expect("折线是墨水");
    assert!(ink.px.iter().any(|&px| px >> 24 != 0), "折线该铺进墨水层");
}
