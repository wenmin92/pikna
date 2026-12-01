use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn view(zoom: f64, ox: f64, oy: f64) -> View {
    View { zoom, ox, oy }
}

/// 一张图在窗口里占的矩形：左、上、右、下。
fn footprint(v: View, size: (f64, f64)) -> (f64, f64, f64, f64) {
    (v.ox, v.oy, v.ox + size.0 * v.zoom, v.oy + size.1 * v.zoom)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

const ALL: [Compare; 4] = [
    Compare::After,
    Compare::Original,
    Compare::Split,
    Compare::Difference,
];

#[test]
fn the_four_ways_of_looking_take_turns_and_come_back_round() {
    let mut c = Compare::default();
    assert_eq!(c, Compare::After);
    assert!(!c.is_comparing());
    let seen: Vec<Compare> = (0..5)
        .map(|_| {
            c = c.next();
            c
        })
        .collect();
    assert_eq!(
        seen,
        [
            Compare::Original,
            Compare::Split,
            Compare::Difference,
            Compare::After,
            Compare::Original
        ]
    );
    for c in ALL {
        assert_eq!(c.is_comparing(), c != Compare::After, "{c:?}");
    }
}

#[test]
fn what_is_shown_needs_something_to_compare_with_and_no_open_panel() {
    for wanted in ALL {
        assert_eq!(effective(wanted, true, false), wanted);
        // 没有可比的（没改过、也没定参照）：只能看这张图
        assert_eq!(effective(wanted, false, false), Compare::After);
        // 面板开着：画面是面板的预览，对比让位
        assert_eq!(effective(wanted, true, true), Compare::After);
        assert_eq!(effective(wanted, false, true), Compare::After);
    }
}

#[test]
fn every_way_of_looking_says_what_it_is() {
    for base in [Base::Original, Base::Reference] {
        for c in ALL {
            let said = c.flash(base, 8);
            assert!(said.starts_with("对比："), "{c:?} {said}");
        }
        let split = Compare::Split.flash(base, 8);
        assert!(split.contains("拖"), "分屏要告诉用户线能拖：{split}");
        assert!(
            split.contains(base.other_name()) && split.contains(base.this_name()),
            "分屏说清左右各是什么：{split}"
        );
    }
    // 差异要说放大了几倍：差得少的地方才知道为什么也亮着
    assert!(Compare::Difference.flash(Base::Original, 12).contains("12"));
}

#[test]
fn the_other_side_is_named_after_what_it_is() {
    assert_eq!(Base::default(), Base::Original);
    assert_eq!(Base::Original.other_name(), "原图");
    assert_eq!(Base::Original.this_name(), "编辑后");
    assert_eq!(Base::Reference.other_name(), "参照图");
    assert_eq!(Base::Reference.this_name(), "这张图");
}

#[test]
fn every_way_of_looking_says_what_it_is_in_english_too() {
    with_lang(Lang::En, || {
        assert_eq!(Compare::After.flash(Base::Original, 8), "Compare: Edited");
        assert_eq!(
            Compare::Original.flash(Base::Original, 8),
            "Compare: Original"
        );
        assert_eq!(
            Compare::Split.flash(Base::Original, 8),
            "Compare: Original on the left, Edited on the right (drag the middle line to move it)"
        );
        assert_eq!(
            Compare::Split.flash(Base::Reference, 8),
            "Compare: Reference on the left, This image on the right (drag the middle line to move it)"
        );
        assert_eq!(
            Compare::Difference.flash(Base::Original, 12),
            "Compare: difference (amplified 12×; brighter means a bigger difference)"
        );
        for base in [Base::Original, Base::Reference] {
            for name in [base.other_name(), base.this_name()] {
                assert!(!has_cjk(name), "{name}");
            }
        }
    });
}

#[test]
fn the_divider_stays_inside_the_window_with_a_margin() {
    assert_eq!(split_x(DEFAULT_SPLIT, 800), 400);
    assert_eq!(split_x(0.0, 800), (800.0 * MIN_SPLIT).round() as i32);
    assert_eq!(split_x(1.0, 800), (800.0 * MAX_SPLIT).round() as i32);
    assert_eq!(split_x(-3.0, 800), split_x(0.0, 800));
    assert_eq!(split_x(0.5, 0), 0, "没有宽度的窗口不出错");
}

#[test]
fn dragging_the_divider_follows_the_pointer_and_clamps() {
    assert!((split_at(200.0, 800) - 0.25).abs() < 1e-6);
    assert_eq!(split_at(-50.0, 800), MIN_SPLIT);
    assert_eq!(split_at(5000.0, 800), MAX_SPLIT);
    assert_eq!(split_at(10.0, 0), DEFAULT_SPLIT);
    assert_eq!(split_at(10.0, -5), DEFAULT_SPLIT);
    // 拖到哪里，线就在哪里（夹边之内）
    for x in [60.0, 300.0, 555.0, 740.0] {
        let at = split_x(split_at(x, 800), 800);
        assert!((f64::from(at) - x).abs() <= 1.0, "{x} -> {at}");
    }
}

#[test]
fn the_divider_is_grabbed_from_a_little_either_side_and_not_further() {
    let reach = grab_reach(14);
    assert!(reach >= 4);
    assert!(near_divider(400.0, 400, reach));
    assert!(near_divider(400.0 - f64::from(reach), 400, reach));
    assert!(near_divider(400.0 + f64::from(reach), 400, reach));
    assert!(!near_divider(400.0 + f64::from(reach) + 1.0, 400, reach));
    assert!(!near_divider(100.0, 400, reach));
    // 字再小也抓得住
    assert!(grab_reach(1) >= 4);
}

#[test]
fn a_picture_of_the_same_size_is_shown_with_exactly_the_same_view() {
    let v = view(1.75, -33.5, 12.25);
    assert_eq!(original_view(v, (640.0, 480.0), (640.0, 480.0)), v);
}

#[test]
fn a_resized_original_covers_the_same_part_of_the_window() {
    // 编辑后缩到一半大：原图尺寸翻倍，缩放减半，屏幕上占的位置一模一样
    let shown = view(2.0, 30.0, 20.0);
    let edited = (500.0, 250.0);
    let original = (1000.0, 500.0);
    let o = original_view(shown, edited, original);
    let (a, b) = (footprint(shown, edited), footprint(o, original));
    assert!(close(a.0, b.0) && close(a.1, b.1) && close(a.2, b.2) && close(a.3, b.3));
    assert!(close(o.zoom, 1.0));
}

#[test]
fn an_original_that_was_cropped_is_shrunk_into_the_cropped_result() {
    // 裁成 200×100，原图是 1000×500（同一个宽高比）：整张原图缩进裁剪结果的位置
    let shown = view(3.0, 10.0, 40.0);
    let o = original_view(shown, (200.0, 100.0), (1000.0, 500.0));
    assert!(close(o.zoom, 0.6));
    let (a, b) = (
        footprint(shown, (200.0, 100.0)),
        footprint(o, (1000.0, 500.0)),
    );
    assert!(close(a.0, b.0) && close(a.2, b.2) && close(a.1, b.1) && close(a.3, b.3));
}

#[test]
fn an_original_of_another_shape_is_contained_and_centered() {
    // 编辑后 300×300，原图 600×200：按宽度装进去（缩放 0.5），上下留白，中心对齐
    let shown = view(1.0, 100.0, 50.0);
    let o = original_view(shown, (300.0, 300.0), (600.0, 200.0));
    assert!(close(o.zoom, 0.5));
    let (a, b) = (
        footprint(shown, (300.0, 300.0)),
        footprint(o, (600.0, 200.0)),
    );
    assert!(close(a.0, b.0) && close(a.2, b.2), "宽度一致");
    assert!(b.1 > a.1 && b.3 < a.3, "高度比它小，留白在上下");
    assert!(close((a.1 + a.3) / 2.0, (b.1 + b.3) / 2.0), "中心对齐");
}

#[test]
fn a_rotated_original_keeps_its_center_where_the_edited_one_is() {
    // 向右转 90°：2000×3000 对 3000×2000
    let shown = view(0.25, 7.0, 3.0);
    let (edited, original) = ((2000.0, 3000.0), (3000.0, 2000.0));
    let o = original_view(shown, edited, original);
    let (a, b) = (footprint(shown, edited), footprint(o, original));
    assert!(close((a.0 + a.2) / 2.0, (b.0 + b.2) / 2.0));
    assert!(close((a.1 + a.3) / 2.0, (b.1 + b.3) / 2.0));
    // 原图没有超出编辑后的图占的范围
    assert!(b.0 >= a.0 - 1e-9 && b.2 <= a.2 + 1e-9 && b.1 >= a.1 - 1e-9 && b.3 <= a.3 + 1e-9);
}

#[test]
fn an_expanded_canvas_puts_the_smaller_original_in_the_middle() {
    let shown = view(1.0, 0.0, 0.0);
    let o = original_view(shown, (800.0, 600.0), (400.0, 300.0));
    assert!(close(o.zoom, 2.0), "原图小一半：放大到占同样大的屏幕范围");
    // 同一个比例的话占满：位置完全一致
    let (a, b) = (
        footprint(shown, (800.0, 600.0)),
        footprint(o, (400.0, 300.0)),
    );
    assert!(close(a.0, b.0) && close(a.2, b.2) && close(a.1, b.1) && close(a.3, b.3));
}

#[test]
fn a_degenerate_original_leaves_the_view_alone() {
    let v = view(1.0, 5.0, 5.0);
    assert_eq!(original_view(v, (10.0, 10.0), (0.0, 20.0)), v);
    assert_eq!(original_view(v, (10.0, 10.0), (20.0, 0.0)), v);
    assert_eq!(original_view(v, (0.0, 0.0), (20.0, 20.0)), v);
}
