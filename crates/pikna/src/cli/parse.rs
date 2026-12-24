//! 命令行的解析：选项的值（数字、尺寸、滤镜、缩放、裁剪……）怎么读，
//! 以及整条命令行怎么变成 [`Command`]。

use super::*;

pub(super) fn number(name: &str, text: &str, lo: f64, hi: f64) -> Result<f64, String> {
    let v: f64 = text
        .trim()
        .parse()
        .map_err(|_| tr_fmt!("{name}：“{text}”不是数字", name = name, text = text))?;
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(tr_fmt!(
            "{name}：{text} 超出范围 {lo}～{hi}",
            name = name,
            text = text,
            lo = lo,
            hi = hi
        ))
    }
}

pub(super) fn integer(name: &str, text: &str, lo: i64, hi: i64) -> Result<i64, String> {
    let v: i64 = text
        .trim()
        .parse()
        .map_err(|_| tr_fmt!("{name}：“{text}”不是整数", name = name, text = text))?;
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(tr_fmt!(
            "{name}：{text} 超出范围 {lo}～{hi}",
            name = name,
            text = text,
            lo = lo,
            hi = hi
        ))
    }
}

/// `200k`、`1.5m`、`150000`：不带单位是字节；k、m 按 1024 算（`kb`、`kib`、`mb`、`mib` 也行，不分大小写）。
fn parse_size(name: &str, text: &str) -> Result<u64, String> {
    let lower = text.trim().to_ascii_lowercase();
    let (digits, unit) = lower.split_at(
        lower
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(lower.len()),
    );
    let unit: f64 = match unit.trim() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        other => {
            return Err(tr_fmt!(
                "{name}：“{other}”不是大小的单位（可用 k、m，不写就是字节）",
                name = name,
                other = other
            ))
        }
    };
    let count: f64 = digits.parse().map_err(|_| {
        tr_fmt!(
            "{name}：“{text}”不是大小，应写成 200k、1.5m 或 150000",
            name = name,
            text = text
        )
    })?;
    let bytes = (count * unit).round();
    let most = u64::from(JpegPrefs::MAX_KB) * 1024;
    if bytes < 1.0 || bytes > most as f64 {
        return Err(tr_fmt!(
            "{name}：{text} 超出范围（1 字节～{max} KB）",
            max = JpegPrefs::MAX_KB,
            name = name,
            text = text
        ));
    }
    Ok(bytes as u64)
}

/// 注释最长就是一个 JPEG 注释段装得下的（PNG、GIF 也守这个上限，转来转去才不会各截各的）：
/// 太长就报错，不悄悄截断。
fn parse_comment(name: &str, text: String) -> Result<String, String> {
    if text.len() > lossless::MAX_COMMENT_BYTES {
        return Err(tr_fmt!(
            "{name}：注释太长（{len} 字节，最多 {max}）",
            len = text.len(),
            max = lossless::MAX_COMMENT_BYTES,
            name = name
        ));
    }
    Ok(text)
}

fn parse_pages(name: &str, text: &str) -> Result<Pages, String> {
    Pages::parse(text).map_err(|why| tr_fmt!("{name}：{why}", name = name, why = why))
}

fn parse_sampling(name: &str, text: &str) -> Result<Sampling, String> {
    Sampling::parse(text).ok_or_else(|| {
        let all: Vec<&str> = Sampling::ALL.iter().map(|s| s.key()).collect();
        tr_fmt!(
            "{name}：不认识的采样“{text}”（可用：{all}）",
            all = all.join(" "),
            name = name,
            text = text
        )
    })
}

fn parse_png_level(name: &str, text: &str) -> Result<PngLevel, String> {
    PngLevel::parse(text).ok_or_else(|| {
        let all: Vec<&str> = PngLevel::ALL.iter().map(|l| l.key()).collect();
        tr_fmt!(
            "{name}：不认识的压缩力度“{text}”（可用：{all}）",
            all = all.join(" "),
            name = name,
            text = text
        )
    })
}

fn parse_filter(option: &str, name: &str) -> Result<Filter, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "nearest" => Ok(Filter::Nearest),
        "bilinear" => Ok(Filter::Bilinear),
        "bicubic" => Ok(Filter::Bicubic),
        "lanczos" => Ok(Filter::Lanczos),
        other => Err(tr_fmt!(
            "{option}：不认识的算法“{other}”（可用：nearest bilinear bicubic lanczos）",
            option = option,
            other = other
        )),
    }
}

/// `规格[:算法]`：冒号后面是重采样算法，省略用 Lanczos。
fn with_filter<'a>(option: &str, spec: &'a str) -> Result<(&'a str, Filter), String> {
    match spec.split_once(':') {
        Some((size, f)) => Ok((size, parse_filter(option, f)?)),
        None => Ok((spec, Filter::Lanczos)),
    }
}

/// 水印的九宫格位置：两个字母（t/b/l/c/r 的组合）。
fn parse_watermark_pos(text: &str) -> Result<pikna_raster::WatermarkPos, String> {
    use pikna_raster::WatermarkPos::*;
    let pos = match text.trim().to_ascii_lowercase().as_str() {
        "tl" => TopLeft,
        "tc" => Top,
        "tr" => TopRight,
        "lc" => Left,
        "cc" => Center,
        "rc" => Right,
        "bl" => BottomLeft,
        "bc" => Bottom,
        "br" => BottomRight,
        other => {
            return Err(tr_fmt!(
                "--watermark-position：不认识的位置“{other}”（可用：tl tc tr lc cc rc bl bc br）",
                other = other
            ))
        }
    };
    Ok(pos)
}

/// 水印的颜色：六个名字之一，或 `#rrggbb`。
fn parse_watermark_color(text: &str) -> Result<u32, String> {
    let lower = text.trim().to_ascii_lowercase();
    let named = match lower.as_str() {
        "red" => Some(0xFFE5_3935),
        "yellow" => Some(0xFFFD_D835),
        "blue" => Some(0xFF1E_88E5),
        "green" => Some(0xFF43_A047),
        "white" => Some(0xFFFF_FFFF),
        "black" => Some(0xFF00_0000),
        _ => None,
    };
    if let Some(color) = named {
        return Ok(color);
    }
    let hex = lower.strip_prefix('#').unwrap_or(&lower);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let v = u32::from_str_radix(hex, 16).unwrap_or(0);
        return Ok(0xFF00_0000 | v);
    }
    Err(tr_fmt!(
        "--watermark-color：不认识的颜色“{text}”（可用：red yellow blue green white black 或 #rrggbb）",
        text = text
    ))
}

/// 水印这族选项：内容（文字或图片，只许一种）与修饰。各选项合成一步，
/// 锚在 --watermark-text/--watermark-image 第一次出现的地方（修饰自己不起步），
/// 这样先写缩放再写水印时水印按输出尺寸定位；修饰缺省与面板一致。
#[derive(Default)]
struct WatermarkSpec {
    text: Option<String>,
    image: Option<PathBuf>,
    opacity: Option<u8>,
    margin: Option<i32>,
    font_size: Option<u32>,
    color: Option<u32>,
    scale: Option<u32>,
    position: Option<pikna_raster::WatermarkPos>,
}

impl WatermarkSpec {
    /// 这一族有没有碰过（哪怕只写了修饰）。
    fn touched(&self) -> bool {
        self.text.is_some()
            || self.image.is_some()
            || self.opacity.is_some()
            || self.margin.is_some()
            || self.font_size.is_some()
            || self.color.is_some()
            || self.scale.is_some()
            || self.position.is_some()
    }

    /// 把内容物化（文字在命令行线程一次栅格化、图片解码第一帧）拼成一步。
    /// 位置与缩放不写死：套用每张图时按那张的尺寸现算。
    fn build(&self) -> Result<Step, String> {
        use pikna_raster::{ImageWatermark, TextWatermark, WatermarkPos, WatermarkScale};
        if self.text.is_some() && self.image.is_some() {
            return Err(tr("--watermark-text 与 --watermark-image 只能选一种").into());
        }
        let opacity = self.opacity.unwrap_or(40);
        let margin = self.margin.unwrap_or(16);
        let pos = self.position.unwrap_or(WatermarkPos::BottomRight);
        if let Some(text) = &self.text {
            if self.scale.is_some() {
                return Err(tr(
                    "--watermark-scale 只对图片水印有用；文字的大小用 --watermark-font-size",
                )
                .into());
            }
            if text.trim().is_empty() {
                return Err(tr("--watermark-text：水印文字是空的").into());
            }
            let mut raster = crate::ui::text::Text::new_gray();
            let size = self.font_size.unwrap_or(32);
            let mask = raster
                .mask(&crate::ui::text::unescape_newlines(text), size)
                .and_then(crate::ui::text::TextMask::trimmed)
                .ok_or_else(|| tr("--watermark-text：没有可用的字体，文字画不出来").to_string())?;
            return Ok(Step::Edit(EditOp::Watermark(TextWatermark {
                w: mask.w,
                h: mask.h,
                coverage: mask.coverage,
                color: self.color.unwrap_or(0xFFFF_FFFF),
                opacity,
                pos,
                margin,
            })));
        }
        if let Some(path) = &self.image {
            if self.font_size.is_some() || self.color.is_some() {
                return Err(
                    tr("--watermark-font-size 与 --watermark-color 只对文字水印有用").into(),
                );
            }
            let decoded = Source::file(path.clone())
                .decode()
                .map_err(|why| tr_fmt!("--watermark-image：{why}", why = why))?;
            let bmp = decoded
                .frames
                .into_iter()
                .next()
                .map(|f| f.bmp)
                .ok_or_else(|| tr("--watermark-image：这张图一帧也没有").to_string())?;
            let scale = match self.scale {
                Some(percent) => WatermarkScale::WidthPercent(percent),
                None => WatermarkScale::Original,
            };
            return Ok(Step::Edit(EditOp::ImageWatermark(ImageWatermark {
                mark: bmp,
                scale,
                opacity,
                pos,
                margin,
            })));
        }
        Err(tr("水印的修饰（位置、不透明度……）写了一大堆，却没有 --watermark-text 或 --watermark-image").into())
    }
}

fn parse_fit(spec: &str) -> Result<Step, String> {
    let (size, filter) = with_filter("--fit", spec)?;
    let max = integer("--fit", size, 1, MAX_SIDE as i64)? as usize;
    Ok(Step::Fit { max, filter })
}

fn parse_resize(spec: &str) -> Result<Step, String> {
    let (size, filter) = with_filter("--resize", spec)?;
    if let Some(percent) = size.strip_suffix('%') {
        let v = number("--resize", percent, 0.1, 10_000.0)?;
        return Ok(Step::Resize {
            w: Dim::Percent(v),
            h: Dim::Percent(v),
            filter,
        });
    }
    let side = |t: &str| -> Result<Dim, String> {
        let t = t.trim();
        if t.is_empty() {
            return Ok(Dim::Auto);
        }
        Ok(Dim::Px(integer("--resize", t, 1, MAX_SIDE as i64)? as usize))
    };
    let (w, h) = size.split_once(['x', 'X', '×']).ok_or_else(|| {
        tr_fmt!(
            "--resize：“{size}”应写成 800x600、800x、x600 或 50%",
            size = size
        )
    })?;
    let (w, h) = (side(w)?, side(h)?);
    if w == Dim::Auto && h == Dim::Auto {
        return Err(tr("--resize：宽和高不能都省略").into());
    }
    Ok(Step::Resize { w, h, filter })
}

fn parse_crop(spec: &str) -> Result<Step, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    let [x, y, w, h] = parts[..] else {
        return Err(tr_fmt!("--crop：“{spec}”应写成 x,y,宽,高", spec = spec));
    };
    let max = MAX_SIDE as i64;
    Ok(Step::Edit(EditOp::Crop {
        x: integer("--crop", x, 0, max)? as usize,
        y: integer("--crop", y, 0, max)? as usize,
        w: integer("--crop", w, 1, max)? as usize,
        h: integer("--crop", h, 1, max)? as usize,
    }))
}

fn parse_flip(spec: &str) -> Result<Step, String> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "h" | "horizontal" => Ok(Step::Edit(EditOp::FlipH)),
        "v" | "vertical" => Ok(Step::Edit(EditOp::FlipV)),
        other => Err(tr_fmt!(
            "--flip：“{other}”应是 h（水平）或 v（垂直）",
            other = other
        )),
    }
}

fn parse_sharpen(spec: &str) -> Result<Step, String> {
    let mut parts = spec.split(',');
    let amount = integer(tr("--sharpen 数量"), parts.next().unwrap_or(""), 1, 500)?;
    let radius = match parts.next() {
        Some(t) => number(tr("--sharpen 半径"), t, 0.1, 20.0)?,
        None => 1.0,
    };
    let threshold = match parts.next() {
        Some(t) => integer(tr("--sharpen 阈值"), t, 0, 255)?,
        None => 0,
    };
    if parts.next().is_some() {
        return Err(tr_fmt!(
            "--sharpen：“{spec}”最多写三项：数量,半径,阈值",
            spec = spec
        ));
    }
    Ok(Step::Edit(EditOp::Effect(Fx::Sharpen {
        amount: amount as u32,
        radius: (radius * 10.0).round() as u32,
        threshold: threshold as u32,
    })))
}

/// 取选项的参数：`--opt=值` 里等号后面的，否则是下一个参数。
pub(super) fn take(
    args: &[OsString],
    at: &mut usize,
    name: &str,
    inline: Option<&str>,
) -> Result<OsString, String> {
    if let Some(v) = inline {
        return Ok(OsString::from(v));
    }
    let v = args
        .get(*at)
        .ok_or_else(|| tr_fmt!("{name} 后面缺少参数", name = name))?;
    *at += 1;
    Ok(v.clone())
}

pub(super) fn as_text<'a>(name: &str, v: &'a OsStr) -> Result<&'a str, String> {
    v.to_str()
        .ok_or_else(|| tr_fmt!("{name}：参数不是有效的文字", name = name))
}

/// `-o` 的参数是文件夹（以分隔符结尾或已存在）还是文件。
fn target_from(v: &OsStr) -> Target {
    let path = PathBuf::from(v);
    let text = v.to_string_lossy();
    if text.ends_with(['/', '\\']) || path.is_dir() {
        Target::Dir(path)
    } else {
        Target::File(path)
    }
}

pub(super) fn effect(fx: Fx) -> Step {
    Step::Edit(EditOp::Effect(fx))
}

/// `keys` 的参数：只认 `-h`。
fn parse_keys_command(rest: &[OsString]) -> Result<Command, String> {
    match rest.first() {
        None => Ok(Command::Keys),
        Some(arg) if matches!(arg.to_str(), Some("-h" | "--help")) => Ok(Command::Help),
        Some(arg) => Err(tr_fmt!("keys：不认识的参数“{}”", arg.to_string_lossy())),
    }
}

/// `register` 与 `unregister` 的参数：只认 `-h`，`register` 另认 `--no-settings`。
fn parse_register_command(name: &str, rest: &[OsString]) -> Result<Command, String> {
    let mut open_settings = true;
    for arg in rest {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("--no-settings") if name == "register" => open_settings = false,
            _ => {
                let shown = arg.to_string_lossy();
                return Err(tr_fmt!(
                    "{name}：不认识的参数“{shown}”",
                    name = name,
                    shown = shown
                ));
            }
        }
    }
    Ok(if name == "register" {
        Command::Register { open_settings }
    } else {
        Command::Unregister
    })
}

/// `set-default` 的参数：格式（组合名、格式名或扩展名，前面加 - 是去掉），或者 `--undo`、`--list`、
/// `--no-settings`。带 - 的词也是格式，所以只有这几个选项名是选项，别的一律当格式读（读不懂就说不认识）。
fn parse_set_default_command(rest: &[OsString]) -> Result<Command, String> {
    let (mut undo, mut list, mut open_settings) = (false, false, true);
    let mut words: Vec<&str> = Vec::new();
    for arg in rest {
        let Some(text) = arg.to_str() else {
            return Err(tr_fmt!("set-default：看不懂“{}”", arg.to_string_lossy()));
        };
        match text {
            "-h" | "--help" => return Ok(Command::Help),
            "--undo" => undo = true,
            "--list" => list = true,
            "--no-settings" => open_settings = false,
            // 格式前面只有一个 -（去掉）；两个 - 的只可能是写错的选项
            word if word.starts_with("--") => {
                return Err(tr_fmt!(
                    "set-default：不认识的选项“{word}”（词前面一个 - 是去掉某个格式，如 -gif）",
                    word = word
                ))
            }
            word => words.push(word),
        }
    }
    let action = match (undo, list) {
        (true, true) => return Err(tr("set-default：--undo 与 --list 不能一起用").into()),
        (true, false) | (false, true) if !words.is_empty() => {
            let option = if undo { "--undo" } else { "--list" };
            return Err(tr_fmt!(
                "set-default：{option} 后面不用写格式",
                option = option
            ));
        }
        (true, false) => DefaultAction::Undo,
        (false, true) => DefaultAction::List,
        (false, false) if words.is_empty() => DefaultAction::Claim(None),
        (false, false) => {
            let expr = words.join(" ");
            choice::parse(&expr).map_err(|why| tr_fmt!("set-default：{why}", why = why))?;
            DefaultAction::Claim(Some(choice::normalize(&expr)))
        }
    };
    Ok(Command::SetDefault {
        action,
        open_settings,
    })
}

/// 解析整条命令行（含第一个参数，即子命令）。
pub fn parse(args: &[OsString]) -> Result<Command, String> {
    match args.first().and_then(|a| a.to_str()) {
        Some("convert") => {}
        Some("ocr") => return ocr::parse(&args[1..]),
        Some("frames") => return frames::parse(&args[1..]),
        Some("pin") => return pin::parse(&args[1..]),
        Some("rename") => return rename::parse(&args[1..]),
        Some("keys") => return parse_keys_command(&args[1..]),
        Some("config") => return settings::parse(&args[1..]),
        Some(name @ ("register" | "unregister")) => {
            return parse_register_command(name, &args[1..])
        }
        Some("set-default") => return parse_set_default_command(&args[1..]),
        Some("help" | "-h" | "--help") => return Ok(Command::Help),
        Some("-V" | "--version") => return Ok(Command::Version),
        _ => return Err(tr("不认识的命令（用 pikna --help 查看用法）").into()),
    }
    let mut job = Job {
        inputs: Vec::new(),
        target: Target::Beside,
        format: None,
        quality: Options::default().jpeg_quality,
        webp_lossless: true,
        #[cfg(feature = "avif-out")]
        avif_speed: 6,
        sampling: Sampling::default(),
        progressive: false,
        max_bytes: None,
        comment: None,
        colors: None,
        dither: false,
        png_level: PngLevel::default(),
        steps: Vec::new(),
        conflict: Conflict::Rename,
        pages: Pages::default(),
        strip: false,
        strip_location: false,
        jobs: None,
    };
    let (mut overwrite, mut skip_existing) = (false, false);
    // 色彩校正的各选项合成一步，占第一个出现的位置
    let mut adjust = Adjust::NEUTRAL;
    let mut adjust_at: Option<usize> = None;
    // 明暗域的两个选项（阴影、高光）同样合成一步
    let (mut shadows, mut highlights) = (0, 0);
    let mut tone_at: Option<usize> = None;
    // 水印的一族选项同样合成一步
    let mut wm = WatermarkSpec::default();
    let mut wm_at: Option<usize> = None;
    let mut at = 1;
    let mut only_inputs = false;
    while at < args.len() {
        let arg = &args[at];
        at += 1;
        let text = arg.to_str().filter(|t| t.len() > 1 && t.starts_with('-'));
        let Some(text) = text.filter(|_| !only_inputs) else {
            job.inputs.push(arg.clone());
            continue;
        };
        if text == "--" {
            only_inputs = true;
            continue;
        }
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (text, None),
        };
        // 取出参数文字（每个要参数的选项都会走到这里）
        macro_rules! arg_text {
            () => {{
                let v = take(args, &mut at, name, inline)?;
                as_text(name, &v)?.to_string()
            }};
        }
        match name {
            "-h" | "--help" => return Ok(Command::Help),
            "-o" | "--output" => job.target = target_from(&take(args, &mut at, name, inline)?),
            "-f" | "--format" => {
                let t = arg_text!();
                job.format = Some(Format::from_ext(&t).ok_or_else(|| {
                    let all: Vec<&str> = Format::ALL.iter().map(|f| f.exts()[0]).collect();
                    tr_fmt!(
                        "-f：不认识的格式“{t}”（可用：{all}）",
                        all = all.join(" "),
                        t = t
                    )
                })?);
            }
            "-q" | "--quality" => job.quality = integer(name, &arg_text!(), 1, 100)? as u8,
            "--max-size" => job.max_bytes = Some(parse_size(name, &arg_text!())?),
            "--sampling" => job.sampling = parse_sampling(name, &arg_text!())?,
            "--progressive" => job.progressive = true,
            "--webp-lossy" => job.webp_lossless = false,
            #[cfg(feature = "avif-out")]
            "--avif-speed" => job.avif_speed = integer(name, &arg_text!(), 1, 10)? as u8,
            "--comment" => job.comment = Some(parse_comment(name, arg_text!())?),
            "--colors" => job.colors = Some(integer(name, &arg_text!(), 2, 256)? as u16),
            "--dither" => job.dither = true,
            "--png-level" => job.png_level = parse_png_level(name, &arg_text!())?,
            "--overwrite" => overwrite = true,
            "--skip-existing" => skip_existing = true,
            "--strip" => job.strip = true,
            "--strip-location" => job.strip_location = true,
            "--page" => job.pages = parse_pages(name, &arg_text!())?,
            "-j" | "--jobs" => job.jobs = Some(integer(name, &arg_text!(), 1, 64)? as usize),
            "--resize" => job.steps.push(parse_resize(&arg_text!())?),
            "--fit" => job.steps.push(parse_fit(&arg_text!())?),
            "--crop" => job.steps.push(parse_crop(&arg_text!())?),
            "--rotate" => job.steps.extend(canvas::parse_rotate(&arg_text!())?),
            "--flip" => job.steps.push(parse_flip(&arg_text!())?),
            "--blur" => {
                let r = number(name, &arg_text!(), 0.1, 50.0)?;
                job.steps.push(effect(Fx::Blur {
                    radius: (r * 10.0).round() as u32,
                }));
            }
            "--sharpen" => job.steps.push(parse_sharpen(&arg_text!())?),
            "--brightness" | "--contrast" | "--gamma" | "--saturation" | "--hue" => {
                let t = arg_text!();
                match name {
                    "--brightness" => adjust.brightness = integer(name, &t, -100, 100)? as i32,
                    "--contrast" => adjust.contrast = integer(name, &t, -100, 100)? as i32,
                    "--gamma" => {
                        adjust.gamma = (number(name, &t, 0.1, 3.0)? * 100.0).round() as u32
                    }
                    "--saturation" => adjust.saturation = integer(name, &t, -100, 100)? as i32,
                    _ => adjust.hue = integer(name, &t, -180, 180)? as i32,
                }
                if adjust_at.is_none() {
                    adjust_at = Some(job.steps.len());
                    job.steps.push(effect(Fx::Adjust(Adjust::NEUTRAL)));
                }
            }
            "--gray" | "--grey" => job.steps.push(effect(Fx::Grayscale)),
            "--sepia" => job.steps.push(effect(Fx::Sepia)),
            "--invert" => job.steps.push(effect(Fx::Invert)),
            "--emboss" => job.steps.push(effect(Fx::Emboss)),
            "--edges" => job.steps.push(effect(Fx::Edges)),
            "--pixelate" => {
                let block = integer(name, &arg_text!(), 2, 256)? as u32;
                job.steps.push(effect(Fx::Pixelate { block }));
            }
            "--posterize" => {
                let levels = integer(name, &arg_text!(), 2, 255)? as u32;
                job.steps.push(effect(Fx::Posterize { levels }));
            }
            "--expand" => job.steps.push(canvas::parse_expand(&arg_text!())?),
            "--pad" => job.steps.push(canvas::parse_pad(&arg_text!())?),
            "--equalize" => job.steps.push(effect(Fx::Equalize)),
            "--denoise" => job.steps.push(effects::parse_denoise(&arg_text!())?),
            "--soft-focus" => job.steps.push(effects::parse_soft_focus(&arg_text!())?),
            "--diffuse" => job.steps.push(effects::parse_diffuse(&arg_text!())?),
            "--oil-paint" => job.steps.push(effects::parse_oil_paint(&arg_text!())?),
            "--tint" => job.steps.push(effects::parse_tint(&arg_text!())?),
            "--replace-color" => job.steps.push(effects::parse_replace_color(&arg_text!())?),
            "--levels" => job.steps.push(effects::parse_levels(&arg_text!())?),
            "--auto-levels" => job.steps.push(effect(Fx::AutoLevels)),
            "--shadows" | "--highlights" => {
                let v = integer(name, &arg_text!(), -100, 100)? as i32;
                if name == "--shadows" {
                    shadows = v;
                } else {
                    highlights = v;
                }
                if tone_at.is_none() {
                    tone_at = Some(job.steps.len());
                    job.steps.push(effect(Fx::Tone {
                        shadows: 0,
                        highlights: 0,
                    }));
                }
            }
            "--balance" => job.steps.push(effects::parse_balance(&arg_text!())?),
            "--watermark-text" => {
                wm.text = Some(arg_text!());
                if wm_at.is_none() {
                    wm_at = Some(job.steps.len());
                    job.steps.push(Step::Fit {
                        max: 1,
                        filter: Filter::Nearest,
                    });
                }
            }
            "--watermark-image" => {
                let v = take(args, &mut at, name, inline)?;
                wm.image = Some(PathBuf::from(v));
                if wm_at.is_none() {
                    wm_at = Some(job.steps.len());
                    job.steps.push(Step::Fit {
                        max: 1,
                        filter: Filter::Nearest,
                    });
                }
            }
            "--watermark-position" => {
                wm.position = Some(parse_watermark_pos(&arg_text!())?);
            }
            "--watermark-opacity" => wm.opacity = Some(integer(name, &arg_text!(), 1, 100)? as u8),
            "--watermark-margin" => wm.margin = Some(integer(name, &arg_text!(), 0, 4096)? as i32),
            "--watermark-font-size" => {
                wm.font_size = Some(integer(name, &arg_text!(), 4, 256)? as u32)
            }
            "--watermark-color" => wm.color = Some(parse_watermark_color(&arg_text!())?),
            "--watermark-scale" => wm.scale = Some(integer(name, &arg_text!(), 1, 400)? as u32),
            other => {
                return Err(tr_fmt!(
                    "不认识的选项 {other}（用 pikna --help 查看用法）",
                    other = other
                ))
            }
        }
    }
    if let Some(i) = adjust_at {
        job.steps[i] = effect(Fx::Adjust(adjust));
    }
    if let Some(i) = tone_at {
        job.steps[i] = effect(Fx::Tone {
            shadows,
            highlights,
        });
    }
    if wm.touched() {
        let step = wm.build()?;
        match wm_at {
            Some(i) => job.steps[i] = step,
            // 只写了修饰没写内容：build 已经报错，这里到不了
            None => return Err(tr("水印的修饰（位置、不透明度……）写了一大堆，却没有 --watermark-text 或 --watermark-image").into()),
        }
    }
    job.conflict = match (overwrite, skip_existing) {
        (true, true) => return Err(tr("--overwrite 与 --skip-existing 不能同时使用").into()),
        (true, false) => Conflict::Overwrite,
        (false, true) => Conflict::Skip,
        (false, false) => Conflict::Rename,
    };
    if job.inputs.is_empty() {
        return Err(tr("没有指定输入文件（用 pikna --help 查看用法）").into());
    }
    Ok(Command::Convert(job))
}
