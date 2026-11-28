//! FLI / FLC 的测试：样本 `delta-lc.fli` 与 `delta-ss2.flc` 是用另写的编码器（Python）按规格写的，
//! 配套的参考图是各帧的原图拼成的一长条，不是解码器读出来的；其余的文件在这里用代码手拼，像素是已知的。
//! 真实的文件（FFmpeg 样本站的那批）只在本地对过，见最后那个 `#[ignore]` 的测试。

use super::super::{sniff, Format};
use super::*;
use crate::codec::fixture_tests::still;
use crate::codec::{self, Decoded};

const FLI: u16 = FLI_MAGIC;
const FLC: u16 = FLC_MAGIC;

const LC_FLI: &[u8] = include_bytes!("../../../../tests/fixtures/delta-lc.fli");
const LC_FLI_REF: &[u8] = include_bytes!("../../../../tests/fixtures/delta-lc-fli-ref.png");
const SS2_FLC: &[u8] = include_bytes!("../../../../tests/fixtures/delta-ss2.flc");
const SS2_FLC_REF: &[u8] = include_bytes!("../../../../tests/fixtures/delta-ss2-flc-ref.png");

// ───────────────────────────── 手拼文件的小工具 ─────────────────────────────

fn chunk(kind: u16, body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32 + 6).to_le_bytes().to_vec();
    out.extend(kind.to_le_bytes());
    out.extend(body);
    out
}

/// 帧头 16 个字节，后面是各个块。
fn frame_with(magic: u16, chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut out = (body.len() as u32 + 16).to_le_bytes().to_vec();
    out.extend(magic.to_le_bytes());
    out.extend((chunks.len() as u16).to_le_bytes());
    out.extend([0; 8]);
    out.extend(body);
    out
}

fn frame(chunks: &[Vec<u8>]) -> Vec<u8> {
    frame_with(FRAME_MAGIC, chunks)
}

/// 整个文件：头里写的帧数是 `declared`，各帧原样接在头后面。
fn flic_declaring(
    magic: u16,
    (w, h): (u16, u16),
    speed: u16,
    declared: u16,
    frames: &[Vec<u8>],
) -> Vec<u8> {
    let body: Vec<u8> = frames.concat();
    let mut head = vec![0u8; HEADER];
    head[..4].copy_from_slice(&((HEADER + body.len()) as u32).to_le_bytes());
    head[4..6].copy_from_slice(&magic.to_le_bytes());
    head[6..8].copy_from_slice(&declared.to_le_bytes());
    head[8..10].copy_from_slice(&w.to_le_bytes());
    head[10..12].copy_from_slice(&h.to_le_bytes());
    head[12..14].copy_from_slice(&8u16.to_le_bytes());
    head[16..18].copy_from_slice(&speed.to_le_bytes());
    if magic == FLC {
        head[80..84].copy_from_slice(&(HEADER as u32).to_le_bytes());
    }
    head.extend(body);
    head
}

fn flic(magic: u16, size: (u16, u16), speed: u16, frames: &[Vec<u8>]) -> Vec<u8> {
    flic_declaring(magic, size, speed, frames.len() as u16, frames)
}

/// 调色板块：每个包是（跳过几个色，改成的颜色）。
fn palette(kind: u16, packets: &[(u8, &[[u8; 3]])]) -> Vec<u8> {
    let mut body = (packets.len() as u16).to_le_bytes().to_vec();
    for (skip, colors) in packets {
        body.extend([*skip, (colors.len() % 256) as u8]);
        body.extend(colors.iter().flatten());
    }
    chunk(kind, &body)
}

fn literal(pixels: &[u8]) -> Vec<u8> {
    chunk(LITERAL, pixels)
}

/// 没有调色板块时用灰阶：几号色就是几号灰。
fn gray(i: u8) -> u32 {
    rgb([i; 3])
}

fn rgb([r, g, b]: [u8; 3]) -> u32 {
    0xFF00_0000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

fn pixels(d: &Decoded, frame: usize) -> &[u32] {
    &d.frames[frame].bmp.px
}

fn ok(data: &[u8]) -> Decoded {
    decode(data).unwrap_or_else(|e| panic!("解码失败: {e:?}"))
}

fn ref_strip(png: &[u8]) -> pikna_raster::Bitmap {
    still(codec::decode(png).expect("参考图解不开"))
}

/// 各帧与参考长条里对应的一段逐点相同。
fn assert_matches_strip(d: &Decoded, strip: &pikna_raster::Bitmap) {
    let (w, h) = (d.frames[0].bmp.w, d.frames[0].bmp.h);
    assert_eq!(strip.w, w * d.frames.len(), "参考长条的宽度应是帧宽 × 帧数");
    assert_eq!(strip.h, h);
    for (k, f) in d.frames.iter().enumerate() {
        assert_eq!((f.bmp.w, f.bmp.h), (w, h));
        for y in 0..h {
            let got = &f.bmp.px[y * w..(y + 1) * w];
            let want = &strip.px[y * strip.w + k * w..y * strip.w + (k + 1) * w];
            assert!(got == want, "第 {k} 帧第 {y} 行与参考不一样");
        }
    }
}

// ───────────────────────────── 样本 ─────────────────────────────

#[test]
fn fli_with_every_old_chunk_type() {
    // 10 帧：6 位调色板、整幅行程压缩、字节差分、只改调色板的一帧、没有任何块的一帧、整幅涂黑、整幅原样；
    // 文件末尾还有一帧回环帧，不该解出来
    let d = ok(LC_FLI);
    assert_eq!(d.format, "FLI");
    assert_eq!(d.frames.len(), 10);
    assert!(d.note.is_none());
    assert_matches_strip(&d, &ref_strip(LC_FLI_REF));
    // 帧间隔写的是 5（1/70 秒）
    assert_eq!(d.frames[0].delay.as_millis(), 71);
}

#[test]
fn flc_with_prefix_chunk_odd_width_and_unknown_chunks() {
    // 37×9：前缀块、8 位调色板、缩略图块、不认识的块、字差分（含整行跳过与奇数宽度的最后一个字节）、只改调色板的一帧
    let d = ok(SS2_FLC);
    assert_eq!(d.format, "FLC");
    assert_eq!(d.frames.len(), 10);
    assert!(d.note.is_none());
    assert_matches_strip(&d, &ref_strip(SS2_FLC_REF));
    assert_eq!(d.frames[0].delay.as_millis(), 40);
}

#[test]
fn the_fixtures_are_recognized_by_content_alone() {
    // 扩展名只是辅助：用别的扩展名，或者什么也不给，照样认
    for data in [LC_FLI, SS2_FLC] {
        assert!(is_flic(data));
        assert_eq!(sniff(data, None), Some(Format::Flic));
        assert_eq!(sniff(data, Some("png")), Some(Format::Flic));
        assert!(codec::decode(data).is_ok());
    }
}

// ───────────────────────────── 块的内容 ─────────────────────────────

#[test]
fn color_64_is_six_bit_and_colors_beyond_63_are_taken_as_they_are() {
    let image = |kind, colors: &[[u8; 3]]| {
        let data = flic(
            FLI,
            (3, 1),
            5,
            &[frame(&[palette(kind, &[(0, colors)]), literal(&[0, 1, 2])])],
        );
        ok(&data).frames.remove(0).bmp.px
    };
    // 6 位的 63 拉到 255（不是 252），32 到 130
    assert_eq!(
        image(COLOR_64, &[[0, 0, 0], [63, 63, 63], [32, 16, 1]]),
        [rgb([0, 0, 0]), rgb([255, 255, 255]), rgb([130, 65, 4])]
    );
    // 有分量超过 63 的颜色一定不是 6 位的（见过这样的“FLI”）：这个颜色原样用，
    // 同一块里别的颜色仍按 6 位算（不是整块一起判断）
    assert_eq!(
        image(COLOR_64, &[[63, 63, 63], [200, 100, 50], [1, 2, 3]]),
        [rgb([255, 255, 255]), rgb([200, 100, 50]), rgb([4, 8, 12])]
    );
    // 4 号块按规格就是 8 位：即使整块都不超过 63 也不猜，原样用
    assert_eq!(
        image(COLOR_256, &[[0, 0, 0], [63, 63, 63], [32, 16, 1]]),
        [rgb([0, 0, 0]), rgb([63, 63, 63]), rgb([32, 16, 1])]
    );
}

#[test]
fn palette_packets_skip_and_the_default_is_a_gray_ramp() {
    let (a, b, c) = ([10, 20, 30], [40, 50, 60], [70, 80, 90]);
    // 第一个包跳过 1 个色，改 1、2 号；第二个包不跳，接着改 3 号；0 号没人动，还是默认的灰阶
    let data = flic(
        FLC,
        (4, 1),
        40,
        &[frame(&[
            palette(COLOR_256, &[(1, &[a, b][..]), (0, &[c][..])]),
            literal(&[0, 1, 2, 3]),
        ])],
    );
    assert_eq!(pixels(&ok(&data), 0), [gray(0), rgb(a), rgb(b), rgb(c)]);
    // 改 0 个色是改 256 个：写 256 个颜色，每个的红分量是自己的编号
    let all: Vec<[u8; 3]> = (0..=255u8).map(|i| [i, 0, 0]).collect();
    let mut body = 1u16.to_le_bytes().to_vec();
    body.extend([0, 0]);
    body.extend(all.iter().flatten());
    let data = flic(
        FLC,
        (2, 1),
        40,
        &[frame(&[chunk(COLOR_256, &body), literal(&[200, 255])])],
    );
    assert_eq!(pixels(&ok(&data), 0), [rgb([200, 0, 0]), rgb([255, 0, 0])]);
}

#[test]
fn palette_entries_past_255_are_dropped_not_fatal() {
    // 从 255 号起写 3 个色：只有 255 号放得下，后两个没处放，丢掉；图照样解出来
    let colors = [[1, 2, 3], [4, 5, 6], [7, 8, 9]];
    let data = flic(
        FLC,
        (1, 1),
        40,
        &[frame(&[
            palette(COLOR_256, &[(255, &colors[..])]),
            literal(&[255]),
        ])],
    );
    assert_eq!(pixels(&ok(&data), 0), [rgb([1, 2, 3])]);
}

#[test]
fn byte_run_repeats_for_positive_counts_and_copies_for_negative_ones() {
    // 5×2。第一行：先写一个错的“包数”（FLC 不看它），重复 3 个 7，照抄两个 8、9；
    // 第二行：照抄一个 4，重复 4 个 6
    let chunk_data = [&[9u8, 3, 7, 0xFE, 8, 9][..], &[0, 0xFF, 4, 4, 6][..]].concat();
    let data = flic(FLC, (5, 2), 40, &[frame(&[chunk(BYTE_RUN, &chunk_data)])]);
    let d = ok(&data);
    let want: Vec<u32> = [7, 7, 7, 8, 9, 4, 6, 6, 6, 6].map(gray).to_vec();
    assert_eq!(pixels(&d, 0), want);
}

#[test]
fn delta_fli_copies_for_positive_counts_and_repeats_for_negative_ones() {
    // 6×3。第 0 帧全是 1；第 1 帧从第 1 行起改 2 行：
    // 第 1 行：跳过 1 列、照抄 5 与 6，再跳过 1 列、重复 2 个 9；第 2 行：整行重复 6 个 3
    let lc = [
        &[1u8, 0, 2, 0][..],
        &[2, 1, 2, 5, 6, 1, 0xFE, 9][..],
        &[1, 0, 0xFA, 3][..],
    ]
    .concat();
    let data = flic(
        FLI,
        (6, 3),
        5,
        &[frame(&[literal(&[1; 18])]), frame(&[chunk(DELTA_FLI, &lc)])],
    );
    let d = ok(&data);
    assert_eq!(d.frames.len(), 2);
    assert_eq!(pixels(&d, 0), [gray(1); 18]);
    let want: Vec<u32> = [1, 1, 1, 1, 1, 1, 1, 5, 6, 1, 9, 9, 3, 3, 3, 3, 3, 3]
        .map(gray)
        .to_vec();
    assert_eq!(pixels(&d, 1), want);
}

#[test]
fn delta_flc_handles_every_word_kind() {
    // 7×6（奇数宽度：3 个字 + 1 个单字节）。第 0 帧全黑；第 1 帧要改 2 行，依次是：
    //  0x4000（规格里没有的那一类，忽略）；0xFFFF（跳过 1 行，到第 1 行）；
    //  0x8077（本行最后一个字节写 0x77）；0x0002（本行 2 个包）：
    //    包 1：跳过 0 列、照抄 1 个字（10、11）；包 2：跳过 0 列、把字（20、21）重复 1 次（接着上一包的位置）；
    //  0xFFFE（再跳过 2 行，到第 4 行）；0x0001（本行 1 个包）：包：跳过 2 列、把字（30、31）重复 2 次
    let word = |w: u16| w.to_le_bytes().to_vec();
    let ss2 = [
        word(2),
        word(0x4000),
        word(0xFFFF),
        word(0x8077),
        word(2),
        vec![0, 1, 10, 11],
        vec![0, 0xFF, 20, 21],
        word(0xFFFE),
        word(1),
        vec![2, 0xFE, 30, 31],
    ]
    .concat();
    let data = flic(
        FLC,
        (7, 6),
        40,
        &[
            frame(&[chunk(BLACK, &[])]),
            frame(&[chunk(DELTA_FLC, &ss2)]),
        ],
    );
    let d = ok(&data);
    let mut want = vec![gray(0); 42];
    for (x, v) in [10, 11, 20, 21, 0, 0, 0x77].into_iter().enumerate() {
        want[7 + x] = gray(v);
    }
    for (x, v) in [0, 0, 30, 31, 30, 31, 0].into_iter().enumerate() {
        want[4 * 7 + x] = gray(v);
    }
    assert_eq!(pixels(&d, 1), want);
}

#[test]
fn black_literal_and_unknown_chunks_and_frames_without_chunks() {
    let data = flic(
        FLC,
        (2, 1),
        40,
        &[
            frame(&[literal(&[5, 6])]),
            // 没有块的帧：画面不变
            frame(&[]),
            frame(&[chunk(BLACK, &[])]),
            // 缩略图块（18）与不认识的块（99、40000）：跳过，后面的块照常生效
            frame(&[
                chunk(18, &[1, 2, 3]),
                chunk(99, &[]),
                chunk(40000, &[7]),
                literal(&[8, 9]),
            ]),
        ],
    );
    let d = ok(&data);
    assert_eq!(d.frames.len(), 4);
    assert_eq!(pixels(&d, 0), [gray(5), gray(6)]);
    assert_eq!(pixels(&d, 1), [gray(5), gray(6)]);
    assert_eq!(pixels(&d, 2), [gray(0), gray(0)]);
    assert_eq!(pixels(&d, 3), [gray(8), gray(9)]);
}

// ───────────────────────────── 文件头与帧序 ─────────────────────────────

#[test]
fn frame_delay_units_differ_between_fli_and_flc() {
    let delay = |magic, speed| {
        ok(&flic(magic, (1, 1), speed, &[frame(&[literal(&[0])])])).frames[0]
            .delay
            .as_millis()
    };
    // FLI 以 1/70 秒计：1 → 14 毫秒，7 → 100 毫秒，14 → 200 毫秒；FLC 以毫秒计
    assert_eq!(delay(FLI, 1), 14);
    assert_eq!(delay(FLI, 7), 100);
    assert_eq!(delay(FLI, 14), 200);
    assert_eq!(delay(FLC, 72), 72);
    assert_eq!(delay(FLC, 400), 400);
    // 0 与太小的间隔（“越快越好”）统一成 100 毫秒，同 GIF
    assert_eq!(delay(FLC, 0), 100);
    assert_eq!(delay(FLI, 0), 100);
    assert_eq!(delay(FLC, 10), 100);
}

#[test]
fn the_ring_frame_is_not_decoded_and_a_zero_count_means_to_the_end() {
    let frames = [
        frame(&[literal(&[1])]),
        frame(&[literal(&[2])]),
        frame(&[literal(&[3])]),
    ];
    // 头里写 2 帧，文件里有 3 个（第 3 个是回环帧）：只解 2 帧，也不当作缺了帧
    let d = ok(&flic_declaring(FLC, (1, 1), 40, 2, &frames));
    assert_eq!(d.frames.len(), 2);
    assert!(d.note.is_none());
    // 帧数没写：解到文件尾
    let d = ok(&flic_declaring(FLC, (1, 1), 40, 0, &frames));
    assert_eq!(d.frames.len(), 3);
    assert!(d.note.is_none());
}

#[test]
fn prefix_chunks_are_skipped_and_a_wrong_first_frame_offset_is_ignored() {
    let prefix = frame_with(PREFIX_MAGIC, &[chunk(1, &[0; 20])]);
    let body = [prefix.clone(), frame(&[literal(&[4])])];
    let mut data = flic(FLC, (1, 1), 40, &[body[1].clone()]);
    // 头里写着第一帧的位置，前缀块夹在中间
    data.splice(HEADER..HEADER, prefix);
    data[80..84].copy_from_slice(&((HEADER + body[0].len()) as u32).to_le_bytes());
    assert_eq!(pixels(&ok(&data), 0), [gray(4)]);
    // 位置是 0、在头里、在文件外：不信它，从头的末尾起找，遇到前缀块跳过去
    for wrong in [0u32, 60, 9999] {
        data[80..84].copy_from_slice(&wrong.to_le_bytes());
        assert_eq!(pixels(&ok(&data), 0), [gray(4)], "位置 {wrong}");
    }
}

#[test]
fn a_cut_file_keeps_the_frames_before_the_cut() {
    let frames = [
        frame(&[literal(&[1])]),
        frame(&[literal(&[2])]),
        frame(&[literal(&[3])]),
    ];
    let whole = flic(FLC, (1, 1), 40, &frames);
    // 第 3 帧被截掉一半：留下前 2 帧，并说明
    let d = ok(&whole[..whole.len() - 4]);
    assert_eq!(d.frames.len(), 2);
    assert!(
        d.note.as_deref().is_some_and(|n| n.contains("文件不完整")),
        "{:?}",
        d.note
    );
    // 文件在两帧之间结束：头里说有 3 帧却只有 2 帧
    let d = ok(&whole[..whole.len() - frames[2].len()]);
    assert_eq!(d.frames.len(), 2);
    assert!(d.note.is_some());
    // 第 2 帧坏了（块长度超出了帧）：只有第 1 帧
    let mut bad_second = whole.clone();
    let second = HEADER + frames[0].len() + 16;
    bad_second[second..second + 4].copy_from_slice(&1000u32.to_le_bytes());
    let d = ok(&bad_second);
    assert_eq!(d.frames.len(), 1);
    assert!(d.note.is_some());
}

// ───────────────────────────── 认格式 ─────────────────────────────

#[test]
fn the_header_must_be_plausible_and_the_first_frame_must_look_like_one() {
    let good = flic(FLC, (4, 4), 40, &[frame(&[literal(&[0; 16])])]);
    assert!(is_flic(&good));
    assert_eq!(sniff(&good, None), Some(Format::Flic));
    // 别的魔数、位深不是 8、宽或高是 0、第一帧的魔数不对、文件太短
    let patch = |at: usize, bytes: &[u8]| {
        let mut data = good.clone();
        data[at..at + bytes.len()].copy_from_slice(bytes);
        data
    };
    for (what, data) in [
        ("魔数", patch(4, &[0x13, 0xAF])),
        ("位深", patch(12, &[16, 0])),
        ("宽 0", patch(8, &[0, 0])),
        ("高 0", patch(10, &[0, 0])),
        ("帧魔数", patch(HEADER + 4, &[0xFB, 0xF1])),
        ("太短", good[..HEADER + 3].to_vec()),
    ] {
        assert!(!is_flic(&data), "{what}");
        assert_ne!(sniff(&data, None), Some(Format::Flic), "{what}");
    }
}

#[test]
fn a_big_file_whose_size_field_looks_like_a_pcx_header_is_still_a_flic() {
    // 文件长度字段的四个字节是 0A 00 01 08：与 PCX 的开头（厂商标志 0x0A、版本 0、编码 1、每色面 8 位）一模一样，
    // 只是文件要有 128 MiB 才会这样。认格式时 FLIC 要排在 PCX 前面
    let mut data = flic(FLC, (4, 4), 40, &[frame(&[literal(&[0; 16])])]);
    data[..4].copy_from_slice(&[0x0A, 0x00, 0x01, 0x08]);
    assert_eq!(sniff(&data, None), Some(Format::Flic));
    assert_eq!(ok(&data).frames.len(), 1);
}

// ───────────────────────────── 坏文件 ─────────────────────────────

fn first_frame_with(chunks: &[Vec<u8>], size: (u16, u16)) -> Vec<u8> {
    flic(FLC, size, 40, &[frame(chunks)])
}

#[test]
fn broken_files_are_refused() {
    // 垃圾与过短
    assert!(decode(&[]).is_err());
    assert!(decode(&[0; 200]).is_err());
    // 位深、尺寸不对
    let mut depth = first_frame_with(&[literal(&[0])], (1, 1));
    depth[12] = 24;
    assert!(decode(&depth).is_err());
    assert!(decode(&first_frame_with(&[literal(&[])], (0, 5))).is_err());
    // 第一帧的魔数不对、帧长小于帧头、帧长超出文件
    let mut bad_magic = first_frame_with(&[literal(&[0])], (1, 1));
    bad_magic[HEADER + 4] = 0xFB;
    assert!(decode(&bad_magic).is_err());
    let mut short_frame = first_frame_with(&[literal(&[0])], (1, 1));
    short_frame[HEADER..HEADER + 4].copy_from_slice(&15u32.to_le_bytes());
    assert!(decode(&short_frame).is_err());
    let mut long_frame = first_frame_with(&[literal(&[0])], (1, 1));
    long_frame[HEADER..HEADER + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&long_frame).is_err());
    // 块长小于块头、块长超出帧
    let mut tiny_chunk = first_frame_with(&[literal(&[0])], (1, 1));
    tiny_chunk[HEADER + FRAME_HEADER..HEADER + FRAME_HEADER + 4]
        .copy_from_slice(&5u32.to_le_bytes());
    assert!(decode(&tiny_chunk).is_err());
    let mut huge_chunk = first_frame_with(&[literal(&[0])], (1, 1));
    huge_chunk[HEADER + FRAME_HEADER..HEADER + FRAME_HEADER + 4]
        .copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&huge_chunk).is_err());
    // 原样的像素不够
    assert!(decode(&first_frame_with(&[literal(&[1, 2, 3])], (2, 2))).is_err());
    // 行程压缩：数据不够、一个包跑出了行尾、少了一行
    assert!(decode(&first_frame_with(&[chunk(BYTE_RUN, &[0, 3, 7])], (4, 1))).is_err());
    assert!(decode(&first_frame_with(&[chunk(BYTE_RUN, &[0, 9, 7])], (4, 1))).is_err());
    assert!(decode(&first_frame_with(&[chunk(BYTE_RUN, &[0, 4, 7])], (4, 2))).is_err());
    // 字节差分：行号超出画面、包写出了行尾、包的数据被截断
    let lc = |first: u16, lines: u16, rest: &[u8]| {
        let mut body = [first.to_le_bytes(), lines.to_le_bytes()].concat();
        body.extend(rest);
        first_frame_with(&[chunk(DELTA_FLI, &body)], (4, 2))
    };
    assert!(decode(&lc(2, 1, &[0])).is_err());
    assert!(decode(&lc(0, 1, &[1, 3, 0xFD, 9])).is_err());
    assert!(decode(&lc(0, 1, &[1, 0, 3, 1])).is_err());
    // 字差分：包写出了行尾、行号超出画面、跳过的行数太多、数据被截断
    let ss2 = |rest: &[u8]| {
        let mut body = 1u16.to_le_bytes().to_vec();
        body.extend(rest);
        first_frame_with(&[chunk(DELTA_FLC, &body)], (4, 2))
    };
    assert!(decode(&ss2(&[1, 0, 0, 3, 1, 2, 3, 4, 5, 6])).is_err());
    assert!(decode(&ss2(&[0xFE, 0xFF, 1, 0, 0, 1, 1, 2])).is_err());
    assert!(decode(&ss2(&[0xFF, 0xFF, 0xFF, 0xFF, 1, 0])).is_err());
    assert!(decode(&ss2(&[1, 0, 0, 1])).is_err());
    // 调色板块：数据被截断
    assert!(decode(&first_frame_with(
        &[chunk(COLOR_256, &[1, 0, 0, 3, 1, 2])],
        (1, 1)
    ))
    .is_err());
    // 画布大得离谱：不去申请内存
    assert!(decode(&first_frame_with(&[literal(&[0])], (60000, 60000))).is_err());
}

// ───────────────────────────── 真实文件（本地） ─────────────────────────────

/// CRC-32（IEEE），对照 Python 的 `zlib.crc32`。
fn crc32(data: &[u8]) -> u32 {
    let table: Vec<u32> = (0..256u32)
        .map(|n| {
            (0..8).fold(n, |c, _| {
                if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                }
            })
        })
        .collect();
    !data.iter().fold(!0u32, |crc, &b| {
        table[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8)
    })
}

/// 对照真实文件：环境变量 `PIKNA_FLIC_DIR` 是放着 `.fli` 与 `.flc` 的目录，`PIKNA_FLIC_REF` 是放着
/// `<文件名>.crc` 的目录（第一行是“魔数 宽 高 间隔 帧数”，其后每帧一行：各帧 RGB 字节的 CRC-32）。
/// 参考值由另写的解码器（Python）算出，那个解码器与 Pillow 的解码结果逐帧逐点对过。
/// 样本来自 FFmpeg 的样本站（https://samples.ffmpeg.org/fli-flc/），版权不明，没有放进仓库。
#[test]
#[ignore = "要本地的真实 FLI / FLC 文件，见函数上的说明"]
fn real_files_match_the_reference_decoder() {
    let (Some(dir), Some(refs)) = (
        std::env::var_os("PIKNA_FLIC_DIR"),
        std::env::var_os("PIKNA_FLIC_REF"),
    ) else {
        panic!("没有设置 PIKNA_FLIC_DIR 与 PIKNA_FLIC_REF");
    };
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(expected) =
            std::fs::read_to_string(std::path::Path::new(&refs).join(format!("{name}.crc")))
        else {
            continue;
        };
        let d = ok(&std::fs::read(&path).unwrap());
        let mut lines = expected.lines();
        let head: Vec<&str> = lines.next().unwrap().split(' ').collect();
        let (w, h): (usize, usize) = (head[1].parse().unwrap(), head[2].parse().unwrap());
        let crcs: Vec<u32> = lines.map(|l| u32::from_str_radix(l, 16).unwrap()).collect();
        assert_eq!(d.frames.len(), crcs.len(), "{name}: 帧数");
        assert!(d.note.is_none(), "{name}: {:?}", d.note);
        for (k, (f, want)) in d.frames.iter().zip(&crcs).enumerate() {
            assert_eq!((f.bmp.w, f.bmp.h), (w, h), "{name}: 尺寸");
            let bytes: Vec<u8> = f
                .bmp
                .px
                .iter()
                .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
                .collect();
            assert_eq!(crc32(&bytes), *want, "{name}: 第 {k} 帧与参考解码器不一样");
        }
        checked += 1;
    }
    assert!(checked > 0, "目录里没有带参考值的文件");
}
