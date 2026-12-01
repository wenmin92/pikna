//! 读 JPEG 的各个段，把熵编码的扫描交给 [`scan`] 解成系数。

use super::huff::{Decoder, Table};
use super::scan::{self, Scan, ScanComp, ZIGZAG};
use super::{mcu_grid, Component, Error, Jpeg, Plane, Result, Segment, MAX_PIXELS};
use crate::i18n::{tr, tr_fmt};

/// 只看文件头得到的信息。
pub struct Header {
    pub components: Vec<Component>,
    pub progressive: bool,
    /// 第一个扫描里有几个分量（没读到扫描就是 `None`）。
    pub first_scan: Option<usize>,
}

/// 逐段往前走。
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Result<Self> {
        if data.get(..2) != Some(&[0xFF, 0xD8]) {
            return Err(Error::corrupt(tr("不是 JPEG 文件")));
        }
        Ok(Self { data, pos: 2 })
    }

    /// 找到下一个标记并越过它。段与段之间的杂散字节、0xFF 填充、
    /// 熵编码数据里的字节填充（FF 00）与重启标记都跳过。
    fn marker(&mut self) -> Result<u8> {
        loop {
            while self.data.get(self.pos).is_some_and(|&b| b != 0xFF) {
                self.pos += 1;
            }
            while self.data.get(self.pos + 1) == Some(&0xFF) {
                self.pos += 1;
            }
            let Some(&m) = self.data.get(self.pos + 1) else {
                return Err(Error::corrupt(tr("文件在 EOI 之前结束")));
            };
            self.pos += 2;
            if m != 0x00 && m != 0x01 && !(0xD0..=0xD7).contains(&m) {
                return Ok(m);
            }
        }
    }

    /// 读一个带长度的段的内容。
    fn segment(&mut self) -> Result<&'a [u8]> {
        let len = self
            .data
            .get(self.pos..self.pos + 2)
            .map(|b| usize::from(b[0]) << 8 | usize::from(b[1]))
            .filter(|&n| n >= 2)
            .ok_or_else(|| Error::corrupt(tr("段长度不对")))?;
        let body = self
            .data
            .get(self.pos + 2..self.pos + len)
            .ok_or_else(|| Error::corrupt(tr("段被截断")))?;
        self.pos += len;
        Ok(body)
    }
}

struct Frame {
    width: usize,
    height: usize,
    components: Vec<Component>,
    progressive: bool,
}

fn parse_frame(body: &[u8], marker: u8) -> Result<Frame> {
    let progressive = match marker {
        0xC0 | 0xC1 => false,
        0xC2 => true,
        0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
            return Err(Error::unsupported(tr("算术编码、无损或分层的 JPEG")));
        }
        _ => unreachable!("只会传入帧标记"),
    };
    let [precision, hi_h, lo_h, hi_w, lo_w, count, rest @ ..] = body else {
        return Err(Error::corrupt(tr("帧头太短")));
    };
    if *precision != 8 {
        return Err(Error::unsupported(tr_fmt!(
            "{precision} 位精度的 JPEG",
            precision = precision
        )));
    }
    let height = usize::from(*hi_h) << 8 | usize::from(*lo_h);
    let width = usize::from(*hi_w) << 8 | usize::from(*lo_w);
    if width == 0 || height == 0 {
        return Err(Error::unsupported(tr("尺寸要靠 DNL 标记给出的 JPEG")));
    }
    if width * height > MAX_PIXELS {
        return Err(Error::unsupported(tr("图像太大")));
    }
    let count = usize::from(*count);
    if !(1..=4).contains(&count) || rest.len() != count * 3 {
        return Err(Error::corrupt(tr("帧头的分量数不对")));
    }
    let mut components: Vec<Component> = Vec::new();
    for c in rest.chunks_exact(3) {
        let (h, v) = (usize::from(c[1] >> 4), usize::from(c[1] & 15));
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) || c[2] > 3 {
            return Err(Error::corrupt(tr("分量的采样因子或量化表编号不对")));
        }
        if components.iter().any(|o| o.id == c[0]) {
            return Err(Error::corrupt(tr("分量编号重复")));
        }
        components.push(Component {
            id: c[0],
            h,
            v,
            quant: usize::from(c[2]),
        });
    }
    // 只有一个分量时，一个 MCU 就是一块，采样因子没有意义
    if let [only] = components.as_mut_slice() {
        only.h = 1;
        only.v = 1;
    }
    Ok(Frame {
        width,
        height,
        components,
        progressive,
    })
}

fn is_frame_marker(m: u8) -> bool {
    matches!(m, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
}

/// 只读到第一个扫描为止，得到分量、是否渐进式、第一个扫描有几个分量。
pub fn header(data: &[u8]) -> Result<Header> {
    let mut cur = Cursor::new(data)?;
    let mut frame: Option<Frame> = None;
    loop {
        let m = cur.marker()?;
        match m {
            0xD9 => break,
            0xDA => {
                let body = cur.segment()?;
                let Some(f) = frame else {
                    return Err(Error::corrupt(tr("扫描出现在帧头之前")));
                };
                return Ok(Header {
                    components: f.components,
                    progressive: f.progressive,
                    first_scan: body.first().map(|&n| usize::from(n)),
                });
            }
            m if is_frame_marker(m) => {
                if frame.is_some() {
                    return Err(Error::corrupt(tr("出现了两个帧头")));
                }
                frame = Some(parse_frame(cur.segment()?, m)?);
            }
            0xD8 => return Err(Error::corrupt(tr("SOI 出现在文件中间"))),
            0xDC => return Err(Error::unsupported(tr("尺寸要靠 DNL 标记给出的 JPEG"))),
            _ => {
                cur.segment()?;
            }
        }
    }
    let f = frame.ok_or_else(|| Error::corrupt(tr("没有帧头")))?;
    Ok(Header {
        components: f.components,
        progressive: f.progressive,
        first_scan: None,
    })
}

/// 图像数据之前、标记为 `marker` 的段的内容（不含标记与长度），按出现的顺序。
/// 文件有毛病就读到哪算哪。
pub fn segments(data: &[u8], marker: u8) -> Vec<&[u8]> {
    let Ok(mut cur) = Cursor::new(data) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    while let Ok(m) = cur.marker() {
        // 扫描开始（0xDA）之后是熵编码的数据，元数据段不会再出现
        if m == 0xDA || m == 0xD9 {
            break;
        }
        let Ok(body) = cur.segment() else { break };
        if m == marker {
            found.push(body);
        }
    }
    found
}

/// 图像数据之前的注释（COM）段的内容。
pub fn comments(data: &[u8]) -> Vec<&[u8]> {
    segments(data, 0xFE)
}

/// 一个注释段最多装多少字节：段长占两个字节，而且连它自己也算在里头。
pub const MAX_COMMENT_BYTES: usize = 0xFFFF - 2;

/// 把文件里的注释换成 `text`：图像数据之前的注释段全部去掉，`text` 不是空的就写一段新的，
/// 放在 APPn 段之后、第一个别的段之前；其余字节原样带走，扫描数据碰都不碰。
/// `text` 比一个段装得下的长就在字符边界上截断。文件头读不通（不是 JPEG、段被截断）时报错。
pub fn with_comment(data: &[u8], text: &str) -> Result<Vec<u8>> {
    let mut cur = Cursor::new(data)?;
    let mut out = Vec::with_capacity(data.len() + text.len().min(MAX_COMMENT_BYTES) + 4);
    out.extend_from_slice(&data[..2]);
    // 新的注释还没写：放在第一个既不是 APPn 也不是注释的段前面
    let mut pending = true;
    loop {
        let marker = cur.marker()?;
        // 标记的 0xFF 在刚越过的两个字节里
        let start = cur.pos - 2;
        let app = (0xE0..=0xEF).contains(&marker);
        if pending && !app && marker != 0xFE {
            push_comment(&mut out, text);
            pending = false;
        }
        // 扫描开始（或文件到头）：往后是熵编码的数据，原样接上
        if marker == 0xDA || marker == 0xD9 {
            out.extend_from_slice(&data[start..]);
            return Ok(out);
        }
        cur.segment()?;
        if marker != 0xFE {
            out.extend_from_slice(&data[start..cur.pos]);
        }
    }
}

/// 写一个注释段；`text` 是空的就什么也不写。
fn push_comment(out: &mut Vec<u8>, text: &str) {
    let mut end = text.len().min(MAX_COMMENT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 {
        return;
    }
    out.extend([0xFF, 0xFE]);
    out.extend(((end + 2) as u16).to_be_bytes());
    out.extend_from_slice(&text.as_bytes()[..end]);
}

/// DQT：一段里可以有好几张表。
fn parse_quant(body: &[u8], quant: &mut [Option<[u16; 64]>; 4]) -> Result<()> {
    let mut rest = body;
    while let [info, tail @ ..] = rest {
        let (wide, id) = (info >> 4, usize::from(info & 15));
        if wide > 1 || id > 3 {
            return Err(Error::corrupt(tr("量化表的精度或编号不对")));
        }
        let size = 64 * (1 + usize::from(wide));
        let Some((values, after)) = tail.split_at_checked(size) else {
            return Err(Error::corrupt(tr("量化表被截断")));
        };
        let mut table = [0u16; 64];
        for (k, &natural) in ZIGZAG.iter().enumerate() {
            table[natural] = if wide == 1 {
                u16::from(values[2 * k]) << 8 | u16::from(values[2 * k + 1])
            } else {
                u16::from(values[k])
            };
        }
        quant[id] = Some(table);
        rest = after;
    }
    Ok(())
}

/// DHT：一段里可以有好几张表。
fn parse_huffman(
    body: &[u8],
    dc: &mut [Option<Table>; 4],
    ac: &mut [Option<Table>; 4],
) -> Result<()> {
    let mut rest = body;
    while let [info, tail @ ..] = rest {
        let (class, id) = (info >> 4, usize::from(info & 15));
        if class > 1 || id > 3 {
            return Err(Error::corrupt(tr("霍夫曼表的类别或编号不对")));
        }
        let Some((counts, tail)) = tail.split_first_chunk::<16>() else {
            return Err(Error::corrupt(tr("霍夫曼表被截断")));
        };
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        let Some((symbols, after)) = tail.split_at_checked(total) else {
            return Err(Error::corrupt(tr("霍夫曼表被截断")));
        };
        let table = Table::new(*counts, symbols)?;
        if class == 0 {
            dc[id] = Some(table);
        } else {
            ac[id] = Some(table);
        }
        rest = after;
    }
    Ok(())
}

/// SOS 的头：用哪些分量、各用哪张霍夫曼表、频带范围与逐次逼近的位。
fn parse_scan_header(body: &[u8], components: &[Component], progressive: bool) -> Result<Scan> {
    let [count, rest @ ..] = body else {
        return Err(Error::corrupt(tr("扫描头太短")));
    };
    let count = usize::from(*count);
    if !(1..=4).contains(&count) || rest.len() != count * 2 + 3 {
        return Err(Error::corrupt(tr("扫描头的长度不对")));
    }
    let mut comps: Vec<ScanComp> = Vec::new();
    for pair in rest[..count * 2].chunks_exact(2) {
        let index = components
            .iter()
            .position(|c| c.id == pair[0])
            .ok_or_else(|| Error::corrupt(tr("扫描引用了不存在的分量")))?;
        if comps.iter().any(|c| c.index == index) {
            return Err(Error::corrupt(tr("扫描里的分量重复")));
        }
        let (dc, ac) = (usize::from(pair[1] >> 4), usize::from(pair[1] & 15));
        if dc > 3 || ac > 3 {
            return Err(Error::corrupt(tr("霍夫曼表编号不对")));
        }
        comps.push(ScanComp { index, dc, ac });
    }
    let tail = &rest[count * 2..];
    let (ss, se) = (usize::from(tail[0]), usize::from(tail[1]));
    let (ah, al) = (u32::from(tail[2] >> 4), u32::from(tail[2] & 15));
    if count > 1 {
        let blocks: usize = comps
            .iter()
            .map(|c| components[c.index].h * components[c.index].v)
            .sum();
        if blocks > 10 {
            return Err(Error::corrupt(tr("一个交错扫描里的块太多")));
        }
    }
    if !progressive {
        // 顺序模式：整块一次读完，这几个字段不起作用
        return Ok(Scan {
            comps,
            ss: 0,
            se: 63,
            ah: 0,
            al: 0,
        });
    }
    let valid = if ss == 0 {
        se == 0 && (ah == 0 || ah == al + 1)
    } else {
        count == 1 && ss <= se && se <= 63 && (ah == 0 || ah == al + 1)
    };
    if !valid || al > 13 {
        return Err(Error::corrupt(tr("渐进式扫描的参数不对")));
    }
    Ok(Scan {
        comps,
        ss,
        se,
        ah,
        al,
    })
}

/// 每个分量用的量化表在它第一次被扫描时定下来（之后再来的 DQT 只管还没扫描的分量）。
/// 这里给每个分量各取一份，合并相同的表，重新编号。
fn assign_quant(
    components: &mut [Component],
    latched: &[Option<[u16; 64]>],
) -> Result<[Option<[u16; 64]>; 4]> {
    let mut tables: [Option<[u16; 64]>; 4] = [None; 4];
    for (comp, table) in components.iter_mut().zip(latched) {
        let table = table.ok_or_else(|| Error::corrupt(tr("分量没有被扫描到")))?;
        let id = match tables.iter().position(|t| *t == Some(table)) {
            Some(id) => id,
            None => {
                let free = tables
                    .iter()
                    .position(Option::is_none)
                    .ok_or_else(|| Error::unsupported(tr("用到了超过四张不同的量化表")))?;
                tables[free] = Some(table);
                free
            }
        };
        comp.quant = id;
    }
    Ok(tables)
}

/// 读出整张 JPEG 的系数。
pub fn read(data: &[u8]) -> Result<Jpeg> {
    let mut cur = Cursor::new(data)?;
    let mut jpeg: Option<Jpeg> = None;
    let mut progressive = false;
    let mut quant: [Option<[u16; 64]>; 4] = [None; 4];
    let mut latched: Vec<Option<[u16; 64]>> = Vec::new();
    let mut dc_tables: [Option<Table>; 4] = Default::default();
    let mut ac_tables: [Option<Table>; 4] = Default::default();
    let mut restart = 0usize;
    let mut segments = Vec::new();
    let mut scans = 0usize;
    loop {
        let m = cur.marker()?;
        match m {
            0xD9 => break,
            0xD8 => return Err(Error::corrupt(tr("SOI 出现在文件中间"))),
            0xDC => return Err(Error::unsupported(tr("尺寸要靠 DNL 标记给出的 JPEG"))),
            m if is_frame_marker(m) => {
                if jpeg.is_some() {
                    return Err(Error::corrupt(tr("出现了两个帧头")));
                }
                let f = parse_frame(cur.segment()?, m)?;
                progressive = f.progressive;
                latched = vec![None; f.components.len()];
                let (mx, my) = mcu_grid(f.width, f.height, &f.components);
                let planes = f
                    .components
                    .iter()
                    .map(|c| Plane::new(mx * c.h, my * c.v))
                    .collect();
                jpeg = Some(Jpeg {
                    width: f.width,
                    height: f.height,
                    components: f.components,
                    planes,
                    quant: [None; 4],
                    segments: Vec::new(),
                });
            }
            0xC4 => parse_huffman(cur.segment()?, &mut dc_tables, &mut ac_tables)?,
            0xDB => parse_quant(cur.segment()?, &mut quant)?,
            0xDD => {
                let body = cur.segment()?;
                let [hi, lo] = body else {
                    return Err(Error::corrupt(tr("DRI 段的长度不对")));
                };
                restart = usize::from(*hi) << 8 | usize::from(*lo);
            }
            0xDA => {
                let body = cur.segment()?;
                let Some(j) = jpeg.as_mut() else {
                    return Err(Error::corrupt(tr("扫描出现在帧头之前")));
                };
                let spec = parse_scan_header(body, &j.components, progressive)?;
                let mut dc: [Option<Decoder>; 4] = Default::default();
                let mut ac: [Option<Decoder>; 4] = Default::default();
                for sc in &spec.comps {
                    let wanted = j.components[sc.index].quant;
                    if latched[sc.index].is_none() {
                        latched[sc.index] = Some(
                            quant[wanted]
                                .ok_or_else(|| Error::corrupt(tr("分量用的量化表没有定义")))?,
                        );
                    }
                    if dc[sc.dc].is_none() {
                        dc[sc.dc] = dc_tables[sc.dc].as_ref().map(Decoder::new);
                    }
                    if ac[sc.ac].is_none() {
                        ac[sc.ac] = ac_tables[sc.ac].as_ref().map(Decoder::new);
                    }
                }
                cur.pos = scan::decode(j, data, cur.pos, &spec, &dc, &ac, restart)?;
                scans += 1;
            }
            0xE0..=0xEF | 0xFE => {
                let body = cur.segment()?;
                segments.push(Segment {
                    marker: m,
                    data: body.to_vec(),
                });
            }
            _ => {
                cur.segment()?;
            }
        }
    }
    let mut jpeg = jpeg.ok_or_else(|| Error::corrupt(tr("没有帧头")))?;
    if scans == 0 {
        return Err(Error::corrupt(tr("没有图像数据")));
    }
    jpeg.quant = assign_quant(&mut jpeg.components, &latched)?;
    jpeg.segments = segments;
    Ok(jpeg)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_things_that_are_not_jpeg() {
        assert!(read(b"").is_err());
        assert!(read(b"GIF89a").is_err());
        assert!(header(&[0xFF, 0xD8]).is_err());
    }

    #[test]
    fn the_cursor_skips_stuffing_fills_and_restart_markers() {
        let data = [
            0xFF, 0xD8, 0x12, 0xFF, 0x00, 0xFF, 0xD3, 0xFF, 0xFF, 0xFF, 0xE1, 0x00, 0x04, 1, 2,
            0xFF, 0xD9,
        ];
        let mut cur = Cursor::new(&data).unwrap();
        assert_eq!(cur.marker().unwrap(), 0xE1);
        assert_eq!(cur.segment().unwrap(), &[1, 2]);
        assert_eq!(cur.marker().unwrap(), 0xD9);
        assert!(cur.marker().is_err());
    }

    #[test]
    fn segment_lengths_are_checked() {
        let mut cur = Cursor {
            data: &[0xFF, 0xE1, 0x00, 0x01],
            pos: 2,
        };
        assert!(cur.segment().is_err());
        let mut cur = Cursor {
            data: &[0xFF, 0xE1, 0x00, 0x09, 1],
            pos: 2,
        };
        assert!(cur.segment().is_err());
    }
}
