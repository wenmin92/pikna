use super::*;

fn bitmap(w: usize, h: usize) -> Bitmap {
    Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true)
}

// ───────────── 工具与参数 ─────────────

#[test]
fn digit_keys_select_tools_in_order() {
    assert_eq!(Tool::from_digit(1), Some(Tool::Pen));
    assert_eq!(Tool::from_digit(2), Some(Tool::Line));
    assert_eq!(Tool::from_digit(3), Some(Tool::Arrow));
    assert_eq!(Tool::from_digit(4), Some(Tool::Rectangle));
    assert_eq!(Tool::from_digit(5), Some(Tool::Ellipse));
    assert_eq!(Tool::from_digit(6), Some(Tool::Mosaic));
    assert_eq!(Tool::from_digit(7), Some(Tool::Text));
    assert_eq!(Tool::from_digit(0), None);
    assert_eq!(Tool::from_digit(8), None);
}

#[test]
fn color_cycles_through_all_six_and_wraps() {
    let mut mark = Marking::new();
    let first = mark.color();
    let mut seen = vec![first];
    for _ in 0..5 {
        mark.cycle_color();
        seen.push(mark.color());
    }
    // 六个颜色互不相同
    for (i, a) in seen.iter().enumerate() {
        assert!(!seen[..i].contains(a), "颜色重复：{a:#x}");
    }
    mark.cycle_color();
    assert_eq!(mark.color(), first, "转完一圈回到第一个");
}

#[test]
fn width_steps_along_the_ladder_and_stops_at_both_ends() {
    let mut mark = Marking::new();
    assert_eq!(mark.width(), 4);
    mark.width_step(1);
    assert_eq!(mark.width(), 6);
    mark.width_step(-2);
    assert_eq!(mark.width(), 3);
    for _ in 0..20 {
        mark.width_step(1);
    }
    assert_eq!(mark.width(), 64, "到头停住");
    for _ in 0..20 {
        mark.width_step(-1);
    }
    assert_eq!(mark.width(), 1, "另一头也停住");
}

// ───────────── 一笔的构造 ─────────────

#[test]
fn pen_collects_dragged_points() {
    let mut mark = Marking::new();
    mark.begin((10.0, 10.0));
    mark.extend((12.0, 11.0), 99.0);
    mark.extend((12.0, 11.0), 99.0); // 重合的点不记
    mark.extend((15.0, 14.0), 99.0);
    let ann = mark.finish((100, 100)).expect("画笔落图");
    let Annotation::Pen {
        points,
        width,
        color,
    } = ann
    else {
        panic!("应当是画笔：{ann:?}");
    };
    assert_eq!(points, vec![(10.0, 10.0), (12.0, 11.0), (15.0, 14.0)]);
    assert_eq!(width, 4);
    assert_eq!(color, COLORS[0]);
}

#[test]
fn line_uses_anchor_and_release_point() {
    let mut mark = Marking::new();
    mark.tool = Tool::Line;
    mark.begin((1.0, 2.0));
    mark.extend((5.0, 6.0), 99.0);
    mark.extend((7.0, 8.0), 99.0);
    let ann = mark.finish((100, 100)).expect("直线落图");
    assert_eq!(
        ann,
        Annotation::Line {
            from: (1.0, 2.0),
            to: (7.0, 8.0),
            width: 4,
            color: COLORS[0],
        }
    );
}

#[test]
fn rectangle_normalizes_drag_direction() {
    let mut mark = Marking::new();
    mark.tool = Tool::Rectangle;
    // 从右下往左上拖，出来的仍是从左上起的宽高
    mark.begin((20.0, 30.0));
    mark.extend((10.0, 15.0), 99.0);
    let ann = mark.finish((100, 100)).expect("矩形落图");
    let Annotation::Rectangle { x, y, w, h, .. } = ann else {
        panic!("应当是矩形：{ann:?}");
    };
    assert_eq!((x, y), (10.0, 15.0));
    assert_eq!((w, h), (11.0, 16.0), "宽高含两个端点所在的像素");
}

#[test]
fn mosaic_outside_image_produces_nothing() {
    let mut mark = Marking::new();
    mark.tool = Tool::Mosaic;
    mark.begin((-50.0, -50.0));
    mark.extend((-10.0, -10.0), 99.0);
    assert_eq!(mark.finish((100, 100)), None, "完全在图外");
    assert!(mark.stroke().is_none(), "不管出没出产物，这笔都结束了");
}

#[test]
fn mosaic_partly_outside_clips_to_image() {
    let mut mark = Marking::new();
    mark.tool = Tool::Mosaic;
    mark.begin((-5.0, 10.0));
    mark.extend((20.0, 30.0), 99.0);
    let ann = mark.finish((100, 100)).expect("部分越界裁进图里");
    let Annotation::Mosaic { x, y, w, h, block } = ann else {
        panic!("应当是马赛克：{ann:?}");
    };
    assert_eq!((x, y), (0, 10));
    assert_eq!(block, 12);
    assert!(x + w <= 100 && y + h <= 100);
}

#[test]
fn stroke_ends_even_when_nothing_comes_out() {
    let mut mark = Marking::new();
    mark.begin((0.0, 0.0));
    assert!(mark.stroke().is_some());
    mark.tool = Tool::Mosaic; // 画到一半换工具：类型对不上
    assert_eq!(mark.finish((100, 100)), None);
    assert!(mark.stroke().is_none());
}

#[test]
fn discard_drops_the_stroke() {
    let mut mark = Marking::new();
    mark.begin((1.0, 1.0));
    mark.discard();
    assert!(mark.stroke().is_none());
    assert_eq!(mark.finish((100, 100)), None);
}

#[test]
fn params_read_at_release_time() {
    // 落笔之后改颜色与粗细，画出来的按松手那一刻的参数
    let mut mark = Marking::new();
    mark.begin((0.0, 0.0));
    mark.extend((9.0, 9.0), 99.0);
    mark.cycle_color();
    mark.width_step(1);
    let ann = mark.finish((100, 100)).expect("画笔落图");
    let Annotation::Pen { width, color, .. } = ann else {
        panic!();
    };
    assert_eq!(color, COLORS[1]);
    assert_eq!(width, 6);
}

// ───────────── 撤销栈 ─────────────

#[test]
fn undo_restores_snapshots_in_reverse_order() {
    let mut undo = Undo::new();
    let v0 = bitmap(2, 2);
    let v1 = bitmap(4, 4);
    undo.push(v0.clone());
    // 第一步撤销：交出 v1（现在的图），拿回 v0
    let back = undo.undo(v1.clone()).expect("可撤销");
    assert_eq!(back.w, 2);
    assert!(!undo.can_undo());
    // 重做：交出 v0，拿回 v1
    let fwd = undo.redo(back).expect("可重做");
    assert_eq!(fwd.w, 4);
    assert!(!undo.can_redo());
}

#[test]
fn new_change_clears_redo_side() {
    let mut undo = Undo::new();
    undo.push(bitmap(2, 2));
    undo.undo(bitmap(4, 4));
    assert!(undo.can_redo());
    undo.push(bitmap(6, 6));
    assert!(!undo.can_redo(), "新变更清空重做");
}

#[test]
fn depth_cap_drops_oldest() {
    let mut undo = Undo::new();
    for i in 1..=10usize {
        undo.push(bitmap(i, 1));
    }
    // 深度上限 8：最早的 1×1 与 2×1 被丢掉，最旧剩 3×1
    let mut size = bitmap(99, 1);
    let mut sizes = Vec::new();
    while let Some(back) = undo.undo(size) {
        sizes.push(back.w);
        size = bitmap(0, 0); // 占位，不再关心
    }
    assert_eq!(sizes.len(), 8);
    assert_eq!(*sizes.last().unwrap(), 3, "最旧剩第三步");
}

#[test]
fn byte_cap_drops_oldest_but_keeps_the_fresh_one() {
    let mut undo = Undo::new();
    // 128 MiB 上限：2 MiB 一张（512×1024×4）的图压 64 张到顶，再压就丢最旧的
    let small = || bitmap(512, 1024);
    for _ in 0..64 {
        undo.push(small());
    }
    assert!(undo.can_undo());
    let before = undo.past.len();
    undo.push(small());
    assert_eq!(undo.past.len(), before, "到顶后压一张丢一张");
    // 单张自己就超上限的（200 MiB）：也留住，这步变更得能撤销
    let mut undo = Undo::new();
    undo.push(bitmap(5120, 10240));
    assert!(undo.can_undo(), "单张超上限的也留住");
}

#[test]
fn undo_nothing_when_empty() {
    let mut undo = Undo::new();
    assert!(undo.undo(bitmap(2, 2)).is_none());
    assert!(undo.redo(bitmap(2, 2)).is_none());
}

#[test]
fn block_steps_along_the_ladder_and_the_mosaic_finish_uses_it() {
    let mut mark = Marking::new();
    assert_eq!(mark.block(), 12, "默认与标注面板一致");
    mark.block_step(1);
    assert_eq!(mark.block(), 16);
    mark.block_step(-2);
    assert_eq!(mark.block(), 8);
    for _ in 0..20 {
        mark.block_step(1);
    }
    assert_eq!(mark.block(), 128, "到头顶住（与标注面板的上限一致）");
    for _ in 0..20 {
        mark.block_step(-1);
    }
    assert_eq!(mark.block(), 2, "另一头也顶住");

    // 块大小进得了落成的一笔
    let mut mark = Marking::new();
    mark.tool = Tool::Mosaic;
    mark.block_step(2); // 12 → 24
    mark.begin((4.0, 4.0));
    mark.extend((40.0, 40.0), 99.0);
    let ann = mark.finish((100, 100)).expect("马赛克落图");
    let Annotation::Mosaic { block, .. } = ann else {
        panic!("应当是马赛克：{ann:?}");
    };
    assert_eq!(block, 24);
}

#[test]
fn param_step_picks_the_ladder_by_tool() {
    // 其余工具：走的是粗细梯子
    let mut mark = Marking::new();
    mark.param_step(1);
    assert_eq!(mark.width(), 6, "画笔走的是粗细");
    assert_eq!(mark.block(), 12, "块不动");
    // 马赛克没有粗细一说：同一对键给它走块大小
    mark.tool = Tool::Mosaic;
    mark.param_step(1);
    assert_eq!(mark.block(), 16, "马赛克走的是块");
    assert_eq!(mark.width(), 6, "粗细不动");
    // 换回去记忆还在
    mark.tool = Tool::Pen;
    mark.param_step(-1);
    assert_eq!(mark.width(), 4);
}

// ───────────── 点击容差 ─────────────

#[test]
fn a_light_click_leaves_no_stroke_behind() {
    // 按下就松手（或挪动没走出容差）：什么也画不出，与主窗口“点一下不落笔”一致
    for moved in [0.0, 1.5, 3.0] {
        let mut mark = Marking::new();
        mark.tool = Tool::Line;
        mark.begin((10.0, 10.0));
        mark.extend((14.0, 14.0), moved);
        assert!(!mark.live(), "moved={moved} 不该活");
        assert!(mark.finish((100, 100)).is_none(), "moved={moved} 不该落笔");
        assert!(mark.stroke().is_none(), "笔已经结束");
    }
}

#[test]
fn crossing_the_slop_brings_the_stroke_to_life_and_drops_the_micro_points() {
    let mut mark = Marking::new();
    mark.begin((10.0, 10.0));
    // 容差内的微动：一个点也不记（画笔串里只有按下那一点）
    mark.extend((10.5, 10.5), 2.0);
    assert!(!mark.live());
    // 跨过容差这一刻活过来，当前的点记进去
    mark.extend((12.0, 12.0), 3.5);
    assert!(mark.live());
    mark.extend((20.0, 20.0), 12.0);
    let ann = mark.finish((100, 100)).expect("活了就该落笔");
    let Annotation::Pen { points, .. } = ann else {
        panic!("应当是画笔：{ann:?}");
    };
    assert_eq!(
        points,
        vec![(10.0, 10.0), (12.0, 12.0), (20.0, 20.0)],
        "锚点在落笔时记下，微动不记，跨过容差后的点都在"
    );
}

#[test]
fn a_stroke_left_half_drawn_is_discarded_with_its_liveness() {
    let mut mark = Marking::new();
    mark.begin((10.0, 10.0));
    mark.extend((20.0, 20.0), 99.0);
    assert!(mark.live());
    mark.discard();
    assert!(!mark.live(), "丢掉一笔，活过的状态也跟着走");
    // 再画新的一笔不受旧的影响
    mark.begin((5.0, 5.0));
    assert!(!mark.live());
    assert!(mark.finish((100, 100)).is_none());
}

#[test]
fn digit_seven_is_text_and_the_ladder_follows_the_tool() {
    assert_eq!(Tool::from_digit(7), Some(Tool::Text));
    assert_eq!(Tool::from_digit(8), None);
    let mut mark = Marking::new();
    mark.tool = Tool::Text;
    let before = mark.size();
    mark.param_step(1);
    assert!(mark.size() > before, "文字工具下 [ ] 走字号梯子");
    // 到底停住不出界
    for _ in 0..20 {
        mark.param_step(1);
    }
    let top = mark.size();
    mark.param_step(1);
    assert_eq!(mark.size(), top);
}

#[test]
fn a_text_session_edits_by_characters_not_bytes() {
    let mut s = TextSession::new((10.0, 20.0));
    assert!(s.empty());
    s.insert("你好");
    s.insert("ab");
    assert_eq!(s.text(), "你好ab");
    assert!(!s.empty());
    // 光标在末尾：退格删最后一个字符
    s.backspace();
    assert_eq!(s.text(), "你好a");
    // 左移两格再删：删的是「好」——按字符不是字节
    s.move_caret(-1);
    s.backspace();
    assert_eq!(s.text(), "你a");
    // 移到最前插入
    s.caret_to_end(false);
    s.insert("前");
    assert_eq!(s.text(), "前你a");
    s.caret_to_end(true);
    s.insert("尾");
    assert_eq!(s.text(), "前你a尾");
    // 前向删除：末尾无字可删，正文不动
    s.delete();
    assert_eq!(s.text(), "前你a尾");
    // 挪到中间删后一个字符
    s.caret_to_end(false);
    s.delete();
    assert_eq!(s.text(), "你a尾");
}

#[test]
fn preedit_shows_where_it_will_land_but_is_not_text() {
    let mut s = TextSession::new((0.0, 0.0));
    s.insert("ab");
    s.move_caret(-1);
    s.set_preedit("拼");
    assert_eq!(s.text(), "ab", "未定稿不是正文");
    assert_eq!(s.shown(), "a拼b", "未定稿显示在光标处");
    assert_eq!(s.caret_before(), "a拼", "光标线画在未定稿之后");
    // 定稿：清空未定稿、写进正文
    s.set_preedit("");
    s.insert("拼");
    assert_eq!(s.text(), "a拼b");
}
