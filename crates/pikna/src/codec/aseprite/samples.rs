//! 测试用的 Aseprite 文件写手：按规范（`docs/ase-file-specs.md`）造出各种结构的样本。
//!
//! 单元测试用它造出确切知道答案的文件，模糊测试拿它们当种子。写手不检查合理性——
//! 要造坏文件就是要它让你随便写。

use std::io::Write;

use crate::i18n::tr;
use flate2::write::ZlibEncoder;
use flate2::Compression;

/// 一个块：类型加内容。
#[derive(Clone)]
pub(in crate::codec) struct Chunk {
    kind: u16,
    body: Vec<u8>,
}

fn le16(out: &mut Vec<u8>, v: u16) {
    out.extend(v.to_le_bytes());
}

fn le32(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_le_bytes());
}

fn string(out: &mut Vec<u8>, text: &str) {
    le16(out, text.len() as u16);
    out.extend(text.as_bytes());
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

impl Chunk {
    pub fn new(kind: u16, body: Vec<u8>) -> Self {
        Self { kind, body }
    }

    /// 图层块。`tileset` 只有图块图层要给。
    pub fn layer(
        flags: u16,
        kind: u16,
        level: u16,
        mode: u16,
        opacity: u8,
        name: &str,
        tileset: Option<u32>,
    ) -> Self {
        let mut b = Vec::new();
        le16(&mut b, flags);
        le16(&mut b, kind);
        le16(&mut b, level);
        le16(&mut b, 0);
        le16(&mut b, 0);
        le16(&mut b, mode);
        b.push(opacity);
        b.extend([0; 3]);
        string(&mut b, name);
        if let Some(id) = tileset {
            le32(&mut b, id);
        }
        Self::new(0x2004, b)
    }

    /// 图元块的前半：层、位置、不透明度、类型、z 序。
    fn cel_head(layer: u16, x: i16, y: i16, opacity: u8, kind: u16, z: i16) -> Vec<u8> {
        let mut b = Vec::new();
        le16(&mut b, layer);
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b.push(opacity);
        le16(&mut b, kind);
        b.extend(z.to_le_bytes());
        b.extend([0; 5]);
        b
    }

    /// 一块位图图元；`packed` 为假就存成未压缩的（类型 0）。
    #[allow(clippy::too_many_arguments)]
    pub fn cel(
        layer: u16,
        x: i16,
        y: i16,
        opacity: u8,
        z: i16,
        (w, h): (u16, u16),
        pixels: &[u8],
        packed: bool,
    ) -> Self {
        let mut b = Self::cel_head(layer, x, y, opacity, if packed { 2 } else { 0 }, z);
        le16(&mut b, w);
        le16(&mut b, h);
        if packed {
            b.extend(zlib(pixels));
        } else {
            b.extend(pixels);
        }
        Self::new(0x2005, b)
    }

    /// 截掉末尾的几个字节：造被截断的数据。
    pub fn truncated(mut self, bytes: usize) -> Self {
        let keep = self.body.len().saturating_sub(bytes);
        self.body.truncate(keep);
        self
    }

    /// 链到前面某一帧的图元。
    pub fn linked(layer: u16, x: i16, y: i16, opacity: u8, z: i16, frame: u16) -> Self {
        let mut b = Self::cel_head(layer, x, y, opacity, 1, z);
        le16(&mut b, frame);
        Self::new(0x2005, b)
    }

    /// 图块图元：`bits` 是每个图块占几位（8、16、32），`flips` 依次是 X、Y、对角线翻转的位。
    #[allow(clippy::too_many_arguments)]
    pub fn tilemap(
        layer: u16,
        x: i16,
        y: i16,
        opacity: u8,
        (w, h): (u16, u16),
        bits: u16,
        masks: [u32; 4],
        tiles: &[u32],
    ) -> Self {
        let mut b = Self::cel_head(layer, x, y, opacity, 3, 0);
        le16(&mut b, w);
        le16(&mut b, h);
        le16(&mut b, bits);
        for mask in masks {
            le32(&mut b, mask);
        }
        b.extend([0; 10]);
        let mut raw = Vec::new();
        for &tile in tiles {
            match bits {
                8 => raw.push(tile as u8),
                16 => le16(&mut raw, tile as u16),
                _ => le32(&mut raw, tile),
            }
        }
        b.extend(zlib(&raw));
        Self::new(0x2005, b)
    }

    /// 新式调色板块：从 `first` 开始的这些项。
    pub fn palette(total: u32, first: u32, colors: &[[u8; 4]]) -> Self {
        let mut b = Vec::new();
        le32(&mut b, total);
        le32(&mut b, first);
        le32(&mut b, first + colors.len() as u32 - 1);
        b.extend([0; 8]);
        for (i, c) in colors.iter().enumerate() {
            // 单数的项带名字，顺便走一遍“带名字的项”那条路
            let named = i % 2 == 1;
            le16(&mut b, u16::from(named));
            b.extend(c);
            if named {
                string(&mut b, tr("颜色"));
            }
        }
        Self::new(0x2019, b)
    }

    /// 老式调色板块：一个包。`six_bit` 为真是 0x0011（分量 0 到 63）。
    pub fn old_palette(skip: u8, colors: &[[u8; 3]], six_bit: bool) -> Self {
        let mut b = Vec::new();
        le16(&mut b, 1);
        b.push(skip);
        b.push(colors.len() as u8);
        for c in colors {
            b.extend(c);
        }
        Self::new(if six_bit { 0x0011 } else { 0x0004 }, b)
    }

    /// 图块集块：带着图块的像素（`flags` 的第 2 位）。
    pub fn tileset(id: u32, flags: u32, (w, h): (u16, u16), count: u32, pixels: &[u8]) -> Self {
        let mut b = Vec::new();
        le32(&mut b, id);
        le32(&mut b, flags);
        le32(&mut b, count);
        le16(&mut b, w);
        le16(&mut b, h);
        b.extend(1i16.to_le_bytes());
        b.extend([0; 14]);
        string(&mut b, "tiles");
        if flags & 1 != 0 {
            le32(&mut b, 1);
            le32(&mut b, 0);
        }
        if flags & 2 != 0 {
            let packed = zlib(pixels);
            le32(&mut b, packed.len() as u32);
            b.extend(packed);
        }
        Self::new(0x2023, b)
    }

    /// 颜色配置文件块：`icc` 为 `Some` 是内嵌的 ICC，否则 sRGB。
    pub fn profile(icc: Option<&[u8]>) -> Self {
        let mut b = Vec::new();
        le16(&mut b, if icc.is_some() { 2 } else { 1 });
        le16(&mut b, 0);
        le32(&mut b, 0x10000);
        b.extend([0; 8]);
        if let Some(icc) = icc {
            le32(&mut b, icc.len() as u32);
            b.extend(icc);
        }
        Self::new(0x2007, b)
    }
}

/// 要写出去的文件。
pub(in crate::codec) struct Ase {
    pub w: u16,
    pub h: u16,
    /// 色深：8、16、32。
    pub bits: u16,
    pub flags: u32,
    pub speed: u16,
    pub transparent: u8,
    /// 每帧的时长与块。
    pub frames: Vec<(u16, Vec<Chunk>)>,
}

impl Ase {
    pub fn new(w: u16, h: u16, bits: u16) -> Self {
        Self {
            w,
            h,
            bits,
            // 图层不透明度有效（Aseprite 1.2 以来都带这一位）
            flags: 1,
            speed: 100,
            transparent: 0,
            frames: Vec::new(),
        }
    }

    pub fn frame(mut self, ms: u16, chunks: Vec<Chunk>) -> Self {
        self.frames.push((ms, chunks));
        self
    }

    pub fn flags(mut self, flags: u32) -> Self {
        self.flags = flags;
        self
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        le32(&mut out, 0);
        le16(&mut out, 0xA5E0);
        le16(&mut out, self.frames.len() as u16);
        le16(&mut out, self.w);
        le16(&mut out, self.h);
        le16(&mut out, self.bits);
        le32(&mut out, self.flags);
        le16(&mut out, self.speed);
        le32(&mut out, 0);
        le32(&mut out, 0);
        out.push(self.transparent);
        out.extend([0; 3]);
        le16(&mut out, 0);
        out.extend([1, 1]);
        out.extend([0; 8]);
        out.resize(128, 0);
        for (ms, chunks) in &self.frames {
            let mut body = Vec::new();
            for chunk in chunks {
                le32(&mut body, chunk.body.len() as u32 + 6);
                le16(&mut body, chunk.kind);
                body.extend(&chunk.body);
            }
            le32(&mut out, body.len() as u32 + 16);
            le16(&mut out, 0xF1FA);
            le16(&mut out, chunks.len().min(0xFFFF) as u16);
            le16(&mut out, *ms);
            out.extend([0; 2]);
            le32(&mut out, chunks.len() as u32);
            out.extend(body);
        }
        let size = out.len() as u32;
        out[..4].copy_from_slice(&size.to_le_bytes());
        out
    }
}

/// 一个纯色的 `w×h` 的 RGBA 块。
pub(in crate::codec) fn solid(w: usize, h: usize, color: [u8; 4]) -> Vec<u8> {
    color.repeat(w * h)
}

/// 种子文件，给模糊测试：覆盖各种块、各种图元、各种色深与结构。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let rgba = |c: [u8; 4]| solid(4, 4, c);
    let layer = |flags, kind, level, mode, opacity, name| {
        Chunk::layer(flags, kind, level, mode, opacity, name, None)
    };
    let mut files = Vec::new();

    files.push((
        "rgba.aseprite",
        Ase::new(4, 4, 32)
            .frame(
                100,
                vec![
                    Chunk::profile(None),
                    layer(3, 0, 0, 0, 255, tr("底")),
                    layer(3, 0, 0, 1, 200, tr("上")),
                    Chunk::cel(0, 0, 0, 255, 0, (4, 4), &rgba([200, 60, 30, 255]), true),
                    Chunk::cel(
                        1,
                        1,
                        1,
                        255,
                        0,
                        (2, 2),
                        &solid(2, 2, [30, 90, 220, 180]),
                        true,
                    ),
                ],
            )
            .write(),
    ));

    // 十九种混合模式各一层，叠在同一块底色上
    let mut modes = vec![layer(3, 0, 0, 0, 255, tr("底"))];
    let mut cels = vec![Chunk::cel(
        0,
        0,
        0,
        255,
        0,
        (4, 4),
        &rgba([180, 90, 40, 255]),
        true,
    )];
    for mode in 0..19u16 {
        modes.push(layer(3, 0, 0, mode, 230, tr("模式")));
        cels.push(Chunk::cel(
            mode + 1,
            0,
            0,
            255,
            0,
            (4, 4),
            &rgba([60 + mode as u8 * 9, 200 - mode as u8 * 7, 120, 220]),
            true,
        ));
    }
    modes.extend(cels);
    files.push((
        "modes.aseprite",
        Ase::new(4, 4, 32).frame(100, modes).write(),
    ));

    files.push((
        "gray.aseprite",
        Ase::new(4, 4, 16)
            .frame(
                100,
                vec![
                    layer(3, 0, 0, 0, 255, tr("灰")),
                    Chunk::cel(
                        0,
                        0,
                        0,
                        255,
                        0,
                        (2, 2),
                        &[10, 255, 120, 255, 200, 128, 250, 0],
                        true,
                    ),
                ],
            )
            .write(),
    ));

    let mut indexed = Ase::new(4, 4, 8);
    indexed.transparent = 0;
    files.push((
        "indexed.aseprite",
        indexed
            .frame(
                100,
                vec![
                    Chunk::palette(
                        4,
                        0,
                        &[
                            [0, 0, 0, 255],
                            [255, 0, 0, 255],
                            [0, 255, 0, 128],
                            [0, 0, 255, 255],
                        ],
                    ),
                    layer(3, 0, 0, 0, 255, tr("图层")),
                    layer(11, 0, 0, 0, 255, tr("背景")),
                    Chunk::cel(0, 0, 0, 255, 0, (2, 2), &[0, 1, 2, 3], true),
                    Chunk::cel(1, 2, 2, 255, 0, (2, 2), &[0, 1, 2, 3], true),
                ],
            )
            .write(),
    ));

    let mut old = Ase::new(4, 4, 8);
    old.transparent = 0;
    files.push((
        "old-palette.aseprite",
        old.frame(
            100,
            vec![
                Chunk::old_palette(0, &[[0, 0, 0], [255, 0, 0]], false),
                Chunk::old_palette(2, &[[0, 63, 0], [0, 0, 32]], true),
                layer(3, 0, 0, 0, 255, tr("图层")),
                Chunk::cel(0, 0, 0, 255, 0, (2, 2), &[0, 1, 2, 3], false),
            ],
        )
        .write(),
    ));

    // 图层组：嵌套、隐藏、带混合模式与不透明度（文件头第 2 位）
    files.push((
        "groups.aseprite",
        Ase::new(4, 4, 32)
            .flags(3)
            .frame(
                100,
                vec![
                    layer(3, 0, 0, 0, 255, tr("底")),
                    layer(3, 1, 0, 1, 128, tr("组")),
                    layer(3, 0, 1, 0, 255, tr("组内")),
                    layer(3, 1, 1, 0, 255, tr("子组")),
                    layer(3, 0, 2, 2, 255, tr("子组内")),
                    layer(2, 1, 0, 0, 255, tr("隐藏的组")),
                    layer(3, 0, 1, 0, 255, tr("隐藏的组内")),
                    Chunk::cel(0, 0, 0, 255, 0, (4, 4), &rgba([200, 200, 60, 255]), true),
                    Chunk::cel(2, 0, 0, 255, 0, (3, 3), &rgba([40, 90, 200, 255]), true),
                    Chunk::cel(4, 1, 1, 255, 0, (3, 3), &rgba([220, 60, 60, 200]), true),
                    Chunk::cel(6, 0, 0, 255, 0, (4, 4), &rgba([0, 0, 0, 255]), true),
                ],
            )
            .write(),
    ));

    // 动画：链接的图元、各帧不同的时长、z 序
    files.push((
        "animation.aseprite",
        Ase::new(4, 4, 32)
            .frame(
                60,
                vec![
                    layer(19, 0, 0, 0, 255, tr("甲")),
                    layer(3, 0, 0, 0, 255, tr("乙")),
                    Chunk::cel(
                        0,
                        0,
                        0,
                        255,
                        0,
                        (2, 2),
                        &solid(2, 2, [255, 0, 0, 255]),
                        true,
                    ),
                    Chunk::cel(
                        1,
                        1,
                        1,
                        255,
                        0,
                        (2, 2),
                        &solid(2, 2, [0, 255, 0, 255]),
                        true,
                    ),
                ],
            )
            .frame(
                0,
                vec![
                    Chunk::linked(0, 0, 0, 255, 0, 0),
                    Chunk::cel(
                        1,
                        2,
                        2,
                        128,
                        1,
                        (2, 2),
                        &solid(2, 2, [0, 0, 255, 255]),
                        true,
                    ),
                ],
            )
            .frame(250, vec![Chunk::linked(0, 0, 0, 255, -1, 0)])
            .write(),
    ));

    // 图块图层：三种每图块的位数、各种翻转、空白图块
    let tile: Vec<u8> = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 255],
    ]
    .concat();
    let blank = vec![0u8; 16];
    let tileset_pixels = [blank, tile].concat();
    for bits in [8u16, 16, 32] {
        let name = match bits {
            8 => "tilemap8.aseprite",
            16 => "tilemap16.aseprite",
            _ => "tilemap32.aseprite",
        };
        files.push((
            name,
            Ase::new(4, 4, 32)
                .frame(
                    100,
                    vec![
                        Chunk::tileset(0, 6, (2, 2), 2, &tileset_pixels),
                        Chunk::layer(3, 2, 0, 0, 255, tr("图块"), Some(0)),
                        Chunk::tilemap(
                            0,
                            0,
                            0,
                            255,
                            (2, 2),
                            bits,
                            [0x1FFF_FFFF, 0x2000_0000, 0x4000_0000, 0x8000_0000],
                            &[1, 0x2000_0001, 0x4000_0001, 0x8000_0001],
                        ),
                    ],
                )
                .write(),
        ));
    }

    files.push((
        "profile.aseprite",
        Ase::new(2, 2, 32)
            .frame(
                100,
                vec![
                    Chunk::profile(Some(&crate::meta::testkit::icc_profile(b"RGB ", 600, 0x5A))),
                    layer(3, 0, 0, 0, 255, tr("图层")),
                    Chunk::cel(
                        0,
                        0,
                        0,
                        255,
                        0,
                        (2, 2),
                        &solid(2, 2, [90, 120, 200, 255]),
                        true,
                    ),
                ],
            )
            .write(),
    ));

    // 解码器不认的块：标签、用户数据、切片、图元的附加信息、外部文件
    let mut tags = vec![1, 0];
    tags.extend([0; 8]);
    // 从第 0 帧到第 0 帧，正向，播放次数 0，六个保留字节，标签颜色，再补一个字节
    tags.extend([0, 0, 0, 0, 0, 0, 0]);
    tags.extend([0; 6]);
    tags.extend([255, 0, 0, 0]);
    string(&mut tags, tr("走"));
    files.push((
        "extras.aseprite",
        Ase::new(2, 2, 32)
            .flags(5)
            .frame(
                100,
                vec![
                    layer(3, 0, 0, 0, 255, tr("图层")),
                    Chunk::new(0x2018, tags),
                    Chunk::new(0x2020, vec![1, 0, 0, 0, 2, 0, b'h', b'i']),
                    Chunk::new(0x2022, vec![0; 40]),
                    Chunk::new(0x2008, vec![0; 12]),
                    Chunk::cel(0, 0, 0, 255, 0, (2, 2), &solid(2, 2, [1, 2, 3, 255]), true),
                    Chunk::new(0x2006, vec![0; 36]),
                ],
            )
            .write(),
    ));

    files
}
