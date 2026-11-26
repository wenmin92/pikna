use std::time::Duration;

use pikna_raster::Bitmap;

use super::blend::{composite, Mode};
use super::file;
use super::render::{Renderer, Stop};
use super::samples::{files, solid, Ase, Chunk};
use crate::codec::{decode_hint, is_image_ext, sniff, Decoded, Kind};

fn decode(bytes: &[u8]) -> Decoded {
    decode_hint(bytes, Some("aseprite")).unwrap_or_else(|e| panic!("{e:?}"))
}

/// 一个像素拆成预乘后的 [r, g, b, a]。
fn channels(p: u32) -> [u8; 4] {
    [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]
}

/// 一个不预乘的颜色换成解码器给出的预乘形式。
fn pre(color: [u8; 4]) -> [u8; 4] {
    channels(Bitmap::from_rgba8(1, 1, &color).px[0])
}

fn at(d: &Decoded, frame: usize, x: usize, y: usize) -> [u8; 4] {
    let bmp = &d.frames[frame].bmp;
    channels(bmp.px[y * bmp.w + x])
}

const CLEAR: [u8; 4] = [0; 4];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn layer(flags: u16, kind: u16, level: u16, mode: u16, opacity: u8) -> Chunk {
    Chunk::layer(flags, kind, level, mode, opacity, "层", None)
}

fn cel(layer: u16, (x, y): (i16, i16), (w, h): (u16, u16), color: [u8; 4]) -> Chunk {
    Chunk::cel(
        layer,
        x,
        y,
        255,
        0,
        (w, h),
        &solid(w.into(), h.into(), color),
        true,
    )
}

/// 单层单帧：一块 `w×h` 的纯色图元放在 `(x, y)`。
fn plain(canvas: (u16, u16), (x, y, w, h): (i16, i16, u16, u16), color: [u8; 4]) -> Vec<u8> {
    Ase::new(canvas.0, canvas.1, 32)
        .frame(
            100,
            vec![layer(3, 0, 0, 0, 255), cel(0, (x, y), (w, h), color)],
        )
        .write()
}

#[test]
fn every_seed_decodes_with_the_right_format_name() {
    for (name, bytes) in files() {
        let d = decode_hint(&bytes, Some("aseprite")).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(d.format, "Aseprite", "{name}");
        assert!(!d.frames.is_empty(), "{name}");
    }
}

#[test]
fn the_header_and_first_frame_magic_identify_the_format() {
    let bytes = plain((4, 4), (0, 0, 2, 2), RED);
    assert_eq!(sniff(&bytes, None), Some(Kind::Aseprite));
    assert_eq!(sniff(&bytes, Some("png")), Some(Kind::Aseprite));
    // 第一帧的魔数不对，或色深不是 8、16、32：不是
    let mut no_frame = bytes.clone();
    no_frame[132] ^= 0xFF;
    assert_eq!(sniff(&no_frame, None), None);
    let mut odd_depth = bytes.clone();
    odd_depth[12] = 24;
    assert_eq!(sniff(&odd_depth, None), None);
    assert_eq!(sniff(&bytes[..100], None), None);
    assert!(is_image_ext("ase") && is_image_ext("aseprite"));
}

#[test]
fn a_cel_lands_where_the_file_says_and_is_clipped_to_the_canvas() {
    let d = decode(&plain((4, 4), (1, 1, 2, 2), RED));
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (4, 4));
    assert_eq!(at(&d, 0, 1, 1), RED);
    assert_eq!(at(&d, 0, 2, 2), RED);
    assert_eq!(at(&d, 0, 0, 0), CLEAR);
    assert_eq!(at(&d, 0, 3, 3), CLEAR);
    assert_eq!(d.note, None);

    // 一半在画布外面：负的位置、超出右下角
    let d = decode(&plain((4, 4), (-1, -1, 3, 3), GREEN));
    assert_eq!(at(&d, 0, 0, 0), GREEN);
    assert_eq!(at(&d, 0, 1, 1), GREEN);
    assert_eq!(at(&d, 0, 2, 2), CLEAR);
    let d = decode(&plain((4, 4), (3, 3, 4, 4), BLUE));
    assert_eq!(at(&d, 0, 3, 3), BLUE);
    assert_eq!(at(&d, 0, 2, 3), CLEAR);
    // 完全在画布外面
    let d = decode(&plain((4, 4), (10, 0, 2, 2), BLUE));
    assert!((0..4).all(|x| at(&d, 0, x, 0) == CLEAR));
}

#[test]
fn an_uncompressed_cel_reads_the_same_as_a_compressed_one() {
    let pixels = solid(2, 2, [10, 20, 30, 255]);
    let build = |packed| {
        Ase::new(2, 2, 32)
            .frame(
                100,
                vec![
                    layer(3, 0, 0, 0, 255),
                    Chunk::cel(0, 0, 0, 255, 0, (2, 2), &pixels, packed),
                ],
            )
            .write()
    };
    assert_eq!(
        decode(&build(true)).frames[0].bmp.px,
        decode(&build(false)).frames[0].bmp.px
    );
}

#[test]
fn grayscale_pixels_are_value_and_alpha() {
    let bytes = Ase::new(2, 1, 16)
        .frame(
            100,
            vec![
                layer(3, 0, 0, 0, 255),
                Chunk::cel(0, 0, 0, 255, 0, (2, 1), &[100, 255, 200, 128], true),
            ],
        )
        .write();
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), [100, 100, 100, 255]);
    assert_eq!(at(&d, 0, 1, 0), pre([200, 200, 200, 128]));
}

#[test]
fn indexed_pixels_use_the_palette_and_the_transparent_index_except_on_background_layers() {
    let palette = Chunk::palette(
        4,
        0,
        &[
            [0, 0, 0, 255],
            [255, 0, 0, 255],
            [0, 255, 0, 128],
            [0, 0, 255, 255],
        ],
    );
    let build = |flags| {
        Ase::new(2, 2, 8)
            .frame(
                100,
                vec![
                    palette.clone(),
                    layer(flags, 0, 0, 0, 255),
                    Chunk::cel(0, 0, 0, 255, 0, (2, 2), &[0, 1, 2, 3], true),
                ],
            )
            .write()
    };
    let normal = decode(&build(3));
    assert_eq!(at(&normal, 0, 0, 0), CLEAR);
    assert_eq!(at(&normal, 0, 1, 0), RED);
    // 调色板项自己的透明度也算
    assert_eq!(at(&normal, 0, 0, 1), pre([0, 255, 0, 128]));
    assert_eq!(at(&normal, 0, 1, 1), BLUE);
    // 背景层（第 4 位）：透明序号只是个普通颜色
    let background = decode(&build(11));
    assert_eq!(at(&background, 0, 0, 0), [0, 0, 0, 255]);
}

#[test]
fn old_palette_chunks_work_and_the_new_one_wins_in_either_order() {
    let cels = |chunks: Vec<Chunk>| {
        let mut all = chunks;
        all.push(layer(3, 0, 0, 0, 255));
        all.push(Chunk::cel(0, 0, 0, 255, 0, (2, 2), &[0, 1, 2, 3], false));
        decode(&Ase::new(2, 2, 8).frame(100, all).write())
    };
    // 老块：8 位的一包，加上 0 到 63 的分量的一包（跳过前两项）
    let old = cels(vec![
        Chunk::old_palette(0, &[[0, 0, 0], [255, 0, 0]], false),
        Chunk::old_palette(2, &[[0, 63, 0], [0, 0, 32]], true),
    ]);
    assert_eq!(at(&old, 0, 1, 0), RED);
    assert_eq!(at(&old, 0, 0, 1), GREEN);
    // 32 放大成 8 位是 (32 << 2) | (32 >> 4) = 130
    assert_eq!(at(&old, 0, 1, 1), [0, 0, 130, 255]);

    let new = Chunk::palette(
        4,
        0,
        &[
            [0, 0, 0, 255],
            [9, 8, 7, 255],
            [1, 2, 3, 255],
            [4, 5, 6, 255],
        ],
    );
    let ignored = Chunk::old_palette(0, &[[0, 0, 0], [255, 0, 0], [0, 255, 0]], false);
    for chunks in [vec![ignored.clone(), new.clone()], vec![new, ignored]] {
        let d = cels(chunks);
        assert_eq!(at(&d, 0, 1, 0), [9, 8, 7, 255]);
        assert_eq!(at(&d, 0, 0, 1), [1, 2, 3, 255]);
    }
}

#[test]
fn layer_and_cel_opacity_multiply_when_the_header_says_layer_opacity_counts() {
    let build = |flags| {
        Ase::new(1, 1, 32)
            .flags(flags)
            .frame(
                100,
                vec![
                    layer(3, 0, 0, 0, 128),
                    Chunk::cel(0, 0, 0, 128, 0, (1, 1), &[255, 255, 255, 255], true),
                ],
            )
            .write()
    };
    // 128 × 128 / 255 = 64
    assert_eq!(at(&decode(&build(1)), 0, 0, 0), pre([255, 255, 255, 64]));
    // 老文件：图层的不透明度字段没有意义，只剩图元的
    assert_eq!(at(&decode(&build(0)), 0, 0, 0), pre([255, 255, 255, 128]));
}

#[test]
fn hidden_and_reference_layers_and_everything_in_hidden_groups_are_skipped() {
    let bytes = Ase::new(2, 2, 32)
        .frame(
            100,
            vec![
                layer(2, 0, 0, 0, 255),
                layer(65, 0, 0, 0, 255),
                layer(2, 1, 0, 0, 255),
                layer(3, 0, 1, 0, 255),
                layer(3, 0, 0, 0, 255),
                cel(0, (0, 0), (2, 2), RED),
                cel(1, (0, 0), (2, 2), RED),
                cel(3, (0, 0), (2, 2), RED),
                cel(4, (1, 1), (1, 1), GREEN),
            ],
        )
        .write();
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), CLEAR);
    assert_eq!(at(&d, 0, 1, 1), GREEN);
}

/// 一个图层组带着混合模式与不透明度，里面有个蓝色的块，下面是黄色的底。
fn grouped(flags: u32) -> Vec<u8> {
    Ase::new(4, 4, 32)
        .flags(flags)
        .frame(
            100,
            vec![
                layer(3, 0, 0, 0, 255),
                layer(3, 1, 0, 1, 128),
                layer(3, 0, 1, 0, 255),
                cel(0, (0, 0), (4, 4), [200, 200, 60, 255]),
                cel(2, (0, 0), (3, 3), [40, 90, 200, 255]),
            ],
        )
        .write()
}

#[test]
fn a_group_with_its_own_mode_or_opacity_is_composited_apart_and_then_blended() {
    let d = decode(&grouped(3));
    let want = composite(Mode::Multiply, [200, 200, 60, 255], [40, 90, 200, 255], 128);
    assert_ne!(want, [40, 90, 200, 255]);
    assert_eq!(at(&d, 0, 1, 1), want);
    assert_eq!(at(&d, 0, 3, 3), [200, 200, 60, 255]);
    // 文件头没声明图层组的混合模式与不透明度有效：组只是个文件夹，里面的直接叠上去
    let d = decode(&grouped(1));
    assert_eq!(at(&d, 0, 1, 1), [40, 90, 200, 255]);
}

#[test]
fn nested_groups_with_the_default_mode_pass_their_children_straight_through() {
    // 组里的“叠加”图层直接作用在组下面的内容上，没有被组孤立起来
    let bytes = Ase::new(2, 2, 32)
        .flags(3)
        .frame(
            100,
            vec![
                layer(3, 0, 0, 0, 255),
                layer(3, 1, 0, 0, 255),
                layer(3, 1, 1, 0, 255),
                layer(3, 0, 2, 16, 255),
                cel(0, (0, 0), (2, 2), [100, 100, 100, 255]),
                cel(3, (0, 0), (2, 2), [50, 60, 70, 255]),
            ],
        )
        .write();
    assert_eq!(at(&decode(&bytes), 0, 0, 0), [150, 160, 170, 255]);
}

#[test]
fn z_index_moves_a_cel_among_its_siblings() {
    let build = |z_of_bottom: i16| {
        Ase::new(2, 2, 32)
            .frame(
                100,
                vec![
                    layer(3, 0, 0, 0, 255),
                    layer(3, 0, 0, 0, 255),
                    Chunk::cel(0, 0, 0, 255, z_of_bottom, (2, 2), &solid(2, 2, RED), true),
                    Chunk::cel(1, 0, 0, 255, 0, (2, 2), &solid(2, 2, BLUE), true),
                ],
            )
            .write()
    };
    assert_eq!(at(&decode(&build(0)), 0, 0, 0), BLUE);
    // 下面那层的图元挪到上面去：先后相同时，挪得多的在上
    assert_eq!(at(&decode(&build(1)), 0, 0, 0), RED);
    assert_eq!(at(&decode(&build(2)), 0, 0, 0), RED);
}

#[test]
fn linked_cels_take_their_content_position_and_opacity_from_the_source() {
    let bytes = Ase::new(4, 4, 32)
        .frame(
            60,
            vec![
                layer(3, 0, 0, 0, 255),
                Chunk::cel(0, 1, 0, 255, 0, (2, 2), &solid(2, 2, RED), true),
            ],
        )
        .frame(0, vec![Chunk::linked(0, 3, 3, 10, 0, 0)])
        .write();
    let d = decode(&bytes);
    assert_eq!(d.frames.len(), 2);
    assert_eq!(d.frames[0].bmp.px, d.frames[1].bmp.px);
    assert_eq!(at(&d, 1, 1, 0), RED);
    assert_eq!(at(&d, 1, 3, 3), CLEAR);
    // 时长：写了 60 的就是 60；写 0 的取文件头里的速度（100）
    assert_eq!(d.frames[0].delay, Duration::from_millis(60));
    assert_eq!(d.frames[1].delay, Duration::from_millis(100));
}

#[test]
fn a_link_to_a_frame_that_is_not_earlier_is_a_broken_cel() {
    let bytes = Ase::new(2, 2, 32)
        .frame(
            100,
            vec![layer(3, 0, 0, 0, 255), Chunk::linked(0, 0, 0, 255, 0, 3)],
        )
        .write();
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), CLEAR);
    assert!(
        d.note.as_deref().unwrap_or("").contains("损坏"),
        "{:?}",
        d.note
    );
}

/// 2×2 的图块：红、绿、蓝、黄，各自不同，翻转了一眼就看得出来。
fn quad_tile() -> Vec<u8> {
    [RED, GREEN, BLUE, [255, 255, 0, 255]].concat()
}

#[test]
fn tile_flips_apply_diagonal_first_then_horizontal_then_vertical() {
    const MASKS: [u32; 4] = [0x1FFF_FFFF, 0x2000_0000, 0x4000_0000, 0x8000_0000];
    const YELLOW: [u8; 4] = [255, 255, 0, 255];
    let (a, b, c, d) = (RED, GREEN, BLUE, YELLOW);
    // 依次是：不翻、X、Y、XY、对角线（转置）、顺时针 90°（对角线 + X）、逆时针 90°（对角线 + Y）、对角线 + X + Y
    let cases: [(u32, [[u8; 4]; 4]); 8] = [
        (0, [a, b, c, d]),
        (MASKS[1], [b, a, d, c]),
        (MASKS[2], [c, d, a, b]),
        (MASKS[1] | MASKS[2], [d, c, b, a]),
        (MASKS[3], [a, c, b, d]),
        (MASKS[3] | MASKS[1], [c, a, d, b]),
        (MASKS[3] | MASKS[2], [b, d, a, c]),
        (MASKS[3] | MASKS[1] | MASKS[2], [d, b, c, a]),
    ];
    let tiles: Vec<u32> = cases.iter().map(|(flags, _)| 1 | flags).collect();
    let bytes = Ase::new(16, 2, 32)
        .frame(
            100,
            vec![
                Chunk::tileset(0, 6, (2, 2), 2, &[vec![0; 16], quad_tile()].concat()),
                Chunk::layer(3, 2, 0, 0, 255, "图块", Some(0)),
                Chunk::tilemap(0, 0, 0, 255, (8, 1), 32, MASKS, &tiles),
            ],
        )
        .write();
    let decoded = decode(&bytes);
    for (n, (flags, want)) in cases.iter().enumerate() {
        let got = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| at(&decoded, 0, n * 2 + x, y));
        assert_eq!(&got, want, "第 {n} 个图块（标志 {flags:#x}）");
    }
}

#[test]
fn tile_ids_empty_tiles_and_bit_widths() {
    let masks = [0x1FFF_FFFF, 0x2000_0000, 0x4000_0000, 0x8000_0000];
    let pixels = [vec![0; 16], quad_tile()].concat();
    let build = |bits, set_flags, tiles: &[u32]| {
        Ase::new(4, 2, 32)
            .frame(
                100,
                vec![
                    Chunk::tileset(0, set_flags, (2, 2), 2, &pixels),
                    Chunk::layer(3, 2, 0, 0, 255, "图块", Some(0)),
                    Chunk::tilemap(0, 0, 0, 255, (2, 1), bits, masks, tiles),
                ],
            )
            .write()
    };
    let first_tile = |d: &Decoded| {
        [
            at(d, 0, 0, 0),
            at(d, 0, 1, 0),
            at(d, 0, 0, 1),
            at(d, 0, 1, 1),
        ]
    };
    let drawn = [RED, GREEN, BLUE, [255, 255, 0, 255]];
    // 编号 0 是空白；编号 1 画图块；每图块 8、16、32 位的存法一样画
    for bits in [8, 16, 32] {
        let d = decode(&build(bits, 6, &[1, 0]));
        assert_eq!(first_tile(&d), drawn, "{bits} 位");
        assert_eq!(at(&d, 0, 2, 0), CLEAR, "{bits} 位的空白图块");
    }
    // 编号超出图块集：当空白
    assert_eq!(first_tile(&decode(&build(32, 6, &[7, 1]))), [CLEAR; 4]);
    // 老的写法（没有第 3 位）：0 是第一个图块，空白是 0xFFFFFFFF
    let legacy = decode(&build(32, 2, &[1, u32::MAX]));
    assert_eq!(first_tile(&legacy), drawn);
    assert_eq!(at(&legacy, 0, 2, 0), CLEAR);
    let first_is_real = decode(&build(32, 2, &[0, 1]));
    assert_eq!(first_tile(&first_is_real), [CLEAR; 4]);
}

#[test]
fn a_tilemap_layer_without_its_tileset_draws_nothing() {
    let bytes = Ase::new(4, 2, 32)
        .frame(
            100,
            vec![
                Chunk::layer(3, 2, 0, 0, 255, "图块", Some(5)),
                Chunk::tilemap(0, 0, 0, 255, (2, 1), 32, [0x1FFF_FFFF, 0, 0, 0], &[1, 1]),
            ],
        )
        .write();
    let d = decode(&bytes);
    assert!((0..4).all(|x| at(&d, 0, x, 0) == CLEAR));
}

#[test]
fn a_tileset_kept_in_another_file_is_reported() {
    let layers = |tileset: Chunk| {
        Ase::new(4, 2, 32)
            .frame(
                100,
                vec![
                    Chunk::layer(3, 2, 0, 0, 255, "图块", Some(0)),
                    tileset,
                    Chunk::tilemap(0, 0, 0, 255, (2, 1), 32, [0x1FFF_FFFF, 0, 0, 0], &[1, 1]),
                ],
            )
            .write()
    };
    // 只链接到别的文件，没有自己的像素
    let d = decode(&layers(Chunk::tileset(0, 1 | 4, (2, 2), 2, &[])));
    assert!((0..4).all(|x| at(&d, 0, x, 0) == CLEAR));
    assert!(d.note.unwrap().contains("别的文件"));
    // 链接了，同时也内嵌着像素（第 2 位）：照常画，不必说什么
    let tiles = [vec![0; 16], solid(2, 2, RED)].concat();
    let d = decode(&layers(Chunk::tileset(0, 1 | 2 | 4, (2, 2), 2, &tiles)));
    assert_eq!(at(&d, 0, 0, 0), RED);
    assert_eq!(d.note, None);
}

#[test]
fn frames_keep_their_durations_and_the_speed_fills_in_zeros() {
    let d = decode(
        &files()
            .into_iter()
            .find(|f| f.0 == "animation.aseprite")
            .unwrap()
            .1,
    );
    assert_eq!(d.frames.len(), 3);
    let delays: Vec<_> = d.frames.iter().map(|f| f.delay).collect();
    assert_eq!(delays, [60, 100, 250].map(Duration::from_millis),);
    // 第一帧：红的在 (0,0)，绿的在 (1,1) 压在红的上面
    assert_eq!(at(&d, 0, 0, 0), RED);
    assert_eq!(at(&d, 0, 1, 1), GREEN);
}

#[test]
fn unknown_blend_modes_draw_as_normal_and_say_so() {
    let bytes = Ase::new(2, 2, 32)
        .frame(
            100,
            vec![
                layer(3, 0, 0, 0, 255),
                layer(3, 0, 0, 99, 255),
                cel(0, (0, 0), (2, 2), RED),
                cel(1, (0, 0), (2, 2), BLUE),
            ],
        )
        .write();
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), BLUE);
    assert!(
        d.note.as_deref().unwrap_or("").contains("混合模式"),
        "{:?}",
        d.note
    );
}

#[test]
fn a_damaged_cel_is_skipped_and_reported_without_hurting_the_others() {
    let good = cel(1, (0, 0), (2, 2), GREEN);
    let bad = cel(0, (0, 0), (2, 2), RED).truncated(12);
    let bytes = Ase::new(2, 2, 32)
        .frame(
            100,
            vec![layer(3, 0, 0, 0, 255), layer(3, 0, 0, 0, 255), bad, good],
        )
        .write();
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), GREEN);
    assert!(
        d.note.as_deref().unwrap_or("").contains("损坏"),
        "{:?}",
        d.note
    );
}

#[test]
fn an_unreadable_layer_block_keeps_its_place_so_the_other_layers_stay_aligned() {
    let bytes = Ase::new(2, 2, 32)
        .frame(
            100,
            vec![
                // 第一个图层块太短，读不出来；第二个正常，图元按序号 1 找它
                Chunk::new(0x2004, vec![3, 0]),
                layer(3, 0, 0, 0, 255),
                cel(1, (0, 0), (2, 2), GREEN),
            ],
        )
        .write();
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), GREEN);
    assert!(
        d.note.as_deref().unwrap_or("").contains("损坏"),
        "{:?}",
        d.note
    );
}

#[test]
fn a_file_without_layers_or_frames_is_refused() {
    let none = Ase::new(2, 2, 32).frame(100, vec![]).write();
    assert!(decode_hint(&none, Some("aseprite")).is_err());
    let mut zero_frames = plain((2, 2), (0, 0, 2, 2), RED);
    zero_frames[6] = 0;
    zero_frames[7] = 0;
    assert!(decode_hint(&zero_frames, Some("aseprite")).is_err());
    let mut zero_canvas = plain((2, 2), (0, 0, 2, 2), RED);
    zero_canvas[8] = 0;
    zero_canvas[9] = 0;
    assert!(decode_hint(&zero_canvas, Some("aseprite")).is_err());
}

#[test]
fn rgb_icc_profiles_are_kept_and_others_dropped() {
    let seed = |name| files().into_iter().find(|f| f.0 == name).unwrap().1;
    let d = decode(&seed("profile.aseprite"));
    assert!(d.meta.icc.is_some());
    assert!(decode(&seed("rgba.aseprite")).meta.icc.is_none());
    let gray_profile = crate::meta::testkit::icc_profile(b"GRAY", 600, 0x5A);
    let bytes = Ase::new(1, 1, 32)
        .frame(
            100,
            vec![
                Chunk::profile(Some(&gray_profile)),
                layer(3, 0, 0, 0, 255),
                cel(0, (0, 0), (1, 1), RED),
            ],
        )
        .write();
    assert!(decode(&bytes).meta.icc.is_none());
}

#[test]
fn chunks_the_decoder_does_not_use_are_skipped_cleanly() {
    let seed = files()
        .into_iter()
        .find(|f| f.0 == "extras.aseprite")
        .unwrap()
        .1;
    let d = decode(&seed);
    assert_eq!(at(&d, 0, 0, 0), [1, 2, 3, 255]);
    assert_eq!(d.note, None);
}

#[test]
fn truncating_a_file_anywhere_never_panics() {
    for (name, bytes) in files() {
        for cut in 0..bytes.len() {
            let _ = decode_hint(&bytes[..cut], Some("aseprite"));
        }
        // 也别在块的里面出事：把每个字节依次改成几个极端值
        for at in 0..bytes.len().min(400) {
            for value in [0x00, 0x7F, 0xFF] {
                let mut broken = bytes.clone();
                broken[at] = value;
                let _ = decode_hint(&broken, Some("aseprite"));
            }
        }
        let _ = name;
    }
}

#[test]
fn a_file_cut_inside_a_later_frame_keeps_the_frames_before_it() {
    let bytes = files()
        .into_iter()
        .find(|f| f.0 == "animation.aseprite")
        .unwrap()
        .1;
    // 头 128 字节，然后是各帧；在第三帧中间切断
    let first = u32::from_le_bytes(bytes[128..132].try_into().unwrap()) as usize;
    let second_at = 128 + first;
    let second = u32::from_le_bytes(bytes[second_at..second_at + 4].try_into().unwrap()) as usize;
    let third_at = second_at + second;
    let d = decode(&bytes[..third_at + 20]);
    assert!(d.frames.len() >= 2);
    assert!(
        d.note.as_deref().unwrap_or("").contains("截断"),
        "{:?}",
        d.note
    );
    // 刚好切在帧的交界处：文件头说有三帧，实际只有两帧
    let d = decode(&bytes[..third_at]);
    assert_eq!(d.frames.len(), 2);
    assert!(
        d.note.as_deref().unwrap_or("").contains("截断"),
        "{:?}",
        d.note
    );
}

#[test]
fn absurd_sizes_are_refused_without_allocating_them() {
    // 声称 65535 × 65535 的图元，数据只有几个字节
    let huge_cel = Ase::new(4, 4, 32)
        .frame(
            100,
            vec![
                layer(3, 0, 0, 0, 255),
                Chunk::cel(0, 0, 0, 255, 0, (65535, 65535), &[1, 2, 3, 4], true),
            ],
        )
        .write();
    assert!(decode_hint(&huge_cel, Some("aseprite")).is_err());
    // 图块集声称有四十亿个图块
    let huge_set = Ase::new(4, 4, 32)
        .frame(
            100,
            vec![
                layer(3, 0, 0, 0, 255),
                Chunk::tileset(0, 2, (65535, 65535), u32::MAX, &[1, 2, 3, 4]),
            ],
        )
        .write();
    assert!(decode_hint(&huge_set, Some("aseprite")).is_err());
    // 画布 65535 × 65535
    let mut canvas = plain((4, 4), (0, 0, 2, 2), RED);
    canvas[8..12].copy_from_slice(&[0xFF; 4]);
    assert!(decode_hint(&canvas, Some("aseprite")).is_err());
    // 调色板声称有四十亿项
    let mut huge_palette = vec![];
    huge_palette.extend(u32::MAX.to_le_bytes());
    huge_palette.extend(0u32.to_le_bytes());
    huge_palette.extend((u32::MAX - 1).to_le_bytes());
    huge_palette.extend([0; 8]);
    let bytes = Ase::new(2, 2, 8)
        .frame(
            100,
            vec![
                Chunk::new(0x2019, huge_palette),
                layer(3, 0, 0, 0, 255),
                Chunk::cel(0, 0, 0, 255, 0, (1, 1), &[1], true),
            ],
        )
        .write();
    let d = decode(&bytes);
    assert!(
        d.note.as_deref().unwrap_or("").contains("损坏"),
        "{:?}",
        d.note
    );
}

#[test]
fn layer_counts_and_group_depth_are_capped() {
    let many = Ase::new(2, 2, 32)
        .frame(100, (0..4097).map(|_| layer(3, 0, 0, 0, 255)).collect())
        .write();
    assert!(decode_hint(&many, Some("aseprite")).is_err());
    // 一层套一层，十七层深
    let deep = Ase::new(2, 2, 32)
        .frame(
            100,
            (0..17).map(|level| layer(3, 1, level, 0, 255)).collect(),
        )
        .write();
    assert!(decode_hint(&deep, Some("aseprite")).is_err());
    let fine = Ase::new(2, 2, 32)
        .frame(
            100,
            (0..16).map(|level| layer(3, 1, level, 0, 255)).collect(),
        )
        .write();
    assert!(decode_hint(&fine, Some("aseprite")).is_ok());
}

#[test]
fn a_frame_may_claim_more_chunks_than_it_has() {
    let mut bytes = plain((2, 2), (0, 0, 2, 2), RED);
    // 把第一帧的块数改成四十亿（新字段）：读到数据尽头就停
    bytes[128 + 12..128 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    let d = decode(&bytes);
    assert_eq!(at(&d, 0, 0, 0), RED);
}

#[test]
fn the_work_limit_stops_a_frame_instead_of_grinding_on() {
    let sprite = file::parse(&plain((64, 64), (0, 0, 64, 64), RED)).unwrap();
    assert!(matches!(
        Renderer::with_limit(&sprite, 100).frame(0),
        Err(Stop::Work)
    ));
    assert!(Renderer::with_limit(&sprite, 64 * 64).frame(0).is_ok());
    // 别的混合模式每个像素算得更重
    let modes = file::parse(
        &files()
            .into_iter()
            .find(|f| f.0 == "modes.aseprite")
            .unwrap()
            .1,
    )
    .unwrap();
    assert!(matches!(
        Renderer::with_limit(&modes, 16 * 19).frame(0),
        Err(Stop::Work)
    ));
}

#[test]
fn every_blend_mode_sample_changes_the_picture_somehow() {
    let seed = files()
        .into_iter()
        .find(|f| f.0 == "modes.aseprite")
        .unwrap()
        .1;
    let d = decode(&seed);
    assert_eq!(d.frames.len(), 1);
    assert_eq!(d.note, None);
    assert!(d.frames[0].bmp.px.iter().all(|&p| channels(p)[3] == 255));
}
