//! 自带的 ZIP 读取器：只读中央目录，支持 ZIP64、前置数据（自解压包）、存储与 deflate。
//!
//! 看图只需要“列条目、按名取内容”，没必要为此引入完整的 zip 库。
//! 不支持的（加密、deflate64、bzip2、LZMA 等）会明确报错而不是读出乱码。

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use flate2::read::DeflateDecoder;

use super::names;
use crate::i18n::{tr, tr_fmt};

const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const LOCATOR64_SIG: u32 = 0x0706_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;

const EOCD_LEN: u64 = 22;
const LOCATOR64_LEN: u64 = 20;
const LOCAL_LEN: u64 = 30;
/// 注释最长 64 KiB，结束记录一定落在文件尾部这么远的范围内。
const MAX_COMMENT: u64 = 65535;
/// 中央目录再大也不可能：每个条目至少 46 字节，百万级条目已经远超任何图集。
const MAX_DIRECTORY: u64 = 256 << 20;
/// 单个条目解压后的上限（图像不会比这更大，同时挡住压缩炸弹）。
const MAX_ENTRY: u64 = 1 << 30;
/// 先按声明的大小预留内存，但最多预留这么多（声明可能是假的）。
const PREALLOC_CAP: u64 = 64 << 20;

const FLAG_ENCRYPTED: u16 = 1;
const FLAG_UTF8: u16 = 1 << 11;
const FLAG_STRONG_ENCRYPTION: u16 = 1 << 6;
const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;
const METHOD_AES: u16 = 99;

pub struct Entry {
    /// 显示用的路径：以 `/` 分隔的 UTF-8。
    pub name: String,
    method: u16,
    encrypted: bool,
    comp_size: u64,
    size: u64,
    /// 本地文件头的位置（已加上前置数据的偏移）。
    offset: u64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }

    /// 解压后的大小。
    pub fn size(&self) -> u64 {
        self.size
    }
}

pub struct Index {
    pub entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
}

impl Index {
    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }
}

/// 按顺序读取小端整数的游标；越界一律返回 `None`，调用方统一报“目录损坏”。
struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let s = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn u16(&mut self) -> Option<u16> {
        self.bytes(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.bytes(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Option<u64> {
        self.bytes(8)
            .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.bytes(n).map(|_| ())
    }
}

fn io_err(e: std::io::Error) -> String {
    tr_fmt!("读取压缩包失败: {e}", e = e)
}

fn corrupt() -> String {
    tr("ZIP 文件损坏（目录不完整）").into()
}

/// 找不到结束记录：不是 ZIP，或者只下载了一半。
fn not_zip() -> String {
    tr("不是有效的 ZIP 文件，或文件不完整").into()
}

/// 结束记录里读出的目录位置。
struct Location {
    entries: u64,
    size: u64,
    offset: u64,
    /// 目录之后紧跟着的那条记录（结束记录或 ZIP64 结束记录）的位置，用来推算前置数据的长度。
    end_pos: u64,
}

pub fn parse<R: Read + Seek>(r: &mut R) -> Result<Index, String> {
    let loc = locate(r)?;
    // 文件前面多出一段数据（自解压 exe 等）时，记录里的偏移都要整体后移
    let shift = loc
        .end_pos
        .checked_sub(loc.size)
        .and_then(|d| d.checked_sub(loc.offset))
        .ok_or_else(corrupt)?;
    if loc.size > MAX_DIRECTORY {
        return Err(corrupt());
    }
    r.seek(SeekFrom::Start(loc.offset + shift))
        .map_err(io_err)?;
    let mut dir = vec![0u8; loc.size as usize];
    r.read_exact(&mut dir).map_err(|_| corrupt())?;

    let mut rd = Reader::new(&dir);
    // 声明的条目数只拿来预留空间：没有 ZIP64 的老压缩包里超过 65535 个条目时它会回绕，也可能是假的。
    // 真正的边界是目录自己的长度：读到不是条目头的东西（例如数字签名记录）就停。
    let mut entries = Vec::with_capacity((loc.entries as usize).min(dir.len() / 46));
    while rd.pos < dir.len() {
        if dir[rd.pos..].get(..4) != Some(&CENTRAL_SIG.to_le_bytes()[..]) {
            if entries.is_empty() {
                return Err(corrupt());
            }
            break;
        }
        entries.push(central_entry(&mut rd, shift)?);
    }
    let mut by_name = HashMap::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        by_name.entry(e.name.clone()).or_insert(i);
    }
    Ok(Index { entries, by_name })
}

fn locate<R: Read + Seek>(r: &mut R) -> Result<Location, String> {
    let len = r.seek(SeekFrom::End(0)).map_err(io_err)?;
    if len < EOCD_LEN {
        return Err(not_zip());
    }
    let tail_len = len.min(EOCD_LEN + MAX_COMMENT);
    let tail_start = len - tail_len;
    r.seek(SeekFrom::Start(tail_start)).map_err(io_err)?;
    let mut tail = vec![0u8; tail_len as usize];
    r.read_exact(&mut tail).map_err(io_err)?;

    // 从后往前找结束记录；注释长度必须刚好撑到文件尾（或之内），免得把注释里的伪签名当真
    let eocd = (0..=tail.len() - EOCD_LEN as usize)
        .rev()
        .find(|&i| {
            tail[i..i + 4] == EOCD_SIG.to_le_bytes() && {
                let clen = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
                i + EOCD_LEN as usize + clen <= tail.len()
            }
        })
        .ok_or_else(not_zip)?;
    let eocd_pos = tail_start + eocd as u64;

    let mut rd = Reader::new(&tail[eocd + 4..]);
    let (_disk, _cd_disk, _on_disk) = (rd.u16(), rd.u16(), rd.u16());
    let total = rd.u16().ok_or_else(corrupt)? as u64;
    let size = rd.u32().ok_or_else(corrupt)? as u64;
    let offset = rd.u32().ok_or_else(corrupt)? as u64;

    let needs64 = total == 0xFFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF;
    if !needs64 {
        return Ok(Location {
            entries: total,
            size,
            offset,
            end_pos: eocd_pos,
        });
    }
    locate64(r, eocd_pos).map(|l| {
        l.unwrap_or(Location {
            entries: total,
            size,
            offset,
            end_pos: eocd_pos,
        })
    })
}

/// 读取 ZIP64 结束记录；没有 ZIP64 定位器就返回 `None`（沿用普通结束记录里的值）。
fn locate64<R: Read + Seek>(r: &mut R, eocd_pos: u64) -> Result<Option<Location>, String> {
    let Some(locator_pos) = eocd_pos.checked_sub(LOCATOR64_LEN) else {
        return Ok(None);
    };
    r.seek(SeekFrom::Start(locator_pos)).map_err(io_err)?;
    let mut buf = [0u8; LOCATOR64_LEN as usize];
    r.read_exact(&mut buf).map_err(io_err)?;
    let mut rd = Reader::new(&buf);
    if rd.u32() != Some(LOCATOR64_SIG) {
        return Ok(None);
    }
    rd.skip(4).ok_or_else(corrupt)?;
    let rec_pos = rd.u64().ok_or_else(corrupt)?;

    r.seek(SeekFrom::Start(rec_pos)).map_err(io_err)?;
    let mut rec = [0u8; 56];
    r.read_exact(&mut rec).map_err(|_| corrupt())?;
    let mut rd = Reader::new(&rec);
    if rd.u32() != Some(EOCD64_SIG) {
        return Err(corrupt());
    }
    // 记录大小(8) 制作版本(2) 需要版本(2) 本盘(4) 目录起始盘(4) 本盘条目数(8)
    rd.skip(8 + 2 + 2 + 4 + 4 + 8).ok_or_else(corrupt)?;
    let entries = rd.u64().ok_or_else(corrupt)?;
    let size = rd.u64().ok_or_else(corrupt)?;
    let offset = rd.u64().ok_or_else(corrupt)?;
    Ok(Some(Location {
        entries,
        size,
        offset,
        end_pos: rec_pos,
    }))
}

fn central_entry(rd: &mut Reader, shift: u64) -> Result<Entry, String> {
    if rd.u32() != Some(CENTRAL_SIG) {
        return Err(corrupt());
    }
    rd.skip(4).ok_or_else(corrupt)?; // 制作版本、需要版本
    let flags = rd.u16().ok_or_else(corrupt)?;
    let method = rd.u16().ok_or_else(corrupt)?;
    rd.skip(4).ok_or_else(corrupt)?; // 修改时间、日期
    let _crc = rd.u32().ok_or_else(corrupt)?;
    let mut comp_size = rd.u32().ok_or_else(corrupt)? as u64;
    let mut size = rd.u32().ok_or_else(corrupt)? as u64;
    let name_len = rd.u16().ok_or_else(corrupt)? as usize;
    let extra_len = rd.u16().ok_or_else(corrupt)? as usize;
    let comment_len = rd.u16().ok_or_else(corrupt)? as usize;
    rd.skip(2 + 2 + 4).ok_or_else(corrupt)?; // 起始盘、内部属性、外部属性
    let mut offset = rd.u32().ok_or_else(corrupt)? as u64;
    let raw_name = rd.bytes(name_len).ok_or_else(corrupt)?;
    let extra = rd.bytes(extra_len).ok_or_else(corrupt)?;
    rd.skip(comment_len).ok_or_else(corrupt)?;

    let mut unicode_name = None;
    let mut fields = Reader::new(extra);
    while let (Some(id), Some(len)) = (fields.u16(), fields.u16()) {
        let Some(data) = fields.bytes(len as usize) else {
            break;
        };
        match id {
            // ZIP64 扩展：只包含在 32 位字段里写成 0xFFFFFFFF 的那些，顺序固定
            0x0001 => {
                let mut z = Reader::new(data);
                if size == 0xFFFF_FFFF {
                    size = z.u64().ok_or_else(corrupt)?;
                }
                if comp_size == 0xFFFF_FFFF {
                    comp_size = z.u64().ok_or_else(corrupt)?;
                }
                if offset == 0xFFFF_FFFF {
                    offset = z.u64().ok_or_else(corrupt)?;
                }
            }
            // Info-ZIP Unicode 路径：版本(1)、原名的 CRC32(4)、UTF-8 名字
            0x7075 if data.len() > 5 && data[0] == 1 => {
                unicode_name = std::str::from_utf8(&data[5..]).ok().map(str::to_owned);
            }
            _ => {}
        }
    }

    let name = unicode_name.unwrap_or_else(|| names::decode(raw_name, flags & FLAG_UTF8 != 0));
    Ok(Entry {
        name: name.replace('\\', "/"),
        method,
        encrypted: flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0 || method == METHOD_AES,
        comp_size,
        size,
        offset: offset.checked_add(shift).ok_or_else(corrupt)?,
    })
}

/// 读出一个条目的全部内容。
pub fn read_entry<R: Read + Seek>(r: &mut R, e: &Entry) -> Result<Vec<u8>, String> {
    if e.encrypted {
        return Err(tr("压缩包里的这张图有密码保护，暂不支持").into());
    }
    if e.size > MAX_ENTRY {
        return Err(tr("压缩包里的这张图太大").into());
    }
    r.seek(SeekFrom::Start(e.offset)).map_err(io_err)?;
    let mut head = [0u8; LOCAL_LEN as usize];
    r.read_exact(&mut head)
        .map_err(|_| tr("ZIP 文件损坏（找不到条目数据）").to_string())?;
    let mut rd = Reader::new(&head);
    if rd.u32() != Some(LOCAL_SIG) {
        return Err(tr("ZIP 文件损坏（条目头不对）").into());
    }
    rd.skip(22).ok_or_else(corrupt)?;
    let name_len = rd.u16().ok_or_else(corrupt)? as u64;
    let extra_len = rd.u16().ok_or_else(corrupt)? as u64;
    r.seek(SeekFrom::Start(e.offset + LOCAL_LEN + name_len + extra_len))
        .map_err(io_err)?;

    let mut out = Vec::with_capacity(e.size.min(PREALLOC_CAP) as usize);
    let compressed = r.take(e.comp_size);
    match e.method {
        METHOD_STORE => {
            compressed
                .take(e.size + 1)
                .read_to_end(&mut out)
                .map_err(io_err)?;
        }
        METHOD_DEFLATE => {
            DeflateDecoder::new(compressed)
                .take(e.size + 1)
                .read_to_end(&mut out)
                .map_err(|err| tr_fmt!("解压失败（数据损坏）: {err}", err = err))?;
        }
        other => {
            return Err(tr_fmt!(
                "不支持的压缩方式（{method}）",
                method = method_name(other)
            ))
        }
    }
    if out.len() as u64 != e.size {
        return Err(tr("解压后的大小与记录不符，文件可能已损坏").into());
    }
    Ok(out)
}

fn method_name(method: u16) -> String {
    match method {
        9 => "deflate64".into(),
        12 => "bzip2".into(),
        14 => "LZMA".into(),
        93 => "zstd".into(),
        95 => "xz".into(),
        98 => "PPMd".into(),
        m => tr_fmt!("方法 {m}", m = m),
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    //! 测试用的 ZIP 写入器：能造出各种形态的压缩包（存储/deflate、ZIP64、前置数据、Unicode 路径）。

    use std::io::Write;

    use flate2::write::DeflateEncoder;
    use flate2::Compression;

    pub struct Item<'a> {
        pub name: &'a [u8],
        pub data: &'a [u8],
        pub deflate: bool,
        pub utf8_flag: bool,
        pub unicode_extra: Option<&'a str>,
        pub encrypted: bool,
        /// 覆盖压缩方式编号（造“不支持的方法”用）。
        pub method: Option<u16>,
    }

    impl<'a> Item<'a> {
        pub fn stored(name: &'a str, data: &'a [u8]) -> Self {
            Self {
                name: name.as_bytes(),
                data,
                deflate: false,
                utf8_flag: false,
                unicode_extra: None,
                encrypted: false,
                method: None,
            }
        }

        pub fn deflated(name: &'a str, data: &'a [u8]) -> Self {
            Self {
                deflate: true,
                ..Self::stored(name, data)
            }
        }
    }

    #[derive(Default)]
    pub struct Options {
        pub prefix: Vec<u8>,
        pub zip64: bool,
        pub comment: Vec<u8>,
    }

    fn le16(v: &mut Vec<u8>, x: u16) {
        v.extend(x.to_le_bytes());
    }
    fn le32(v: &mut Vec<u8>, x: u32) {
        v.extend(x.to_le_bytes());
    }
    fn le64(v: &mut Vec<u8>, x: u64) {
        v.extend(x.to_le_bytes());
    }

    pub fn build(items: &[Item], opts: &Options) -> Vec<u8> {
        let mut out = opts.prefix.clone();
        let base = out.len() as u64;
        let mut central = Vec::new();
        for it in items {
            let packed = if it.deflate {
                let mut e = DeflateEncoder::new(Vec::new(), Compression::default());
                e.write_all(it.data).unwrap();
                e.finish().unwrap()
            } else {
                it.data.to_vec()
            };
            let method = it.method.unwrap_or(if it.deflate { 8 } else { 0 });
            let mut flags = 0u16;
            if it.utf8_flag {
                flags |= 1 << 11;
            }
            if it.encrypted {
                flags |= 1;
            }
            let local_offset = out.len() as u64 - base;

            le32(&mut out, 0x0403_4b50);
            le16(&mut out, 20);
            le16(&mut out, flags);
            le16(&mut out, method);
            le32(&mut out, 0); // 时间日期
            le32(&mut out, 0); // CRC：读取器不校验
            le32(&mut out, packed.len() as u32);
            le32(&mut out, it.data.len() as u32);
            le16(&mut out, it.name.len() as u16);
            le16(&mut out, 0);
            out.extend(it.name);
            out.extend(&packed);

            let mut extra = Vec::new();
            if let Some(u) = it.unicode_extra {
                le16(&mut extra, 0x7075);
                le16(&mut extra, (5 + u.len()) as u16);
                extra.push(1);
                le32(&mut extra, 0);
                extra.extend(u.as_bytes());
            }
            let (comp32, size32, off32) = if opts.zip64 {
                (0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF)
            } else {
                (
                    packed.len() as u32,
                    it.data.len() as u32,
                    local_offset as u32,
                )
            };
            if opts.zip64 {
                le16(&mut extra, 0x0001);
                le16(&mut extra, 24);
                le64(&mut extra, it.data.len() as u64);
                le64(&mut extra, packed.len() as u64);
                le64(&mut extra, local_offset);
            }
            le32(&mut central, 0x0201_4b50);
            le16(&mut central, 20);
            le16(&mut central, 20);
            le16(&mut central, flags);
            le16(&mut central, method);
            le32(&mut central, 0);
            le32(&mut central, 0);
            le32(&mut central, comp32);
            le32(&mut central, size32);
            le16(&mut central, it.name.len() as u16);
            le16(&mut central, extra.len() as u16);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le16(&mut central, 0);
            le32(&mut central, 0);
            le32(&mut central, off32);
            central.extend(it.name);
            central.extend(&extra);
        }
        let cd_offset = out.len() as u64 - base;
        let cd_size = central.len() as u64;
        out.extend(&central);
        if opts.zip64 {
            let rec_pos = out.len() as u64 - base;
            le32(&mut out, 0x0606_4b50);
            le64(&mut out, 44);
            le16(&mut out, 45);
            le16(&mut out, 45);
            le32(&mut out, 0);
            le32(&mut out, 0);
            le64(&mut out, items.len() as u64);
            le64(&mut out, items.len() as u64);
            le64(&mut out, cd_size);
            le64(&mut out, cd_offset);
            le32(&mut out, 0x0706_4b50);
            le32(&mut out, 0);
            le64(&mut out, rec_pos + base);
            le32(&mut out, 1);
        }
        le32(&mut out, 0x0605_4b50);
        le16(&mut out, 0);
        le16(&mut out, 0);
        let n = if opts.zip64 {
            0xFFFF
        } else {
            items.len() as u16
        };
        le16(&mut out, n);
        le16(&mut out, n);
        le32(
            &mut out,
            if opts.zip64 {
                0xFFFF_FFFF
            } else {
                cd_size as u32
            },
        );
        le32(
            &mut out,
            if opts.zip64 {
                0xFFFF_FFFF
            } else {
                cd_offset as u32
            },
        );
        le16(&mut out, opts.comment.len() as u16);
        out.extend(&opts.comment);
        out
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::testkit::{build, Item, Options};
    use super::*;
    use crate::i18n::{with_lang, Lang};

    fn open(bytes: Vec<u8>) -> (Cursor<Vec<u8>>, Result<Index, String>) {
        let mut c = Cursor::new(bytes);
        let idx = parse(&mut c);
        (c, idx)
    }

    fn read(c: &mut Cursor<Vec<u8>>, idx: &Index, name: &str) -> Result<Vec<u8>, String> {
        read_entry(c, idx.find(name).expect("条目存在"))
    }

    #[test]
    fn lists_and_reads_stored_and_deflated_entries() {
        let big: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        let zip = build(
            &[
                Item::stored("a.png", b"AAAA"),
                Item::deflated("dir/b.jpg", &big),
                Item::stored("dir/", b""),
                Item::deflated("empty.bmp", b""),
            ],
            &Options::default(),
        );
        let (mut c, idx) = open(zip);
        let idx = idx.unwrap();
        let names: Vec<&str> = idx.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a.png", "dir/b.jpg", "dir/", "empty.bmp"]);
        assert!(idx.entries[2].is_dir() && !idx.entries[0].is_dir());
        assert_eq!(read(&mut c, &idx, "a.png").unwrap(), b"AAAA");
        assert_eq!(read(&mut c, &idx, "dir/b.jpg").unwrap(), big);
        assert_eq!(read(&mut c, &idx, "empty.bmp").unwrap(), b"");
        assert!(idx.find("nope").is_none());
    }

    #[test]
    fn zip64_directory_is_understood() {
        let zip = build(
            &[
                Item::deflated("x.png", b"hello hello hello"),
                Item::stored("y.png", b"yy"),
            ],
            &Options {
                zip64: true,
                ..Options::default()
            },
        );
        let (mut c, idx) = open(zip);
        let idx = idx.unwrap();
        assert_eq!(idx.entries.len(), 2);
        assert_eq!(read(&mut c, &idx, "x.png").unwrap(), b"hello hello hello");
        assert_eq!(read(&mut c, &idx, "y.png").unwrap(), b"yy");
    }

    #[test]
    fn data_before_the_archive_shifts_offsets() {
        // 自解压包：前面是一段可执行代码
        for zip64 in [false, true] {
            let zip = build(
                &[
                    Item::stored("p.png", b"1234"),
                    Item::deflated("q.png", b"abcabcabc"),
                ],
                &Options {
                    prefix: vec![0x4D; 1000],
                    zip64,
                    ..Options::default()
                },
            );
            let (mut c, idx) = open(zip);
            let idx = idx.unwrap_or_else(|e| panic!("zip64={zip64}: {e}"));
            assert_eq!(
                read(&mut c, &idx, "p.png").unwrap(),
                b"1234",
                "zip64={zip64}"
            );
            assert_eq!(
                read(&mut c, &idx, "q.png").unwrap(),
                b"abcabcabc",
                "zip64={zip64}"
            );
        }
    }

    #[test]
    fn archive_comment_is_skipped_even_if_it_contains_a_fake_signature() {
        let mut comment = b"hello ".to_vec();
        comment.extend(EOCD_SIG.to_le_bytes());
        comment.extend([0xFF; 18]); // 伪记录：注释长度字段会指向文件尾之外
        let zip = build(
            &[Item::stored("c.png", b"cc")],
            &Options {
                comment,
                ..Options::default()
            },
        );
        let (mut c, idx) = open(zip);
        let idx = idx.unwrap();
        assert_eq!(read(&mut c, &idx, "c.png").unwrap(), b"cc");
    }

    #[test]
    fn names_use_utf8_flag_unicode_extra_field_or_fall_back() {
        let flagged = Item {
            utf8_flag: true,
            ..Item::stored("", b"1")
        };
        let flagged = Item {
            name: "图/一.png".as_bytes(),
            ..flagged
        };
        let extra = Item {
            unicode_extra: Some("日本語.png"),
            name: &[0x93, 0xFA, 0x96, 0x7B, b'.', b'p', b'n', b'g'],
            ..Item::stored("", b"2")
        };
        let backslash = Item::stored("sub\\x.png", b"3");
        let (_, idx) = open(build(&[flagged, extra, backslash], &Options::default()));
        let idx = idx.unwrap();
        let names: Vec<&str> = idx.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["图/一.png", "日本語.png", "sub/x.png"]);
    }

    #[test]
    fn unsupported_and_encrypted_entries_report_why() {
        let enc = Item {
            encrypted: true,
            ..Item::stored("secret.png", b"xx")
        };
        let lzma = Item {
            method: Some(14),
            ..Item::stored("lzma.png", b"xx")
        };
        let (mut c, idx) = open(build(&[enc, lzma], &Options::default()));
        let idx = idx.unwrap();
        let e = read(&mut c, &idx, "secret.png").unwrap_err();
        assert!(e.contains("密码"), "{e}");
        let e = read(&mut c, &idx, "lzma.png").unwrap_err();
        assert!(e.contains("LZMA"), "{e}");
    }

    #[test]
    fn the_reasons_are_given_in_english_when_asked_to() {
        with_lang(Lang::En, || {
            let enc = Item {
                encrypted: true,
                ..Item::stored("secret.png", b"xx")
            };
            let lzma = Item {
                method: Some(14),
                ..Item::stored("lzma.png", b"xx")
            };
            let odd = Item {
                method: Some(77),
                ..Item::stored("odd.png", b"xx")
            };
            let (mut c, idx) = open(build(&[enc, lzma, odd], &Options::default()));
            let idx = idx.unwrap();
            assert_eq!(
                read(&mut c, &idx, "secret.png").unwrap_err(),
                "This image in the archive is password-protected, which isn’t supported yet"
            );
            assert_eq!(
                read(&mut c, &idx, "lzma.png").unwrap_err(),
                "Unsupported compression method (LZMA)"
            );
            assert_eq!(
                read(&mut c, &idx, "odd.png").unwrap_err(),
                "Unsupported compression method (method 77)"
            );
            let junk = open(b"not a zip file at all, really not".to_vec()).1;
            assert_eq!(
                junk.err().unwrap(),
                "Not a valid ZIP file, or the file is incomplete"
            );
        });
    }

    #[test]
    fn corrupt_and_foreign_files_are_rejected_without_panicking() {
        for bytes in [
            vec![],
            vec![0u8; 10],
            b"not a zip file at all, really not".to_vec(),
        ] {
            let (_, idx) = open(bytes);
            assert!(idx.is_err());
        }
        // 目录被截断
        let zip = build(
            &[Item::stored("a.png", b"a"), Item::stored("b.png", b"b")],
            &Options::default(),
        );
        let cut = zip.len() - 22 - 20;
        let mut broken = zip[..cut].to_vec();
        broken.extend(&zip[zip.len() - 22..]);
        assert!(open(broken).1.is_err());
        // 乱改字节：不论结果如何都不能 panic
        for i in 0..zip.len() {
            let mut z = zip.clone();
            z[i] ^= 0xFF;
            let (mut c, idx) = open(z);
            if let Ok(idx) = idx {
                for e in &idx.entries {
                    let _ = read_entry(&mut c, e);
                }
            }
        }
    }

    #[test]
    fn declared_size_larger_or_smaller_than_the_data_is_an_error() {
        let zip = build(
            &[Item::deflated("a.png", &[7u8; 5000])],
            &Options::default(),
        );
        let (mut c, idx) = open(zip);
        let mut idx = idx.unwrap();
        idx.entries[0].size = 4000;
        assert!(
            read_entry(&mut c, &idx.entries[0]).is_err(),
            "实际比声明的大"
        );
        idx.entries[0].size = 6000;
        assert!(
            read_entry(&mut c, &idx.entries[0]).is_err(),
            "实际比声明的小"
        );
        idx.entries[0].size = MAX_ENTRY + 1;
        assert!(read_entry(&mut c, &idx.entries[0])
            .unwrap_err()
            .contains("太大"));
    }
}
