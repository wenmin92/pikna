use std::time::Duration;

use pikna_raster::Bitmap;

use super::*;
use crate::codec::{self, Decoded};

const RED: u32 = 0xFFFF0000;
const GREEN: u32 = 0xFF00FF00;
const BLUE: u32 = 0xFF0000FF;
const BLACK: u32 = 0xFF000000;

fn frame(w: usize, h: usize, argb: u32) -> codec::Frame {
    codec::Frame {
        bmp: Bitmap::from_argb(w, h, vec![argb; w * h], true),
        delay: Duration::ZERO,
    }
}

/// 单色的一帧图。
fn solid(w: usize, h: usize, argb: u32) -> Picture {
    Picture::from_decoded(Decoded::of(vec![frame(w, h, argb)], "TEST", None))
}

/// 每帧一种颜色的多帧图。
fn frames(w: usize, h: usize, colors: &[u32]) -> Picture {
    Picture::from_decoded(Decoded::of(
        colors.iter().map(|&c| frame(w, h, c)).collect(),
        "TEST",
        None,
    ))
}

const ACTUAL: View = View {
    zoom: 1.0,
    ox: 0.0,
    oy: 0.0,
};

/// 在 `w`×`h` 的黑底上按 `mode` 画一遍对比。
fn paint(
    (w, h): (usize, usize),
    after: (&Picture, usize),
    before: (&Picture, usize),
    mode: Compare,
    split_x: i32,
    view: View,
) -> Vec<u32> {
    let mut buf = vec![BLACK; w * h];
    let sides = Sides {
        after,
        before,
        bg: BLACK,
        gain: GAIN,
    };
    paint_compare(&mut buf, (w, h), &sides, mode, split_x, view, Quality::Good);
    buf
}

/// 测试里差异的放大倍数。
const GAIN: u32 = 4;

/// 在一块黑底上把标记画一遍，返回画出来的像素。
fn marked(w: usize, h: usize, text: &mut Text, marks: &Marks) -> Vec<u32> {
    let mut buf = vec![BLACK; w * h];
    paint_marks(&mut Canvas::new(&mut buf, w, h), text, 14, marks);
    buf
}

/// 画标记要用的东西，两边的名字用平时的“原图”“编辑后”。
fn marks(mode: Compare, split_x: i32, field: Field) -> Marks<'static> {
    Marks {
        mode,
        split_x,
        field,
        other: "原图",
        this: "编辑后",
        gain: GAIN,
    }
}

#[test]
fn comparing_shows_the_edited_picture_the_original_or_both_halves() {
    let (after, before) = (solid(20, 10, RED), solid(20, 10, BLUE));
    let size = (20, 10);
    let shown = |mode, split| paint(size, (&after, 0), (&before, 0), mode, split, ACTUAL);
    assert!(shown(Compare::After, 8).iter().all(|&p| p == RED));
    assert!(shown(Compare::Original, 8).iter().all(|&p| p == BLUE));
    // 分屏：线左边是原图，右边是编辑后，每一行都一样
    let split = shown(Compare::Split, 8);
    for row in split.chunks(20) {
        assert!(row[..8].iter().all(|&p| p == BLUE), "{row:?}");
        assert!(row[8..].iter().all(|&p| p == RED), "{row:?}");
    }
}

#[test]
fn the_divider_at_either_end_leaves_one_side_only_and_never_goes_out_of_range() {
    let (after, before) = (solid(20, 10, RED), solid(20, 10, BLUE));
    let split = |x| {
        paint(
            (20, 10),
            (&after, 0),
            (&before, 0),
            Compare::Split,
            x,
            ACTUAL,
        )
    };
    assert!(split(0).iter().all(|&p| p == RED), "线在最左：全是编辑后");
    assert!(split(20).iter().all(|&p| p == BLUE), "线在最右：全是原图");
    assert_eq!(split(-30), split(0));
    assert_eq!(split(500), split(20));
}

#[test]
fn a_resized_original_lines_up_with_the_edited_picture() {
    // 编辑后缩小到一半：原图大一倍，但摆得和编辑后的图占同样大的屏幕范围
    let (after, before) = (solid(20, 10, RED), solid(40, 20, BLUE));
    let original = paint(
        (20, 10),
        (&after, 0),
        (&before, 0),
        Compare::Original,
        0,
        ACTUAL,
    );
    assert!(original.iter().all(|&p| p == BLUE), "原图铺满了同一块范围");
    let split = paint(
        (20, 10),
        (&after, 0),
        (&before, 0),
        Compare::Split,
        12,
        ACTUAL,
    );
    for row in split.chunks(20) {
        assert!(row[..12].iter().all(|&p| p == BLUE));
        assert!(row[12..].iter().all(|&p| p == RED));
    }
}

#[test]
fn a_cropped_original_shrinks_into_the_cropped_area_and_leaves_the_rest_empty() {
    // 裁成 10×10 摆在 20×10 的窗口中间；原图 40×20 缩进它的位置（宽高比不同，上下留白）
    let (after, before) = (solid(10, 10, RED), solid(40, 20, BLUE));
    let view = View {
        zoom: 1.0,
        ox: 5.0,
        oy: 0.0,
    };
    let buf = paint(
        (20, 10),
        (&after, 0),
        (&before, 0),
        Compare::Original,
        0,
        view,
    );
    let at = |x: usize, y: usize| buf[y * 20 + x];
    // 原图缩成 10×5，居中：x 在 5..15，y 在 2.5..7.5
    assert_eq!(at(10, 5), BLUE);
    assert_eq!(at(6, 4), BLUE);
    assert_eq!(at(13, 6), BLUE);
    // 范围之外、留白处都没画
    assert_eq!(at(2, 5), BLACK);
    assert_eq!(at(17, 5), BLACK);
    assert_eq!(at(10, 0), BLACK);
    assert_eq!(at(10, 9), BLACK);
}

#[test]
fn the_edited_side_follows_the_view_when_zoomed() {
    // 放大 2 倍并推到左上之外：编辑后的图按这个视图画，不受对比影响
    let (after, before) = (solid(10, 10, RED), solid(10, 10, BLUE));
    let view = View {
        zoom: 2.0,
        ox: -4.0,
        oy: -2.0,
    };
    let buf = paint((16, 16), (&after, 0), (&before, 0), Compare::Split, 8, view);
    let at = |x: usize, y: usize| buf[y * 16 + x];
    // 图占 x∈[-4,16)、y∈[-2,18)，覆盖了整个窗口
    assert_eq!(at(0, 0), BLUE);
    assert_eq!(at(7, 15), BLUE);
    assert_eq!(at(8, 0), RED);
    assert_eq!(at(15, 15), RED);
}

#[test]
fn frames_past_the_end_use_the_last_frame_of_each_side() {
    let after = solid(8, 4, RED);
    let before = frames(8, 4, &[GREEN, BLUE, 0xFFFFFF00]);
    // 编辑后只有一帧，原图有三帧：要看第 2 帧，两边各取自己有的
    let buf = paint((8, 4), (&after, 2), (&before, 2), Compare::Split, 4, ACTUAL);
    assert_eq!(buf[0], 0xFFFFFF00, "原图的第 3 帧");
    assert_eq!(buf[7], RED, "编辑后只有一帧，取它");
    // 帧号越界也不出错：取最后一帧
    let buf = paint(
        (8, 4),
        (&after, 99),
        (&before, 99),
        Compare::Original,
        0,
        ACTUAL,
    );
    assert_eq!(buf[0], 0xFFFFFF00);
}

#[test]
fn a_picture_smaller_than_the_window_leaves_the_background_alone() {
    let (after, before) = (solid(4, 4, RED), solid(4, 4, BLUE));
    let view = View {
        zoom: 1.0,
        ox: 6.0,
        oy: 3.0,
    };
    let buf = paint((16, 10), (&after, 0), (&before, 0), Compare::Split, 8, view);
    // 图在 x∈[6,10)：线左边（x<8）的两列是原图，右边的两列是编辑后，别处是底色
    assert_eq!(buf[4 * 16 + 6], BLUE);
    assert_eq!(buf[4 * 16 + 7], BLUE);
    assert_eq!(buf[4 * 16 + 8], RED);
    assert_eq!(buf[4 * 16 + 9], RED);
    assert_eq!(buf[4 * 16 + 5], BLACK);
    assert_eq!(buf[4 * 16 + 10], BLACK);
    assert_eq!(buf[2 * 16 + 7], BLACK);
}

// ---------- 画面上的标记 ----------

fn light(p: u32) -> bool {
    let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
    r >= 0xE0 && g >= 0xE0 && b >= 0xE0
}

#[test]
fn the_divider_is_a_light_line_across_the_whole_picture_with_a_knob_in_the_middle() {
    let (w, h, x) = (120usize, 80usize, 60i32);
    let bg = 0xFF808080;
    let mut buf = vec![bg; w * h];
    draw_divider(&mut Canvas::new(&mut buf, w, h), 14, x);
    let at = |x: i32, y: usize| buf[y * w + x as usize];
    // 线：x 与 x+1 两列，从上到下都是亮的
    for y in 0..h {
        assert!(light(at(x, y)), "第 {y} 行：{:08X}", at(x, y));
        assert!(light(at(x + 1, y)));
    }
    // 两侧各一圈暗边，再往外原样
    assert!(!light(at(x - 1, 0)) && at(x - 1, 0) != bg, "左边有暗边");
    assert!(!light(at(x + 2, 0)) && at(x + 2, 0) != bg, "右边有暗边");
    assert_eq!(at(x - 2, 0), bg);
    assert_eq!(at(x + 3, 0), bg);
    // 中间的握柄比线宽：线之外的地方也亮着
    assert!(light(at(x - 9, h / 2)) && light(at(x + 10, h / 2)));
    assert_eq!(at(x - 9, 2), bg, "握柄只在中间一小段");
}

#[test]
fn the_knob_carries_two_arrows_pointing_away_from_each_other() {
    let (w, h, x) = (120usize, 80usize, 60i32);
    let mut buf = vec![0xFF808080u32; w * h];
    draw_divider(&mut Canvas::new(&mut buf, w, h), 14, x);
    let dark = |p: u32| (p & 0xFF) < 0x40;
    // 握柄的竖直中线上：左边的箭头在线左、右边的在线右
    let mid = h / 2;
    let row: Vec<usize> = (0..w).filter(|&c| dark(buf[mid * w + c])).collect();
    assert!(row.iter().any(|&c| (c as i32) < x), "左边的箭头");
    assert!(row.iter().any(|&c| (c as i32) > x + 1), "右边的箭头");
    // 箭头尖朝外：外侧（尖）的一列比里侧（底）的一列矮；两个箭头左右对称
    let height_at = |c: usize| (0..h).filter(|&y| dark(buf[y * w + c])).count();
    let (left_tip, left_base) = (*row.iter().min().unwrap(), x as usize - 2);
    assert!(height_at(left_tip) < height_at(left_base));
    let (right_tip, right_base) = (*row.iter().max().unwrap(), x as usize + 3);
    assert!(height_at(right_tip) < height_at(right_base));
    assert_eq!(height_at(left_tip), height_at(right_tip));
    assert_eq!(height_at(left_base), height_at(right_base));
}

/// 左半一种颜色、右半另一种颜色的图。
fn halves(w: usize, h: usize, left: u32, right: u32) -> Picture {
    let px = (0..w * h)
        .map(|i| if i % w < w / 2 { left } else { right })
        .collect();
    Picture::from_decoded(Decoded::of(
        vec![codec::Frame {
            bmp: Bitmap::from_argb(w, h, px, true),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    ))
}

#[test]
fn the_difference_is_black_where_the_pictures_agree_and_bright_where_they_do_not() {
    let (w, h) = (20usize, 10usize);
    // 左半一样，右半红对绿：每个通道差的绝对值是 255、255、0，放大后封顶在 255
    let (after, before) = (halves(w, h, BLUE, RED), halves(w, h, BLUE, GREEN));
    let buf = paint(
        (w, h),
        (&after, 0),
        (&before, 0),
        Compare::Difference,
        0,
        ACTUAL,
    );
    for row in buf.chunks(w) {
        assert!(row[..w / 2].iter().all(|&p| p == BLACK), "{row:?}");
        assert!(row[w / 2..].iter().all(|&p| p == 0xFFFF_FF00), "{row:?}");
    }
    // 两张一模一样的图：全黑
    let same = paint(
        (w, h),
        (&after, 0),
        (&after, 0),
        Compare::Difference,
        0,
        ACTUAL,
    );
    assert!(same.iter().all(|&p| p == BLACK));
}

#[test]
fn the_difference_is_amplified_by_the_gain_and_never_wraps_around() {
    // 每个通道差 2：放大 4 倍是 8
    let (after, before) = (solid(6, 3, 0xFF10_1010), solid(6, 3, 0xFF12_1212));
    let buf = paint(
        (6, 3),
        (&after, 0),
        (&before, 0),
        Compare::Difference,
        0,
        ACTUAL,
    );
    assert!(buf.iter().all(|&p| p == 0xFF08_0808), "{buf:08x?}");
    // 谁减谁都一样
    let flipped = paint(
        (6, 3),
        (&before, 0),
        (&after, 0),
        Compare::Difference,
        0,
        ACTUAL,
    );
    assert_eq!(buf, flipped);
    // 差得再大也封顶在 255，不会绕回去变暗
    let (white, black) = (solid(6, 3, 0xFFFF_FFFF), solid(6, 3, BLACK));
    let buf = paint(
        (6, 3),
        (&white, 0),
        (&black, 0),
        Compare::Difference,
        0,
        ACTUAL,
    );
    assert!(buf.iter().all(|&p| p == 0xFFFF_FFFF));
}

#[test]
fn the_difference_of_a_resized_picture_lines_up_and_the_background_cancels_out() {
    // 一样的图缩小一半：摆在同一块范围里，差异是黑的
    let (after, before) = (solid(20, 10, RED), solid(40, 20, RED));
    let buf = paint(
        (20, 10),
        (&after, 0),
        (&before, 0),
        Compare::Difference,
        0,
        ACTUAL,
    );
    assert!(buf.iter().all(|&p| p == BLACK), "{buf:08x?}");
    // 图比窗口小：图之外两边垫的是同一个底色，差异也是黑的，只有图里不一样的地方亮
    let (after, before) = (solid(4, 4, RED), solid(4, 4, BLUE));
    let view = View {
        zoom: 1.0,
        ox: 6.0,
        oy: 6.0,
    };
    let bg = 0xFF33_6699;
    let mut buf = vec![bg; 16 * 16];
    let sides = Sides {
        after: (&after, 0),
        before: (&before, 0),
        bg,
        gain: 1,
    };
    let mode = Compare::Difference;
    paint_compare(&mut buf, (16, 16), &sides, mode, 0, view, Quality::Good);
    let at = |x: usize, y: usize| buf[y * 16 + x];
    assert_eq!(
        at(7, 7),
        0xFFFF_00FF,
        "图里：红对蓝，红、蓝两个通道各差 255"
    );
    assert_eq!(at(0, 0), BLACK, "图之外");
    assert_eq!(at(15, 15), BLACK, "图之外");
    assert_eq!(at(5, 8), BLACK, "图之外");
}

#[test]
fn the_difference_gets_a_label_with_its_gain_when_there_is_a_font() {
    let (w, h) = (300usize, 90usize);
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let field = Field::window(w as i32, 14);
    let buf = marked(w, h, &mut text, &marks(Compare::Difference, 150, field));
    let lit = buf.iter().filter(|&&p| p != BLACK).count();
    assert!(lit > 100, "左上角有一枚“差异”标签：{lit}");
    // 只有这一枚标签：没有分界线，右边半幅是空的
    let mut right_half = (0..h).flat_map(|y| (w / 2..w).map(move |x| (x, y)));
    assert!(right_half.all(|(x, y)| buf[y * w + x] == BLACK));
    // 窄得放不下就不画
    let narrow = Field::window(30, 14);
    let buf = marked(30, h, &mut text, &marks(Compare::Difference, 15, narrow));
    assert!(buf.iter().all(|&p| p == BLACK));
}

#[test]
fn a_long_file_name_is_shortened_to_fit_and_a_tiny_room_draws_nothing() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let em = 14;
    let chip = overlay::chip_size(&mut text, em, "").0;
    // 放得下就原样
    assert_eq!(
        fit_label(&mut text, em, "原图", 400).as_deref(),
        Some("原图")
    );
    // 放不下就从中间省略，省略后的字（加上标签的内边距）塞得进去
    let long = "参照图：一个非常非常非常长的文件名 2024-05-17 final (copy 3).png";
    let room = chip + 8 * em as i32;
    let fitted = fit_label(&mut text, em, long, room).expect("还放得下几个字");
    assert_ne!(fitted, long);
    assert!(fitted.contains('…'), "{fitted}");
    assert!(chip + text.width(&fitted, em) <= room, "{fitted}");
    // 窄得连几个字都留不下，或者连内边距都放不下：不画
    assert_eq!(fit_label(&mut text, em, long, chip + em as i32), None);
    assert_eq!(fit_label(&mut text, em, long, chip), None);
    assert_eq!(fit_label(&mut text, em, "原图", -50), None);
}

#[test]
fn a_split_view_against_a_reference_puts_each_name_on_its_own_side() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let (w, h) = (500usize, 120usize);
    let field = Field::window(w as i32, 14);
    let named = Marks {
        other: "参照图：a-very-long-reference-name-which-never-fits-at-all.png",
        this: "now.png",
        ..marks(Compare::Split, 300, field)
    };
    let buf = marked(w, h, &mut text, &named);
    let top = bar_height(14) as usize;
    let side = |range: std::ops::Range<usize>| {
        (top..top + 30)
            .flat_map(|y| range.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| buf[y * w + x] != BLACK && (x as i32 - 300).abs() > 12)
            .count()
    };
    assert!(side(0..300) > 50, "线左边有参照图的名字");
    assert!(side(300..w) > 50, "线右边有这张图的名字");
    // 右边那一枚靠着画面右边：线和它之间是空的，参照图那么长的名字没有越过线溢到这里来
    assert_eq!(side(300..380), 0, "左边的名字被截在线之内");
}

#[test]
fn nothing_is_drawn_on_the_edited_view_and_the_original_gets_a_label_when_there_is_a_font() {
    let (w, h) = (160usize, 90usize);
    let mut text = Text::new();
    let field = Field::window(w as i32, 14);
    let buf = marked(w, h, &mut text, &marks(Compare::After, 80, field));
    assert!(buf.iter().all(|&p| p == BLACK), "编辑后什么标记也没有");
    if !text.available() {
        eprintln!("没有找到系统字体，跳过标签");
        return;
    }
    let buf = marked(w, h, &mut text, &marks(Compare::Original, 80, field));
    let lit = buf.iter().filter(|&&p| p != BLACK).count();
    assert!(lit > 100, "左上角有一枚“原图”标签");
    // 标签只在左上角，而且在工具栏那一条的下面（工具栏露出来时不会盖住它）
    assert!(buf[(h - 1) * w + w - 1] == BLACK);
    assert!(buf[(h / 2) * w + w / 2] == BLACK);
    let bar = bar_height(14) as usize;
    assert!(
        buf[..bar * w].iter().all(|&p| p == BLACK),
        "工具栏那一条里不画标签"
    );
}

#[test]
fn a_split_view_labels_both_sides_but_drops_a_label_that_does_not_fit() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let (w, h) = (400usize, 120usize);
    let labelled = |split_x: i32| {
        let field = Field::window(w as i32, 14);
        let marks = marks(Compare::Split, split_x, field);
        let buf = marked(w, h, &mut Text::new(), &marks);
        // 标签所在的一条（工具栏那一条的下面）里，线之外亮起来的像素分在线的左边还是右边
        let top = bar_height(14) as usize;
        let band = |range: std::ops::Range<usize>| {
            (top..top + 30)
                .flat_map(|y| range.clone().map(move |x| (x, y)))
                // 线本身与中间的握柄（比线宽出十来个像素）不算标签
                .filter(|&(x, y)| buf[y * w + x] != BLACK && (x as i32 - split_x).abs() > 12)
                .count()
        };
        (band(0..split_x.max(0) as usize), band(split_x as usize..w))
    };
    let (left, right) = labelled(200);
    assert!(left > 50 && right > 50, "两边都有标签：{left} / {right}");
    // 线靠得很近的左边没有位置放“原图”
    let (left, right) = labelled(20);
    assert_eq!(left, 0, "放不下就不画");
    assert!(right > 50);
    // 线靠得很近的右边没有位置放“编辑后”
    let (left, right) = labelled(w as i32 - 20);
    assert!(left > 50);
    assert_eq!(right, 0);
}

#[test]
fn in_the_edit_view_the_labels_start_at_the_top_and_the_right_one_stays_inside_the_picture() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    // 画布 400 宽，其中画面那一块 300 宽（右边 100 是参数面板，随后盖在上面）
    let (w, h, picture_w) = (400usize, 120usize, 300i32);
    let marks = marks(Compare::Split, 150, Field::picture(picture_w));
    let buf = marked(w, h, &mut text, &marks);
    let lit = |x: usize, y: usize| buf[y * w + x] != BLACK;
    let side = |range: std::ops::Range<usize>| {
        (0..30)
            .flat_map(|y| range.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| lit(x, y) && (x as i32 - 150).abs() > 12)
            .count()
    };
    assert!(side(0..150) > 50, "线左边有“原图”");
    let right = side(150..picture_w as usize);
    assert!(right > 50, "线右边有“编辑后”，靠着画面那一块的右边");
    assert_eq!(side(picture_w as usize..w), 0, "不会画到画面那一块之外去");
    // 标签就在画布顶上不远处，没有给工具栏让开一条（画布本来就在工具栏下面）
    assert!(
        (0..bar_height(14) as usize).any(|y| (0..w).any(|x| lit(x, y))),
        "标签从画布顶上起"
    );
}

#[test]
fn the_edit_state_reads_as_one_short_line() {
    let line = |busy, dirty, undo, redo, compare| {
        EditState {
            busy,
            dirty,
            undo,
            redo,
            compare,
            base: Base::Original,
        }
        .text()
    };
    assert_eq!(line(false, false, 0, 0, Compare::After), "未改动");
    assert_eq!(
        line(false, true, 3, 0, Compare::After),
        "有未保存的修改 · 可撤销 3 步"
    );
    assert_eq!(
        line(false, false, 2, 1, Compare::After),
        "改动已保存 · 可撤销 2 步 · 可重做 1 步"
    );
    assert_eq!(
        line(true, true, 1, 0, Compare::Original),
        "正在处理… · 可撤销 1 步 · 对比：原图"
    );
    // 全撤销回去了：没有可撤销的，但有可重做的，也没有没存的修改
    assert_eq!(
        line(false, false, 0, 2, Compare::Split),
        "未改动 · 可重做 2 步 · 对比：分屏"
    );
}
