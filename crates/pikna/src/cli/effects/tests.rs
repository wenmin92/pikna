use std::ffi::OsString;

use pikna_raster::{Channel, Fx};

use super::super::{effect, parse, Command};
use crate::convert::Step;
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

#[test]
fn denoise_takes_a_radius_and_an_optional_strength() {
    assert_eq!(
        steps(&["--denoise", "2"]),
        [effect(Fx::Denoise {
            radius: 2,
            amount: 100
        })]
    );
    assert_eq!(
        steps(&["--denoise=3,50"]),
        [effect(Fx::Denoise {
            radius: 3,
            amount: 50
        })]
    );
    for bad in ["0", "17", "1,0", "1,101", "x", "", "1,2,3"] {
        let e = fails(&["--denoise", bad]);
        assert!(e.contains("--denoise"), "{bad}：{e}");
    }
}

#[test]
fn soft_focus_radius_may_have_a_fraction() {
    assert_eq!(
        steps(&["--soft-focus", "8"]),
        [effect(Fx::SoftFocus {
            radius: 80,
            amount: 60
        })]
    );
    assert_eq!(
        steps(&["--soft-focus", "2.5,30"]),
        [effect(Fx::SoftFocus {
            radius: 25,
            amount: 30
        })]
    );
    for bad in ["0", "100.5", "5,0", "5,101", "a"] {
        assert!(
            fails(&["--soft-focus", bad]).contains("--soft-focus"),
            "{bad}"
        );
    }
}

#[test]
fn diffuse_and_oil_paint() {
    assert_eq!(
        steps(&["--diffuse", "6"]),
        [effect(Fx::Diffuse { distance: 6 })]
    );
    assert_eq!(
        steps(&["--oil-paint", "4"]),
        [effect(Fx::OilPaint {
            radius: 4,
            levels: 24
        })]
    );
    assert_eq!(
        steps(&["--oil-paint", "2,48"]),
        [effect(Fx::OilPaint {
            radius: 2,
            levels: 48
        })]
    );
    for bad in ["0", "101", "1.5"] {
        assert!(fails(&["--diffuse", bad]).contains("--diffuse"), "{bad}");
    }
    for bad in ["0", "17", "3,1", "3,65", "1,2,3"] {
        assert!(
            fails(&["--oil-paint", bad]).contains("--oil-paint"),
            "{bad}"
        );
    }
}

#[test]
fn tint_takes_a_hue_and_an_optional_density_and_a_full_turn_is_red_again() {
    assert_eq!(
        steps(&["--tint", "30"]),
        [effect(Fx::Tint {
            hue: 30,
            density: 25
        })]
    );
    assert_eq!(
        steps(&["--tint", "210,60"]),
        [effect(Fx::Tint {
            hue: 210,
            density: 60
        })]
    );
    assert_eq!(
        steps(&["--tint", "360,10"]),
        [effect(Fx::Tint {
            hue: 0,
            density: 10
        })]
    );
    for bad in ["361", "-1", "30,0", "30,101", "30,1,1"] {
        assert!(fails(&["--tint", bad]).contains("--tint"), "{bad}");
    }
}

#[test]
fn replace_color_needs_three_items_and_a_change() {
    assert_eq!(
        steps(&["--replace-color", "200,40,120"]),
        [effect(Fx::Recolor {
            hue: 200,
            range: 40,
            shift: 120,
            saturation: 0,
            lightness: 0
        })]
    );
    assert_eq!(
        steps(&["--replace-color=0,30,-60,20,-10"]),
        [effect(Fx::Recolor {
            hue: 0,
            range: 30,
            shift: -60,
            saturation: 20,
            lightness: -10
        })]
    );
    // 360 度就是 0 度
    assert_eq!(
        steps(&["--replace-color", "360,30,10"]),
        steps(&["--replace-color", "0,30,10"])
    );
    // 只调饱和度或明度也行
    assert!(run(&["--replace-color", "10,30,0,50"]).is_ok());
    assert!(run(&["--replace-color", "10,30,0,0,-20"]).is_ok());
    for bad in [
        "200,40",
        "200,0,10",
        "200,181,10",
        "200,40,181",
        "200,40,10,101",
        "200,40,10,0,-101",
        "200,40,0",
        "200,40,0,0,0",
        "200,40,10,0,0,1",
        "",
    ] {
        assert!(
            fails(&["--replace-color", bad]).contains("--replace-color"),
            "{bad}"
        );
    }
}

#[test]
fn levels_takes_two_points_then_an_optional_gamma_and_channel() {
    assert_eq!(
        steps(&["--levels", "20,230"]),
        [effect(Fx::Levels {
            channel: Channel::All,
            black: 20,
            white: 230,
            gamma: 100
        })]
    );
    assert_eq!(
        steps(&["--levels=10,240,1.4,green"]),
        [effect(Fx::Levels {
            channel: Channel::Green,
            black: 10,
            white: 240,
            gamma: 140
        })]
    );
    // 只调伽马：黑点白点留在原位
    assert_eq!(
        steps(&["--levels", "0,255,0.8"]),
        [effect(Fx::Levels {
            channel: Channel::All,
            black: 0,
            white: 255,
            gamma: 80
        })]
    );
    // 只拉某一个通道（白点收到 200）也行
    assert!(run(&["--levels", "0,200,1,blue"]).is_ok());
    // 通道可以只写首字母，不分大小写，两边的空白不要紧
    for (text, want) in [
        ("a", Channel::All),
        ("R", Channel::Red),
        ("g", Channel::Green),
        ("BLUE", Channel::Blue),
        (" b ", Channel::Blue),
    ] {
        assert_eq!(
            steps(&["--levels", &format!("5,250,1,{text}")]),
            [effect(Fx::Levels {
                channel: want,
                black: 5,
                white: 250,
                gamma: 100
            })],
            "{text}"
        );
    }
}

#[test]
fn levels_rejects_points_out_of_order_or_range_and_a_do_nothing_setting() {
    for bad in [
        "",
        "20",
        "255,255",
        "-1,200",
        "0,256",
        "255,1",
        "100,100",
        "101,100",
        "20,230,0.09",
        "20,230,3.1",
        "20,230,x",
        "20,230,1,alpha",
        "20,230,1,",
        "20,230,1,red,1",
        // 三项都在原位：当作写错了
        "0,255",
        "0,255,1",
        "0,255,1,red",
    ] {
        assert!(fails(&["--levels", bad]).contains("--levels"), "{bad}");
    }
    assert!(fails(&["--levels"]).contains("缺少参数"));
}

#[test]
fn auto_levels_is_a_plain_flag_that_keeps_its_place_in_the_order() {
    assert_eq!(steps(&["--auto-levels"]), [effect(Fx::AutoLevels)]);
    assert_eq!(
        steps(&["--denoise", "1", "--auto-levels", "--gray"]),
        [
            effect(Fx::Denoise {
                radius: 1,
                amount: 100
            }),
            effect(Fx::AutoLevels),
            effect(Fx::Grayscale),
        ]
    );
}

#[test]
fn shadows_and_highlights_merge_into_one_step_at_the_first_one() {
    assert_eq!(
        steps(&["--shadows", "30"]),
        [effect(Fx::Tone {
            shadows: 30,
            highlights: 0
        })]
    );
    assert_eq!(
        steps(&["--highlights=-45"]),
        [effect(Fx::Tone {
            shadows: 0,
            highlights: -45
        })]
    );
    assert_eq!(
        steps(&[
            "--gray",
            "--highlights",
            "-20",
            "--blur",
            "2",
            "--shadows=40"
        ]),
        [
            effect(Fx::Grayscale),
            effect(Fx::Tone {
                shadows: 40,
                highlights: -20
            }),
            effect(Fx::Blur { radius: 20 }),
        ]
    );
    for bad in ["101", "-101", "x", "1.5", ""] {
        assert!(fails(&["--shadows", bad]).contains("--shadows"), "{bad}");
        assert!(
            fails(&["--highlights", bad]).contains("--highlights"),
            "{bad}"
        );
    }
}

#[test]
fn balance_takes_up_to_three_items_and_needs_a_change() {
    assert_eq!(
        steps(&["--balance", "20"]),
        [effect(Fx::Balance {
            red: 20,
            green: 0,
            blue: 0
        })]
    );
    assert_eq!(
        steps(&["--balance=-10,30"]),
        [effect(Fx::Balance {
            red: -10,
            green: 30,
            blue: 0
        })]
    );
    assert_eq!(
        steps(&["--balance", "0,0,-100"]),
        [effect(Fx::Balance {
            red: 0,
            green: 0,
            blue: -100
        })]
    );
    assert_eq!(
        steps(&["--balance", "100,-100,100"]),
        [effect(Fx::Balance {
            red: 100,
            green: -100,
            blue: 100
        })]
    );
    for bad in [
        "", "0", "0,0,0", "101", "0,-101", "0,0,101", "1,2,3,4", "x", "1.5",
    ] {
        assert!(fails(&["--balance", bad]).contains("--balance"), "{bad}");
    }
}

#[test]
fn equalize_is_a_plain_flag_and_all_of_them_keep_the_command_line_order() {
    assert_eq!(steps(&["--equalize"]), [effect(Fx::Equalize)]);
    assert_eq!(
        steps(&["--equalize", "--diffuse", "3", "--gray", "--denoise", "1"]),
        [
            effect(Fx::Equalize),
            effect(Fx::Diffuse { distance: 3 }),
            effect(Fx::Grayscale),
            effect(Fx::Denoise {
                radius: 1,
                amount: 100
            }),
        ]
    );
    assert!(fails(&["--denoise"]).contains("缺少参数"));
}

#[test]
fn in_english_the_effect_options_explain_their_mistakes_in_english() {
    with_lang(Lang::En, || {
        let cases: [(&[&str], &str); 12] = [
            (&["--denoise"], "--denoise is missing its argument"),
            (
                &["--denoise", "17"],
                "--denoise radius: 17 is out of range (1 to 16)",
            ),
            (
                &["--denoise", "1,2,3"],
                "--denoise: “1,2,3” takes at most 2 values: radius,strength",
            ),
            (
                &["--soft-focus", "0"],
                "--soft-focus radius: 0 is out of range (0.1 to 100)",
            ),
            (
                &["--oil-paint", "3,1"],
                "--oil-paint levels: 1 is out of range (2 to 64)",
            ),
            (
                &["--tint", "30,0"],
                "--tint density: 0 is out of range (1 to 100)",
            ),
            (
                &["--levels", "5"],
                "--levels: “5” needs at least two values: black,white",
            ),
            (
                &["--levels", "200,100"],
                "--levels: black (200) must be lower than white (100)",
            ),
            (
                &["--levels", "0,255,1"],
                "--levels: black 0, white 255 and gamma 1 change nothing",
            ),
            (
                &["--levels", "0,255,1,purple"],
                "--levels channel: unknown “purple” (available: all red green blue, or a r g b)",
            ),
            (
                &["--balance", "0"],
                "--balance: all three values are 0, so nothing would change",
            ),
            (
                &["--replace-color", "30,40,0"],
                "--replace-color: change at least one of hue shift, saturation and lightness, otherwise nothing would change",
            ),
        ];
        for (list, want) in cases {
            let why = fails(list);
            assert!(why.contains(want), "{list:?}：{why}");
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
        let few = fails(&["--replace-color", "30,40"]);
        assert!(
            few.contains("needs at least three values: target hue,range,hue shift"),
            "{few}"
        );
        for list in [
            &["--sharpen", "1,2,3,4"][..],
            &["--blur"],
            &["--sharpen", "0"],
        ] {
            let why = fails(list);
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
    });
}
