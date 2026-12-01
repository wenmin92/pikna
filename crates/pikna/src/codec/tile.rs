//! 矢量图的“瓦片”：按当前的缩放比，只把眼前看得见的一块重新栅格化。
//!
//! SVG、PDF 这样的矢量内容没有原始像素：打开时按一个固定的尺寸渲出一张位图（见各格式的 `MIN_EDGE`、
//! `MAX_EDGE`），缩放着看、放大超过这张位图的分辨率时就糊了。矢量的好处恰恰是放多大都清楚，
//! 所以放大之后（以及平时按屏幕像素），要按当前的缩放比再渲一次——不是整张（放大 32 倍的整张画不下），
//! 只渲窗口里露出来的那一块，大小与窗口相当，放多大都是这么多像素。
//!
//! 渲染仍在另一个进程里做（见 [`super::isolated`]），所以这里不改它的协议：瓦片是另一种“活”
//! （`svg-tile`、`pdf-tile`），输入里先是 [`Tile`] 的 [`HEAD`] 个字节，后面才是文件内容。
//!
//! 没有 `isolated` 特性（SVG、PDF、图元文件都没编进来）时没有任何矢量内容，[`Vector`] 是个空类型，
//! 只为让别处的 `Option<Vector>` 照常写。

use pikna_raster::Bitmap;
#[cfg(feature = "isolated")]
use std::sync::Arc;

#[cfg(feature = "isolated")]
use super::isolated::{self, Failure, Rendered};
#[cfg(any(any(feature = "svg", feature = "pdf"), feature = "isolated"))]
use crate::i18n::tr;
#[cfg(feature = "isolated")]
use crate::i18n::tr_fmt;

/// 能再次渲染的矢量内容：保存着文件内容，视图变了就据此补渲清晰的一块。
///
/// 只有 SVG 与 PDF（含 AI）有。内容太大（见 [`KEEP_MAX`]）的不留，那样就只有打开时那一张位图。
#[cfg(feature = "isolated")]
#[derive(Clone)]
pub struct Vector {
    /// 用哪种瓦片的活（`svg-tile`、`pdf-tile`）。
    job: &'static str,
    /// 渲的是第几页（从 0 数起；SVG 只有一页）。
    page: usize,
    data: Arc<Vec<u8>>,
}

/// 没有渲染进程就没有矢量内容：空类型，值造不出来。
#[cfg(not(feature = "isolated"))]
#[derive(Clone)]
pub enum Vector {}

/// 文件内容超过这么多字节的，不留着供再次渲染（内存里要多占一份）。
#[cfg(any(feature = "svg", feature = "pdf"))]
const KEEP_MAX: usize = 64 << 20;
/// 一块瓦片最多多少像素（约 1677 万，RGBA 是 64 MiB）；窗口再大，也只渲到这么大。
const MAX_PIXELS: u64 = 1 << 24;
/// 一块瓦片的边长上限：渲染库的画布边长是 16 位的。
const MAX_EDGE: u64 = 16384;

#[cfg(feature = "isolated")]
impl Vector {
    /// 给 `job` 渲 `page` 页的内容留一份；太大就不留。
    #[cfg(any(feature = "svg", feature = "pdf"))]
    pub(super) fn keep(job: &'static str, page: usize, data: &[u8]) -> Option<Vector> {
        (data.len() <= KEEP_MAX).then(|| Vector {
            job,
            page,
            data: Arc::new(data.to_vec()),
        })
    }

    /// 留着的文件内容有多大（内存记账用）。
    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    /// 渲一块瓦片。在另一个进程里做，所以会花几十毫秒起进程；没人要了（见 [`crate::cancel`]）就中途收手。
    pub fn render(&self, tile: &Tile) -> Result<Bitmap, String> {
        tile.check()?;
        let input = tile.encode(&self.data);
        match isolated::run(self.job, self.page, &input) {
            Ok(rendered) => bitmap(tile, rendered),
            Err(Failure::Failed(why) | Failure::NoHelper(why)) => Err(why),
        }
    }
}

#[cfg(not(feature = "isolated"))]
impl Vector {
    pub fn bytes(&self) -> usize {
        match *self {}
    }

    pub fn render(&self, _tile: &Tile) -> Result<Bitmap, String> {
        match *self {}
    }
}

/// 回复的尺寸得和要的一样：对不上说明渲染进程不对劲。
#[cfg(feature = "isolated")]
fn bitmap(tile: &Tile, rendered: Rendered) -> Result<Bitmap, String> {
    if rendered.width != tile.w as usize || rendered.height != tile.h as usize {
        return Err(tr("渲染进程回的瓦片尺寸不对").into());
    }
    Ok(Bitmap::from_premul_rgba8(
        rendered.width,
        rendered.height,
        &rendered.rgba,
    ))
}

/// 一块瓦片：把整页（按打开时那张位图的尺寸算，一个像素叫“基准像素”）放大 `zoom` 倍，
/// 放在瓦片里 (`ox`, `oy`) 的位置，渲瓦片那么大的一块。
///
/// 位置用小数：视图缩放时锚点落在小数像素上，边缘与细线是否清晰取决于它对不对得上。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    /// 一个基准像素渲成多少屏幕像素，即视图的缩放倍数。
    pub zoom: f64,
    /// 整页的左上角在瓦片里的位置（像素，可为负：瓦片是页面中间的一块）。
    pub ox: f64,
    pub oy: f64,
    /// 瓦片的像素尺寸。
    pub w: u32,
    pub h: u32,
}

/// [`Tile`] 编码后的字节数：三个 `f64`，两个 `u32`。
#[cfg(feature = "isolated")]
const HEAD: usize = 8 * 3 + 4 * 2;

impl Tile {
    /// 瓦片 + 文件内容 → 渲染进程的输入。
    #[cfg(feature = "isolated")]
    pub(super) fn encode(&self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEAD + data.len());
        for v in [self.zoom, self.ox, self.oy] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.w.to_le_bytes());
        out.extend_from_slice(&self.h.to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    /// 渲染进程的输入 → 瓦片与文件内容；瓦片不合理（尺寸、倍数不对）当场拒绝。
    #[cfg(any(feature = "svg", feature = "pdf"))]
    pub(super) fn split(input: &[u8]) -> Result<(Tile, &[u8]), String> {
        let head = input.get(..HEAD).ok_or(tr("收到的数据缺了瓦片的说明"))?;
        let f = |at: usize| f64::from_le_bytes(head[at..at + 8].try_into().expect("8 字节"));
        let u = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().expect("4 字节"));
        let tile = Tile {
            zoom: f(0),
            ox: f(8),
            oy: f(16),
            w: u(24),
            h: u(28),
        };
        tile.check()?;
        Ok((tile, &input[HEAD..]))
    }

    /// 这个尺寸的瓦片渲不渲得了：要有、边长与像素数都不超上限。
    pub fn fits(w: u64, h: u64) -> bool {
        w > 0 && h > 0 && w <= MAX_EDGE && h <= MAX_EDGE && w * h <= MAX_PIXELS
    }

    /// 瓦片合不合理：尺寸渲得了，数都是有限的，倍数是正的。
    #[cfg(feature = "isolated")]
    pub fn check(&self) -> Result<(), String> {
        if !(self.zoom.is_finite() && self.ox.is_finite() && self.oy.is_finite())
            || self.zoom <= 0.0
        {
            return Err(tr("瓦片的倍数或位置不对").into());
        }
        if !Tile::fits(u64::from(self.w), u64::from(self.h)) {
            return Err(tr_fmt!("瓦片的尺寸 {w}×{h} 不合理", w = self.w, h = self.h));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "isolated")]
    fn tile() -> Tile {
        Tile {
            zoom: 3.5,
            ox: -120.25,
            oy: 40.5,
            w: 640,
            h: 480,
        }
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    #[test]
    fn a_tile_survives_the_trip_to_the_helper_and_the_file_follows_it() {
        let input = tile().encode(b"<svg/>");
        assert_eq!(input.len(), HEAD + 6);
        let (back, data) = Tile::split(&input).unwrap();
        assert_eq!(back, tile());
        assert_eq!(data, b"<svg/>");
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    #[test]
    fn an_input_too_short_for_the_description_is_refused() {
        assert!(Tile::split(&[0; HEAD - 1]).is_err());
        assert!(Tile::split(&[]).is_err());
    }

    #[cfg(feature = "isolated")]
    #[test]
    fn nonsense_tiles_are_refused_before_any_memory_is_asked_for() {
        let ok = tile();
        assert!(ok.check().is_ok());
        for bad in [
            Tile { zoom: 0.0, ..ok },
            Tile { zoom: -1.0, ..ok },
            Tile {
                zoom: f64::NAN,
                ..ok
            },
            Tile {
                ox: f64::INFINITY,
                ..ok
            },
            Tile { w: 0, ..ok },
            Tile { h: 0, ..ok },
            Tile {
                w: MAX_EDGE as u32 + 1,
                ..ok
            },
            // 每边都不超，乘起来超了
            Tile {
                w: MAX_EDGE as u32,
                h: MAX_EDGE as u32,
                ..ok
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
            #[cfg(any(feature = "svg", feature = "pdf"))]
            assert!(Tile::split(&bad.encode(b"x")).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_size_limits_are_exact() {
        assert!(Tile::fits(4096, 4096), "正好 1677 万像素");
        assert!(!Tile::fits(4096, 4097));
        assert!(Tile::fits(MAX_EDGE, 1));
        assert!(!Tile::fits(MAX_EDGE + 1, 1));
        assert!(!Tile::fits(0, 5));
        assert!(!Tile::fits(5, 0));
    }

    #[cfg(any(feature = "svg", feature = "pdf"))]
    #[test]
    fn a_vector_is_kept_only_when_the_file_is_not_huge() {
        assert!(Vector::keep("svg-tile", 0, b"<svg/>").is_some());
        let huge = vec![0u8; KEEP_MAX + 1];
        assert!(Vector::keep("svg-tile", 0, &huge).is_none());
        assert_eq!(Vector::keep("svg-tile", 0, b"abc").unwrap().bytes(), 3);
    }
}
