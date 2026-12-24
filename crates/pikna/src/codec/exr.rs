//! OpenEXR（`.exr`）：电影特效与三维渲染常用的浮点图像。像素是半精度或单精度的线性光，亮度可以远远超过 1，
//! 所以和 Radiance HDR 一样：先读成浮点，扫一遍亮度分布，交给 [`tonemap`](super::tonemap) 压进屏幕能显示的范围。
//!
//! 一个 EXR 里可以有很多层与通道（渲染软件把漫反射、深度、法线……各存一份），这里只显示“看起来是图”的那一组：
//! 先找 `R`、`G`、`B`（有 `A` 就带上透明度）；没有，就找带前缀的 `xxx.R`、`xxx.red`……（多通道渲染图里的
//! `Combined`、`beauty` 优先）；再没有，用亮度 `Y`；最后拿第一个通道当灰度图。多分辨率（mipmap）的取最大的一级。
//! 深度（deep）图像不支持。
//!
//! 透明度按 EXR 的惯例当作已经乘进颜色里的（预乘）。颜色按文件里写的色度坐标换算到 sRGB 的原色
//! （ACEScg、Rec.2020 之类的特效流程文件才有这一步；没写，或者写的就是 Rec.709，原样用）。
//!
//! 内存：整幅图先以 f32 的 RGBA 放在内存里（每像素 16 字节），再压成 ARGB（4 字节），
//! 比 [`check_size`] 默认假定的每像素 8 字节多，所以另外量一遍。浮点像素分条带、读到时才分配（见 [`Pixels`]），
//! 文件头把画布声称得再大，没有数据撑着的部分也不占内存；解压时一块的大小同样由文件头说了算，所以设了上限
//! （[`MAX_BLOCK_BYTES`]）。读取库自己对付损坏文件的短板，由 `vendor/exr` 里的修补补上。

use std::io::Cursor;

use exr::meta::header::Header;
use exr::prelude::attribute::Chromaticities;
use exr::prelude::traits::{read, ReadChannels, ReadLayers, ReadSpecificChannel};
use exr::prelude::{Error as ExrError, MetaData, Text, Vec2};
use pikna_raster::Bitmap;

use super::tonemap;
use super::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, reason, tr, tr_fmt};
use crate::memory;

const FORMAT: &str = "EXR";

/// 魔数：`76 2F 31 01`。
const MAGIC: [u8; 4] = [0x76, 0x2F, 0x31, 0x01];

/// 内存里每像素要多少字节：f32 的 RGBA 16 字节，加压出来的 ARGB 4 字节。
const BYTES_PER_PIXEL: u64 = 20;

/// 一个压缩块解压后的大小上限。正常的文件里一块是 16 到 256 行，或一个 64～256 见方的图块，
/// 至多几十 MiB（几百个通道的渲染图另当别论，也到不了这个数）；文件头声称得比这还大，是坏了。
const MAX_BLOCK_BYTES: usize = 256 << 20;

/// 解压一块要同时占着的份数：压缩的、解压的，加上各种压缩方式（PIZ、B44、DWA）的中间缓冲。
const BLOCK_COPIES: u64 = 4;

/// 文件里找不到透明度通道时，读取器仍要一个名字：用一个不会真有的。
const NO_ALPHA: &str = "no-alpha-channel";

/// 通道名的前缀里带这些词的，是多通道渲染图里“最终合成”的那一组：几组彩色通道里先显示它。
const MAIN_WORDS: [&str; 6] = ["combined", "beauty", "rgba", "color", "image", "composite"];

pub fn is_exr(data: &[u8]) -> bool {
    data.starts_with(&MAGIC)
}

// ───────────────────────────── 挑通道 ─────────────────────────────

/// 要显示哪几个通道（名字与文件里的一模一样，大小写也是）。
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    /// 红、绿、蓝，可能还有透明度。
    Color { rgb: [Text; 3], alpha: Option<Text> },
    /// 亮度，可能还有透明度。
    Luma { y: Text, alpha: Option<Text> },
    /// 什么都不像，只能拿一个通道当灰度图看。
    Single(Text),
}

/// 一个前缀（`ViewLayer.Combined`，不带前缀的是空串）下认得的通道。
#[derive(Default)]
struct Group {
    prefix: String,
    r: Option<Text>,
    g: Option<Text>,
    b: Option<Text>,
    a: Option<Text>,
    y: Option<Text>,
}

impl Group {
    fn color(&self) -> Option<Shown> {
        Some(Shown::Color {
            rgb: [self.r.clone()?, self.g.clone()?, self.b.clone()?],
            alpha: self.a.clone(),
        })
    }

    fn luma(&self) -> Option<Shown> {
        Some(Shown::Luma {
            y: self.y.clone()?,
            alpha: self.a.clone(),
        })
    }

    /// 带 [`MAIN_WORDS`] 里的词的前缀先显示；不带前缀的（普通的 EXR）更先。
    fn priority(&self) -> u8 {
        let lower = self.prefix.to_ascii_lowercase();
        if self.prefix.is_empty() {
            0
        } else if MAIN_WORDS.iter().any(|word| lower.contains(word)) {
            1
        } else {
            2
        }
    }
}

/// 一层里的通道按前缀分组。只认没有色度子采样的通道（子采样的 `RY`、`BY` 这类，读取库也还没有做）。
fn groups_of(header: &Header) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for channel in &header.channels.list {
        if channel.sampling != Vec2(1, 1) {
            continue;
        }
        let name = channel.name.to_string();
        let (prefix, base) = match name.rfind('.') {
            Some(dot) => (&name[..dot], &name[dot + 1..]),
            None => ("", name.as_str()),
        };
        let at = match groups.iter().position(|g| g.prefix == prefix) {
            Some(at) => at,
            None => {
                groups.push(Group {
                    prefix: prefix.to_owned(),
                    ..Group::default()
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[at];
        let slot = match base.to_ascii_lowercase().as_str() {
            "r" | "red" => &mut group.r,
            "g" | "green" => &mut group.g,
            "b" | "blue" => &mut group.b,
            "a" | "alpha" => &mut group.a,
            "y" => &mut group.y,
            _ => continue,
        };
        // 同一个前缀下重名（只差大小写）的，用先出现的
        slot.get_or_insert_with(|| channel.name.clone());
    }
    groups
}

/// 一层里最该显示的彩色（或亮度）通道组合与它的名字；没有就是 `None`。
fn best_in(header: &Header, want_color: bool) -> Option<(Shown, String)> {
    let mut groups = groups_of(header);
    // `min_by_key` 在并列时取先出现的
    let at = (0..groups.len())
        .filter(|&i| {
            let g = &groups[i];
            if want_color {
                g.color().is_some()
            } else {
                g.color().is_none() && g.luma().is_some()
            }
        })
        .min_by_key(|&i| groups[i].priority())?;
    let group = groups.swap_remove(at);
    let shown = if want_color {
        group.color()
    } else {
        group.luma()
    }?;
    Some((shown, group.prefix))
}

/// 选中的那一层与要读的通道。
struct Pick {
    shown: Shown,
    /// 通道所在的前缀或层名（可能为空）。
    label: String,
    /// 一共有几组彩色通道（多于一组时要说明显示的是哪一组）。
    groups: usize,
    width: usize,
    height: usize,
    /// 这一层的压缩块（若干行，或一个图块）解压后最大有多少字节，文件头说的。
    block_bytes: usize,
    chromaticities: Option<Chromaticities>,
}

/// 从头部挑出要显示的内容：第一个有彩色通道的层，没有就第一个有亮度通道的层，再没有就第一个有通道的层。
/// （读取库按“第一个包含这些通道的层”去读，所以这里也按这个顺序挑，两边挑中的才是同一层。）
fn pick(meta: &MetaData) -> Result<Pick, Error> {
    let flat: Vec<&Header> = meta.headers.iter().filter(|h| !h.deep).collect();
    if flat.is_empty() {
        return Err(failed(tr("只有深度（deep）数据，不支持")));
    }
    let groups: usize = flat
        .iter()
        .map(|h| groups_of(h).iter().filter(|g| g.color().is_some()).count())
        .sum();
    let by_rank = flat
        .iter()
        .find_map(|h| best_in(h, true).map(|found| (*h, found)))
        .or_else(|| {
            flat.iter()
                .find_map(|h| best_in(h, false).map(|found| (*h, found)))
        });
    let (header, shown, label) = match by_rank {
        Some((header, (shown, prefix))) => (header, shown, prefix),
        None => {
            let (header, channel) = flat
                .iter()
                .find_map(|h| h.channels.list.first().map(|c| (*h, c)))
                .ok_or_else(|| failed(tr("文件里没有通道")))?;
            (
                header,
                Shown::Single(channel.name.clone()),
                channel.name.to_string(),
            )
        }
    };
    // 不带前缀的一组，用层名当名字（多部分的文件里，每一部分是一层）
    let label = if label.is_empty() {
        header
            .own_attributes
            .layer_name
            .as_ref()
            .map(Text::to_string)
            .unwrap_or_default()
    } else {
        label
    };
    Ok(Pick {
        shown,
        label,
        groups,
        width: header.layer_size.width(),
        height: header.layer_size.height(),
        block_bytes: header.max_block_byte_size(),
        chromaticities: header.shared_attributes.chromaticities,
    })
}

// ───────────────────────────── 读像素 ─────────────────────────────

/// 一个条带大约装这么多像素（浮点的 `[r, g, b, a]`，约 1 MiB）。
const STRIP_PIXELS: usize = 1 << 16;

/// 整幅图的像素：行优先，每个是 `[r, g, b, a]`，颜色已乘上透明度（EXR 的惯例）。
///
/// 分成若干条带，每个条带在读到它的第一个像素时才分配：文件头可以声称任意大的画布，
/// 可是损坏的文件（头里的尺寸被改坏，或者被截断）后面没有数据撑得起来，一次分配整幅图
/// 就白白占去几个 GiB；按条带分配，内存跟着真正解出来的数据走。
struct Pixels {
    width: usize,
    height: usize,
    /// 每个条带有 `1 << strip_shift` 行（取 2 的幂，定位只要移位与掩码）。
    strip_shift: u32,
    /// 还没写过的条带是空的。
    strips: Vec<Vec<[f32; 4]>>,
}

/// 没写过的像素：黑色，不透明。
const BLANK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

impl Pixels {
    fn new(width: usize, height: usize) -> Self {
        // 不超过 STRIP_PIXELS 的最大 2 的幂行数，至少一行
        let rows = (STRIP_PIXELS / width.max(1)).max(1);
        let strip_shift = rows.ilog2();
        Self {
            width,
            height,
            strip_shift,
            strips: vec![Vec::new(); height.div_ceil(1 << strip_shift)],
        }
    }

    fn set(&mut self, x: usize, y: usize, pixel: [f32; 4]) {
        let (strip, row) = (y >> self.strip_shift, y & ((1 << self.strip_shift) - 1));
        let cells = &mut self.strips[strip];
        if cells.is_empty() {
            // 最后一个条带可能不满
            let rows = (1 << self.strip_shift).min(self.height - (strip << self.strip_shift));
            *cells = vec![BLANK; rows * self.width];
        }
        cells[row * self.width + x] = pixel;
    }

    fn get(&self, x: usize, y: usize) -> [f32; 4] {
        let (strip, row) = (y >> self.strip_shift, y & ((1 << self.strip_shift) - 1));
        self.strips[strip]
            .get(row * self.width + x)
            .copied()
            .unwrap_or(BLANK)
    }
}

/// 读取库要的“造一幅空图”：尺寸取文件头里的（`pick` 里已经查过），通道描述用不着。
fn blank<Channels>(size: Vec2<usize>, _: &Channels) -> Pixels {
    Pixels::new(size.width(), size.height())
}

fn failed(why: impl std::fmt::Display) -> Error {
    Error::Failed(format!("{FORMAT}: {why}"))
}

/// 读取库的错误翻成人话。
fn explain(error: ExrError) -> Error {
    match error {
        ExrError::Aborted => failed(tr("已中止")),
        ExrError::NotSupported(what) => failed(tr_fmt!(
            "用了不支持的特性（{what}）",
            what = reason::library(&what)
        )),
        // 读取库把“文件在中途结束”也记成这一条
        ExrError::Invalid(what) if what.contains("missing bytes") => failed(tr("文件被截断")),
        ExrError::Invalid(what) => failed(tr_fmt!(
            "文件有问题（{what}）",
            what = reason::library(&what)
        )),
        ExrError::Io(why) if why.kind() == std::io::ErrorKind::UnexpectedEof => {
            failed(tr("文件被截断"))
        }
        ExrError::Io(why) => failed(reason::io_error(&why)),
    }
}

/// 读出选中的通道。`alpha` 缺席（文件里没有）就当不透明。
fn read_pixels(data: &[u8], pick: &Pick) -> Result<Pixels, Error> {
    let absent = || Text::from(NO_ALPHA);
    let source = Cursor::new(data);
    match &pick.shown {
        Shown::Color { rgb, alpha } => read()
            .no_deep_data()
            .largest_resolution_level()
            .specific_channels()
            .required(rgb[0].clone())
            .required(rgb[1].clone())
            .required(rgb[2].clone())
            .optional(alpha.clone().unwrap_or_else(absent), 1.0_f32)
            .collect_pixels(blank, |px, at, (r, g, b, a): (f32, f32, f32, f32)| {
                px.set(at.x(), at.y(), [r, g, b, a]);
            })
            .first_valid_layer()
            .all_attributes()
            .from_buffered(source)
            .map(|image| image.layer_data.channel_data.pixels),
        Shown::Luma { y, alpha } => read()
            .no_deep_data()
            .largest_resolution_level()
            .specific_channels()
            .required(y.clone())
            .optional(alpha.clone().unwrap_or_else(absent), 1.0_f32)
            .collect_pixels(blank, |px, at, (y, a): (f32, f32)| {
                px.set(at.x(), at.y(), [y, y, y, a]);
            })
            .first_valid_layer()
            .all_attributes()
            .from_buffered(source)
            .map(|image| image.layer_data.channel_data.pixels),
        Shown::Single(name) => read()
            .no_deep_data()
            .largest_resolution_level()
            .specific_channels()
            .required(name.clone())
            .collect_pixels(blank, |px, at, (v,): (f32,)| {
                px.set(at.x(), at.y(), [v, v, v, 1.0]);
            })
            .first_valid_layer()
            .all_attributes()
            .from_buffered(source)
            .map(|image| image.layer_data.channel_data.pixels),
    }
    .map_err(explain)
}

// ───────────────────────────── 色度坐标 ─────────────────────────────

type Matrix = [[f64; 3]; 3];

const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Rec.709（sRGB 的原色）与 D65 白点：EXR 没写色度坐标时的默认值。
const REC709: [(f64, f64); 4] = [(0.64, 0.33), (0.30, 0.60), (0.15, 0.06), (0.3127, 0.3290)];

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

/// 3×3 矩阵的逆；奇异（或几乎奇异）返回 `None`。
fn inverse(m: &Matrix) -> Option<Matrix> {
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det = m[0][0] * cofactor(0, 0) + m[0][1] * cofactor(0, 1) + m[0][2] * cofactor(0, 2);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            // 逆 = 余子式矩阵的转置 / 行列式
            *cell = cofactor(j, i) / det;
        }
    }
    Some(out)
}

/// 色度坐标 (x, y) → XYZ（亮度 Y 取 1）。y 不是正数的没有意义。
fn xyz(x: f64, y: f64) -> Option<[f64; 3]> {
    (y > 0.0 && x.is_finite() && y.is_finite()).then_some([x / y, 1.0, (1.0 - x - y) / y])
}

/// 一套原色与白点 → 线性 RGB 到 XYZ 的矩阵。
fn rgb_to_xyz(primaries: [(f64, f64); 4]) -> Option<(Matrix, [f64; 3])> {
    let [r, g, b, white] = primaries.map(|(x, y)| xyz(x, y));
    let (r, g, b, white) = (r?, g?, b?, white?);
    // 三个原色的亮度各占多少，才能合成白点
    let basis = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let scale = apply(&inverse(&basis)?, white);
    let m = basis.map(|row| [row[0] * scale[0], row[1] * scale[1], row[2] * scale[2]]);
    Some((m, white))
}

/// Bradford 色适应：把以 `from` 为白点的颜色换到以 `to` 为白点。
fn adaptation(from: [f64; 3], to: [f64; 3]) -> Option<Matrix> {
    const BRADFORD: Matrix = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let (source, target) = (apply(&BRADFORD, from), apply(&BRADFORD, to));
    if source.contains(&0.0) {
        return None;
    }
    let gains = [
        [target[0] / source[0], 0.0, 0.0],
        [0.0, target[1] / source[1], 0.0],
        [0.0, 0.0, target[2] / source[2]],
    ];
    Some(multiply(&inverse(&BRADFORD)?, &multiply(&gains, &BRADFORD)))
}

/// 文件里的色度坐标 → 线性 sRGB 的换算矩阵。写的就是 Rec.709（或者写得不成样子）就是 `None`，不用换。
fn to_srgb(chromaticities: &Chromaticities) -> Option<Matrix> {
    let point = |p: Vec2<f32>| (f64::from(p.x()), f64::from(p.y()));
    let source = rgb_to_xyz([
        point(chromaticities.red),
        point(chromaticities.green),
        point(chromaticities.blue),
        point(chromaticities.white),
    ])?;
    let (target, target_white) = rgb_to_xyz(REC709)?;
    let moved = multiply(&adaptation(source.1, target_white)?, &source.0);
    let m = multiply(&inverse(&target)?, &moved);
    let nearly_identity = (0..3).all(|i| (0..3).all(|j| (m[i][j] - IDENTITY[i][j]).abs() < 5e-3));
    (!nearly_identity).then_some(m)
}

// ───────────────────────────── 显示 ─────────────────────────────

/// 浮点像素 → 预乘的 ARGB。第二个返回值：是不是整幅都不透明；第三个：亮度范围是否被压缩过。
fn display(pixels: &Pixels, w: usize, h: usize, matrix: Option<&Matrix>) -> (Vec<u32>, bool, bool) {
    // 预乘的颜色还原成直通的，再换色域、压亮度：编码 sRGB 要对真正的颜色做，不是乘过透明度的
    let straight = |x: usize, y: usize| -> [f32; 3] {
        let [r, g, b, a] = pixels.get(x, y);
        let k = if a > 0.0 { 1.0 / a.min(1.0) } else { 0.0 };
        let c = [r * k, g * k, b * k];
        match matrix {
            None => c,
            Some(m) => {
                let v = apply(m, c.map(f64::from));
                [v[0] as f32, v[1] as f32, v[2] as f32]
            }
        }
    };
    let (mut argb, compressed) = tonemap::render(w, h, straight);
    let mut opaque = true;
    for (y, row) in argb.chunks_exact_mut(w).enumerate() {
        for (x, px) in row.iter_mut().enumerate() {
            let a = tonemap::unit8(pixels.get(x, y)[3]);
            if a == 255 {
                continue;
            }
            opaque = false;
            let premultiplied = |shift: u32| ((*px >> shift & 0xFF) * u32::from(a) + 127) / 255;
            *px = u32::from(a) << 24
                | premultiplied(16) << 16
                | premultiplied(8) << 8
                | premultiplied(0);
        }
    }
    (argb, opaque, compressed)
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if !is_exr(data) {
        return Err(Error::Unrecognized);
    }
    let meta = MetaData::read_from_buffered(Cursor::new(data), false).map_err(explain)?;
    let pick = pick(&meta)?;
    let (w, h) = (pick.width, pick.height);
    check_size(w, h)?;
    memory::ensure(
        (w * h) as u64 * BYTES_PER_PIXEL,
        &tr_fmt!("打开这张 {w}×{h} 的 EXR", w = w, h = h),
    )
    .map_err(Error::Failed)?;
    // 读取库一次解压一整块（若干行，或一个图块），块的大小由文件头说了算，不能照单全收
    if pick.block_bytes > MAX_BLOCK_BYTES {
        return Err(failed(tr_fmt!(
            "文件头声称一块数据有 {} MiB，不合常理，文件应该是坏了",
            pick.block_bytes.div_ceil(1 << 20)
        )));
    }
    memory::ensure(
        pick.block_bytes as u64 * BLOCK_COPIES,
        &tr_fmt!("解压这张 {w}×{h} 的 EXR 的一块数据", w = w, h = h),
    )
    .map_err(Error::Failed)?;

    let pixels = read_pixels(data, &pick)?;
    let matrix = pick.chromaticities.as_ref().and_then(to_srgb);
    let (argb, opaque, compressed) = display(&pixels, w, h, matrix.as_ref());

    let mut notes = Vec::new();
    if pick.groups > 1 {
        let which = if pick.label.is_empty() {
            tr("不带名字的那一组").to_owned()
        } else {
            format!("“{}”", pick.label)
        };
        notes.push(tr_fmt!(
            "共 {pick} 组彩色通道，显示的是{which}",
            pick = pick.groups,
            which = which
        ));
    }
    if let Shown::Single(name) = &pick.shown {
        notes.push(tr_fmt!("没有彩色通道，把“{name}”当灰度图显示", name = name));
    }
    if matrix.is_some() {
        notes.push(tr("颜色已按文件里的色度坐标换算到 sRGB").to_owned());
    }
    if compressed {
        notes.push(tonemap::COMPRESSED_NOTE.tr().to_owned());
    }
    let mut decoded = Decoded::still(FORMAT, Bitmap::from_argb(w, h, argb, opaque));
    decoded.note = (!notes.is_empty()).then(|| notes.join(clause_sep()));
    Ok(decoded)
}

#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;
