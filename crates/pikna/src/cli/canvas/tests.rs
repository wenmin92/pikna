use std::ffi::OsString;

use pikna_raster::{Extent, Fill, Filter};

use super::super::{parse, Command};
use crate::convert::Step;
use crate::edit::EditOp;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn run(list: &[&str]) -> Result<Vec<Step>, String> {
    let mut args = vec![OsString::from("convert"), OsString::from("a.png")];
    args.extend(list.iter().map(OsString::from));
    match parse(&args)? {
        Command::Convert(job) => Ok(job.steps),
        other => panic!("解析成了别的命令：{other:?}"),
    }
}

fn steps(list: &[&str]) -> Vec<Step> {
    run(list).expect("应当解析成功")
}

fn fails(list: &[&str]) -> String {
    run(list).expect_err("应当报错")
}

fn expand(left: usize, top: usize, right: usize, bottom: usize, fill: Fill) -> Step {
    Step::Edit(EditOp::Expand {
        left,
        top,
        right,
        bottom,
        fill,
    })
}

#[test]
fn one_margin_applies_to_all_four_sides_and_the_fill_defaults_to_white() {
    assert_eq!(
        steps(&["--expand", "10"]),
        [expand(10, 10, 10, 10, Fill::WHITE)]
    );
    assert_eq!(steps(&["--expand=7"]), [expand(7, 7, 7, 7, Fill::WHITE)]);
}

#[test]
fn two_margins_are_vertical_then_horizontal_and_four_run_clockwise_from_the_top() {
    assert_eq!(
        steps(&["--expand", "5,20"]),
        [expand(20, 5, 20, 5, Fill::WHITE)]
    );
    assert_eq!(
        steps(&["--expand", "1,2,3,4"]),
        [expand(4, 1, 2, 3, Fill::WHITE)]
    );
    // 只加一边也行，其余写 0
    assert_eq!(
        steps(&["--expand", "0,0,50,0"]),
        [expand(0, 0, 0, 50, Fill::WHITE)]
    );
}

#[test]
fn the_fill_comes_after_a_colon() {
    let cases = [
        ("transparent", Fill::TRANSPARENT),
        ("white", Fill::WHITE),
        ("BLACK", Fill::BLACK),
        ("gray", Fill::GRAY),
        ("grey", Fill::GRAY),
        ("edge", Fill::Edge),
        ("#336699", Fill::Color(0xFF33_6699)),
        ("#AABBCC", Fill::Color(0xFFAA_BBCC)),
        ("#33669980", Fill::Color(0x8033_6699)),
        ("#00000000", Fill::Color(0)),
    ];
    for (text, fill) in cases {
        let spec = format!("3,4:{text}");
        assert_eq!(
            steps(&["--expand", &spec]),
            [expand(4, 3, 4, 3, fill)],
            "{text}"
        );
    }
}

#[test]
fn bad_margins_and_fills_are_refused_with_the_option_named() {
    for bad in [
        "",
        "x",
        "-1",
        "10,",
        ",10",
        "1,2,3",
        "1,2,3,4,5",
        "32769",
        "0",
        "0,0",
        "0,0,0,0",
        "1.5",
    ] {
        let e = fails(&["--expand", bad]);
        assert!(e.contains("--expand"), "{bad}：{e}");
    }
    for bad in [
        "5:",
        "5:red",
        "5:#12",
        "5:#1234567",
        "5:336699",
        "5:#gggggg",
        "5:white:black",
    ] {
        let e = fails(&["--expand", bad]);
        assert!(e.contains("--expand"), "{bad}：{e}");
    }
    assert!(fails(&["--expand"]).contains("缺少参数"));
}

#[test]
fn pad_takes_a_ratio_and_an_optional_fill() {
    assert_eq!(
        steps(&["--pad", "1x1"]),
        [Step::Pad {
            a: 1,
            b: 1,
            fill: Fill::WHITE
        }]
    );
    assert_eq!(
        steps(&["--pad=16X9:transparent"]),
        [Step::Pad {
            a: 16,
            b: 9,
            fill: Fill::TRANSPARENT
        }]
    );
    assert_eq!(
        steps(&["--pad", "4x3:#000000"]),
        [Step::Pad {
            a: 4,
            b: 3,
            fill: Fill::Color(0xFF00_0000)
        }]
    );
    for bad in [
        "", "1", "1:1", "0x1", "1x0", "1001x1", "ax1", "1x", "x1", "1x1x1", "-1x2",
    ] {
        let e = fails(&["--pad", bad]);
        assert!(e.contains("--pad"), "{bad}：{e}");
    }
    assert!(fails(&["--pad", "1x1:nope"]).contains("--pad"));
}

fn rotate(centi: i32, extent: Extent, fill: Fill) -> Step {
    Step::Edit(EditOp::Rotate {
        centi,
        extent,
        fill,
        filter: Filter::Bicubic,
    })
}

#[test]
fn any_angle_turns_clockwise_into_an_expanded_white_canvas_by_default() {
    assert_eq!(
        steps(&["--rotate", "45"]),
        [rotate(4500, Extent::Expand, Fill::WHITE)]
    );
    assert_eq!(
        steps(&["--rotate=-12.5"]),
        [rotate(-1250, Extent::Expand, Fill::WHITE)]
    );
    // 精确到 0.01°，再多的位数四舍五入
    assert_eq!(
        steps(&["--rotate", "0.014"]),
        [rotate(1, Extent::Expand, Fill::WHITE)]
    );
    assert_eq!(
        steps(&["--rotate", "-359.99"]),
        [rotate(-35999, Extent::Expand, Fill::WHITE)]
    );
    // 小到四舍五入成 0：什么也不做
    assert!(steps(&["--rotate", "0.004"]).is_empty());
}

#[test]
fn canvas_and_fill_follow_the_angle_after_colons() {
    let cases = [
        ("10:keep", rotate(1000, Extent::Keep, Fill::WHITE)),
        ("10:CROP", rotate(1000, Extent::Crop, Fill::WHITE)),
        ("10:expand", rotate(1000, Extent::Expand, Fill::WHITE)),
        (
            "10:expand:transparent",
            rotate(1000, Extent::Expand, Fill::TRANSPARENT),
        ),
        (
            "-3.5:keep:#102030",
            rotate(-350, Extent::Keep, Fill::Color(0xFF10_2030)),
        ),
        ("2:keep:edge", rotate(200, Extent::Keep, Fill::Edge)),
        // 写了画布就是要重新取样，哪怕恰好是 90° 的倍数
        ("90:keep", rotate(9000, Extent::Keep, Fill::WHITE)),
        ("0:crop", rotate(0, Extent::Crop, Fill::WHITE)),
    ];
    for (spec, expected) in cases {
        assert_eq!(steps(&["--rotate", spec]), [expected], "{spec}");
    }
}

#[test]
fn whole_quarter_turns_without_options_only_move_pixels() {
    let right = || Step::Edit(EditOp::RotateRight);
    let left = || Step::Edit(EditOp::RotateLeft);
    assert_eq!(steps(&["--rotate", "90.0"]), [right()]);
    assert_eq!(steps(&["--rotate", "-270"]), [right()]);
    assert_eq!(steps(&["--rotate", "180"]), [right(), right()]);
    assert_eq!(steps(&["--rotate", "-180"]), [right(), right()]);
    assert_eq!(steps(&["--rotate", "270"]), [left()]);
    assert_eq!(steps(&["--rotate", "-90"]), [left()]);
    assert!(steps(&["--rotate", "360"]).is_empty());
    assert!(steps(&["--rotate", "-360"]).is_empty());
    assert!(steps(&["--rotate", "0"]).is_empty());
}

#[test]
fn bad_angles_canvases_and_fills_are_refused_with_the_option_named() {
    for bad in [
        "",
        "x",
        "361",
        "-360.5",
        "nan",
        "inf",
        "1,5",
        "10:",
        "10:sideways",
        "10:keep:",
        "10:keep:pink",
        "10:keep:#12",
        "10:keep:white:more",
        ":keep",
    ] {
        let e = fails(&["--rotate", bad]);
        assert!(e.contains("--rotate"), "{bad}：{e}");
    }
    assert!(fails(&["--rotate"]).contains("缺少参数"));
}

#[test]
fn expand_and_pad_keep_their_place_among_the_other_edits() {
    assert_eq!(
        steps(&[
            "--crop",
            "0,0,10,10",
            "--expand",
            "2",
            "--pad",
            "2x1",
            "--gray"
        ]),
        [
            Step::Edit(EditOp::Crop {
                x: 0,
                y: 0,
                w: 10,
                h: 10
            }),
            expand(2, 2, 2, 2, Fill::WHITE),
            Step::Pad {
                a: 2,
                b: 1,
                fill: Fill::WHITE
            },
            Step::Edit(EditOp::Effect(pikna_raster::Fx::Grayscale)),
        ]
    );
}

#[test]
fn in_english_the_canvas_options_explain_their_mistakes_in_english() {
    with_lang(Lang::En, || {
        let cases: [(&[&str], &str); 8] = [
            (
                &["--expand", "5:red"],
                "--expand: unknown fill “red”; use transparent, white, black, gray, edge or #RRGGBB",
            ),
            (
                &["--expand", "1,2,3"],
                "--expand: write the margins as N, vertical,horizontal or top,right,bottom,left, not “1,2,3”",
            ),
            (
                &["--expand", "0"],
                "--expand: all four margins are 0, so there is nothing to add",
            ),
            (&["--expand"], "--expand is missing its argument"),
            (
                &["--rotate", "10:sideways"],
                "--rotate: unknown canvas “sideways”; use expand, keep or crop",
            ),
            (
                &["--rotate", "10:keep:white:more"],
                "--rotate: write it as angle[:canvas[:fill]], not “10:keep:white:more”",
            ),
            (
                &["--pad", "wide"],
                "--pad: write the ratio as WIDTHxHEIGHT, like 1x1 or 16x9, not “wide”",
            ),
            (&["--rotate"], "--rotate is missing its argument"),
        ];
        for (list, want) in cases {
            let why = fails(list);
            assert!(why.contains(want), "{list:?}：{why}");
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
    });
}
