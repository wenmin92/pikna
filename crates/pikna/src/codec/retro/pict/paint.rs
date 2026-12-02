//! 第二遍：把第一遍记下的各幅位图解开，摆到画布上，给出解码的结果。

use super::*;

// ---------- 第二遍：解像素，摆到画布上 ----------

/// 一幅图的像素，一行一行地给；要的行号只增不减。
pub(super) trait RowSource {
    fn row(&mut self, y: usize) -> Result<&[u32], Error>;
}

/// 逐行解 [`Run`] 里的像素数据。
struct PixelRows<'a> {
    run: &'a Run<'a>,
    at: usize,
    /// 下一个要解的行号。
    next: usize,
    /// 打包的行解开后的字节。
    bytes: Vec<u8>,
    /// 最近解出的一行像素。
    pixels: Vec<u32>,
}

impl<'a> PixelRows<'a> {
    fn new(run: &'a Run<'a>) -> Self {
        Self {
            run,
            at: 0,
            next: 0,
            bytes: Vec::new(),
            pixels: Vec::with_capacity(run.layout.width),
        }
    }

    fn decode_next(&mut self) -> Result<(), Error> {
        let run = self.run;
        let (layout, data) = (&run.layout, run.data);
        let bytes: &[u8] = if layout.pack == Pack::Raw {
            let row = data
                .get(self.at..self.at + layout.stored)
                .ok_or_else(|| truncated(NAME))?;
            self.at += layout.stored;
            &row[..layout.need]
        } else {
            let (prefix, n) = count_at(data, self.at, layout.wide_count)?;
            let packed = data
                .get(self.at + prefix..self.at + prefix + n)
                .ok_or_else(|| truncated(NAME))?;
            self.at += prefix + n;
            let unit = if layout.pack == Pack::Words { 2 } else { 1 };
            unpack_bits(packed, unit, layout.need, &mut self.bytes);
            &self.bytes
        };
        convert_row(layout, &run.palette, bytes, &mut self.pixels);
        self.next += 1;
        Ok(())
    }
}

impl RowSource for PixelRows<'_> {
    fn row(&mut self, y: usize) -> Result<&[u32], Error> {
        if y >= self.run.layout.rows {
            return Err(bad(NAME, tr("要的行超出了位图")));
        }
        while self.next <= y {
            self.decode_next()?;
        }
        Ok(&self.pixels)
    }
}

/// 已经解好的整幅图（QuickTime 的 JPEG、PNG）。
pub(super) struct BitmapRows(pub(super) Bitmap);

impl RowSource for BitmapRows {
    fn row(&mut self, y: usize) -> Result<&[u32], Error> {
        let w = self.0.w;
        self.0
            .px
            .get(y * w..(y + 1) * w)
            .ok_or_else(|| bad(NAME, tr("要的行超出了位图")))
    }
}

/// 解 QuickTime 压缩图。
fn decode_quick(quick: &Quick<'_>) -> Result<Bitmap, Error> {
    match &quick.codec {
        b"jpeg" => Ok(jpeg::decode_unrotated(quick.data)?.bmp),
        b"png " => png::decode(quick.data)?
            .frames
            .into_iter()
            .next()
            .map(|frame| frame.bmp)
            .ok_or_else(|| bad(NAME, tr("QuickTime 里的 PNG 没有图像"))),
        other => Err(bad(
            NAME,
            tr_fmt!(
                "里面的 QuickTime 图像用「{}」压缩，只认 JPEG 与 PNG",
                String::from_utf8_lossy(other).trim()
            ),
        )),
    }
}

/// 把预乘的 `src` 盖到 `dst` 上；返回这个像素是不是半透明（或全透明）。
pub(super) fn over(dst: &mut u32, src: u32) -> bool {
    let alpha = src >> 24;
    if alpha == 0xFF {
        *dst = src;
        return false;
    }
    if alpha != 0 {
        let keep = 255 - alpha;
        let old = *dst;
        let mix = |shift: u32| {
            let s = src >> shift & 0xFF;
            let d = old >> shift & 0xFF;
            (s + (d * keep + 127) / 255).min(255) << shift
        };
        *dst = mix(24) | mix(16) | mix(8) | mix(0);
    }
    true
}

pub(super) struct Canvas {
    /// 边框里的画布范围（图片坐标）。
    frame: Rect,
    w: usize,
    h: usize,
    /// 预乘的 ARGB；0 是还没画过的地方。
    pub(super) px: Vec<u32>,
    /// 画过半透明的像素。
    translucent: bool,
    /// 还能画多少个像素。
    pub(super) budget: u64,
}

impl Canvas {
    pub(super) fn new(frame: Rect, w: usize, h: usize) -> Self {
        Self {
            frame,
            w,
            h,
            px: vec![0; w * h],
            translucent: false,
            budget: PAINT_BUDGET,
        }
    }

    /// 图片坐标换成画布上的列（`horizontal`）或行；坐标相对边框，按画布比边框大的倍数放大，向下取整。
    fn map(&self, v: i32, horizontal: bool) -> i64 {
        let (origin, span, extent) = if horizontal {
            (self.frame.left, self.frame.width(), self.w)
        } else {
            (self.frame.top, self.frame.height(), self.h)
        };
        (i64::from(v) - i64::from(origin)) * extent as i64 / span as i64
    }

    /// 把 `source` 里 `crop` 那一块（最近邻缩放）铺到 `dst` 上。超出预算返回 `Ok(false)`，什么也没画。
    pub(super) fn paint(
        &mut self,
        dst: Rect,
        crop: Rect,
        source: &mut impl RowSource,
    ) -> Result<bool, Error> {
        let (x0, x1) = (self.map(dst.left, true), self.map(dst.right, true));
        let (y0, y1) = (self.map(dst.top, false), self.map(dst.bottom, false));
        if x1 <= x0 || y1 <= y0 {
            return Ok(true);
        }
        let (from_x, to_x) = (x0.max(0), x1.min(self.w as i64));
        let (from_y, to_y) = (y0.max(0), y1.min(self.h as i64));
        if to_x <= from_x || to_y <= from_y {
            return Ok(true);
        }
        let area = (to_x - from_x) as u64 * (to_y - from_y) as u64;
        if area > self.budget {
            return Ok(false);
        }
        self.budget -= area;
        let (src_w, src_h) = (crop.width() as i64, crop.height() as i64);
        let columns: Vec<usize> = (from_x..to_x)
            .map(|x| (i64::from(crop.left) + (x - x0) * src_w / (x1 - x0)) as usize)
            .collect();
        for y in from_y..to_y {
            let sy = i64::from(crop.top) + (y - y0) * src_h / (y1 - y0);
            let row = source.row(sy as usize)?;
            let line = &mut self.px[y as usize * self.w..][..self.w];
            for (d, &sx) in line[from_x as usize..to_x as usize]
                .iter_mut()
                .zip(&columns)
            {
                self.translucent |= over(d, row[sx]);
            }
        }
        Ok(true)
    }
}

/// 一比几：画布比边框大多少倍。
#[derive(Clone, Copy)]
struct Ratio {
    num: u64,
    den: u64,
}

impl Ratio {
    const ONE: Self = Self { num: 1, den: 1 };

    /// 两个比里大的那个。
    fn max(self, num: usize, den: usize) -> Self {
        let (num, den) = (num as u64, den.max(1) as u64);
        if num * self.den > self.num * den {
            Self { num, den }
        } else {
            self
        }
    }

    /// `n` 乘上这个比，向上取整。
    fn scale(self, n: usize) -> usize {
        (n as u64 * self.num).div_ceil(self.den) as usize
    }
}

/// 没有位图可画时的错误。
fn nothing_to_show(vector: bool, problem: Option<Error>) -> Error {
    if let Some(e) = problem {
        return e;
    }
    if vector {
        bad(
            NAME,
            tr("里面只有线、形状、文字这些矢量绘图指令，没有位图，Pikna 画不出来"),
        )
    } else {
        bad(NAME, tr("里面没有位图"))
    }
}

fn render(layout: Layout<'_>) -> Result<Decoded, Error> {
    let Layout {
        frame,
        items,
        vector,
        problem,
    } = layout;
    let placed = || items.iter().filter(|item| !item.dst().is_empty());
    let Some(union) = placed().map(Item::dst).reduce(Rect::union) else {
        return Err(nothing_to_show(vector, problem));
    };
    // 边框与位图合起来是画布；边框比位图占的地方大 64 倍以上多半是写错了，不要
    let area = if frame.is_empty() || frame.area() > 64 * union.area() {
        union
    } else {
        frame.union(union)
    };
    // 位图的像素比目的矩形多多少，画布就放大多少，免得把位图缩小
    let (mut across, mut down) = (Ratio::ONE, Ratio::ONE);
    for item in placed() {
        let (w, h) = item.source_size();
        across = across.max(w, item.dst().width());
        down = down.max(h, item.dst().height());
    }
    let (w, h) = (across.scale(area.width()), down.scale(area.height()));
    check_size(w, h)?;
    let mut canvas = Canvas::new(area, w, h);

    let mut notes = Vec::new();
    let mut painted = 0;
    let mut first_failure = None;
    for item in placed() {
        let done = match item {
            Item::Pixels(run) => canvas.paint(run.dst, run.crop, &mut PixelRows::new(run)),
            Item::Quick(quick) => match decode_quick(quick) {
                Ok(bmp) => {
                    let crop = Rect {
                        top: 0,
                        left: 0,
                        bottom: i32::try_from(bmp.h).unwrap_or(i32::MAX),
                        right: i32::try_from(bmp.w).unwrap_or(i32::MAX),
                    };
                    canvas.paint(quick.dst, crop, &mut BitmapRows(bmp))
                }
                Err(e) => {
                    first_failure.get_or_insert(e);
                    continue;
                }
            },
        };
        if done? {
            painted += 1;
        } else {
            notes.push(tr("位图太多，画不过来，后面的没有画").to_owned());
            break;
        }
    }
    if painted == 0 {
        return Err(first_failure.unwrap_or_else(|| nothing_to_show(vector, problem)));
    }
    if vector {
        notes.insert(
            0,
            tr("里面还有线、形状、文字这些矢量绘图指令，Pikna 不画，只显示了其中的位图").to_owned(),
        );
    }
    if let Some(e) = first_failure {
        notes.push(tr_fmt!("有的位图没画出来（{}）", e.reason()));
    }
    if let Some(e) = problem {
        notes.push(tr_fmt!(
            "文件读到一半出了问题（{}），只显示了读得出来的部分",
            e.reason()
        ));
    }

    // 没画到的地方：带 Alpha 的图留着透明，别的是白纸
    let Canvas {
        mut px,
        w,
        h,
        translucent,
        ..
    } = canvas;
    if !translucent {
        for p in px.iter_mut().filter(|p| **p == 0) {
            *p = WHITE;
        }
    }
    let opaque = px.iter().all(|p| p >> 24 == 0xFF);
    let mut decoded = Decoded::still(NAME, Bitmap::from_argb(w, h, px, opaque));
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    Ok(decoded)
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    // 能走到这里，说明认文件时通过了；第一版靠扩展名才认得出，这里就当有扩展名
    let (origin, v2) = locate(data, true).ok_or_else(|| bad(NAME, tr("不是 PICT 文件")))?;
    render(scan(data, origin, v2))
}
