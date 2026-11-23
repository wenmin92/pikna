use std::ffi::OsString;

use pikna_raster::Fx;

use super::super::{effect, parse, Command};
use crate::convert::Step;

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
