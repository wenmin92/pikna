use super::{
    auto_levels, auto_range, balance, balance_lut, identity, levels, levels_lut, tone, tone_lut,
};
use crate::fx::tests::{assert_premultiplied, noise, rgb_at, solid};
use crate::fx::Channel;
use crate::Bitmap;

fn one(r: u8, g: u8, b: u8) -> Bitmap {
    Bitmap::from_rgb8(1, 1, &[r, g, b])
}

fn rgb(b: &Bitmap) -> (u32, u32, u32) {
    rgb_at(b, 0, 0)
}

/// 一行 256 个灰度：第 `i` 个像素的灰度就是 `i`。
fn ramp() -> Bitmap {
    let row: Vec<u8> = (0..=255).collect();
    Bitmap::from_gray8(256, 1, &row)
}

fn blues(b: &Bitmap) -> Vec<u32> {
    b.px.iter().map(|p| p & 0xFF).collect()
}

fn never_reverses(lut: &[u8; 256]) -> bool {
    lut.windows(2).all(|w| w[0] <= w[1])
}

// ---------- 色阶 ----------

#[test]
fn levels_pin_the_ends_and_spread_the_middle_evenly() {
    let lut = levels_lut(50, 200, 100);
    assert_eq!((lut[0], lut[50]), (0, 0), "黑点及以下是黑的");
    assert_eq!((lut[200], lut[255]), (255, 255), "白点及以上是白的");
    // 黑点到白点之间线性铺开：100 在 [50, 200] 的三分之一处
    assert_eq!(lut[100], 85);
    assert_eq!(lut[125], 128, "正中间 127.5 进到 128");
    assert!(never_reverses(&lut));
}

#[test]
fn neutral_levels_are_the_identity_curve() {
    assert_eq!(levels_lut(0, 255, 100), identity());
    let img = noise(13, 9, 3, false);
    assert_eq!(levels(&img, Channel::All, 0, 255, 100).px, img.px);
}

#[test]
fn gamma_lifts_or_sinks_the_middle_but_not_the_ends() {
    let (lift, sink) = (levels_lut(0, 255, 200), levels_lut(0, 255, 50));
    assert!(lift[128] > 128 + 20, "{}", lift[128]);
    assert!(sink[128] < 128 - 20, "{}", sink[128]);
    for lut in [lift, sink] {
        assert_eq!((lut[0], lut[255]), (0, 255));
        assert!(never_reverses(&lut));
    }
}

#[test]
fn nonsense_points_and_gammas_are_pulled_into_range() {
    // 白点不比黑点大：把白点推到黑点之上，曲线照样不倒退
    for (black, white, gamma) in [
        (200, 100, 100),
        (100, 100, 100),
        (254, 0, 100),
        (255, 255, 100),
        (4000, 9000, 100),
        (0, 255, 0),
        (0, 255, 100_000),
    ] {
        let lut = levels_lut(black, white, gamma);
        assert!(never_reverses(&lut), "{black} {white} {gamma}");
        assert_eq!(lut[255], 255, "{black} {white} {gamma}");
    }
    // 黑点最大 254、白点最小比黑点大 1：只有 255 是白的
    let lut = levels_lut(254, 0, 100);
    assert_eq!((lut[253], lut[254], lut[255]), (0, 0, 255));
}

#[test]
fn a_single_channel_is_the_only_one_that_changes() {
    let img = one(100, 100, 100);
    // 红：黑点 50、白点 150，100 正好在中间
    let red = levels(&img, Channel::Red, 50, 150, 100);
    assert_eq!(rgb(&red), (128, 100, 100));
    let green = levels(&img, Channel::Green, 50, 150, 100);
    assert_eq!(rgb(&green), (100, 128, 100));
    let blue = levels(&img, Channel::Blue, 50, 150, 100);
    assert_eq!(rgb(&blue), (100, 100, 128));
    let all = levels(&img, Channel::All, 50, 150, 100);
    assert_eq!(rgb(&all), (128, 128, 128));
}

#[test]
fn levels_follow_the_curve_pixel_by_pixel() {
    let lut = levels_lut(50, 200, 130);
    assert_eq!(
        blues(&levels(&ramp(), Channel::All, 50, 200, 130)),
        lut.iter().map(|&v| u32::from(v)).collect::<Vec<_>>()
    );
}

// ---------- 自动色阶 ----------

#[test]
fn the_auto_range_drops_a_few_stray_pixels_at_either_end() {
    // 1000 个像素：一个死黑点、一个亮斑，其余在 100..=150 之间
    let gray: Vec<u8> = (0..1000)
        .map(|i| match i {
            0 => 0,
            999 => 255,
            i => 100 + (i % 51) as u8,
        })
        .collect();
    let img = Bitmap::from_gray8(1000, 1, &gray);
    // 每头舍掉 0.5%（5 个像素）：那一黑一白都不算
    assert_eq!(auto_range(&img, Channel::All), Some((100, 150)));
    assert_eq!(auto_range(&img, Channel::Red), Some((100, 150)));
}

#[test]
fn a_small_image_loses_nothing_to_the_clip() {
    // 5 个像素的 0.5% 不到一个像素：最暗与最亮的就是黑点与白点
    let img = Bitmap::from_gray8(5, 1, &[10, 20, 30, 40, 50]);
    assert_eq!(auto_range(&img, Channel::All), Some((10, 50)));
}

#[test]
fn the_auto_range_of_one_channel_looks_only_at_that_channel() {
    let img = Bitmap::from_rgb8(2, 1, &[10, 100, 200, 60, 150, 240]);
    assert_eq!(auto_range(&img, Channel::Red), Some((10, 60)));
    assert_eq!(auto_range(&img, Channel::Green), Some((100, 150)));
    assert_eq!(auto_range(&img, Channel::Blue), Some((200, 240)));
    // 三个通道的直方图加在一起：最暗是红的 10，最亮是蓝的 240
    assert_eq!(auto_range(&img, Channel::All), Some((10, 240)));
}

#[test]
fn nothing_to_stretch_gives_no_range() {
    // 每个通道都只有一种值
    let flat = solid(6, 6, 0xFF33_6699);
    for channel in [Channel::Red, Channel::Green, Channel::Blue] {
        assert_eq!(auto_range(&flat, channel), None, "{channel:?}");
    }
    // 三个通道的值合在一起还是有范围的
    assert_eq!(auto_range(&flat, Channel::All), Some((0x33, 0x99)));
    // 没有像素、全透明的像素没有颜色，都没有范围
    let empty = Bitmap::from_argb(0, 0, vec![], true);
    let clear = Bitmap::from_argb(3, 3, vec![0; 9], false);
    for img in [&empty, &clear] {
        for channel in Channel::ALL {
            assert_eq!(auto_range(img, channel), None, "{channel:?}");
        }
    }
}

#[test]
fn auto_levels_stretch_every_channel_by_itself() {
    // 三个通道的范围各不相同：50..=100、100..=200、20..=170
    let rgb_row: Vec<u8> = (0..=50u8)
        .flat_map(|i| [50 + i, 100 + 2 * i, 20 + 3 * i])
        .collect();
    let img = Bitmap::from_rgb8(51, 1, &rgb_row);
    let out = auto_levels(&img);
    assert_eq!(rgb_at(&out, 0, 0), (0, 0, 0));
    assert_eq!(rgb_at(&out, 50, 0), (255, 255, 255));
    // 中间那个像素在每个通道的范围里都正好在一半（127.5 进到 128）
    assert_eq!(rgb_at(&out, 25, 0), (128, 128, 128));
    assert_premultiplied(&out);
}

#[test]
fn auto_levels_leave_a_flat_channel_alone() {
    // 红色处处是 77，绿与蓝在变
    let row: Vec<u8> = (0..20u8).flat_map(|i| [77, 30 + i, 100 + 5 * i]).collect();
    let img = Bitmap::from_rgb8(20, 1, &row);
    let out = auto_levels(&img);
    assert!(
        (0..20).all(|x| rgb_at(&out, x, 0).0 == 77),
        "红色没有范围可拉"
    );
    assert_eq!(rgb_at(&out, 0, 0), (77, 0, 0));
    assert_eq!(rgb_at(&out, 19, 0), (77, 255, 255));
}

#[test]
fn auto_levels_of_a_flat_picture_change_nothing() {
    let flat = solid(5, 5, 0xFF33_6699);
    assert_eq!(auto_levels(&flat).px, flat.px);
    let clear = Bitmap::from_argb(2, 2, vec![0; 4], false);
    assert_eq!(auto_levels(&clear).px, clear.px);
}

// ---------- 明暗域 ----------

#[test]
fn neutral_sliders_are_the_identity_curve() {
    assert_eq!(tone_lut(0, 0), identity());
    assert_eq!(balance_lut(0), identity());
}

#[test]
fn shadows_move_the_dark_end_and_highlights_the_bright_end() {
    let (dark, bright) = (32usize, 224usize);
    // 暗部提亮：暗的升得多，亮的几乎不动
    let lift = tone_lut(100, 0);
    assert!(lift[dark] >= 32 + 30, "{}", lift[dark]);
    assert!(lift[bright].abs_diff(224) <= 2, "{}", lift[bright]);
    // 暗部压暗
    let sink = tone_lut(-100, 0);
    assert!(sink[dark] <= 32 - 20, "{}", sink[dark]);
    assert!(sink[bright].abs_diff(224) <= 2, "{}", sink[bright]);
    // 亮部压暗：亮的降得多，暗的几乎不动
    let calm = tone_lut(0, -100);
    assert!(calm[bright] <= 224 - 12, "{}", calm[bright]);
    assert!(calm[dark].abs_diff(32) <= 2, "{}", calm[dark]);
    // 亮部提亮
    let blaze = tone_lut(0, 100);
    assert!(blaze[bright] >= 224 + 8, "{}", blaze[bright]);
    assert!(blaze[dark].abs_diff(32) <= 2, "{}", blaze[dark]);
}

#[test]
fn the_tone_curve_keeps_black_and_white_and_never_reverses() {
    for shadows in (-100..=100).step_by(25) {
        for highlights in (-100..=100).step_by(25) {
            let lut = tone_lut(shadows, highlights);
            assert_eq!((lut[0], lut[255]), (0, 255), "{shadows} {highlights}");
            assert!(never_reverses(&lut), "{shadows} {highlights}");
        }
    }
}

#[test]
fn tone_keeps_the_hue_and_the_saturation() {
    // 三个分量按同一比例缩放：暗红棕 (40, 20, 10) 提亮之后还是 4:2:1
    let out = tone(&one(40, 20, 10), 100, 0);
    let (r, g, b) = rgb(&out);
    assert!(r > 80, "提亮了：{r}");
    assert!(
        r.abs_diff(2 * g) <= 2 && g.abs_diff(2 * b) <= 2,
        "{r} {g} {b}"
    );
    // 纯黑、纯白不动，灰色仍是灰色
    for v in [0u8, 255] {
        let want = u32::from(v);
        let out = tone(&one(v, v, v), 100, -100);
        assert_eq!(rgb(&out), (want, want, want));
    }
    let (r, g, b) = rgb(&tone(&one(90, 90, 90), 80, 0));
    assert!(r == g && g == b && r > 90, "{r} {g} {b}");
}

#[test]
fn wild_tone_sliders_are_clamped() {
    let img = noise(11, 7, 4, true);
    assert_eq!(tone(&img, 5000, -5000).px, tone(&img, 100, -100).px);
}

// ---------- 色彩平衡 ----------

#[test]
fn balance_moves_the_middle_most_and_leaves_black_and_white() {
    let up = balance_lut(100);
    assert_eq!((up[0], up[255]), (0, 255));
    assert_eq!(up[128], 192, "中间调偏 64 级");
    assert_eq!(up[64], 112);
    let down = balance_lut(-100);
    assert_eq!((down[0], down[255]), (0, 255));
    assert_eq!(down[128], 64);
    for lut in [up, down] {
        assert!(never_reverses(&lut));
    }
    // 半个滑块偏一半
    assert_eq!(balance_lut(50)[128], 160);
}

#[test]
fn balance_only_moves_the_channels_it_names() {
    let img = one(128, 128, 128);
    assert_eq!(rgb(&balance(&img, 100, 0, 0)), (192, 128, 128));
    assert_eq!(rgb(&balance(&img, 0, -100, 0)), (128, 64, 128));
    assert_eq!(rgb(&balance(&img, 0, 0, 100)), (128, 128, 192));
    assert_eq!(rgb(&balance(&img, 100, -100, 100)), (192, 64, 192));
}

#[test]
fn wild_balance_sliders_are_clamped() {
    let img = noise(11, 7, 5, true);
    assert_eq!(
        balance(&img, 9000, -9000, 0).px,
        balance(&img, 100, -100, 0).px
    );
}
