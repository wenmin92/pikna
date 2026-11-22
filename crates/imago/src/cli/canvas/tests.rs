use std::ffi::OsString;

use imago_raster::Fill;

use super::super::{parse, Command};
use crate::convert::Step;
use crate::edit::EditOp;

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
            Step::Edit(EditOp::Effect(imago_raster::Fx::Grayscale)),
        ]
    );
}
