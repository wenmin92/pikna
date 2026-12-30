//! 交给贴图进程的数据：一串图，各自摆在哪里，再加整批共用的设置。
//!
//! 用最朴素的二进制排法（一律小端）：先是 16 字节的头，再是每张图一份。贴图进程只信这里读出来的东西，
//! 所以读的时候每个长度都先对照上限再去分配内存，输入被截断、被改坏都只是报错，不会崩，也不会白占几个 GB。
//!
//! ```text
//! 头      "PIKNAPIN" | 版本 u8 | 标志 u8（1 边框、2 总在最前）| 默认不透明度 u8 | 0 u8 | 张数 u32
//! 每张图  宽 u32 | 高 u32 | 标志 u8（1 全不透明、2 有位置、4 有倍率）| 不透明度 u8（0 是没有）| 0 u16
//!         | 位置 x i32 | y i32 | 倍率（千分之一）u32 | 标题的字节数 u32 | 标题（UTF-8）| 像素（宽×高 个 u32，预乘 ARGB）
//! ```

use std::io::{self, Read, Write};

use pikna_raster::Bitmap;

use super::{Options, Pin};
use crate::i18n::{reason, tr, tr_fmt};

const MAGIC: [u8; 8] = *b"PIKNAPIN";
const VERSION: u8 = 1;

/// 一次最多贴几张。
pub const MAX_PINS: usize = 32;
/// 一张图最多多少像素（8192×8192）。
pub const MAX_PIXELS: usize = 1 << 26;
/// 一批图加起来最多多少像素：贴图进程要把它们全放在内存里。
const MAX_TOTAL_PIXELS: usize = 1 << 27;
/// 标题最多多少字节。
const MAX_TITLE: usize = 512;
/// 倍率的千分之一的上限（100 倍）。
const MAX_MILLI: u32 = 100_000;

const BORDER: u8 = 1;
const ON_TOP: u8 = 2;

const OPAQUE: u8 = 1;
const HAS_AT: u8 = 2;
const HAS_ZOOM: u8 = 4;
const HAS_SCENE: u8 = 8;
/// Maximum encoded annotation scene payload attached to one pin (4 MiB).
const MAX_SCENE_BYTES: usize = 4 * 1024 * 1024;

/// 一次读写的像素数：不必为了转换字节序把整张图再复制一份。
const CHUNK: usize = 1 << 14;

/// 写出一批图。图的大小与张数超出上限时报错，什么也不写。
pub fn write(out: &mut impl Write, pins: &[Pin], options: Options) -> io::Result<()> {
    let bad = |why: String| io::Error::new(io::ErrorKind::InvalidInput, why);
    if pins.is_empty() || pins.len() > MAX_PINS {
        return Err(bad(tr_fmt!(
            "一次只能贴 1～{MAX_PINS} 张",
            MAX_PINS = MAX_PINS
        )));
    }
    let mut total = 0usize;
    for pin in pins {
        pin.check().map_err(bad)?;
        total = total.saturating_add(pin.bitmap.w.saturating_mul(pin.bitmap.h));
    }
    if total > MAX_TOTAL_PIXELS {
        return Err(bad(tr("一次贴的图加起来太大了").to_string()));
    }
    let mut flags = 0;
    if options.border {
        flags |= BORDER;
    }
    if options.on_top {
        flags |= ON_TOP;
    }
    out.write_all(&MAGIC)?;
    out.write_all(&[VERSION, flags, options.opacity, 0])?;
    out.write_all(&u32::try_from(pins.len()).unwrap_or(0).to_le_bytes())?;
    for pin in pins {
        write_pin(out, pin)?;
    }
    out.flush()
}

fn write_pin(out: &mut impl Write, pin: &Pin) -> io::Result<()> {
    let bitmap = &pin.bitmap;
    let mut flags = 0;
    if bitmap.opaque {
        flags |= OPAQUE;
    }
    if pin.at.is_some() {
        flags |= HAS_AT;
    }
    let thousandths = pin
        .zoom
        .filter(|z| z.is_finite() && *z > 0.0)
        .map(to_thousandths);
    if thousandths.is_some() {
        flags |= HAS_ZOOM;
    }
    let scene_bytes = if let Some(scene) = &pin.scene {
        if scene.is_empty() {
            None
        } else {
            let mut buf = Vec::new();
            scene.encode(&mut buf)?;
            if buf.len() <= MAX_SCENE_BYTES {
                flags |= HAS_SCENE;
                Some(buf)
            } else {
                None
            }
        }
    } else {
        None
    };
    let (x, y) = pin.at.unwrap_or((0, 0));
    let title = shortened(&pin.title);
    out.write_all(&(bitmap.w as u32).to_le_bytes())?;
    out.write_all(&(bitmap.h as u32).to_le_bytes())?;
    out.write_all(&[flags, pin.opacity.unwrap_or(0), 0, 0])?;
    out.write_all(&x.to_le_bytes())?;
    out.write_all(&y.to_le_bytes())?;
    out.write_all(&thousandths.unwrap_or(0).to_le_bytes())?;
    out.write_all(&(title.len() as u32).to_le_bytes())?;
    out.write_all(title.as_bytes())?;
    let mut bytes = Vec::with_capacity(CHUNK * 4);
    for chunk in bitmap.px.chunks(CHUNK) {
        bytes.clear();
        for px in chunk {
            bytes.extend_from_slice(&px.to_le_bytes());
        }
        out.write_all(&bytes)?;
    }
    if let Some(scene_bytes) = scene_bytes {
        out.write_all(&(scene_bytes.len() as u32).to_le_bytes())?;
        out.write_all(&scene_bytes)?;
    }
    Ok(())
}

/// 倍率按千分之一编码。
fn to_thousandths(zoom: f64) -> u32 {
    (zoom * 1000.0).round().clamp(1.0, f64::from(MAX_MILLI)) as u32
}

/// 标题截到上限以内（不把一个汉字切成两半）。
fn shortened(title: &str) -> &str {
    if title.len() <= MAX_TITLE {
        return title;
    }
    let mut end = MAX_TITLE;
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    &title[..end]
}

/// 读入一批图。数据不对（不是这个格式、被截断、超出上限）时说明原因。
pub fn read(input: &mut impl Read) -> Result<(Vec<Pin>, Options), String> {
    let mut head = [0u8; 16];
    input
        .read_exact(&mut head)
        .map_err(|e| tr_fmt!("读不到要贴的图：{}", describe(&e)))?;
    if head[..8] != MAGIC {
        return Err(tr("交来的不是要贴的图").to_string());
    }
    if head[8] != VERSION {
        return Err(tr_fmt!(
            "交图的程序与贴图的程序版本不一致（{found} 对 {VERSION}）",
            found = head[8],
            VERSION = VERSION
        ));
    }
    let flags = head[9];
    let options = Options {
        opacity: percent(head[10]).unwrap_or(100),
        border: flags & BORDER != 0,
        on_top: flags & ON_TOP != 0,
    };
    let count = u32::from_le_bytes([head[12], head[13], head[14], head[15]]) as usize;
    if count == 0 || count > MAX_PINS {
        return Err(tr_fmt!(
            "要贴 {count} 张图，一次只能贴 1～{MAX_PINS} 张",
            count = count,
            MAX_PINS = MAX_PINS
        ));
    }
    let mut pins = Vec::with_capacity(count);
    let mut total = 0usize;
    for index in 0..count {
        let pin = read_pin(input, &mut total)
            .map_err(|why| tr_fmt!("第 {index} 张：{why}", index = index + 1, why = why))?;
        pins.push(pin);
    }
    Ok((pins, options))
}

fn read_pin(input: &mut impl Read, total: &mut usize) -> Result<Pin, String> {
    let mut head = [0u8; 28];
    input
        .read_exact(&mut head)
        .map_err(|e| tr_fmt!("数据不全：{}", describe(&e)))?;
    let word = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (w, h) = (word(0) as usize, word(4) as usize);
    let pixels = w
        .checked_mul(h)
        .filter(|n| (1..=MAX_PIXELS).contains(n))
        .ok_or_else(|| tr_fmt!("图的大小不对（{w}×{h}）", w = w, h = h))?;
    *total = total.saturating_add(pixels);
    if *total > MAX_TOTAL_PIXELS {
        return Err(tr("图加起来太大了").to_string());
    }
    let flags = head[8];
    let at = (flags & HAS_AT != 0).then(|| (word(12) as i32, word(16) as i32));
    let thousandths = word(20);
    let zoom = (flags & HAS_ZOOM != 0).then(|| f64::from(thousandths.clamp(1, MAX_MILLI)) / 1000.0);
    let title_len = word(24) as usize;
    if title_len > MAX_TITLE {
        return Err(tr("标题太长").to_string());
    }
    let mut title = vec![0u8; title_len];
    input
        .read_exact(&mut title)
        .map_err(|e| tr_fmt!("数据不全：{}", describe(&e)))?;
    let px = read_pixels(input, pixels)?;
    let scene = if flags & HAS_SCENE != 0 {
        let mut len_b = [0u8; 4];
        input
            .read_exact(&mut len_b)
            .map_err(|e| tr_fmt!("标注场景不全：{}", describe(&e)))?;
        let len = u32::from_le_bytes(len_b) as usize;
        if len == 0 || len > MAX_SCENE_BYTES {
            return Err(tr("标注场景太大或无效").to_string());
        }
        let raw = read_bytes_chunked(input, len)?;
        Some(crate::annotate::AnnotationScene::decode(
            &mut raw.as_slice(),
            (w, h),
        )?)
    } else {
        None
    };
    Ok(Pin {
        bitmap: Bitmap::from_argb(w, h, px, flags & OPAQUE != 0),
        title: String::from_utf8_lossy(&title).into_owned(),
        at,
        zoom,
        opacity: percent(head[9]),
        scene,
    })
}

fn read_bytes_chunked(input: &mut impl Read, count: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(count.min(CHUNK));
    let mut buf = vec![0u8; CHUNK];
    while out.len() < count {
        let n = (count - out.len()).min(CHUNK);
        input
            .read_exact(&mut buf[..n])
            .map_err(|e| tr_fmt!("标注场景不全：{}", describe(&e)))?;
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

/// 读 `count` 个像素。边读边攒：数据被截断时，不会先为一个谎报的大小分配出几个 GB。
fn read_pixels(input: &mut impl Read, count: usize) -> Result<Vec<u32>, String> {
    let mut px = Vec::with_capacity(count.min(CHUNK));
    let mut bytes = vec![0u8; CHUNK * 4];
    while px.len() < count {
        let n = (count - px.len()).min(CHUNK);
        input
            .read_exact(&mut bytes[..n * 4])
            .map_err(|e| tr_fmt!("像素不全：{}", describe(&e)))?;
        px.extend(
            bytes[..n * 4]
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        );
    }
    Ok(px)
}

/// 不透明度：0 是没写，其余压到 10～100。
fn percent(raw: u8) -> Option<u8> {
    (raw != 0).then(|| raw.clamp(super::geom::MIN_OPACITY, 100))
}

fn describe(e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::UnexpectedEof {
        tr("提前结束了").to_string()
    } else {
        reason::io_error(e)
    }
}

#[cfg(test)]
mod tests;
