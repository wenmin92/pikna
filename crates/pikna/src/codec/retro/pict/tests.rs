//! PICT 的测试：手拼的文件，像素是已知的。ImageMagick 与 netpbm 写的文件、带 JPEG 的 PICT 在 `fixture_tests` 里。

use super::*;
use crate::codec::fixture_tests::still;
use crate::codec::{self, Decoded};

const W: usize = 16;
const H: usize = 8;

const RED_PX: [u8; 4] = [255, 0, 0, 255];
const BLUE_PX: [u8; 4] = [0, 0, 255, 255];
const WHITE_PX: [u8; 4] = [255, 255, 255, 255];
const BLACK_PX: [u8; 4] = [0, 0, 0, 255];

/// 调色板：白、红、绿、蓝，编号 0 到 3。
const PALETTE: [[u8; 3]; 4] = [[255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255]];

const JPEG: &[u8] = include_bytes!("../../../../tests/fixtures/gradient.jpg");
const PNG: &[u8] = include_bytes!("../../../../tests/fixtures/quad.png");

/// 一幅图：一行行的 RGBA（非预乘）。
type Image = Vec<Vec<[u8; 4]>>;

// ───────────────────────────── 造图 ─────────────────────────────

/// 四象限图：左上红、右上蓝、左下绿、右下白；`alpha` 时左下绿色 alpha=128、右下白色 alpha=0。
fn quad(w: usize, h: usize, alpha: bool) -> Image {
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| match (y < h / 2, x < w / 2) {
                    (true, true) => RED_PX,
                    (true, false) => BLUE_PX,
                    (false, true) => [0, 255, 0, if alpha { 128 } else { 255 }],
                    (false, false) => [255, 255, 255, if alpha { 0 } else { 255 }],
                })
                .collect()
        })
        .collect()
}

/// 2×2 一格的棋盘：`dark` 与白色相间。
fn checker(w: usize, h: usize, dark: [u8; 4]) -> Image {
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    if (x / 2 + y / 2) % 2 == 0 {
                        dark
                    } else {
                        WHITE_PX
                    }
                })
                .collect()
        })
        .collect()
}

fn solid(w: usize, h: usize, px: [u8; 4]) -> Image {
    vec![vec![px; w]; h]
}

/// 图应有的像素（预乘的 `0xAARRGGBB`）。
fn expected(img: &Image) -> Vec<u32> {
    img.iter()
        .flatten()
        .map(|&[r, g, b, a]| premul(r, g, b, a))
        .collect()
}

// ───────────────────────────── 写数据 ─────────────────────────────

/// 往字节串里写大端的数。
trait Put {
    fn put16(&mut self, v: i32);
    fn put32(&mut self, v: u32);
    fn put_rect(&mut self, r: [i16; 4]);
}

impl Put for Vec<u8> {
    fn put16(&mut self, v: i32) {
        self.extend_from_slice(&(v as u16).to_be_bytes());
    }

    fn put32(&mut self, v: u32) {
        self.extend_from_slice(&v.to_be_bytes());
    }

    fn put_rect(&mut self, r: [i16; 4]) {
        for v in r {
            self.put16(i32::from(v));
        }
    }
}

/// 一行 PackBits：重复两次以上的成一段重复，其余照抄；`unit` 是单位的字节数。
fn pack_bits(row: &[u8], unit: usize) -> Vec<u8> {
    let items: Vec<&[u8]> = row.chunks(unit).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let mut run = 1;
        while i + run < items.len() && run < 128 && items[i + run] == items[i] {
            run += 1;
        }
        if run >= 2 {
            out.push((257 - run) as u8);
            out.extend_from_slice(items[i]);
            i += run;
        } else {
            let start = i;
            i += 1;
            while i < items.len()
                && i - start < 128
                && (i + 1 >= items.len() || items[i] != items[i + 1])
            {
                i += 1;
            }
            out.push((i - start - 1) as u8);
            for item in &items[start..i] {
                out.extend_from_slice(item);
            }
        }
    }
    out
}

/// 每行打包，前面带这一行的字节数（`wide` 是 2 个字节，否则 1 个）。
fn packed(rows: &[Vec<u8>], unit: usize, wide: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for row in rows {
        let bytes = pack_bits(row, unit);
        if wide {
            out.put16(bytes.len() as i32);
        } else {
            out.push(bytes.len() as u8);
        }
        out.extend(bytes);
    }
    out
}

fn raw(rows: &[Vec<u8>]) -> Vec<u8> {
    rows.concat()
}

/// 每个像素 `bits` 位的行，高位在前；`index` 给出每个像素的编号。
fn indexed_rows(img: &Image, bits: usize, index: impl Fn([u8; 4]) -> u8) -> Vec<Vec<u8>> {
    let per_byte = 8 / bits;
    img.iter()
        .map(|row| {
            row.chunks(per_byte)
                .map(|chunk| {
                    chunk
                        .iter()
                        .enumerate()
                        .fold(0u8, |byte, (i, &p)| byte | index(p) << (8 - bits * (i + 1)))
                })
                .collect()
        })
        .collect()
}

fn index_of(p: [u8; 4]) -> u8 {
    PALETTE
        .iter()
        .position(|c| c[..] == p[..3])
        .expect("调色板里没有这个颜色") as u8
}

fn direct16_rows(img: &Image) -> Vec<Vec<u8>> {
    img.iter()
        .map(|row| {
            row.iter()
                .flat_map(|&[r, g, b, _]| {
                    let v = u16::from(r >> 3) << 10 | u16::from(g >> 3) << 5 | u16::from(b >> 3);
                    v.to_be_bytes()
                })
                .collect()
        })
        .collect()
}

/// 32 位像素的行：打包方式 1 是每像素 4 个字节（空位或 Alpha、红、绿、蓝），2 是去掉空位的 3 个字节，
/// 其余是每个分量一整行（带 Alpha 的 Alpha 在最前）。
fn direct32_rows(img: &Image, pack: u16, alpha: bool) -> Vec<Vec<u8>> {
    img.iter()
        .map(|row| match pack {
            1 => row
                .iter()
                .flat_map(|&[r, g, b, a]| [if alpha { a } else { 0x7F }, r, g, b])
                .collect(),
            2 => row.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect(),
            _ => {
                let plane = |i: usize| row.iter().map(move |p| p[i]);
                let mut bytes: Vec<u8> = Vec::new();
                if alpha {
                    bytes.extend(plane(3));
                }
                for i in 0..3 {
                    bytes.extend(plane(i));
                }
                bytes
            }
        })
        .collect()
}

/// 颜色表：每项是（值，颜色）。`flags` 的 0x8000 位说明按先后顺序编号。
fn table_values(entries: &[(u16, [u8; 3])], flags: u16) -> Vec<u8> {
    let mut t = Vec::new();
    t.put32(0); // ctSeed
    t.put16(i32::from(flags));
    t.put16(entries.len() as i32 - 1);
    for &(value, color) in entries {
        t.put16(i32::from(value));
        for c in color {
            t.put16(i32::from(c) * 257);
        }
    }
    t
}

/// 各项自带编号、就是它们的先后顺序的颜色表。
fn table(colors: &[[u8; 3]], flags: u16) -> Vec<u8> {
    let entries: Vec<(u16, [u8; 3])> = colors
        .iter()
        .enumerate()
        .map(|(i, &c)| (i as u16, c))
        .collect();
    table_values(&entries, flags)
}

// ───────────────────────────── 位图指令 ─────────────────────────────

/// 一条位图指令（BitsRect 一类）；各字段照指令里的样子，造出来后按需要改。
#[derive(Clone)]
struct Bits {
    op: u16,
    bounds: [i16; 4],
    src: [i16; 4],
    dst: [i16; 4],
    row_bytes: usize,
    pack_type: u16,
    pixel_size: u16,
    cmp_count: u16,
    /// 黑白位图（不是 PixMap）。
    plain: bool,
    table: Vec<u8>,
    /// 蒙版区域在 10 个字节的矩形之外多出来的字节数；`None` 是没有蒙版（Rect 类的指令）。
    mask: Option<usize>,
    data: Vec<u8>,
}

impl Bits {
    /// 一块 `w`×`h`、摆在 (0, 0) 的位图。
    fn new(op: u16, w: usize, h: usize) -> Self {
        let whole = [0, 0, h as i16, w as i16];
        Self {
            op,
            bounds: whole,
            src: whole,
            dst: whole,
            row_bytes: 0,
            pack_type: 0,
            pixel_size: 8,
            cmp_count: 1,
            plain: false,
            table: Vec::new(),
            mask: matches!(op, 0x91 | 0x99 | 0x9B).then_some(0),
            data: Vec::new(),
        }
    }

    /// 从 rowBytes 起到颜色表止（PixMap 的全部）；黑白位图只有 rowBytes 与边框。
    fn head(&self) -> Vec<u8> {
        let mut d = Vec::new();
        if self.plain {
            d.put16(self.row_bytes as i32);
            d.put_rect(self.bounds);
            return d;
        }
        d.put16(self.row_bytes as i32 | 0x8000);
        d.put_rect(self.bounds);
        d.put16(0); // pmVersion
        d.put16(i32::from(self.pack_type));
        d.put32(0); // packSize
        d.put32(72 << 16); // hRes
        d.put32(72 << 16); // vRes
        d.put16(if self.pixel_size > 8 { 16 } else { 0 }); // pixelType
        d.put16(i32::from(self.pixel_size));
        d.put16(i32::from(self.cmp_count));
        d.put16(match self.pixel_size {
            32.. => 8,
            9..=31 => 5,
            bits => i32::from(bits),
        }); // cmpSize
        d.put32(0); // planeBytes
        d.put32(0); // pmTable
        d.put32(0); // pmReserved
        d.extend_from_slice(&self.table);
        d
    }

    /// 操作码后面的全部数据。
    fn payload(&self) -> Vec<u8> {
        let mut d = Vec::new();
        if matches!(self.op, 0x9A | 0x9B) {
            d.put32(0x0000_00FF); // baseAddr
        }
        d.extend(self.head());
        d.put_rect(self.src);
        d.put_rect(self.dst);
        d.put16(0); // 传输模式
        if let Some(extra) = self.mask {
            d.put16(10 + extra as i32);
            d.put_rect(self.dst);
            d.extend(std::iter::repeat_n(0x7F, extra));
        }
        d.extend_from_slice(&self.data);
        d
    }
}

/// 调色板图：位图指令 `op`（0x98 一类的打包，0x90 一类的不打包），每像素 `bits` 位，颜色表按先后顺序编号。
fn indexed(op: u16, img: &Image, bits: usize, wide: bool) -> Bits {
    let (w, h) = (img[0].len(), img.len());
    let rows = indexed_rows(img, bits, index_of);
    let row_bytes = rows[0].len();
    let compressed = !matches!(op, 0x90 | 0x91) && row_bytes >= 8;
    Bits {
        row_bytes,
        pixel_size: bits as u16,
        table: table(&PALETTE[..PALETTE.len().min(1 << bits)], 0x8000),
        data: if compressed {
            packed(&rows, 1, wide || row_bytes > 250)
        } else {
            raw(&rows)
        },
        ..Bits::new(op, w, h)
    }
}

/// 黑白位图：1 是黑，凡不是白的都算黑。
fn black_white(op: u16, img: &Image) -> Bits {
    let (w, h) = (img[0].len(), img.len());
    let rows = indexed_rows(img, 1, |p| u8::from(p[..3] != [255, 255, 255]));
    let row_bytes = rows[0].len();
    let compressed = !matches!(op, 0x90 | 0x91) && row_bytes >= 8;
    Bits {
        row_bytes,
        plain: true,
        data: if compressed {
            packed(&rows, 1, false)
        } else {
            raw(&rows)
        },
        ..Bits::new(op, w, h)
    }
}

/// 16 位像素（DirectBitsRect）：打包方式 1 是原样，3 是按 16 位的字打包。
fn direct16(img: &Image, pack: u16) -> Bits {
    let (w, h) = (img[0].len(), img.len());
    let rows = direct16_rows(img);
    Bits {
        row_bytes: w * 2,
        pack_type: pack,
        pixel_size: 16,
        cmp_count: 3,
        data: if pack == 3 {
            packed(&rows, 2, w * 2 > 250)
        } else {
            raw(&rows)
        },
        ..Bits::new(0x9A, w, h)
    }
}

/// 32 位像素（DirectBitsRect）：打包方式见 [`direct32_rows`]，0 与 4 都是按分量打包；
/// `wide` 让每行前面的字节数用 2 个字节（`rowBytes` 大于 250 时本来就是）。
fn direct32(img: &Image, pack: u16, alpha: bool, wide: bool) -> Bits {
    let (w, h) = (img[0].len(), img.len());
    let rows = direct32_rows(img, pack, alpha);
    Bits {
        row_bytes: w * 4,
        pack_type: pack,
        pixel_size: 32,
        cmp_count: if alpha { 4 } else { 3 },
        data: if matches!(pack, 0 | 4) {
            packed(&rows, 1, wide || w * 4 > 250)
        } else {
            raw(&rows)
        },
        ..Bits::new(0x9A, w, h)
    }
}

// ───────────────────────────── 整份文件 ─────────────────────────────

/// 一份 PICT。
struct Pict {
    v2: bool,
    /// 文件开头 512 字节的头里填什么；`None` 是没有这个头。
    preface: Option<u8>,
    frame: [i16; 4],
    body: Vec<u8>,
}

impl Pict {
    fn new(w: usize, h: usize) -> Self {
        Self {
            v2: true,
            preface: Some(0),
            frame: [0, 0, h as i16, w as i16],
            body: Vec::new(),
        }
    }

    fn v1(mut self) -> Self {
        self.v2 = false;
        self
    }

    fn preface(mut self, fill: u8) -> Self {
        self.preface = Some(fill);
        self
    }

    fn no_preface(mut self) -> Self {
        self.preface = None;
        self
    }

    fn frame(mut self, frame: [i16; 4]) -> Self {
        self.frame = frame;
        self
    }

    /// 第二版的指令都从偶数偏移开始。
    fn align(&mut self) {
        if self.v2 && self.body.len() % 2 == 1 {
            self.body.push(0);
        }
    }

    /// 一条指令：操作码与后面的数据。
    fn op(mut self, op: u16, data: &[u8]) -> Self {
        if self.v2 {
            self.align();
            self.body.put16(i32::from(op));
        } else {
            self.body
                .push(u8::try_from(op).expect("第一版的操作码只有 1 个字节"));
        }
        self.body.extend_from_slice(data);
        self
    }

    fn bits(self, bits: &Bits) -> Self {
        self.op(bits.op, &bits.payload())
    }

    fn build(mut self) -> Vec<u8> {
        self.align();
        let mut pic = Vec::new();
        pic.put16(0); // 大小：下面补
        pic.put_rect(self.frame);
        if self.v2 {
            pic.extend_from_slice(&[0x00, 0x11, 0x02, 0xFF]);
            // 扩展的头：版本 -2、保留、水平与垂直分辨率、源矩形、保留
            pic.put16(0x0C00);
            pic.put16(-2);
            pic.put16(0);
            pic.put32(72 << 16);
            pic.put32(72 << 16);
            pic.put_rect(self.frame);
            pic.put32(0);
            pic.extend_from_slice(&self.body);
            pic.put16(0x00FF);
        } else {
            pic.extend_from_slice(&[0x11, 0x01]);
            pic.extend_from_slice(&self.body);
            pic.push(0xFF);
        }
        let size = pic.len() as u16; // 只存低 16 位
        pic[..2].copy_from_slice(&size.to_be_bytes());
        let mut file = vec![self.preface.unwrap_or(0); self.preface.map_or(0, |_| PREFACE)];
        file.extend(pic);
        file
    }
}

/// 一幅整图的 PICT：边框与位图一样大，打包方式 4 的 32 位像素。
fn simple(img: &Image) -> Vec<u8> {
    Pict::new(img[0].len(), img.len())
        .bits(&direct32(img, 4, false, false))
        .build()
}

// ───────────────────────────── 看结果 ─────────────────────────────

fn decoded(file: &[u8]) -> Decoded {
    decode(file).unwrap_or_else(|e| panic!("解码失败: {e:?}"))
}

/// 解出来的图应当与 `want` 一模一样，也不该带说明。
fn assert_picture(label: &str, file: &[u8], want: &Image) {
    let d = decoded(file);
    assert_eq!(d.format, "PICT");
    assert_eq!(d.note, None, "{label}: 不该有说明");
    let bmp = still(d);
    assert_eq!((bmp.w, bmp.h), (want[0].len(), want.len()), "{label}: 尺寸");
    let want = expected(want);
    if let Some(at) = bmp.px.iter().zip(&want).position(|(a, b)| a != b) {
        panic!(
            "{label}: 第 {} 行第 {} 列：得到 {:#010X}，期望 {:#010X}",
            at / bmp.w,
            at % bmp.w,
            bmp.px[at],
            want[at]
        );
    }
}

/// 解码应当失败，返回失败的原因。
fn error_text(file: &[u8]) -> String {
    match decode(file) {
        Ok(d) => panic!("应当失败，却解出了 {} 幅图", d.frames.len()),
        Err(e) => e.reason().to_owned(),
    }
}

fn note_of(file: &[u8]) -> String {
    decoded(file).note.expect("应当带一句说明")
}

// ───────────────────────────── 认文件 ─────────────────────────────

#[test]
fn all_the_ways_a_second_version_picture_can_start() {
    let img = quad(W, H, false);
    let make = || Pict::new(W, H).bits(&direct32(&img, 4, false, false));
    // 有 512 字节的头、头里是别的东西、没有头：认的是第二版的版本指令
    for (label, file) in [
        ("全零的头", make().build()),
        ("头里有别的东西", make().preface(0xAA).build()),
        ("没有头", make().no_preface().build()),
    ] {
        assert!(is_pict(&file, None), "{label}");
        assert_picture(label, &file, &img);
    }
}

#[test]
fn version_one_files_need_the_extension_or_a_zero_preface() {
    let img = checker(W, H, BLACK_PX);
    let make = || Pict::new(W, H).v1().bits(&black_white(0x90, &img));
    // 前面是全零的 512 字节头，边框不是空的：认
    let plain = make().build();
    assert!(is_pict(&plain, None));
    assert_picture("全零的头", &plain, &img);
    // 头里有别的东西或没有头：只剩两个字节的版本指令，要扩展名来认
    for (label, file) in [
        ("头里有别的东西", make().preface(0xAA).build()),
        ("没有头", make().no_preface().build()),
    ] {
        assert!(!is_pict(&file, None), "{label}");
        assert!(!is_pict(&file, Some("png")), "{label}");
        for ext in ["pict", "pct", "pic"] {
            assert!(is_pict(&file, Some(ext)), "{label}：{ext}");
        }
        assert_picture(label, &file, &img);
    }
    // 边框是空的不算
    let empty = make().frame([0, 0, 0, 0]).build();
    assert!(!is_pict(&empty, None));
    assert!(!is_pict(&empty, Some("pict")));
}

#[test]
fn things_that_only_look_a_little_like_a_picture_are_not_pictures() {
    assert!(!is_pict(&[], None));
    assert!(!is_pict(&[0; 600], None));
    assert!(!is_pict(&[0xFF; 600], Some("pict")));
    // 第二版的版本指令都对，但边框是倒的（右边在左边的左边）
    let mut file = simple(&quad(W, H, false));
    file[PREFACE + 4..PREFACE + 6].copy_from_slice(&20i16.to_be_bytes());
    assert!(!is_pict(&file, None));
    assert!(!is_pict(&file, Some("pict")));
    // 只有头
    assert!(!is_pict(&simple(&quad(W, H, false))[..PREFACE + 13], None));
}

#[test]
fn the_front_door_finds_pictures_by_content() {
    let img = quad(W, H, false);
    let d = codec::decode(&simple(&img)).expect("应当认得");
    assert_eq!(d.format, "PICT");
    assert_eq!(still(d).px, expected(&img));
}

// ───────────────────────────── 像素的排列 ─────────────────────────────

#[test]
fn black_and_white_bitmaps_use_one_for_black() {
    for (label, w, op) in [
        ("一行不到 8 个字节，原样存放", W, 0x98),
        ("打包", 96, 0x98),
        ("BitsRect：不打包", 96, 0x90),
        ("BitsRect：一行不到 8 个字节", W, 0x90),
    ] {
        let img = checker(w, H, BLACK_PX);
        let file = Pict::new(w, H).bits(&black_white(op, &img)).build();
        assert_picture(label, &file, &img);
    }
    // 宽度不是 8 的倍数：行尾的空位不算
    let img = checker(21, H, BLACK_PX);
    let file = Pict::new(21, H).bits(&black_white(0x98, &img)).build();
    assert_picture("宽 21", &file, &img);
}

#[test]
fn indexed_pixmaps_in_every_depth() {
    for bits in [1usize, 2, 4, 8] {
        for w in [W, 64] {
            for op in [0x90, 0x98] {
                // 1 位的调色板图只用得上两种颜色
                let img = if bits == 1 {
                    checker(w, H, RED_PX)
                } else {
                    quad(w, H, false)
                };
                let file = Pict::new(w, H)
                    .bits(&indexed(op, &img, bits, false))
                    .build();
                assert_picture(&format!("{bits} 位，宽 {w}，指令 {op:#04X}"), &file, &img);
            }
        }
    }
}

#[test]
fn colour_table_flag_decides_between_position_and_value() {
    let img = quad(W, H, false);
    let [white, red, green, blue] = PALETTE;
    let with_table = |table: Vec<u8>| {
        let bits = Bits {
            table,
            ..indexed(0x98, &img, 2, false)
        };
        Pict::new(W, H).bits(&bits).build()
    };
    // 标志位 0x8000：各项的“值”不算数，按先后顺序编号
    let sequential = with_table(table_values(
        &[(9, white), (9, red), (9, green), (9, blue)],
        0x8000,
    ));
    assert_picture("按顺序", &sequential, &img);
    // 没有标志位：每项自带编号，表里的顺序随便
    let by_value = with_table(table_values(
        &[(3, blue), (0, white), (2, green), (1, red)],
        0,
    ));
    assert_picture("按值", &by_value, &img);
    // 表里没给的编号是黑色
    let missing = with_table(table_values(&[(0, white), (1, red), (2, green)], 0));
    let mut want = img.clone();
    for row in &mut want {
        for p in row.iter_mut().filter(|p| **p == BLUE_PX) {
            *p = BLACK_PX;
        }
    }
    assert_picture("缺一项", &missing, &want);
}

#[test]
fn sixteen_bit_pixels_raw_and_packed() {
    for w in [W, 160] {
        let img = quad(w, H, false);
        for pack in [1, 3] {
            let file = Pict::new(w, H).bits(&direct16(&img, pack)).build();
            assert_picture(&format!("宽 {w}，打包方式 {pack}"), &file, &img);
        }
    }
}

#[test]
fn five_bit_channels_fill_the_whole_range() {
    // 1-5-5-5：最高位不用；5 位的分量 v 变成 v·8 + v/4，最大的 31 正好是 255
    let words: [u16; 5] = [0x0000, 0x7FFF, 0x0421, 0x3DEF, 0xFC00];
    let want: Image = vec![vec![
        BLACK_PX,
        WHITE_PX,
        [8, 8, 8, 255],
        [123, 123, 123, 255],
        RED_PX,
    ]];
    let bits = Bits {
        row_bytes: 10,
        pack_type: 1,
        pixel_size: 16,
        cmp_count: 3,
        data: words.iter().flat_map(|w| w.to_be_bytes()).collect(),
        ..Bits::new(0x9A, 5, 1)
    };
    assert_picture("5 位", &Pict::new(5, 1).bits(&bits).build(), &want);
}

#[test]
fn thirty_two_bit_pixels_in_every_packing() {
    // （打包方式，有没有 Alpha）：方式 2 去掉了空位，带不了 Alpha；方式 0 与 4 一样
    for (pack, alpha) in [
        (1, false),
        (1, true),
        (2, false),
        (4, false),
        (4, true),
        (0, false),
        (0, true),
    ] {
        // 宽 96 的 rowBytes 大于 250，每行前面的字节数是 2 个字节
        for w in [W, 96] {
            let img = quad(w, H, alpha);
            let file = Pict::new(w, H)
                .bits(&direct32(&img, pack, alpha, false))
                .build();
            assert_picture(&format!("方式 {pack}，Alpha {alpha}，宽 {w}"), &file, &img);
        }
    }
}

#[test]
fn row_counts_may_take_two_bytes_even_when_the_row_is_narrow() {
    // 有的软件在 rowBytes 不大于 250 时也用 2 个字节写每行的字节数；高字节是 0，一眼认得出来
    let img = quad(W, H, false);
    let with_alpha = quad(W, H, true);
    for (label, bits, want) in [
        ("8 位", indexed(0x98, &img, 8, true), &img),
        ("32 位", direct32(&img, 4, false, true), &img),
        (
            "32 位 Alpha",
            direct32(&with_alpha, 4, true, true),
            &with_alpha,
        ),
    ] {
        assert_picture(label, &Pict::new(W, H).bits(&bits).build(), want);
    }
}

#[test]
fn region_variants_skip_their_mask() {
    let img = quad(W, H, false);
    for extra in [0, 6, 40] {
        for bits in [
            Bits {
                mask: Some(extra),
                ..indexed(0x91, &img, 2, false)
            },
            Bits {
                mask: Some(extra),
                ..indexed(0x99, &img, 8, false)
            },
            Bits {
                op: 0x9B,
                mask: Some(extra),
                ..direct32(&img, 4, false, false)
            },
        ] {
            let label = format!("指令 {:#04X}，蒙版多 {extra} 字节", bits.op);
            assert_picture(&label, &Pict::new(W, H).bits(&bits).build(), &img);
        }
    }
}

#[test]
fn version_one_bitmaps() {
    let img = checker(96, H, BLACK_PX);
    for op in [0x90, 0x98] {
        let file = Pict::new(96, H).v1().bits(&black_white(op, &img)).build();
        assert_picture(&format!("第一版，指令 {op:#04X}"), &file, &img);
    }
}

// ───────────────────────────── 位置与大小 ─────────────────────────────

#[test]
fn source_rectangle_picks_a_part_of_the_bitmap() {
    // 32×16 的位图，源矩形取中间 16×8：四个象限各留一半，正好是 16×8 的四象限图
    let big = quad(32, 16, false);
    let bits = Bits {
        src: [4, 8, 12, 24],
        dst: [0, 0, H as i16, W as i16],
        ..direct32(&big, 4, false, false)
    };
    let file = Pict::new(W, H).bits(&bits).build();
    assert_picture("源矩形", &file, &quad(W, H, false));
}

#[test]
fn bitmaps_are_stretched_to_their_destination_without_smoothing() {
    // 8×4 的位图摆进 16×8 的地方：每个像素变成 2×2
    let small = quad(8, 4, false);
    let bits = Bits {
        dst: [0, 0, 8, 16],
        ..direct32(&small, 4, false, false)
    };
    let file = Pict::new(W, H).bits(&bits).build();
    assert_picture("放大", &file, &quad(W, H, false));
}

#[test]
fn the_canvas_grows_instead_of_shrinking_a_bitmap_with_more_pixels_than_its_place() {
    // 32×16 的位图只占 16×8 的地方（高分辨率的扫描件常这样）：画布放大到 32×16，一个像素也不丢
    let big = quad(32, 16, false);
    let bits = Bits {
        dst: [0, 0, 8, 16],
        ..direct32(&big, 4, false, false)
    };
    let file = Pict::new(16, 8).bits(&bits).build();
    assert_picture("高分辨率", &file, &big);
}

#[test]
fn bitmaps_far_from_the_origin_still_land_on_the_frame() {
    // 边框与位图都不从 (0, 0) 起
    let img = quad(W, H, false);
    let rect = [100, 200, 108, 216];
    let bits = Bits {
        bounds: rect,
        src: rect,
        dst: rect,
        ..direct32(&img, 4, false, false)
    };
    let file = Pict::new(W, H).frame(rect).bits(&bits).build();
    assert_picture("偏移", &file, &img);
}

#[test]
fn several_bitmaps_share_a_canvas_and_the_gaps_are_white() {
    // 边框是空的，画布就是各幅位图目的矩形的并集：两块 8×8 隔着 8 列的空隙
    let left = solid(8, 8, RED_PX);
    let right = solid(8, 8, BLUE_PX);
    let at = |dst: [i16; 4], img: &Image| Bits {
        dst,
        ..direct32(img, 4, false, false)
    };
    let file = Pict::new(0, 0)
        .bits(&at([0, 0, 8, 8], &left))
        .bits(&at([0, 16, 8, 24], &right))
        .build();
    let mut want = vec![vec![WHITE_PX; 24]; 8];
    for row in &mut want {
        row[..8].fill(RED_PX);
        row[16..].fill(BLUE_PX);
    }
    assert_picture("并集", &file, &want);
}

#[test]
fn a_frame_far_bigger_than_the_bitmap_is_ignored() {
    // 边框比位图占的地方大 64 倍以上多半是写错了
    let img = quad(W, H, false);
    let file = Pict::new(1000, 1000)
        .bits(&Bits {
            dst: [0, 0, H as i16, W as i16],
            ..direct32(&img, 4, false, false)
        })
        .build();
    assert_picture("巨大的边框", &file, &img);
}

#[test]
fn a_frame_bigger_than_the_bitmap_keeps_its_white_margin() {
    // 边框 24×12，位图 16×8 摆在左上：多出来的是白纸
    let img = quad(W, H, false);
    let file = Pict::new(24, 12)
        .bits(&direct32(&img, 4, false, false))
        .build();
    let mut want = vec![vec![WHITE_PX; 24]; 12];
    for (row, src) in want.iter_mut().zip(&img) {
        row[..W].copy_from_slice(src);
    }
    assert_picture("留白", &file, &want);
}

#[test]
fn bitmaps_are_painted_in_file_order() {
    let base = solid(W, H, RED_PX);
    let patch = Bits {
        dst: [2, 4, 6, 12],
        ..direct32(&solid(8, 4, BLUE_PX), 4, false, false)
    };
    let file = Pict::new(W, H)
        .bits(&direct32(&base, 4, false, false))
        .bits(&patch)
        .build();
    let mut want = base;
    for row in &mut want[2..6] {
        row[4..12].fill(BLUE_PX);
    }
    assert_picture("后画的盖在上面", &file, &want);
}

#[test]
fn pictures_with_alpha_keep_the_unpainted_part_transparent() {
    // 带 Alpha 的位图只占画布的左半：右半是透明的，不是白纸
    let img = quad(8, H, true);
    let file = Pict::new(W, H)
        .bits(&direct32(&img, 4, true, false))
        .build();
    let bmp = still(decoded(&file));
    assert!(!bmp.opaque);
    assert_eq!((bmp.w, bmp.h), (W, H));
    for (y, row) in bmp.px.chunks(W).enumerate() {
        for (x, &got) in row.iter().enumerate() {
            let want = if x < 8 {
                let [r, g, b, a] = img[y][x];
                premul(r, g, b, a)
            } else {
                0
            };
            assert_eq!(got, want, "({x}, {y})");
        }
    }
}

#[test]
fn translucent_pixels_blend_with_what_is_underneath() {
    // 不透明的红上面盖半透明的蓝（预乘后 alpha=128）
    let under = solid(W, H, RED_PX);
    let over = solid(W, H, [0, 0, 255, 128]);
    let file = Pict::new(W, H)
        .bits(&direct32(&under, 4, false, false))
        .bits(&direct32(&over, 4, true, false))
        .build();
    let bmp = still(decoded(&file));
    assert!(bmp.opaque);
    // 蓝色 0x80，红色 255·127/255 = 127
    assert!(
        bmp.px.iter().all(|&p| p == 0xFF7F_0080),
        "{:#010X}",
        bmp.px[0]
    );
}

// ───────────────────────────── QuickTime 压缩图 ─────────────────────────────

/// QuickTime 压缩图指令（0x8200）的数据：长度、版本、变换矩阵、蒙版的信息、ImageDescription 与压缩的数据。
fn quick_payload(codec: &[u8; 4], w: usize, h: usize, data: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.put16(0); // 版本
                   // 单位矩阵：a b u / c d v / tx ty w（前两列 16.16 的定点数，最后一列 2.30）
    for cell in [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000] {
        body.put32(cell);
    }
    body.put32(0); // 蒙版的大小
    body.put_rect([0; 4]); // 蒙版的矩形
    body.put16(0); // 传输模式
    body.put_rect([0, 0, h as i16, w as i16]); // 源矩形
    body.put32(0); // 精度
    body.put32(0); // 蒙版的大小
    let mut desc = vec![0u8; 86];
    desc[0..4].copy_from_slice(&86u32.to_be_bytes());
    desc[4..8].copy_from_slice(codec);
    desc[32..34].copy_from_slice(&(w as u16).to_be_bytes());
    desc[34..36].copy_from_slice(&(h as u16).to_be_bytes());
    desc[44..48].copy_from_slice(&(data.len() as u32).to_be_bytes());
    desc[82..84].copy_from_slice(&24u16.to_be_bytes());
    body.extend(desc);
    body.extend_from_slice(data);
    let mut payload = Vec::new();
    payload.put32(body.len() as u32);
    payload.extend(body);
    payload
}

/// 写 PICT 的软件补在压缩图后面的空白位图：像素全是 0。
fn placeholder(w: usize, h: usize) -> Bits {
    direct32(&solid(w, h, BLACK_PX), 4, false, false)
}

#[test]
fn quicktime_jpeg_is_drawn_and_the_blank_bitmap_after_it_is_not() {
    let want = still(codec::decode(JPEG).expect("JPEG 样本"));
    let (w, h) = (want.w, want.h);
    let file = Pict::new(w, h)
        .op(0x8200, &quick_payload(b"jpeg", w, h, JPEG))
        .bits(&placeholder(w, h))
        .build();
    let d = decoded(&file);
    assert_eq!(d.note, None);
    assert_eq!(still(d).px, want.px, "JPEG 的像素，不能被后面的空白盖掉");
    // 没有空白位图的也照样
    let file = Pict::new(w, h)
        .op(0x8200, &quick_payload(b"jpeg", w, h, JPEG))
        .build();
    assert_eq!(still(decoded(&file)).px, want.px);
}

#[test]
fn quicktime_png_is_drawn_too() {
    let want = still(codec::decode(PNG).expect("PNG 样本"));
    let file = Pict::new(want.w, want.h)
        .op(0x8200, &quick_payload(b"png ", want.w, want.h, PNG))
        .bits(&placeholder(want.w, want.h))
        .build();
    let got = still(decoded(&file));
    assert_eq!(got.px, want.px);
}

#[test]
fn only_the_bitmap_right_after_quicktime_is_a_placeholder() {
    // 中间隔了别的指令的位图是真的，要画：这里它盖住了 JPEG
    let want = still(codec::decode(JPEG).expect("JPEG 样本"));
    let (w, h) = (want.w, want.h);
    let file = Pict::new(w, h)
        .op(0x8200, &quick_payload(b"jpeg", w, h, JPEG))
        .op(0x0001, &[0, 10, 0, 0, 0, 0, 0, 1, 0, 1])
        .bits(&placeholder(w, h))
        .build();
    let got = still(decoded(&file));
    assert!(got.px.iter().all(|&p| p == 0xFF00_0000));
}

#[test]
fn quicktime_with_another_codec_names_it_instead_of_showing_black() {
    let file = Pict::new(W, H)
        .op(0x8200, &quick_payload(b"rpza", W, H, &[1, 2, 3, 4]))
        .bits(&placeholder(W, H))
        .build();
    let text = error_text(&file);
    assert!(text.contains("rpza"), "{text}");
    assert!(text.contains("JPEG"), "{text}");
}

#[test]
fn a_failed_quicktime_image_is_mentioned_when_other_bitmaps_still_show() {
    let img = quad(W, H, false);
    let file = Pict::new(W, H)
        .op(0x8200, &quick_payload(b"rpza", W, H, &[1, 2, 3, 4]))
        .op(0x0001, &[0, 10, 0, 0, 0, 0, 0, 8, 0, 16])
        .bits(&direct32(&img, 4, false, false))
        .build();
    let d = decoded(&file);
    let note = d.note.clone().expect("应当带说明");
    assert!(
        note.contains("有的位图没画出来") && note.contains("rpza"),
        "{note}"
    );
    assert_eq!(still(d).px, expected(&img));
}

#[test]
fn a_quicktime_image_with_broken_structure_is_skipped_quietly() {
    // 指令里头装不下 ImageDescription：当作没有这幅图，后面的空白位图也不画，剩下什么也没有
    let file = Pict::new(W, H)
        .op(0x8200, &[0, 0, 0, 6, 1, 2, 3, 4, 5, 6])
        .bits(&placeholder(W, H))
        .build();
    assert_eq!(error_text(&file), "PICT: 里面没有位图");
}

#[test]
fn a_corrupt_jpeg_inside_quicktime_is_an_error_not_a_panic() {
    // 截断的 JPEG：解码器宽容的话能解出一部分，不宽容的话报错，两种都行，只是不能崩
    let file = Pict::new(W, H)
        .op(0x8200, &quick_payload(b"jpeg", W, H, &JPEG[..200]))
        .bits(&placeholder(W, H))
        .build();
    let _ = decode(&file);
    // 连图像数据都没有的
    let file = Pict::new(W, H)
        .op(0x8200, &quick_payload(b"jpeg", W, H, &[0xFF, 0xD8, 0, 0]))
        .build();
    assert!(decode(&file).is_err());
}

// ───────────────────────────── 矢量指令 ─────────────────────────────

/// 各种线、形状、文字与说明类的指令，每条数据的长度都不一样；位图应该在它们之后照样找得到。
fn with_vector_ops(pict: Pict) -> Pict {
    let mut rect = Vec::new();
    rect.put_rect([1, 2, 6, 14]);
    let mut line = Vec::new();
    line.put_rect([0, 0, 5, 5]);
    // LongText：位置（纵、横各 2 个字节）、字数、文字
    let mut text = Vec::new();
    text.put16(4);
    text.put16(4);
    text.push(5);
    text.extend_from_slice(b"hello");
    let mut poly = Vec::new();
    poly.put16(18);
    poly.put_rect([0, 0, 4, 4]);
    poly.put_rect([0, 0, 4, 4]);
    let mut comment = Vec::new();
    comment.put16(100);
    comment.put16(3);
    comment.extend_from_slice(&[1, 2, 3]);
    pict.op(0x0003, &[0, 1]) // TxFont
        .op(0x0004, &[1]) // TxFace
        .op(0x0007, &[0, 2, 0, 2]) // PnSize
        .op(0x0030, &rect) // frameRect
        .op(0x0031, &rect) // paintRect
        .op(0x0020, &line) // Line
        .op(0x0028, &text) // LongText
        .op(0x0029, &[3, 2, b'h', b'i']) // DHText
        .op(0x002B, &[1, 1, 1, b'x']) // DHDVText
        .op(0x0070, &poly) // framePoly
        .op(0x00A1, &comment) // LongComment（数据长度是奇数，后面补一个空字节）
        .op(0x00A0, &[0, 7]) // ShortComment
        .op(0x0024, &[0, 3, 9, 9, 9]) // 保留的指令：2 个字节的长度
        .op(0x0200, &[1, 2, 3, 4]) // 保留的指令：长度是高字节的两倍
        .op(0x00D0, &[0, 0, 0, 3, 7, 7, 7]) // 保留的指令：4 个字节的长度
}

#[test]
fn vector_instructions_are_skipped_by_length_and_bitmaps_still_show() {
    let img = quad(W, H, false);
    let file = with_vector_ops(Pict::new(W, H))
        .bits(&direct32(&img, 4, false, false))
        .build();
    let d = decoded(&file);
    let note = d.note.clone().expect("应当带说明");
    assert!(note.contains("矢量绘图指令"), "{note}");
    assert_eq!(still(d).px, expected(&img));
}

#[test]
fn pictures_made_only_of_vector_instructions_say_so() {
    let file = with_vector_ops(Pict::new(W, H)).build();
    let text = error_text(&file);
    assert!(
        text.contains("矢量绘图指令") && text.contains("没有位图"),
        "{text}"
    );
}

#[test]
fn erasing_and_clipping_alone_do_not_count_as_drawing() {
    let mut clip = Vec::new();
    clip.put16(10);
    clip.put_rect([0, 0, 8, 16]);
    let file = Pict::new(W, H)
        .op(0x0001, &clip)
        .op(0x0032, &[0; 8]) // eraseRect
        .build();
    assert_eq!(error_text(&file), "PICT: 里面没有位图");
}

#[test]
fn pattern_instructions_are_walked_past() {
    let img = quad(W, H, false);
    let tile = quad(4, 4, false);
    // BkPixPat：类型 1，8 个字节黑白的图案，再是一块完整的 PixMap（带颜色表与像素）
    let pixmap = indexed(0x98, &tile, 2, false);
    let mut pattern = Vec::new();
    pattern.put16(1);
    pattern.extend_from_slice(&[0xAA; 8]);
    pattern.extend(pixmap.head());
    pattern.extend_from_slice(&pixmap.data);
    // PnPixPat：类型 2，抖动的图案，只有一个 RGB
    let mut dither = Vec::new();
    dither.put16(2);
    dither.extend_from_slice(&[0xAA; 8]);
    dither.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    let file = Pict::new(W, H)
        .op(0x0012, &pattern)
        .op(0x0013, &dither)
        .op(0x0014, &pattern)
        .bits(&direct32(&img, 4, false, false))
        .build();
    assert_picture("图案", &file, &img);
    // 不认得的图案类型：没法知道它有多长
    let mut odd = Vec::new();
    odd.put16(7);
    odd.extend_from_slice(&[0; 8]);
    let file = Pict::new(W, H)
        .op(0x0012, &odd)
        .bits(&direct32(&img, 4, false, false))
        .build();
    assert!(error_text(&file).contains("图案的类型"));
}

// ───────────────────────────── 坏文件 ─────────────────────────────

#[test]
fn a_file_cut_before_the_end_keeps_what_was_read() {
    let img = quad(W, H, false);
    let whole = simple(&img);
    // 只缺了结束指令
    let cut = &whole[..whole.len() - 2];
    let d = decoded(cut);
    let note = d.note.clone().expect("应当带说明");
    assert!(note.contains("读到一半"), "{note}");
    assert_eq!(still(d).px, expected(&img));
}

#[test]
fn a_file_cut_inside_the_pixels_is_an_error() {
    let whole = simple(&quad(W, H, false));
    for cut in [whole.len() - 20, whole.len() - 60, PREFACE + 60] {
        let text = error_text(&whole[..cut]);
        assert!(text.starts_with("PICT"), "{text}");
    }
}

#[test]
fn a_picture_without_bitmaps_is_an_error() {
    let file = Pict::new(W, H).build();
    assert_eq!(error_text(&file), "PICT: 里面没有位图");
}

#[test]
fn unsupported_pixel_layouts_are_refused_with_a_reason() {
    let img = quad(W, H, false);
    let odd_size = Bits {
        pixel_size: 24,
        ..direct32(&img, 4, false, false)
    };
    assert!(error_text(&Pict::new(W, H).bits(&odd_size).build()).contains("24 位"));
    let odd_pack_32 = Bits {
        pack_type: 3,
        ..direct32(&img, 4, false, false)
    };
    assert!(error_text(&Pict::new(W, H).bits(&odd_pack_32).build()).contains("打包方式 3"));
    let odd_pack_16 = Bits {
        pack_type: 5,
        ..direct16(&img, 3)
    };
    assert!(error_text(&Pict::new(W, H).bits(&odd_pack_16).build()).contains("打包方式 5"));
    // rowBytes 比一行像素还小
    let short = Bits {
        row_bytes: 4,
        ..indexed(0x90, &img, 8, false)
    };
    assert!(error_text(&Pict::new(W, H).bits(&short).build()).contains("rowBytes"));
    // 空的位图
    let empty = Bits {
        bounds: [3, 3, 3, 9],
        ..indexed(0x98, &img, 8, false)
    };
    assert!(error_text(&Pict::new(W, H).bits(&empty).build()).contains("空"));
}

#[test]
fn a_huge_bitmap_in_a_tiny_file_is_refused_before_it_is_painted() {
    // 1 位的位图，每行 2048 个字节全是 0，打包后只有 34 个字节：文件才 0.5 MB，画布要 2.7 亿个像素
    let (w, h) = (16384usize, 16385usize);
    let row = pack_bits(&vec![0; w / 8], 1);
    let mut data = Vec::new();
    for _ in 0..h {
        data.put16(row.len() as i32);
        data.extend_from_slice(&row);
    }
    // 边框的坐标是 16 位有符号数，高 16385 得跨过 0 才放得下
    let rect = [-8192, 0, 8193, w as i16];
    let bits = Bits {
        row_bytes: w / 8,
        plain: true,
        bounds: rect,
        src: rect,
        dst: rect,
        data,
        ..Bits::new(0x98, w, h)
    };
    let file = Pict::new(0, 0).bits(&bits).build();
    let text = error_text(&file);
    assert!(text.contains("过大"), "{text}");
}

#[test]
fn the_paint_budget_stops_painting_before_anything_is_drawn() {
    let frame = Rect {
        top: 0,
        left: 0,
        bottom: 4,
        right: 4,
    };
    let white = || BitmapRows(Bitmap::from_rgba8(4, 4, &[255; 4 * 4 * 4]));
    let mut canvas = Canvas::new(frame, 4, 4);
    // 16 个像素，预算只有 8：一个像素也不画
    canvas.budget = 8;
    let done = canvas.paint(frame, frame, &mut white()).expect("不该出错");
    assert!(!done);
    assert!(canvas.px.iter().all(|&p| p == 0));
    canvas.budget = 16;
    assert!(canvas.paint(frame, frame, &mut white()).expect("不该出错"));
    assert!(canvas.px.iter().all(|&p| p == 0xFFFF_FFFF));
    assert_eq!(canvas.budget, 0);
}

#[test]
fn too_many_bitmaps_are_refused() {
    // 2×1 的位图：一行 8 个字节，刚好够打包
    let tiny = direct32(&solid(2, 1, RED_PX), 4, false, false);
    let mut pict = Pict::new(2, 1);
    for _ in 0..=MAX_ITEMS {
        pict = pict.bits(&tiny);
    }
    // 超出个数的那条让读指令中途出错：前面读到的照样画，带一句说明
    let note = note_of(&pict.build());
    assert!(note.contains("位图指令太多"), "{note}");
}

// ───────────────────────────── 零件 ─────────────────────────────

fn unpacked(src: &[u8], unit: usize, need: usize) -> Vec<u8> {
    let mut out = Vec::new();
    unpack_bits(src, unit, need, &mut out);
    out
}

#[test]
fn packbits_runs_literals_and_the_no_op_byte() {
    // 控制字节 n ≥ 0：照抄 n+1 个；-127 到 -1：重复 1-n 次；-128 什么也不做
    assert_eq!(unpacked(&[2, 10, 11, 12], 1, 3), [10, 11, 12]);
    assert_eq!(unpacked(&[0xFE, 7], 1, 3), [7, 7, 7]);
    assert_eq!(unpacked(&[1, 1, 2, 0xFF, 9, 0, 5], 1, 5), [1, 2, 9, 9, 5]);
    assert_eq!(unpacked(&[0x80, 0, 4], 1, 1), [4]);
    assert_eq!(unpacked(&[0x81, 6], 1, 128), [6; 128]);
}

#[test]
fn packbits_in_sixteen_bit_units() {
    assert_eq!(
        unpacked(&[0xFF, 0x12, 0x34], 2, 4),
        [0x12, 0x34, 0x12, 0x34]
    );
    assert_eq!(unpacked(&[1, 1, 2, 3, 4], 2, 4), [1, 2, 3, 4]);
}

#[test]
fn packbits_pads_what_is_missing_and_drops_what_is_extra() {
    assert_eq!(unpacked(&[0, 5], 1, 4), [5, 0, 0, 0]);
    assert_eq!(unpacked(&[3, 1, 2, 3, 4], 1, 2), [1, 2]);
    // 重复的字节没给全、照抄的字节没给全、一个控制字节也没有
    assert_eq!(unpacked(&[0xFF], 1, 2), [0, 0]);
    assert_eq!(unpacked(&[3, 1, 2], 1, 4), [1, 2, 0, 0]);
    assert_eq!(unpacked(&[], 1, 3), [0, 0, 0]);
}

#[test]
fn the_test_encoder_agrees_with_the_decoder() {
    let rows: Vec<Vec<u8>> = vec![
        vec![],
        vec![5],
        vec![5, 5],
        vec![1, 2, 3, 4, 4, 4, 5, 6],
        (0..=255).collect(),
        vec![9; 300],
        (0..300).map(|i| (i / 3) as u8).collect(),
    ];
    for unit in [1, 2] {
        for row in &rows {
            let row: Vec<u8> = row.iter().copied().take(row.len() / unit * unit).collect();
            let back = unpacked(&pack_bits(&row, unit), unit, row.len());
            assert_eq!(back, row, "单位 {unit}");
        }
    }
}

#[test]
fn five_bit_expansion() {
    assert_eq!([0u16, 1, 15, 16, 31].map(expand5), [0, 8, 123, 132, 255]);
    // 只看低 5 位
    assert_eq!(expand5(0xFFE1), 8);
}

#[test]
fn premultiplied_rounding_matches_the_png_decoder() {
    assert_eq!(premul(10, 20, 30, 255), 0xFF0A_141E);
    assert_eq!(premul(255, 255, 255, 0), 0);
    assert_eq!(premul(0, 255, 0, 128), 0x8000_8000);
    assert_eq!(
        Bitmap::from_rgba8(1, 1, &[200, 100, 50, 77]).px[0],
        premul(200, 100, 50, 77)
    );
}

#[test]
fn compositing_over_what_is_underneath() {
    let mut dst = 0xFF11_2233;
    assert!(!over(&mut dst, 0xFFAA_BBCC), "不透明的盖上去，不算半透明");
    assert_eq!(dst, 0xFFAA_BBCC);
    let mut dst = 0xFF11_2233;
    assert!(over(&mut dst, 0), "全透明也算");
    assert_eq!(dst, 0xFF11_2233);
    let mut dst = 0xFFFF_FFFF;
    assert!(over(&mut dst, 0x8080_0000));
    assert_eq!(dst, 0xFFFF_7F7F);
}

#[test]
fn source_rectangles_are_cut_down_to_the_bitmap() {
    let bounds = Rect {
        top: 10,
        left: 20,
        bottom: 18,
        right: 36,
    };
    let rect = |top, left, bottom, right| Rect {
        top,
        left,
        bottom,
        right,
    };
    // 里面的：换成以位图左上角为原点的一块
    assert_eq!(crop_of(rect(12, 24, 16, 30), bounds), rect(2, 4, 6, 10));
    // 伸出去的：截到位图里
    assert_eq!(crop_of(rect(0, 0, 14, 28), bounds), rect(0, 0, 4, 8));
    // 在位图外面或是空的：取整张
    assert_eq!(crop_of(rect(100, 100, 120, 120), bounds), rect(0, 0, 8, 16));
    assert_eq!(crop_of(rect(12, 24, 12, 30), bounds), rect(0, 0, 8, 16));
}

#[test]
fn rectangles_measure_themselves() {
    let r = Rect {
        top: -4,
        left: -8,
        bottom: 4,
        right: 8,
    };
    assert_eq!((r.width(), r.height(), r.area()), (16, 8, 128));
    assert!(!r.is_empty());
    let flipped = Rect {
        top: 4,
        left: 8,
        bottom: -4,
        right: -8,
    };
    assert!(flipped.is_empty());
    assert_eq!(r.union(flipped).width(), 16);
}
