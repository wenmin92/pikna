//! 转换引擎：读一张图 → 按顺序做一串处理 → 编码写盘。命令行与（之后的）转换面板共用。
//!
//! 处理全在内存里完成：先把输入整个解码，最后一次写出（先写临时文件再改名），
//! 所以输出恰好覆盖输入自己也是安全的。

use std::path::{Path, PathBuf};

use imago_raster::{Bitmap, Filter};

use crate::codec;
use crate::edit::{EditOp, MAX_PIXELS, MAX_SIDE};
use crate::encode::{self, Format, Options};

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
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Edit(EditOp),
    /// 缩放：目标尺寸按这一步开始时的图像尺寸来算（前面裁过、转过都算数）。
    Resize {
        w: Dim,
        h: Dim,
        filter: Filter,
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

impl Step {
    pub fn apply(&self, bmp: &Bitmap) -> Result<Bitmap, String> {
        match *self {
            Step::Edit(op) => {
                if let EditOp::Crop { x, y, .. } = op {
                    if x >= bmp.w || y >= bmp.h {
                        return Err(format!(
                            "裁剪起点 ({x},{y}) 在 {}×{} 的图像之外",
                            bmp.w, bmp.h
                        ));
                    }
                }
                Ok(op.apply(bmp))
            }
            Step::Resize { w, h, filter } => {
                let (tw, th) = target_size((bmp.w, bmp.h), w, h);
                if tw > MAX_SIDE || th > MAX_SIDE || tw * th > MAX_PIXELS {
                    return Err(format!("缩放结果 {tw}×{th} 太大"));
                }
                Ok(EditOp::Resize {
                    w: tw,
                    h: th,
                    filter,
                }
                .apply(bmp))
            }
        }
    }
}

/// 一次转换要做的事（与具体文件无关）。
pub struct Request {
    pub steps: Vec<Step>,
    pub format: Format,
    pub options: Options,
}

/// 一次转换的结果。
#[derive(Debug, PartialEq, Eq)]
pub struct Done {
    /// 处理前后的尺寸。
    pub from: (usize, usize),
    pub to: (usize, usize),
    /// 写出的字节数。
    pub bytes: u64,
}

/// 把 `input` 按 `req` 处理后写到 `output`。动画的每一帧都做同样的处理；
/// 目标格式存不了动画时只写第一帧。
pub fn convert_file(input: &Path, output: &Path, req: &Request) -> Result<Done, String> {
    let codec::Decoded { frames, .. } = codec::load(input)?;
    let from = (frames[0].bmp.w, frames[0].bmp.h);
    let mut done = Vec::with_capacity(frames.len());
    for f in frames {
        let mut bmp = f.bmp;
        for step in &req.steps {
            bmp = step.apply(&bmp)?;
        }
        done.push(codec::Frame {
            bmp,
            delay: f.delay,
        });
    }
    let to = (done[0].bmp.w, done[0].bmp.h);
    let keep = if req.format.animated() { done.len() } else { 1 };
    let frames: Vec<encode::Frame> = done[..keep]
        .iter()
        .map(|f| encode::Frame {
            bmp: &f.bmp,
            delay: f.delay,
        })
        .collect();
    let bytes = encode::encode(&frames, req.format, &req.options)?;
    encode::write_file(output, &bytes)
        .map_err(|e| format!("写入 {} 失败：{e}", output.display()))?;
    Ok(Done {
        from,
        to,
        bytes: bytes.len() as u64,
    })
}

/// 输出放哪儿。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// 放在输入文件旁边。
    Beside,
    /// 放进这个目录，文件名沿用输入的主文件名。
    Dir(PathBuf),
    /// 就写这个文件（只对单个输入有意义）。
    File(PathBuf),
}

/// 输入 `input` 转成 `format` 之后写到哪个路径。
///
/// 自动起名（`Beside`、`Dir`）绝不覆盖已有文件：重名就改成 `名字 (2).扩展名`；
/// 明确指定的文件（`File`）已经存在时，除非 `overwrite`，否则报错而不是悄悄盖掉。
pub fn output_path(
    input: &Path,
    target: &Target,
    format: Format,
    overwrite: bool,
) -> Result<PathBuf, String> {
    let ext = format.exts()[0];
    let stem = input
        .file_stem()
        .map_or_else(|| "image".into(), |s| s.to_string_lossy().into_owned());
    let named = |dir: &Path| {
        let path = dir.join(format!("{stem}.{ext}"));
        if overwrite || !path.exists() {
            path
        } else {
            encode::unused_path(dir, &stem, ext)
        }
    };
    match target {
        Target::Beside => Ok(named(input.parent().unwrap_or(Path::new(".")))),
        Target::Dir(dir) => Ok(named(dir)),
        Target::File(path) if path.exists() && !overwrite => Err(format!(
            "{} 已存在（要覆盖请加 --overwrite）",
            path.display()
        )),
        Target::File(path) => Ok(path.clone()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use imago_raster::Fx;

    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imago-convert-{tag}-{}", std::process::id()));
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
        let frame = encode::Frame {
            bmp,
            delay: std::time::Duration::ZERO,
        };
        let bytes = encode::encode(&[frame], Format::Png, &Options::default()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn request(steps: Vec<Step>, format: Format) -> Request {
        Request {
            steps,
            format,
            options: Options::default(),
        }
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
    fn steps_run_against_the_size_at_that_point() {
        let src = gradient(40, 20);
        // 先裁成 10×20 再缩到 50%：按裁剪之后的尺寸算
        let cropped = Step::Edit(EditOp::Crop {
            x: 0,
            y: 0,
            w: 10,
            h: 20,
        })
        .apply(&src)
        .unwrap();
        let half = Step::Resize {
            w: Dim::Percent(50.0),
            h: Dim::Percent(50.0),
            filter: Filter::Bilinear,
        }
        .apply(&cropped)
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
        let a = crop.apply(&turn.apply(&src).unwrap()).unwrap();
        let b = turn.apply(&crop.apply(&src).unwrap()).unwrap();
        assert_eq!((a.w, a.h), (10, 5));
        assert_eq!((b.w, b.h), (5, 10));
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
        assert!(outside.apply(&src).unwrap_err().contains("之外"));
        let huge = Step::Resize {
            w: Dim::Px(MAX_SIDE + 1),
            h: Dim::Auto,
            filter: Filter::Nearest,
        };
        assert!(huge.apply(&src).unwrap_err().contains("太大"));
        let many = Step::Resize {
            w: Dim::Px(20_000),
            h: Dim::Px(20_000),
            filter: Filter::Nearest,
        };
        assert!(many.apply(&src).is_err());
        // 巨大的百分比不会溢出
        let silly = Step::Resize {
            w: Dim::Percent(1e300),
            h: Dim::Auto,
            filter: Filter::Nearest,
        };
        assert!(silly.apply(&src).is_err());
    }

    #[test]
    fn converting_a_file_applies_the_steps_and_writes_the_chosen_format() {
        let dir = temp("file");
        let input = dir.join("in.png");
        write_png(&input, &gradient(60, 40));
        let out = dir.join("out.jpg");
        let req = request(
            vec![
                Step::Resize {
                    w: Dim::Px(30),
                    h: Dim::Auto,
                    filter: Filter::Lanczos,
                },
                Step::Edit(EditOp::Effect(Fx::Invert)),
            ],
            Format::Jpeg,
        );
        let done = convert_file(&input, &out, &req).unwrap();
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
    fn a_failing_step_leaves_no_output_behind() {
        let dir = temp("fail");
        let input = dir.join("in.png");
        write_png(&input, &gradient(10, 10));
        let out = dir.join("out.png");
        let req = request(
            vec![Step::Edit(EditOp::Crop {
                x: 50,
                y: 0,
                w: 5,
                h: 5,
            })],
            Format::Png,
        );
        assert!(convert_file(&input, &out, &req).is_err());
        assert!(!out.exists());
        // 读不了的输入也是错误
        let bad = dir.join("bad.png");
        fs::write(&bad, b"not an image").unwrap();
        assert!(convert_file(&bad, &out, &request(vec![], Format::Png)).is_err());
        assert!(convert_file(
            &dir.join("missing.png"),
            &out,
            &request(vec![], Format::Png)
        )
        .is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn converting_in_place_is_safe() {
        let dir = temp("inplace");
        let path = dir.join("pic.png");
        write_png(&path, &gradient(20, 10));
        let req = request(vec![Step::Edit(EditOp::RotateRight)], Format::Png);
        let done = convert_file(&path, &path, &req).unwrap();
        assert_eq!(done.to, (10, 20));
        let back = codec::load(&path).unwrap();
        assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (10, 20));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_names_never_overwrite_unless_asked() {
        let dir = temp("names");
        let input = dir.join("photo.jpg");
        fs::write(&input, b"x").unwrap();
        let beside = |overwrite| output_path(&input, &Target::Beside, Format::Png, overwrite);
        assert_eq!(beside(false).unwrap(), dir.join("photo.png"));
        fs::write(dir.join("photo.png"), b"x").unwrap();
        assert_eq!(beside(false).unwrap(), dir.join("photo (2).png"));
        assert_eq!(beside(true).unwrap(), dir.join("photo.png"));

        let out_dir = dir.join("out");
        let into = |overwrite| {
            output_path(
                &input,
                &Target::Dir(out_dir.clone()),
                Format::Bmp,
                overwrite,
            )
        };
        assert_eq!(into(false).unwrap(), out_dir.join("photo.bmp"));

        let file = dir.join("named.png");
        let named =
            |overwrite| output_path(&input, &Target::File(file.clone()), Format::Png, overwrite);
        assert_eq!(named(false).unwrap(), file);
        fs::write(&file, b"x").unwrap();
        assert!(named(false).unwrap_err().contains("--overwrite"));
        assert_eq!(named(true).unwrap(), file);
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
        convert_file(&gif, &out, &request(vec![double], Format::Gif)).unwrap();
        let back = codec::load(&out).unwrap();
        assert_eq!(back.frames.len(), 3);
        assert_eq!((back.frames[2].bmp.w, back.frames[2].bmp.h), (16, 12));
        // GIF → PNG：只有第一帧
        let png = dir.join("out.png");
        convert_file(&gif, &png, &request(vec![double], Format::Png)).unwrap();
        let back = codec::load(&png).unwrap();
        assert_eq!(back.frames.len(), 1);
        assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x00FF_0000);
        let _ = fs::remove_dir_all(&dir);
    }
}
