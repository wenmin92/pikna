//! 轻量模糊测试：把样本截断、改字节、拼接之后交给解码器，
//! 要求它们遇到坏数据只返回错误——不 panic、不跑上很久、解出来的图尺寸与像素数对得上。
//!
//! 变异是确定的（固定种子）：出了问题，失败信息里写明是哪个样本的哪一种变异，
//! 并把那份数据存进临时目录，可以原样重现。想挖得更深，把环境变量 `IMAGO_FUZZ_ROUNDS`
//! 设成更大的数（默认 1；每一轮换一批新的随机变异）。
//!
//! 如果测试进程直接消失了（栈溢出、内存耗尽这类 panic 之外的崩溃，没法在进程内兜住），
//! 设上环境变量 `IMAGO_FUZZ_TRACE=1` 再跑一遍：它改成单线程，并在每次解码之前把当前数据
//! 写到临时目录的 `imago-fuzz-last.bin`（说明在 `imago-fuzz-last.txt`），崩溃时留下的就是元凶。
//!
//! 程序里每个把文件交给解码器的工作线程都有 `guard` 兜底（见 `crate::guard`），第三方库漏网的
//! panic 不会拖垮进程；但这里仍然要求零 panic：被兜住的 panic 也意味着那张图打不开，
//! 往往还意味着一处能修的缺陷。

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use imago_raster::Bitmap;

use super::{decode_hint, jpeg_with_orientation, Decoded, MAX_PIXELS};
use crate::encode::{self, Format, Frame, Options};
use crate::guard;
use crate::meta::testkit::icc_profile;
use crate::meta::Metadata;

/// 解一份数据最多允许多久；超过就算“跑上很久”。声称的画布再大，解码也是线性的、几秒之内的事，
/// 这个上限是留给死循环、平方级膨胀这类问题的，所以放得很宽（慢机器、并行跑测试都不该误报）。
const SLOW: Duration = Duration::from_secs(20);
/// 原样本解一次超过这么久，就算“重样本”，变异只取 `HEAVY_THIN` 分之一。
const HEAVY: Duration = Duration::from_millis(10);
const HEAVY_THIN: usize = 8;

/// “文件头”的长度：这一段里的每个字节都单独翻位试一遍（宽高、长度、偏移、标志位都在这里）。
const HEADER: usize = 160;
/// 每个样本每一轮的随机变异次数。
const RANDOM_BYTES: usize = 300;
const STOMPS: usize = 300;
const BURSTS: usize = 100;
const FILLS: usize = 100;
const SPLICES: usize = 60;
const APPENDS: usize = 10;

/// 宽高、长度、偏移这类字段常见的坏值。
const EDGE_VALUES: [u32; 12] = [
    0,
    1,
    2,
    0x7F,
    0x80,
    0xFF,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
];

// ───────────────────────────── 变异 ─────────────────────────────

/// 确定性的伪随机数（xorshift64*）：测试要可重复。
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// `0..n` 里的一个数；`n` 不能是 0。
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// 对样本做了什么（出问题时用 `Debug` 写进报告；字段除此之外没有别的读者）。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
enum Edit {
    Cut {
        at: usize,
    },
    Flip {
        at: usize,
        mask: u8,
    },
    Set {
        at: usize,
        value: u8,
    },
    Stomp {
        at: usize,
        width: usize,
        value: u32,
        big_endian: bool,
    },
    Burst {
        at: usize,
        count: usize,
    },
    Fill {
        at: usize,
        count: usize,
        value: u8,
    },
    Insert {
        from: usize,
        count: usize,
        to: usize,
    },
    Remove {
        at: usize,
        count: usize,
    },
    Append {
        count: usize,
    },
}

/// 一个整数按宽度（2 或 4 字节）与字节序写成字节。
fn int_bytes(value: u32, width: usize, big_endian: bool) -> Vec<u8> {
    let all = if big_endian {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    };
    if width == 2 {
        // 取低 16 位：大端在后两个字节，小端在前两个
        if big_endian {
            all[2..].to_vec()
        } else {
            all[..2].to_vec()
        }
    } else {
        all.to_vec()
    }
}

/// 把 `original` 变出一大批坏数据，一份一份交给 `visit`。
///
/// `thin` 是“稀疏程度”：1 为全量；解一份数据本身就很慢的样本用更大的数，各类变异都只取 1/`thin`。
fn mutate(original: &[u8], rng: &mut Rng, thin: usize, visit: &mut dyn FnMut(Edit, &[u8])) {
    let len = original.len();
    if len == 0 {
        return;
    }
    let share = |count: usize| (count / thin).max(1);
    // 截断：开头的每个长度都试，往后等距取样，再加上“只差最后一个字节”
    let head = len.min(64);
    let stride = (len / 150).max(1) * thin;
    for at in (0..head)
        .step_by(thin)
        .chain((head..len).step_by(stride))
        .chain([len - 1])
    {
        visit(Edit::Cut { at }, &original[..at]);
    }
    let mut buf = original.to_vec();
    // 文件头：每个字节分别翻几种位
    let mut n = 0;
    for at in 0..len.min(HEADER) {
        for mask in [0x01, 0x80, 0xFF] {
            n += 1;
            if (n - 1) % thin != 0 {
                continue;
            }
            buf[at] ^= mask;
            visit(Edit::Flip { at, mask }, &buf);
            buf[at] ^= mask;
        }
    }
    // 全文件随机改一个字节
    for _ in 0..share(RANDOM_BYTES) {
        let at = rng.below(len);
        let value = rng.next() as u8;
        let old = std::mem::replace(&mut buf[at], value);
        visit(Edit::Set { at, value }, &buf);
        buf[at] = old;
    }
    // 在随机位置盖上边界整数
    for _ in 0..share(STOMPS) {
        let width = if rng.next() & 1 == 0 { 2 } else { 4 };
        if len < width {
            continue;
        }
        let at = rng.below(len - width + 1);
        let value = EDGE_VALUES[rng.below(EDGE_VALUES.len())];
        let big_endian = rng.next() & 1 == 0;
        let saved = buf[at..at + width].to_vec();
        buf[at..at + width].copy_from_slice(&int_bytes(value, width, big_endian));
        let value = if width == 2 { value & 0xFFFF } else { value };
        visit(
            Edit::Stomp {
                at,
                width,
                value,
                big_endian,
            },
            &buf,
        );
        buf[at..at + width].copy_from_slice(&saved);
    }
    // 连着几个字节全换成随机的
    for _ in 0..share(BURSTS) {
        let count = 2 + rng.below(7);
        if len < count {
            continue;
        }
        let at = rng.below(len - count + 1);
        let saved = buf[at..at + count].to_vec();
        for byte in &mut buf[at..at + count] {
            *byte = rng.next() as u8;
        }
        visit(Edit::Burst { at, count }, &buf);
        buf[at..at + count].copy_from_slice(&saved);
    }
    // 一段全 0 或全 0xFF
    for _ in 0..share(FILLS) {
        let count = 1 + rng.below(len.min(16));
        let at = rng.below(len - count + 1);
        let value = if rng.next() & 1 == 0 { 0x00 } else { 0xFF };
        let saved = buf[at..at + count].to_vec();
        buf[at..at + count].fill(value);
        visit(Edit::Fill { at, count, value }, &buf);
        buf[at..at + count].copy_from_slice(&saved);
    }
    // 结构错位：把一段复制到别处，或者整段删掉
    for _ in 0..share(SPLICES) {
        let count = 1 + rng.below(len.min(64));
        let from = rng.below(len - count + 1);
        let to = rng.below(len + 1);
        let mut spliced = original.to_vec();
        spliced.splice(to..to, original[from..from + count].iter().copied());
        visit(Edit::Insert { from, count, to }, &spliced);
        let at = rng.below(len - count + 1);
        let mut removed = original.to_vec();
        removed.drain(at..at + count);
        visit(Edit::Remove { at, count }, &removed);
    }
    // 末尾多出一些垃圾
    for _ in 0..share(APPENDS) {
        let count = 1 + rng.below(64);
        let mut longer = original.to_vec();
        longer.extend((0..count).map(|_| rng.next() as u8));
        visit(Edit::Append { count }, &longer);
    }
}

// ───────────────────────────── 样本 ─────────────────────────────

struct Sample {
    /// 文件名；扩展名也交给解码器（TGA 没有文件头，靠它认）。
    name: String,
    data: Vec<u8>,
}

/// `tests/fixtures/` 里的全部样本：新放进去的文件自动加入。
fn fixtures() -> Vec<Sample> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .expect("样本目录读不了")
        .map(|entry| entry.expect("样本目录项读不了"))
        // 子目录（`icc/` 里的是配置文件，不是图）不算
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| {
            let name = entry.file_name();
            name.into_string().expect("样本文件名不是 UTF-8")
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let data = fs::read(dir.join(&name)).expect("样本读不了");
            Sample { name, data }
        })
        .collect()
}

/// 每个像素颜色都不同的不透明图。
fn distinct(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

/// 小端 EXIF：方向 = 6，后面还有厂商字符串与一个子 IFD（里面是 EXIF 版本号）。
fn exif_blob() -> Vec<u8> {
    let mut t = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
    t.extend([3, 0]); // IFD0 有 3 个条目，从偏移 10 起
    t.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]); // 方向 = 6
    t.extend([0x0F, 0x01, 2, 0, 6, 0, 0, 0, 50, 0, 0, 0]); // 厂商：6 字节 ASCII，数据在偏移 50
    t.extend([0x69, 0x87, 4, 0, 1, 0, 0, 0, 60, 0, 0, 0]); // EXIF 子 IFD 在偏移 60
    t.extend([0, 0, 0, 0]); // 没有下一个 IFD
    t.extend(b"imago\0"); // 偏移 50
    t.extend([0; 4]); // 补到偏移 60
    t.extend([
        1, 0, 0x00, 0x90, 7, 0, 4, 0, 0, 0, b'0', b'2', b'3', b'0', 0, 0, 0, 0,
    ]);
    t
}

fn bytes_of(bmp: &Bitmap, format: Format, meta: Option<Metadata>) -> Vec<u8> {
    let frame = [Frame {
        bmp,
        delay: Duration::ZERO,
    }];
    let opts = Options {
        meta: meta.map(Arc::new),
        ..Options::default()
    };
    encode::encode(&frame, format, &opts).expect("样本编码失败")
}

fn png_of(
    color: ::png::ColorType,
    depth: ::png::BitDepth,
    (w, h): (u32, u32),
    data: &[u8],
    palette: Option<(&[u8], &[u8])>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = ::png::Encoder::new(&mut out, w, h);
    enc.set_color(color);
    enc.set_depth(depth);
    if let Some((colors, alpha)) = palette {
        enc.set_palette(colors.to_vec());
        enc.set_trns(alpha.to_vec());
    }
    enc.write_header()
        .and_then(|mut writer| writer.write_image_data(data))
        .expect("PNG 样本编码失败");
    out
}

/// 三帧的 APNG：整幅底图；一块半透明的子矩形（处置方式“恢复到上一帧”）；
/// 最后一帧盖在左上角（Over 混合，处置方式“清成背景”）。
fn apng() -> Vec<u8> {
    let (w, h) = (16u32, 8u32);
    let mut out = Vec::new();
    let mut enc = ::png::Encoder::new(&mut out, w, h);
    enc.set_color(::png::ColorType::Rgba);
    enc.set_depth(::png::BitDepth::Eight);
    enc.set_animated(3, 0).expect("APNG 样本");
    let mut writer = enc.write_header().expect("APNG 样本");
    let mut frame =
        |delay: u16, size: (u32, u32), at: (u32, u32), dispose, blend, rgba: [u8; 4]| {
            writer.set_frame_delay(1, delay).unwrap();
            // 位置与尺寸各自检查“是否出了画布”：先缩到 1×1，改位置不会撞上旧尺寸
            writer.set_frame_dimension(1, 1).unwrap();
            writer.set_frame_position(at.0, at.1).unwrap();
            writer.set_frame_dimension(size.0, size.1).unwrap();
            writer.set_dispose_op(dispose).unwrap();
            writer.set_blend_op(blend).unwrap();
            let pixels = (size.0 * size.1) as usize;
            writer.write_image_data(&rgba.repeat(pixels)).unwrap();
        };
    frame(
        10,
        (16, 8),
        (0, 0),
        ::png::DisposeOp::None,
        ::png::BlendOp::Source,
        [200, 30, 30, 255],
    );
    frame(
        20,
        (8, 4),
        (4, 2),
        ::png::DisposeOp::Previous,
        ::png::BlendOp::Source,
        [30, 200, 30, 128],
    );
    frame(
        30,
        (16, 2),
        (0, 0),
        ::png::DisposeOp::Background,
        ::png::BlendOp::Over,
        [30, 30, 200, 100],
    );
    writer.finish().expect("APNG 样本");
    out
}

/// 自己造的样本：覆盖 `tests/fixtures/` 里没有的路径——带 EXIF / ICC 的各种容器、APNG、调色板与 16 位 PNG。
fn generated() -> Vec<Sample> {
    let bmp = distinct(24, 16);
    let meta = || Metadata {
        exif: Some(exif_blob()),
        icc: Some(icc_profile(b"RGB ", 600, 0x5A)),
        ..Metadata::default()
    };
    let mut samples = vec![
        ("meta.png", bytes_of(&bmp, Format::Png, Some(meta()))),
        ("meta.jpg", bytes_of(&bmp, Format::Jpeg, Some(meta()))),
        // 7 万字节的配置文件：APP2 装不下，拆成两段，段号与段数都能被改坏
        (
            "icc-two-segments.jpg",
            bytes_of(
                &bmp,
                Format::Jpeg,
                Some(Metadata {
                    exif: None,
                    icc: Some(icc_profile(b"RGB ", 70_000, 0x33)),
                    ..Metadata::default()
                }),
            ),
        ),
        ("apng.png", apng()),
        (
            "orientation-6.jpg",
            jpeg_with_orientation(include_bytes!("../../tests/fixtures/gradient.jpg"), 6),
        ),
    ];
    #[cfg(feature = "webp")]
    samples.push(("meta.webp", bytes_of(&bmp, Format::Webp, Some(meta()))));
    let pattern = |n: usize| (0..n).map(|i| (i * 7) as u8).collect::<Vec<u8>>();
    // 4 位索引最多 16 种颜色
    let palette: Vec<u8> = (0..16u8)
        .flat_map(|i| [i * 16, 255 - i * 16, i * 8])
        .collect();
    samples.push((
        "indexed-4bit.png",
        png_of(
            ::png::ColorType::Indexed,
            ::png::BitDepth::Four,
            (16, 8),
            &pattern(64),
            Some((&palette, &[255, 128, 0])),
        ),
    ));
    samples.push((
        "gray-alpha-16bit.png",
        png_of(
            ::png::ColorType::GrayscaleAlpha,
            ::png::BitDepth::Sixteen,
            (16, 8),
            &pattern(16 * 8 * 4),
            None,
        ),
    ));
    samples.push((
        "rgb-16bit.png",
        png_of(
            ::png::ColorType::Rgb,
            ::png::BitDepth::Sixteen,
            (16, 8),
            &pattern(16 * 8 * 6),
            None,
        ),
    ));
    samples
        .into_iter()
        .map(|(name, data)| Sample {
            name: name.to_string(),
            data,
        })
        .collect()
}

// ───────────────────────────── 检查 ─────────────────────────────

fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
}

/// 解出来的图至少要自洽：有帧，尺寸合理，像素数与尺寸对得上。
fn sane(d: &Decoded) -> Result<(), String> {
    if d.frames.is_empty() {
        return Err("解码成功却一帧都没有".into());
    }
    for (i, f) in d.frames.iter().enumerate() {
        let b = &f.bmp;
        let area = b.w.checked_mul(b.h);
        if b.w == 0 || b.h == 0 || area.is_none_or(|n| n > MAX_PIXELS) {
            return Err(format!("第 {i} 帧的尺寸 {}×{} 不合理", b.w, b.h));
        }
        if Some(b.px.len()) != area {
            return Err(format!(
                "第 {i} 帧尺寸 {}×{} 与像素数 {} 对不上",
                b.w,
                b.h,
                b.px.len()
            ));
        }
    }
    Ok(())
}

/// 把数据交给内置解码器（与 RAW 预览提取器）：错误随便，其余要自洽。
fn exercise(data: &[u8], ext: Option<&str>) -> Result<(), String> {
    if let Ok(decoded) = decode_hint(data, ext) {
        sane(&decoded)?;
        // 带着配置文件的图（连同被改坏的配置文件），换算色彩这一步也不能出岔子
        sane(&super::into_srgb(decoded))?;
    }
    #[cfg(feature = "raw")]
    if let Ok(decoded) = super::raw::decode_bytes(data) {
        sane(&decoded)?;
    }
    Ok(())
}

/// 解一份数据：panic、过慢、解出自相矛盾的图都算问题，返回原因。
fn check(data: &[u8], ext: Option<&str>) -> Result<(), String> {
    let started = Instant::now();
    guard::run_fallible("解码", || exercise(data, ext))?;
    match started.elapsed() {
        took if took > SLOW => Err(format!("耗时 {took:.1?}，超过 {SLOW:?}")),
        _ => Ok(()),
    }
}

/// 同一类问题只报一次：把原因里的数字抹掉再比较（panic 信息里常带着下标、长度）。
fn gist(why: &str) -> String {
    why.chars().filter(|c| !c.is_ascii_digit()).collect()
}

struct Finding {
    sample: String,
    edit: Edit,
    why: String,
    /// 同一类问题出现了多少次。
    times: usize,
    /// 第一份触发它的数据存在哪里。
    dump: PathBuf,
}

fn tracing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("IMAGO_FUZZ_TRACE").is_some())
}

/// 留下“正要解的那份数据”：进程若因 panic 之外的原因崩了，它就是元凶。
fn trace(sample: &Sample, edit: Edit, data: &[u8]) {
    if tracing() {
        let dir = std::env::temp_dir();
        let _ = fs::write(dir.join("imago-fuzz-last.bin"), data);
        let _ = fs::write(
            dir.join("imago-fuzz-last.txt"),
            format!("{}：{edit:?}", sample.name),
        );
    }
}

fn save(sample: &str, n: usize, data: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("imago-fuzz-{sample}-{n}.bin"));
    let _ = fs::write(&path, data);
    path
}

/// 同一个样本、同一轮永远得到同一批变异。
fn seed_of(name: &str, round: u64) -> u64 {
    let hash = name.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    hash ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// 解原样本要多久（取两次里快的那次，免得线程池第一次启动之类的一次性开销算进去）。
fn baseline(sample: &Sample, ext: Option<&str>) -> Duration {
    (0..2)
        .map(|_| {
            let started = Instant::now();
            let _ = exercise(&sample.data, ext);
            started.elapsed()
        })
        .min()
        .unwrap_or_default()
}

fn fuzz_one(sample: &Sample, rounds: u64) -> Vec<Finding> {
    let ext = extension(&sample.name);
    let mut found: Vec<Finding> = Vec::new();
    // 解一份就要几十毫秒的样本（比如有损的 JPEG XL）拿全量变异去试要跑上几十秒：只取一部分
    let thin = if baseline(sample, ext.as_deref()) > HEAVY {
        HEAVY_THIN
    } else {
        1
    };
    for round in 0..rounds {
        let mut rng = Rng::new(seed_of(&sample.name, round));
        mutate(&sample.data, &mut rng, thin, &mut |edit, data| {
            trace(sample, edit, data);
            let Err(why) = check(data, ext.as_deref()) else {
                return;
            };
            let key = gist(&why);
            if let Some(known) = found.iter_mut().find(|f| gist(&f.why) == key) {
                known.times += 1;
                return;
            }
            found.push(Finding {
                sample: sample.name.clone(),
                edit,
                why,
                times: 1,
                dump: save(&sample.name, found.len(), data),
            });
        });
    }
    found
}

/// 用一组线程把所有样本各跑一遍。
fn fuzz(samples: &[Sample], rounds: u64) -> Vec<Finding> {
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    let workers = if tracing() {
        1
    } else {
        thread::available_parallelism()
            .map_or(2, |n| n.get())
            .min(8)
    };
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let Some(sample) = samples.get(next.fetch_add(1, Ordering::Relaxed)) else {
                    return;
                };
                let findings = fuzz_one(sample, rounds);
                found
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(findings);
            });
        }
    });
    let mut all = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    all.sort_by(|a, b| a.sample.cmp(&b.sample));
    all
}

fn rounds() -> u64 {
    std::env::var("IMAGO_FUZZ_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

fn assert_clean(findings: &[Finding]) {
    if findings.is_empty() {
        return;
    }
    let mut report = String::new();
    for f in findings {
        let _ = writeln!(
            report,
            "- {}：{:?}\n  {}（同类共 {} 次）\n  数据存在 {}",
            f.sample,
            f.edit,
            f.why,
            f.times,
            f.dump.display()
        );
    }
    panic!("模糊测试发现 {} 类问题：\n{report}", findings.len());
}

// ───────────────────────────── 测试 ─────────────────────────────

#[test]
fn bundled_samples_survive_mutation() {
    let samples = fixtures();
    assert!(samples.len() >= 30, "样本少得不对劲：{}", samples.len());
    assert_clean(&fuzz(&samples, rounds()));
}

#[test]
fn generated_samples_survive_mutation() {
    assert_clean(&fuzz(&generated(), rounds()));
}

#[test]
fn generated_samples_are_valid_to_begin_with() {
    for sample in generated() {
        let d = decode_hint(&sample.data, extension(&sample.name).as_deref())
            .unwrap_or_else(|e| panic!("{}：{e:?}", sample.name));
        sane(&d).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        match sample.name.as_str() {
            "apng.png" => assert_eq!(d.frames.len(), 3, "{}", sample.name),
            "icc-two-segments.jpg" => {
                assert_eq!(d.meta.icc.as_ref().map(Vec::len), Some(70_000));
            }
            "orientation-6.jpg" => assert!((d.frames[0].bmp.w, d.frames[0].bmp.h) != (0, 0)),
            name if name.starts_with("meta.") => {
                assert!(d.meta.exif.is_some(), "{name}: EXIF");
                assert!(d.meta.icc.is_some(), "{name}: ICC");
            }
            _ => {}
        }
    }
}

#[test]
fn mutations_are_reproducible_and_actually_change_the_data() {
    let original: Vec<u8> = (0..200u8).collect();
    let collect = |seed: u64, thin: usize| {
        let mut seen: Vec<(String, Vec<u8>)> = Vec::new();
        mutate(&original, &mut Rng::new(seed), thin, &mut |edit, data| {
            seen.push((format!("{edit:?}"), data.to_vec()));
        });
        seen
    };
    let (a, b) = (collect(7, 1), collect(7, 1));
    assert_eq!(a, b, "同一个种子应得到同一批变异");
    assert_ne!(a, collect(8, 1), "换种子应得到另一批");
    assert!(a.len() > 1500, "变异太少：{}", a.len());
    // 随机取的新值偶尔恰好等于旧值，所以允许极少数“没改动”的，但不能成批
    let unchanged = a.iter().filter(|(_, data)| *data == original).count();
    assert!(unchanged * 100 < a.len(), "{unchanged} 个变异什么也没改");
    // 稀疏模式：各类变异都还在，只是各取一部分
    let thin = collect(7, HEAVY_THIN);
    assert!(
        thin.len() * 4 < a.len() && thin.len() > 100,
        "稀疏后 {} 个，全量 {} 个",
        thin.len(),
        a.len()
    );
    let kinds = |seen: &[(String, Vec<u8>)]| {
        let mut names: Vec<&str> = seen
            .iter()
            .map(|(edit, _)| edit.split(' ').next().unwrap_or_default())
            .collect();
        names.sort_unstable();
        names.dedup();
        names.len()
    };
    assert_eq!(kinds(&thin), kinds(&a), "稀疏后有的变异种类消失了");
}

#[test]
fn the_checker_shrugs_off_garbage_but_rejects_inconsistent_pictures() {
    let garbage: [&[u8]; 4] = [&[], b"not an image at all", &[0xFF; 64], &[0; 64]];
    for data in garbage {
        for ext in [None, Some("png"), Some("tga"), Some("jpg")] {
            let outcome = check(data, ext);
            assert!(outcome.is_ok(), "{ext:?}: {outcome:?}");
        }
    }
    let frame = |bmp| super::Frame {
        bmp,
        delay: Duration::ZERO,
    };
    let picture = |bmp| Decoded::of(vec![frame(bmp)], "x", None);
    let good = Bitmap::from_argb(2, 2, vec![0; 4], true);
    assert!(sane(&picture(good)).is_ok());
    assert!(sane(&Decoded::of(Vec::new(), "x", None)).is_err());
    let short = Bitmap {
        w: 4,
        h: 4,
        px: vec![0; 3],
        opaque: true,
    };
    assert!(sane(&picture(short)).is_err());
    let empty = Bitmap {
        w: 0,
        h: 5,
        px: Vec::new(),
        opaque: true,
    };
    assert!(sane(&picture(empty)).is_err());
    assert_eq!(
        gist("index 12 out of range 34"),
        gist("index 5 out of range 7")
    );
}
