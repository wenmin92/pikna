//! XCF 文件的结构：文件头、图像与图层的属性、图层树、各层像素在文件里的位置。
//! 像素本身不在这里解（见 `pixels`）；这里只读“目录”，所以很快，也不占内存。

use std::collections::HashMap;

use super::color::{tables, Trc};
use super::modes::{self, Op, Space, Spec};
use super::read::{bad, Reader, Res};
use crate::i18n::{tr, tr_fmt};

/// GIMP 自己的画布边长上限。
pub(super) const MAX_EDGE: usize = 524_288;
/// 图层数上限（真实文件最多几百层）。
const MAX_LAYERS: usize = 10_000;
/// 图层组嵌套深度上限。
const MAX_DEPTH: usize = 32;
/// 所有图层的图块地址表加起来的上限（一个图块 64×64 像素，这个数相当于约 170 亿像素）。
const MAX_TILE_ENTRIES: usize = 4 << 20;
/// 图块边长。
pub(super) const TILE: usize = 64;

/// 属性编号。
mod prop {
    pub const END: u32 = 0;
    pub const COLORMAP: u32 = 1;
    pub const FLOATING_SELECTION: u32 = 5;
    pub const OPACITY: u32 = 6;
    pub const MODE: u32 = 7;
    pub const VISIBLE: u32 = 8;
    pub const APPLY_MASK: u32 = 11;
    pub const OFFSETS: u32 = 15;
    pub const COMPRESSION: u32 = 17;
    pub const PARASITES: u32 = 21;
    pub const GROUP_ITEM: u32 = 29;
    pub const ITEM_PATH: u32 = 30;
    pub const FLOAT_OPACITY: u32 = 33;
    pub const COMPOSITE_MODE: u32 = 35;
    pub const COMPOSITE_SPACE: u32 = 36;
    pub const BLEND_SPACE: u32 = 37;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Base {
    Rgb,
    Gray,
    Indexed,
}

/// 每个通道的存法。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Sample {
    U8,
    U16,
    U32,
    Half,
    Float,
    Double,
}

impl Sample {
    pub fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U16 | Self::Half => 2,
            Self::U32 | Self::Float => 4,
            Self::Double => 8,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Compression {
    None,
    Rle,
    Zlib,
}

/// 一个矩形（画布坐标，右下开区间）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Rect {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl Rect {
    pub fn new(x: i64, y: i64, w: usize, h: usize) -> Self {
        Self {
            x0: x,
            y0: y,
            x1: x.saturating_add(w as i64),
            y1: y.saturating_add(h as i64),
        }
    }

    pub fn w(&self) -> usize {
        (self.x1 - self.x0).max(0) as usize
    }

    pub fn h(&self) -> usize {
        (self.y1 - self.y0).max(0) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        Rect {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Rect {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// 一块像素阵列（图层的或蒙版的）：各图块在文件里的位置。
pub(super) struct Tiles {
    pub w: usize,
    pub h: usize,
    /// 每像素的字节数。
    pub bpp: usize,
    pub offsets: Vec<usize>,
}

impl Tiles {
    pub fn across(&self) -> usize {
        self.w.div_ceil(TILE)
    }
}

/// 蒙版：像素对齐图层（组）的左上角。
pub(super) struct Mask {
    pub tiles: Tiles,
    pub x: i64,
    pub y: i64,
}

pub(super) enum Body {
    /// 普通图层；没有像素（宽或高为 0）时是 `None`。
    Layer(Option<Tiles>),
    /// 图层组，里面从上到下。
    Group(Vec<Node>),
}

pub(super) struct Node {
    pub bounds: Rect,
    pub alpha: bool,
    pub visible: bool,
    pub opacity: f32,
    pub spec: Spec,
    pub mask: Option<Mask>,
    pub body: Body,
}

/// 读不动、没画出来的东西，画完告诉用户。
#[derive(Default)]
pub(super) struct Report {
    /// 用了 GIMP 3.2 不认识的图层模式（多半来自更新的 GIMP）。
    pub unknown_modes: bool,
    /// 图层带着滤镜效果（GIMP 3 的非破坏性滤镜）。
    pub effects: bool,
    /// 结构坏了、被跳过的图层数。
    pub broken_layers: usize,
    /// 用了“溶解”模式：随机点阵与 GIMP 的不一样。
    pub dissolve: bool,
    /// 图块数据坏了或被截断（这些位置留作透明）。
    pub broken_tiles: bool,
}

pub(super) struct Doc<'a> {
    pub data: &'a [u8],
    pub version: u32,
    pub w: usize,
    pub h: usize,
    pub base: Base,
    pub sample: Sample,
    /// 像素存的是线性光吗（否则是 sRGB 曲线编码后的值）。
    pub linear: bool,
    pub compression: Compression,
    pub palette: Vec<[u8; 3]>,
    /// 调色板换成合成用的编码后的浮点值。
    pub pal: Vec<[f32; 3]>,
    /// 最上面的在前。
    pub roots: Vec<Node>,
    pub icc: Option<Vec<u8>>,
    pub comment: Option<String>,
    pub report: Report,
    /// 合成时用的编码：多数模式在线性光里合成，只用老模式的文件整个在感知空间里做。
    pub target: Trc,
}

/// 是不是 XCF（文件头）。
pub(super) fn is_xcf(data: &[u8]) -> bool {
    version_of(data).is_some()
}

/// 文件头里的版本号；文件头不对给 `None`。
fn version_of(data: &[u8]) -> Option<u32> {
    let tag = data.get(9..14)?;
    if data.get(..9)? != b"gimp xcf " || tag[4] != 0 {
        return None;
    }
    let digits = &tag[..4];
    if digits == b"file" {
        return Some(0);
    }
    if digits[0] != b'v' || !digits[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let version = digits[1..]
        .iter()
        .fold(0u32, |n, d| n * 10 + u32::from(d - b'0'));
    // v100 以上是 CinePaint 的，格式不同
    (version < 100).then_some(version)
}

/// 精度编号 → (每通道的存法, 是不是线性光)。
fn precision_of(version: u32, p: u32) -> Option<(Sample, bool)> {
    match version {
        4 => Some(match p {
            0 => (Sample::U8, false),
            1 => (Sample::U16, false),
            2 => (Sample::U32, true),
            3 => (Sample::Half, true),
            4 => (Sample::Float, true),
            _ => return None,
        }),
        5 | 6 => Some(match p {
            100 => (Sample::U8, true),
            150 => (Sample::U8, false),
            200 => (Sample::U16, true),
            250 => (Sample::U16, false),
            300 => (Sample::U32, true),
            350 => (Sample::U32, false),
            400 => (Sample::Half, true),
            450 => (Sample::Half, false),
            500 => (Sample::Float, true),
            550 => (Sample::Float, false),
            _ => return None,
        }),
        _ => {
            // 7 起：百位是位深，个位十位是编码（0 线性，50 伽马，75 感知；后两者都是非线性）
            let sample = match p / 100 {
                1 => Sample::U8,
                2 => Sample::U16,
                3 => Sample::U32,
                5 => Sample::Half,
                6 => Sample::Float,
                7 => Sample::Double,
                _ => return None,
            };
            match p % 100 {
                0 => Some((sample, true)),
                50 | 75 => Some((sample, false)),
                _ => None,
            }
        }
    }
}

/// 一条属性的头：类型、载荷长度、载荷的起点。
fn prop_header(r: &mut Reader) -> Res<(u32, usize, usize)> {
    let kind = r.u32()?;
    let size = r.u32()? as usize;
    Ok((kind, size, r.pos))
}

/// 跳到这条属性载荷的末尾。
fn skip_to(r: &mut Reader, start: usize, size: usize) -> Res<()> {
    r.seek(
        start
            .checked_add(size)
            .ok_or_else(|| bad(tr("属性长度不对")))?,
    )
}

impl Report {
    fn merge(&mut self, other: Report) {
        self.unknown_modes |= other.unknown_modes;
        self.effects |= other.effects;
        self.broken_layers += other.broken_layers;
        self.dissolve |= other.dissolve;
        self.broken_tiles |= other.broken_tiles;
    }
}

/// 一个图层读出来的东西，树还没搭。
struct Parsed {
    node: Node,
    path: Option<Vec<u32>>,
    /// 这是浮动选区，贴在这个位置的图层（或通道、蒙版）上。
    floating_target: Option<usize>,
    is_floating: bool,
    /// 这一层带来的“读不动”。
    report: Report,
}

pub(super) fn parse(data: &[u8]) -> Res<Doc<'_>> {
    let version = version_of(data).ok_or_else(|| bad(tr("不是 XCF 文件")))?;
    let wide = version >= 11;
    let mut r = Reader::new(data, 14, wide);
    let w = r.u32()? as usize;
    let h = r.u32()? as usize;
    let base = match r.u32()? {
        0 => Base::Rgb,
        1 => Base::Gray,
        2 => Base::Indexed,
        other => return Err(bad(tr_fmt!("图像类型 {other} 不认识", other = other))),
    };
    if w == 0 || h == 0 || w > MAX_EDGE || h > MAX_EDGE {
        return Err(bad(tr_fmt!("画布尺寸 {w}×{h} 不合理", w = w, h = h)));
    }
    let (sample, linear) = if version >= 4 {
        let p = r.u32()?;
        precision_of(version, p).ok_or_else(|| bad(tr_fmt!("精度 {p} 不认识", p = p)))?
    } else {
        (Sample::U8, false)
    };
    // 索引色一律是 8 位的伽马编码
    let (sample, linear) = if base == Base::Indexed {
        (Sample::U8, false)
    } else {
        (sample, linear)
    };

    let mut doc = Doc {
        data,
        version,
        w,
        h,
        base,
        sample,
        linear,
        compression: Compression::Rle,
        palette: Vec::new(),
        pal: Vec::new(),
        roots: Vec::new(),
        icc: None,
        comment: None,
        report: Report::default(),
        target: Trc::Linear,
    };
    // 版本 0 没有压缩属性，存的是原样的像素（其实 GIMP 一直写 RLE，属性缺失时按 RLE）
    read_image_props(&mut r, &mut doc)?;

    let mut layer_offsets = Vec::new();
    loop {
        let offset = r.offset()?;
        if offset == 0 {
            break;
        }
        if layer_offsets.len() >= MAX_LAYERS {
            return Err(bad(tr("图层太多")));
        }
        layer_offsets.push(offset);
    }

    let mut budget = MAX_TILE_ENTRIES;
    let mut floating: Option<(Node, usize)> = None;
    let mut seen_floating = false;
    for &offset in &layer_offsets {
        let mut layer = Reader::new(data, 0, wide);
        let parsed = layer
            .seek(offset)
            .and_then(|()| read_layer(&mut layer, &doc, &mut budget));
        let Ok(parsed) = parsed else {
            doc.report.broken_layers += 1;
            continue;
        };
        doc.report.merge(parsed.report);
        if parsed.is_floating {
            seen_floating = true;
            if let Some(target) = parsed.floating_target {
                floating = Some((parsed.node, target));
            }
            continue;
        }
        place(
            &mut doc.roots,
            parsed.node,
            parsed.path.as_deref(),
            seen_floating,
        );
    }
    // 浮动选区贴在某个图层上才画（贴在通道或蒙版上的与画面无关），当作最上面的一层
    if let Some((node, target)) = floating {
        if layer_offsets.contains(&target) {
            doc.roots.insert(0, node);
        }
    }
    for node in &mut doc.roots {
        settle(node);
    }
    doc.target = choose_target(&doc);
    // 调色板里的颜色是 8 位的 sRGB 编码值
    let t = tables();
    let lut = if doc.target == Trc::Linear {
        &t.decode8
    } else {
        &t.unit8
    };
    doc.pal = doc
        .palette
        .iter()
        .map(|c| c.map(|v| lut[usize::from(v)]))
        .collect();
    Ok(doc)
}

/// 图像的属性：调色板、压缩方式，以及 ICC 配置文件与注释（都在“寄生”数据里）。
fn read_image_props(r: &mut Reader, doc: &mut Doc) -> Res<()> {
    loop {
        let (kind, size, start) = prop_header(r)?;
        match kind {
            prop::END => return Ok(()),
            prop::COLORMAP => {
                let n = r.u32()? as usize;
                if n > 256 {
                    return Err(bad(tr("调色板太大")));
                }
                let colors = r.take(n * 3)?;
                doc.palette = colors.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
                // 有些老版本把长度写成 n+4，实际跟着 3n+4 个字节，不能信长度
                continue;
            }
            prop::COMPRESSION => {
                doc.compression = match r.take(1)?[0] {
                    0 => Compression::None,
                    1 => Compression::Rle,
                    2 => Compression::Zlib,
                    other => return Err(bad(tr_fmt!("压缩方式 {other} 不认识", other = other))),
                };
            }
            prop::PARASITES => {
                let end = start
                    .checked_add(size)
                    .ok_or_else(|| bad(tr("属性长度不对")))?;
                let parasites = read_parasites(r, end);
                doc.icc = parasites.get("icc-profile").cloned();
                doc.comment = parasites.get("gimp-comment").map(|text| {
                    let text = text.strip_suffix(&[0]).unwrap_or(text);
                    String::from_utf8_lossy(text).trim().to_string()
                });
            }
            _ => {}
        }
        skip_to(r, start, size)?;
    }
}

/// 把一段“寄生”数据读成名字 → 内容；读到一半坏了就算读到的。
fn read_parasites(r: &mut Reader, end: usize) -> HashMap<String, Vec<u8>> {
    let mut found = HashMap::new();
    while r.pos < end {
        let Ok(name) = r.string() else { break };
        let Ok(_flags) = r.u32() else { break };
        let Ok(len) = r.u32() else { break };
        let Ok(body) = r.take(len as usize) else {
            break;
        };
        found.insert(String::from_utf8_lossy(name).into_owned(), body.to_vec());
    }
    found
}

/// 读一个图层的结构（不读像素）。
fn read_layer(r: &mut Reader, doc: &Doc, budget: &mut usize) -> Res<Parsed> {
    let w = r.u32()? as usize;
    let h = r.u32()? as usize;
    let kind = r.u32()?;
    let (layer_base, alpha) = match kind {
        0 => (Base::Rgb, false),
        1 => (Base::Rgb, true),
        2 => (Base::Gray, false),
        3 => (Base::Gray, true),
        4 => (Base::Indexed, false),
        5 => (Base::Indexed, true),
        other => return Err(bad(tr_fmt!("图层类型 {other} 不认识", other = other))),
    };
    if w > MAX_EDGE || h > MAX_EDGE {
        return Err(bad(tr("图层尺寸不合理")));
    }
    r.string()?;

    let mut x = 0i64;
    let mut y = 0i64;
    let mut visible = true;
    let mut opacity = 1.0f32;
    let mut float_opacity = None;
    // 没有模式属性的图层是普通模式
    let mut mode = modes::NORMAL;
    let (mut blend, mut space, mut composite) = (None, None, None);
    let mut apply_mask = true;
    let mut group = false;
    let mut path = None;
    let mut floating_target = None;
    let mut is_floating = false;
    loop {
        let (kind, size, start) = prop_header(r)?;
        match kind {
            prop::END => break,
            prop::OPACITY => opacity = r.u32()?.min(255) as f32 / 255.0,
            prop::FLOAT_OPACITY => float_opacity = Some(r.f32()?),
            prop::VISIBLE => visible = r.u32()? != 0,
            prop::MODE => mode = r.u32()?,
            prop::OFFSETS => {
                x = i64::from(r.i32()?);
                y = i64::from(r.i32()?);
            }
            prop::APPLY_MASK => apply_mask = r.u32()? != 0,
            prop::GROUP_ITEM => group = true,
            prop::ITEM_PATH => {
                let count = size / 4;
                if count > MAX_DEPTH + 1 {
                    return Err(bad(tr("图层组嵌套太深")));
                }
                path = Some((0..count).map(|_| r.u32()).collect::<Res<Vec<_>>>()?);
            }
            prop::FLOATING_SELECTION => {
                is_floating = true;
                floating_target = Some(r.offset()?);
            }
            prop::BLEND_SPACE => blend = Some(r.i32()?),
            prop::COMPOSITE_SPACE => space = Some(r.i32()?),
            prop::COMPOSITE_MODE => composite = Some(r.i32()?),
            _ => {}
        }
        skip_to(r, start, size)?;
    }
    if let Some(value) = float_opacity.filter(|v| v.is_finite()) {
        opacity = value.clamp(0.0, 1.0);
    }

    let hierarchy = r.offset()?;
    let mask_at = r.offset()?;
    // 滤镜效果（XCF 20 起）：一串指针，以 0 结束
    let mut effects = 0usize;
    if doc.version >= 20 {
        while r.offset()? != 0 {
            effects += 1;
            if effects > MAX_LAYERS {
                return Err(bad(tr("图层效果太多")));
            }
        }
    }

    let resolved = modes::resolve(mode, group, blend, space, composite);
    let spec = resolved.spec;
    let mut node = Node {
        bounds: Rect::new(x, y, w, h),
        alpha,
        visible,
        opacity,
        spec,
        mask: None,
        body: Body::Group(Vec::new()),
    };
    // 看不见的图层不画，也就不用为它们读不动的地方操心
    let report = Report {
        unknown_modes: visible && resolved.unknown,
        effects: visible && effects > 0,
        dissolve: visible && spec.op == Op::Dissolve,
        ..Report::default()
    };

    if group {
        // 图层组自己的像素没有用（画面由组里的图层合成）
    } else {
        if layer_base != doc.base {
            return Err(bad(tr("图层与图像的颜色模式不一致")));
        }
        node.body = Body::Layer(if w == 0 || h == 0 {
            None
        } else {
            Some(read_hierarchy(r, doc, hierarchy, w, h, alpha, budget)?)
        });
    }
    if apply_mask && mask_at != 0 {
        // 蒙版坏了就当没有，图层照画
        node.mask = read_mask(r, doc, mask_at, w, h, budget)
            .ok()
            .map(|tiles| Mask { tiles, x, y });
    }
    Ok(Parsed {
        node,
        path,
        floating_target,
        is_floating,
        report,
    })
}

/// 读层级结构：宽、高、每像素字节数，然后是第一级（原尺寸）里每个图块的位置。
fn read_hierarchy(
    r: &mut Reader,
    doc: &Doc,
    at: usize,
    w: usize,
    h: usize,
    alpha: bool,
    budget: &mut usize,
) -> Res<Tiles> {
    let color = match doc.base {
        Base::Rgb => 3,
        Base::Gray | Base::Indexed => 1,
    };
    let channels = color + usize::from(alpha);
    read_tiles(r, at, w, h, channels * doc.sample.bytes(), budget)
}

/// 蒙版：一个灰度通道（没有 alpha），存法跟图像的精度一致。
fn read_mask(
    r: &mut Reader,
    doc: &Doc,
    at: usize,
    w: usize,
    h: usize,
    budget: &mut usize,
) -> Res<Tiles> {
    r.seek(at)?;
    let mask_w = r.u32()? as usize;
    let mask_h = r.u32()? as usize;
    if (mask_w, mask_h) != (w, h) {
        return Err(bad(tr("蒙版与图层大小不一致")));
    }
    r.string()?;
    loop {
        let (kind, size, start) = prop_header(r)?;
        if kind == prop::END {
            break;
        }
        skip_to(r, start, size)?;
    }
    let hierarchy = r.offset()?;
    read_tiles(r, hierarchy, w, h, doc.sample.bytes(), budget)
}

fn read_tiles(
    r: &mut Reader,
    at: usize,
    w: usize,
    h: usize,
    bpp: usize,
    budget: &mut usize,
) -> Res<Tiles> {
    r.seek(at)?;
    let hw = r.u32()? as usize;
    let hh = r.u32()? as usize;
    let hbpp = r.u32()? as usize;
    if (hw, hh, hbpp) != (w, h, bpp) {
        return Err(bad(tr("层级结构与图层不一致")));
    }
    // 第一个指针指向原尺寸的那一级，后面是用不到的缩小版
    let level = r.offset()?;
    r.seek(level)?;
    let lw = r.u32()? as usize;
    let lh = r.u32()? as usize;
    if (lw, lh) != (w, h) {
        return Err(bad(tr("层级尺寸与图层不一致")));
    }
    let count = w.div_ceil(TILE) * h.div_ceil(TILE);
    // 地址表必须真在文件里，也不能让一堆图层共用一张大表来撑爆内存
    if count > (r.len() - r.pos) / r.offset_size() || count > *budget {
        return Err(bad(tr("图块太多")));
    }
    *budget -= count;
    let offsets = (0..count).map(|_| r.offset()).collect::<Res<Vec<_>>>()?;
    Ok(Tiles { w, h, bpp, offsets })
}

/// 沿着一串序号（每级父组在其兄弟中的位置）找到要接孩子的那个列表。
fn children_at<'a>(roots: &'a mut Vec<Node>, parents: &[usize]) -> Option<&'a mut Vec<Node>> {
    let mut list = roots;
    for &index in parents {
        let Body::Group(children) = &mut list.get_mut(index)?.body else {
            return None;
        };
        list = children;
    }
    Some(list)
}

/// 把读出的图层放进树里：路径里除最后一项以外的是各级父组在其兄弟中的序号，
/// 自己接在父组（或最上层）已有的孩子后面。
fn place(roots: &mut Vec<Node>, node: Node, path: Option<&[u32]>, floating_before: bool) {
    let mut parents: Vec<usize> = path
        .map(|path| {
            path[..path.len().saturating_sub(1)]
                .iter()
                .map(|&i| i as usize)
                .collect()
        })
        .unwrap_or_default();
    // 浮动选区排在最前面但不在最上层的列表里，最上层的序号要减一
    if floating_before {
        if let Some(first) = parents.first_mut() {
            *first = first.saturating_sub(1);
        }
    }
    match children_at(roots, &parents) {
        Some(list) => list.push(node),
        // 找不到父组：当作最上层的图层
        None => roots.push(node),
    }
}

/// 组的范围取所有孩子的范围之并（GIMP 也这么算）。
fn settle(node: &mut Node) {
    if let Body::Group(children) = &mut node.body {
        let mut bounds = Rect::new(0, 0, 0, 0);
        for child in children.iter_mut() {
            settle(child);
            bounds = bounds.union(&child.bounds);
        }
        node.bounds = bounds;
    }
}

/// 合成用的编码：要是所有图层用的都是非线性空间（只用老模式的文件），整个在感知空间里做更省事也更准。
fn choose_target(doc: &Doc) -> Trc {
    fn visit(nodes: &[Node], any: &mut bool, linear: &mut bool) {
        for node in nodes {
            if !node.visible {
                continue;
            }
            *any = true;
            if node.spec.space == Space::Linear {
                *linear = true;
            }
            if let Body::Group(children) = &node.body {
                visit(children, any, linear);
            }
        }
    }
    let (mut any, mut linear) = (false, false);
    visit(&doc.roots, &mut any, &mut linear);
    if any && !linear {
        Trc::Perceptual
    } else {
        Trc::Linear
    }
}
