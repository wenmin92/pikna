//! WAL 的测试：样本 `quad.wal` 是 16×8 的四象限（编号 1 到 4，带四级 mip），别的在这里用代码手拼；
//! 调色板与 `colormap.pcx` 也是测试里造的（Quake II 的调色板是游戏数据，不放进仓库）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::{sniff, Format};
use super::*;
use crate::codec::fixture_tests::{assert_quads, still, OPAQUE};
use crate::codec::{self, Error};

const QUAD: &[u8] = include_bytes!("../../../../tests/fixtures/quad.wal");

const RED: u32 = 0xFFFF_0000;
const BLUE: u32 = 0xFF00_00FF;

/// 测试用的调色板：1 到 4 号是红、蓝、绿、白，其余的各是一级灰（几号就是几）。
fn palette() -> Palette {
    let mut p = [0u8; 768];
    for (i, rgb) in p.chunks_exact_mut(3).enumerate() {
        rgb.fill(i as u8);
    }
    p[3..6].copy_from_slice(&[255, 0, 0]);
    p[6..9].copy_from_slice(&[0, 0, 255]);
    p[9..12].copy_from_slice(&[0, 255, 0]);
    p[12..15].copy_from_slice(&[255, 255, 255]);
    p
}

/// 红蓝对调的调色板：用来看出找到的是哪一份。
fn swapped() -> Palette {
    let mut p = palette();
    p[3..6].copy_from_slice(&[0, 0, 255]);
    p[6..9].copy_from_slice(&[255, 0, 0]);
    p
}

/// 一份 256 色的 PCX：头、一点没压缩的像素，末尾是 0x0C 与调色板。
fn colormap(palette: &Palette) -> Vec<u8> {
    let mut pcx = vec![0u8; 128];
    pcx[..4].copy_from_slice(&[0x0A, 5, 1, 8]);
    pcx[8..10].copy_from_slice(&15u16.to_le_bytes());
    pcx[10..12].copy_from_slice(&15u16.to_le_bytes());
    pcx[65] = 1;
    pcx[66..68].copy_from_slice(&16u16.to_le_bytes());
    pcx.extend([0u8; 256]);
    pcx.push(0x0C);
    pcx.extend(palette);
    pcx
}

/// 手拼一份只有第一级的 WAL。
fn wal(name: &[u8], (w, h): (u32, u32), pixels: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; HEADER];
    out[..name.len()].copy_from_slice(name);
    out[32..36].copy_from_slice(&w.to_le_bytes());
    out[36..40].copy_from_slice(&h.to_le_bytes());
    out[40..44].copy_from_slice(&(HEADER as u32).to_le_bytes());
    out.extend(pixels);
    out
}

/// 测试用的临时目录，用完删掉。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pikna-wal-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    /// 在目录里（连同中间的文件夹）写一个文件，返回它的路径。
    fn put(&self, rel: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn first_pixels(path: &Path) -> (u32, u32) {
    let d = codec::load(path).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(d.format, "WAL");
    let bmp = still(d);
    (bmp.px[0], bmp.px[bmp.w - 1])
}

// ───────────────────────────── 解码 ─────────────────────────────

#[test]
fn the_sample_decodes_with_a_palette() {
    // 四级 mip 只用第一级
    let d = decode(QUAD, &palette()).unwrap();
    assert_eq!(d.format, "WAL");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
fn index_255_is_transparent() {
    // 2×1：255 号色是透明的（预乘后整个像素是 0），1 号色是不透明的红
    let d = decode(&wal(b"t", (2, 1), &[255, 1]), &palette()).unwrap();
    let bmp = still(d);
    assert_eq!(bmp.px, [0, RED]);
    assert!(!bmp.opaque);
    // 没有 255 号色就是不透明的
    let bmp = still(decode(&wal(b"t", (2, 1), &[2, 1]), &palette()).unwrap());
    assert_eq!(bmp.px, [BLUE, RED]);
    assert!(bmp.opaque);
}

#[test]
fn only_the_first_level_is_read_and_the_name_may_have_junk_after_its_end() {
    // 名字在第一个 0 之后可以是任何东西（有的工具不清零）；后面的 mip 偏移乱写也不管
    let mut data = QUAD.to_vec();
    data[20..32].fill(0xEE);
    data[44..56].fill(0xFF);
    assert_quads(&still(decode(&data, &palette()).unwrap()), OPAQUE, 0);
}

#[test]
fn broken_files_are_refused() {
    let p = palette();
    // 像素被截掉一个字节、头被截掉
    assert!(decode(&QUAD[..QUAD.len() - 1 - 42], &p).is_err());
    assert!(decode(&QUAD[..60], &p).is_err());
    // 宽或高是 0 或大得离谱、像素从头里开始
    for (at, value) in [
        (32usize, 0u32),
        (36, 0),
        (32, 100_000),
        (36, 100_000),
        (40, 99),
    ] {
        let mut data = QUAD.to_vec();
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(decode(&data, &p).is_err(), "改 {at} 为 {value}");
    }
    // 名字不是以 0 结尾的（32 个字节都不是 0），或有不可见字符
    let mut no_end = QUAD.to_vec();
    no_end[..32].fill(b'a');
    assert!(decode(&no_end, &p).is_err());
    let mut control = QUAD.to_vec();
    control[3] = 7;
    assert!(decode(&control, &p).is_err());
    // 偏移大得会让“偏移 + 像素数”溢出
    let mut huge = QUAD.to_vec();
    huge[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&huge, &p).is_err());
}

// ───────────────────────────── 认格式 ─────────────────────────────

#[test]
fn recognized_only_with_the_extension_and_a_plausible_header() {
    assert_eq!(sniff(QUAD, Some("wal")), Some(Format::Wal));
    assert!(sniff(QUAD, None) != Some(Format::Wal));
    assert!(sniff(QUAD, Some("tga")) != Some(Format::Wal));
    assert!(is_wal(QUAD, Some("wal")));
    assert!(!is_wal(&[0; 200], Some("wal")));
    assert!(!is_wal(b"WAL", Some("wal")));
}

#[test]
fn bytes_alone_cannot_find_a_palette_and_say_so() {
    // 压缩包里的条目走按字节解码的通路：认得出是 WAL，但没处找调色板，要把话说明白
    let Err(Error::Failed(why)) = codec::decode_hint(QUAD, Some("wal")) else {
        panic!("应当是“缺调色板”的失败");
    };
    assert!(
        why.contains("colormap.pcx") && why.contains("压缩包"),
        "{why}"
    );
}

// ───────────────────────────── 找调色板 ─────────────────────────────

#[test]
fn a_colormap_next_to_the_texture_is_used() {
    let dir = TempDir::new("beside");
    let wal = dir.put("quad.wal", QUAD);
    dir.put("colormap.pcx", &colormap(&palette()));
    let d = codec::load(&wal).unwrap();
    assert_eq!(d.format, "WAL");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
fn pics_of_a_parent_folder_is_searched() {
    // 游戏的布局：baseq2/textures/e1u1/xxx.wal，调色板在 baseq2/pics/
    let dir = TempDir::new("pics");
    let wal = dir.put("baseq2/textures/e1u1/quad.wal", QUAD);
    dir.put("baseq2/pics/colormap.pcx", &colormap(&palette()));
    assert_quads(&still(codec::load(&wal).unwrap()), OPAQUE, 0);
}

#[test]
fn a_mod_folder_borrows_the_palette_of_baseq2() {
    // 模组的贴图在 mymod/textures/ 下，调色板在游戏本体 baseq2/pics/ 里，与模组的文件夹是兄弟
    let dir = TempDir::new("mod");
    let wal = dir.put("quake2/mymod/textures/quad.wal", QUAD);
    dir.put("quake2/baseq2/pics/colormap.pcx", &colormap(&palette()));
    assert_quads(&still(codec::load(&wal).unwrap()), OPAQUE, 0);
}

#[test]
fn the_nearest_palette_wins() {
    let dir = TempDir::new("nearest");
    let wal = dir.put("game/textures/quad.wal", QUAD);
    dir.put("game/colormap.pcx", &colormap(&palette()));
    dir.put("game/textures/colormap.pcx", &colormap(&swapped()));
    // 离得近的那份（红蓝对调的）：左上角是 1 号色，应当是蓝
    assert_eq!(first_pixels(&wal).0, BLUE);
}

#[test]
fn an_unusable_colormap_is_skipped() {
    let dir = TempDir::new("skip");
    let wal = dir.put("game/textures/quad.wal", QUAD);
    dir.put("game/colormap.pcx", &colormap(&palette()));
    // 近处的 colormap.pcx 不是 256 色的 PCX（不是 PCX、调色板的标记不对、太短）：不用它，接着往上找
    let mut no_marker = colormap(&swapped());
    let at = no_marker.len() - 769;
    no_marker[at] = 0;
    for junk in [b"not a pcx".to_vec(), no_marker, vec![0x0A; 100]] {
        dir.put("game/textures/colormap.pcx", &junk);
        assert_eq!(first_pixels(&wal).0, RED);
    }
}

#[test]
fn the_search_goes_up_only_a_few_levels() {
    // 调色板在临时目录的根上：贴图在往上数第 8 层的文件夹里，刚好找得到；再深一层就找不到了
    let dir = TempDir::new("deep");
    dir.put("colormap.pcx", &colormap(&palette()));
    let near = dir.put("a/b/c/d/e/f/g/quad.wal", QUAD);
    assert!(codec::load(&near).is_ok());
    let far = dir.put("a/b/c/d/e/f/g/h/quad.wal", QUAD);
    let why = codec::load(&far).err().expect("太深，找不到调色板应当失败");
    assert!(why.contains("colormap.pcx"), "{why}");
}

#[test]
fn without_any_palette_the_message_says_where_to_get_one() {
    let dir = TempDir::new("none");
    let wal = dir.put("textures/quad.wal", QUAD);
    let why = codec::load(&wal).err().expect("找不到调色板应当失败");
    assert!(
        why.contains("colormap.pcx") && why.contains("pak0.pak") && why.contains("pics"),
        "{why}"
    );
}

#[test]
fn a_file_that_only_has_the_extension_falls_through() {
    // 扩展名是 .wal 而内容是 PNG：不去找调色板，照常按内容解
    let dir = TempDir::new("png");
    let path = dir.put(
        "pic.wal",
        include_bytes!("../../../../tests/fixtures/quad.png"),
    );
    let d = codec::load(&path).unwrap();
    assert_eq!(d.format, "PNG");
}
