use std::sync::Arc;

use pikna_raster::Bitmap;

use super::*;
use crate::ui::theme::DARK;

/// 字号 14、一行字高 18、缩略图最长边 96、显示名字时的尺寸：
/// 框 2、留空 3、格 102、名字段 22（18 + 4）、间隙 10、留白 14、底栏 33。
fn lay() -> Lay {
    Lay::new(96, 14, 18, true)
}

/// 窗口 `w`×`h`、`count` 张、滚动量 `top` 时的排法。
fn grid(count: usize, (w, h): (i32, i32), top: i64) -> Grid {
    Grid::new(lay(), count, (w, h), top)
}

#[test]
fn the_sizes_follow_the_font_and_the_names_setting() {
    let l = lay();
    assert_eq!((l.side, l.cell, l.frame), (96, 102, 2));
    assert_eq!(
        (l.gap, l.pad, l.label, l.footer, l.radius),
        (10, 14, 22, 33, 4)
    );
    assert_eq!((l.row(), l.row_pitch(), l.col_pitch()), (124, 134, 112));
    // 不显示名字：一格就是缩略图框
    let bare = Lay::new(96, 14, 18, false);
    assert_eq!(bare.label, 0);
    assert_eq!(bare.row(), bare.cell);
    // 字越大，留白、间隙、底栏跟着变大
    let big = Lay::new(96, 24, 30, true);
    assert!(big.gap > l.gap && big.pad > l.pad && big.footer > l.footer);
    // 字号小到离谱也有最小的留白，框不会消失
    let tiny = Lay::new(96, 1, 1, true);
    assert!(tiny.gap >= 6 && tiny.pad >= 8 && tiny.frame >= 2 && tiny.footer > 1);
}

#[test]
fn absurd_sizes_do_not_overflow() {
    let huge = Lay::new(usize::MAX, u32::MAX / 4, i32::MAX, true);
    let g = Grid::new(huge, 5, (i32::MAX, i32::MAX), i64::MAX);
    assert!(g.cols >= 1);
    // 都在能做加减的范围里，调用也不会越界或除零
    let _ = (
        g.visible(),
        g.wanted(),
        g.hit((0, 0)),
        g.pos(4),
        g.page_rows(),
    );
    let _ = (g.reveal(4), g.centered(4), g.scrolled(i64::MAX));
}

#[test]
fn a_row_holds_as_many_cells_as_fit_and_the_wall_is_centered() {
    let l = lay();
    // 800 宽：两边各留 14，放得下 (800 - 28 + 10) / 112 = 6 格
    assert_eq!(l.cols(800), 6);
    let x0 = l.x0(6, 800);
    assert_eq!(x0, (800 - (6 * 112 - 10)) / 2);
    // 左右留白一样（相差不超过取整的 1 像素）
    let right = 800 - (x0 + 6 * 112 - 10);
    assert!((right - x0).abs() <= 1, "{x0} {right}");
    // 刚好多出一格的宽度就多一列，差一像素就少一列
    let exactly = 2 * l.pad - l.gap + 7 * l.col_pitch();
    assert_eq!(l.cols(exactly), 7);
    assert_eq!(l.cols(exactly - 1), 6);
}

#[test]
fn a_window_narrower_than_one_cell_still_has_a_column() {
    let l = lay();
    for width in [0, 1, 50, 102] {
        assert_eq!(l.cols(width), 1, "宽 {width}");
    }
    // 窄得放不下的一列居中，左边沿落在窗口外一点，不报错
    assert!(l.x0(1, 50) < 0);
}

#[test]
fn the_content_is_as_tall_as_its_rows_and_margins() {
    let l = lay();
    assert_eq!(l.content(0, 6), 0, "一张也没有，没有内容");
    assert_eq!(l.content(1, 6), 2 * 14 + 124, "一行：上下留白加一格");
    assert_eq!(l.content(6, 6), l.content(1, 6), "刚好一行");
    assert_eq!(l.content(7, 6), 2 * 14 + 2 * 134 - 10, "第七张另起一行");
    assert_eq!(l.content(20, 6), 2 * 14 + 4 * 134 - 10);
    // 列数为 0 当作 1，不除零
    assert_eq!(l.content(3, 0), l.content(3, 1));
}

#[test]
fn the_scroll_stays_inside_the_content() {
    // 20 张、每行 6 格 = 4 行，内容高 554；窗口高 400，排缩略图的那块 367
    let g = grid(20, (800, 400), 0);
    assert_eq!((g.cols, g.view_h, g.max_top()), (6, 367, 554 - 367));
    // 超出的滚动量夹回去
    assert_eq!(grid(20, (800, 400), 10_000).top, 187);
    assert_eq!(grid(20, (800, 400), -50).top, 0);
    // 内容放得下就滚不动
    let fits = grid(20, (800, 800), 123);
    assert_eq!((fits.max_top(), fits.top), (0, 0));
    // 在滚动量上加减也夹在范围里
    assert_eq!(g.scrolled(100), 100);
    assert_eq!(g.scrolled(-100), 0);
    assert_eq!(g.scrolled(1_000_000), 187);
    assert_eq!(g.scrolled(i64::MIN), 0);
}

#[test]
fn positions_follow_the_column_the_row_and_the_scroll() {
    let g = grid(40, (800, 400), 0);
    let x0 = g.x0;
    assert_eq!(g.pos(0), (x0, 14));
    assert_eq!(g.pos(5), (x0 + 5 * 112, 14));
    assert_eq!(g.pos(6), (x0, 14 + 134), "第七张在第二行第一列");
    assert_eq!(g.pos(13), (x0 + 112, 14 + 2 * 134));
    let scrolled = grid(40, (800, 400), 100);
    assert_eq!(scrolled.pos(6), (x0, 14 + 134 - 100));
}

#[test]
fn only_the_rows_that_touch_the_window_are_visible() {
    // 窗口高 600，排缩略图的那块 567：第 r 行上沿在 14 + 134r，第 0..=4 行在里面
    let g = grid(100, (800, 600), 0);
    assert_eq!(g.visible_rows(), 0..5);
    assert_eq!(g.visible(), 0..30);
    // 滚过两行：第 0 行整个出去了，第 1 行还露着 4 像素
    let g = grid(100, (800, 600), 268);
    assert_eq!(g.visible_rows(), 1..7);
    assert_eq!(g.visible(), 6..42);
    // 一行的下沿正好碰到窗口上沿：不算在里面；多滚 1 像素以内才算
    assert_eq!(grid(100, (800, 600), 138).visible_rows().start, 1);
    assert_eq!(grid(100, (800, 600), 137).visible_rows().start, 0);
    // 一行的上沿正好碰到排缩略图那块的下沿：不算；少 1 像素算
    assert_eq!(grid(100, (800, 600), 117).visible_rows().end, 5);
    assert_eq!(grid(100, (800, 600), 118).visible_rows().end, 6);
    // 末尾不满一行：只到最后一张
    let last = grid(20, (800, 600), 0);
    assert_eq!(last.visible(), 0..20);
}

#[test]
fn nothing_is_visible_without_pictures_or_without_room() {
    assert_eq!(grid(0, (800, 600), 0).visible(), 0..0);
    assert_eq!(grid(0, (800, 600), 0).wanted(), Vec::<usize>::new());
    // 窗口矮得只剩底栏
    let flat = grid(10, (800, 30), 0);
    assert_eq!(flat.view_h, 0);
    assert_eq!(flat.visible(), 0..0);
    assert_eq!(flat.hit((100, 0)), None);
}

#[test]
fn a_click_lands_on_the_cell_under_it_and_the_gaps_go_to_the_nearer_one() {
    let g = grid(40, (800, 400), 0);
    let (x0, y0) = g.pos(0);
    // 每一格的中心点中的就是它
    for i in [0, 1, 5, 6, 11] {
        let (x, y) = g.pos(i);
        assert_eq!(g.hit((x + 51, y + 51)), Some(i), "第 {i} 张的中心");
        // 名字那一段也属于这一格
        assert_eq!(g.hit((x + 51, y + 110)), Some(i), "第 {i} 张的名字");
    }
    // 两列之间 10 像素的空隙：前 5 像素算左边那格，后 5 像素算右边那格
    let right = x0 + 102;
    assert_eq!(g.hit((right + 4, y0 + 10)), Some(0));
    assert_eq!(g.hit((right + 5, y0 + 10)), Some(1));
    // 两行之间同理
    let below = y0 + 124;
    assert_eq!(g.hit((x0 + 10, below + 4)), Some(0));
    assert_eq!(g.hit((x0 + 10, below + 5)), Some(6));
    // 整面墙四周的留白不算
    assert_eq!(g.hit((x0 - 6, y0 + 10)), None);
    assert_eq!(g.hit((x0 + 6 * 112 - 10 + 5, y0 + 10)), None);
    assert_eq!(g.hit((x0 + 10, y0 - 10)), None);
    // 窗口外与底栏不算
    assert_eq!(g.hit((-1, 50)), None);
    assert_eq!(g.hit((x0 + 10, -1)), None);
    assert_eq!(g.hit((x0 + 10, g.view_h)), None, "底栏");
    assert_eq!(g.hit((x0 + 10, 399)), None, "底栏");
}

#[test]
fn clicks_past_the_last_picture_hit_nothing() {
    // 7 张：第二行只有一格
    let g = grid(7, (800, 600), 0);
    let (x, y) = g.pos(6);
    assert_eq!(g.hit((x + 10, y + 10)), Some(6));
    let (x, y) = g.pos(7);
    assert_eq!(g.hit((x + 10, y + 10)), None, "第二行的第二格是空的");
}

#[test]
fn a_click_on_a_scrolled_wall_hits_what_is_drawn_there() {
    let g = grid(100, (800, 400), 500);
    for i in g.visible() {
        let (x, y) = g.pos(i);
        // 只试能看到中心的格子
        let (cx, cy) = (x + 51, y + 51);
        if cy >= 0 && cy < g.view_h {
            assert_eq!(g.hit((cx, cy)), Some(i), "第 {i} 张");
        }
    }
}

#[test]
fn revealing_scrolls_just_enough() {
    // 100 张、每行 6 格，窗口高 400（排缩略图的那块 367，一行 124 加留白 14 能放下）
    let g = grid(100, (800, 400), 0);
    // 已经完全在里面：不动
    assert_eq!(g.reveal(0), 0);
    assert_eq!(g.reveal(5), 0);
    assert_eq!(g.reveal(6), 0, "第二行也在里面");
    // 第三行（序号 12）下沿在 14 + 2·134 + 124 = 406，留白 14 要贴着窗口下沿：滚 406 + 14 - 367
    assert_eq!(g.reveal(12), 406 + 14 - 367);
    // 滚下去之后再往上：露出上面一行，刚好上沿离窗口顶 14
    let down = grid(100, (800, 400), 500);
    let up = down.reveal(0);
    assert_eq!(up, 0);
    // 第六行（序号 30）整行都在窗口里：不动
    assert_eq!(down.reveal(30), 500);
    // 第四行（序号 18）的上沿在窗口上面：滚到它的上沿离窗口顶刚好一个留白
    assert_eq!(down.reveal(18), 3 * 134);
}

#[test]
fn revealing_the_last_row_stops_at_the_end_of_the_content() {
    let g = grid(100, (800, 400), 0);
    let max = g.max_top();
    assert_eq!(g.reveal(99), max);
    assert_eq!(g.reveal(10_000), max, "序号越界当作最后一张");
}

#[test]
fn a_window_too_short_for_a_row_keeps_the_top_of_the_row_in_view() {
    // 窗口高 100：排缩略图的那块 67，放不下一行（124）
    let g = grid(100, (800, 100), 0);
    assert_eq!(g.view_h, 67);
    // 第二行：上沿优先，离窗口顶 14
    assert_eq!(g.reveal(6), 134);
}

#[test]
fn centering_puts_the_row_in_the_middle_and_stops_at_the_ends() {
    let g = grid(100, (800, 400), 0);
    // 第六行（序号 30）的中心在内容坐标 14 + 5·134 + 62，放到 367 的一半处
    assert_eq!(g.centered(30), 14 + 5 * 134 + 62 - 183);
    // 第一行靠到顶：不为居中留空
    assert_eq!(g.centered(0), 0);
    // 最后几行靠到底
    assert_eq!(g.centered(99), g.max_top());
}

#[test]
fn anchoring_puts_the_row_back_at_the_height_it_had() {
    // 100 张、每行 6 格、窗口高 400：滚过三行之后，第 5 行（序号 24）的上沿在窗口里 14 + 4·134 - 402
    let before = grid(100, (800, 400), 3 * 134);
    let (_, y) = before.pos(24);
    assert_eq!(y, 14 + 4 * 134 - 3 * 134);
    // 同一面墙：回到同一个滚动量
    assert_eq!(before.anchored(24, y), 3 * 134);
    // 换成大一号的格子再排：那一张所在行的上沿还落在原来的高度
    let bigger = Grid::new(Lay::new(160, 14, 18, true), 100, (800, 400), 0);
    let top = bigger.anchored(24, y);
    let after = Grid::new(bigger.lay, 100, (800, 400), top);
    assert_eq!(after.pos(24).1, y, "上沿没动");
    // 窗口外的高度也行：只要夹得进能滚的范围
    assert_eq!(bigger.anchored(24, -50), bigger.row_span(24).0 + 50);
}

#[test]
fn anchoring_stops_at_the_ends_of_the_wall() {
    let g = grid(100, (800, 400), 0);
    // 想让第一行落在比留白更低的地方：墙不能往下拉，停在最上面
    assert_eq!(g.anchored(0, 200), 0);
    // 想让最后一行落在窗口最上面：墙到底了，停在能滚的最大处
    assert_eq!(g.anchored(99, 0), g.max_top());
    assert_eq!(g.anchored(10_000, 0), g.max_top(), "序号越界当作最后一张");
    // 一张也没有：哪儿也不去
    assert_eq!(grid(0, (800, 400), 0).anchored(0, 30), 0);
}

#[test]
fn a_page_is_as_many_whole_rows_as_the_window_holds() {
    // 排缩略图那块 567：(567 - 28 + 10) / 134 = 4 行
    assert_eq!(grid(100, (800, 600), 0).page_rows(), 4);
    // 小窗至少一行
    assert_eq!(grid(100, (800, 120), 0).page_rows(), 1);
    assert_eq!(grid(100, (800, 0), 0).page_rows(), 1);
}

#[test]
fn the_wanted_list_goes_visible_first_then_below_then_above() {
    // 窗口高 400，滚过三行：第 2 行只露着 4 像素的边，第 2..6 行都算看得见
    let g = grid(100, (800, 400), 3 * 134);
    assert_eq!(g.visible_rows(), 2..6);
    let wanted = g.wanted();
    // 看得见的 4 行不到上下各备的下限（2 行）的两倍：各再备 2 行
    let visible: Vec<usize> = (12..36).collect();
    let below: Vec<usize> = (36..48).collect();
    let above: Vec<usize> = (0..12).rev().collect();
    assert_eq!(
        wanted,
        [visible, below, above].concat(),
        "先看得见的（阅读顺序），再往下备，最后往上备（离得近的先）"
    );
    // 没有重复，也没有越界
    let mut sorted = wanted.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), wanted.len());
    assert!(wanted.iter().all(|&i| i < 100));
}

#[test]
fn the_wanted_list_stops_at_both_ends_of_the_folder() {
    let top = grid(20, (800, 400), 0);
    let wanted = top.wanted();
    assert_eq!(wanted.len(), 20, "一共才 20 张，全备");
    assert_eq!(wanted[0], 0);
    let bottom = grid(20, (800, 400), 10_000);
    assert_eq!(bottom.wanted().len(), 20);
}

#[test]
fn arrows_move_one_cell_or_one_row() {
    // 20 张、每行 6 格：第 3 行只有 2 张（序号 18、19）
    let at = |from, mv| step(20, 6, 3, from, mv);
    assert_eq!(at(7, Move::Left), 6);
    assert_eq!(at(7, Move::Right), 8);
    assert_eq!(at(7, Move::Up), 1);
    assert_eq!(at(7, Move::Down), 13);
    // 一行的头尾不换行
    assert_eq!(
        at(6, Move::Left),
        5,
        "左边没有了就退到上一行的末尾（序号连着）"
    );
    assert_eq!(at(0, Move::Left), 0);
    assert_eq!(at(19, Move::Right), 19);
    // 第一行再往上：不动
    assert_eq!(at(3, Move::Up), 3);
}

#[test]
fn going_down_into_a_short_last_row_lands_on_the_last_picture() {
    // 序号 14 在第三行第三列；下面一行只有两格，没有第三列：落到最后一张（19）
    assert_eq!(step(20, 6, 3, 14, Move::Down), 19);
    // 下面有格子的列正常下去
    assert_eq!(step(20, 6, 3, 12, Move::Down), 18);
    // 已经在最后一行：再往下不动
    assert_eq!(step(20, 6, 3, 19, Move::Down), 19);
    assert_eq!(step(20, 6, 3, 18, Move::Down), 18);
}

#[test]
fn pages_keep_the_column_and_stop_at_the_ends() {
    // 一页 2 行
    let at = |from, mv| step(100, 6, 2, from, mv);
    assert_eq!(at(14, Move::PageDown), 26);
    assert_eq!(at(14, Move::PageUp), 2);
    // 不够一页：到顶（保持列）或到底（保持列，最后一行不满时落到最后一张）
    assert_eq!(
        at(8, Move::PageUp),
        2,
        "第 1 行往上只有 1 行，到第 0 行，同列"
    );
    assert_eq!(at(2, Move::PageUp), 2, "已经在第一行");
    assert_eq!(
        at(98, Move::PageDown),
        98,
        "已经在最后一行：同一列就是它自己"
    );
    assert_eq!(
        at(92, Move::PageDown),
        98,
        "最后一行是 96..=99，同一列（第三列）是 98"
    );
    let at = |from, mv| step(20, 6, 2, from, mv);
    assert_eq!(
        at(10, Move::PageDown),
        19,
        "最后一行只有 18、19，第五列没有：落到最后一张"
    );
}

#[test]
fn home_and_end_go_to_the_first_and_the_last() {
    assert_eq!(step(20, 6, 3, 9, Move::Home), 0);
    assert_eq!(step(20, 6, 3, 9, Move::End), 19);
}

#[test]
fn moving_with_no_pictures_or_nonsense_input_stays_put() {
    for mv in [
        Move::Left,
        Move::Right,
        Move::Up,
        Move::Down,
        Move::PageUp,
        Move::PageDown,
        Move::Home,
        Move::End,
    ] {
        assert_eq!(step(0, 6, 3, 0, mv), 0);
        assert_eq!(step(0, 6, 3, 99, mv), 0);
        // 只有一张
        assert_eq!(step(1, 6, 3, 0, mv), 0, "{mv:?}");
        // 序号越界、一行 0 格、一页 0 行：按最近的合理值算，不 panic
        let to = step(5, 0, 0, 99, mv);
        assert!(to < 5, "{mv:?} → {to}");
    }
}

#[test]
fn a_single_column_moves_by_one_for_up_and_down() {
    assert_eq!(step(10, 1, 4, 5, Move::Up), 4);
    assert_eq!(step(10, 1, 4, 5, Move::Down), 6);
    assert_eq!(step(10, 1, 4, 5, Move::PageDown), 9);
    assert_eq!(step(10, 1, 4, 5, Move::PageUp), 1);
}

/// 一块 `w`×`h` 的画布缓冲。
fn canvas(buf: &mut Vec<u32>, w: usize, h: usize) -> Canvas<'_> {
    buf.clear();
    buf.resize(w * h, 0xFF000000);
    Canvas::new(buf, w, h)
}

fn px(buf: &[u32], w: usize, x: i32, y: i32) -> u32 {
    buf[y as usize * w + x as usize]
}

fn cell(at: (i32, i32), face: Face) -> Cell {
    Cell {
        at,
        face,
        name: None,
        marked: false,
        cursor: false,
        hover: false,
        badge: None,
    }
}

fn footer() -> Footer {
    Footer {
        left: "a.png".into(),
        detail: String::new(),
        right: "1 / 3".into(),
    }
}

/// 只画底栏（没有格子），交回整块画布。
fn drawn_footer(text: &mut Text, w: usize, h: usize, footer: &Footer) -> Vec<u32> {
    let mut buf = Vec::new();
    {
        let mut c = canvas(&mut buf, w, h);
        draw(&mut c, text, 14, &lay(), &[], footer);
    }
    buf
}

const DETAIL: &str = "4000×3000 · 2.3 MB · 2026-11-30 14:25";

#[test]
fn drawing_covers_the_window_with_the_background_and_a_footer_at_the_bottom() {
    let (w, h) = (300usize, 200usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    let l = lay();
    draw(&mut c, &mut text, 14, &l, &[], &footer());
    // 没有格子：整面都是底色
    assert_eq!(px(&buf, w, 5, 5), DARK.chrome_bg);
    assert_eq!(px(&buf, w, 290, 100), DARK.chrome_bg);
    // 底栏上沿的细线
    let line_y = h as i32 - l.footer;
    assert_eq!(px(&buf, w, 5, line_y), DARK.chrome_rule);
    assert_eq!(px(&buf, w, 150, line_y), DARK.chrome_rule);
    // 细线上面一行还是底色
    assert_eq!(px(&buf, w, 5, line_y - 1), DARK.chrome_bg);
}

#[test]
fn a_ready_picture_is_centered_in_its_tile_and_a_pending_one_leaves_the_tile_empty() {
    let (w, h) = (400usize, 300usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    let l = lay();
    // 40×20 的红色缩略图
    let red = Bitmap::from_argb(40, 20, vec![0xFFFF0000; 40 * 20], true);
    let cells = [
        cell((20, 20), Face::Ready(Arc::new(red))),
        cell((200, 20), Face::Pending),
    ];
    draw(&mut c, &mut text, 14, &l, &cells, &footer());
    // 缩略图框里的方块：左上角在 (20 + 3, 20 + 3)，边长 96
    let (tx, ty) = (20 + 3, 20 + 3);
    // 红色那块在方块正中：横向 (96 - 40) / 2 = 28，纵向 (96 - 20) / 2 = 38
    assert_eq!(px(&buf, w, tx + 28, ty + 38), 0xFFFF0000);
    assert_eq!(px(&buf, w, tx + 28 + 39, ty + 38 + 19), 0xFFFF0000);
    assert_eq!(
        px(&buf, w, tx + 27, ty + 38),
        DARK.thumbs.cell_bg,
        "红色的左边还是方块的底色"
    );
    assert_eq!(
        px(&buf, w, tx + 28, ty + 37),
        DARK.thumbs.cell_bg,
        "红色的上边还是方块的底色"
    );
    // 还没做好的：整块方块是底色
    let (px2, py2) = (200 + 3, 20 + 3);
    assert_eq!(px(&buf, w, px2 + 48, py2 + 48), DARK.thumbs.cell_bg);
    // 方块之外是墙的底色
    assert_eq!(px(&buf, w, 20 + 102 + 3, 20 + 50), DARK.chrome_bg);
}

#[test]
fn the_selected_cell_gets_a_frame_and_a_tint_and_the_hovered_one_only_a_tint() {
    let (w, h) = (400usize, 300usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    let l = lay();
    let mut selected = cell((20, 20), Face::Pending);
    selected.marked = true;
    selected.cursor = true;
    let mut hovered = cell((200, 20), Face::Pending);
    hovered.hover = true;
    draw(&mut c, &mut text, 14, &l, &[selected, hovered], &footer());
    // 选中：上沿正中是醒目的框色；框里、方块之外是底色
    assert_eq!(px(&buf, w, 20 + 51, 20), DARK.accent);
    assert_eq!(px(&buf, w, 20 + 51, 20 + 1), DARK.accent, "框粗 2 像素");
    assert_eq!(
        px(&buf, w, 20 + 51, 20 + 2),
        DARK.gallery.select_bg,
        "框里面是选中的底色（在方块 3 像素以外）"
    );
    // 名字那一段（框的下半部）也是选中的底色
    assert_eq!(px(&buf, w, 20 + 51, 20 + 102 + 8), DARK.gallery.select_bg);
    // 悬停：只有底色，没有框
    assert_eq!(px(&buf, w, 200 + 51, 20), DARK.gallery.hover_bg);
    assert_eq!(px(&buf, w, 200 + 1, 20 + 51), DARK.gallery.hover_bg);
    // 没选也没悬停的格子，周围就是墙的底色
    assert_eq!(px(&buf, w, 20 + 102 + 20, 20 + 51), DARK.chrome_bg);
}

#[test]
fn a_failed_cell_says_so_when_a_font_is_available() {
    let (w, h) = (300usize, 200usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let l = lay();
    draw(
        &mut c,
        &mut text,
        14,
        &l,
        &[cell((20, 20), Face::Failed)],
        &footer(),
    );
    let tile: Vec<u32> = (0..96)
        .flat_map(|dy| (0..96).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| px(&buf, w, 23 + dx, 23 + dy))
        .collect();
    assert!(
        tile.iter().any(|&p| p != DARK.thumbs.cell_bg),
        "方块里写着“无法预览”"
    );
}

#[test]
fn names_and_the_footer_are_written_when_a_font_is_available() {
    let (w, h) = (300usize, 200usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let l = lay();
    let mut named = cell((20, 10), Face::Pending);
    named.name = Some("picture.png".into());
    draw(&mut c, &mut text, 14, &l, &[named], &footer());
    // 名字在方块下面那一段里
    let label_top = 10 + l.cell;
    let written = (0..l.label)
        .flat_map(|dy| (0..l.cell).map(move |dx| (dx, dy)))
        .any(|(dx, dy)| px(&buf, w, 20 + dx, label_top + dy) != DARK.chrome_bg);
    assert!(written, "缩略图框下面写着名字");
    // 底栏里左边有名字，右边有第几张
    let y0 = h as i32 - l.footer + 1;
    let inked = |x_from: i32, x_to: i32| {
        (y0..h as i32).any(|y| (x_from..x_to).any(|x| px(&buf, w, x, y) != DARK.chrome_bg))
    };
    assert!(inked(l.pad, 100), "底栏左边是名字");
    assert!(inked(w as i32 - 80, w as i32 - l.pad), "底栏右边是第几张");
}

#[test]
fn the_details_follow_the_name_in_the_footer_when_there_is_room() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let l = lay();
    let name_w = text.width("a.png", 14);
    let right_w = text.width("1 / 3", 14);
    let detail_w = text.width(DETAIL, 14);
    let gap = 2 * 14;
    let w = (3 * l.pad + right_w + gap + detail_w + name_w + 20) as usize;
    let h = 100usize;
    let plain = drawn_footer(&mut text, w, h, &footer());
    let mut with = footer();
    with.detail = DETAIL.into();
    let detailed = drawn_footer(&mut text, w, h, &with);
    assert_ne!(plain, detailed, "详情要写出来");
    // 名字原样在原处；多出来的字都在名字与空隙的右边
    let y0 = h as i32 - l.footer + 1;
    let differs_at = |x: i32| (y0..h as i32).any(|y| px(&plain, w, x, y) != px(&detailed, w, x, y));
    let first = (0..w as i32)
        .find(|&x| differs_at(x))
        .expect("总有不一样的地方");
    assert!(
        first >= l.pad + name_w + gap - 3,
        "详情从名字后面空出一段才开始：第 {first} 列，名字到第 {} 列",
        l.pad + name_w
    );
    // 最右边那一块（第几张）一点没动
    let last = (0..w as i32)
        .rev()
        .find(|&x| differs_at(x))
        .expect("总有不一样的地方");
    assert!(last < w as i32 - l.pad - right_w, "第几张不被详情压住");
}

#[test]
fn the_details_give_way_when_the_footer_is_too_narrow_for_them() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let l = lay();
    let right_w = text.width("1 / 3", 14);
    let name_w = text.width("a.png", 14);
    // 名字加上右边的字刚好放得下、详情放不下
    let w = (3 * l.pad + right_w + name_w + 10) as usize;
    let h = 100usize;
    let mut with = footer();
    with.detail = DETAIL.into();
    assert_eq!(
        drawn_footer(&mut text, w, h, &footer()),
        drawn_footer(&mut text, w, h, &with),
        "挤不下就只写名字，和没有详情时一模一样"
    );
}

#[test]
fn a_long_name_is_cut_to_make_room_for_the_details_down_to_a_floor() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let l = lay();
    let long = "a-very-long-file-name-that-keeps-going-and-going-and-going-and-going.png";
    let name_w = text.width(long, 14);
    let right_w = text.width("1 / 3", 14);
    let detail_w = text.width(DETAIL, 14);
    let gap = 2 * 14;
    let floor = NAME_KEEP_EM * 14;
    assert!(name_w > floor + 40, "测试用的名字够长");
    let h = 100usize;
    let y0 = h as i32 - l.footer + 1;
    let bar = |detail: &str| Footer {
        left: long.into(),
        detail: detail.into(),
        right: "1 / 3".into(),
    };
    // 名字被挤到刚好比下限宽一点：详情照样写在它后面
    let squeezed = (3 * l.pad + right_w + gap + detail_w + floor + 4) as usize;
    let buf = drawn_footer(&mut text, squeezed, h, &bar(DETAIL));
    let from = l.pad + floor + 4 + gap;
    assert!(
        (from..from + detail_w / 2)
            .any(|x| (y0..h as i32).any(|y| px(&buf, squeezed, x, y) != DARK.chrome_bg)),
        "名字只剩下限那么宽时详情还写着"
    );
    // 再窄一点，名字就要低于下限了：详情让位，名字占满
    let cramped = (3 * l.pad + right_w + gap + detail_w + floor - 20) as usize;
    assert_eq!(
        drawn_footer(&mut text, cramped, h, &bar("")),
        drawn_footer(&mut text, cramped, h, &bar(DETAIL)),
        "名字比下限还窄就不写详情"
    );
}

#[test]
fn no_names_are_written_when_the_names_are_turned_off() {
    let (w, h) = (300usize, 200usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    let l = Lay::new(96, 14, 18, false);
    let mut named = cell((20, 10), Face::Pending);
    named.name = Some("picture.png".into());
    draw(&mut c, &mut text, 14, &l, &[named], &footer());
    // 方块下面紧接着就是墙的底色
    let label_top = 10 + l.cell;
    assert!((0..20).all(|dy| px(&buf, w, 20 + 50, label_top + dy) == DARK.chrome_bg));
}

#[test]
fn cells_hanging_over_the_edges_of_the_window_do_not_break_drawing() {
    let (w, h) = (200usize, 150usize);
    let mut buf = Vec::new();
    let mut c = canvas(&mut buf, w, h);
    let mut text = Text::new();
    let l = lay();
    let red = Bitmap::from_argb(40, 20, vec![0xFFFF0000; 40 * 20], true);
    let face = Face::Ready(Arc::new(red));
    let mut named = cell((-60, -40), face.clone());
    named.name = Some("x".into());
    named.marked = true;
    named.cursor = true;
    let cells = [
        named,
        cell((150, 100), face.clone()),
        cell((i32::MAX / 2, i32::MIN / 2), face.clone()),
        cell((-500, 500), Face::Failed),
    ];
    draw(&mut c, &mut text, 14, &l, &cells, &footer());
    // 底栏压在滚到它下面的格子上：窗口最底下那一行（在字的下面）是底栏的底色
    let y = h as i32 - 1;
    assert!((0..w as i32).all(|x| px(&buf, w, x, y) == DARK.chrome_bg));
}

#[test]
fn drawing_into_an_empty_canvas_is_harmless() {
    let mut buf: Vec<u32> = Vec::new();
    let mut c = Canvas::new(&mut buf, 0, 0);
    let mut text = Text::new();
    draw(
        &mut c,
        &mut text,
        14,
        &lay(),
        &[cell((0, 0), Face::Pending)],
        &footer(),
    );
}

// ───────────── 框选命中与边缘滚动 ─────────────

// 这组数字来自 lay()：留白 14、行距 134、列距 112、框 102、行高 124；
// 800 宽的窗口 6 列、第 0 列左边沿 x0 = 69。内容坐标里：
// 第 0 格 x [69,171) y [14,138)，第 1 格 x [181,283)，第 6 格（第二行头一个）y [148,272)。

#[test]
fn cells_in_a_rect_counts_partial_overlap_and_ignores_gaps() {
    let g = grid(12, (800, 600), 0);
    // 整个第 0 格
    assert_eq!(g.cells_in((69, 14, 171, 138)), vec![0]);
    // 只碰到第 0 格的一角也算（相交即算）
    assert_eq!(g.cells_in((0, 0, 70, 15)), vec![0]);
    // 横跨第 0、1 格
    assert_eq!(g.cells_in((100, 20, 200, 30)), vec![0, 1]);
    // 竖跨两行：第 0 格与第二行头一个（第 6 格）
    assert_eq!(g.cells_in((69, 100, 171, 200)), vec![0, 6]);
    // 正落在两格之间的空隙里（x 171..181 是空的）：谁也不沾
    assert_eq!(g.cells_in((172, 20, 180, 30)), Vec::<usize>::new());
    // 四角的留白里什么也没有
    assert_eq!(g.cells_in((0, 0, 60, 13)), Vec::<usize>::new());
}

#[test]
fn cells_in_normalizes_the_rect_and_respects_the_count() {
    let g = grid(8, (800, 600), 0);
    // 反着拖（右上往左下）：与正着是同一些格子
    assert_eq!(g.cells_in((200, 30, 100, 20)), vec![0, 1]);
    // 一大整片：只到有的那张为止（第 8 格不存在）
    assert_eq!(g.cells_in((0, 0, 800, 500)), (0..8).collect::<Vec<_>>());
    // 缩成一条线、一个点：没有面积，谁也不沾
    assert_eq!(g.cells_in((100, 20, 100, 100)), Vec::<usize>::new());
    assert_eq!(g.cells_in((100, 20, 100, 20)), Vec::<usize>::new());
}

#[test]
fn edge_scroll_is_zero_in_the_middle_and_grows_toward_the_edges() {
    // 排缩略图的一块高 567、边缘区 100
    assert_eq!(edge_scroll(300, 567, 100), 0, "中段不滚");
    assert_eq!(edge_scroll(100, 567, 100), 0, "贴着边沿也不算");
    assert_eq!(edge_scroll(467, 567, 100), 0, "下沿区外也不算");
    // 上沿区里：越深越快（负的是往上滚）
    assert_eq!(edge_scroll(50, 567, 100), -50);
    assert_eq!(edge_scroll(0, 567, 100), -100);
    // 下沿区里：正的是往下滚
    assert_eq!(edge_scroll(517, 567, 100), 50);
    assert_eq!(edge_scroll(566, 567, 100), 99);
    // 指针出了窗口（拖到底栏、窗口外）：到头一个区深，不再快
    assert_eq!(edge_scroll(-40, 567, 100), -100);
    assert_eq!(edge_scroll(567, 567, 100), 100);
    assert_eq!(edge_scroll(700, 567, 100), 100);
}
