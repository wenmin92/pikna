//! MacPaint（`.mac`、`.pntg`）：经典 Mac 上的黑白画图，画布固定 576×720。
//!
//! 文件是 512 字节的头（4 字节版本号，后面是 38 个 8×8 的填充图案，这里用不到），然后是 720 行
//! PackBits 压缩的数据，每行解出来 72 字节，也就是 576 个像素（高位在前，1 是黑）。
//! 从 Mac 传出来的文件前面常常还带着 128 字节的 MacBinary 头。

use super::{bad, finish, truncated};
use crate::codec::{Decoded, Error};
use crate::i18n::tr;

const NAME: &str = "MacPaint";

const WIDTH: usize = 576;
const HEIGHT: usize = 720;
/// 每行解出来的字节数。
const ROW: usize = WIDTH / 8;
/// 头（版本号与填充图案）的长度。
const HEADER: usize = 512;
/// MacBinary 头的长度。
const MACBINARY: usize = 128;

/// 前面有没有 MacBinary 头：第 0 与第 74 个字节是 0，第 1 个是文件名长度（1 到 63），
/// 文件类型 `PNTG` 在第 65 到 68 个字节。别的 Mac 文件也有这个头，所以认类型。
pub fn is_macbinary(data: &[u8]) -> bool {
    data.len() > MACBINARY + HEADER
        && data[0] == 0
        && data[74] == 0
        && (1..=63).contains(&data[1])
        && &data[65..69] == b"PNTG"
}

/// 图像数据从哪里开始。
fn body_at(data: &[u8]) -> usize {
    if is_macbinary(data) {
        MACBINARY + HEADER
    } else {
        HEADER
    }
}

/// 够不够得上是一份 MacPaint：头在，后面至少有第一行的数据，头里的版本号（0、2 之类的小数）高三个字节是 0。
/// 扩展名为 `mac`、`pntg` 时才会问到这里；`.mac` 还是 Maxima 脚本与 PDP-11 汇编的扩展名，文本文件在这里被挡下。
pub fn plausible(data: &[u8]) -> bool {
    let body = body_at(data);
    data.len() > body && data[body - HEADER..body - HEADER + 3] == [0, 0, 0]
}

/// 解一行：PackBits，控制字节 n（有符号）：0 到 127 是后面 n+1 个字节原样照抄，-127 到 -1 是把后面
/// 一个字节重复 1-n 次，-128 什么也不做。每行解到 72 字节为止，不够就是文件被截断。
fn unpack_row(data: &[u8], at: &mut usize, out: &mut [u8; ROW]) -> Result<(), Error> {
    let mut n = 0;
    while n < ROW {
        let control = *data.get(*at).ok_or_else(|| truncated(NAME))? as i8;
        *at += 1;
        // 照抄与重复的个数都是 |n| + 1
        let count = usize::from(control.unsigned_abs()) + 1;
        match control {
            0..=127 => {
                let literal = data.get(*at..*at + count).ok_or_else(|| truncated(NAME))?;
                // 超出这一行的部分丢掉（数据坏了的话，别悄悄错位到下一行里去）
                let take = count.min(ROW - n);
                out[n..n + take].copy_from_slice(&literal[..take]);
                n += take;
                *at += count;
            }
            -127..=-1 => {
                let value = *data.get(*at).ok_or_else(|| truncated(NAME))?;
                *at += 1;
                let take = count.min(ROW - n);
                out[n..n + take].fill(value);
                n += take;
            }
            i8::MIN => {}
        }
    }
    Ok(())
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut at = body_at(data);
    if data.len() <= at {
        return Err(bad(NAME, tr("文件里没有图像数据")));
    }
    let mut rgba = Vec::with_capacity(WIDTH * HEIGHT * 4);
    let mut row = [0u8; ROW];
    for _ in 0..HEIGHT {
        unpack_row(data, &mut at, &mut row)?;
        for x in 0..WIDTH {
            let black = row[x / 8] >> (7 - x % 8) & 1 == 1;
            let v = if black { 0 } else { 255 };
            rgba.extend([v, v, v, 255]);
        }
    }
    Ok(finish(NAME, WIDTH, HEIGHT, &rgba))
}
