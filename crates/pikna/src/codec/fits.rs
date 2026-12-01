//! FITS（Flexible Image Transport System）：天文学通用的图像格式，望远镜、天文相机、各大天文台与空间望远镜的数据都用它。
//!
//! 自写的解码，没有额外依赖。文件是一串 HDU（头加数据）：头由 80 字节的“卡片”组成，头与数据都补齐到 2880 字节的整块。
//! 取第一个有图像（两维以上）的 HDU，主 HDU 或 IMAGE 扩展都行，表格（TABLE、BINTABLE）不看；
//! 还有别的图像的话，信息条会说明。
//!
//! 样本是 8、16、32、64 位整数或 32、64 位浮点（大端），按 BZERO 与 BSCALE 换算成物理值，BLANK 与 NaN 当作“没有值”，画成黑色。
//! 三个维度、第三维是 3 的，当作红、绿、蓝三个通道；别的多维数据只取第一层。FITS 的第一行在图的下边，显示时翻过来。
//!
//! 怎么显示：8 位整数（没有缩放）当作已经是屏幕上的值，原样显示。其余的数值范围可以很宽（天文图像里背景与星点常差几个数量级），
//! 套用 PixInsight 与 Siril 里“自动拉伸”的做法：先按数据的最小、最大值归一，黑点取中位数减去 2.8 倍的 MAD
//! （绝对中位差，乘 1.4826 约等于标准差），再用中间调传递函数把中位数提到 25% 的亮度；彩色的三个通道共用同一组参数，不动色彩平衡。
//! 看到的不是原始数值，信息条会说明。统计中位数只取均匀抽出的至多 100 万个样本。
//!
//! 不支持：分块压缩的图像（BINTABLE 里存的 Rice、GZIP 等，`.fz`）、随机组，以及外面再套一层 gzip 的 `.fits.gz`。

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, n_, tr, tr_fmt, trn, Msg};

const NAME: &str = "FITS";

/// 头与数据都补齐到这么多字节。
const BLOCK: usize = 2880;
/// 一张卡片的长度。
const CARD: usize = 80;
/// 一个头最长多少字节：真实的头至多几百 KB，历史记录很长的也不过几 MB。
const MAX_HEADER: usize = 16 << 20;
/// 最多看多少个 HDU。
const MAX_HDUS: usize = 4096;
/// 维数最多 999（标准的规定）。
const MAX_AXES: usize = 999;
/// 统计中位数时最多抽多少个样本。
const SAMPLE_MAX: usize = 1 << 20;

/// 黑点比中位数低几个 MAD 的标准差（PixInsight 的默认值）。
const SHADOWS_CLIP: f64 = 2.8;
/// MAD 乘上它约等于正态分布的标准差。
const MAD_TO_SIGMA: f64 = 1.4826;
/// 拉伸后背景（中位数）的亮度。
const TARGET_BACKGROUND: f64 = 0.25;

const STRETCHED_NOTE: Msg = n_("数值范围很宽，已自动拉伸亮度后显示，看到的不是原始数值");

/// 头里值得给人看的卡片：显示在图像信息的“文字”一栏。
const NOTE_KEYS: [&str; 22] = [
    "OBJECT", "TELESCOP", "INSTRUME", "DETECTOR", "OBSERVER", "ORIGIN", "DATE-OBS", "EXPTIME",
    "EXPOSURE", "FILTER", "GAIN", "CCD-TEMP", "XBINNING", "YBINNING", "BAYERPAT", "RA", "DEC",
    "OBJCTRA", "OBJCTDEC", "SOFTWARE", "CREATOR", "BUNIT",
];
/// 一张卡片的值最多显示多少个字。
const MAX_NOTE_CHARS: usize = 120;

/// 是 FITS：第一张卡片是 `SIMPLE  =`。
pub fn is_fits(data: &[u8]) -> bool {
    data.starts_with(b"SIMPLE  =")
}

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("{NAME}: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

// ───────────────────────────── 头 ─────────────────────────────

/// 卡片里的值。
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Text(String),
    Logical(bool),
    Int(i64),
    Real(f64),
}

impl Value {
    fn int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            Value::Real(x) if x.fract() == 0.0 && x.abs() < 9.0e15 => Some(*x as i64),
            _ => None,
        }
    }

    fn real(&self) -> Option<f64> {
        match self {
            Value::Int(n) => Some(*n as f64),
            Value::Real(x) => Some(*x),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    fn logical(&self) -> Option<bool> {
        match self {
            Value::Logical(on) => Some(*on),
            _ => None,
        }
    }

    /// 给人看的样子。
    fn show(&self) -> String {
        match self {
            Value::Text(text) => text.clone(),
            Value::Logical(true) => "T".into(),
            Value::Logical(false) => "F".into(),
            Value::Int(n) => n.to_string(),
            Value::Real(x) => x.to_string(),
        }
    }
}

/// 卡片里的值（80 字节，第 9 个字节是 `=`，值从后面起，斜杠起头的是注释）。没有值的卡片（COMMENT、HISTORY、END）返回 `None`。
fn parse_value(card: &[u8]) -> Option<Value> {
    if card.get(8) != Some(&b'=') {
        return None;
    }
    let rest = card.get(9..)?;
    let start = rest.iter().position(|&b| b != b' ')?;
    let rest = &rest[start..];
    if rest[0] == b'\'' {
        return Some(Value::Text(quoted(&rest[1..])));
    }
    let end = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
    let token = std::str::from_utf8(&rest[..end]).ok()?.trim();
    match token {
        "T" => Some(Value::Logical(true)),
        "F" => Some(Value::Logical(false)),
        _ => number(token),
    }
}

/// 单引号里的字符串（两个引号算一个引号），去掉行尾的空格。
fn quoted(rest: &[u8]) -> String {
    let mut text = Vec::new();
    let mut at = 0;
    while let Some(&byte) = rest.get(at) {
        if byte == b'\'' {
            if rest.get(at + 1) == Some(&b'\'') {
                text.push(b'\'');
                at += 2;
                continue;
            }
            break;
        }
        text.push(byte);
        at += 1;
    }
    String::from_utf8_lossy(&text).trim_end().to_owned()
}

/// 整数或实数；Fortran 风格的指数写成 `D`，也认。
fn number(token: &str) -> Option<Value> {
    if let Ok(n) = token.parse::<i64>() {
        return Some(Value::Int(n));
    }
    token
        .replace(['D', 'd'], "E")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .map(Value::Real)
}

/// 样本的类型，也就是 BITPIX。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sample {
    U8,
    I16,
    I32,
    I64,
    F32,
    F64,
}

impl Sample {
    fn from_bitpix(bitpix: i64) -> Option<Self> {
        Some(match bitpix {
            8 => Sample::U8,
            16 => Sample::I16,
            32 => Sample::I32,
            64 => Sample::I64,
            -32 => Sample::F32,
            -64 => Sample::F64,
            _ => return None,
        })
    }

    fn bytes(self) -> usize {
        match self {
            Sample::U8 => 1,
            Sample::I16 => 2,
            Sample::I32 | Sample::F32 => 4,
            Sample::I64 | Sample::F64 => 8,
        }
    }
}

/// 头里用得到的几项。
#[derive(Default)]
struct Header {
    /// XTENSION 的值；主头没有这一张卡片。
    extension: Option<String>,
    bitpix: Option<i64>,
    naxis: Option<i64>,
    /// NAXIS1、NAXIS2……
    axes: Vec<Option<i64>>,
    pcount: Option<i64>,
    gcount: Option<i64>,
    bzero: Option<f64>,
    bscale: Option<f64>,
    blank: Option<i64>,
    /// `ZIMAGE = T`：BINTABLE 里存的是分块压缩的图像。
    zimage: bool,
    bayer: Option<String>,
    notes: Vec<(String, String)>,
}

/// `NAXISn` 的 n。
fn axis_number(key: &str) -> Option<usize> {
    let n = key.strip_prefix("NAXIS")?.parse::<usize>().ok()?;
    (1..=MAX_AXES).contains(&n).then_some(n)
}

impl Header {
    /// 这个关键字用得上吗：用得上才去解析值，几万张卡片的头也不费事。
    fn wants(key: &str) -> bool {
        matches!(
            key,
            "XTENSION"
                | "BITPIX"
                | "NAXIS"
                | "PCOUNT"
                | "GCOUNT"
                | "BZERO"
                | "BSCALE"
                | "BLANK"
                | "ZIMAGE"
                | "BAYERPAT"
        ) || axis_number(key).is_some()
            || NOTE_KEYS.contains(&key)
    }

    fn record(&mut self, key: &str, value: &Value) {
        match key {
            "XTENSION" => self.extension = value.text().map(|t| t.trim().to_owned()),
            "BITPIX" => self.bitpix = value.int(),
            "NAXIS" => self.naxis = value.int(),
            "PCOUNT" => self.pcount = value.int(),
            "GCOUNT" => self.gcount = value.int(),
            "BZERO" => self.bzero = value.real(),
            "BSCALE" => self.bscale = value.real(),
            "BLANK" => self.blank = value.int(),
            "ZIMAGE" => self.zimage = value.logical() == Some(true),
            "BAYERPAT" => self.bayer = value.text().map(|t| t.trim().to_owned()),
            _ => {
                if let Some(n) = axis_number(key) {
                    if self.axes.len() < n {
                        self.axes.resize(n, None);
                    }
                    self.axes[n - 1] = value.int();
                }
            }
        }
        if NOTE_KEYS.contains(&key) && !self.notes.iter().any(|(k, _)| k == key) {
            self.notes.push((key.to_owned(), shorten(&value.show())));
        }
    }

    /// 各边的长度（NAXIS1……）。有一边没写或是负数，就不是合格的头。
    fn dims(&self) -> Option<Vec<usize>> {
        let count = usize::try_from(self.naxis?)
            .ok()
            .filter(|&n| n <= MAX_AXES)?;
        (0..count)
            .map(|i| {
                let size = self.axes.get(i).copied().flatten()?;
                usize::try_from(size).ok()
            })
            .collect()
    }

    /// 数据部分按头里的声明有多少字节（不含补齐）：|BITPIX|/8 × GCOUNT × (PCOUNT + 各边相乘)，没有维度就没有数据。
    fn data_len(&self, dims: &[usize]) -> Option<usize> {
        let bytes = Sample::from_bitpix(self.bitpix?)?.bytes();
        let cells = if dims.is_empty() {
            0
        } else {
            dims.iter().try_fold(1usize, |all, &d| all.checked_mul(d))?
        };
        let pcount = usize::try_from(self.pcount.unwrap_or(0)).ok()?;
        let gcount = usize::try_from(self.gcount.unwrap_or(1)).ok()?;
        bytes
            .checked_mul(gcount)?
            .checked_mul(pcount.checked_add(cells)?)
    }
}

/// 太长的值截短。
fn shorten(text: &str) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(MAX_NOTE_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// 读一个头，返回头与数据开始的位置。头在 `END` 之前就到了文件尽头（或长得离谱），返回 `None`。
fn read_header(data: &[u8], start: usize) -> Option<(Header, usize)> {
    let mut header = Header::default();
    let mut at = start;
    loop {
        let block = data.get(at..at.checked_add(BLOCK)?)?;
        for card in block.chunks_exact(CARD) {
            let key = std::str::from_utf8(&card[..8]).unwrap_or("").trim_end();
            if key == "END" {
                return Some((header, at + BLOCK));
            }
            if Header::wants(key) {
                if let Some(value) = parse_value(card) {
                    header.record(key, &value);
                }
            }
        }
        at += BLOCK;
        if at - start > MAX_HEADER {
            return None;
        }
    }
}

// ───────────────────────────── HDU ─────────────────────────────

/// 一个有图像的 HDU。
struct Hdu<'a> {
    header: Header,
    /// 各边的长度（至少两维，每一维都大于零）。
    dims: Vec<usize>,
    /// 数据部分；文件被截断时只有文件里有的那一段。
    data: &'a [u8],
}

/// 文件里各个 HDU 的概况。
struct Survey<'a> {
    /// 第一个有图像的 HDU。
    image: Option<Hdu<'a>>,
    /// 一共有几个有图像的 HDU。
    images: usize,
    /// 主头里的卡片（图像所在的扩展头里没有的，拿它补）。
    primary_notes: Vec<(String, String)>,
    /// 有分块压缩的图像。
    compressed: bool,
    /// 有一维的“图像”（光谱之类）。
    one_dimensional: bool,
}

fn survey(data: &[u8]) -> Result<Survey<'_>, Error> {
    let mut found = Survey {
        image: None,
        images: 0,
        primary_notes: Vec::new(),
        compressed: false,
        one_dimensional: false,
    };
    let mut at = 0;
    for index in 0..MAX_HDUS {
        // 主头之后的每个扩展都以 XTENSION 起头；不是就是文件尾巴上的杂物
        if index > 0
            && !data
                .get(at..)
                .is_some_and(|rest| rest.starts_with(b"XTENSION"))
        {
            break;
        }
        let Some((header, start)) = read_header(data, at) else {
            if index == 0 {
                return Err(truncated());
            }
            break;
        };
        let dims = header.dims();
        let len = dims.as_deref().and_then(|d| header.data_len(d));
        let (Some(dims), Some(len)) = (dims, len) else {
            if index == 0 {
                return Err(bad(tr(
                    "头里的 BITPIX 或 NAXIS 不对（BITPIX 只认 8、16、32、64、-32、-64）",
                )));
            }
            break;
        };
        let body = &data[start..start.saturating_add(len).min(data.len())];

        if index == 0 {
            found.primary_notes = header.notes.clone();
        }
        let extension = header.extension.as_deref();
        if extension == Some("BINTABLE") && header.zimage {
            found.compressed = true;
        }
        let holds_image = match extension {
            None => index == 0,
            Some(kind) => kind == "IMAGE" || kind == "IUEIMAGE",
        };
        if holds_image {
            if dims.len() >= 2 && dims.iter().all(|&n| n > 0) {
                found.images += 1;
                if found.image.is_none() {
                    found.image = Some(Hdu {
                        header,
                        dims,
                        data: body,
                    });
                }
            } else if dims.len() == 1 && dims[0] > 0 {
                found.one_dimensional = true;
            }
        }

        // 下一个 HDU 在数据补齐到整块之后
        let Some(next) = start
            .checked_add(len)
            .and_then(|end| end.checked_add(BLOCK - 1))
            .map(|end| end / BLOCK * BLOCK)
        else {
            break;
        };
        at = next;
    }
    Ok(found)
}

fn no_image(found: &Survey) -> Error {
    bad(if found.compressed {
        tr("图像是分块压缩的（Rice、GZIP 之类，常见于 .fz 文件），不支持")
    } else if found.one_dimensional {
        tr("只有一维的数据（光谱之类），不是图像")
    } else {
        tr("文件里没有图像（只有表格，或没有数据）")
    })
}

// ───────────────────────────── 样本 ─────────────────────────────

/// 图像数据里的样本：按下标取出，换算成物理值。
struct Samples<'a> {
    data: &'a [u8],
    kind: Sample,
    bzero: f64,
    bscale: f64,
    blank: Option<i64>,
}

impl Samples<'_> {
    /// 第 `index` 个样本的物理值（BZERO + BSCALE × 存的值）；是 BLANK 或不是有限的数，就是没有值。
    fn get(&self, index: usize) -> Option<f64> {
        let at = index * self.kind.bytes();
        let d = self.data;
        let raw = match self.kind {
            Sample::U8 => {
                let v = d[at];
                if self.blank == Some(i64::from(v)) {
                    return None;
                }
                f64::from(v)
            }
            Sample::I16 => {
                let v = i16::from_be_bytes([d[at], d[at + 1]]);
                if self.blank == Some(i64::from(v)) {
                    return None;
                }
                f64::from(v)
            }
            Sample::I32 => {
                let v = i32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
                if self.blank == Some(i64::from(v)) {
                    return None;
                }
                f64::from(v)
            }
            Sample::I64 => {
                let v = i64::from_be_bytes([
                    d[at],
                    d[at + 1],
                    d[at + 2],
                    d[at + 3],
                    d[at + 4],
                    d[at + 5],
                    d[at + 6],
                    d[at + 7],
                ]);
                if self.blank == Some(v) {
                    return None;
                }
                v as f64
            }
            Sample::F32 => f64::from(f32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])),
            Sample::F64 => f64::from_be_bytes([
                d[at],
                d[at + 1],
                d[at + 2],
                d[at + 3],
                d[at + 4],
                d[at + 5],
                d[at + 6],
                d[at + 7],
            ]),
        };
        let value = self.bzero + self.bscale * raw;
        value.is_finite().then_some(value)
    }
}

// ───────────────────────────── 拉伸 ─────────────────────────────

/// 中间调传递函数（Midtones Transfer Function）：0 还是 0，1 还是 1，`x == m` 时是 0.5。
/// `m` 取 (0, 1) 之内。
fn mtf(m: f64, x: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        (m - 1.0) * x / ((2.0 * m - 1.0) * x - m)
    }
}

/// 中位数（偶数个取中间两个的平均）。样本不能是空的；会打乱顺序。
fn median(values: &mut [f64]) -> f64 {
    let count = values.len();
    let (lower, upper, _) = values.select_nth_unstable_by(count / 2, f64::total_cmp);
    if count % 2 == 1 {
        *upper
    } else {
        let below = lower.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (below + *upper) / 2.0
    }
}

/// 一个数值怎么变成 0..=255。
struct Curve {
    lo: f64,
    scale: f64,
    black: f64,
    mid: f64,
}

impl Curve {
    /// `lo`、`hi` 是数据的最小、最大值（`hi > lo`），`sample` 是抽出来的样本（不能空）。
    fn new(lo: f64, hi: f64, sample: &mut [f64]) -> Self {
        let scale = hi - lo;
        let center = median(sample);
        for v in sample.iter_mut() {
            *v = (*v - center).abs();
        }
        let spread = median(sample);
        let median_n = (center - lo) / scale;
        let mad_n = spread / scale;
        let (black, mid) = if mad_n > 0.0 {
            let black = (median_n - SHADOWS_CLIP * MAD_TO_SIGMA * mad_n).clamp(0.0, 1.0);
            if black < 1.0 {
                let background = (median_n - black) / (1.0 - black);
                let mid = if background > 0.0 && background < 1.0 {
                    mtf(TARGET_BACKGROUND, background)
                } else {
                    0.5
                };
                (black, mid)
            } else {
                (0.0, 0.5)
            }
        } else if median_n < 1.0 {
            // 一半以上的像素是同一个值（平坦的背景）：把它当黑色，往上线性
            (median_n, 0.5)
        } else {
            (0.0, 0.5)
        };
        Self {
            lo,
            scale,
            black,
            mid,
        }
    }

    fn level(&self, v: f64) -> u8 {
        let x = (v - self.lo) / self.scale;
        let t = ((x - self.black) / (1.0 - self.black)).clamp(0.0, 1.0);
        (mtf(self.mid, t) * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8
    }
}

/// 整幅图怎么显示。
enum Shade {
    /// 8 位整数：就是屏幕上的值。
    Direct,
    /// 所有的数都一样（括号里是那个数）。
    Flat(f64),
    /// 自动拉伸。
    Stretch(Curve),
}

impl Shade {
    fn level(&self, samples: &Samples, index: usize) -> u8 {
        match samples.get(index) {
            None => 0,
            Some(v) => match self {
                Shade::Direct => v.clamp(0.0, 255.0) as u8,
                Shade::Flat(_) => 128,
                Shade::Stretch(curve) => curve.level(v),
            },
        }
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// 抽样的间隔：总数不超过 [`SAMPLE_MAX`] 的全取；否则隔这么多取一个，并与行宽互质，免得总落在同一列上。
fn sample_stride(total: usize, width: usize) -> usize {
    if total <= SAMPLE_MAX {
        return 1;
    }
    let mut stride = total.div_ceil(SAMPLE_MAX);
    while gcd(stride, width) != 1 {
        stride += 1;
    }
    stride
}

fn shade_for(samples: &Samples, total: usize, width: usize) -> Result<Shade, Error> {
    if samples.kind == Sample::U8 && samples.bzero == 0.0 && samples.bscale == 1.0 {
        return Ok(Shade::Direct);
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for index in 0..total {
        if let Some(v) = samples.get(index) {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if lo > hi {
        return Err(bad(tr("整幅图都没有有效的数值（全是 NaN 或 BLANK）")));
    }
    if lo == hi {
        return Ok(Shade::Flat(lo));
    }
    let mut sample: Vec<f64> = (0..total)
        .step_by(sample_stride(total, width))
        .filter_map(|index| samples.get(index))
        .collect();
    Ok(Shade::Stretch(Curve::new(lo, hi, &mut sample)))
}

// ───────────────────────────── 解码 ─────────────────────────────

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let found = survey(data)?;
    let Some(hdu) = found.image.as_ref() else {
        return Err(no_image(&found));
    };
    let header = &hdu.header;
    let (w, h) = (hdu.dims[0], hdu.dims[1]);
    check_size(w, h)?;
    // 第三维是 3 的当红、绿、蓝；别的多维数据只取第一层
    let rgb = hdu.dims.len() == 3 && hdu.dims[2] == 3;
    let planes = if rgb { 3 } else { 1 };
    let kind = header
        .bitpix
        .and_then(Sample::from_bitpix)
        .ok_or_else(|| bad(tr("BITPIX 不对")))?;
    let per_plane = w * h;
    let total = per_plane * planes;
    let needed = total
        .checked_mul(kind.bytes())
        .ok_or_else(|| bad(tr("图像尺寸过大")))?;
    if hdu.data.len() < needed {
        return Err(truncated());
    }

    let samples = Samples {
        data: hdu.data,
        kind,
        bzero: header.bzero.unwrap_or(0.0),
        bscale: header.bscale.unwrap_or(1.0),
        blank: header.blank,
    };
    let shade = shade_for(&samples, total, w)?;
    let level = |index: usize| shade.level(&samples, index);

    let mut px = Vec::with_capacity(per_plane);
    for y in 0..h {
        // 文件里第一行在图的下边
        let row = (h - 1 - y) * w;
        for x in 0..w {
            let index = row + x;
            let [r, g, b] = if rgb {
                [
                    level(index),
                    level(per_plane + index),
                    level(2 * per_plane + index),
                ]
            } else {
                let v = level(index);
                [v, v, v]
            };
            px.push(0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b));
        }
    }

    let mut decoded = Decoded::still(NAME, Bitmap::from_argb(w, h, px, true));
    decoded.note = describe(&found, hdu, rgb, &shade);
    decoded.meta.notes = notes_of(&found, header);
    Ok(decoded)
}

/// 信息条里要说的话。
fn describe(found: &Survey, hdu: &Hdu, rgb: bool, shade: &Shade) -> Option<String> {
    let mut notes = Vec::new();
    match shade {
        Shade::Direct => {}
        Shade::Flat(v) => notes.push(tr_fmt!("整幅图的数值都是 {v}", v = v)),
        Shade::Stretch(_) => notes.push(STRETCHED_NOTE.tr().to_owned()),
    }
    if let Some(pattern) = hdu.header.bayer.as_deref().filter(|_| !rgb) {
        notes.push(tr_fmt!(
            "相机的原始数据，没有去马赛克（BAYERPAT={pattern}），按灰度显示",
            pattern = pattern
        ));
    }
    let layers: usize = hdu.dims[2..].iter().product();
    if !rgb && layers > 1 {
        notes.push(if hdu.dims.len() == 3 {
            tr_fmt!("三维数据，共 {layers} 层，只显示第一层", layers = layers)
        } else {
            tr_fmt!("{} 维数据，只显示第一个二维切片", hdu.dims.len())
        });
    }
    if found.images > 1 {
        notes.push(trn!(
            found.images - 1,
            "文件里还有 {count} 个图像，只显示第一个",
            count = found.images - 1
        ));
    }
    (!notes.is_empty()).then(|| notes.join(clause_sep()))
}

/// 图像信息里的“文字”：图像所在头里的卡片，缺的拿主头里的补。
fn notes_of(found: &Survey, header: &Header) -> Vec<(String, String)> {
    let mut notes = header.notes.clone();
    for (key, value) in &found.primary_notes {
        if !notes.iter().any(|(k, _)| k == key) {
            notes.push((key.clone(), value.clone()));
        }
    }
    notes
}

#[cfg(test)]
mod tests;
