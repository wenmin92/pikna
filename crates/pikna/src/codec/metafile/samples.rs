//! 图元文件的样本：手工拼的 EMF 与 WMF，测试与模糊测试用。
//!
//! 软件真正写出来的在 `tests/fixtures/` 里：`quad.emf`、`quad-plus.emf`、`quad-dual.emf` 是 System.Drawing
//! 写的三种存法（只有 GDI 记录、只有 EMF+、两者都有），`quad.wmf`、`quad-std.wmf` 是照规范手拼的老式 WMF
//! （系统写出来的 WMF 里藏着原来的 EMF，不是真的老格式）。这里的样本是为了造出夹具里没有的：
//! 坏的、断的、带着危险记录的。

use std::path::Path;

#[cfg(windows)]
use pikna_raster::Bitmap;

use super::{emf, target_size, unpack, wmf, Format};
#[cfg(windows)]
use crate::codec::fixture_tests::near;
use crate::fuzz::{self, Sample};
use crate::i18n::{tr, tr_fmt};

// ───────────────────────────── EMF ─────────────────────────────

/// 头记录的长度：88 字节的老式头，和带像素格式、OpenGL、微米尺寸的 108 字节的头。
const HEAD: usize = 88;
const LONG_HEAD: usize = 108;

/// 记录类型：只列样本用得到的。
pub(super) const SELECT_OBJECT: u32 = 37;
pub(super) const CREATE_BRUSH: u32 = 39;
pub(super) const RECTANGLE: u32 = 43;
pub(super) const COMMENT: u32 = 70;
pub(super) const SET_ICM_MODE: u32 = 98;
pub(super) const CREATE_COLOR_SPACE: u32 = 99;
pub(super) const PIXEL_FORMAT: u32 = 104;
pub(super) const DRAW_ESCAPE: u32 = 105;
pub(super) const EXT_ESCAPE: u32 = 106;
pub(super) const START_DOC: u32 = 107;
pub(super) const NAMED_ESCAPE: u32 = 110;
pub(super) const SET_ICM_PROFILE: u32 = 112;

/// 库存对象里的空笔：用它画矩形不会有描边。
const NULL_PEN: u32 = 0x8000_0008;

/// 一条记录：类型、长度、内容（补零对齐到 4 字节）。
pub(super) fn record(kind: u32, payload: &[u8]) -> Vec<u8> {
    let size = 8 + payload.len().div_ceil(4) * 4;
    let mut out = Vec::with_capacity(size);
    out.extend(kind.to_le_bytes());
    out.extend(u32::try_from(size).expect("样本不会这么大").to_le_bytes());
    out.extend(payload);
    out.resize(size, 0);
    out
}

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// 一份 EMF 的各个部分。
#[derive(Clone)]
pub(super) struct Emf {
    /// 画出来的内容占的矩形（设备像素，含右下边）。
    pub bounds: [i32; 4],
    /// 图的画面（0.01 毫米）。
    pub frame: [i32; 4],
    /// 参考设备的像素数与毫米数。
    pub device: (i32, i32),
    pub millimeters: (i32, i32),
    pub records: Vec<Vec<u8>>,
    /// 写不写结尾记录。
    pub eof: bool,
    /// 头做成 108 字节的，并且把说明文字、调色板、像素格式与 OpenGL 这些字段都填上。
    pub long_head: bool,
    /// 下一个可用的对象句柄（0 号是图元文件自己）。
    handles: u32,
}

impl Emf {
    /// 空白的画面：设备是 1600×800 像素、400×200 毫米（每毫米 4 个像素），画面正好 2:1。
    pub(super) fn new() -> Self {
        Self {
            bounds: [0, 0, 1599, 799],
            frame: [0, 0, 40_000, 20_000],
            device: (1600, 800),
            millimeters: (400, 200),
            records: Vec::new(),
            eof: true,
            long_head: false,
            handles: 1,
        }
    }

    pub(super) fn with(mut self, record: Vec<u8>) -> Self {
        self.records.push(record);
        self
    }

    /// 选进库存对象或已建好的对象。
    pub(super) fn select(self, object: u32) -> Self {
        self.with(record(SELECT_OBJECT, &object.to_le_bytes()))
    }

    /// 用单色（`0xRRGGBB`）填一块矩形（设备像素）：建画刷、选进去、画。
    pub(super) fn fill(mut self, rgb: u32, rect: [i32; 4]) -> Self {
        let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
        let handle = self.handles;
        self.handles += 1;
        let mut brush = Vec::new();
        for field in [handle, 0, r | g << 8 | b << 16, 0] {
            brush.extend(field.to_le_bytes());
        }
        self.with(record(CREATE_BRUSH, &brush))
            .select(handle)
            .with(record(RECTANGLE, &ints(&rect)))
    }

    /// 拼成文件。
    pub(super) fn build(&self) -> Vec<u8> {
        let head = if self.long_head { LONG_HEAD } else { HEAD };
        let mut out = vec![0u8; head];
        put(&mut out, 0, 1);
        put(&mut out, 4, head as u32);
        for (at, values) in [(8, &self.bounds), (24, &self.frame)] {
            for (n, value) in values.iter().enumerate() {
                put(&mut out, at + n * 4, *value as u32);
            }
        }
        put(&mut out, 40, 0x464D_4520);
        put(&mut out, 44, 0x0001_0000);
        put(&mut out, 56, self.handles);
        for (at, (x, y)) in [(72, self.device), (80, self.millimeters)] {
            put(&mut out, at, x as u32);
            put(&mut out, at + 4, y as u32);
        }
        if self.long_head {
            // 说明文字、调色板、像素格式、OpenGL：画图用不着，却都是指向别处的字段
            for (at, value) in [(60, 5), (64, 108), (68, 2), (88, 40), (92, 120), (96, 1)] {
                put(&mut out, at, value);
            }
            for (at, value) in [(100, 400), (104, 200)] {
                put(&mut out, at, value);
            }
        }
        let mut records = 1;
        for record in &self.records {
            out.extend(record);
            records += 1;
        }
        if self.eof {
            out.extend(record(14, &[0, 0, 0, 0, 16, 0, 0, 0, 20, 0, 0, 0]));
            records += 1;
        }
        let total = out.len() as u32;
        put(&mut out, 48, total);
        put(&mut out, 52, records);
        out
    }
}

/// 四象限图：左上红、右上蓝、左下绿、右下白，各占 800×400 像素。
pub(super) fn quad_emf() -> Emf {
    Emf::new()
        .select(NULL_PEN)
        .fill(0xFF0000, [0, 0, 800, 400])
        .fill(0x0000FF, [800, 0, 1600, 400])
        .fill(0x00FF00, [0, 400, 800, 800])
        .fill(0xFFFFFF, [800, 400, 1600, 800])
}

/// 一串会碰画布之外的东西的记录，前后各夹着一块要画的：
/// 色彩配置文件（路径指向网络共享）、打印机转义与文档、OpenGL 与像素格式、第二条头记录，
/// 还有一条把色彩管理打开的（这条不丢，只会被改成关）。
/// 返回样本与其中该被丢掉的有几条。
pub(super) fn reaching_out() -> (Emf, usize) {
    let share = br"\\evil.example\share\profile.icm";
    let mut profile = vec![0u8; 12];
    profile.extend(share);
    let hostile = [
        record(
            CREATE_COLOR_SPACE,
            &[&1u32.to_le_bytes()[..], &share[..]].concat(),
        ),
        record(SET_ICM_PROFILE, &profile),
        record(EXT_ESCAPE, &[0; 16]),
        record(DRAW_ESCAPE, &[0; 16]),
        record(NAMED_ESCAPE, &[0; 16]),
        record(START_DOC, &[0; 16]),
        record(PIXEL_FORMAT, &[0; 40]),
        // 第二条头记录
        record(1, &[0; 80]),
    ];
    let count = hostile.len();
    let mut emf = Emf::new()
        .select(NULL_PEN)
        .fill(0xFF0000, [0, 0, 800, 800])
        .with(record(SET_ICM_MODE, &2u32.to_le_bytes()));
    for record in hostile {
        emf = emf.with(record);
    }
    (emf.fill(0x0000FF, [800, 0, 1600, 800]), count)
}

/// EMF+ 的一条记录：类型、标志、数据（补零对齐到 4 字节）。
pub(super) fn plus_record(kind: u16, flags: u16, data: &[u8]) -> Vec<u8> {
    let size = 12 + data.len().div_ceil(4) * 4;
    let mut out = Vec::with_capacity(size);
    out.extend(kind.to_le_bytes());
    out.extend(flags.to_le_bytes());
    out.extend(u32::try_from(size).expect("样本不会这么大").to_le_bytes());
    out.extend(
        u32::try_from(data.len())
            .expect("样本不会这么大")
            .to_le_bytes(),
    );
    out.extend(data);
    out.resize(size, 0);
    out
}

/// 装着几条 EMF+ 记录的注释记录。
pub(super) fn plus_comment(records: &[Vec<u8>]) -> Vec<u8> {
    let body = records.concat();
    let mut payload = u32::try_from(4 + body.len())
        .expect("样本不会这么大")
        .to_le_bytes()
        .to_vec();
    payload.extend(b"EMF+");
    payload.extend(body);
    record(COMMENT, &payload)
}

/// EMF+ 图像对象的数据：版本号、类型（1 是位图，2 是图元文件），后面跟着 `rest`。
pub(super) fn image_object(kind: u32, rest: &[u8]) -> Vec<u8> {
    let mut out = 0xDBC0_1002u32.to_le_bytes().to_vec();
    out.extend(kind.to_le_bytes());
    out.extend(rest);
    out
}

// ───────────────────────────── WMF ─────────────────────────────

fn half_words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// 一条 WMF 记录：长度（以 16 位字计，含头）、函数号、参数。
pub(super) fn wmf_record(function: u16, params: &[u16]) -> Vec<u8> {
    let mut out = (3 + params.len() as u32).to_le_bytes().to_vec();
    out.extend(function.to_le_bytes());
    out.extend(half_words(params));
    out
}

/// 拼 WMF：标准头加记录，`placeable` 给了就在前面加上可放置的头（画面的左、上、右、下与每英寸的单位数）。
pub(super) fn wmf(placeable: Option<([i16; 4], u16)>, records: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = records.concat();
    let max_record = records.iter().map(|r| r.len() / 2).max().unwrap_or(0) as u32;
    let mut out = Vec::new();
    if let Some(([left, top, right, bottom], inch)) = placeable {
        let mut head = 0x9AC6_CDD7u32.to_le_bytes().to_vec();
        head.extend(0u16.to_le_bytes());
        for side in [left, top, right, bottom] {
            head.extend(side.to_le_bytes());
        }
        head.extend(inch.to_le_bytes());
        head.extend(0u32.to_le_bytes());
        let sum = head
            .chunks_exact(2)
            .fold(0, |sum, pair| sum ^ u16::from_le_bytes([pair[0], pair[1]]));
        head.extend(sum.to_le_bytes());
        out.extend(head);
    }
    out.extend(half_words(&[1, 9, 0x0300]));
    out.extend(((18 + body.len() as u32) / 2).to_le_bytes());
    out.extend(5u16.to_le_bytes());
    out.extend(max_record.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(body);
    out
}

/// 窗口范围的记录（先高后宽）。
pub(super) fn window_extent(width: u16, height: u16) -> Vec<u8> {
    wmf_record(0x020C, &[height, width])
}

/// 颜色（`0xRRGGBB`）的 COLORREF 拆成两个 16 位字。
fn colorref(rgb: u32) -> [u16; 2] {
    let (r, g, b) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF);
    let value = r | g << 8 | b << 16;
    [(value & 0xFFFF) as u16, (value >> 16) as u16]
}

/// 四象限图（1600×800 个逻辑单位）：和 `quad.wmf`、`quad-std.wmf` 一样。
pub(super) fn quad_wmf(placeable: bool) -> Vec<u8> {
    let mut records = vec![
        wmf_record(0x0103, &[8]),
        wmf_record(0x020B, &[0, 0]),
        window_extent(1600, 800),
        // 空笔（对象 0）
        wmf_record(0x02FA, &[5, 0, 0, 0, 0]),
        wmf_record(0x012D, &[0]),
    ];
    let cells = [
        (0xFF0000, 0, 0),
        (0x0000FF, 800, 0),
        (0x00FF00, 0, 400),
        (0xFFFFFF, 800, 400),
    ];
    for (index, (rgb, x, y)) in cells.into_iter().enumerate() {
        let [low, high] = colorref(rgb);
        records.push(wmf_record(0x02FC, &[0, low, high, 0]));
        records.push(wmf_record(0x012D, &[index as u16 + 1]));
        // 矩形：下、右、上、左
        records.push(wmf_record(0x041B, &[y + 400, x + 800, y, x]));
    }
    records.push(wmf_record(0, &[]));
    wmf(placeable.then_some(([0, 0, 1600, 800], 1440)), &records)
}

// ───────────────────────────── 模糊测试的种子 ─────────────────────────────

/// 文件名像不像图元文件。
pub(in crate::codec) fn is_metafile_name(name: &str) -> bool {
    matches!(
        fuzz::extension(name).as_deref(),
        Some("emf" | "wmf" | "emz" | "wmz")
    )
}

/// 四个象限的中心：左上、右上、左下、右下。按比例取点：图元文件的尺寸跟着头里的画面走，不一定正好是 2:1。
#[cfg(windows)]
pub(in crate::codec) fn quadrants(bmp: &Bitmap) -> [u32; 4] {
    let at = |x: usize, y: usize| bmp.px[(bmp.h * y / 4) * bmp.w + bmp.w * x / 4];
    [at(1, 1), at(3, 1), at(1, 3), at(3, 3)]
}

/// 四个象限的中心都是该有的颜色（容差 `tol`）。
#[cfg(windows)]
pub(in crate::codec) fn assert_picture(bmp: &Bitmap, expect: [u32; 4], tol: u32) {
    for (i, (got, want)) in quadrants(bmp).into_iter().zip(expect).enumerate() {
        assert!(
            near(got, want, tol),
            "象限 {i}：得到 {got:#010X}，期望 {want:#010X}（容差 {tol}）"
        );
    }
}

/// 模糊测试对“交给系统之前”这一步（解压、认格式、筛）的检查：坏数据要么报错，要么给出自洽的结果。
pub(in crate::codec) fn check_front_end(data: &[u8]) -> Result<(), String> {
    let Ok((plain, format)) = unpack(data) else {
        return Ok(());
    };
    match format {
        Format::Wmf => {
            let Ok(parsed) = wmf::parse(&plain) else {
                return Ok(());
            };
            if let Some(extent) = parsed.extent {
                let (w, h) = wmf::conversion_extent(extent);
                if w < 1 || h < 1 || w.max(h) != 54_187 {
                    return Err(tr_fmt!("转换用的尺寸 {w}×{h} 不对", w = w, h = h));
                }
            }
            Ok(())
        }
        Format::Emf => check_clean(&plain),
    }
}

/// 筛过的 EMF 要自洽：框架完整、只剩放行的记录、头里不指向别处、尺寸算得出来，而且再筛一遍不变。
fn check_clean(data: &[u8]) -> Result<(), String> {
    let Ok(clean) = emf::clean(data) else {
        return Ok(());
    };
    let bytes = &clean.bytes;
    let word =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let head = word(4) as usize;
    if head < HEAD || head > bytes.len() || !head.is_multiple_of(4) {
        return Err(tr_fmt!("头记录的长度 {head} 不对", head = head));
    }
    let (mut at, mut count, mut ended) = (head, 1u32, false);
    while at < bytes.len() {
        if ended {
            return Err(tr("结尾记录之后还有东西").into());
        }
        if at + 8 > bytes.len() {
            return Err(tr("记录头不完整").into());
        }
        let (kind, size) = (word(at), word(at + 4) as usize);
        if size < 8 || size % 4 != 0 || at + size > bytes.len() {
            return Err(tr_fmt!(
                "记录 {kind} 的长度 {size} 不对",
                kind = kind,
                size = size
            ));
        }
        if kind == 14 {
            ended = true;
        } else if kind == SET_ICM_MODE {
            if size < 12 || word(at + 8) != 1 {
                return Err(tr("色彩管理没有关").into());
            }
        } else if !emf::allowed(kind) {
            return Err(tr_fmt!("放进了不该放的记录 {kind}", kind = kind));
        }
        count += 1;
        at += size;
    }
    if !ended {
        return Err(tr("没有结尾记录").into());
    }
    if word(48) as usize != bytes.len() || word(52) != count {
        return Err(tr("头里的字节数或记录数与实际不符").into());
    }
    let pointing = [60, 64, 68].into_iter().chain(if head >= 100 {
        vec![88, 92, 96]
    } else {
        vec![]
    });
    if let Some(field) = pointing.into_iter().find(|&field| word(field) != 0) {
        return Err(tr_fmt!("头里偏移 {field} 的字段该清零", field = field));
    }
    let (width, height) = clean.frame;
    if target_size(width as f64, height as f64).is_none() {
        return Err(tr_fmt!(
            "画面 {width}×{height} 算不出渲染尺寸",
            width = width,
            height = height
        ));
    }
    match emf::clean(bytes) {
        Ok(again) if again.bytes == clean.bytes && again.refused == 0 && !again.cut_short => Ok(()),
        Ok(_) => Err(tr("筛过的再筛一遍，结果变了").into()),
        Err(why) => Err(tr_fmt!("筛过的又被拒绝了：{why}", why = why)),
    }
}
/// 夹具里的图元文件，加上手拼的：模糊测试的种子。
pub(in crate::codec) fn files() -> Vec<Sample> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut samples = fuzz::files_in(&dir, is_metafile_name);
    let mut long_head = quad_emf();
    long_head.long_head = true;
    samples.extend([
        Sample::new("hand.emf", quad_emf().build()),
        Sample::new("hand-long.emf", long_head.build()),
        Sample::new("hand-reaching-out.emf", reaching_out().0.build()),
        Sample::new("hand.wmf", quad_wmf(true)),
        Sample::new("hand-std.wmf", quad_wmf(false)),
    ]);
    samples
}
