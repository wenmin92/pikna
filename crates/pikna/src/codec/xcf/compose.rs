//! 合成：把图层树从下往上叠成画布。
//!
//! 画布切成一条条横向的“条带”，各条带互不相干，交给几个线程并行合成。条带里用浮点 RGBA（不预乘）
//! 累加，最后换成 sRGB 的预乘 ARGB。图层只在需要的时候才解图块：一个条带只解和它相交的那几块，
//! 所以大画布不会先把所有图层展开成一大堆浮点像素。
//!
//! 合成的细节（各模式在哪个空间里混、怎么按透明度叠、最底下一层强制当普通模式、穿透组、蒙版）
//! 遵照 GIMP 的约定，公式见 `blend`。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;

use super::blend;
use super::color::{from_lab, tables, to_lab, Tables, Trc};
use super::doc::{Body, Doc, Node, Rect};
use super::modes::{Composite, Op, Space, Spec};
use super::pixels::{load_mask, load_patch, Patch};
use super::read::{bad, Res};
use crate::i18n::tr;

type Rgb = [f32; 3];

/// 一个条带大约多少像素：累加缓冲区与图层缓冲区各占这么多个 16 字节。
const BAND_PIXELS: usize = 1 << 19;
/// 条带最多多少行（再高，图层多的时候缓冲区太占内存）。
const MAX_BAND_ROWS: usize = 256;
/// 最多开几个线程（再多，内存带宽先成了瓶颈）。
const MAX_THREADS: usize = 8;
/// 合成量上限：所有图层与它们覆盖画布的面积（像素）之和。
/// 真实的图（一两千万像素 × 百来层）远在这个数以下；这是为了不让一份构造出来的文件算上几个钟头。
const MAX_WORK: u64 = 4_000_000_000;

/// 一个条带用的累加区域：浮点 RGBA（不预乘），颜色按 `trc` 编码。
struct Acc {
    rect: Rect,
    px: Vec<[f32; 4]>,
    trc: Trc,
}

impl Acc {
    fn new(rect: Rect, trc: Trc) -> Self {
        Self {
            rect,
            px: vec![[0.0; 4]; rect.w() * rect.h()],
            trc,
        }
    }

    fn index(&self, x: i64, y: i64) -> usize {
        (y - self.rect.y0) as usize * self.rect.w() + (x - self.rect.x0) as usize
    }

    /// 拷出 `r`（必须在本区域之内）那一块。
    fn copy_rect(&self, r: Rect) -> Acc {
        let w = r.w();
        let mut px = Vec::with_capacity(w * r.h());
        for y in r.y0..r.y1 {
            let at = self.index(r.x0, y);
            px.extend_from_slice(&self.px[at..at + w]);
        }
        Acc {
            rect: r,
            px,
            trc: self.trc,
        }
    }

    /// 穿透组的不透明度与蒙版：`r` 里的像素在“合成前”（`before`）与“合成后”（现在）之间按比例取。
    fn mix_back(&mut self, before: &Acc, opacity: f32, mask: Option<&[f32]>) {
        let r = before.rect;
        let w = r.w();
        for y in r.y0..r.y1 {
            let at = self.index(r.x0, y);
            let from = (y - r.y0) as usize * w;
            for i in 0..w {
                let t = opacity * mask.map_or(1.0, |m| m[from + i]);
                let (b, a) = (before.px[from + i], &mut self.px[at + i]);
                let alpha = b[3] + (a[3] - b[3]) * t;
                // 在预乘的空间里取（不预乘的颜色不能直接掺）
                for c in 0..3 {
                    let premult = b[c] * b[3] + (a[c] * a[3] - b[c] * b[3]) * t;
                    a[c] = if alpha > 0.0 { premult / alpha } else { a[c] };
                }
                a[3] = alpha;
            }
        }
    }
}

/// 一次合成要用的环境。
struct Env<'a> {
    doc: &'a Doc<'a>,
    /// 解图块时遇到了坏数据。
    broken: &'a AtomicBool,
}

/// 把一层（或一个组合成的结果）按模式盖到累加区域上所需要的全部信息。
struct Layer<'a> {
    patch: &'a Patch,
    mask: Option<&'a [f32]>,
    opacity: f32,
    spec: Spec,
}

/// 逐像素合成要用到的东西，按图层的模式准备一次。
struct Ctx<'a> {
    t: &'static Tables,
    acc: Trc,
    spec: &'a Spec,
    /// 合成空间。
    space: Trc,
    /// 混合空间；`None` 是 Lab。
    blend: Option<Trc>,
    /// 普通模式、联合、不用换空间：最常见的情形走快路。
    fast: bool,
}

fn trc_of(space: Space) -> Trc {
    match space {
        Space::Perceptual => Trc::Perceptual,
        Space::Linear | Space::Lab => Trc::Linear,
    }
}

impl<'a> Ctx<'a> {
    fn new(acc: Trc, spec: &'a Spec) -> Self {
        let space = trc_of(spec.space);
        Self {
            t: tables(),
            acc,
            spec,
            space,
            blend: (spec.blend != Space::Lab).then(|| trc_of(spec.blend)),
            fast: spec.op == Op::Normal && spec.composite == Composite::Union && space == acc,
        }
    }

    fn conv(&self, c: Rgb, from: Trc, to: Trc) -> Rgb {
        if from == to {
            c
        } else {
            [
                self.t.convert(c[0], from, to),
                self.t.convert(c[1], from, to),
                self.t.convert(c[2], from, to),
            ]
        }
    }

    /// 一个像素：`back` 是累加区域里已有的（原地更新），`layer` 是图层的，`pos` 是它在画布上的位置。
    fn pixel(
        &self,
        back: &mut [f32; 4],
        layer: [f32; 4],
        mask: f32,
        opacity: f32,
        pos: (i64, i64),
    ) {
        let fade = mask * opacity;
        if self.fast {
            let la = layer[3] * fade;
            if la > 0.0 {
                let ia = back[3];
                let alpha = la + (1.0 - la) * ia;
                if ia <= 0.0 {
                    *back = [layer[0], layer[1], layer[2], alpha];
                } else {
                    let ratio = la / alpha;
                    for c in 0..3 {
                        back[c] = layer[c] * ratio + back[c] * (1.0 - ratio);
                    }
                    back[3] = alpha;
                }
            }
            return;
        }
        let mut i = [back[0], back[1], back[2]];
        let mut l = [layer[0], layer[1], layer[2]];
        if self.space != self.acc {
            i = self.conv(i, self.acc, self.space);
            l = self.conv(l, self.acc, self.space);
        }
        let (mut out, alpha) = self.mix(i, back[3], l, layer[3], fade, pos);
        if self.space != self.acc {
            out = self.conv(out, self.space, self.acc);
        }
        *back = [out[0], out[1], out[2], alpha];
    }

    /// 在合成空间里把图层的颜色按模式混进背景：返回新的颜色与 alpha。`fade` 是不透明度乘蒙版。
    fn mix(&self, i: Rgb, ia: f32, l: Rgb, la: f32, fade: f32, pos: (i64, i64)) -> (Rgb, f32) {
        let kind = self.spec.composite;
        match self.spec.op {
            Op::Dissolve => dissolve(kind, i, ia, l, la, fade, pos),
            // 普通模式：混合出来的颜色就是图层的颜色
            Op::Normal => composite(kind, i, ia, l, la, l, fade),
            Op::Erase => erase(kind, i, ia, l, la, fade),
            Op::Merge => merge(kind, i, ia, l, la, fade),
            Op::Split => split(kind, i, ia, l, la, fade),
            Op::ColorErase => {
                // 混出来的是“剩下的颜色与不透明度”，只在两边都有内容的地方用得上
                let comp = if ia > 0.0 && la > 0.0 && fade > 0.0 {
                    self.in_blend_space(i, l, blend::color_erase)
                } else {
                    ([0.0; 3], 0.0)
                };
                composite_subtractive(kind, i, ia, l, la, comp, fade)
            }
            op if self.spec.legacy => legacy(op, i, ia, l, la, fade),
            op => {
                // 混合出的颜色只在两边都有内容的地方用得上，别的地方省掉
                let comp = if ia > 0.0 && la > 0.0 && fade > 0.0 {
                    self.blend(op, i, l)
                } else {
                    l
                };
                composite(kind, i, ia, l, la, comp, fade)
            }
        }
    }

    /// 在混合空间里算混合；背景与图层进来、结果出去都是合成空间的值。
    fn blend(&self, op: Op, i: Rgb, l: Rgb) -> Rgb {
        self.in_blend_space(i, l, |i, l| (blend::blend(op, i, l), ()))
            .0
    }

    /// 把背景与图层换到混合空间里交给 `f`，结果的颜色再换回合成空间；`f` 另外给的东西原样带出来。
    fn in_blend_space<T>(&self, i: Rgb, l: Rgb, f: impl Fn(Rgb, Rgb) -> (Rgb, T)) -> (Rgb, T) {
        match self.blend {
            Some(b) if b == self.space => f(i, l),
            Some(b) => {
                let (comp, extra) = f(self.conv(i, self.space, b), self.conv(l, self.space, b));
                (self.conv(comp, b, self.space), extra)
            }
            None => {
                let lab = |c: Rgb| to_lab(self.conv(c, self.space, Trc::Linear));
                let (comp, extra) = f(lab(i), lab(l));
                (self.conv(from_lab(comp), Trc::Linear, self.space), extra)
            }
        }
    }
}

fn lerp3(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// 按图层的合成方式把“混合后的颜色” `comp` 与背景 `i`、图层 `l` 合起来
/// （GIMP 的 `gimp_operation_layer_mode_composite_*` 里非减法的四种；`comp` 的 alpha 就是图层的 alpha）。
/// `fade` 是不透明度乘蒙版。
fn composite(
    kind: Composite,
    i: Rgb,
    ia: f32,
    l: Rgb,
    la: f32,
    comp: Rgb,
    fade: f32,
) -> (Rgb, f32) {
    match kind {
        Composite::Union => {
            let layer_alpha = la * fade;
            let alpha = layer_alpha + (1.0 - layer_alpha) * ia;
            if layer_alpha == 0.0 || alpha == 0.0 {
                (i, alpha)
            } else if ia == 0.0 {
                (l, alpha)
            } else {
                let ratio = layer_alpha / alpha;
                let mut out = [0.0; 3];
                for b in 0..3 {
                    out[b] = ratio * (ia * (comp[b] - l[b]) + l[b] - i[b]) + i[b];
                }
                (out, alpha)
            }
        }
        Composite::ClipToBackdrop => {
            let layer_alpha = la * fade;
            if ia == 0.0 || layer_alpha == 0.0 {
                (i, ia)
            } else {
                (lerp3(i, comp, layer_alpha), ia)
            }
        }
        Composite::ClipToLayer => {
            let layer_alpha = la * fade;
            if layer_alpha == 0.0 {
                (i, layer_alpha)
            } else if ia == 0.0 {
                (l, layer_alpha)
            } else {
                (lerp3(l, comp, ia), layer_alpha)
            }
        }
        Composite::Intersection => {
            let alpha = ia * la * fade;
            (if alpha == 0.0 { i } else { comp }, alpha)
        }
    }
}

/// 减法类模式（颜色擦除）的合成：GIMP 的 `gimp_operation_layer_mode_composite_*_sub` 四种。
/// `comp` 是混出来的（颜色，剩下的不透明度），后者是相对重叠部分原来的比例，1 表示什么也没扣。
fn composite_subtractive(
    kind: Composite,
    i: Rgb,
    ia: f32,
    l: Rgb,
    la: f32,
    comp: (Rgb, f32),
    fade: f32,
) -> (Rgb, f32) {
    let (color, kept) = comp;
    let layer_alpha = la * fade;
    // 比值的分母要是 0（颜色擦除把整块都擦净了），这一项没有贡献
    let ratio = |top: f32, bottom: f32| if bottom > 0.0 { top / bottom } else { 0.0 };
    match kind {
        Composite::Union => {
            let alpha = ia + layer_alpha - (2.0 - kept) * ia * layer_alpha;
            if layer_alpha == 0.0 || alpha == 0.0 {
                (i, alpha)
            } else if ia == 0.0 {
                (l, alpha)
            } else {
                let back = ia / alpha;
                let coeff = 1.0 / ia - 1.0;
                let mut out = [0.0; 3];
                for b in 0..3 {
                    out[b] = back * (layer_alpha * (kept * color[b] + coeff * l[b] - i[b]) + i[b]);
                }
                (out, alpha)
            }
        }
        Composite::ClipToBackdrop => {
            let comp_alpha = kept * layer_alpha;
            let alpha = 1.0 - layer_alpha + comp_alpha;
            let out = if ia == 0.0 || comp_alpha == 0.0 {
                i
            } else {
                lerp3(i, color, ratio(comp_alpha, alpha))
            };
            (out, alpha * ia)
        }
        Composite::ClipToLayer => {
            let comp_alpha = kept * ia;
            let alpha = 1.0 - ia + comp_alpha;
            let out = if layer_alpha == 0.0 {
                i
            } else if ia == 0.0 {
                l
            } else {
                lerp3(l, color, ratio(comp_alpha, alpha))
            };
            (out, alpha * layer_alpha)
        }
        Composite::Intersection => {
            let alpha = ia * la * kept * fade;
            (if alpha == 0.0 { i } else { color }, alpha)
        }
    }
}

/// 擦除：图层的不透明度从背景的不透明度里扣掉，颜色不混。
fn erase(kind: Composite, i: Rgb, ia: f32, l: Rgb, la: f32, fade: f32) -> (Rgb, f32) {
    let layer_alpha = la * fade;
    match kind {
        Composite::Union => {
            let alpha = ia + layer_alpha - 2.0 * ia * layer_alpha;
            if alpha != 0.0 {
                (lerp3(i, l, (1.0 - ia) * layer_alpha / alpha), alpha)
            } else {
                (i, alpha)
            }
        }
        Composite::ClipToBackdrop => (i, (1.0 - layer_alpha) * ia),
        Composite::ClipToLayer => {
            let alpha = (1.0 - ia) * layer_alpha;
            (if alpha == 0.0 { i } else { l }, alpha)
        }
        Composite::Intersection => (i, 0.0),
    }
}

/// 合并：图层顶替背景，不透明度不叠加（两者加起来最多是 1）。
fn merge(kind: Composite, i: Rgb, ia: f32, l: Rgb, la: f32, fade: f32) -> (Rgb, f32) {
    let layer_alpha = la * fade;
    match kind {
        Composite::Union => {
            let alpha = ia.min(1.0 - layer_alpha) + layer_alpha;
            if alpha != 0.0 {
                (lerp3(i, l, layer_alpha / alpha), alpha)
            } else {
                (i, alpha)
            }
        }
        Composite::ClipToBackdrop => {
            let over = layer_alpha - (1.0 - ia);
            if over > 0.0 {
                (lerp3(i, l, over / ia), ia)
            } else {
                (i, ia)
            }
        }
        Composite::ClipToLayer => (if layer_alpha != 0.0 { l } else { i }, layer_alpha),
        Composite::Intersection => {
            let alpha = (layer_alpha - (1.0 - ia)).max(0.0);
            (if alpha != 0.0 { l } else { i }, alpha)
        }
    }
}

/// 拆分：背景与图层的不透明度相减，谁的多就留谁的颜色。
fn split(kind: Composite, i: Rgb, ia: f32, l: Rgb, la: f32, fade: f32) -> (Rgb, f32) {
    let layer_alpha = la * fade;
    match kind {
        Composite::Union => {
            if layer_alpha <= ia {
                (i, ia - layer_alpha)
            } else {
                (l, layer_alpha - ia)
            }
        }
        Composite::ClipToBackdrop => (i, (ia - layer_alpha).max(0.0)),
        Composite::ClipToLayer => {
            let alpha = (layer_alpha - ia).max(0.0);
            (if alpha != 0.0 { l } else { i }, alpha)
        }
        Composite::Intersection => (i, 0.0),
    }
}

/// 溶解：按图层的不透明度，随机让一部分像素完全不透明、其余完全透明。
/// GIMP 用的是一张固定的随机表，这里的点阵与它不一样，但疏密一样。
fn dissolve(
    kind: Composite,
    i: Rgb,
    ia: f32,
    l: Rgb,
    la: f32,
    fade: f32,
    pos: (i64, i64),
) -> (Rgb, f32) {
    let value = la * fade * 255.0;
    if noise(pos.0, pos.1) as f32 >= value {
        let alpha = if matches!(kind, Composite::Union | Composite::ClipToBackdrop) {
            ia
        } else {
            0.0
        };
        (i, alpha)
    } else {
        let alpha = if matches!(kind, Composite::Union | Composite::ClipToLayer) {
            1.0
        } else {
            ia
        };
        (l, alpha)
    }
}

/// 位置 → 0..=254 的伪随机数。
fn noise(x: i64, y: i64) -> u32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    ((h >> 8) % 255) as u32
}

/// 老模式的合成：只在背景与图层都有内容的地方起作用，结果的 alpha 不变。
fn legacy(op: Op, i: Rgb, ia: f32, l: Rgb, la: f32, fade: f32) -> (Rgb, f32) {
    let comp_alpha = ia.min(la) * fade;
    let alpha = ia + (1.0 - ia) * comp_alpha;
    if comp_alpha != 0.0 && alpha != 0.0 {
        (lerp3(i, blend::legacy(op, i, l), comp_alpha / alpha), ia)
    } else {
        (i, ia)
    }
}

/// 合成方式会把图层范围以外的背景抹掉吗。
fn erases(spec: &Spec) -> bool {
    matches!(
        spec.composite,
        Composite::ClipToLayer | Composite::Intersection
    )
}

/// 把图层盖到累加区域上。
fn compose(acc: &mut Acc, layer: &Layer) {
    let rect = layer.patch.rect;
    let ctx = Ctx::new(acc.trc, &layer.spec);
    let width = rect.w();
    if !rect.is_empty() {
        for y in rect.y0..rect.y1 {
            let at = acc.index(rect.x0, y);
            let from = (y - rect.y0) as usize * width;
            let backs = &mut acc.px[at..at + width];
            for (i, back) in backs.iter_mut().enumerate() {
                let mask = layer.mask.map_or(1.0, |m| m[from + i]);
                let pos = (rect.x0 + i as i64, y);
                ctx.pixel(back, layer.patch.px[from + i], mask, layer.opacity, pos);
            }
        }
    }
    if erases(&layer.spec) {
        // 图层以外的地方没有图层的内容，这两种方式下背景也跟着没了
        let whole = acc.rect;
        for y in whole.y0..whole.y1 {
            let inside_rows = (rect.y0..rect.y1).contains(&y);
            let row = acc.index(whole.x0, y);
            for x in whole.x0..whole.x1 {
                if !(inside_rows && (rect.x0..rect.x1).contains(&x)) {
                    acc.px[row + (x - whole.x0) as usize][3] = 0.0;
                }
            }
        }
    }
}

/// 把一个图层（或组）盖上去。
fn draw(env: &Env, node: &Node, acc: &mut Acc, is_bottom: bool) {
    // 最底下的一层下面没有东西可混：按普通模式盖
    let spec = if is_bottom {
        node.spec.bottom()
    } else {
        node.spec
    };
    let rect = node.bounds.intersect(&acc.rect);
    match &node.body {
        Body::Layer(None) => {}
        Body::Layer(Some(tiles)) => {
            if rect.is_empty() && !erases(&spec) {
                return;
            }
            let patch = load_patch(
                env.doc,
                tiles,
                (node.bounds.x0, node.bounds.y0),
                node.alpha,
                rect,
                env.broken,
            );
            let mask = node
                .mask
                .as_ref()
                .map(|m| load_mask(env.doc, &m.tiles, (m.x, m.y), rect, env.broken));
            let layer = Layer {
                patch: &patch,
                mask: mask.as_deref(),
                opacity: node.opacity,
                spec,
            };
            compose(acc, &layer);
        }
        Body::Group(children) => {
            if rect.is_empty() {
                return;
            }
            if spec.pass_through {
                pass_through(env, node, children, acc, rect, is_bottom);
            } else {
                // 组先在自己的缓冲区里合成（下面是空的），结果再当成一个图层盖上去
                let mut sub = Acc::new(rect, acc.trc);
                stack(env, children, &mut sub, true);
                let patch = Patch { rect, px: sub.px };
                let mask = node
                    .mask
                    .as_ref()
                    .map(|m| load_mask(env.doc, &m.tiles, (m.x, m.y), rect, env.broken));
                let layer = Layer {
                    patch: &patch,
                    mask: mask.as_deref(),
                    opacity: node.opacity,
                    spec,
                };
                compose(acc, &layer);
            }
        }
    }
}

/// 穿透组：组里的图层直接叠在组下面的内容上；组的不透明度与蒙版决定“叠过之后”占多少。
fn pass_through(
    env: &Env,
    node: &Node,
    children: &[Node],
    acc: &mut Acc,
    rect: Rect,
    is_bottom: bool,
) {
    if node.opacity >= 1.0 && node.mask.is_none() {
        stack(env, children, acc, is_bottom);
        return;
    }
    let before = acc.copy_rect(rect);
    stack(env, children, acc, is_bottom);
    let mask = node
        .mask
        .as_ref()
        .map(|m| load_mask(env.doc, &m.tiles, (m.x, m.y), rect, env.broken));
    acc.mix_back(&before, node.opacity, mask.as_deref());
}

/// 一摞图层（最上面的在前）从下往上盖。`backdrop_empty`：这一摞下面没有别的东西。
fn stack(env: &Env, nodes: &[Node], acc: &mut Acc, backdrop_empty: bool) {
    let mut bottom = backdrop_empty;
    for node in nodes.iter().rev().filter(|n| n.visible) {
        draw(env, node, acc, std::mem::take(&mut bottom));
    }
}

/// 有没有可见的图层碰到这块区域。
fn touches(nodes: &[Node], rect: &Rect) -> bool {
    nodes
        .iter()
        .any(|n| n.visible && !n.bounds.intersect(rect).is_empty())
}

/// 累加区域 → 预乘的 sRGB ARGB。有不是完全不透明的像素返回 `true`。
fn finish(acc: &Acc, out: &mut [u32]) -> bool {
    let t = tables();
    let linear = acc.trc == Trc::Linear;
    let channel = |v: f32| -> u32 {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let v = if linear { t.encode(v) } else { v };
        (v * 255.0 + 0.5) as u32
    };
    let mut translucent = false;
    for (o, p) in out.iter_mut().zip(&acc.px) {
        let a = if p[3].is_finite() {
            p[3].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a8 = (a * 255.0 + 0.5) as u32;
        if a8 == 0 {
            *o = 0;
            translucent = true;
            continue;
        }
        let (r, g, b) = (channel(p[0]), channel(p[1]), channel(p[2]));
        if a8 == 255 {
            *o = 0xff00_0000 | (r << 16) | (g << 8) | b;
        } else {
            translucent = true;
            let premult = |c: u32| (c * a8 + 127) / 255;
            *o = (a8 << 24) | (premult(r) << 16) | (premult(g) << 8) | premult(b);
        }
    }
    translucent
}

/// 合成一个条带；返回里面有没有不透明的以外的像素。
fn render_band(env: &Env, y0: usize, rows: usize, out: &mut [u32]) -> bool {
    let doc = env.doc;
    let rect = Rect::new(0, y0 as i64, doc.w, rows);
    // 没有图层碰到：保持全透明
    if !touches(&doc.roots, &rect) {
        return true;
    }
    let mut acc = Acc::new(rect, doc.target);
    stack(env, &doc.roots, &mut acc, true);
    finish(&acc, out)
}

fn band_rows(width: usize) -> usize {
    (BAND_PIXELS / width.max(1)).clamp(1, MAX_BAND_ROWS)
}

/// 合成工作量：每个可见图层覆盖画布的像素数之和（组算两遍，一遍合成一遍盖上去）。
fn work_of(nodes: &[Node], canvas: &Rect) -> u64 {
    nodes
        .iter()
        .filter(|n| n.visible)
        .map(|n| {
            let area = {
                let r = n.bounds.intersect(canvas);
                r.w() as u64 * r.h() as u64
            };
            match &n.body {
                Body::Layer(_) => area,
                Body::Group(children) => 2 * area + work_of(children, canvas),
            }
        })
        .sum()
}

/// 合成整个画布：预乘 ARGB 的像素、是否整幅不透明、解图块时有没有遇到坏数据。
pub(super) fn render(doc: &Doc) -> Res<(Vec<u32>, bool, bool)> {
    let canvas = Rect::new(0, 0, doc.w, doc.h);
    if work_of(&doc.roots, &canvas) > MAX_WORK {
        return Err(bad(tr("图层太多太大，合成量超出上限")));
    }
    let width = doc.w;
    let rows = band_rows(width);
    let mut out = vec![0u32; width * doc.h];
    let bands = doc.h.div_ceil(rows);
    let translucent = AtomicBool::new(false);
    let broken = AtomicBool::new(false);
    {
        // 条带的队列借着 `out`，用完就放手，下面才能把 `out` 交出去
        let queue = Mutex::new(out.chunks_mut(width * rows).enumerate());
        let env = Env {
            doc,
            broken: &broken,
        };
        let threads = thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, MAX_THREADS)
            .min(bands);
        thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| loop {
                    let next = match queue.lock() {
                        Ok(mut guard) => guard.next(),
                        Err(_) => None,
                    };
                    let Some((i, chunk)) = next else { break };
                    let n = chunk.len() / width;
                    if render_band(&env, i * rows, n, chunk) {
                        translucent.store(true, Ordering::Relaxed);
                    }
                });
            }
        });
    }
    Ok((
        out,
        !translucent.load(Ordering::Relaxed),
        broken.load(Ordering::Relaxed),
    ))
}
