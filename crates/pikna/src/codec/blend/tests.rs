use std::io::{self, BufReader, Read};
use std::path::PathBuf;

use pikna_raster::Bitmap;

use super::samples::{
    block, file, gradient, gzipped, header, noise, render_info, thumbnail_data, with_thumbnail,
    zstd_frame, zstd_frames,
};
use super::{decode, load, read, Layout, MAX_EDGE};
use crate::codec::fixture_tests::still;
use crate::codec::{self, png, Decoded, Error, Kind};

const LAYOUTS: [(Layout, u32); 3] = [
    (Layout::Pointer4, 249),
    (Layout::Pointer8, 293),
    (Layout::Large, 500),
];

fn opened(data: &[u8]) -> Decoded {
    match decode(data) {
        Ok(decoded) => decoded,
        Err(why) => panic!("应当打得开：{why:?}"),
    }
}

/// 打不开的原因（原话）。
fn refused(data: &[u8]) -> String {
    match decode(data) {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "没认出来".to_string(),
        Ok(_) => panic!("不该打得开"),
    }
}

/// 缩略图应当有的样子：按“从上往下”的 `gradient`。
fn expected(w: usize, h: usize) -> Bitmap {
    let mut rgba = Vec::new();
    for y in 0..h {
        for x in 0..w {
            rgba.extend(gradient(x, y));
        }
    }
    Bitmap::from_rgba8(w, h, &rgba)
}

fn bitmap(decoded: &Decoded) -> &Bitmap {
    assert_eq!(decoded.frames.len(), 1);
    &decoded.frames[0].bmp
}

#[test]
fn the_thumbnail_comes_out_the_right_way_up_under_every_block_header() {
    for (layout, version) in LAYOUTS {
        let decoded = opened(&with_thumbnail(layout, version, 6, 5));
        let bmp = bitmap(&decoded);
        let want = expected(6, 5);
        assert_eq!((bmp.w, bmp.h), (6, 5));
        assert_eq!(bmp.px, want.px, "{layout:?}");
        assert!(bmp.opaque);
        assert_eq!(decoded.format, "Blender");
        // 左上角是 (5, 9, 77)，右下角是 (205, 209, 77)：不是倒着的
        assert_eq!(bmp.px[0], 0xFF05_094D);
        assert_eq!(bmp.px[6 * 5 - 1], 0xFFCD_D14D);
    }
}

#[test]
fn a_thumbnail_without_the_render_info_in_front_is_fine_too() {
    for (layout, version) in LAYOUTS {
        let data = file(
            layout,
            version,
            &[(b"TEST", thumbnail_data(3, 2, gradient))],
        );
        assert_eq!(bitmap(&opened(&data)).px, expected(3, 2).px);
    }
}

#[test]
fn transparency_in_the_thumbnail_is_kept() {
    let pixel = |x: usize, y: usize| [200, 100, 50, [255, 128, 0][(x + y) % 3]];
    let data = file(
        Layout::Pointer8,
        293,
        &[(b"TEST", thumbnail_data(3, 3, pixel))],
    );
    let mut rgba = Vec::new();
    for y in 0..3 {
        for x in 0..3 {
            rgba.extend(pixel(x, y));
        }
    }
    let decoded = opened(&data);
    let bmp = bitmap(&decoded);
    assert_eq!(bmp.px, Bitmap::from_rgba8(3, 3, &rgba).px);
    assert!(!bmp.opaque);
    assert_eq!(bmp.px[0] >> 24, 255);
    assert_eq!(bmp.px[1] >> 24, 128);
    assert_eq!(bmp.px[2], 0, "全透明的像素是 0");
}

#[test]
fn the_note_says_which_blender_wrote_it_and_how_big_the_picture_is() {
    for ((layout, version), shown) in LAYOUTS.into_iter().zip(["2.49", "2.93", "5.0"]) {
        let decoded = opened(&with_thumbnail(layout, version, 7, 3));
        let note = decoded.note.as_deref().unwrap();
        assert!(note.contains(&format!("Blender {shown}")), "{note}");
        assert!(
            note.contains("7×3") && note.contains("不是场景本身"),
            "{note}"
        );
    }
}

#[test]
fn compressed_files_open_the_same_way() {
    let plain = with_thumbnail(Layout::Pointer8, 293, 6, 5);
    let want = expected(6, 5).px;
    // gzip（Blender 2.x）
    assert_eq!(bitmap(&opened(&gzipped(&plain))).px, want);
    // zstd：一整帧，与切成好几帧、缩略图跨在帧缝上、末尾带索引的（Blender 3.0 起的样子）
    assert_eq!(bitmap(&opened(&zstd_frame(&plain))).px, want);
    let cuts: [&[usize]; 4] = [&[20], &[12, 30, 7, 50], &[1, 1, 1], &[200, 5_000]];
    for sizes in cuts {
        let packed = zstd_frames(&plain, sizes);
        assert_eq!(bitmap(&opened(&packed)).px, want, "{sizes:?}");
    }
}

#[test]
fn only_the_start_of_a_compressed_file_is_needed() {
    // 缩略图后面跟着一大块压不动的“场景”：把压缩文件的后半截砍掉，缩略图照样出得来
    let mut plain = file(
        Layout::Large,
        500,
        &[
            (b"REND", render_info()),
            (b"TEST", thumbnail_data(6, 5, gradient)),
        ],
    );
    plain.extend(block(Layout::Large, b"DATA", &noise(400_000, 9)));
    let want = expected(6, 5).px;

    let gz = gzipped(&plain);
    assert!(gz.len() > 300_000);
    assert_eq!(bitmap(&opened(&gz[..gz.len() / 3])).px, want);
    assert_eq!(bitmap(&opened(&gz[..2_000])).px, want);

    let zst = zstd_frames(&plain, &[200, 40_000, 80_000]);
    assert_eq!(bitmap(&opened(&zst[..zst.len() / 2])).px, want);
    // 缩略图都在第一帧里，后面的帧坏了、没了都无所谓
    let mut broken = zstd_frame(&plain[..400]);
    broken.extend(b"\x28\xB5\x2F\xFD\xFF\xFF\xFF\xFF\xFF");
    assert_eq!(bitmap(&opened(&broken)).px, want);
}

#[test]
fn a_file_with_no_thumbnail_says_so() {
    let without = |version| {
        file(
            Layout::Pointer8,
            version,
            &[(b"GLOB", vec![1; 40]), (b"ENDB", Vec::new())],
        )
    };
    let why = refused(&without(293));
    assert!(
        why.contains("没有缩略图") && why.contains("存盘时没有带"),
        "{why}"
    );
    // 2.5 以前的老文件：说的是老文件没有
    let why = refused(&without(248));
    assert!(
        why.contains("没有缩略图") && why.contains("2.5 以前"),
        "{why}"
    );
    // 渲染信息之后紧跟着别的块，也一样
    let data = file(
        Layout::Large,
        500,
        &[(b"REND", render_info()), (b"GLOB", vec![1; 40])],
    );
    assert!(refused(&data).contains("没有缩略图"));
    // 一块都没有
    assert!(refused(&header(Layout::Pointer8, 293)).contains("被截断"));
}

#[test]
fn big_endian_and_newer_formats_are_refused_by_name() {
    let mut data = with_thumbnail(Layout::Pointer8, 293, 3, 3);
    data[8] = b'V';
    assert!(refused(&data).contains("大端"), "{}", refused(&data));
    // 块头的格式版本不是 01：Pikna 不认识那种块头，要说出这是哪一版的 Blender
    let mut data = with_thumbnail(Layout::Large, 600, 3, 3);
    data[10..12].copy_from_slice(b"02");
    let why = refused(&data);
    assert!(
        why.contains("比 Pikna 认得的新") && why.contains("Blender 6.0"),
        "{why}"
    );
    // 小端标记不对
    let mut data = with_thumbnail(Layout::Large, 600, 3, 3);
    data[12] = b'V';
    assert!(refused(&data).contains("比 Pikna 认得的新"));
    // 文件头里的字对不上
    for (at, byte) in [(7, b'x'), (8, b'q'), (9, b'a'), (11, b'?')] {
        let mut data = with_thumbnail(Layout::Pointer8, 293, 3, 3);
        data[at] = byte;
        assert!(refused(&data).starts_with("Blender: "), "{at}");
    }
    let mut data = with_thumbnail(Layout::Large, 600, 3, 3);
    data[9] = b'_';
    assert!(refused(&data).starts_with("Blender: "));
}

#[test]
fn nonsense_in_the_thumbnail_block_is_refused() {
    let with_block = |data: Vec<u8>| file(Layout::Pointer8, 293, &[(b"TEST", data)]);
    let sized = |w: i32, h: i32, pixels: usize| {
        let mut data = w.to_le_bytes().to_vec();
        data.extend(h.to_le_bytes());
        data.extend(vec![9u8; pixels]);
        data
    };
    // 尺寸为 0、为负、超过上限
    for (w, h) in [(0, 4), (4, 0), (-3, 4), (4, -3), (MAX_EDGE as i32 + 1, 1)] {
        let why = refused(&with_block(sized(w, h, 16)));
        assert!(why.contains("尺寸不对"), "{w}×{h}：{why}");
    }
    // 数据块的长度与宽高对不上：多了、少了
    for pixels in [0, 15, 17, 400] {
        let why = refused(&with_block(sized(4, 1, pixels)));
        assert!(why.contains("对不上"), "{pixels}：{why}");
    }
    // 连宽高都放不下
    assert!(refused(&with_block(vec![1, 2, 3])).contains("太短"));
    assert!(refused(&with_block(Vec::new())).contains("太短"));
    // 块头里的长度是负的
    let mut data = with_thumbnail(Layout::Pointer8, 293, 2, 2);
    let at = header(Layout::Pointer8, 293).len() + 72 + 24 + 4;
    data[at..at + 4].copy_from_slice(&(-5i32).to_le_bytes());
    assert!(refused(&data).contains("长度不对"));
}

#[test]
fn the_biggest_allowed_thumbnail_is_checked_against_memory_not_declared_size() {
    // 宽高声称是 4096×4096，实际只有几个字节：不能先按声称的大小去备内存，要报文件被截断
    let mut data = 4096i32.to_le_bytes().to_vec();
    data.extend(4096i32.to_le_bytes());
    data.extend(vec![1u8; 100]);
    let mut packed = file(Layout::Pointer8, 293, &[]);
    packed.extend(block(Layout::Pointer8, b"TEST", &data));
    // 块头里的长度也如实写成声称的那么大，免得先被“对不上”拦下
    let at = packed.len() - data.len() - 24 + 4;
    packed[at..at + 4].copy_from_slice(&(4096 * 4096 * 4 + 8_i32).to_le_bytes());
    let why = refused(&packed);
    assert!(why.contains("被截断") || why.contains("内存"), "{why}");
}

#[test]
fn render_info_is_skipped_but_only_so_much() {
    let thumb = || (b"TEST", thumbnail_data(2, 2, gradient));
    let render = |bytes: usize| (b"REND", vec![0u8; bytes]);
    // 前面隔着几块渲染信息都行
    let data = file(
        Layout::Pointer8,
        293,
        &[render(72), render(0), render(5), render(72), thumb()],
    );
    assert_eq!(bitmap(&opened(&data)).px, expected(2, 2).px);
    // 太多块、或者有一块大得离谱，就不找了
    let data = file(
        Layout::Pointer8,
        293,
        &[
            render(8),
            render(8),
            render(8),
            render(8),
            render(8),
            thumb(),
        ],
    );
    assert!(refused(&data).contains("没有缩略图"));
    let data = file(
        Layout::Pointer8,
        293,
        &[render(super::MAX_SKIPPED_BYTES as usize + 1), thumb()],
    );
    assert!(refused(&data).contains("没有缩略图"));
    // 渲染信息的内容在文件里不够长
    let mut data = file(Layout::Pointer8, 293, &[render(72)]);
    data.truncate(data.len() - 30);
    assert!(refused(&data).contains("被截断"));
}

#[test]
fn every_cut_file_fails_cleanly_and_the_whole_thumbnail_is_enough() {
    for (layout, version) in LAYOUTS {
        let data = with_thumbnail(layout, version, 5, 4);
        // 缩略图块结束的位置：文件头 + REND + TEST
        let needed = header(layout, version).len()
            + layout.size()
            + render_info().len()
            + layout.size()
            + thumbnail_data(5, 4, gradient).len();
        for cut in 0..data.len() {
            let outcome = decode(&data[..cut]);
            if cut < needed {
                assert!(outcome.is_err(), "{layout:?} 切在 {cut} 处不该打得开");
            } else {
                assert!(
                    outcome.is_ok(),
                    "{layout:?} 切在 {cut} 处（够了）应当打得开"
                );
            }
        }
        // 全长；没认出魔数的前缀（不到 7 字节）是没认出来，不是失败
        assert!(decode(&data).is_ok());
        assert!(matches!(decode(&data[..3]), Err(Error::Unrecognized)));
    }
}

#[test]
fn damaged_compressed_data_is_an_error_not_a_panic() {
    let plain = with_thumbnail(Layout::Pointer8, 293, 6, 5);
    for packed in [gzipped(&plain), zstd_frames(&plain, &[30, 100])] {
        for at in (0..packed.len()).step_by(3) {
            let mut damaged = packed.clone();
            damaged[at] ^= 0xFF;
            // 有的位置坏了也没事（没读到、或者读到了也恰好无碍），要紧的是不崩
            let _ = decode(&damaged);
        }
    }
    // 压缩流里的东西不是 Blender 文件
    let why = refused(&gzipped(b"hello, this is not a scene at all"));
    assert!(why.contains("不是 Blender 文件"), "{why}");
    let why = refused(&zstd_frame(b"hello, this is not a scene at all"));
    assert!(why.contains("不是 Blender 文件"), "{why}");
    // 压缩流里什么都没有
    assert!(refused(&gzipped(b"")).contains("被截断"));
}

#[test]
fn compressed_files_are_only_taken_for_blender_files_by_their_extension() {
    let plain = with_thumbnail(Layout::Pointer8, 293, 3, 3);
    // 魔数就够了：扩展名随便
    for ext in [None, Some("png"), Some("blend")] {
        assert_eq!(codec::sniff(&plain, ext), Some(Kind::Blend));
    }
    // 压缩过的，外面看不出里面是什么：扩展名是 blend 才认
    for packed in [gzipped(&plain), zstd_frame(&plain)] {
        assert_eq!(codec::sniff(&packed, Some("blend")), Some(Kind::Blend));
        assert_ne!(codec::sniff(&packed, Some("png")), Some(Kind::Blend));
        assert_ne!(codec::sniff(&packed, None), Some(Kind::Blend));
    }
    // 走总入口一样打得开
    let decoded = codec::load_bytes(&gzipped(&plain), "scene.blend").unwrap();
    assert_eq!(decoded.format, "Blender");
    assert_eq!(decoded.frames[0].bmp.px, expected(3, 3).px);
}

/// 先给一份文件的内容，用完之后源源不断地给零：谁要是想把“文件”读完，就永远读不完。
struct Endless {
    head: Vec<u8>,
    at: usize,
    served: usize,
}

impl Read for Endless {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let from_head = self.head.len().saturating_sub(self.at).min(buf.len());
        buf[..from_head].copy_from_slice(&self.head[self.at..self.at + from_head]);
        buf[from_head..].fill(0);
        self.at += from_head;
        self.served += buf.len();
        assert!(
            self.served < 64 << 20,
            "把一个读不完的文件读了 64 MiB 还没停"
        );
        Ok(buf.len())
    }
}

#[test]
fn a_huge_scene_is_never_read_past_its_thumbnail() {
    let plain = with_thumbnail(Layout::Large, 500, 6, 5);
    for head in [
        plain.clone(),
        gzipped(&plain),
        zstd_frames(&plain, &[100, 500]),
    ] {
        let source = BufReader::with_capacity(
            1 << 12,
            Endless {
                head,
                at: 0,
                served: 0,
            },
        );
        let decoded = read(source).unwrap();
        assert_eq!(decoded.frames[0].bmp.px, expected(6, 5).px);
    }
}

#[test]
fn loading_from_a_path_reads_the_start_and_leaves_other_files_alone() {
    let dir = std::env::temp_dir().join(format!("pikna-blend-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plain = with_thumbnail(Layout::Pointer8, 293, 6, 5);

    // 缩略图后面是一大片垫着的零（稀疏地写出来，磁盘上占不了多少）
    let big = dir.join("big.blend");
    let mut padded = plain.clone();
    padded.resize(40 << 20, 0);
    std::fs::write(&big, &padded).unwrap();
    let decoded = load(&big).unwrap();
    assert_eq!(decoded.frames[0].bmp.px, expected(6, 5).px);
    assert_eq!(codec::load(&big).unwrap().format, "Blender");

    // 压缩的也一样
    let zst = dir.join("scene.blend");
    std::fs::write(&zst, zstd_frames(&plain, &[40, 90])).unwrap();
    assert_eq!(
        codec::load(&zst).unwrap().frames[0].bmp.px,
        expected(6, 5).px
    );

    // 改了扩展名的别的文件：不是 .blend，照常按它自己的格式打开
    let png = dir.join("not-a-scene.blend");
    std::fs::write(&png, include_bytes!("../../../tests/fixtures/quad.png")).unwrap();
    assert!(matches!(load(&png), Err(Error::Unrecognized)));
    let decoded = codec::load(&png).unwrap();
    assert_eq!(decoded.format, "PNG");

    // 内容不是任何已知的东西
    let junk = dir.join("junk.blend");
    std::fs::write(&junk, b"just some text").unwrap();
    assert!(codec::load(&junk).is_err());

    // 文件不在
    let missing = dir.join("gone.blend");
    assert!(codec::load(&missing).err().unwrap().contains("读取失败"));

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_extension_is_listed_as_something_pikna_opens() {
    assert!(codec::is_image_ext("blend"));
    assert!(codec::is_image_ext("BLEND"));
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/blend")
        .join(name)
}

/// 真的 Blender 存的文件（godot-demo-projects 里的素材，MIT 许可，见 `tests/fixtures/blend/`），
/// 各取开头够用的一段；旁边的 PNG 是用 Python 自带的 gzip 与 zstd 解压、另外写的几行代码取出缩略图、
/// 翻正之后存的，与这里的解码毫无共用的代码。
/// 名字、宽、高、信息条里该出现的版本。
const REAL: [(&str, usize, usize, &str); 5] = [
    ("real-281-gzip", 128, 128, "Blender 2.81"),
    ("real-293-gzip", 128, 128, "Blender 2.93"),
    ("real-303-zstd", 128, 71, "Blender 3.3"),
    ("real-304-zstd", 128, 128, "Blender 3.4"),
    ("real-404-zstd", 128, 71, "Blender 4.4"),
];

#[test]
fn real_blender_files_match_thumbnails_taken_out_independently() {
    for (name, w, h, version) in REAL {
        let reference =
            still(png::decode(&std::fs::read(fixture(&format!("{name}.png"))).unwrap()).unwrap());
        assert_eq!((reference.w, reference.h), (w, h), "{name}");

        let path = fixture(&format!("{name}.blend"));
        // 走文件路径（只读开头），与交一段内存（压缩包里的条目）：结果相同
        let from_file = codec::load(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let from_memory = codec::load_bytes(&bytes, &format!("{name}.blend")).unwrap();
        for decoded in [&from_file, &from_memory] {
            let bmp = bitmap(decoded);
            assert_eq!((bmp.w, bmp.h), (w, h), "{name}");
            assert_eq!(bmp.px, reference.px, "{name}：与独立取出的缩略图不一致");
            assert_eq!(decoded.format, "Blender");
            let note = decoded.note.as_deref().unwrap();
            assert!(
                note.contains(version) && note.contains(&format!("{w}×{h}")),
                "{name}：{note}"
            );
        }
    }
}

#[test]
fn real_thumbnails_with_a_soft_edge_keep_their_transparency() {
    // 带透明背景的缩略图（相机视角的渲染）：边缘有半透明的像素，预乘之后不能出错
    let decoded = codec::load(&fixture("real-304-zstd.blend")).unwrap();
    let bmp = bitmap(&decoded);
    assert!(!bmp.opaque);
    let mut partial = 0;
    for &pixel in &bmp.px {
        let (a, r, g, b) = (
            pixel >> 24,
            (pixel >> 16) & 255,
            (pixel >> 8) & 255,
            pixel & 255,
        );
        assert!(r <= a && g <= a && b <= a, "预乘的颜色不会比透明度大");
        partial += usize::from(a != 0 && a != 255);
    }
    assert!(partial > 50, "半透明的像素只有 {partial} 个");
}
