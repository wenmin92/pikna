use super::*;

/// 测试里的受控缩放：按发起格当前的倍率乘 `factor`（`zoom_steps` 的吸附步进不确定因子，
/// 要精确的倍数用 `zoom_absolute` 直接写目标——锁定时各格一致，乘因子与到同一目标等价）。
fn zoom_x(s: &mut Sideby, factor: f64, origin: usize, rel: (f64, f64), ps: &[Rect]) {
    let z = s.cells[origin].view.zoom * factor;
    s.zoom_absolute(z, origin, rel, ps);
}

fn area() -> Rect {
    Rect::of((1200.0, 800.0))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn same_view(a: &View, b: &View) -> bool {
    close(a.zoom, b.zoom) && close(a.ox, b.ox) && close(a.oy, b.oy)
}

/// 两格的视图在各自格子坐标里一致（zoom 相同、ox/oy 减去格子左上后相同）——
/// 跨格比 ox/oy 的绝对值没有意义：格子在窗口里的位置不同，对准了也是不同的数。
fn same_in_pane(a: &View, pa: &Rect, b: &View, pb: &Rect) -> bool {
    close(a.zoom, b.zoom) && close(a.ox - pa.x, b.ox - pb.x) && close(a.oy - pa.y, b.oy - pb.y)
}

#[test]
fn two_panes_split_left_and_right_with_one_gap() {
    let ps = panes(area(), 2, 1.0);
    assert_eq!(ps.len(), 2);
    // 左格贴着左边，右格贴着右边，中间正好一条 1px 缝
    assert_eq!(ps[0].x, 0.0);
    assert!(close(ps[1].x + ps[1].w, 1200.0));
    assert!(close(ps[1].x - (ps[0].x + ps[0].w), 1.0));
    // 两格一样宽（1200 能均分：各 599.5），高占满
    assert!(close(ps[0].w, ps[1].w));
    assert!(close(ps[0].h, 800.0) && close(ps[0].y, 0.0));
}

#[test]
fn three_columns_give_the_remainder_to_the_rightmost() {
    let ps = panes(area(), 3, 1.0);
    assert_eq!(ps.len(), 3);
    // (1200 - 2) / 3 = 399.666…：前两格这个宽，末格吃掉余数，右边正好顶到 1200
    assert!(close(ps[0].w, ps[1].w));
    assert!(close(ps[1].x - (ps[0].x + ps[0].w), 1.0));
    assert!(close(ps[2].x + ps[2].w, 1200.0));
    assert!(ps[2].w >= ps[0].w);
}

#[test]
fn four_panes_make_a_two_by_two_grid() {
    let ps = panes(area(), 4, 1.0);
    assert_eq!(ps.len(), 4);
    // 左上、右上、左下、右下；行间一条横缝
    assert!(close(ps[2].y - (ps[0].y + ps[0].h), 1.0));
    assert!(close(ps[1].x - (ps[0].x + ps[0].w), 1.0));
    assert!(close(ps[3].x + ps[3].w, 1200.0));
    assert!(close(ps[3].y + ps[3].h, 800.0));
    // 四格一样大
    assert!(close(ps[0].w, ps[3].w) && close(ps[0].h, ps[3].h));
}

fn arrived(count: usize) -> (Sideby, Vec<Rect>) {
    let mut s = Sideby::new(count);
    let ps = panes(area(), count, 1.0);
    for (i, pane) in ps.iter().enumerate() {
        s.arrive(i, (800.0, 600.0), *pane);
    }
    (s, ps)
}

#[test]
fn arrival_fits_and_centers_each_image() {
    let (s, ps) = arrived(2);
    for (cell, pane) in s.cells.iter().zip(&ps) {
        // 800x600 进 ~600x800 的格：宽顶满，高居中
        let zoom = cell.view.zoom;
        assert!(close(800.0 * zoom, pane.w));
        let h = 600.0 * zoom;
        assert!(close(cell.view.oy, pane.y + (pane.h - h) / 2.0));
        assert!(close(cell.view.ox, pane.x));
    }
}

#[test]
fn arrival_does_not_reset_a_view_that_already_has_an_image() {
    let (mut s, ps) = arrived(2);
    let before = s.cells[0].view;
    s.arrive(0, (800.0, 600.0), ps[0]);
    assert!(same_view(&s.cells[0].view, &before));
}

#[test]
fn locked_pan_moves_every_pane_by_the_same_delta() {
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    for (i, pane) in ps.iter().enumerate() {
        s.arrive(i, (2000.0, 1500.0), *pane);
    }
    // 先放大进去（适应态下有一轴正好顶满，平移会被钳掉——那是 View 本来的口径）
    zoom_x(&mut s, 2.0, 0, (0.5, 0.5), &ps);
    let before: Vec<View> = s.cells.iter().map(|c| c.view).collect();
    s.pan_by(30.0, -12.0, &ps);
    // 同尺寸同输入：两格在各自格子坐标里的视图完全一致，且确实挪了
    assert!(same_in_pane(
        &s.cells[0].view,
        &ps[0],
        &s.cells[1].view,
        &ps[1]
    ));
    assert!(!same_view(&s.cells[0].view, &before[0]));
}

#[test]
fn locked_zoom_keeps_same_sized_images_in_lockstep() {
    let ps = panes(area(), 2, 1.0);
    // 用 2000x1500 的大图做一组，保证缩放不被适应边界卡住
    let mut s2 = Sideby::new(2);
    for (i, pane) in ps.iter().enumerate() {
        s2.arrive(i, (2000.0, 1500.0), *pane);
    }
    zoom_x(&mut s2, 2.0, 0, (0.5, 0.5), &ps);
    assert!(same_in_pane(
        &s2.cells[0].view,
        &ps[0],
        &s2.cells[1].view,
        &ps[1]
    ));
    // 放大一倍：zoom 翻倍
    let z0 = fit_zoom((2000.0, 1500.0), (ps[0].w, ps[0].h));
    assert!(close(s2.cells[0].view.zoom, z0 * 2.0));
}

#[test]
fn locked_zoom_with_different_sized_images_multiplies_the_same_factor() {
    // 尺寸不同的图各自适应后倍率不同：输入层的缩放乘同一因子，相互的比例保住——
    // 到同一目标会把它们一下拉齐（那是“实际大小”这类绝对用法，不是滚轮该干的）
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    s.arrive(0, (2000.0, 1500.0), ps[0]);
    s.arrive(1, (400.0, 300.0), ps[1]);
    let z0 = s.cells[0].view.zoom;
    let z1 = s.cells[1].view.zoom;
    assert!(!close(z0, z1), "适应后倍率应当已经不同");
    s.zoom_steps(1.0, 1.25, 0, (0.5, 0.5), &ps);
    let r0 = s.cells[0].view.zoom / z0;
    let r1 = s.cells[1].view.zoom / z1;
    assert!(r0 > 1.0, "确实放大了");
    assert!(close(r0, r1), "因子漂移: {r0} vs {r1}");
}

#[test]
fn locked_zoom_anchors_at_the_same_relative_position_in_each_pane() {
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    for (i, pane) in ps.iter().enumerate() {
        s.arrive(i, (2000.0, 1500.0), *pane);
    }
    // 先放大到两轴都有平移余量（适应态下顶满的那条轴被 clamp 居中，锚点不变量不适用于它）
    zoom_x(&mut s, 2.0, 0, (0.5, 0.5), &ps);
    // 记住锚点（发起格的 (25%, 25%) 处，折算到各格）下的图像点
    let image_point = |s: &Sideby, i: usize| {
        let pane = ps[i];
        let anchor = (pane.x + 0.25 * pane.w, pane.y + 0.25 * pane.h);
        s.cells[i].view.to_image(anchor)
    };
    let before: Vec<(f64, f64)> = (0..2).map(|i| image_point(&s, i)).collect();
    zoom_x(&mut s, 1.5, 0, (0.25, 0.25), &ps);
    for (i, b) in before.iter().enumerate() {
        let after = image_point(&s, i);
        assert!(close(after.0, b.0) && close(after.1, b.1));
    }
}

#[test]
fn unlocked_zoom_moves_only_the_active_pane() {
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    for (i, pane) in ps.iter().enumerate() {
        s.arrive(i, (2000.0, 1500.0), *pane);
    }
    s.locked = false;
    s.active = 1;
    let before0 = s.cells[0].view;
    zoom_x(&mut s, 2.0, 1, (0.5, 0.5), &ps);
    assert!(same_view(&s.cells[0].view, &before0));
    assert!(!same_view(&s.cells[1].view, &before0));
}

#[test]
fn relocking_copies_the_zoom_and_aligns_the_same_detail() {
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    for (i, pane) in ps.iter().enumerate() {
        s.arrive(i, (2000.0, 1500.0), *pane);
    }
    // 解锁，把活跃格（0）放大并挪去看某个细节，另一格不动
    s.locked = false;
    s.active = 0;
    zoom_x(&mut s, 3.0, 0, (0.5, 0.5), &ps);
    s.pan_by(40.0, 25.0, &ps);
    // 重新锁定：另一格抄成一样的缩放，且视图完全对齐（同尺寸图）
    s.toggle_lock(&ps);
    assert!(s.locked);
    assert!(same_in_pane(
        &s.cells[0].view,
        &ps[0],
        &s.cells[1].view,
        &ps[1]
    ));
}

#[test]
fn relocking_aligns_by_image_proportion_across_different_sizes() {
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    s.arrive(0, (2000.0, 1500.0), ps[0]);
    s.arrive(1, (1000.0, 750.0), ps[1]); // 另一半尺寸、同比例
    s.locked = false;
    s.active = 0;
    zoom_x(&mut s, 4.0, 0, (0.5, 0.5), &ps);
    s.toggle_lock(&ps);
    // 缩放抄活跃格
    assert!(close(s.cells[1].view.zoom, s.cells[0].view.zoom));
    // 两格中心对着的图像点占各自图的比例相同
    let frac = |cell: &Cell, pane: &Rect| {
        let img = cell.img.unwrap();
        let pt = cell.view.to_image(pane.center());
        (pt.0 / img.0, pt.1 / img.1)
    };
    let f0 = frac(&s.cells[0], &ps[0]);
    let f1 = frac(&s.cells[1], &ps[1]);
    assert!(close(f0.0, f1.0) && close(f0.1, f1.1));
}

#[test]
fn unlocking_does_not_move_anything() {
    let (mut s, ps) = arrived(2);
    let before: Vec<View> = s.cells.iter().map(|c| c.view).collect();
    s.toggle_lock(&ps); // 解锁
    assert!(!s.locked);
    for (cell, old) in s.cells.iter().zip(&before) {
        assert!(same_view(&cell.view, old));
    }
}

#[test]
fn activate_at_follows_the_pointer_and_cycles() {
    let (mut s, ps) = arrived(2);
    assert_eq!(s.active, 0);
    assert!(s.activate_at((ps[1].x + 10.0, ps[1].y + 10.0), &ps));
    assert_eq!(s.active, 1);
    // 还在这格：没有变化
    assert!(!s.activate_at((ps[1].x + 20.0, ps[1].y + 20.0), &ps));
    // 缝上不算任何格
    let seam = ps[0].x + ps[0].w + 0.5;
    assert!(!s.activate_at((seam, 400.0), &ps));
    assert_eq!(s.active, 1);
    // 键盘循环
    s.cycle_active(1);
    assert_eq!(s.active, 0);
    s.cycle_active(-1);
    assert_eq!(s.active, 1);
}

#[test]
fn reclamp_keeps_small_images_centered_after_a_resize() {
    let (mut s, ps) = arrived(2);
    let _ = ps;
    // 窗口变矮一半：重新算格子，小图仍然居中
    let smaller = panes(Rect::of((1200.0, 400.0)), 2, 1.0);
    s.reclamp(&smaller);
    for (cell, pane) in s.cells.iter().zip(&smaller) {
        let img = cell.img.unwrap();
        let zoom = cell.view.zoom;
        // zoom 不动，位置重新钳进新格子
        let h = img.1 * zoom;
        if h <= pane.h {
            assert!(close(cell.view.oy, pane.y + (pane.h - h) / 2.0));
        }
    }
}

#[test]
fn count_is_clamped_to_two_through_four() {
    assert_eq!(Sideby::new(1).cells.len(), 2);
    assert_eq!(Sideby::new(4).cells.len(), 4);
    assert_eq!(Sideby::new(9).cells.len(), 4);
}

#[test]
fn pan_toward_moves_every_pane_when_locked() {
    let ps = panes(area(), 2, 1.0);
    let mut s = Sideby::new(2);
    for (i, pane) in ps.iter().enumerate() {
        s.arrive(i, (4000.0, 3000.0), *pane);
    }
    // 先放大进去：适应态横向正好顶满格子，那一轴的平移会被钳掉（View 本来的口径）
    zoom_x(&mut s, 2.0, 0, (0.5, 0.5), &ps);
    let before: Vec<View> = s.cells.iter().map(|c| c.view).collect();
    s.pan_toward(Side::Right, 0.5, &ps);
    for (cell, old) in s.cells.iter().zip(&before) {
        // 往右看：画面往左挪（ox 变小）
        assert!(cell.view.ox < old.ox);
    }
    assert!(same_in_pane(
        &s.cells[0].view,
        &ps[0],
        &s.cells[1].view,
        &ps[1]
    ));
}
