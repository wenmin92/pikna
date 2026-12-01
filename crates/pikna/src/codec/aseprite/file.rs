//! Aseprite 文件的结构：文件头、帧、块，读成图层、图元、调色板与图块集。
//!
//! 格式见 Aseprite 仓库里的 `docs/ase-file-specs.md`：小端；128 字节的头之后是一帧接一帧，
//! 每帧是一串“块”；图层块都在第一帧里，图元块（某一层在某一帧里的一块像素）按帧散布，像素用
//! zlib 压缩。读完整个文件才知道每帧的画面，所以这里只把结构读出来，叠起来在 [`super::render`] 里。
//!
//! 文件是别人给的数据：每个大小、个数都对着实际剩下的字节查；图元的像素量有总的上限，
//! 解压不会超过头里声明的大小。个别块坏了不连累别的：坏图元不画，图层块坏了留一个隐藏的占位
//! （图元是按图层的序号找图层的，序号不能乱）。

use std::io::Read;

use flate2::read::ZlibDecoder;

use super::blend::{Mode, Rgba};
use crate::codec::Error;
use crate::i18n::tr;
use crate::memory;

const FILE_MAGIC: u16 = 0xA5E0;
const FRAME_MAGIC: u16 = 0xF1FA;
const HEADER_LEN: usize = 128;
const FRAME_HEADER_LEN: usize = 16;

/// 图层数上限；真实的文件有几十层。
const MAX_LAYERS: usize = 4096;
/// 图层组嵌套深度上限。
pub(super) const MAX_DEPTH: usize = 16;
/// 所有图元与图块集解压后的像素一共可以占多少字节。
const MAX_PIXEL_BYTES: usize = 1 << 29;
/// 单块数据大到这个程度就先问一声内存够不够。
const BIG_ALLOCATION: usize = 1 << 24;
/// 内嵌的 ICC 配置文件最多留多大。
const MAX_ICC_BYTES: usize = 8 << 20;
/// 索引色最多 256 种，调色板的项数也只留这么多。
const PALETTE_MAX: usize = 256;

/// 带上格式名的解码错误。
pub(super) fn bad(why: impl std::fmt::Display) -> Error {
    Error::Failed(format!("Aseprite: {why}"))
}

/// 像素的格式（文件头里的“色深”）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Depth {
    /// 32 位：红、绿、蓝、不透明度。
    Rgba,
    /// 16 位：灰度、不透明度。
    Gray,
    /// 8 位：调色板的序号。
    Indexed,
}

impl Depth {
    pub fn bytes(self) -> usize {
        match self {
            Depth::Rgba => 4,
            Depth::Gray => 2,
            Depth::Indexed => 1,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum LayerKind {
    Image,
    Group,
    /// 图块图层：用的图块集的编号。
    Tilemap(u32),
}

pub(super) struct Layer {
    flags: u16,
    pub kind: LayerKind,
    pub mode: Mode,
    pub opacity: u8,
}

impl Layer {
    pub fn visible(&self) -> bool {
        self.flags & 1 != 0
    }

    /// 背景层：索引色的“透明序号”在它上面是个普通颜色。
    pub fn background(&self) -> bool {
        self.flags & 8 != 0
    }

    /// 参考图层：只在编辑器里垫着看，不进导出的画面。
    pub fn reference(&self) -> bool {
        self.flags & 64 != 0
    }
}

/// 一块位图：按文件的色深排的原始字节，一行接一行，自上而下。
pub(super) struct Image {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

/// 图块图层的一块：每个图块一个编号，带翻转的标志位。
pub(super) struct Tilemap {
    pub w: usize,
    pub h: usize,
    pub tiles: Vec<u32>,
    pub id_mask: u32,
    pub flip_x: u32,
    pub flip_y: u32,
    /// 沿对角线翻（转置，行列互换）。
    pub flip_d: u32,
}

pub(super) enum Content {
    Image(Image),
    /// 与同一层的另一帧共用内容（位置与不透明度也一样）。
    Linked(usize),
    Tilemap(Tilemap),
}

/// 某一层在某一帧里的内容。
pub(super) struct Cel {
    pub layer: usize,
    pub x: i32,
    pub y: i32,
    pub opacity: u8,
    /// 画出来的先后次序在图层的次序上再挪几层（见规范的 NOTE.5）。
    pub z: i32,
    pub content: Content,
}

pub(super) struct Frame {
    pub ms: u32,
    /// 按图层序号排好，一层至多一个。
    pub cels: Vec<Cel>,
}

pub(super) struct Tileset {
    pub id: u32,
    pub tile_w: usize,
    pub tile_h: usize,
    pub count: usize,
    /// 图块 0 是“空白”（新式）；否则空白是 0xFFFFFFFF（Aseprite 内部的老版本）。
    pub zero_is_empty: bool,
    /// 各图块一个接一个竖着排，每个 `tile_w × tile_h` 像素；链接到外部文件的没有。
    pub pixels: Vec<u8>,
}

/// 读的时候遇到的、需要告知用户的情况。
#[derive(Default)]
pub(super) struct Report {
    /// 数据坏了、没能读出来的块（图元、图块集、图层）。
    pub broken: usize,
    /// 文件被截断了。
    pub cut: bool,
    /// 有图层用了不认识的混合模式。
    pub unknown_mode: bool,
    /// 图元太多，后面的帧没读。
    pub over_budget: bool,
    /// 有图块集只链接到别的文件（文件里没有它的像素），用它的图块图层画不出来。
    pub external_tileset: bool,
}

pub(super) struct Sprite {
    pub w: usize,
    pub h: usize,
    pub depth: Depth,
    /// 索引色里当透明的序号（背景层以外的图层上）。
    pub transparent: u8,
    /// 文件头声明图层不透明度有意义（老文件里这个字段没用，当 255）。
    opacity_valid: bool,
    /// 文件头声明图层组也有混合模式与不透明度（否则组只是个文件夹）。
    group_mix_valid: bool,
    pub palette: Vec<Rgba>,
    pub layers: Vec<Layer>,
    /// 每个图层的子层，按文件里的次序；`roots` 是最外面一层的。
    pub children: Vec<Vec<usize>>,
    pub roots: Vec<usize>,
    pub frames: Vec<Frame>,
    pub tilesets: Vec<Tileset>,
    pub icc: Option<Vec<u8>>,
    pub report: Report,
}

impl Sprite {
    /// 这一层在这一帧里的图元：（它自己的挪层数，内容所在的图元）。链接的跟到源头（链条不会长，防环）。
    pub fn cel(&self, frame: usize, layer: usize) -> Option<(i32, &Cel)> {
        let own = self.cel_at(frame, layer)?;
        let mut source = own;
        for _ in 0..8 {
            match source.content {
                Content::Linked(to) => source = self.cel_at(to, layer)?,
                _ => return Some((own.z, source)),
            }
        }
        None
    }

    fn cel_at(&self, frame: usize, layer: usize) -> Option<&Cel> {
        let cels = &self.frames.get(frame)?.cels;
        let at = cels.binary_search_by_key(&layer, |c| c.layer).ok()?;
        Some(&cels[at])
    }

    pub fn tileset(&self, id: u32) -> Option<&Tileset> {
        self.tilesets.iter().find(|t| t.id == id)
    }

    /// 图层本身的不透明度：文件头不认的话一律 255。
    pub fn layer_opacity(&self, layer: &Layer) -> u8 {
        let valid = match layer.kind {
            LayerKind::Group => self.opacity_valid && self.group_mix_valid,
            _ => self.opacity_valid,
        };
        if valid {
            layer.opacity
        } else {
            255
        }
    }

    /// 图层的混合模式：图层组的要文件头认了才算。
    pub fn layer_mode(&self, layer: &Layer) -> Mode {
        match layer.kind {
            LayerKind::Group if !self.group_mix_valid => Mode::Normal,
            _ => layer.mode,
        }
    }
}

/// 在一块数据上往前读（小端）；读不够就是这一块被截断了。
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn rest(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len())?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Some(bytes)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// 字符串：两字节的长度加内容；我们只要跳过去。
    fn skip_string(&mut self) -> Option<()> {
        let n = usize::from(self.u16()?);
        self.skip(n)
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// 是 Aseprite 文件吗：头里的魔数 0xA5E0，加上第一帧的魔数 0xF1FA（只靠两个字节太容易撞上别的格式）。
pub(super) fn is_aseprite(data: &[u8]) -> bool {
    u16_at(data, 4) == Some(FILE_MAGIC)
        && u16_at(data, HEADER_LEN + 4) == Some(FRAME_MAGIC)
        && matches!(u16_at(data, 12), Some(8 | 16 | 32))
}

/// 一块数据读不出来的原因。
enum Fault {
    /// 这块的数据坏了或被截断：跳过。
    Broken,
    /// 像素的总量超了上限：后面的帧不读了。
    Budget,
    /// 内存不够。
    Memory(String),
}

type Part<T> = Result<T, Fault>;

/// 读的过程中带着的状态。
struct State {
    /// 还能占多少字节的像素：每读一块就扣掉，扣不起就不读了。
    budget: usize,
    /// 见过 0x2019 的新调色板块之后，老式的块就不看了。
    new_palette: bool,
    /// 眼下敞开着的图层组（序号）：图层块里的“子层级”据此找到父层。
    open_groups: Vec<usize>,
}

pub(super) fn parse(data: &[u8]) -> Result<Sprite, Error> {
    if !is_aseprite(data) {
        return Err(bad(tr("不是 Aseprite 文件")));
    }
    let depth = match u16_at(data, 12) {
        Some(32) => Depth::Rgba,
        Some(16) => Depth::Gray,
        _ => Depth::Indexed,
    };
    let flags = u32_at(data, 14).unwrap_or(0);
    let mut sprite = Sprite {
        w: usize::from(u16_at(data, 8).unwrap_or(0)),
        h: usize::from(u16_at(data, 10).unwrap_or(0)),
        depth,
        transparent: data.get(28).copied().unwrap_or(0),
        opacity_valid: flags & 1 != 0,
        group_mix_valid: flags & 2 != 0,
        palette: Vec::new(),
        layers: Vec::new(),
        children: Vec::new(),
        roots: Vec::new(),
        frames: Vec::new(),
        tilesets: Vec::new(),
        icc: None,
        report: Report::default(),
    };
    if sprite.w == 0 || sprite.h == 0 {
        return Err(bad(tr("画布的尺寸为 0")));
    }
    let frame_count = usize::from(u16_at(data, 6).unwrap_or(0));
    if frame_count == 0 {
        return Err(bad(tr("不含任何帧")));
    }
    // 老文件每帧的时长都是文件头里的“速度”，新文件各帧自己写；写 0 的取文件头的
    let speed = u32::from(u16_at(data, 18).unwrap_or(0));
    let mut state = State {
        budget: MAX_PIXEL_BYTES,
        new_palette: false,
        open_groups: Vec::new(),
    };

    let mut pos = HEADER_LEN;
    for index in 0..frame_count {
        let Some(head) = data.get(pos..pos + FRAME_HEADER_LEN) else {
            sprite.report.cut = true;
            break;
        };
        let size = u32_at(head, 0).unwrap_or(0) as usize;
        if u16_at(head, 4) != Some(FRAME_MAGIC) || size < FRAME_HEADER_LEN {
            if sprite.frames.is_empty() {
                return Err(bad(tr("第一帧的头已损坏")));
            }
            sprite.report.broken += 1;
            break;
        }
        let old_count = usize::from(u16_at(head, 6).unwrap_or(0));
        let new_count = u32_at(head, 12).unwrap_or(0) as usize;
        let ms = match u16_at(head, 8) {
            Some(ms) if ms != 0 => u32::from(ms),
            _ => speed,
        };
        let wanted = if new_count != 0 { new_count } else { old_count };
        let end = pos.saturating_add(size);
        if end > data.len() {
            sprite.report.cut = true;
        }
        let body = &data[pos + FRAME_HEADER_LEN..end.min(data.len())];
        let mut frame = Frame {
            ms,
            cels: Vec::new(),
        };
        read_chunks(body, wanted, index, &mut sprite, &mut frame, &mut state)?;
        sprite.frames.push(one_per_layer(frame));
        // 文件在这里就没了的话，下一轮读不到帧头，会记下“被截断”
        if sprite.report.over_budget {
            break;
        }
        pos = end;
    }
    if sprite.layers.is_empty() {
        return Err(bad(tr("没有图层")));
    }
    if sprite.report.over_budget && sprite.frames.len() == 1 && sprite.frames[0].cels.is_empty() {
        return Err(bad(tr("图层的像素太多，放不下")));
    }
    if depth == Depth::Indexed && sprite.palette.is_empty() {
        sprite.palette = vec![[0, 0, 0, 255]; PALETTE_MAX];
    }
    Ok(sprite)
}

/// 按图层序号排好；同一层同一帧重复出现的图元，后写的算数。
fn one_per_layer(mut frame: Frame) -> Frame {
    frame.cels.sort_by_key(|c| c.layer);
    let mut kept: Vec<Cel> = Vec::with_capacity(frame.cels.len());
    for cel in frame.cels {
        match kept.last_mut() {
            Some(last) if last.layer == cel.layer => *last = cel,
            _ => kept.push(cel),
        }
    }
    frame.cels = kept;
    frame
}

/// 读一帧里的各个块。
fn read_chunks(
    body: &[u8],
    wanted: usize,
    frame_index: usize,
    sprite: &mut Sprite,
    frame: &mut Frame,
    state: &mut State,
) -> Result<(), Error> {
    let mut at = 0;
    for _ in 0..wanted {
        let (Some(size), Some(kind)) = (u32_at(body, at), u16_at(body, at + 4)) else {
            sprite.report.cut = true;
            return Ok(());
        };
        let size = size as usize;
        if size < 6 || at.saturating_add(size) > body.len() {
            sprite.report.cut = true;
            return Ok(());
        }
        let chunk = &body[at + 6..at + size];
        at += size;
        let outcome = match kind {
            0x0004 => old_palette(chunk, false, sprite, state),
            0x0011 => old_palette(chunk, true, sprite, state),
            0x2019 => palette(chunk, sprite, state),
            // 图层块只该在第一帧里；别处出现的不认，免得图层的序号乱掉
            0x2004 if frame_index == 0 => layer(chunk, sprite, state)?,
            0x2005 => cel(chunk, sprite, frame, frame_index, state),
            0x2007 => profile(chunk, sprite),
            0x2023 => tileset(chunk, sprite, state),
            _ => Ok(()),
        };
        match outcome {
            Ok(()) => {}
            Err(Fault::Broken) => sprite.report.broken += 1,
            Err(Fault::Budget) => {
                sprite.report.over_budget = true;
                return Ok(());
            }
            Err(Fault::Memory(why)) => return Err(Error::Failed(why)),
        }
    }
    Ok(())
}

fn set_color(palette: &mut Vec<Rgba>, index: usize, color: Rgba) {
    if index < PALETTE_MAX {
        if palette.len() <= index {
            palette.resize(index + 1, [0, 0, 0, 255]);
        }
        palette[index] = color;
    }
}

/// 老式调色板块（0x0004 是 8 位的，0x0011 的分量只有 0 到 63）。
fn old_palette(chunk: &[u8], six_bit: bool, sprite: &mut Sprite, state: &State) -> Part<()> {
    if state.new_palette {
        return Ok(());
    }
    let mut r = Reader::new(chunk);
    let packets = r.u16().ok_or(Fault::Broken)?;
    let mut index = 0usize;
    for _ in 0..packets {
        index += usize::from(r.u8().ok_or(Fault::Broken)?);
        let count = match r.u8().ok_or(Fault::Broken)? {
            0 => 256,
            n => usize::from(n),
        };
        for _ in 0..count {
            let rgb = r.take(3).ok_or(Fault::Broken)?;
            let scale = |v: u8| if six_bit { (v << 2) | (v >> 4) } else { v };
            let color = [scale(rgb[0]), scale(rgb[1]), scale(rgb[2]), 255];
            set_color(&mut sprite.palette, index, color);
            index += 1;
        }
    }
    Ok(())
}

fn palette(chunk: &[u8], sprite: &mut Sprite, state: &mut State) -> Part<()> {
    let mut r = Reader::new(chunk);
    let _size = r.u32().ok_or(Fault::Broken)?;
    let first = r.u32().ok_or(Fault::Broken)? as usize;
    let last = r.u32().ok_or(Fault::Broken)? as usize;
    r.skip(8).ok_or(Fault::Broken)?;
    // 每一项至少 6 个字节：项数对不上剩下的数据就是坏的
    if last < first || last - first >= r.rest().len() / 6 {
        return Err(Fault::Broken);
    }
    state.new_palette = true;
    for index in first..=last {
        let flags = r.u16().ok_or(Fault::Broken)?;
        let c = r.take(4).ok_or(Fault::Broken)?;
        set_color(&mut sprite.palette, index, [c[0], c[1], c[2], c[3]]);
        if flags & 1 != 0 {
            r.skip_string().ok_or(Fault::Broken)?;
        }
    }
    Ok(())
}

fn profile(chunk: &[u8], sprite: &mut Sprite) -> Part<()> {
    let mut r = Reader::new(chunk);
    let kind = r.u16().ok_or(Fault::Broken)?;
    // 标志、固定的伽马值、保留字节
    r.skip(2 + 4 + 8).ok_or(Fault::Broken)?;
    if kind == 2 {
        let n = r.u32().ok_or(Fault::Broken)? as usize;
        let icc = r.take(n).ok_or(Fault::Broken)?;
        if n <= MAX_ICC_BYTES {
            sprite.icc = Some(icc.to_vec());
        }
    }
    Ok(())
}

/// 刚读出来的图层块。
struct RawLayer {
    layer: Layer,
    /// 它外面套着几层图层组。
    level: usize,
    /// 混合模式的编号是认识的。
    known_mode: bool,
}

fn read_layer(chunk: &[u8]) -> Option<RawLayer> {
    let mut r = Reader::new(chunk);
    let flags = r.u16()?;
    let kind = r.u16()?;
    let level = usize::from(r.u16()?);
    // 默认的宽与高：没有用
    r.skip(4)?;
    let mode = r.u16()?;
    let opacity = r.u8()?;
    r.skip(3)?;
    r.skip_string()?;
    let kind = match kind {
        0 => LayerKind::Image,
        1 => LayerKind::Group,
        2 => LayerKind::Tilemap(r.u32()?),
        _ => return None,
    };
    Some(RawLayer {
        layer: Layer {
            flags,
            kind,
            mode: Mode::from_id(mode).unwrap_or(Mode::Normal),
            opacity,
        },
        level,
        known_mode: Mode::from_id(mode).is_some(),
    })
}

/// 图层块。读不出来的留一个隐藏的占位，免得后面的图层序号错位。
fn layer(chunk: &[u8], sprite: &mut Sprite, state: &mut State) -> Result<Part<()>, Error> {
    if sprite.layers.len() >= MAX_LAYERS {
        return Err(bad(tr("图层太多")));
    }
    let index = sprite.layers.len();
    let parsed = read_layer(chunk);
    // 外面套着几层组，就是敞开的组里留下几个；读坏了的块当作与上一层同级
    let level = parsed.as_ref().map_or(state.open_groups.len(), |p| p.level);
    state.open_groups.truncate(level);
    sprite.children.push(Vec::new());
    match state.open_groups.last() {
        Some(&parent) => sprite.children[parent].push(index),
        None => sprite.roots.push(index),
    }
    let Some(parsed) = parsed else {
        sprite.layers.push(Layer {
            flags: 0,
            kind: LayerKind::Image,
            mode: Mode::Normal,
            opacity: 255,
        });
        return Ok(Err(Fault::Broken));
    };
    if parsed.layer.kind == LayerKind::Group {
        if state.open_groups.len() >= MAX_DEPTH {
            return Err(bad(tr("图层组嵌套得太深")));
        }
        state.open_groups.push(index);
    }
    sprite.report.unknown_mode |= !parsed.known_mode;
    sprite.layers.push(parsed.layer);
    Ok(Ok(()))
}

/// 解压 zlib：恰好 `expected` 字节，不够就当坏了。
fn inflate(data: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(expected.min(1 << 20));
    ZlibDecoder::new(data)
        .take(expected as u64)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() == expected).then_some(out)
}

/// 申请这么多字节之前：扣预算，大的再问一声内存。
fn reserve(state: &mut State, bytes: Option<usize>) -> Part<usize> {
    let bytes = bytes.ok_or(Fault::Budget)?;
    if bytes > state.budget {
        return Err(Fault::Budget);
    }
    state.budget -= bytes;
    if bytes >= BIG_ALLOCATION {
        memory::ensure(bytes as u64, tr("读取这个文件里的图层")).map_err(Fault::Memory)?;
    }
    Ok(bytes)
}

fn cel(
    chunk: &[u8],
    sprite: &mut Sprite,
    frame: &mut Frame,
    frame_index: usize,
    state: &mut State,
) -> Part<()> {
    let mut r = Reader::new(chunk);
    let layer = usize::from(r.u16().ok_or(Fault::Broken)?);
    let x = i32::from(r.i16().ok_or(Fault::Broken)?);
    let y = i32::from(r.i16().ok_or(Fault::Broken)?);
    let opacity = r.u8().ok_or(Fault::Broken)?;
    let kind = r.u16().ok_or(Fault::Broken)?;
    let z = i32::from(r.i16().ok_or(Fault::Broken)?);
    r.skip(5).ok_or(Fault::Broken)?;
    if layer >= sprite.layers.len() {
        return Err(Fault::Broken);
    }
    let content = match kind {
        0 | 2 => {
            let w = usize::from(r.u16().ok_or(Fault::Broken)?);
            let h = usize::from(r.u16().ok_or(Fault::Broken)?);
            let size = reserve(state, (w * h).checked_mul(sprite.depth.bytes()))?;
            let data = if kind == 0 {
                r.take(size).ok_or(Fault::Broken)?.to_vec()
            } else {
                inflate(r.rest(), size).ok_or(Fault::Broken)?
            };
            Content::Image(Image { w, h, data })
        }
        1 => {
            // 只能链到前面的帧
            let to = usize::from(r.u16().ok_or(Fault::Broken)?);
            if to >= frame_index {
                return Err(Fault::Broken);
            }
            Content::Linked(to)
        }
        3 => Content::Tilemap(tilemap(&mut r, state)?),
        _ => return Err(Fault::Broken),
    };
    frame.cels.push(Cel {
        layer,
        x,
        y,
        opacity,
        z,
        content,
    });
    Ok(())
}

fn tilemap(r: &mut Reader, state: &mut State) -> Part<Tilemap> {
    let w = usize::from(r.u16().ok_or(Fault::Broken)?);
    let h = usize::from(r.u16().ok_or(Fault::Broken)?);
    let bits = usize::from(r.u16().ok_or(Fault::Broken)?);
    let id_mask = r.u32().ok_or(Fault::Broken)?;
    let flip_x = r.u32().ok_or(Fault::Broken)?;
    let flip_y = r.u32().ok_or(Fault::Broken)?;
    let flip_d = r.u32().ok_or(Fault::Broken)?;
    r.skip(10).ok_or(Fault::Broken)?;
    if !matches!(bits, 8 | 16 | 32) {
        return Err(Fault::Broken);
    }
    let width = bits / 8;
    // 解压出来每个图块 `width` 字节，再放成 u32：两份都算
    reserve(state, (w * h).checked_mul(width + 4))?;
    let raw = inflate(r.rest(), w * h * width).ok_or(Fault::Broken)?;
    let tiles = raw
        .chunks_exact(width)
        .map(|b| match *b {
            [a] => u32::from(a),
            [a, b] => u32::from(u16::from_le_bytes([a, b])),
            [a, b, c, d] => u32::from_le_bytes([a, b, c, d]),
            _ => 0,
        })
        .collect();
    Ok(Tilemap {
        w,
        h,
        tiles,
        id_mask,
        flip_x,
        flip_y,
        flip_d,
    })
}

fn tileset(chunk: &[u8], sprite: &mut Sprite, state: &mut State) -> Part<()> {
    let mut r = Reader::new(chunk);
    let id = r.u32().ok_or(Fault::Broken)?;
    let flags = r.u32().ok_or(Fault::Broken)?;
    let count = r.u32().ok_or(Fault::Broken)? as usize;
    let tile_w = usize::from(r.u16().ok_or(Fault::Broken)?);
    let tile_h = usize::from(r.u16().ok_or(Fault::Broken)?);
    // 显示用的起始编号与保留字节
    r.skip(2 + 14).ok_or(Fault::Broken)?;
    r.skip_string().ok_or(Fault::Broken)?;
    if flags & 1 != 0 {
        // 外部文件的编号与里面的图块集编号
        r.skip(8).ok_or(Fault::Broken)?;
    }
    let mut pixels = Vec::new();
    if flags & 2 != 0 {
        let packed = r.u32().ok_or(Fault::Broken)? as usize;
        let packed = r.take(packed).ok_or(Fault::Broken)?;
        let size = (tile_w * tile_h)
            .checked_mul(count)
            .and_then(|n| n.checked_mul(sprite.depth.bytes()));
        let size = reserve(state, size)?;
        pixels = inflate(packed, size).ok_or(Fault::Broken)?;
    } else if flags & 1 != 0 {
        sprite.report.external_tileset = true;
    }
    sprite.tilesets.retain(|t| t.id != id);
    sprite.tilesets.push(Tileset {
        id,
        tile_w,
        tile_h,
        count,
        zero_is_empty: flags & 4 != 0,
        pixels,
    });
    Ok(())
}
