//! 已解码、可直接显示的图像：每帧一个金字塔，外加标题与信息条要用的说明。
//!
//! 金字塔在解码线程里建好，主线程拿到就能画。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pikna_raster::{Bitmap, Pyramid};

use crate::cache::stamp_of;
use crate::codec::{self, Decoded, DocPage, Vector};
use crate::i18n::{tr, tr_fmt, trn};
use crate::meta::Metadata;
use crate::origin::Origin;
use crate::source::Source;

/// 下一张图的编号。
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(1);

pub struct PicFrame {
    pub pyr: Pyramid,
    pub delay: Duration,
}

/// Non-destructive annotation state anchored to a clean base picture so re-opening
/// Annotate, rotating/flipping, or pinning keeps every drawn object editable.
pub struct AnchoredAnnotation {
    pub clean_pic: Arc<Picture>,
    pub scene: crate::annotate::AnnotationScene,
}

pub struct Picture {
    /// 至少一帧；多于一帧即动画，除非是文档的各页（`paged`）。
    pub frames: Vec<PicFrame>,
    /// 这些帧是多页文档（多页 TIFF）的各页：不自动播放，翻的是页。
    pub paged: bool,
    /// 逐页渲染的文档（PDF、AI）才有：眼前是第几页、共几页。此时 `frames` 里只有这一页，
    /// 翻页要去另外加载（见 [`Source::page`]）；多页 TIFF 的各页都在 `frames` 里，不走这里。
    pub doc: Option<DocPage>,
    pub w: f64,
    pub h: f64,
    /// 格式与尺寸说明，例如“JPEG 6000×4000”“GIF 320×240 · 12 帧”；没有格式可说的（粘贴来的图）只有尺寸。
    pub info: String,
    /// 全部像素占用的内存（字节），缓存按它记账。
    pub bytes: usize,
    /// 解码器报出的格式名与附注：编辑之后尺寸变了，要用它们重新写 `info`。
    format: &'static str,
    note: Option<String>,
    /// 文件自带的 EXIF 与 ICC 配置文件；编辑不会动它，另存为与转换时写回去。
    pub meta: Arc<Metadata>,
    /// 这张图若是一个 JPEG 文件只经过旋转、翻转得来的，这里记着怎么回头无损地重做它（见 [`Origin`]）。
    pub origin: Option<Origin>,
    /// 这张图的编号：每造出一张加一，不会重复。按“眼前是哪张图”记账的东西（补渲的矢量瓦片）靠它认出图换了没有。
    pub serial: u64,
    /// 这些像素是矢量内容（SVG、PDF）按一个固定尺寸渲出来的：留着内容，放大之后好按当前倍率补渲清晰的一块。
    /// 编辑过的图是新造的，没有这份内容（像素已经不是矢量渲出来的了）。
    pub vector: Option<Vector>,
    /// Non-destructive annotation document attached to single-frame annotated pictures.
    pub annotation: Option<Arc<AnchoredAnnotation>>,
}

impl Picture {
    pub fn load(src: &Source) -> Result<Picture, String> {
        // 先记下文件的样子再读：读的过程中文件若被改了，对不上，就不会拿旧的来源去无损保存
        let stamp = stamp_of(src);
        let decoded = src.decode()?;
        let origin = decoded
            .jpeg_orientation
            .and_then(|orientation| Origin::new(src, stamp, orientation));
        let mut pic = Picture::from_decoded(decoded);
        pic.origin = origin;
        Ok(pic)
    }

    pub fn from_decoded(d: Decoded) -> Picture {
        let mut pic = Picture::build(
            d.frames,
            d.paged,
            d.doc,
            d.format,
            d.note,
            Arc::new(d.meta),
            false,
        );
        // 留着的文件内容也占内存，缓存按总数记账
        pic.bytes += d.vector.as_ref().map_or(0, Vector::bytes);
        pic.vector = d.vector;
        pic
    }

    fn build(
        frames: Vec<codec::Frame>,
        paged: bool,
        doc: Option<DocPage>,
        format: &'static str,
        note: Option<String>,
        meta: Arc<Metadata>,
        edited: bool,
    ) -> Picture {
        let first = &frames[0].bmp;
        let (w, h) = (first.w, first.h);
        // 没有格式可说（剪贴板里来的图，见 [`Source::decode`]）就只写尺寸
        let mut info = if format.is_empty() {
            format!("{w}×{h}")
        } else {
            format!("{format} {w}×{h}")
        };
        // 各段之间的“ · ”不分语言；每一段是一整句（数量与名词的搭配各语言不同）
        if frames.len() > 1 {
            let count = frames.len();
            info.push_str(" · ");
            // 动画的每一张叫“帧”，文档（多页 TIFF）的叫“页”
            info.push_str(&if paged {
                trn!(count, "{count} 页", count = count)
            } else {
                trn!(count, "{count} 帧", count = count)
            });
        }
        if let Some(doc) = doc {
            info.push_str(" · ");
            // 与状态栏里的“第 {frame} / {count} 页”是同一句，占位符的名字也一样（共用一条译文）
            info.push_str(&tr_fmt!(
                "第 {frame} / {count} 页",
                frame = doc.index + 1,
                count = doc.count
            ));
        }
        if let Some(note) = &note {
            info.push_str(&format!(" · {note}"));
        }
        if edited {
            info.push_str(" · ");
            info.push_str(tr("已编辑"));
        }
        let frames: Vec<PicFrame> = frames
            .into_iter()
            .map(|f| PicFrame {
                pyr: Pyramid::new(f.bmp),
                delay: f.delay,
            })
            .collect();
        let bytes = frames.iter().map(|f| f.pyr.bytes()).sum();
        Picture {
            frames,
            paged,
            doc,
            w: w as f64,
            h: h as f64,
            info,
            bytes,
            format,
            note,
            meta,
            origin: None,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
            vector: None,
            annotation: None,
        }
    }

    /// Clone frames cheaply without any attached annotation overlay.
    pub fn without_annotation(&self) -> Picture {
        self.map_frames(Bitmap::clone)
    }

    /// 对每一帧做同一个变换，得到一张新的（已编辑的）图像；自身不变。
    pub fn map_frames(&self, f: impl Fn(&Bitmap) -> Bitmap) -> Picture {
        let frames = self
            .frames
            .iter()
            .map(|fr| codec::Frame {
                bmp: f(fr.pyr.base()),
                delay: fr.delay,
            })
            .collect();
        Picture::build(
            frames,
            self.paged,
            self.doc,
            self.format,
            self.note.clone(),
            self.meta.clone(),
            true,
        )
    }

    pub fn size(&self) -> (f64, f64) {
        (self.w, self.h)
    }

    /// 会自己播放的动画（多页文档不算）。
    pub fn animated(&self) -> bool {
        self.frames.len() > 1 && !self.paged
    }

    /// 不止一帧：动画的帧，或文档的页；都能一帧一帧地翻。
    pub fn multi(&self) -> bool {
        self.frames.len() > 1
    }

    /// 有帧或页可翻：动画与多页 TIFF 的帧，或逐页渲染的文档（PDF、AI）的页。
    pub fn flippable(&self) -> bool {
        self.multi() || self.doc.is_some()
    }

    /// 解码器留的附注（“动画过大，仅载入前 12 帧”“文件不完整……”之类）；没有话说就是 `None`。
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// 第 `frame` 帧（从 0 数起）是文档的第几页（从 1 数起）：逐页渲染的文档以它自己的页码为准，
    /// 别的按帧号。
    pub fn page_number(&self, frame: usize) -> usize {
        self.doc.map_or(frame + 1, |doc| doc.index + 1)
    }

    /// 有哪一帧带透明：存成不支持透明的格式时，这些地方会被垫上背景色。
    pub fn translucent(&self) -> bool {
        self.frames.iter().any(|f| !f.pyr.base().opaque)
    }
}

#[cfg(test)]
pub fn blank(w: usize, h: usize) -> Picture {
    Picture::from_decoded(Decoded::of(
        vec![codec::Frame {
            bmp: Bitmap::from_argb(w, h, vec![0xFF808080; w * h], true),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn info_lists_format_size_frames_and_note() {
        let p = blank(30, 20);
        assert_eq!(p.info, "TEST 30×20");
        assert_eq!(p.size(), (30.0, 20.0));
        assert!(!p.animated());

        let frame = || codec::Frame {
            bmp: Bitmap::from_argb(2, 2, vec![0xFF000000; 4], true),
            delay: Duration::from_millis(50),
        };
        let p = Picture::from_decoded(Decoded::of(
            vec![frame(), frame(), frame()],
            "GIF",
            Some("被截断".into()),
        ));
        assert_eq!(p.info, "GIF 2×2 · 3 帧 · 被截断");
        assert!(p.animated());
        assert!(p.bytes >= 3 * 2 * 2 * 4);
    }

    #[test]
    fn the_pages_of_a_document_are_not_an_animation() {
        let page = |argb: u32| codec::Frame {
            bmp: Bitmap::from_argb(2, 2, vec![argb; 4], true),
            delay: Duration::ZERO,
        };
        let mut d = Decoded::of(vec![page(0xFFFF_0000), page(0xFF00_FF00)], "TIFF", None);
        d.paged = true;
        let p = Picture::from_decoded(d);
        assert_eq!(p.info, "TIFF 2×2 · 2 页");
        assert!(p.multi() && !p.animated(), "能翻页，但不会自己播放");
        // 编辑之后仍是文档
        let r = p.map_frames(|b| b.rotated_cw());
        assert!(r.paged && r.multi() && !r.animated());
        assert_eq!(r.info, "TIFF 2×2 · 2 页 · 已编辑");
    }

    #[test]
    fn the_info_line_reads_in_english_with_the_right_plural_and_noun() {
        let frame = |argb: u32| codec::Frame {
            bmp: Bitmap::from_argb(2, 2, vec![argb; 4], true),
            delay: Duration::from_millis(50),
        };
        with_lang(Lang::En, || {
            // 动画的是“帧”，多页文档的是“页”
            let gif =
                Picture::from_decoded(Decoded::of(vec![frame(1), frame(2), frame(3)], "GIF", None));
            assert_eq!(gif.info, "GIF 2×2 · 3 frames");
            let mut d = Decoded::of(vec![frame(1), frame(2)], "TIFF", None);
            d.paged = true;
            let tiff = Picture::from_decoded(d);
            assert_eq!(tiff.info, "TIFF 2×2 · 2 pages");
            assert_eq!(
                tiff.map_frames(|b| b.rotated_cw()).info,
                "TIFF 2×2 · 2 pages · edited"
            );
            // 逐页渲染的文档：眼前是第几页
            let mut d = Decoded::of(vec![frame(1)], "PDF", None);
            d.paged = true;
            d.doc = Some(DocPage {
                index: 2,
                count: 12,
            });
            assert_eq!(Picture::from_decoded(d).info, "PDF 2×2 · Page 3 / 12");
        });
    }

    #[test]
    fn a_page_of_a_document_says_which_page_it_is() {
        let mut d = Decoded::of(
            vec![codec::Frame {
                bmp: Bitmap::from_argb(2, 3, vec![0xFFFF_FFFF; 6], true),
                delay: Duration::ZERO,
            }],
            "PDF",
            None,
        );
        d.paged = true;
        d.doc = Some(DocPage {
            index: 2,
            count: 12,
        });
        let p = Picture::from_decoded(d);
        assert_eq!(p.info, "PDF 2×3 · 第 3 / 12 页");
        // 只有这一页的帧，没得“帧”可翻，但页可以翻
        assert!(!p.multi() && !p.animated() && p.flippable());
        assert_eq!(p.page_number(0), 3, "页码是文档里的页码，不是帧号");
        // 编辑之后仍是这一页
        let r = p.map_frames(|b| b.rotated_cw());
        assert_eq!(
            r.doc,
            Some(DocPage {
                index: 2,
                count: 12
            })
        );
        assert_eq!(r.info, "PDF 3×2 · 第 3 / 12 页 · 已编辑");
        // 多页 TIFF 与别的图按帧号算，不算“逐页渲染”
        let tiff = {
            let frame = || codec::Frame {
                bmp: Bitmap::from_argb(2, 2, vec![0xFF00_0000; 4], true),
                delay: Duration::ZERO,
            };
            let mut d = Decoded::of(vec![frame(), frame()], "TIFF", None);
            d.paged = true;
            Picture::from_decoded(d)
        };
        assert!(tiff.flippable() && tiff.doc.is_none());
        assert_eq!(tiff.page_number(1), 2);
        assert!(!blank(2, 2).flippable());
    }

    #[test]
    fn a_picture_without_a_format_name_shows_only_its_size() {
        let frame = |bmp| codec::Frame {
            bmp,
            delay: Duration::ZERO,
        };
        let bmp = || Bitmap::from_argb(5, 3, vec![0xFF00_0000; 15], true);
        let p = Picture::from_decoded(Decoded::of(vec![frame(bmp())], "", None));
        assert_eq!(p.info, "5×3", "开头不留空格");
        // 编辑之后照样没有格式名，并标明已编辑
        assert_eq!(p.map_frames(|b| b.rotated_cw()).info, "3×5 · 已编辑");
    }

    #[test]
    fn mapping_frames_gives_a_new_edited_picture_and_leaves_the_original() {
        let frame = |argb: u32| codec::Frame {
            bmp: Bitmap::from_argb(4, 2, vec![argb; 8], true),
            delay: Duration::from_millis(30),
        };
        let original = Picture::from_decoded(Decoded::of(
            vec![frame(0xFF11_2233), frame(0xFF44_5566)],
            "GIF",
            Some("被截断".into()),
        ));
        let rotated = original.map_frames(|b| b.rotated_cw());
        // 每一帧都转了，尺寸互换，时长保留
        assert_eq!((rotated.w, rotated.h), (2.0, 4.0));
        assert_eq!(rotated.frames.len(), 2);
        assert_eq!(rotated.frames[1].delay, Duration::from_millis(30));
        assert_eq!(rotated.frames[1].pyr.base().px[0], 0xFF44_5566);
        // 说明按新尺寸重写，并标明已编辑；原图纹丝不动
        assert_eq!(rotated.info, "GIF 2×4 · 2 帧 · 被截断 · 已编辑");
        assert_eq!(original.info, "GIF 4×2 · 2 帧 · 被截断");
        assert_eq!((original.w, original.h), (4.0, 2.0));
        // 再编辑一次不会重复写“已编辑”
        assert_eq!(
            rotated.map_frames(|b| b.flipped_h()).info,
            "GIF 2×4 · 2 帧 · 被截断 · 已编辑"
        );
    }

    #[test]
    fn bytes_cover_the_whole_pyramid() {
        let p = blank(400, 300);
        let base = 400 * 300 * 4;
        assert!(p.bytes > base && p.bytes < base * 3 / 2, "{}", p.bytes);
    }
}
