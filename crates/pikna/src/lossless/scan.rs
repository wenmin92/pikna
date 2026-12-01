//! 熵编码扫描 → 量化系数。基线（顺序）与渐进式的各种扫描都在这里解，写法同 IJG libjpeg
//! 的 `jdhuff.c` / `jdphuff.c`。

use super::bits::BitReader;
use super::huff::Decoder;
use super::{Error, Jpeg, Result};
use crate::i18n::tr;

/// 锯齿序的第 k 个系数，在 8×8 块（行优先）里的位置。
pub const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// 扫描里的一个分量。
#[derive(Clone, Debug)]
pub struct ScanComp {
    /// 在帧的分量表里的位置。
    pub index: usize,
    /// 直流、交流霍夫曼表的编号。
    pub dc: usize,
    pub ac: usize,
}

/// 一个扫描：哪些分量、读哪段频带（锯齿序 `ss..=se`），以及逐次逼近的位（`ah` 上一遍已有的、`al` 这一遍的最低位）。
#[derive(Clone, Debug)]
pub struct Scan {
    pub comps: Vec<ScanComp>,
    pub ss: usize,
    pub se: usize,
    pub ah: u32,
    pub al: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// 顺序模式：一块里的直流与交流一次读完。
    Sequential,
    DcFirst,
    DcRefine,
    AcFirst,
    AcRefine,
}

/// 读一个值：`size` 位，最高位是 0 就是负数（JPEG 的 EXTEND）。
fn receive_extend(reader: &mut BitReader, size: u32) -> Result<i32> {
    if size == 0 {
        return Ok(0);
    }
    if size > 15 {
        return Err(Error::corrupt(tr("系数的位数超出范围")));
    }
    let v = reader.bits(size)? as i32;
    Ok(if v < 1 << (size - 1) {
        v - (1 << size) + 1
    } else {
        v
    })
}

fn coef(value: i32) -> Result<i16> {
    i16::try_from(value).map_err(|_| Error::corrupt(tr("系数超出范围")))
}

fn missing() -> Error {
    Error::corrupt(tr("扫描用到的霍夫曼表没有定义"))
}

/// 一个扫描里，随着块往前走的状态。
struct State {
    /// 每个分量上一块的直流值。
    pred: [i32; 4],
    /// 还要连续跳过多少个“交流全零”的块（渐进式的 EOB 游程）。
    eob_run: u32,
}

fn sequential(
    reader: &mut BitReader,
    dc: &Decoder,
    ac: &Decoder,
    pred: &mut i32,
    block: &mut [i16],
) -> Result<()> {
    let size = u32::from(dc.decode(reader)?);
    *pred += receive_extend(reader, size)?;
    block[0] = coef(*pred)?;
    let mut k = 1;
    while k < 64 {
        let rs = ac.decode(reader)?;
        let (run, size) = (usize::from(rs >> 4), u32::from(rs & 15));
        if size == 0 {
            if run == 15 {
                k += 16;
                continue;
            }
            break;
        }
        k += run;
        if k > 63 {
            return Err(Error::corrupt(tr("交流系数的位置超出了块")));
        }
        block[ZIGZAG[k]] = coef(receive_extend(reader, size)?)?;
        k += 1;
    }
    Ok(())
}

fn dc_first(
    reader: &mut BitReader,
    dc: &Decoder,
    pred: &mut i32,
    al: u32,
    block: &mut [i16],
) -> Result<()> {
    let size = u32::from(dc.decode(reader)?);
    *pred += receive_extend(reader, size)?;
    block[0] = coef(*pred << al)?;
    Ok(())
}

fn dc_refine(reader: &mut BitReader, al: u32, block: &mut [i16]) -> Result<()> {
    if reader.bit()? {
        block[0] |= 1 << al;
    }
    Ok(())
}

/// 读一个 EOB 游程的长度：`2^run` 加上后面跟的 `run` 位。
fn eob_run_length(reader: &mut BitReader, run: u32) -> Result<u32> {
    Ok((1 << run) + reader.bits(run)?)
}

fn ac_first(
    reader: &mut BitReader,
    ac: &Decoder,
    scan: &Scan,
    eob_run: &mut u32,
    block: &mut [i16],
) -> Result<()> {
    if *eob_run > 0 {
        *eob_run -= 1;
        return Ok(());
    }
    let mut k = scan.ss;
    while k <= scan.se {
        let rs = ac.decode(reader)?;
        let (run, size) = (u32::from(rs >> 4), u32::from(rs & 15));
        if size != 0 {
            k += run as usize;
            if k > 63 {
                return Err(Error::corrupt(tr("交流系数的位置超出了块")));
            }
            block[ZIGZAG[k]] = coef(receive_extend(reader, size)? << scan.al)?;
            k += 1;
        } else if run == 15 {
            k += 16;
        } else {
            *eob_run = eob_run_length(reader, run)? - 1;
            break;
        }
    }
    Ok(())
}

/// 给一个已经非零的系数补上一位：该位为 1 就把绝对值加大 `1 << al`。
fn correct(reader: &mut BitReader, c: &mut i16, al: u32) -> Result<()> {
    if reader.bit()? {
        let p1 = 1i16 << al;
        if *c & p1 == 0 {
            *c = if *c >= 0 { *c + p1 } else { *c - p1 };
        }
    }
    Ok(())
}

fn ac_refine(
    reader: &mut BitReader,
    ac: &Decoder,
    scan: &Scan,
    eob_run: &mut u32,
    block: &mut [i16],
) -> Result<()> {
    let p1 = 1i16 << scan.al;
    let mut k = scan.ss;
    if *eob_run == 0 {
        while k <= scan.se {
            let rs = ac.decode(reader)?;
            let (mut run, size) = (i32::from(rs >> 4), u32::from(rs & 15));
            let mut new = 0i16;
            if size != 0 {
                if size != 1 {
                    return Err(Error::corrupt(tr("渐进式细化扫描里的系数位数不对")));
                }
                new = if reader.bit()? { p1 } else { -p1 };
            } else if run != 15 {
                *eob_run = eob_run_length(reader, run as u32)?;
                break;
            }
            // 越过已经非零的系数（给它们补一位）和 `run` 个仍然为零的系数
            while k <= scan.se {
                let c = &mut block[ZIGZAG[k]];
                if *c != 0 {
                    correct(reader, c, scan.al)?;
                } else {
                    run -= 1;
                    if run < 0 {
                        break;
                    }
                }
                k += 1;
            }
            if new != 0 {
                if k > scan.se {
                    return Err(Error::corrupt(tr("新增系数的位置超出了频带")));
                }
                block[ZIGZAG[k]] = new;
            }
            k += 1;
        }
    }
    if *eob_run > 0 {
        // 频带里剩下的位置：只给已经非零的系数补位
        while k <= scan.se {
            let c = &mut block[ZIGZAG[k]];
            if *c != 0 {
                correct(reader, c, scan.al)?;
            }
            k += 1;
        }
        *eob_run -= 1;
    }
    Ok(())
}

/// 解一个扫描，把系数填进 `jpeg.planes`，返回扫描数据之后该从哪里继续找标记。
pub fn decode(
    jpeg: &mut Jpeg,
    data: &[u8],
    start: usize,
    scan: &Scan,
    dc: &[Option<Decoder>; 4],
    ac: &[Option<Decoder>; 4],
    restart: usize,
) -> Result<usize> {
    // 渐进式的直流扫描 se 一定是 0，所以 ss = 0 且 se = 63 只可能是顺序模式
    let mode = match (scan.ss, scan.se, scan.ah) {
        (0, 63, _) => Mode::Sequential,
        (0, _, 0) => Mode::DcFirst,
        (0, _, _) => Mode::DcRefine,
        (_, _, 0) => Mode::AcFirst,
        _ => Mode::AcRefine,
    };
    let single = scan.comps.len() == 1;
    let (units_x, units_y) = if single {
        jpeg.real_blocks(scan.comps[0].index)
    } else {
        jpeg.mcu_grid()
    };
    // 每个分量在一个 MCU 里横竖各占几块
    let shape: Vec<(usize, usize)> = scan
        .comps
        .iter()
        .map(|sc| {
            let c = &jpeg.components[sc.index];
            if single {
                (1, 1)
            } else {
                (c.h, c.v)
            }
        })
        .collect();

    let mut reader = BitReader::new(data, start);
    let mut state = State {
        pred: [0; 4],
        eob_run: 0,
    };
    let mut done = 0usize;
    for uy in 0..units_y {
        for ux in 0..units_x {
            if restart > 0 && done > 0 && done.is_multiple_of(restart) {
                reader.restart(done / restart - 1)?;
                state.pred = [0; 4];
                state.eob_run = 0;
            }
            done += 1;
            for (slot, (sc, &(bw, bh))) in scan.comps.iter().zip(&shape).enumerate() {
                let plane = &mut jpeg.planes[sc.index];
                for by in 0..bh {
                    for bx in 0..bw {
                        let (col, row) = (ux * bw + bx, uy * bh + by);
                        let at = (row * plane.cols + col) * 64;
                        let block = &mut plane.coefs[at..at + 64];
                        match mode {
                            Mode::Sequential => sequential(
                                &mut reader,
                                dc[sc.dc].as_ref().ok_or_else(missing)?,
                                ac[sc.ac].as_ref().ok_or_else(missing)?,
                                &mut state.pred[slot],
                                block,
                            )?,
                            Mode::DcFirst => dc_first(
                                &mut reader,
                                dc[sc.dc].as_ref().ok_or_else(missing)?,
                                &mut state.pred[slot],
                                scan.al,
                                block,
                            )?,
                            Mode::DcRefine => dc_refine(&mut reader, scan.al, block)?,
                            Mode::AcFirst => ac_first(
                                &mut reader,
                                ac[sc.ac].as_ref().ok_or_else(missing)?,
                                scan,
                                &mut state.eob_run,
                                block,
                            )?,
                            Mode::AcRefine => ac_refine(
                                &mut reader,
                                ac[sc.ac].as_ref().ok_or_else(missing)?,
                                scan,
                                &mut state.eob_run,
                                block,
                            )?,
                        }
                    }
                }
            }
        }
    }
    Ok(reader.position())
}
