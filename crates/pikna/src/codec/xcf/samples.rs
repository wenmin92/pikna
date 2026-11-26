//! 测试用的 XCF 写入器：照 GIMP 的文件结构（见 XCF 规范）把描述好的图层写成字节。
//!
//! 它与解码器各写各的，测试时互相对照；GIMP 自己存的文件（`tests/fixtures/`）是第三方的裁判。
//! 能写：老版本（版本 0 到 3，四字节指针）、版本 4 以后的各种精度、八字节指针（版本 11 起）、
//! 滤镜效果指针（版本 20 起）；RLE、zlib、不压缩三种图块；图层组、蒙版、各种属性。

use std::io::Write;

use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;

use crate::meta::testkit::icc_profile;

/// 图块怎么压缩。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::codec) enum Pack {
    None,
    Rle,
    Zlib,
}

/// 一个图层（或图层组）。
#[derive(Clone)]
pub(in crate::codec) struct Layer {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    /// 0 RGB、1 RGB+A、2 灰度、3 灰度+A、4 索引、5 索引+A。
    pub kind: u32,
    /// 原样的像素字节：`w * h * 每像素字节数`（多字节的采样值用什么字节序，由造样本的人定）。图层组不用。
    pub pixels: Vec<u8>,
    /// 蒙版：`w * h * 每通道字节数`。
    pub mask: Option<Vec<u8>>,
    /// 0 到 255。
    pub opacity: Option<u32>,
    pub float_opacity: Option<f32>,
    pub visible: bool,
    pub mode: Option<u32>,
    pub blend_space: Option<i32>,
    pub composite_space: Option<i32>,
    pub composite_mode: Option<i32>,
    pub apply_mask: Option<bool>,
    pub group: bool,
    /// 图层在树里的路径（每级在其兄弟中的序号）；不写的话文件里就没有这个属性。
    pub path: Option<Vec<u32>>,
    /// 滤镜效果的个数（只在版本 20 起的文件里写）。
    pub effects: usize,
    /// 浮动选区：贴在第几个图层上（从 0 数起，按文件里的顺序）。
    pub floating_on: Option<usize>,
}

impl Layer {
    pub fn new(name: &str, (w, h): (u32, u32), kind: u32, pixels: Vec<u8>) -> Self {
        Self {
            name: name.to_string(),
            x: 0,
            y: 0,
            w,
            h,
            kind,
            pixels,
            mask: None,
            opacity: None,
            float_opacity: None,
            visible: true,
            mode: None,
            blend_space: None,
            composite_space: None,
            composite_mode: None,
            apply_mask: None,
            group: false,
            path: None,
            effects: 0,
            floating_on: None,
        }
    }

    /// 8 位 RGBA、整层同一种颜色。
    pub fn solid(name: &str, size: (u32, u32), rgba: [u8; 4]) -> Self {
        let pixels = rgba.repeat(size.0 as usize * size.1 as usize);
        Self::new(name, size, 1, pixels)
    }

    pub fn at(mut self, x: i32, y: i32) -> Self {
        self.x = x;
        self.y = y;
        self
    }

    pub fn mode(mut self, mode: u32) -> Self {
        self.mode = Some(mode);
        self
    }

    pub fn opacity(mut self, value: u32) -> Self {
        self.opacity = Some(value);
        self
    }

    pub fn path(mut self, path: &[u32]) -> Self {
        self.path = Some(path.to_vec());
        self
    }

    pub fn mask(mut self, mask: Vec<u8>) -> Self {
        self.mask = Some(mask);
        self
    }

    /// 图层组：自己没有像素，范围是孩子的范围之并（写文件的人要自己算好）。
    pub fn group(name: &str, (x, y): (i32, i32), (w, h): (u32, u32)) -> Self {
        let mut layer = Self::new(name, (w, h), 1, Vec::new());
        layer.x = x;
        layer.y = y;
        layer.group = true;
        layer
    }
}

/// 一个 XCF 文件。
#[derive(Clone)]
pub(in crate::codec) struct Image {
    /// XCF 版本：0（文件头写“file”）、1 到 3、4 到 20……
    pub version: u32,
    pub w: u32,
    pub h: u32,
    /// 0 RGB、1 灰度、2 索引。
    pub base: u32,
    /// 精度编号（版本 4 起才写进文件）。
    pub precision: u32,
    /// 每通道几个字节：写蒙版的层级结构要用。
    pub bytes: usize,
    pub pack: Pack,
    /// 不写压缩属性：读的一方应当按 RLE。
    pub omit_pack_prop: bool,
    pub palette: Vec<[u8; 3]>,
    pub parasites: Vec<(String, Vec<u8>)>,
    /// 最上面的在前。
    pub layers: Vec<Layer>,
}

impl Image {
    /// 8 位伽马编码的 RGB 图像，版本 10（GIMP 2.10 的写法），RLE 压缩。
    pub fn rgb8(w: u32, h: u32, layers: Vec<Layer>) -> Self {
        Self {
            version: 10,
            w,
            h,
            base: 0,
            precision: 150,
            bytes: 1,
            pack: Pack::Rle,
            omit_pack_prop: false,
            palette: Vec::new(),
            parasites: Vec::new(),
            layers,
        }
    }

    pub fn version(mut self, version: u32) -> Self {
        self.version = version;
        self
    }

    pub fn pack(mut self, pack: Pack) -> Self {
        self.pack = pack;
        self
    }

    pub fn precision(mut self, precision: u32, bytes: usize) -> Self {
        self.precision = precision;
        self.bytes = bytes;
        self
    }

    pub fn parasite(mut self, name: &str, data: &[u8]) -> Self {
        self.parasites.push((name.to_string(), data.to_vec()));
        self
    }

    pub fn write(&self) -> Vec<u8> {
        let mut o = Out::new(self.version >= 11);
        o.buf.extend(b"gimp xcf ");
        if self.version == 0 {
            o.buf.extend(b"file");
        } else {
            o.buf.extend(format!("v{:03}", self.version).bytes());
        }
        o.buf.push(0);
        o.u32(self.w);
        o.u32(self.h);
        o.u32(self.base);
        if self.version >= 4 {
            o.u32(self.precision);
        }
        if !self.omit_pack_prop {
            let code = match self.pack {
                Pack::None => 0,
                Pack::Rle => 1,
                Pack::Zlib => 2,
            };
            o.prop(17, &[code]);
        }
        if !self.palette.is_empty() {
            let mut payload = (self.palette.len() as u32).to_be_bytes().to_vec();
            payload.extend(self.palette.iter().flatten());
            o.prop(1, &payload);
        }
        if !self.parasites.is_empty() {
            let mut payload = Out::new(false);
            for (name, data) in &self.parasites {
                payload.string(name);
                payload.u32(1);
                payload.u32(data.len() as u32);
                payload.buf.extend(data);
            }
            o.prop(21, &payload.buf);
        }
        o.u32(0);
        o.u32(0);
        let slots: Vec<usize> = self.layers.iter().map(|_| o.slot()).collect();
        o.ptr(0); // 图层列表的结尾
        o.ptr(0); // 通道列表的结尾
        let mut starts = Vec::new();
        // 浮动选区指向的图层可能在它后面：先留空，等所有图层都写完再补
        let mut floating = Vec::new();
        for (layer, slot) in self.layers.iter().zip(slots) {
            let at = o.here();
            starts.push(at);
            o.patch(slot, at);
            self.layer(&mut o, layer, &mut floating);
        }
        for (at, target) in floating {
            o.patch(at, starts.get(target).copied().unwrap_or(0));
        }
        o.buf
    }

    fn layer(&self, o: &mut Out, l: &Layer, floating: &mut Vec<(usize, usize)>) {
        o.u32(l.w);
        o.u32(l.h);
        o.u32(l.kind);
        o.string(&l.name);
        // GIMP 存文件时组的标记与路径排在最前面（读的时候遇到组的标记会换一个新的组图层，
        // 在它前面读到的属性都丢掉），照着这个顺序写
        if l.group {
            o.prop(29, &[]);
        }
        if let Some(path) = &l.path {
            let payload: Vec<u8> = path.iter().flat_map(|v| v.to_be_bytes()).collect();
            o.prop(30, &payload);
        }
        if let Some(v) = l.opacity {
            o.prop(6, &v.to_be_bytes());
        }
        if let Some(v) = l.float_opacity {
            o.prop(33, &v.to_be_bytes());
        }
        o.prop(8, &u32::from(l.visible).to_be_bytes());
        if let Some(v) = l.mode {
            o.prop(7, &v.to_be_bytes());
        }
        let mut offsets = l.x.to_be_bytes().to_vec();
        offsets.extend(l.y.to_be_bytes());
        o.prop(15, &offsets);
        if let Some(v) = l.blend_space {
            o.prop(37, &v.to_be_bytes());
        }
        if let Some(v) = l.composite_space {
            o.prop(36, &v.to_be_bytes());
        }
        if let Some(v) = l.composite_mode {
            o.prop(35, &v.to_be_bytes());
        }
        if let Some(v) = l.apply_mask {
            o.prop(11, &u32::from(v).to_be_bytes());
        }
        if let Some(target) = l.floating_on {
            o.u32(5);
            o.u32(if self.version >= 11 { 8 } else { 4 });
            floating.push((o.slot(), target));
        }
        o.u32(0);
        o.u32(0);
        let hierarchy = o.slot();
        let mask = o.slot();
        if self.version >= 20 {
            for _ in 0..l.effects {
                o.ptr(1);
            }
            o.ptr(0);
        }
        if !l.group {
            let at = o.here();
            o.patch(hierarchy, at);
            let bpp = match l.kind {
                0 | 1 => 3,
                _ => 1,
            } + usize::from(l.kind % 2 == 1);
            self.hierarchy(o, (l.w, l.h), bpp * self.bytes, &l.pixels);
        }
        if let Some(pixels) = &l.mask {
            let at = o.here();
            o.patch(mask, at);
            o.u32(l.w);
            o.u32(l.h);
            o.string("mask");
            o.prop(8, &1u32.to_be_bytes());
            o.u32(0);
            o.u32(0);
            let inner = o.slot();
            let at = o.here();
            o.patch(inner, at);
            self.hierarchy(o, (l.w, l.h), self.bytes, pixels);
        }
    }

    fn hierarchy(&self, o: &mut Out, (w, h): (u32, u32), bpp: usize, data: &[u8]) {
        o.u32(w);
        o.u32(h);
        o.u32(bpp as u32);
        let level = o.slot();
        o.ptr(0);
        let at = o.here();
        o.patch(level, at);
        o.u32(w);
        o.u32(h);
        let across = (w as usize).div_ceil(64);
        let down = (h as usize).div_ceil(64);
        let slots: Vec<usize> = (0..across * down).map(|_| o.slot()).collect();
        o.ptr(0);
        for (i, slot) in slots.into_iter().enumerate() {
            let (tx, ty) = (i % across, i / across);
            let at = o.here();
            o.patch(slot, at);
            let raw = tile_bytes(data, w as usize, h as usize, bpp, (tx, ty));
            o.buf.extend(self.compress(&raw, bpp));
        }
    }

    fn compress(&self, raw: &[u8], bpp: usize) -> Vec<u8> {
        match self.pack {
            Pack::None => raw.to_vec(),
            Pack::Zlib => {
                let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
                z.write_all(raw).expect("zlib");
                z.finish().expect("zlib")
            }
            Pack::Rle => {
                let mut out = Vec::new();
                for plane in 0..bpp {
                    let bytes: Vec<u8> = raw.iter().skip(plane).step_by(bpp).copied().collect();
                    rle_stream(&bytes, &mut out);
                }
                out
            }
        }
    }
}

/// 一个图块的像素字节（边上的图块比 64 小）。
fn tile_bytes(data: &[u8], w: usize, h: usize, bpp: usize, (tx, ty): (usize, usize)) -> Vec<u8> {
    let (x0, y0) = (tx * 64, ty * 64);
    let (tw, th) = ((w - x0).min(64), (h - y0).min(64));
    let mut out = Vec::with_capacity(tw * th * bpp);
    for y in y0..y0 + th {
        let from = (y * w + x0) * bpp;
        out.extend_from_slice(&data[from..from + tw * bpp]);
    }
    out
}

/// RLE：一个字节平面。不用操作码 0；三个以上相同的字节用短或长的“重复”，其余用短或长的“原样”。
fn rle_stream(data: &[u8], out: &mut Vec<u8>) {
    let run_at = |i: usize| i + 2 < data.len() && data[i] == data[i + 1] && data[i] == data[i + 2];
    let mut i = 0;
    while i < data.len() {
        if run_at(i) {
            let mut run = 3;
            while i + run < data.len() && data[i + run] == data[i] && run < 0xFFFF {
                run += 1;
            }
            if run <= 127 {
                out.extend([(run - 1) as u8, data[i]]);
            } else {
                out.extend([127, (run >> 8) as u8, run as u8, data[i]]);
            }
            i += run;
        } else {
            let mut end = i + 1;
            while end < data.len() && end - i < 0x7FFF && !run_at(end) {
                end += 1;
            }
            let count = end - i;
            if count <= 127 {
                out.push((256 - count) as u8);
            } else {
                out.extend([128, (count >> 8) as u8, count as u8]);
            }
            out.extend(&data[i..end]);
            i = end;
        }
    }
}

struct Out {
    buf: Vec<u8>,
    wide: bool,
}

impl Out {
    fn new(wide: bool) -> Self {
        Self {
            buf: Vec::new(),
            wide,
        }
    }

    fn u32(&mut self, v: u32) {
        self.buf.extend(v.to_be_bytes());
    }

    fn string(&mut self, s: &str) {
        if s.is_empty() {
            self.u32(0);
        } else {
            self.u32(s.len() as u32 + 1);
            self.buf.extend(s.as_bytes());
            self.buf.push(0);
        }
    }

    fn ptr(&mut self, v: usize) {
        if self.wide {
            self.buf.extend((v as u64).to_be_bytes());
        } else {
            self.buf.extend((v as u32).to_be_bytes());
        }
    }

    /// 先占一个指针的位置，等目标写好了再 [`patch`](Self::patch)。
    fn slot(&mut self) -> usize {
        let at = self.buf.len();
        self.ptr(0);
        at
    }

    fn patch(&mut self, at: usize, v: usize) {
        let mut bytes = Out::new(self.wide);
        bytes.ptr(v);
        self.buf[at..at + bytes.buf.len()].copy_from_slice(&bytes.buf);
    }

    fn here(&self) -> usize {
        self.buf.len()
    }

    fn prop(&mut self, kind: u32, payload: &[u8]) {
        self.u32(kind);
        self.u32(payload.len() as u32);
        self.buf.extend(payload);
    }
}

// ───────────────────────────── 像素的构造 ─────────────────────────────

/// 16×8 的四象限图：左上红、右上蓝、左下绿、右下白，每个象限 8×4 像素。带 alpha 时左下绿色 alpha=128、右下白色 alpha=0。
pub(in crate::codec) fn quad8(alpha: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for y in 0..8 {
        for x in 0..16 {
            let rgba = match (x < 8, y < 4) {
                (true, true) => [255, 0, 0, 255],
                (false, true) => [0, 0, 255, 255],
                (true, false) => [0, 255, 0, 128],
                (false, false) => [255, 255, 255, 0],
            };
            if alpha {
                out.extend(rgba);
            } else {
                // 不带 alpha 的版本里下面两格是实心的
                let a = [rgba[0], rgba[1], rgba[2]];
                out.extend(a);
            }
        }
    }
    out
}

/// 大端的 16 位整数。
pub(in crate::codec) fn be16(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// 大端的 32 位浮点数。
pub(in crate::codec) fn be_f32(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// 大端的半精度浮点数（只管 0 到 65504 的普通数，够测试用）。
pub(in crate::codec) fn be_half(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&v| half_bits(v).to_be_bytes())
        .collect()
}

fn half_bits(v: f32) -> u16 {
    if v == 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mantissa = bits & 0x007F_FFFF;
    // 四舍五入到 10 位尾数
    let rounded = (mantissa + 0x1000) >> 13;
    let (exponent, mantissa) = if rounded > 0x3FF {
        (exponent + 1, 0)
    } else {
        (exponent, rounded)
    };
    assert!((1..31).contains(&exponent), "超出半精度的范围：{v}");
    sign | ((exponent as u16) << 10) | mantissa as u16
}

// ───────────────────────────── 模糊测试的种子 ─────────────────────────────

/// 一批形形色色的 XCF（连同 gzip 包着的 `.xcfgz`），给模糊测试当种子：各个版本（四字节与八字节指针）、
/// 精度与压缩，灰度与索引色，蒙版，图层组，浮动选区，滤镜效果，带 ICC 配置文件与注释的，以及用遍各种模式的。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    const W: u32 = 20;
    const H: u32 = 12;
    let size = (W, H);
    let n = (W * H) as usize;
    let noise = |count: usize, seed: u8| -> Vec<u8> {
        (0..count)
            .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed))
            .collect()
    };
    let rgba = |name: &str, seed: u8| Layer::new(name, size, 1, noise(n * 4, seed));
    let backdrop = || Layer::solid("backdrop", size, [200, 100, 50, 255]);
    let stack = |version: u32, pack: Pack| {
        let layers = vec![
            rgba("top", 3)
                .mode(30)
                .opacity(180)
                .at(2, 1)
                .mask(noise(n, 9)),
            backdrop(),
        ];
        Image::rgb8(W, H, layers).version(version).pack(pack)
    };

    let mut files = vec![
        ("rle.xcf", stack(10, Pack::Rle).write()),
        ("zlib.xcf", stack(11, Pack::Zlib).write()),
        ("raw.xcf", stack(14, Pack::None).write()),
        ("version3.xcf", stack(3, Pack::Rle).write()),
    ];
    // 版本 0：文件头写“file”，没有压缩属性
    let mut oldest = stack(0, Pack::Rle);
    oldest.omit_pack_prop = true;
    files.push(("version0.xcf", oldest.write()));

    // 高精度：版本 12 起采样值是大端的
    let floats: Vec<f32> = (0..n * 4).map(|i| (i % 7) as f32 / 6.0).collect();
    let float = Image::rgb8(W, H, vec![Layer::new("float", size, 1, be_f32(&floats))]);
    files.push(("float.xcf", float.version(12).precision(650, 4).write()));
    let halves = Image::rgb8(W, H, vec![Layer::new("half", size, 1, be_half(&floats))]);
    files.push(("half.xcf", halves.version(14).precision(500, 2).write()));
    let words: Vec<u16> = (0..n * 4).map(|i| (i * 977) as u16).collect();
    let sixteen = Image::rgb8(W, H, vec![Layer::new("u16", size, 1, be16(&words))]);
    files.push(("u16.xcf", sixteen.version(12).precision(200, 2).write()));

    // 灰度与索引色
    let mut gray = Image::rgb8(W, H, vec![Layer::new("gray", size, 3, noise(n * 2, 5))]);
    gray.base = 1;
    files.push(("gray.xcf", gray.write()));
    let indexed_pixels = (0..n * 2)
        .map(|i| if i % 2 == 0 { (i / 2 % 4) as u8 } else { 255 })
        .collect();
    let mut indexed = Image::rgb8(W, H, vec![Layer::new("indexed", size, 5, indexed_pixels)]);
    indexed.base = 2;
    indexed.palette = vec![[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
    files.push(("indexed.xcf", indexed.write()));

    // 图层组：孤立的与穿透的，嵌套在里面的图层带路径
    let groups = vec![
        Layer::group("isolated", (0, 0), size).mode(28),
        rgba("a", 1).mode(30).path(&[0, 0]),
        rgba("b", 2).path(&[0, 1]),
        Layer::group("pass", (0, 0), size).mode(61),
        rgba("c", 4).path(&[1, 0]),
        Layer::solid("bottom", size, [10, 20, 30, 255]),
    ];
    files.push(("groups.xcf", Image::rgb8(W, H, groups).version(14).write()));

    // 浮动选区（文件里排在最前，指向它浮在上面的图层）
    let mut floating = rgba("floating", 6).at(4, 3);
    floating.floating_on = Some(1);
    files.push((
        "floating.xcf",
        Image::rgb8(W, H, vec![floating, backdrop()]).write(),
    ));

    // GIMP 3 的滤镜效果
    let mut effects = rgba("effects", 7);
    effects.effects = 2;
    files.push((
        "effects.xcf",
        Image::rgb8(W, H, vec![effects, backdrop()])
            .version(22)
            .write(),
    ));

    // 配置文件与注释
    let tagged = stack(14, Pack::Rle)
        .parasite("icc-profile", &icc_profile(b"RGB ", 600, 0x5A))
        .parasite("gimp-comment", b"fuzz comment\0");
    files.push(("parasites.xcf", tagged.write()));

    // 用遍各种模式、混合空间、合成空间与合成方式，加上不透明度与可见性
    let mut every = Vec::new();
    for i in 0..48u32 {
        let mut layer = rgba("mode", i as u8).mode(if i < 40 { i * 3 / 2 } else { 57 + i % 8 });
        layer.blend_space = Some((i % 5) as i32);
        layer.composite_space = Some((i % 3) as i32 + 1);
        layer.composite_mode = Some((i % 5) as i32);
        layer.opacity = Some(40 + i * 4);
        layer.visible = i % 11 != 10;
        every.push(layer);
    }
    every.push(backdrop());
    files.push(("modes.xcf", Image::rgb8(W, H, every).version(14).write()));

    let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
    packed.write_all(&files[0].1).expect("gzip");
    files.push(("rle.xcfgz", packed.finish().expect("gzip")));
    files
}
