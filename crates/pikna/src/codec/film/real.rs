//! DPX 与 Cineon 的真实文件（在 `tests/fixtures/` 的 `quad.*` 与 `film/` 里）。
//!
//! - `quad.dpx`、`quad-a.dpx`、`quad.cin`：ImageMagick 写的四象限图。
//! - `film/nuke-bars.dpx`、`film/nuke-alpha.dpx`、`film/checker.cin`：OpenImageIO-images（Apache-2.0）里 Nuke 写的测试图案，
//!   各裁出一角（来历见 `film/LICENSE-OpenImageIO-images.txt`）；参考图是 ImageMagick 读入后存的 PNG。
//! - `film/im-odd*.dpx`：ImageMagick 写的 7×5 渐变，8、10、12、16 位，大小端都有，行的长度不落在字的边界上；
//!   ImageMagick 读回来与原图逐像素一样，参考图就是那张原图。
//!
//! 除对数的 Cineon 允许差 3（两家的曲线实现不同）以外，都要与参考图一模一样。

use std::path::{Path, PathBuf};

use pikna_raster::Bitmap;

use crate::codec::fixture_tests::{assert_quads, near, still, OPAQUE, WITH_ALPHA};
use crate::codec::{self, png, Decoded};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join(name)).unwrap_or_else(|e| panic!("读不了 {name}：{e}"))
}

fn open(name: &str) -> Decoded {
    codec::decode_hint(&read(name), None).unwrap_or_else(|e| panic!("{name} 应当打得开：{e:?}"))
}

fn picture(name: &str) -> Bitmap {
    still(open(name))
}

fn reference(name: &str) -> Bitmap {
    still(png::decode(&read(name)).unwrap_or_else(|e| panic!("参考图 {name} 读不出来：{e:?}")))
}

/// 两张图每个像素的每个通道至多差 `tol`。
fn assert_same(got: &Bitmap, want: &Bitmap, tol: u32, what: &str) {
    assert_eq!((got.w, got.h), (want.w, want.h), "{what}：尺寸");
    for (i, (g, w)) in got.px.iter().zip(&want.px).enumerate() {
        assert!(
            near(*g, *w, tol),
            "{what}：第 {} 行第 {} 列得到 {g:#010X}，参考是 {w:#010X}（容差 {tol}）",
            i / got.w,
            i % got.w
        );
    }
}

#[test]
fn the_four_quadrants_come_out_in_every_flavour() {
    let d = open("quad.dpx");
    assert_eq!((d.format, d.note.as_deref()), ("DPX", None));
    assert_quads(&still(d), OPAQUE, 0);

    let d = open("quad-a.dpx");
    assert_eq!(d.format, "DPX");
    let b = still(d);
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);

    // Cineon 一律是对数。ImageMagick 写 Cineon 时把黑色放在 95、白色放在 684（标准的白点是 685），
    // 所以满值的通道经过曲线只差一级
    let d = open("quad.cin");
    assert_eq!(d.format, "Cineon");
    assert!(d.note.unwrap().contains("对数"));
    assert_quads(&picture("quad.cin"), OPAQUE, 1);
}

#[test]
fn nuke_ten_bit_files_match_what_imagemagick_shows() {
    let d = open("film/nuke-bars.dpx");
    assert_eq!((d.format, d.note.as_deref()), ("DPX", None));
    let b = still(d);
    assert!(b.opaque);
    assert_same(&b, &reference("film/nuke-bars.png"), 0, "nuke-bars");

    // ImageMagick 把 10 位缩成 8 位时是向下取整，我们是四舍五入：1536 个像素里有 4 个（样本值 865、576）差一级
    let b = picture("film/nuke-alpha.dpx");
    assert!(!b.opaque);
    assert_same(&b, &reference("film/nuke-alpha.png"), 1, "nuke-alpha");
}

#[test]
fn a_cineon_scan_matches_imagemagicks_log_conversion() {
    let b = picture("film/checker.cin");
    // 两家的曲线实现不同，量过一个 1024 级的色阶条，差距不超过 3
    assert_same(&b, &reference("film/checker.png"), 3, "checker");
    // 黄色的十字是红绿两个通道一样、蓝色最暗
    let p = b.px[12 * b.w + 16];
    let (r, g, bl) = ((p >> 16) as u8, (p >> 8) as u8, p as u8);
    assert!(r > 150 && r.abs_diff(g) <= 3 && bl < 20, "{p:#010X}");
}

#[test]
fn imagemagick_gradients_with_odd_widths_come_back_exactly() {
    let rgb = reference("film/odd-rgb.png");
    let gray = reference("film/odd-gray.png");
    for (name, want) in [
        ("im-odd8.dpx", &rgb),
        ("im-odd10.dpx", &rgb),
        ("im-odd12-le.dpx", &rgb),
        ("im-odd16.dpx", &rgb),
        ("im-odd-gray16.dpx", &gray),
    ] {
        let path = format!("film/{name}");
        let d = open(&path);
        assert_eq!((d.format, d.note.as_deref()), ("DPX", None), "{name}");
        assert_same(&still(d), want, 0, name);
    }
}
