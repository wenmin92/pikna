//! 系数 → JPEG 文件：逐文件生成最短的霍夫曼表，写成基线（顺序）JPEG。

use super::bits::BitWriter;
use super::huff::{self, Encoder, Table};
use super::scan::ZIGZAG;
use super::{Error, Jpeg, Result};
use crate::i18n::tr;

/// 扫描怎么组织。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// 所有分量交错在一个扫描里（几乎所有解码器都按这个最稳妥地处理）。
    Interleaved,
    /// 每个分量一个扫描。一个 MCU 里的块超过 10 个时，规范只允许这样写。
    PerComponent,
}

/// 熵编码时每个符号、每段附加位去哪儿：第一遍数符号次数，第二遍真写。
trait Sink {
    fn symbol(&mut self, ac: bool, table: usize, symbol: u8);
    fn bits(&mut self, value: u32, len: u32);
}

#[derive(Default)]
struct Count {
    dc: [Vec<u64>; 2],
    ac: [Vec<u64>; 2],
}

impl Count {
    fn new() -> Count {
        Count {
            dc: [vec![0; 257], vec![0; 257]],
            ac: [vec![0; 257], vec![0; 257]],
        }
    }

    fn table(counts: &[u64]) -> Table {
        let mut freq = [0u64; 257];
        freq.copy_from_slice(counts);
        huff::optimal(&freq)
    }
}

impl Sink for Count {
    fn symbol(&mut self, ac: bool, table: usize, symbol: u8) {
        let counts = if ac { &mut self.ac } else { &mut self.dc };
        counts[table][usize::from(symbol)] += 1;
    }

    fn bits(&mut self, _value: u32, _len: u32) {}
}

struct Emit<'a> {
    out: BitWriter,
    dc: &'a [Encoder; 2],
    ac: &'a [Encoder; 2],
}

impl Sink for Emit<'_> {
    fn symbol(&mut self, ac: bool, table: usize, symbol: u8) {
        let encoder = if ac { &self.ac[table] } else { &self.dc[table] };
        encoder.put(&mut self.out, symbol);
    }

    fn bits(&mut self, value: u32, len: u32) {
        self.out.put(value, len);
    }
}

/// 一个数的 JPEG 表示：位数（大小类别）和附加位（负数取反码）。
fn magnitude(value: i32) -> (u32, u32) {
    let size = 32 - value.unsigned_abs().leading_zeros();
    let signed = if value >= 0 { value } else { value - 1 };
    (size, (signed as u32) & ((1u32 << size) - 1))
}

fn encode_block(sink: &mut impl Sink, table: usize, block: &[i16], pred: &mut i32) {
    let dc = i32::from(block[0]);
    let (size, extra) = magnitude(dc - *pred);
    *pred = dc;
    sink.symbol(false, table, size as u8);
    sink.bits(extra, size);
    let mut run = 0u8;
    for &natural in &ZIGZAG[1..] {
        let value = i32::from(block[natural]);
        if value == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            sink.symbol(true, table, 0xF0);
            run -= 16;
        }
        let (size, extra) = magnitude(value);
        sink.symbol(true, table, run << 4 | size as u8);
        sink.bits(extra, size);
        run = 0;
    }
    if run > 0 {
        sink.symbol(true, table, 0x00);
    }
}

/// 亮度（第一个分量）用 0 号表，其余分量共用 1 号表。
fn table_of(component: usize) -> usize {
    usize::from(component > 0)
}

/// 把一个扫描里的所有块编码出去。
fn encode_scan(jpeg: &Jpeg, comps: &[usize], sink: &mut impl Sink) {
    let mut pred = [0i32; 4];
    let interleaved = comps.len() > 1;
    let (units_x, units_y) = if interleaved {
        jpeg.mcu_grid()
    } else {
        jpeg.real_blocks(comps[0])
    };
    for uy in 0..units_y {
        for ux in 0..units_x {
            for (slot, &index) in comps.iter().enumerate() {
                let c = &jpeg.components[index];
                let (bw, bh) = if interleaved { (c.h, c.v) } else { (1, 1) };
                let plane = &jpeg.planes[index];
                for by in 0..bh {
                    for bx in 0..bw {
                        let block = plane.block(ux * bw + bx, uy * bh + by);
                        encode_block(sink, table_of(index), block, &mut pred[slot]);
                    }
                }
            }
        }
    }
}

fn put_segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) -> Result<()> {
    let len =
        u16::try_from(body.len() + 2).map_err(|_| Error::unsupported(tr("段太长，装不进 JPEG")))?;
    out.extend([0xFF, marker]);
    out.extend(len.to_be_bytes());
    out.extend(body);
    Ok(())
}

fn put_quant(out: &mut Vec<u8>, id: usize, table: &[u16; 64]) -> Result<()> {
    let wide = table.iter().any(|&q| q > 255);
    let mut body = vec![u8::from(wide) << 4 | id as u8];
    for &natural in &ZIGZAG {
        let q = table[natural];
        if wide {
            body.extend(q.to_be_bytes());
        } else {
            body.push(q as u8);
        }
    }
    put_segment(out, 0xDB, &body)
}

fn put_huffman(out: &mut Vec<u8>, class: u8, id: usize, table: &Table) -> Result<()> {
    let mut body = vec![class << 4 | id as u8];
    body.extend(table.counts);
    body.extend(&table.symbols);
    put_segment(out, 0xC4, &body)
}

fn put_frame(out: &mut Vec<u8>, jpeg: &Jpeg) -> Result<()> {
    let wide = jpeg
        .quant
        .iter()
        .flatten()
        .any(|t| t.iter().any(|&q| q > 255));
    let (width, height) = (
        u16::try_from(jpeg.width).map_err(|_| Error::unsupported(tr("图像太宽")))?,
        u16::try_from(jpeg.height).map_err(|_| Error::unsupported(tr("图像太高")))?,
    );
    let mut body = vec![8];
    body.extend(height.to_be_bytes());
    body.extend(width.to_be_bytes());
    body.push(jpeg.components.len() as u8);
    for c in &jpeg.components {
        body.extend([c.id, (c.h as u8) << 4 | c.v as u8, c.quant as u8]);
    }
    // 16 位的量化表只有“扩展顺序”模式（SOF1）才允许
    put_segment(out, if wide { 0xC1 } else { 0xC0 }, &body)
}

fn put_scan_header(out: &mut Vec<u8>, jpeg: &Jpeg, comps: &[usize]) -> Result<()> {
    let mut body = vec![comps.len() as u8];
    for &index in comps {
        let t = table_of(index) as u8;
        body.extend([jpeg.components[index].id, t << 4 | t]);
    }
    body.extend([0, 63, 0]);
    put_segment(out, 0xDA, &body)
}

/// 写出整个 JPEG 文件。
pub fn write(jpeg: &Jpeg, layout: Layout) -> Result<Vec<u8>> {
    let count = jpeg.components.len();
    let blocks_per_mcu: usize = jpeg.components.iter().map(|c| c.h * c.v).sum();
    let layout = if blocks_per_mcu > 10 {
        Layout::PerComponent
    } else {
        layout
    };
    let scans: Vec<Vec<usize>> = match layout {
        Layout::Interleaved => vec![(0..count).collect()],
        Layout::PerComponent => (0..count).map(|i| vec![i]).collect(),
    };

    let mut count_pass = Count::new();
    for comps in &scans {
        encode_scan(jpeg, comps, &mut count_pass);
    }
    let tables_used = if count > 1 { 2 } else { 1 };
    let dc_tables: Vec<Table> = count_pass.dc[..tables_used]
        .iter()
        .map(|c| Count::table(c))
        .collect();
    let ac_tables: Vec<Table> = count_pass.ac[..tables_used]
        .iter()
        .map(|c| Count::table(c))
        .collect();
    let encoders = |tables: &[Table]| -> [Encoder; 2] {
        [
            Encoder::new(&tables[0]),
            Encoder::new(tables.get(1).unwrap_or(&tables[0])),
        ]
    };
    let (dc_enc, ac_enc) = (encoders(&dc_tables), encoders(&ac_tables));

    let mut out = vec![0xFF, 0xD8];
    for s in &jpeg.segments {
        put_segment(&mut out, s.marker, &s.data)?;
    }
    for (id, table) in jpeg.quant.iter().enumerate() {
        if let Some(table) = table {
            put_quant(&mut out, id, table)?;
        }
    }
    put_frame(&mut out, jpeg)?;
    for id in 0..tables_used {
        put_huffman(&mut out, 0, id, &dc_tables[id])?;
        put_huffman(&mut out, 1, id, &ac_tables[id])?;
    }
    for comps in &scans {
        put_scan_header(&mut out, jpeg, comps)?;
        let mut emit = Emit {
            out: BitWriter::new(),
            dc: &dc_enc,
            ac: &ac_enc,
        };
        encode_scan(jpeg, comps, &mut emit);
        out.extend(emit.out.finish());
    }
    out.extend([0xFF, 0xD9]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnitudes_follow_the_jpeg_representation() {
        assert_eq!(magnitude(0), (0, 0));
        assert_eq!(magnitude(1), (1, 1));
        assert_eq!(magnitude(-1), (1, 0));
        assert_eq!(magnitude(2), (2, 2));
        assert_eq!(magnitude(3), (2, 3));
        assert_eq!(magnitude(-2), (2, 1));
        assert_eq!(magnitude(-3), (2, 0));
        assert_eq!(magnitude(255), (8, 255));
        assert_eq!(magnitude(-255), (8, 0));
        assert_eq!(magnitude(1023), (10, 1023));
        assert_eq!(magnitude(-1024), (11, 1023));
        assert_eq!(magnitude(32767), (15, 32767));
    }

    #[test]
    fn oversized_segments_are_refused() {
        let mut out = Vec::new();
        assert!(put_segment(&mut out, 0xE1, &vec![0; 65534]).is_err());
        assert!(put_segment(&mut out, 0xE1, &vec![0; 65533]).is_ok());
    }
}
