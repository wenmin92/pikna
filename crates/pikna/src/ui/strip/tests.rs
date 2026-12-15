use super::*;
use crate::ui::theme::DARK;

fn lay() -> Lay {
    // 缩略图最长边 64、字号 14：格 70、空隙 4、留白 5、框 2
    Lay::new(64, 14)
}

#[test]
fn the_sizes_follow_the_thumbnail_and_the_font() {
    let l = Lay::new(96, 14);
    assert_eq!(
        (l.side, l.cell, l.gap, l.pad, l.frame, l.height),
        (96, 102, 4, 5, 2, 113)
    );
    assert_eq!(l.pitch(), 106);
    let big = Lay::new(96, 28);
    assert_eq!((big.frame, big.gap, big.pad, big.cell), (4, 8, 10, 106));
    // 字再小也有看得见的框、空隙与留白
    let tiny = Lay::new(48, 10);
    assert_eq!((tiny.frame, tiny.gap, tiny.pad), (2, 3, 4));
}

#[test]
fn a_cell_always_leaves_room_for_the_frame_around_the_thumbnail() {
    for side in [32, 48, 96, 256] {
        for em in [10, 14, 21, 28] {
            let l = Lay::new(side, em);
            assert!(l.cell >= l.side + 2 * l.frame, "{side} {em}");
            assert_eq!(l.height, 1 + 2 * l.pad + l.cell);
        }
    }
}

#[test]
fn a_short_row_is_centred_whatever_is_current() {
    let l = lay();
    // 三格：3·74 − 4 = 218，条宽 1000
    for current in 0..3 {
        assert_eq!(l.centered(3, current, 1000), 391, "当前 {current}");
    }
    assert_eq!(l.visible(3, 391, 1000), 0..3);
}

#[test]
fn a_long_row_puts_the_current_cell_in_the_middle() {
    let l = lay();
    let origin = l.centered(100, 50, 1000);
    let left = l.left_of(50, origin);
    assert_eq!(left + l.cell / 2, 500, "当前这格的中心在条的正中");
    // 换一张，条跟着滚了一格
    let next = l.centered(100, 51, 1000);
    assert_eq!(origin - next, l.pitch());
}

#[test]
fn the_row_stops_scrolling_when_an_end_reaches_the_edge() {
    let l = lay();
    // 第一张当前：第 0 格靠左留白
    assert_eq!(l.centered(100, 0, 1000), l.pad);
    // 最后一张当前：最后一格的右沿靠右留白
    let origin = l.centered(100, 99, 1000);
    assert_eq!(l.left_of(99, origin) + l.cell, 1000 - l.pad);
    // 靠近头尾时不会出现多余的空白
    let near_start = l.centered(100, 3, 1000);
    assert_eq!(near_start, l.pad);
}

#[test]
fn an_out_of_range_current_is_treated_as_the_last_one() {
    let l = lay();
    assert_eq!(l.centered(100, 500, 1000), l.centered(100, 99, 1000));
    assert_eq!(l.centered(0, 0, 1000), l.pad);
}

#[test]
fn a_row_just_barely_too_wide_scrolls_only_a_little() {
    let l = lay();
    // 13 格：13·74 − 4 = 958，加两头留白 968，条宽 960 时放不下
    let origin = l.centered(13, 6, 960);
    assert!(origin >= 960 - l.pad - 958 && origin <= l.pad);
}

// ---------- 滚动：条跟着翻页滚，但不乱跑 ----------

const COUNT: usize = 100;
const WIDTH: i32 = 1000;

/// 一步一步翻页：每一步都用上一步的位置。
fn walk(l: &Lay, from: usize, to: usize) -> Vec<i32> {
    let mut origin = l.centered(COUNT, from, WIDTH);
    let mut seen = vec![origin];
    let steps: Vec<usize> = if to >= from {
        (from + 1..=to).collect()
    } else {
        (to..from).rev().collect()
    };
    for current in steps {
        origin = l.settle(COUNT, current, WIDTH, Some(origin), false);
        seen.push(origin);
    }
    seen
}

#[test]
fn the_first_placement_puts_the_current_cell_in_the_middle() {
    let l = lay();
    assert_eq!(
        l.settle(COUNT, 50, WIDTH, None, false),
        l.centered(COUNT, 50, WIDTH)
    );
    assert_eq!(l.settle(0, 0, WIDTH, None, false), l.pad);
}

#[test]
fn the_row_stays_put_while_the_current_cell_is_comfortably_inside() {
    let l = lay();
    let origin = l.centered(COUNT, 50, WIDTH);
    // 往右、往左各挪几格，还离边很远：条不动
    for current in 45..=55 {
        assert_eq!(
            l.settle(COUNT, current, WIDTH, Some(origin), false),
            origin,
            "当前 {current}"
        );
    }
}

#[test]
fn paging_one_way_scrolls_one_cell_per_step_once_the_edge_is_near() {
    let l = lay();
    let steps = walk(&l, 50, 75);
    // 开头几步条不动；到了离右边只剩一格的地方，条一格一格匀速往左滚
    assert_eq!(steps[1], steps[0]);
    let moved: Vec<i32> = steps.windows(2).map(|w| w[0] - w[1]).collect();
    let first_scroll = moved.iter().position(|&d| d > 0).expect("该开始滚了");
    for &d in &moved[first_scroll + 1..] {
        assert_eq!(d, l.pitch(), "每一步滚一格：{moved:?}");
    }
    // 任何时候当前这格都完整地在条里，右边还留着下一张
    for (k, &origin) in steps.iter().enumerate() {
        let current = 50 + k;
        let left = l.left_of(current, origin);
        assert!(
            left >= l.pad && left + l.cell <= WIDTH - l.pad,
            "当前 {current}"
        );
        if current + 1 < COUNT {
            assert!(left + l.pitch() < WIDTH, "当前 {current} 的下一张该看得见");
        }
    }
    // 倒着翻同理
    let back = walk(&l, 50, 25);
    for (k, &origin) in back.iter().enumerate() {
        let current = 50 - k;
        let left = l.left_of(current, origin);
        assert!(
            left >= l.pad && left + l.cell <= WIDTH - l.pad,
            "当前 {current}"
        );
    }
}

#[test]
fn the_row_stops_at_the_ends_of_the_list() {
    let l = lay();
    let to_end = walk(&l, 90, 99);
    let last = *to_end.last().unwrap();
    assert_eq!(l.left_of(99, last) + l.cell, WIDTH - l.pad, "最后一格靠右");
    let to_start = walk(&l, 9, 0);
    assert_eq!(*to_start.last().unwrap(), l.pad, "第一格靠左");
}

#[test]
fn a_jump_out_of_sight_puts_the_new_cell_back_in_the_middle() {
    let l = lay();
    let origin = l.centered(COUNT, 10, WIDTH);
    assert_eq!(
        l.settle(COUNT, 80, WIDTH, Some(origin), false),
        l.centered(COUNT, 80, WIDTH)
    );
    // 往回跳同理
    let origin = l.centered(COUNT, 80, WIDTH);
    assert_eq!(
        l.settle(COUNT, 3, WIDTH, Some(origin), false),
        l.centered(COUNT, 3, WIDTH)
    );
}

#[test]
fn a_cell_just_clicked_does_not_slide_away_from_under_the_pointer() {
    let l = lay();
    let origin = l.centered(COUNT, 50, WIDTH);
    // 点了离右边只有半格的那一格：不让它动
    let near_right = (0..COUNT)
        .rev()
        .find(|&i| l.left_of(i, origin) + l.cell <= WIDTH - l.pad)
        .unwrap();
    assert_eq!(
        l.settle(COUNT, near_right, WIDTH, Some(origin), true),
        origin
    );
    // 同样的位置不是点的（键盘翻过去的）就要滚一滚
    assert_ne!(
        l.settle(COUNT, near_right, WIDTH, Some(origin), false),
        origin
    );
}

#[test]
fn a_held_cell_that_is_no_longer_in_sight_still_jumps_back_into_view() {
    let l = lay();
    let origin = l.centered(COUNT, 10, WIDTH);
    assert_eq!(
        l.settle(COUNT, 80, WIDTH, Some(origin), true),
        l.centered(COUNT, 80, WIDTH)
    );
}

#[test]
fn an_old_position_from_a_longer_list_is_pulled_back_into_range() {
    let l = lay();
    // 原来有 1000 格、条滚到很远的负数；现在只剩 30 格
    let origin = l.settle(30, 29, WIDTH, Some(-60_000), false);
    let (lo, hi) = (WIDTH - l.pad - (30 * l.pitch() - l.gap), l.pad);
    assert!(origin >= lo && origin <= hi, "{origin} 不在 {lo}..={hi}");
    // 缩到整排放得下：居中
    assert_eq!(
        l.settle(3, 1, WIDTH, Some(-60_000), false),
        l.centered(3, 1, WIDTH)
    );
}

#[test]
fn a_very_narrow_bar_just_centres_the_current_cell() {
    let l = lay();
    // 条只比一格宽一点：两头留不下余地
    let width = l.cell + 2 * l.pad + 10;
    let prev = l.centered(20, 5, width);
    assert_eq!(
        l.settle(20, 6, width, Some(prev), false),
        l.centered(20, 6, width)
    );
}

/// 按定义一格一格数：哪些格与条有交集。
fn brute_visible(l: &Lay, count: usize, origin: i32, width: i32) -> Range<usize> {
    let shown: Vec<usize> = (0..count)
        .filter(|&i| {
            let left = l.left_of(i, origin);
            left + l.cell > 0 && left < width
        })
        .collect();
    match (shown.first(), shown.last()) {
        (Some(&a), Some(&b)) => a..b + 1,
        _ => 0..0,
    }
}

/// 空区间不论落在哪都算一样。
fn normal(range: Range<usize>) -> Range<usize> {
    if range.is_empty() {
        0..0
    } else {
        range
    }
}

#[test]
fn the_visible_cells_are_exactly_the_ones_that_touch_the_bar() {
    for l in [Lay::new(64, 14), Lay::new(32, 10), Lay::new(200, 28)] {
        for count in [1usize, 2, 5, 13, 40, 1000] {
            for width in [1, 80, 333, 960, 2500] {
                for current in [0, 1, count / 2, count.saturating_sub(1)] {
                    let origin = l.centered(count, current, width);
                    assert_eq!(
                        normal(l.visible(count, origin, width)),
                        normal(brute_visible(&l, count, origin, width)),
                        "{l:?} 共 {count} 格 当前 {current} 条宽 {width}"
                    );
                }
            }
        }
        // 位置不一定是居中算出来的：滚到任意处也一样
        for origin in [-5000, -700, -1, 0, 3, 250, 900] {
            assert_eq!(
                normal(l.visible(40, origin, 960)),
                normal(brute_visible(&l, 40, origin, 960)),
                "{l:?} 位置 {origin}"
            );
        }
    }
}

#[test]
fn nothing_is_visible_without_cells_or_width() {
    let l = lay();
    assert_eq!(l.visible(0, 0, 1000), 0..0);
    assert_eq!(l.visible(10, 0, 0), 0..0);
    assert_eq!(l.visible(10, 0, -5), 0..0);
}

#[test]
fn a_click_lands_on_the_cell_under_it_and_gaps_go_to_the_nearer_one() {
    let l = lay();
    let count = 100;
    let origin = l.centered(count, 50, WIDTH);
    let i = 50;
    let left = l.left_of(i, origin);
    assert_eq!(l.hit(count, origin, left), Some(i));
    assert_eq!(l.hit(count, origin, left + l.cell - 1), Some(i));
    // 右边那道空隙：前一半归这一格，后一半归下一格
    let half = l.gap / 2;
    assert_eq!(l.hit(count, origin, left + l.cell), Some(i));
    assert_eq!(l.hit(count, origin, left + l.cell + half - 1), Some(i));
    assert_eq!(l.hit(count, origin, left + l.cell + half), Some(i + 1));
    assert_eq!(l.hit(count, origin, left + l.cell + l.gap - 1), Some(i + 1));
    // 左边的空隙同理
    assert_eq!(l.hit(count, origin, left - 1), Some(i));
    assert_eq!(l.hit(count, origin, left - half - 1), Some(i - 1));
}

#[test]
fn clicks_outside_the_row_hit_nothing() {
    let l = lay();
    // 短排：居中，两侧是空的
    let short = l.centered(3, 1, WIDTH);
    assert_eq!(l.hit(3, short, 10), None);
    assert_eq!(l.hit(3, short, 990), None);
    assert_eq!(l.hit(3, short, short + 100), Some(1));
    assert_eq!(l.hit(0, 0, 500), None);
    // 长排靠到头：第 0 格之前的留白不算
    let long = l.centered(100, 0, WIDTH);
    assert_eq!(l.hit(100, long, 0), None);
    assert_eq!(l.hit(100, long, l.pad), Some(0));
}

#[test]
fn hit_testing_agrees_with_the_visible_cells_everywhere() {
    let l = lay();
    for (count, current) in [(1, 0), (4, 2), (30, 0), (30, 15), (30, 29), (500, 250)] {
        let width = 800;
        let origin = l.centered(count, current, width);
        let seen = l.visible(count, origin, width);
        for x in 0..width {
            if let Some(i) = l.hit(count, origin, x) {
                // 点中的格子一定在眼前（至少露出一部分，或者空隙里挨着露出的那格）
                assert!(
                    i + 1 >= seen.start && i <= seen.end,
                    "x={x} 点中第 {i} 格，可见 {seen:?}"
                );
            }
        }
    }
}

#[test]
fn the_wanted_cells_start_with_the_current_and_go_outwards_forward_first() {
    let l = lay();
    let list = l.wanted(3, 1, l.centered(3, 1, WIDTH), WIDTH);
    assert_eq!(list, [1, 2, 0]);
    let list = l.wanted(100, 50, l.centered(100, 50, WIDTH), WIDTH);
    assert_eq!(&list[..5], [50, 51, 49, 52, 48]);
}

#[test]
fn the_wanted_cells_cover_what_is_visible_plus_a_margin_and_never_leave_the_list() {
    let l = lay();
    for (count, current, width) in [
        (100, 0, 1000),
        (100, 50, 1000),
        (100, 99, 1000),
        (7, 3, 300),
    ] {
        let origin = l.centered(count, current, width);
        let list = l.wanted(count, current, origin, width);
        let seen = l.visible(count, origin, width);
        assert!(list.iter().all(|&i| i < count), "{list:?}");
        for i in seen.clone() {
            assert!(list.contains(&i), "可见的第 {i} 格没在名单里");
        }
        // 没有重复
        let mut sorted = list.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), list.len());
        // 两侧确实多备了
        if seen.end < count {
            assert!(list.contains(&seen.end), "可见的后面该多备一张");
        }
        if seen.start > 0 {
            assert!(list.contains(&(seen.start - 1)), "可见的前面该多备一张");
        }
    }
}

#[test]
fn nothing_is_wanted_without_cells() {
    assert!(lay().wanted(0, 0, 0, 1000).is_empty());
    assert!(lay().wanted(5, 0, 0, 0).len() <= 5);
}

// ---------- 绘制 ----------

const W: usize = 400;

fn solid(w: usize, h: usize, argb: u32) -> Arc<Bitmap> {
    Arc::new(Bitmap::from_argb(
        w,
        h,
        vec![argb; w * h],
        argb >> 24 == 0xFF,
    ))
}

fn cell(x: i32, face: Face) -> Cell {
    Cell {
        x,
        face,
        current: false,
        hover: false,
        badge: None,
    }
}

/// 在宽 `W`、高 `lay.height + 20` 的画布上，条的上沿放在第 10 行，画一遍。
fn painted(l: &Lay, cells: &[Cell]) -> Vec<u32> {
    let h = l.height as usize + 20;
    let mut buf = vec![0xFF123456; W * h];
    let mut text = Text::new();
    let mut c = Canvas::new(&mut buf, W, h);
    draw(&mut c, &mut text, 14, l, (10, W as i32), cells);
    buf
}

fn at(buf: &[u32], x: i32, y: i32) -> u32 {
    buf[y as usize * W + x as usize]
}

#[test]
fn the_bar_covers_its_rows_with_the_bar_colour_and_a_rule_on_top() {
    let l = lay();
    let buf = painted(&l, &[]);
    assert_eq!(at(&buf, 5, 9), 0xFF123456, "条以上的画面原样");
    assert_eq!(at(&buf, 5, 10), DARK.chrome_rule);
    for y in 11..10 + l.height {
        assert_eq!(at(&buf, 5, y), DARK.chrome_bg, "第 {y} 行");
        assert_eq!(at(&buf, W as i32 - 1, y), DARK.chrome_bg);
    }
    assert_eq!(at(&buf, 5, 10 + l.height), 0xFF123456, "条以下的原样");
}

#[test]
fn a_ready_thumbnail_is_centred_in_its_cell_and_not_scaled() {
    let l = lay();
    let red = 0xFFFF0000;
    // 40×20 的缩略图放进 70×70 的格：左右各 15，上下各 25
    let buf = painted(&l, &[cell(100, Face::Ready(solid(40, 20, red)))]);
    let top = 10 + 1 + l.pad;
    assert_eq!(at(&buf, 100 + 15, top + 25), red);
    assert_eq!(at(&buf, 100 + 15 + 39, top + 25 + 19), red);
    assert_eq!(
        at(&buf, 100 + 14, top + 25),
        DARK.thumbs.cell_bg,
        "缩略图左边是格的底色"
    );
    assert_eq!(
        at(&buf, 100 + 15, top + 24),
        DARK.thumbs.cell_bg,
        "缩略图上边是格的底色"
    );
    assert_eq!(at(&buf, 100 + 15 + 40, top + 25), DARK.thumbs.cell_bg);
}

#[test]
fn a_transparent_thumbnail_sits_on_the_cell_colour() {
    let l = lay();
    // 全透明、半透明（预乘：红 0x80，alpha 0x80）
    let buf = painted(
        &l,
        &[
            cell(10, Face::Ready(solid(10, 10, 0x00000000))),
            cell(100, Face::Ready(solid(10, 10, 0x80800000))),
        ],
    );
    let (cx, cy) = (10 + l.cell / 2, 10 + 1 + l.pad + l.cell / 2);
    assert_eq!(at(&buf, cx, cy), DARK.thumbs.cell_bg);
    let half = at(&buf, 100 + l.cell / 2, cy);
    assert_eq!(half >> 24, 0xFF, "叠完是不透明的");
    let red = (half >> 16) & 0xFF;
    assert!(red > 0x80 && red < 0xB0, "红色分量 {red:#x}");
}

#[test]
fn over_composites_a_premultiplied_pixel_on_an_opaque_one() {
    assert_eq!(over(0xFF336699, 0xFF000000), 0xFF336699);
    assert_eq!(over(0x00000000, 0xFF102030), 0xFF102030);
    // 50% 白（预乘 0x80808080）叠在黑上
    assert_eq!(over(0x80808080, 0xFF000000), 0xFF808080);
    // 不会溢出
    assert_eq!(over(0xC0FFFFFF, 0xFFFFFFFF), 0xFFFFFFFF);
}

#[test]
fn the_current_cell_has_the_accent_frame_and_the_hovered_one_a_thin_grey_one() {
    let l = lay();
    let mut now = cell(20, Face::Pending);
    now.current = true;
    let mut over_it = cell(150, Face::Pending);
    over_it.hover = true;
    let plain = cell(280, Face::Pending);
    let buf = painted(&l, &[now, over_it, plain]);
    let top = 10 + 1 + l.pad;
    // 当前：框粗 `frame`
    for k in 0..l.frame {
        assert_eq!(
            at(&buf, 20 + k, top + l.cell / 2),
            DARK.accent,
            "左框第 {k} 像素"
        );
        assert_eq!(
            at(&buf, 20 + l.cell / 2, top + k),
            DARK.accent,
            "上框第 {k} 像素"
        );
    }
    assert_eq!(
        at(&buf, 20 + l.frame, top + l.cell / 2),
        DARK.thumbs.cell_bg,
        "框里面是格的底"
    );
    // 指针停着：1 像素
    assert_eq!(at(&buf, 150, top + l.cell / 2), DARK.thumbs.hover);
    assert_eq!(at(&buf, 151, top + l.cell / 2), DARK.thumbs.cell_bg);
    // 平常的格没有框
    assert_eq!(at(&buf, 280, top + l.cell / 2), DARK.thumbs.cell_bg);
}

#[test]
fn the_current_frame_wins_over_the_hover_frame() {
    let l = lay();
    let mut both = cell(20, Face::Pending);
    both.current = true;
    both.hover = true;
    let buf = painted(&l, &[both]);
    assert_eq!(at(&buf, 20, 10 + 1 + l.pad + l.cell / 2), DARK.accent);
}

#[test]
fn cells_hanging_over_the_edges_are_clipped_and_never_panic() {
    let l = lay();
    let img = solid(60, 60, 0xFF00FF00);
    let cells = [
        cell(-50, Face::Ready(img.clone())),
        cell(W as i32 - 20, Face::Ready(img.clone())),
        cell(-5000, Face::Pending),
        cell(5000, Face::Failed),
    ];
    let buf = painted(&l, &cells);
    let top = 10 + 1 + l.pad;
    assert_eq!(at(&buf, 0, top + l.cell / 2), 0xFF00FF00, "左边露出的那截");
    assert_eq!(at(&buf, W as i32 - 1, top + l.cell / 2), 0xFF00FF00);
}

#[test]
fn a_thumbnail_bigger_than_the_cell_is_clipped_to_the_bar_not_the_cell() {
    // 缩略图本该不超过格子；万一超了，不能越界写到画布外
    let l = lay();
    let huge = solid(300, 300, 0xFF0000FF);
    let buf = painted(&l, &[cell(0, Face::Ready(huge))]);
    assert_eq!(buf.len(), W * (l.height as usize + 20));
}

#[test]
fn a_failed_cell_says_so_when_a_font_is_available() {
    let l = lay();
    let buf = painted(&l, &[cell(50, Face::Failed)]);
    let top = 10 + 1 + l.pad;
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let lit = (0..l.cell)
        .flat_map(|dx| (0..l.cell).map(move |dy| (dx, dy)))
        .filter(|&(dx, dy)| at(&buf, 50 + dx, top + dy) != DARK.thumbs.cell_bg)
        .count();
    assert!(lit > 20, "该写上“无法预览”，只亮了 {lit} 个点");
}

#[test]
fn a_badge_sits_at_the_bottom_right_corner_of_the_thumbnail_square() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let l = lay();
    let red = 0xFFFF0000;
    let plain = painted(&l, &[cell(100, Face::Ready(solid(64, 64, red)))]);
    let mut badged = cell(100, Face::Ready(solid(64, 64, red)));
    badged.badge = Some("GIF·3".into());
    let buf = painted(&l, &[badged]);
    let top = 10 + 1 + l.pad;
    // 方块的内沿（框 2 加 1 的空）：角标贴在方块右下角
    let inset = l.frame + 1;
    let corner = (100 + inset + l.side - 2, top + inset + l.side - 2);
    assert_eq!(
        at(&plain, corner.0, corner.1),
        red,
        "对照：没角标时是图自己的颜色"
    );
    let covered = at(&buf, corner.0, corner.1);
    assert_ne!(covered, red, "右下角盖着角标");
    let (r, g, b) = (
        (covered >> 16) & 0xFF,
        (covered >> 8) & 0xFF,
        covered & 0xFF,
    );
    assert!(
        r >= g && r >= b,
        "衬底是半透明的，底下的红还透上来：{covered:#010x}"
    );
    // 角标里该有字的笔画（badge_fg 是浅色的点）
    let mut strokes = 0;
    for dy in 0..l.side {
        for dx in 0..l.side {
            let p = at(&buf, 100 + inset + dx, top + inset + dy);
            if p != red && (p & 0xFF) > 0xA0 && ((p >> 8) & 0xFF) > 0xA0 {
                strokes += 1;
            }
        }
    }
    assert!(strokes > 8, "角标里该有字的笔画，只有 {strokes} 个浅色的点");
    // 同一行的左下角还是图自己的颜色：角标只占右下角，不横贯整条
    assert_eq!(at(&buf, 100 + inset + 1, corner.1), red, "角标不占左下角");
}

#[test]
fn a_badge_wider_than_the_square_is_not_drawn() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let l = lay();
    let red = 0xFFFF0000;
    let mut badged = cell(100, Face::Ready(solid(64, 64, red)));
    badged.badge = Some("WEBP·123456789".into());
    let buf = painted(&l, &[badged]);
    let top = 10 + 1 + l.pad;
    let inset = l.frame + 1;
    let corner = (100 + inset + l.side - 2, top + inset + l.side - 2);
    assert_eq!(at(&buf, corner.0, corner.1), red, "放不下就整个不画");
}
