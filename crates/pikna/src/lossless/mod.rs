//! 无损 JPEG：旋转、翻转直接在量化之后的 DCT 系数上做，不经过像素，不再压缩一遍，
//! 所以不会再损失画质，文件里的 EXIF、ICC、XMP 等也一并带走。
//!
//! 流程：[`parse`] 读出每个分量的系数（基线与渐进式都认）→ [`xform`] 在系数上做变换 →
//! [`write`] 重新做霍夫曼编码（逐文件生成最短码表，单个交错扫描，各种解码器都认）。
//!
//! 做不了的（算术编码、12 位、无损/分层 JPEG 等）报 [`Error::Unsupported`]，
//! 由调用方改走“解码再重新压缩”的老路。
//!
//! 变换要“完美无损”，被镜像的那一边得是整块（MCU，最大 16×16 像素）的倍数；
//! 不是的话，那一边不满一块的边缘会翻到对面，所以要先切掉（`jpegtran -trim` 的做法），
//! 最多损失 15 个像素宽的一条边。切了多少，调用方从 [`Output`] 里的两组尺寸看得出。

mod bits;
mod dihedral;
mod huff;
mod meta;
mod parse;
mod scan;
mod write;
mod xform;

#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod tests;

pub use dihedral::Orient;
pub use meta::strip_location;
pub use parse::MAX_COMMENT_BYTES;

use std::fmt;

/// 系数级处理最多容纳多少像素（系数占的内存约为像素数的 3～6 倍字节）。
pub const MAX_PIXELS: usize = 80_000_000;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// 文件本身有问题（截断、损坏）。
    Corrupt(String),
    /// 文件没问题，但这种 JPEG 不支持无损处理。
    Unsupported(String),
}

impl Error {
    pub(crate) fn corrupt(message: impl Into<String>) -> Error {
        Error::Corrupt(message.into())
    }

    pub(crate) fn unsupported(message: impl Into<String>) -> Error {
        Error::Unsupported(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Corrupt(m) | Error::Unsupported(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// 一个颜色分量。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    pub id: u8,
    /// 横向、纵向的采样因子（1..=4）。
    pub h: usize,
    pub v: usize,
    /// 用哪张量化表（0..=3）。
    pub quant: usize,
}

/// 一个分量的全部系数：8×8 块排成 `cols × rows` 的格子（含凑满 MCU 多出来的块），
/// 每块 64 个系数，自然顺序（行优先，不是锯齿序）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    pub cols: usize,
    pub rows: usize,
    pub coefs: Vec<i16>,
}

impl Plane {
    pub fn new(cols: usize, rows: usize) -> Plane {
        Plane {
            cols,
            rows,
            coefs: vec![0; cols * rows * 64],
        }
    }

    pub fn block(&self, col: usize, row: usize) -> &[i16] {
        let at = (row * self.cols + col) * 64;
        &self.coefs[at..at + 64]
    }
}

/// 原样带走的段（APPn、COM），不含标记与长度。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub marker: u8,
    pub data: Vec<u8>,
}

/// 一张 JPEG 的系数级内容。
#[derive(Clone, Debug)]
pub struct Jpeg {
    pub width: usize,
    pub height: usize,
    pub components: Vec<Component>,
    /// 与 `components` 一一对应。
    pub planes: Vec<Plane>,
    /// 量化表，自然顺序。
    pub quant: [Option<[u16; 64]>; 4],
    pub segments: Vec<Segment>,
}

fn div_ceil(a: usize, b: usize) -> usize {
    a.div_ceil(b)
}

/// 帧里的最大采样因子。
pub(crate) fn max_sampling(components: &[Component]) -> (usize, usize) {
    let h = components.iter().map(|c| c.h).max().unwrap_or(1);
    let v = components.iter().map(|c| c.v).max().unwrap_or(1);
    (h, v)
}

/// 一个 MCU 覆盖多少像素（宽、高）。
pub(crate) fn mcu_size(components: &[Component]) -> (usize, usize) {
    let (h, v) = max_sampling(components);
    (8 * h, 8 * v)
}

/// 横竖各有几个 MCU。
pub(crate) fn mcu_grid(width: usize, height: usize, components: &[Component]) -> (usize, usize) {
    let (w, h) = mcu_size(components);
    (div_ceil(width, w), div_ceil(height, h))
}

impl Jpeg {
    pub fn mcu_grid(&self) -> (usize, usize) {
        mcu_grid(self.width, self.height, &self.components)
    }

    /// 分量里真有图像内容的块数（不含凑满 MCU 多出来的）：单分量扫描就只走这些。
    pub fn real_blocks(&self, index: usize) -> (usize, usize) {
        let c = &self.components[index];
        let (hmax, vmax) = max_sampling(&self.components);
        (
            div_ceil(div_ceil(self.width * c.h, hmax), 8),
            div_ceil(div_ceil(self.height * c.v, vmax), 8),
        )
    }
}

/// 变换之后的结果。
#[derive(Debug)]
pub struct Output {
    pub data: Vec<u8>,
    /// 写出的文件的尺寸（已切掉边缘）。
    pub width: usize,
    pub height: usize,
    /// 变换之后、切边之前的尺寸，也就是画面上本该看到的尺寸。
    pub full_width: usize,
    pub full_height: usize,
}

impl Output {
    /// 为了让变换不留破绽而切掉的宽、高（像素，按变换之后画面上的方向）；一点没切就是 `None`。
    pub fn cut(&self) -> Option<(usize, usize)> {
        let cut = (self.full_width - self.width, self.full_height - self.height);
        (cut != (0, 0)).then_some(cut)
    }
}

/// 为了让变换无损而切掉的边缘（按变换之前的方向：右边多少列、下边多少行）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trim {
    pub right: usize,
    pub bottom: usize,
}

impl Trim {
    pub fn is_none(self) -> bool {
        self.right == 0 && self.bottom == 0
    }
}

/// 对 JPEG 文件做一次无损变换，得到新的 JPEG 文件。边缘不满一个 MCU 的会被切掉，
/// 切了多少看 `width`、`height` 与 `full_width`、`full_height` 的差。
pub fn transform(data: &[u8], orient: Orient) -> Result<Output> {
    let mut jpeg = parse::read(data)?;
    let (full_width, full_height) = if orient.swaps_axes() {
        (jpeg.height, jpeg.width)
    } else {
        (jpeg.width, jpeg.height)
    };
    xform::apply(&mut jpeg, orient)?;
    meta::adjust(&mut jpeg, orient);
    let data = write::write(&jpeg, write::Layout::Interleaved)?;
    Ok(Output {
        data,
        width: jpeg.width,
        height: jpeg.height,
        full_width,
        full_height,
    })
}

/// 读出系数。别的模块的测试要比两个文件的画面是不是一样时用：比系数，不比字节（表头可能不同）。
#[cfg(test)]
pub fn read_coefficients(data: &[u8]) -> Result<Jpeg> {
    parse::read(data)
}

/// 不改变图像，只把文件整理成各种解码器都认的形式（基线、单个交错扫描、最短码表）。
/// 元数据段原样保留（包括方向），整理出来的文件是给解码用的，不是拿去存盘的。
pub fn normalize(data: &[u8]) -> Result<Vec<u8>> {
    let jpeg = parse::read(data)?;
    write::write(&jpeg, write::Layout::Interleaved)
}

/// 图像数据之前的注释（COM）段的内容，按出现的顺序。
pub fn comments(data: &[u8]) -> Vec<&[u8]> {
    parse::comments(data)
}

/// 图像数据之前、标记为 `marker`（例如 APP1 是 `0xE1`）的段的内容，按出现的顺序；
/// 不含标记与长度。文件有毛病就读到哪算哪。
pub fn segments(data: &[u8], marker: u8) -> Vec<&[u8]> {
    parse::segments(data, marker)
}

/// 把文件里的注释换成 `text`（空串就是不要注释），别的原样不动；不用重新压缩。
/// 见 [`parse::with_comment`]。
pub fn with_comment(data: &[u8], text: &str) -> Result<Vec<u8>> {
    parse::with_comment(data, text)
}

/// 这个文件是不是“非交错的子采样基线 JPEG”（有的编码器会这样写，zune-jpeg 解出来颜色错位）。
pub fn needs_normalizing(data: &[u8]) -> bool {
    parse::header(data).is_ok_and(|h| {
        let (hmax, vmax) = max_sampling(&h.components);
        !h.progressive
            && h.components.len() > 1
            && (hmax > 1 || vmax > 1)
            && h.first_scan.is_some_and(|n| n < h.components.len())
    })
}
