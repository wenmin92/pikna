//! 转换引擎：解码 → 按顺序做一串处理 → 编码 → 写盘。命令行与转换面板共用，
//! 批量的调度（排名字、开线程、报进度）在 [`crate::batch`]。
//!
//! 处理全在内存里完成：先把输入整个解码，最后一次写出（先写临时文件再改名），
//! 所以输出恰好覆盖输入自己也是安全的。

use std::fs;
use std::path::Path;
use std::sync::Arc;

use pikna_raster::{rotated_size, Bitmap, Fill, Filter};

use crate::codec::{self, Decoded};
use crate::edit::{canvas_too_big, ratio_margins, EditOp, MAX_PIXELS, MAX_SIDE};
use crate::encode::{self, Format, Options};
use crate::i18n::{tr, tr_fmt};
use crate::memory;
use crate::platform::trash;

/// 缩放的一边怎么给。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dim {
    /// 不指定：另一边给了就按比例跟着变，两边都不指定就不变。
    Auto,
    Px(usize),
    /// 相对这一边原来长度的百分比。
    Percent(f64),
}

/// 一步处理。
#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Edit(EditOp),
    /// 缩放：目标尺寸按这一步开始时的图像尺寸来算（前面裁过、转过都算数）。
    Resize {
        w: Dim,
        h: Dim,
        filter: Filter,
    },
    /// 最长边缩到不超过 `max` 像素（保持比例）；本来就不超过的原样放行——只缩小，从不放大。
    Fit {
        max: usize,
        filter: Filter,
    },
    /// 把画布补成宽高比 `a`:`b`：只加不减、居中，用 `fill` 填；朝向按这一步开始时的图像来定
    /// （规则见 [`ratio_margins`]）。本来就是这个比例的原样放行。
    Pad {
        a: usize,
        b: usize,
        fill: Fill,
    },
}

/// 缩放的目标尺寸（每边至少 1 像素）。
pub fn target_size((w0, h0): (usize, usize), w: Dim, h: Dim) -> (usize, usize) {
    let side = |d: Dim, base: usize| match d {
        Dim::Auto => None,
        Dim::Px(v) => Some(v),
        Dim::Percent(p) => Some((base as f64 * p / 100.0).round() as usize),
    };
    let follow = |v: usize, from: usize, to: usize| {
        (v as f64 * to as f64 / from.max(1) as f64).round() as usize
    };
    let (w, h) = match (side(w, w0), side(h, h0)) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, follow(w, w0, h0)),
        (None, Some(h)) => (follow(h, h0, w0), h),
        (None, None) => (w0, h0),
    };
    (w.max(1), h.max(1))
}

/// 最长边缩到 `max` 以内（保持比例）的目标尺寸；本来就不超过时返回 `None`。
pub fn fit_size((w, h): (usize, usize), max: usize) -> Option<(usize, usize)> {
    let max = max.max(1);
    let longest = w.max(h);
    if longest <= max {
        return None;
    }
    let shrink = |v: usize| ((v as f64 * max as f64 / longest as f64).round() as usize).max(1);
    Some(if w >= h {
        (max, shrink(h))
    } else {
        (shrink(w), max)
    })
}

/// 做一步处理时，结果的每个像素约占多少字节：新的位图 4 字节，再加缩放、模糊这类做到一半的
/// 中间缓冲（至多一份）4 字节。
const WORK_BYTES_PER_PIXEL: u64 = 8;

/// 做这一步要多少内存（`area` 是结果的像素数）够不够：不够就说清楚，别等分配失败把整个进程带走
/// （批量转换在后台线程里做，面板与命令行都一样）。
fn ensure_room(area: u64, room: Option<u64>) -> Result<(), String> {
    memory::check(
        area.saturating_mul(WORK_BYTES_PER_PIXEL),
        room,
        tr("这一步处理"),
    )
}

fn resize(
    bmp: &Bitmap,
    w: usize,
    h: usize,
    filter: Filter,
    room: Option<u64>,
) -> Result<Bitmap, String> {
    if w > MAX_SIDE || h > MAX_SIDE || w * h > MAX_PIXELS {
        return Err(tr_fmt!("缩放结果 {w}×{h} 太大", w = w, h = h));
    }
    ensure_room((w as u64) * (h as u64), room)?;
    Ok(EditOp::Resize { w, h, filter }.apply(bmp))
}

impl Step {
    /// 做这一步。拿走位图是为了让“什么也不用做”的步骤（图本来就够小的 `Fit`）不必复制一份。
    pub fn apply(&self, bmp: Bitmap) -> Result<Bitmap, String> {
        self.apply_with(bmp, memory::available())
    }

    /// 同 [`Step::apply`]，`room` 是眼下还剩多少内存（`None` 是不知道，不设防）。
    fn apply_with(&self, bmp: Bitmap, room: Option<u64>) -> Result<Bitmap, String> {
        match self {
            Step::Edit(op) => {
                if let EditOp::Crop { x, y, .. } = op {
                    if *x >= bmp.w || *y >= bmp.h {
                        return Err(tr_fmt!(
                            "裁剪起点 ({x},{y}) 在 {w}×{h} 的图像之外",
                            x = x,
                            y = y,
                            w = bmp.w,
                            h = bmp.h
                        ));
                    }
                }
                if let EditOp::Expand {
                    left,
                    top,
                    right,
                    bottom,
                    ..
                } = op
                {
                    let w = (*left).saturating_add(bmp.w).saturating_add(*right);
                    let h = (*top).saturating_add(bmp.h).saturating_add(*bottom);
                    if w > MAX_SIDE || h > MAX_SIDE || w.saturating_mul(h) > MAX_PIXELS {
                        return Err(tr_fmt!("扩展后的画布 {w}×{h} 太大", w = w, h = h));
                    }
                }
                if let EditOp::Rotate { centi, extent, .. } = op {
                    let (w, h) = rotated_size((bmp.w, bmp.h), f64::from(*centi) / 100.0, *extent);
                    if canvas_too_big((w, h)).is_some() {
                        return Err(tr_fmt!("旋转后的画布 {w}×{h} 太大", w = w, h = h));
                    }
                }
                ensure_room(op.result_area(bmp.w, bmp.h), room)?;
                Ok(op.apply(&bmp))
            }
            Step::Resize { w, h, filter } => {
                let (tw, th) = target_size((bmp.w, bmp.h), *w, *h);
                resize(&bmp, tw, th, *filter, room)
            }
            Step::Fit { max, filter } => match fit_size((bmp.w, bmp.h), *max) {
                None => Ok(bmp),
                Some((tw, th)) => resize(&bmp, tw, th, *filter, room),
            },
            Step::Pad { a, b, fill } => {
                let (left, top, right, bottom) = ratio_margins((bmp.w, bmp.h), (*a, *b));
                if (left, top, right, bottom) == (0, 0, 0, 0) {
                    return Ok(bmp);
                }
                Step::Edit(EditOp::Expand {
                    left,
                    top,
                    right,
                    bottom,
                    fill: *fill,
                })
                .apply_with(bmp, room)
            }
        }
    }
}

/// 一次转换要做的处理（与具体文件、输出格式无关）。
#[derive(Clone)]
pub struct Request {
    pub steps: Vec<Step>,
    /// 编码参数；其中的 `meta` 不用填，由 [`Request::keep_meta`] 决定。
    pub options: Options,
    /// 把原图的 EXIF、色彩配置文件与（输出成 PNG 时）别的文字块带进输出（输出格式装得下的才带）。
    pub keep_meta: bool,
    /// 输出要覆盖已有的文件时，旧文件先放进回收站（转换面板用；命令行的 `--overwrite`
    /// 是脚本用法，成百上千个文件塞满回收站没有意义，保持直接覆盖）。
    pub recycle_old: bool,
}

/// 一次转换的结果。
#[derive(Debug, PartialEq, Eq)]
pub struct Done {
    /// 处理前后的尺寸。
    pub from: (usize, usize),
    pub to: (usize, usize),
    /// 写出的字节数。
    pub bytes: u64,
    /// 设了 JPEG 大小上限，可是压到最低质量也还是超出。
    pub over_limit: bool,
}

/// 把解码好的图按 `req` 处理并编码成 `format`，得到文件内容。不碰磁盘。
///
/// 动画的每一帧都做同样的处理；目标格式存不了动画（或者这是多页文档）时只处理、只写第一帧。
pub fn render(decoded: Decoded, format: Format, req: &Request) -> Result<(Vec<u8>, Done), String> {
    let Decoded {
        frames,
        meta,
        paged,
        ..
    } = decoded;
    let first = frames.first().ok_or(tr("没有可转换的图像"))?;
    let from = (first.bmp.w, first.bmp.h);
    // 多页文档的页不是动画的帧：转成动画格式也只取第一页
    let keep = if format.animated() && !paged {
        frames.len()
    } else {
        1
    };
    let mut done = Vec::with_capacity(keep);
    for f in frames.into_iter().take(keep) {
        let mut bmp = f.bmp;
        for step in &req.steps {
            bmp = step.apply(bmp)?;
        }
        done.push(codec::Frame {
            bmp,
            delay: f.delay,
        });
    }
    let to = (done[0].bmp.w, done[0].bmp.h);
    let mut options = req.options.clone();
    options.meta = req.keep_meta.then(|| Arc::new(meta));
    let frames: Vec<encode::Frame> = done
        .iter()
        .map(|f| encode::Frame {
            bmp: &f.bmp,
            delay: f.delay,
        })
        .collect();
    let bytes = encode::encode(&frames, format, &options)?;
    let size = bytes.len() as u64;
    let over_limit = format == Format::Jpeg && options.jpeg_max_bytes.is_some_and(|max| size > max);
    Ok((
        bytes,
        Done {
            from,
            to,
            bytes: size,
            over_limit,
        },
    ))
}

/// 写出结果：缺的文件夹先建出来，文件先写临时文件再改名；
/// `recycle_old` 为真且输出已经存在时，旧文件先放进回收站再被顶替。
pub fn write_output(output: &Path, bytes: &[u8], recycle_old: bool) -> Result<(), String> {
    if let Some(dir) = output.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)
            .map_err(|e| tr_fmt!("无法创建 {dir}：{e}", dir = dir.display(), e = e))?;
    }
    let keep = |old: &Path| {
        if recycle_old {
            trash::before_overwrite(old)
        } else {
            Ok(())
        }
    };
    encode::write_file_with(output, bytes, keep)
        .map_err(|e| tr_fmt!("写入 {output} 失败：{e}", output = output.display(), e = e))
}

/// 解码好的图 → 处理 → 编码 → 写到 `output`。
pub fn convert_decoded(
    decoded: Decoded,
    output: &Path,
    format: Format,
    req: &Request,
) -> Result<Done, String> {
    let (bytes, done) = render(decoded, format, req)?;
    write_output(output, &bytes, req.recycle_old)?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pikna_raster::{Extent, Fx};

    use super::*;
    use crate::i18n::{with_lang, Lang};
    use crate::meta::Metadata;
    use crate::source::Source;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikna-convert-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 横向红色渐变、纵向绿色渐变的 `w`×`h` 图。
    fn gradient(w: usize, h: usize) -> Bitmap {
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                0xFF00_0000
                    | ((x * 255 / w.max(1)) as u32) << 16
                    | ((y * 255 / h.max(1)) as u32) << 8
            })
            .collect();
        Bitmap::from_argb(w, h, px, true)
    }

    fn write_png(path: &Path, bmp: &Bitmap) {
        write_png_with(path, bmp, &Options::default());
    }

    fn write_png_with(path: &Path, bmp: &Bitmap, options: &Options) {
        let frame = encode::Frame {
            bmp,
            delay: std::time::Duration::ZERO,
        };
        let bytes = encode::encode(&[frame], Format::Png, options).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn request(steps: Vec<Step>) -> Request {
        Request {
            steps,
            options: Options::default(),
            keep_meta: false,
            recycle_old: false,
        }
    }

    /// 读 `input`、处理、写到 `output`。
    fn convert_file(
        input: &Path,
        output: &Path,
        format: Format,
        req: &Request,
    ) -> Result<Done, String> {
        convert_decoded(Source::file(input).decode()?, output, format, req)
    }

    #[test]
    fn target_size_follows_the_given_side_and_rounds() {
        let d = |w, h| target_size((600, 400), w, h);
        assert_eq!(d(Dim::Px(300), Dim::Px(100)), (300, 100));
        assert_eq!(d(Dim::Px(300), Dim::Auto), (300, 200));
        assert_eq!(d(Dim::Auto, Dim::Px(100)), (150, 100));
        assert_eq!(d(Dim::Px(301), Dim::Auto), (301, 201));
        assert_eq!(d(Dim::Auto, Dim::Auto), (600, 400));
        assert_eq!(d(Dim::Percent(50.0), Dim::Percent(50.0)), (300, 200));
        // 只给一边的百分比：另一边跟着
        assert_eq!(d(Dim::Percent(25.0), Dim::Auto), (150, 100));
        // 至少 1 像素
        assert_eq!(d(Dim::Px(0), Dim::Percent(0.0)), (1, 1));
        assert_eq!(target_size((3, 1), Dim::Percent(10.0), Dim::Auto), (1, 1));
    }

    #[test]
    fn fit_only_shrinks_and_keeps_the_ratio() {
        assert_eq!(fit_size((4000, 3000), 1000), Some((1000, 750)));
        assert_eq!(fit_size((3000, 4000), 1000), Some((750, 1000)));
        // 本来就不超过：不放大，也不动
        assert_eq!(fit_size((800, 600), 1000), None);
        assert_eq!(fit_size((1000, 1000), 1000), None);
        assert_eq!(fit_size((1000, 1), 1000), None);
        // 方图两边一样
        assert_eq!(fit_size((2000, 2000), 500), Some((500, 500)));
        // 极端的长条：短边至少 1 像素
        assert_eq!(fit_size((10_000, 1), 100), Some((100, 1)));
        assert_eq!(fit_size((1, 10_000), 100), Some((1, 100)));
        // 最长边恰好等于上限，不会因舍入差一个像素
        for (w, h) in [(4001, 3001), (3999, 2999), (6000, 4001), (1234, 5678)] {
            let (tw, th) = fit_size((w, h), 1000).unwrap();
            assert_eq!(tw.max(th), 1000, "{w}×{h} → {tw}×{th}");
        }
        // 上限给 0 也不会出 0 像素的图
        assert_eq!(fit_size((10, 5), 0), Some((1, 1)));
    }

    #[test]
    fn the_fit_step_leaves_small_pictures_untouched() {
        let small = gradient(40, 20);
        let fit = Step::Fit {
            max: 64,
            filter: Filter::Lanczos,
        };
        let same = fit.apply(small.clone()).unwrap();
        assert_eq!((same.w, same.h), (40, 20));
        assert_eq!(same.px, small.px, "不缩放就一个像素都不该变");
        let shrunk = Step::Fit {
            max: 10,
            filter: Filter::Bilinear,
        }
        .apply(small)
        .unwrap();
        assert_eq!((shrunk.w, shrunk.h), (10, 5));
    }

    #[test]
    fn steps_run_against_the_size_at_that_point() {
        let src = gradient(40, 20);
        // 先裁成 10×20 再缩到 50%：按裁剪之后的尺寸算
        let cropped = Step::Edit(EditOp::Crop {
            x: 0,
            y: 0,
            w: 10,
            h: 20,
        })
        .apply(src.clone())
        .unwrap();
        let half = Step::Resize {
            w: Dim::Percent(50.0),
            h: Dim::Percent(50.0),
            filter: Filter::Bilinear,
        }
        .apply(cropped)
        .unwrap();
        assert_eq!((half.w, half.h), (5, 10));
        // 顺序不同结果不同：先转后裁 ≠ 先裁后转
        let crop = Step::Edit(EditOp::Crop {
            x: 0,
            y: 0,
            w: 10,
            h: 5,
        });
        let turn = Step::Edit(EditOp::RotateRight);
        let a = crop.apply(turn.apply(src.clone()).unwrap()).unwrap();
        let b = turn.apply(crop.apply(src).unwrap()).unwrap();
        assert_eq!((a.w, a.h), (10, 5));
        assert_eq!((b.w, b.h), (5, 10));
    }

    #[test]
    fn a_step_that_needs_more_memory_than_is_left_says_so() {
        let src = gradient(300, 300);
        let big = Step::Resize {
            w: Dim::Px(2000),
            h: Dim::Px(2000),
            filter: Filter::Nearest,
        };
        let grow = Step::Edit(EditOp::Expand {
            left: 1000,
            top: 1000,
            right: 1000,
            bottom: 1000,
            fill: Fill::WHITE,
        });
        let spin = Step::Edit(EditOp::Rotate {
            centi: 3000,
            extent: Extent::Expand,
            fill: Fill::TRANSPARENT,
            filter: Filter::Bilinear,
        });
        for (name, step) in [("缩放", big), ("扩展画布", grow), ("旋转", spin)] {
            // 眼下只剩 1 MiB：结果有几百万个像素，装不下
            let why = step.apply_with(src.clone(), Some(1 << 20)).unwrap_err();
            assert!(memory::is_shortage(&why), "{name}：{why}");
            assert!(why.contains("这一步处理"), "{name}：{why}");
            // 宽裕、或者不知道还剩多少，就照做
            for room in [Some(1 << 30), None] {
                assert!(
                    step.apply_with(src.clone(), room).is_ok(),
                    "{name} {room:?}"
                );
            }
        }
        // 什么也不用做的步骤不要内存，剩得再少也放行
        let fit = Step::Fit {
            max: 1000,
            filter: Filter::Nearest,
        };
        assert!(fit.apply_with(src.clone(), Some(0)).is_ok());
        let pad = Step::Pad {
            a: 1,
            b: 1,
            fill: Fill::WHITE,
        };
        assert!(pad.apply_with(src.clone(), Some(0)).is_ok());
        // 要补边的 `Pad` 同样受限
        let tall = Step::Pad {
            a: 1,
            b: 4000,
            fill: Fill::WHITE,
        };
        assert!(tall.apply_with(src, Some(1 << 10)).is_err());
    }
    #[test]
    fn impossible_steps_are_errors_not_silent_noops() {
        let src = gradient(8, 8);
        let outside = Step::Edit(EditOp::Crop {
            x: 8,
            y: 0,
            w: 2,
            h: 2,
        });
        assert!(outside.apply(src.clone()).unwrap_err().contains("之外"));
        let huge = Step::Resize {
            w: Dim::Px(MAX_SIDE + 1),
            h: Dim::Auto,
            filter: Filter::Nearest,
        };
        assert!(huge.apply(src.clone()).unwrap_err().contains("太大"));
        let many = Step::Resize {
            w: Dim::Px(20_000),
            h: Dim::Px(20_000),
            filter: Filter::Nearest,
        };
        assert!(many.apply(src.clone()).is_err());
        // 巨大的百分比不会溢出
        let silly = Step::Resize {
            w: Dim::Percent(1e300),
            h: Dim::Auto,
            filter: Filter::Nearest,
        };
        assert!(silly.apply(src.clone()).is_err());
        // 扩展画布也有上限，而且巨大的边距不会溢出
        let grow = |left: usize, bottom: usize| {
            Step::Edit(EditOp::Expand {
                left,
                top: 0,
                right: 0,
                bottom,
                fill: Fill::WHITE,
            })
        };
        assert!(grow(MAX_SIDE, 0)
            .apply(src.clone())
            .unwrap_err()
            .contains("太大"));
        assert!(grow(0, MAX_SIDE).apply(src.clone()).is_err(), "边长超限");
        assert!(
            grow(32_000, 32_000).apply(src.clone()).is_err(),
            "像素数超限"
        );
        assert!(grow(usize::MAX, usize::MAX).apply(src.clone()).is_err());
        let ok = grow(2, 1).apply(src).unwrap();
        assert_eq!((ok.w, ok.h), (10, 9));
    }

    #[test]
    fn impossible_steps_say_so_in_english_too() {
        with_lang(Lang::En, || {
            let src = gradient(8, 8);
            let outside = Step::Edit(EditOp::Crop {
                x: 8,
                y: 0,
                w: 2,
                h: 2,
            });
            assert_eq!(
                outside.apply(src.clone()).unwrap_err(),
                "The crop start (8,0) is outside the 8×8 image"
            );
            let huge = Step::Resize {
                w: Dim::Px(MAX_SIDE + 1),
                h: Dim::Px(10),
                filter: Filter::Nearest,
            };
            let why = huge.apply(src.clone()).unwrap_err();
            assert!(
                why.starts_with("The resized result, ") && why.ends_with(", is too large"),
                "{why}"
            );
            let grow = Step::Edit(EditOp::Expand {
                left: MAX_SIDE,
                top: 0,
                right: 0,
                bottom: 0,
                fill: Fill::WHITE,
            });
            let why = grow.apply(src.clone()).unwrap_err();
            assert!(why.starts_with("The expanded canvas, "), "{why}");
            // 内存不够：句子的主语是“这一步处理”
            let why = Step::Resize {
                w: Dim::Px(4000),
                h: Dim::Px(4000),
                filter: Filter::Nearest,
            }
            .apply_with(src, Some(1 << 20))
            .unwrap_err();
            assert!(memory::is_shortage(&why), "{why}");
            assert!(why.contains("this step"), "{why}");
        });
    }

    #[test]
    fn padding_to_a_ratio_adds_what_is_missing_and_leaves_matching_pictures_alone() {
        let pad = |a, b, fill| Step::Pad { a, b, fill };
        let wide = gradient(40, 20);
        let square = pad(1, 1, Fill::WHITE).apply(wide.clone()).unwrap();
        assert_eq!((square.w, square.h), (40, 40));
        assert_eq!(square.px[0], 0xFFFF_FFFF, "新增的上边是白的");
        assert_eq!(square.px[10 * 40 + 5], wide.px[5], "原图从第 10 行开始");
        // 本来就是这个比例：原样放行
        let same = pad(2, 1, Fill::WHITE).apply(wide.clone()).unwrap();
        assert_eq!((same.w, same.h), (40, 20));
        assert_eq!(same.px, wide.px);
        // 竖图按竖的算：4:3 就是 3:4
        let tall = pad(4, 3, Fill::BLACK).apply(gradient(20, 40)).unwrap();
        assert_eq!((tall.w, tall.h), (30, 40));
        assert_eq!(tall.px[0], 0xFF00_0000);
        // 补出来的尺寸也受上限约束
        let tiny_ratio = pad(1, 1, Fill::WHITE).apply(gradient(MAX_SIDE, 1));
        assert!(tiny_ratio.unwrap_err().contains("太大"));
    }

    #[test]
    fn expanding_adds_to_the_size_at_that_point_and_fills_the_margin() {
        let src = gradient(10, 10);
        let steps = [
            Step::Edit(EditOp::Crop {
                x: 0,
                y: 0,
                w: 4,
                h: 6,
            }),
            Step::Edit(EditOp::Expand {
                left: 1,
                top: 1,
                right: 1,
                bottom: 1,
                fill: Fill::BLACK,
            }),
            Step::Resize {
                w: Dim::Percent(50.0),
                h: Dim::Percent(50.0),
                filter: Filter::Nearest,
            },
        ];
        let mut bmp = src;
        for step in &steps[..2] {
            bmp = step.apply(bmp).unwrap();
        }
        assert_eq!((bmp.w, bmp.h), (6, 8));
        assert_eq!(bmp.px[0], 0xFF00_0000, "边距是黑的");
        let bmp = steps[2].apply(bmp).unwrap();
        assert_eq!((bmp.w, bmp.h), (3, 4), "缩放按扩展之后的尺寸算");
    }

    #[test]
    fn converting_a_file_applies_the_steps_and_writes_the_chosen_format() {
        let dir = temp("file");
        let input = dir.join("in.png");
        write_png(&input, &gradient(60, 40));
        let out = dir.join("out.jpg");
        let req = request(vec![
            Step::Resize {
                w: Dim::Px(30),
                h: Dim::Auto,
                filter: Filter::Lanczos,
            },
            Step::Edit(EditOp::Effect(Fx::Invert)),
        ]);
        let done = convert_file(&input, &out, Format::Jpeg, &req).unwrap();
        assert_eq!((done.from, done.to), ((60, 40), (30, 20)));
        assert_eq!(done.bytes, fs::metadata(&out).unwrap().len());
        let back = codec::load(&out).unwrap();
        assert_eq!(back.format, "JPEG");
        let bmp = &back.frames[0].bmp;
        assert_eq!((bmp.w, bmp.h), (30, 20));
        // 左上角原本接近黑色，反色之后接近白色
        let p = bmp.px[0];
        assert!(
            [16, 8, 0].iter().all(|&s| (p >> s) & 0xFF > 230),
            "{p:#010x}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_watermark_step_lands_on_the_output_at_its_own_size() {
        let dir = temp("watermark");
        // 两张大小不一的输入，同一套水印参数：位置按各自尺寸现算
        let big = dir.join("big.png");
        let small = dir.join("small.png");
        write_png(&big, &gradient(80, 60));
        write_png(&small, &gradient(40, 30));
        // 4×4 不透明纯红，右下、边距 0
        let mark = pikna_raster::ImageWatermark {
            mark: Bitmap::from_argb(4, 4, vec![0xFFFF_0000; 16], true),
            scale: pikna_raster::WatermarkScale::Original,
            opacity: 100,
            pos: pikna_raster::WatermarkPos::BottomRight,
            margin: 0,
        };
        let req = request(vec![Step::Edit(EditOp::ImageWatermark(mark))]);
        for (input, name, (w, h)) in [
            (big.clone(), "big-out.png", (80, 60)),
            (small.clone(), "small-out.png", (40, 30)),
        ] {
            let out = dir.join(name);
            convert_file(input.as_path(), &out, Format::Png, &req).unwrap();
            let back = codec::load(&out).unwrap();
            let bmp = &back.frames[0].bmp;
            // 右下角那一格是纯红（不透明红水印盖上去了），左上角不是
            let corner = bmp.px[(h - 1) * w + (w - 1)];
            assert_eq!(corner, 0xFFFF_0000, "{name} 右下角");
            assert_ne!(bmp.px[0], 0xFFFF_0000, "{name} 左上角");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_jpeg_size_limit_is_applied_and_says_when_it_could_not_be_met() {
        let dir = temp("limit");
        let input = dir.join("in.png");
        write_png(&input, &gradient(120, 90));
        let limited = |max: Option<u64>| {
            let mut req = request(vec![]);
            req.options.jpeg_max_bytes = max;
            req
        };
        let convert = |name: &str, format: Format, max: Option<u64>| {
            convert_file(&input, &dir.join(name), format, &limited(max)).unwrap()
        };
        let plain = convert("plain.jpg", Format::Jpeg, None);
        assert!(!plain.over_limit);
        // 上限比不限时的成品小一截：质量自己降下来，达标
        let max = plain.bytes * 2 / 3;
        let fits = convert("fits.jpg", Format::Jpeg, Some(max));
        assert!(
            !fits.over_limit && fits.bytes <= max,
            "{} 字节，上限 {max}",
            fits.bytes
        );
        // 小得不可能：照最低质量存，并如实说超出
        let hopeless = convert("hopeless.jpg", Format::Jpeg, Some(10));
        assert!(hopeless.over_limit && hopeless.bytes > 10);
        // 上限只管 JPEG
        assert!(!convert("other.png", Format::Png, Some(10)).over_limit);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failing_step_leaves_no_output_behind() {
        let dir = temp("fail");
        let input = dir.join("in.png");
        write_png(&input, &gradient(10, 10));
        let out = dir.join("out.png");
        let req = request(vec![Step::Edit(EditOp::Crop {
            x: 50,
            y: 0,
            w: 5,
            h: 5,
        })]);
        assert!(convert_file(&input, &out, Format::Png, &req).is_err());
        assert!(!out.exists());
        // 读不了的输入也是错误
        let bad = dir.join("bad.png");
        fs::write(&bad, b"not an image").unwrap();
        let plain = request(vec![]);
        assert!(convert_file(&bad, &out, Format::Png, &plain).is_err());
        assert!(convert_file(&dir.join("missing.png"), &out, Format::Png, &plain).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converting_in_place_is_safe() {
        let dir = temp("inplace");
        let path = dir.join("pic.png");
        write_png(&path, &gradient(20, 10));
        let req = request(vec![Step::Edit(EditOp::RotateRight)]);
        let done = convert_file(&path, &path, Format::Png, &req).unwrap();
        assert_eq!(done.to, (10, 20));
        let back = codec::load(&path).unwrap();
        assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (10, 20));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_folders_are_created_for_the_output() {
        let dir = temp("mkdir");
        let input = dir.join("in.png");
        write_png(&input, &gradient(6, 6));
        let out = dir.join("a").join("b").join("out.png");
        convert_file(&input, &out, Format::Png, &request(vec![])).unwrap();
        assert!(out.is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 只有一个空 IFD 的 EXIF（TIFF 数据）：合法，`portable` 会带着走。
    const EMPTY_EXIF: [u8; 14] = [b'I', b'I', 42, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn metadata_goes_along_only_when_asked() {
        let dir = temp("meta");
        let input = dir.join("in.png");
        let meta = Metadata {
            exif: Some(EMPTY_EXIF.to_vec()),
            icc: None,
            ..Metadata::default()
        };
        let options = Options {
            meta: Some(Arc::new(meta)),
            ..Options::default()
        };
        write_png_with(&input, &gradient(8, 8), &options);
        assert!(
            codec::load(&input).unwrap().meta.exif.is_some(),
            "测试用的输入本身得带着 EXIF"
        );
        let convert = |keep: bool, name: &str| {
            let out = dir.join(name);
            let req = Request {
                keep_meta: keep,
                ..request(vec![])
            };
            convert_file(&input, &out, Format::Png, &req).unwrap();
            codec::load(&out).unwrap().meta.exif
        };
        assert!(convert(true, "kept.png").is_some());
        assert!(convert(false, "stripped.png").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 作者、标题这些 PNG 文字块：转成 PNG 时跟着元数据走（`--strip` 就去掉），转成 JPEG 没有位置。
    #[test]
    fn png_text_blocks_follow_the_metadata_flag_and_the_format() {
        let dir = temp("texts");
        let input = dir.join("in.png");
        let texts = vec![
            ("Title".to_string(), "Sunset".to_string()),
            ("Author".to_string(), "山田太郎".to_string()),
        ];
        let options = Options {
            meta: Some(Arc::new(Metadata {
                texts: texts.clone(),
                ..Metadata::default()
            })),
            ..Options::default()
        };
        write_png_with(&input, &gradient(8, 8), &options);
        let texts_of = |keep: bool, format: Format, name: &str| {
            let out = dir.join(name);
            let req = Request {
                keep_meta: keep,
                ..request(vec![])
            };
            convert_file(&input, &out, format, &req).unwrap();
            let mut texts = codec::load(&out).unwrap().meta.texts;
            texts.sort();
            texts
        };
        let mut want = texts;
        want.sort();
        assert_eq!(texts_of(true, Format::Png, "kept.png"), want);
        assert!(texts_of(false, Format::Png, "stripped.png").is_empty());
        assert!(texts_of(true, Format::Jpeg, "kept.jpg").is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "gif")]
    #[test]
    fn the_pages_of_a_document_are_not_frames_to_keep() {
        let page = |argb: u32| codec::Frame {
            bmp: Bitmap::from_argb(8, 6, vec![argb; 48], true),
            delay: std::time::Duration::ZERO,
        };
        let mut doc = Decoded::of(vec![page(0xFFFF_0000), page(0xFF00_FF00)], "TIFF", None);
        doc.paged = true;
        // GIF 存得了动画，可页不是帧：只转第一页
        let (bytes, done) = render(doc, Format::Gif, &request(Vec::new())).unwrap();
        assert_eq!(done.from, (8, 6));
        let dir = temp("pages");
        let out = dir.join("out.gif");
        fs::write(&out, bytes).unwrap();
        let back = codec::load(&out).unwrap();
        assert_eq!(back.frames.len(), 1);
        assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x00FF_0000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "gif")]
    #[test]
    fn animations_keep_every_frame_only_in_animated_formats() {
        let dir = temp("anim");
        let colors: Vec<Bitmap> = [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF]
            .iter()
            .map(|&argb| Bitmap::from_argb(8, 6, vec![argb; 48], true))
            .collect();
        let frames: Vec<encode::Frame> = colors
            .iter()
            .map(|bmp| encode::Frame {
                bmp,
                delay: std::time::Duration::from_millis(60),
            })
            .collect();
        let gif = dir.join("in.gif");
        fs::write(
            &gif,
            encode::encode(&frames, Format::Gif, &Options::default()).unwrap(),
        )
        .unwrap();
        let double = Step::Resize {
            w: Dim::Percent(200.0),
            h: Dim::Percent(200.0),
            filter: Filter::Nearest,
        };
        // GIF → GIF：三帧都缩放了
        let out = dir.join("out.gif");
        convert_file(&gif, &out, Format::Gif, &request(vec![double.clone()])).unwrap();
        let back = codec::load(&out).unwrap();
        assert_eq!(back.frames.len(), 3);
        assert_eq!((back.frames[2].bmp.w, back.frames[2].bmp.h), (16, 12));
        // GIF → PNG：只有第一帧
        let png = dir.join("out.png");
        convert_file(&gif, &png, Format::Png, &request(vec![double])).unwrap();
        let back = codec::load(&png).unwrap();
        assert_eq!(back.frames.len(), 1);
        assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x00FF_0000);
        let _ = fs::remove_dir_all(&dir);
    }
}
