//! 7z 文件头的解析：签名头、（常常压缩过的）文件头、固实块的描述、文件清单。
//!
//! 一切都带上限、不预先按声称的个数分配内存（上限见上一级模块里的常量），
//! 坏数据只会得到错误，不会 panic 或吃光内存。

use std::io::{self, Read};
use std::sync::Arc;

use super::bytes::{le32, le64, Bytes};
use super::{
    corrupt, id, not_7z, refuse, truncated, unsupported_layout, Coder, Folder, Stage, MAX_CODERS,
    MAX_ENCODED, MAX_FILES, MAX_FOLDERS, MAX_HEADER, MAX_ITEMS, MAX_STREAMS, SIGNATURE,
    START_HEADER,
};
use crate::archive::names;
use crate::archive::seq::{crc32, explain, Archive, Item, Packed};
use crate::i18n::tr;

/// 读签名头与文件头，列出清单。返回清单与所有固实块。
pub(super) fn parse(
    file: &Arc<Archive>,
    keep: fn(&str) -> bool,
) -> Result<(Vec<Item>, Vec<Folder>), String> {
    let mut head = [0u8; START_HEADER as usize];
    Packed::new(file.clone(), 0, START_HEADER)
        .read_exact(&mut head)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                not_7z()
            } else {
                explain(&e)
            }
        })?;
    if head[..6] != SIGNATURE {
        return Err(not_7z());
    }
    // 7-Zip 写压缩包是先留出签名头、写完才回头填：中途断了就剩全零
    if head[8..].iter().all(|&b| b == 0) {
        return Err(truncated());
    }
    if head[6] != 0 {
        return Err(tr("这个 7z 压缩包的版本太新，暂不支持").into());
    }
    if crc32(&head[12..]) != le32(&head[8..]) {
        return Err(corrupt());
    }
    let (offset, size, crc) = (le64(&head[12..]), le64(&head[20..]), le32(&head[28..]));
    if size == 0 {
        // 空压缩包
        return Ok((Vec::new(), Vec::new()));
    }
    if size > MAX_HEADER {
        return Err(corrupt());
    }
    let at = START_HEADER.checked_add(offset).ok_or_else(corrupt)?;
    let mut data = read_range(file, at, size)?;
    if crc32(&data) != crc {
        return Err(corrupt());
    }
    for _ in 0..MAX_ENCODED {
        let decoded = {
            let mut r = Bytes::new(&data);
            match r.u8()? {
                id::HEADER => return header(&mut r, keep),
                id::ENCODED_HEADER => decode_header(file, &streams_info(&mut r)?)?,
                _ => return Err(corrupt()),
            }
        };
        data = decoded;
    }
    Err(corrupt())
}

/// 读文件里的一段；够不着就是文件不完整。
fn read_range(file: &Arc<Archive>, at: u64, len: u64) -> Result<Vec<u8>, String> {
    let end = at.checked_add(len).ok_or_else(corrupt)?;
    if end > file.size() {
        return Err(truncated());
    }
    let mut data = vec![0u8; usize::try_from(len).map_err(|_| corrupt())?];
    Packed::new(file.clone(), at, end)
        .read_exact(&mut data)
        .map_err(|e| explain(&e))?;
    Ok(data)
}

/// 压缩过的文件头：第一个固实块解出来就是真正的文件头。
fn decode_header(file: &Arc<Archive>, layout: &Layout) -> Result<Vec<u8>, String> {
    let folder = layout.folders.first().ok_or_else(corrupt)?;
    if folder.unpack > MAX_HEADER {
        return Err(corrupt());
    }
    let mut data = Vec::new();
    folder
        .open(file)?
        .take(folder.unpack)
        .read_to_end(&mut data)
        .map_err(|e| explain(&e))?;
    if data.len() as u64 != folder.unpack {
        return Err(truncated());
    }
    if folder.crc.is_some_and(|want| crc32(&data) != want) {
        return Err(corrupt());
    }
    Ok(data)
}

/// 固实块，和每个文件在块里的位置。
#[derive(Default)]
struct Layout {
    folders: Vec<Folder>,
    /// 所有带数据的文件的数据段，按文件头里排的顺序（先第一个块里的，再第二个块里的……）。
    subs: Vec<Sub>,
}

/// 一个文件的数据段。
struct Sub {
    folder: usize,
    /// 在块解码之后的流里的起点与长度。
    offset: u64,
    size: u64,
    crc: Option<u32>,
}

/// 真正的文件头：压缩数据的分布，加上文件清单。
fn header(r: &mut Bytes, keep: fn(&str) -> bool) -> Result<(Vec<Item>, Vec<Folder>), String> {
    let mut layout = Layout::default();
    let mut files = None;
    loop {
        match r.u8()? {
            id::END => break,
            id::ARCHIVE_PROPERTIES => loop {
                if r.u8()? == id::END {
                    break;
                }
                r.skip_property()?;
            },
            // 额外的数据流：只有“外部数据”才会引用，而我们不认外部数据
            id::ADDITIONAL_STREAMS => {
                streams_info(r)?;
            }
            id::MAIN_STREAMS => layout = streams_info(r)?,
            id::FILES_INFO => files = Some(files_info(r)?),
            _ => return Err(corrupt()),
        }
    }
    let items = match files {
        Some(files) => items(files, &layout.subs, keep)?,
        None => Vec::new(),
    };
    Ok((items, layout.folders))
}

/// 压缩数据在文件里的分布。
struct Packs {
    /// 第一路压缩数据的位置，从签名头之后算起。
    pos: u64,
    sizes: Vec<u64>,
}

fn streams_info(r: &mut Bytes) -> Result<Layout, String> {
    let mut packs = Packs {
        pos: 0,
        sizes: Vec::new(),
    };
    let mut folders = Vec::new();
    let mut subs = None;
    loop {
        match r.u8()? {
            id::END => break,
            id::PACK_INFO => packs = pack_info(r)?,
            id::UNPACK_INFO => folders = unpack_info(r, &packs)?,
            id::SUBSTREAMS => subs = Some(substreams(r, &folders)?),
            _ => return Err(corrupt()),
        }
    }
    // 没写“每块里有几个文件”就是每块一个
    let subs = subs.unwrap_or_else(|| whole_folders(&folders));
    Ok(Layout { folders, subs })
}

fn pack_info(r: &mut Bytes) -> Result<Packs, String> {
    let pos = r.number()?;
    let count = r.count()?;
    if count > MAX_FILES {
        return Err(corrupt());
    }
    let mut sizes = Vec::new();
    loop {
        match r.u8()? {
            id::END => break,
            id::SIZE => {
                sizes = (0..count).map(|_| r.number()).collect::<Result<_, _>>()?;
            }
            // 压缩数据自己的校验和：解码之后文件有校验，这个用不上
            id::CRC => {
                r.digests(count)?;
            }
            _ => r.skip_property()?,
        }
    }
    if sizes.len() != count {
        return Err(corrupt());
    }
    Ok(Packs { pos, sizes })
}

/// 一直读到 `wanted` 为止，途中不认的属性跳过去。
fn wait_for(r: &mut Bytes, wanted: u8) -> Result<(), String> {
    loop {
        match r.u8()? {
            n if n == wanted => return Ok(()),
            id::END => return Err(corrupt()),
            _ => r.skip_property()?,
        }
    }
}

fn unpack_info(r: &mut Bytes, packs: &Packs) -> Result<Vec<Folder>, String> {
    wait_for(r, id::FOLDER)?;
    let count = r.count()?;
    if count > MAX_FOLDERS {
        return Err(corrupt());
    }
    // 外部数据：固实块的描述放在别的流里
    if r.u8()? != 0 {
        return Err(unsupported_layout());
    }
    let mut raws = (0..count)
        .map(|_| raw_folder(r))
        .collect::<Result<Vec<_>, _>>()?;
    wait_for(r, id::CODERS_UNPACK_SIZE)?;
    for raw in &mut raws {
        raw.sizes = (0..raw.outs())
            .map(|_| r.number())
            .collect::<Result<_, _>>()?;
    }
    loop {
        match r.u8()? {
            id::END => break,
            id::CRC => {
                for (raw, crc) in raws.iter_mut().zip(r.digests(count)?) {
                    raw.crc = crc;
                }
            }
            _ => r.skip_property()?,
        }
    }

    // 每个块用到几路压缩数据，就从压缩数据区里依次取几路
    let mut offset = START_HEADER.checked_add(packs.pos).ok_or_else(corrupt)?;
    let mut next = 0usize;
    let mut folders = Vec::with_capacity(raws.len());
    for raw in raws {
        let first = next;
        next = next.checked_add(raw.packed.len()).ok_or_else(corrupt)?;
        let sizes = packs.sizes.get(first..next).ok_or_else(corrupt)?;
        let start = offset;
        for &size in sizes {
            offset = offset.checked_add(size).ok_or_else(corrupt)?;
        }
        let size = *sizes.first().ok_or_else(corrupt)?;
        folders.push(raw.finish(start, size)?);
    }
    Ok(folders)
}

/// 刚解析出来、还没搭成链的固实块。
struct RawFolder {
    coders: Vec<Coder>,
    /// 把某一路输入接到某一路输出上：`(输入, 输出)`，编号是把所有解码器的输入（输出）连起来排的。
    binds: Vec<(usize, usize)>,
    /// 直接取自压缩数据区的输入。
    packed: Vec<usize>,
    /// 每一路输出解码出来的长度。
    sizes: Vec<u64>,
    crc: Option<u32>,
}

fn raw_folder(r: &mut Bytes) -> Result<RawFolder, String> {
    let count = r.count()?;
    if count == 0 || count > MAX_CODERS {
        return Err(corrupt());
    }
    let mut coders = Vec::with_capacity(count);
    for _ in 0..count {
        let flags = r.u8()?;
        // 最高位是“还有备选方法”，早就不用了
        if flags & 0x80 != 0 {
            return Err(unsupported_layout());
        }
        let id = r.take(usize::from(flags & 0x0F))?;
        if id.len() > 8 {
            return Err(corrupt());
        }
        let method = id.iter().fold(0u64, |acc, &b| acc << 8 | u64::from(b));
        // 带 0x10 的是多路输入输出的解码器（BCJ2 有四路输入）
        let (ins, outs) = if flags & 0x10 != 0 {
            (stream_count(r)?, stream_count(r)?)
        } else {
            (1, 1)
        };
        let props = if flags & 0x20 != 0 {
            let len = r.count()?;
            r.take(len)?.to_vec()
        } else {
            Vec::new()
        };
        coders.push(Coder {
            method,
            props,
            ins,
            outs,
        });
    }
    let total_in: usize = coders.iter().map(|c| c.ins).sum();
    let total_out: usize = coders.iter().map(|c| c.outs).sum();
    // 每个解码器的输出，除了最后的成品，都要接到别的解码器的输入上
    let bound = total_out - 1;
    if bound >= total_in {
        return Err(corrupt());
    }
    let mut binds = Vec::with_capacity(bound);
    let (mut used_in, mut used_out) = (vec![false; total_in], vec![false; total_out]);
    for _ in 0..bound {
        let (input, output) = (r.index(total_in)?, r.index(total_out)?);
        if std::mem::replace(&mut used_in[input], true)
            || std::mem::replace(&mut used_out[output], true)
        {
            return Err(corrupt());
        }
        binds.push((input, output));
    }
    let packed = if total_in - bound == 1 {
        // 只有一路的话不写，剩下的那个没接上的输入就是
        vec![used_in.iter().position(|&used| !used).ok_or_else(corrupt)?]
    } else {
        (0..total_in - bound)
            .map(|_| r.index(total_in))
            .collect::<Result<_, _>>()?
    };
    Ok(RawFolder {
        coders,
        binds,
        packed,
        sizes: Vec::new(),
        crc: None,
    })
}

fn stream_count(r: &mut Bytes) -> Result<usize, String> {
    match r.index(MAX_STREAMS + 1)? {
        0 => Err(corrupt()),
        n => Ok(n),
    }
}

impl RawFolder {
    fn outs(&self) -> usize {
        self.coders.iter().map(|c| c.outs).sum()
    }

    /// 成品是哪一路输出：没有被接到别处去的那个。
    fn main_out(&self) -> Result<usize, String> {
        (0..self.outs())
            .find(|out| self.binds.iter().all(|&(_, bound)| bound != *out))
            .ok_or_else(corrupt)
    }

    fn finish(self, start: u64, size: u64) -> Result<Folder, String> {
        let main = self.main_out()?;
        let unpack = *self.sizes.get(main).ok_or_else(corrupt)?;
        Ok(Folder {
            stages: self.stages(main),
            pack: (start, size),
            unpack,
            crc: self.crc,
        })
    }

    /// 从成品往回追，把解码器一级一级排出来（最后翻成从压缩数据往外的顺序）。
    /// 只认每级都是一进一出的单链；多路输入的（BCJ2）连同不认的方法一起拒绝。
    fn stages(&self, main: usize) -> Result<Vec<Stage>, String> {
        let mut stages = Vec::new();
        let mut output = main;
        let input = loop {
            // 产出 `output` 的解码器，以及它的输入从第几路起算
            let (mut first_in, mut first_out) = (0, 0);
            let mut found = None;
            for coder in &self.coders {
                if (first_out..first_out + coder.outs).contains(&output) {
                    found = Some((coder, first_in));
                    break;
                }
                first_in += coder.ins;
                first_out += coder.outs;
            }
            let (coder, input) = found.ok_or_else(corrupt)?;
            if coder.ins != 1 || coder.outs != 1 {
                return Err(refuse(coder.method));
            }
            let size = *self.sizes.get(output).ok_or_else(corrupt)?;
            stages.push(Stage::new(coder, size)?);
            match self.binds.iter().find(|&&(bound, _)| bound == input) {
                Some(&(_, next)) if stages.len() <= self.coders.len() => output = next,
                Some(_) => return Err(corrupt()),
                None => break input,
            }
        };
        if stages.len() != self.coders.len() || self.packed != [input] {
            return Err(corrupt());
        }
        stages.reverse();
        Ok(stages)
    }
}

/// 没写“每块里有几个文件”：每块就是一个文件。
fn whole_folders(folders: &[Folder]) -> Vec<Sub> {
    folders
        .iter()
        .enumerate()
        .map(|(folder, f)| Sub {
            folder,
            offset: 0,
            size: f.unpack,
            crc: f.crc,
        })
        .collect()
}

fn substreams(r: &mut Bytes, folders: &[Folder]) -> Result<Vec<Sub>, String> {
    let mut counts = vec![1usize; folders.len()];
    let mut kind;
    loop {
        kind = r.u8()?;
        match kind {
            id::NUM_UNPACK_STREAM => {
                for count in &mut counts {
                    *count = r.count()?;
                }
            }
            id::SIZE | id::CRC | id::END => break,
            _ => r.skip_property()?,
        }
    }
    let total = counts
        .iter()
        .try_fold(0usize, |sum, &n| sum.checked_add(n))
        .filter(|&total| total <= MAX_FILES)
        .ok_or_else(corrupt)?;

    // 每块里除最后一个文件之外的长度写在这里；最后一个是块的总长减去前面的
    let mut subs = Vec::new();
    for (folder, f) in folders.iter().enumerate() {
        let n = counts[folder];
        if n == 0 {
            continue;
        }
        let mut offset = 0u64;
        if n > 1 && kind != id::SIZE {
            return Err(corrupt());
        }
        for _ in 1..n {
            let size = r.number()?;
            subs.push(Sub {
                folder,
                offset,
                size,
                crc: None,
            });
            offset = offset.checked_add(size).ok_or_else(corrupt)?;
        }
        let size = f.unpack.checked_sub(offset).ok_or_else(corrupt)?;
        subs.push(Sub {
            folder,
            offset,
            size,
            crc: None,
        });
    }
    debug_assert_eq!(subs.len(), total);
    if kind == id::SIZE {
        kind = r.u8()?;
    }

    // 校验和：只有一个文件而且块自己有校验的，沿用块的；其余的在这里按顺序给出
    let inherits = |folder: usize| counts[folder] == 1 && folders[folder].crc.is_some();
    let needed: usize = (0..folders.len())
        .filter(|&folder| !inherits(folder))
        .map(|folder| counts[folder])
        .sum();
    let mut given = Vec::new();
    loop {
        match kind {
            id::END => break,
            id::CRC => given = r.digests(needed)?,
            _ => r.skip_property()?,
        }
        kind = r.u8()?;
    }
    let mut given = given.into_iter();
    let mut at = 0;
    for (folder, f) in folders.iter().enumerate() {
        for _ in 0..counts[folder] {
            subs[at].crc = if inherits(folder) {
                f.crc
            } else {
                given.next().flatten()
            };
            at += 1;
        }
    }
    Ok(subs)
}

/// 文件清单里我们用得到的几项（别的——时间、空文件标记、删除标记……——都不需要）。
struct Files {
    names: Vec<String>,
    /// 不带数据的条目：目录、空文件。
    empty: Vec<bool>,
    attrs: Vec<Option<u32>>,
}

fn files_info(r: &mut Bytes) -> Result<Files, String> {
    let count = usize::try_from(r.number()?)
        .ok()
        .filter(|&n| n <= MAX_FILES)
        .ok_or_else(corrupt)?;
    let mut files = Files {
        names: Vec::new(),
        empty: vec![false; count],
        attrs: vec![None; count],
    };
    loop {
        let kind = r.number()?;
        if kind == u64::from(id::END) {
            break;
        }
        let len = r.count()?;
        let mut data = Bytes::new(r.take(len)?);
        match u8::try_from(kind) {
            Ok(id::EMPTY_STREAM) => files.empty = data.bits(count)?,
            Ok(id::NAMES) => files.names = names_of(&mut data, count)?,
            Ok(id::WIN_ATTRIBUTES) => files.attrs = attributes(&mut data, count)?,
            _ => {}
        }
    }
    if files.names.len() != count {
        return Err(corrupt());
    }
    Ok(files)
}

/// 文件名：UTF-16 小端，各以一个 0 结尾。
fn names_of(data: &mut Bytes, count: usize) -> Result<Vec<String>, String> {
    // 外部数据：名字放在别的流里
    if data.u8()? != 0 {
        return Err(unsupported_layout());
    }
    let mut names = Vec::new();
    let mut units = Vec::new();
    let mut pairs = data.rest().chunks_exact(2);
    while names.len() < count {
        let pair = pairs.next().ok_or_else(corrupt)?;
        match u16::from_le_bytes([pair[0], pair[1]]) {
            0 => {
                names.push(String::from_utf16_lossy(&units));
                units.clear();
            }
            unit => units.push(unit),
        }
    }
    Ok(names)
}

/// Windows 文件属性；7-Zip 在 Unix 上把 `st_mode` 放在高 16 位，并置 0x8000。
fn attributes(data: &mut Bytes, count: usize) -> Result<Vec<Option<u32>>, String> {
    let defined = data.defined(count)?;
    if data.u8()? != 0 {
        return Err(unsupported_layout());
    }
    defined
        .into_iter()
        .map(|has| if has { data.u32().map(Some) } else { Ok(None) })
        .collect()
}

/// 是不是普通文件：目录、符号链接（链接的“内容”是目标路径）不是。
fn is_data_file(attrs: Option<u32>) -> bool {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    const UNIX_EXTENSION: u32 = 0x8000;
    let Some(attrs) = attrs else {
        return true;
    };
    if attrs & (DIRECTORY | REPARSE_POINT) != 0 {
        return false;
    }
    if attrs & UNIX_EXTENSION != 0 {
        let kind = (attrs >> 16) & 0o170_000;
        return kind == 0 || kind == 0o100_000;
    }
    true
}

/// 清单：带数据的、`keep` 认可的普通文件。
fn items(files: Files, subs: &[Sub], keep: fn(&str) -> bool) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    let mut data = subs.iter();
    for (i, name) in files.names.into_iter().enumerate() {
        // 目录和空文件没有数据，也没有什么可看的
        if files.empty[i] {
            continue;
        }
        let sub = data.next().ok_or_else(corrupt)?;
        let name = names::normalize(&name);
        if is_data_file(files.attrs[i]) && keep(&name) && items.len() < MAX_ITEMS {
            items.push(Item {
                name,
                stream: sub.folder,
                offset: sub.offset,
                size: sub.size,
                crc: sub.crc,
            });
        }
    }
    Ok(items)
}
