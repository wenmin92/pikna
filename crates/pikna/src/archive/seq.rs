//! 按顺序解码的压缩包（7z、压缩过的 TAR）共用的部分。
//!
//! ZIP 的条目各自独立，直接跳过去读就行。这类压缩包不一样：数据排成一条或几条“流”
//! （7z 的固实块、`.tar.gz` 解压之后的整个输出），条目只是流里的一段，想读它就得把所在的流从头解到那里。
//! 所以读取用“游标”：顺着翻页时接着往下解，往回翻或者换了一条流才从头再来——和 RAR 的固实压缩是一回事。
//!
//! 游标里的解码器读的是 [`Packed`]，它随用随开压缩包文件；[`Opened::release`] 把文件句柄放掉，
//! 解码进度原样保留，下次读的时候自己重新打开接着用。这样压缩包在查看期间不会被占着，
//! 也不需要像 RAR 那样为此保存解码器的内部状态。

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use flate2::Crc;

use super::slot::Slot;
use super::Stamp;
use crate::i18n::{tr, tr_fmt};

/// 单个条目解压后的上限，与 ZIP、RAR 一致。
const MAX_ENTRY: u64 = 1 << 30;
/// 先按声明的大小预留内存，但最多预留这么多（声明可能是假的）。
const PREALLOC_CAP: u64 = 64 << 20;
/// 缓冲区一次最少与最多读多少：头部这类零碎的读取不必每次都读满，大块的数据则越大越划算。
const MIN_REFILL: usize = 4 << 10;
const MAX_REFILL: usize = 64 << 10;

/// 压缩包文件：随用随开，闲下来就关。
pub struct Archive {
    path: PathBuf,
    /// 第一次打开时文件的修改时间与长度。之后重新打开的文件对不上，就说明压缩包被换过了。
    stamp: Stamp,
    file: Mutex<Option<File>>,
    /// 测试专用：拿内存当压缩包。把成千上万个改坏的压缩包逐个写成文件太慢（杀毒软件会逐个扫描）。
    #[cfg(test)]
    memory: Option<Vec<u8>>,
}

/// 压缩包在打开之后被改动了。
#[derive(Debug)]
struct Changed;

impl fmt::Display for Changed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(tr("压缩包刚刚被改动过，请重新打开"))
    }
}

impl Error for Changed {}

impl Archive {
    pub fn open(path: &Path) -> Result<Arc<Archive>, String> {
        let file = File::open(path).map_err(|e| tr_fmt!("无法打开压缩包: {e}", e = e))?;
        let meta = file
            .metadata()
            .map_err(|e| tr_fmt!("无法读取压缩包: {e}", e = e))?;
        let stamp = (
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            meta.len(),
        );
        Ok(Arc::new(Archive {
            path: path.to_path_buf(),
            stamp,
            file: Mutex::new(Some(file)),
            #[cfg(test)]
            memory: None,
        }))
    }

    /// 拿一段内存当压缩包（测试用）。
    #[cfg(all(test, feature = "sevenz"))]
    pub fn in_memory(bytes: &[u8]) -> Arc<Archive> {
        Arc::new(Archive {
            path: PathBuf::new(),
            stamp: (SystemTime::UNIX_EPOCH, bytes.len() as u64),
            file: Mutex::new(None),
            memory: Some(bytes.to_vec()),
        })
    }

    /// 文件长度。
    pub fn size(&self) -> u64 {
        self.stamp.1
    }

    /// 从 `pos` 起读，读到多少算多少（到文件尾为 0）；文件没开着就先开。
    pub fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
        #[cfg(test)]
        if let Some(bytes) = &self.memory {
            let start = usize::try_from(pos).map_or(bytes.len(), |p| p.min(bytes.len()));
            let n = buf.len().min(bytes.len() - start);
            buf[..n].copy_from_slice(&bytes[start..start + n]);
            return Ok(n);
        }
        let mut slot = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(self.reopen()?);
        }
        let Some(file) = slot.as_ref() else {
            return Ok(0);
        };
        loop {
            match positional_read(file, buf, pos) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                other => return other,
            }
        }
    }

    /// 放掉文件句柄；下一次读会自己重新打开。
    pub fn close(&self) {
        *self.file.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn reopen(&self) -> io::Result<File> {
        let file = File::open(&self.path)?;
        let meta = file.metadata()?;
        let now = (
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            meta.len(),
        );
        if now != self.stamp {
            return Err(io::Error::other(Changed));
        }
        Ok(file)
    }
}

#[cfg(unix)]
fn positional_read(file: &File, buf: &mut [u8], pos: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, pos)
}

#[cfg(windows)]
fn positional_read(file: &File, buf: &mut [u8], pos: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, pos)
}

/// 能跳过一段的输入流。
pub trait Source: Read + Send {
    /// 丢掉接下来的 `n` 字节，返回实际丢掉了多少（到流尾就会少）。
    /// 解码器只能老老实实解出来再扔掉；直接读文件的 [`Packed`] 是跳过去的。
    fn skip(&mut self, n: u64) -> io::Result<u64> {
        discard(self, n)
    }
}

fn discard<R: Read + ?Sized>(reader: &mut R, n: u64) -> io::Result<u64> {
    let mut sink = vec![0u8; n.min(MAX_REFILL as u64) as usize];
    let mut done = 0u64;
    while done < n {
        let want = (n - done).min(sink.len() as u64) as usize;
        match reader.read(&mut sink[..want]) {
            Ok(0) => break,
            Ok(got) => done += got as u64,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

/// 给任何读取器套上“只能读着扔掉”的跳过。
pub struct Sequential<R>(pub R);

impl<R: Read> Read for Sequential<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl<R: Read + Send> Source for Sequential<R> {}

/// 压缩包文件里的一段 `[pos, end)`，自带缓冲。
pub struct Packed {
    file: Arc<Archive>,
    /// 下一个要读的字节在文件里的位置。
    pos: u64,
    end: u64,
    /// 已经读进来、位置从 `pos` 起连续的字节（`buf[at..]` 是还没用掉的）。
    buf: Vec<u8>,
    at: usize,
}

impl Packed {
    pub fn new(file: Arc<Archive>, pos: u64, end: u64) -> Self {
        let end = end.min(file.size());
        Self {
            file,
            pos,
            end,
            buf: Vec::new(),
            at: 0,
        }
    }

    /// 下一个要读的字节在文件里的位置（`xz` 要靠它算块的长度）。
    #[cfg(any(feature = "sevenz", test))]
    pub fn position(&self) -> u64 {
        self.pos
    }

    fn remaining(&self) -> usize {
        usize::try_from(self.end.saturating_sub(self.pos)).unwrap_or(usize::MAX)
    }

    fn buffered(&self) -> usize {
        self.buf.len() - self.at
    }

    /// 缓冲区空了的时候再读一批进来。
    fn refill(&mut self, want: usize) -> io::Result<()> {
        self.at = 0;
        self.buf.clear();
        let want = want.min(self.remaining());
        self.buf.resize(want, 0);
        match self.file.read_at(&mut self.buf, self.pos) {
            Ok(got) => {
                self.buf.truncate(got);
                Ok(())
            }
            Err(e) => {
                self.buf.clear();
                Err(e)
            }
        }
    }
}

impl Read for Packed {
    fn read(&mut self, dest: &mut [u8]) -> io::Result<usize> {
        if dest.is_empty() || self.remaining() == 0 {
            return Ok(0);
        }
        if self.buffered() == 0 {
            if dest.len() >= MAX_REFILL {
                // 要的比缓冲区还大：绕过缓冲，直接读进去
                let want = dest.len().min(self.remaining());
                let got = self.file.read_at(&mut dest[..want], self.pos)?;
                self.pos += got as u64;
                return Ok(got);
            }
            self.refill(dest.len().clamp(MIN_REFILL, MAX_REFILL))?;
        }
        let n = dest.len().min(self.buffered());
        dest[..n].copy_from_slice(&self.buf[self.at..self.at + n]);
        self.at += n;
        self.pos += n as u64;
        Ok(n)
    }
}

impl BufRead for Packed {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.buffered() == 0 && self.remaining() > 0 {
            self.refill(MAX_REFILL)?;
        }
        Ok(&self.buf[self.at..])
    }

    fn consume(&mut self, amt: usize) {
        let amt = amt.min(self.buffered());
        self.at += amt;
        self.pos += amt as u64;
    }
}

impl Source for Packed {
    fn skip(&mut self, n: u64) -> io::Result<u64> {
        let n = n.min(self.end.saturating_sub(self.pos));
        if n <= self.buffered() as u64 {
            self.at += n as usize;
        } else {
            self.buf.clear();
            self.at = 0;
        }
        self.pos += n;
        Ok(n)
    }
}

/// 条目：流里的一段。
pub struct Item {
    /// 统一用 `/` 分隔。
    pub name: String,
    /// 在哪一条流里（7z 是固实块的编号，TAR 只有一条）。
    pub stream: usize,
    /// 在流（解码之后）里的起点与长度。
    pub offset: u64,
    pub size: u64,
    /// 压缩包里记的校验和；没记就不校验。
    pub crc: Option<u32>,
}

/// 各个格式怎么把一条流从头解出来。
pub trait Streams: Send + Sync {
    fn open(&self, stream: usize, file: &Arc<Archive>) -> Result<Box<dyn Source>, String>;
}

/// 一个已打开的压缩包：清单常驻，解码器随用随开。
pub struct Opened {
    file: Arc<Archive>,
    items: Vec<Item>,
    streams: Box<dyn Streams>,
    work: Mutex<Option<Cursor>>,
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opened")
            .field("path", &self.file.path)
            .field("items", &self.items.len())
            .finish()
    }
}

/// 解了一半的流：下一个要读的字节在流里的位置是 `pos`。
struct Cursor {
    stream: usize,
    pos: u64,
    reader: Box<dyn Source>,
}

impl Cursor {
    /// 取出 `item` 的全部内容。
    fn extract(&mut self, item: &Item) -> io::Result<Vec<u8>> {
        let mut gap = item.offset - self.pos;
        while gap > 0 {
            let skipped = self.reader.skip(gap)?;
            if skipped == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            gap -= skipped;
            self.pos += skipped;
        }
        let mut out = Vec::with_capacity(item.size.min(PREALLOC_CAP) as usize);
        let got = (&mut self.reader).take(item.size).read_to_end(&mut out);
        self.pos += out.len() as u64;
        got?;
        if out.len() as u64 != item.size {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(out)
    }
}

impl Opened {
    pub fn new(file: Arc<Archive>, items: Vec<Item>, streams: Box<dyn Streams>) -> Self {
        Self {
            file,
            items,
            streams,
            work: Mutex::new(None),
        }
    }

    /// 清单里所有条目的名字。
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|item| item.name.as_str())
    }

    /// 条目解压后的大小；没有这个条目为 `None`。
    pub fn size_of(&self, name: &str) -> Option<u64> {
        self.find(name).map(|item| item.size)
    }

    /// 读出一个条目的全部内容。
    pub fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        let item = self
            .find(name)
            .ok_or_else(|| tr_fmt!("压缩包里找不到 {name}", name = name))?;
        if item.size > MAX_ENTRY {
            return Err(tr_fmt!("{name} 太大，无法打开", name = name));
        }
        let mut work = self.work();
        // 游标已经越过了这个条目（或者在另一条流里）就得从头再来
        let usable = work
            .as_ref()
            .is_some_and(|c| c.stream == item.stream && c.pos <= item.offset);
        if !usable {
            *work = None;
            let reader = self.streams.open(item.stream, &self.file)?;
            *work = Some(Cursor {
                stream: item.stream,
                pos: 0,
                reader,
            });
        }
        let Some(cursor) = work.as_mut() else {
            return Err(tr("解压器没有准备好").into());
        };
        let extracted = cursor.extract(item);
        let data = match extracted {
            Ok(data) => data,
            Err(e) => {
                // 解到一半出了错：游标的位置不可信了
                *work = None;
                return Err(explain(&e));
            }
        };
        if item.crc.is_some_and(|want| crc32(&data) != want) {
            return Err(tr("压缩包已损坏（数据校验没有通过）").into());
        }
        Ok(data)
    }

    /// 放掉压缩包文件的句柄，解码进度留着。
    pub fn release(&self) {
        self.file.close();
    }

    fn work(&self) -> MutexGuard<'_, Option<Cursor>> {
        self.work.lock().unwrap_or_else(|poisoned| {
            // 上一次解码中途 panic：解码器的内部状态不可信了，丢掉重来
            self.work.clear_poison();
            let mut work = poisoned.into_inner();
            *work = None;
            work
        })
    }

    /// 同名条目取最后一个：压缩包被反复追加更新时，后写入的才是新版。
    fn find(&self, name: &str) -> Option<&Item> {
        self.items.iter().rev().find(|item| item.name == name)
    }
}

/// CRC-32，压缩包里最常用的校验和。
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(data);
    crc.sum()
}

/// 读取错误翻成人话。
pub fn explain(e: &io::Error) -> String {
    if e.get_ref().is_some_and(|inner| inner.is::<Changed>()) {
        return Changed.to_string();
    }
    match e.kind() {
        io::ErrorKind::UnexpectedEof => tr("压缩包不完整，可能没有下载完").into(),
        io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => tr("压缩包已损坏").into(),
        io::ErrorKind::OutOfMemory => tr("内存不够，解不开这个压缩包").into(),
        // 解码器自己说明了为什么不支持（话已经是人话）
        io::ErrorKind::Unsupported => e.to_string(),
        _ => tr_fmt!("读取压缩包失败: {e}", e = e),
    }
}

/// 全进程共用的最近一个按顺序解码的压缩包。
static CURRENT: Slot<Opened> = Slot::new();

/// 缓存里已有的这份（路径和指纹都对得上才算）。
pub fn cached(path: &Path, stamp: Option<Stamp>) -> Option<Arc<Opened>> {
    CURRENT.get(path, stamp?)
}

/// 记进缓存（有指纹时）。
pub fn remember(path: &Path, stamp: Option<Stamp>, opened: Opened) -> Arc<Opened> {
    let opened = Arc::new(opened);
    if let Some(stamp) = stamp {
        CURRENT.put(path, stamp, opened.clone());
    }
    opened
}

/// 后台线程闲下来了：放掉文件句柄，免得压缩包一直被占着删不掉、写不了。
pub fn release_idle() {
    if let Some(opened) = CURRENT.current() {
        opened.release();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor as Memory;

    use super::super::testkit::TempFile;
    use super::*;
    use crate::i18n::{with_lang, Lang};

    /// 整个文件就是一条流，不压缩。
    struct Whole;

    impl Streams for Whole {
        fn open(&self, stream: usize, file: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
            assert_eq!(stream, 0);
            Ok(Box::new(Packed::new(file.clone(), 0, u64::MAX)))
        }
    }

    /// 解码得慢的“压缩”流：每次最多吐出几个字节，而且不会跳（跳过只能读着扔掉）。
    struct Trickle(Packed);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(3);
            self.0.read(&mut buf[..n])
        }
    }

    impl Source for Trickle {}

    /// 数着被打开了几次的流。
    struct Slow(Arc<Mutex<usize>>);

    impl Streams for Slow {
        fn open(&self, _: usize, file: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
            *self.0.lock().unwrap() += 1;
            Ok(Box::new(Trickle(Packed::new(file.clone(), 0, u64::MAX))))
        }
    }

    fn item(name: &str, offset: u64, size: u64) -> Item {
        Item {
            name: name.into(),
            stream: 0,
            offset,
            size,
            crc: None,
        }
    }

    /// 内容是 0, 1, 2, … 循环的 `len` 字节。
    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn packed_reads_a_range_of_the_file_and_stops_at_its_end() {
        let bytes = pattern(100_000);
        let file = TempFile::new("packed.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();

        let mut all = Vec::new();
        Packed::new(archive.clone(), 10, 70_010)
            .read_to_end(&mut all)
            .unwrap();
        assert_eq!(all, &bytes[10..70_010]);

        // 终点超出文件就以文件尾为准；起点超出终点读不出东西
        let mut tail = Vec::new();
        Packed::new(archive.clone(), 99_990, u64::MAX)
            .read_to_end(&mut tail)
            .unwrap();
        assert_eq!(tail, &bytes[99_990..]);
        let mut none = Vec::new();
        Packed::new(archive, 500, 100)
            .read_to_end(&mut none)
            .unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn packed_small_and_large_reads_return_the_same_bytes() {
        let bytes = pattern(300_000);
        let file = TempFile::new("packed-reads.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();

        // 一次 7 字节
        let mut packed = Packed::new(archive.clone(), 0, u64::MAX);
        let mut got = Vec::new();
        let mut chunk = [0u8; 7];
        loop {
            let n = packed.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&chunk[..n]);
        }
        assert_eq!(got, bytes);

        // 一次比缓冲区还大：绕过缓冲直接读
        let mut packed = Packed::new(archive, 0, u64::MAX);
        let mut big = vec![0u8; 200_000];
        let n = packed.read(&mut big).unwrap();
        assert_eq!(&big[..n], &bytes[..n]);
        assert_eq!(packed.position(), n as u64);
        let mut rest = Vec::new();
        packed.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, &bytes[n..]);
    }

    #[test]
    fn packed_skip_moves_within_and_beyond_the_buffer() {
        let bytes = pattern(200_000);
        let file = TempFile::new("packed-skip.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let mut packed = Packed::new(archive, 0, u64::MAX);

        let mut two = [0u8; 2];
        packed.read_exact(&mut two).unwrap();
        assert_eq!(two, bytes[..2]);
        // 在已缓冲的范围里跳
        assert_eq!(packed.skip(100).unwrap(), 100);
        packed.read_exact(&mut two).unwrap();
        assert_eq!(two, bytes[102..104]);
        // 跳到缓冲区之外
        assert_eq!(packed.skip(100_000).unwrap(), 100_000);
        packed.read_exact(&mut two).unwrap();
        assert_eq!(two, bytes[100_104..100_106]);
        assert_eq!(packed.position(), 100_106);
        // 跳过文件尾只能跳到尾
        assert_eq!(packed.skip(u64::MAX).unwrap(), 200_000 - 100_106);
        assert_eq!(packed.read(&mut two).unwrap(), 0);
    }

    #[test]
    fn packed_works_as_a_buffered_reader() {
        let bytes = pattern(150_000);
        let file = TempFile::new("packed-bufread.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let mut packed = Packed::new(archive, 5, 140_005);
        let mut got = Vec::new();
        loop {
            let chunk = packed.fill_buf().unwrap();
            if chunk.is_empty() {
                break;
            }
            let take = chunk.len().min(10_000);
            got.extend_from_slice(&chunk[..take]);
            packed.consume(take);
        }
        assert_eq!(got, &bytes[5..140_005]);
        // 多消费也不会越界
        packed.consume(1_000_000);
        assert_eq!(packed.position(), 140_005);
    }

    #[test]
    fn sequential_streams_skip_by_reading_and_report_the_real_distance() {
        let mut stream = Sequential(Memory::new(pattern(1000)));
        assert_eq!(stream.skip(300).unwrap(), 300);
        let mut next = [0u8; 2];
        stream.read_exact(&mut next).unwrap();
        assert_eq!(next, pattern(1000)[300..302]);
        // 越过流尾：实际只跳了剩下的
        assert_eq!(stream.skip(5000).unwrap(), 698);
        assert_eq!(stream.skip(1).unwrap(), 0);
    }

    #[test]
    fn items_are_read_in_any_order_from_one_stream() {
        let bytes = pattern(50_000);
        let file = TempFile::new("seq-order.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let opened = Opened::new(
            archive,
            vec![
                item("a.png", 0, 10),
                item("dir/b.png", 10_000, 20_000),
                item("c.png", 40_000, 5),
            ],
            Box::new(Whole),
        );
        assert_eq!(
            opened.names().collect::<Vec<_>>(),
            ["a.png", "dir/b.png", "c.png"]
        );
        assert_eq!(opened.size_of("dir/b.png"), Some(20_000));
        assert_eq!(opened.size_of("nope.png"), None);
        for name in ["a.png", "c.png", "dir/b.png", "dir/b.png", "a.png", "c.png"] {
            let it = opened.find(name).unwrap();
            let want = &bytes[it.offset as usize..(it.offset + it.size) as usize];
            assert_eq!(opened.read(name).unwrap(), want, "{name}");
        }
        assert!(opened.read("nope.png").unwrap_err().contains("找不到"));
    }

    #[test]
    fn the_cursor_carries_on_when_going_forward_and_restarts_when_going_back() {
        let bytes = pattern(1000);
        let file = TempFile::new("seq-cursor.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let opens = Arc::new(Mutex::new(0));
        let opened = Opened::new(
            archive,
            vec![
                item("a.png", 0, 100),
                item("b.png", 100, 100),
                item("c.png", 400, 100),
            ],
            Box::new(Slow(opens.clone())),
        );
        let opened_times = || *opens.lock().unwrap();

        assert_eq!(opened.read("a.png").unwrap(), &bytes[0..100]);
        assert_eq!(opened.read("b.png").unwrap(), &bytes[100..200]);
        assert_eq!(opened.read("c.png").unwrap(), &bytes[400..500]);
        assert_eq!(opened_times(), 1, "顺着读不该重新开始");
        // 往回读：流只能往前走
        assert_eq!(opened.read("a.png").unwrap(), &bytes[0..100]);
        assert_eq!(opened_times(), 2);
        // 同一个条目连着读两遍：第二遍的起点已经在身后
        assert_eq!(opened.read("a.png").unwrap(), &bytes[0..100]);
        assert_eq!(opened_times(), 3);
        // 读完 a 之后游标正好停在 b 的起点，接着往前读不用重来
        assert_eq!(opened.read("b.png").unwrap(), &bytes[100..200]);
        assert_eq!(opened_times(), 3);
    }

    #[test]
    fn items_in_other_streams_open_that_stream_instead() {
        struct Two;
        impl Streams for Two {
            fn open(&self, stream: usize, file: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
                // 第 0 条流是文件的前半，第 1 条流是后半
                let half = file.size() / 2;
                let (from, to) = if stream == 0 {
                    (0, half)
                } else {
                    (half, u64::MAX)
                };
                Ok(Box::new(Packed::new(file.clone(), from, to)))
            }
        }
        let bytes = pattern(1000);
        let file = TempFile::new("seq-two.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let mut second = item("two.png", 10, 20);
        second.stream = 1;
        let opened = Opened::new(
            archive,
            vec![item("one.png", 10, 20), second],
            Box::new(Two),
        );
        assert_eq!(opened.read("one.png").unwrap(), &bytes[10..30]);
        assert_eq!(opened.read("two.png").unwrap(), &bytes[510..530]);
        assert_eq!(opened.read("one.png").unwrap(), &bytes[10..30]);
    }

    #[test]
    fn a_stored_checksum_is_enforced() {
        let bytes = pattern(500);
        let file = TempFile::new("seq-crc.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let mut good = item("good.png", 100, 100);
        good.crc = Some(crc32(&bytes[100..200]));
        let mut bad = item("bad.png", 100, 100);
        bad.crc = Some(crc32(&bytes[100..200]) ^ 1);
        let opened = Opened::new(archive, vec![good, bad], Box::new(Whole));
        assert_eq!(opened.read("good.png").unwrap(), &bytes[100..200]);
        assert!(opened.read("bad.png").unwrap_err().contains("校验"));
    }

    #[test]
    fn a_stream_that_ends_early_is_reported_and_does_not_poison_later_reads() {
        let bytes = pattern(300);
        let file = TempFile::new("seq-short.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let opened = Opened::new(
            archive,
            vec![
                item("ok.png", 0, 100),
                item("cut.png", 250, 100),
                item("far.png", 5000, 10),
            ],
            Box::new(Whole),
        );
        assert!(opened.read("cut.png").unwrap_err().contains("不完整"));
        assert!(opened.read("far.png").unwrap_err().contains("不完整"));
        assert_eq!(opened.read("ok.png").unwrap(), &bytes[0..100]);
    }

    #[test]
    fn entries_over_the_limit_are_refused_without_decoding() {
        let file = TempFile::new("seq-huge.bin", b"x");
        let archive = Archive::open(file.path()).unwrap();
        let opened = Opened::new(
            archive,
            vec![item("huge.png", 0, MAX_ENTRY + 1)],
            Box::new(Whole),
        );
        assert!(opened.read("huge.png").unwrap_err().contains("太大"));
    }

    #[test]
    fn a_name_that_appears_twice_resolves_to_the_later_entry() {
        let file = TempFile::new("seq-dup.bin", b"oldnew");
        let archive = Archive::open(file.path()).unwrap();
        let opened = Opened::new(
            archive,
            vec![item("a.png", 0, 3), item("a.png", 3, 3)],
            Box::new(Whole),
        );
        assert_eq!(opened.read("a.png").unwrap(), b"new");
        assert_eq!(opened.size_of("a.png"), Some(3));
    }

    #[test]
    fn the_file_is_closed_when_released_and_reopened_by_the_next_read() {
        // 文件要比缓冲区大得多，后面的条目才非得再读文件不可
        let bytes = pattern(300_000);
        let file = TempFile::new("seq-release.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let is_open = |a: &Archive| a.file.lock().unwrap().is_some();
        let opened = Opened::new(
            archive.clone(),
            vec![item("a.png", 0, 10), item("b.png", 200_000, 10)],
            Box::new(Slow(Arc::default())),
        );
        assert!(is_open(&archive), "打开压缩包之后文件是开着的");
        assert_eq!(opened.read("a.png").unwrap(), &bytes[0..10]);
        opened.release();
        assert!(!is_open(&archive), "放掉之后句柄就不在了");
        // 解码进度还在：接着往后读，文件自己重新打开
        assert_eq!(opened.read("b.png").unwrap(), &bytes[200_000..200_010]);
        assert!(is_open(&archive));
        // 没有读过的时候放掉也没问题
        opened.release();
        opened.release();
        assert!(!is_open(&archive));
    }

    #[test]
    fn a_file_replaced_while_closed_is_noticed_not_misread() {
        let bytes = pattern(2000);
        let file = TempFile::new("seq-swapped.bin", &bytes);
        let archive = Archive::open(file.path()).unwrap();
        let opened = Opened::new(
            archive,
            vec![item("a.png", 0, 10), item("b.png", 1000, 10)],
            Box::new(Whole),
        );
        opened.release();
        // 换成长度不同的内容
        file.rewrite(&pattern(2500));
        assert!(opened.read("a.png").unwrap_err().contains("改动"));
    }

    #[test]
    fn a_panic_in_the_decoder_does_not_wedge_the_archive() {
        struct Exploding;
        impl Read for Exploding {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                panic!("decoder bug");
            }
        }
        impl Source for Exploding {}
        struct Bad;
        impl Streams for Bad {
            fn open(&self, _: usize, _: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
                Ok(Box::new(Exploding))
            }
        }
        let file = TempFile::new("seq-panic.bin", b"abcdef");
        let archive = Archive::open(file.path()).unwrap();
        let opened = Arc::new(Opened::new(
            archive,
            vec![item("a.png", 0, 3)],
            Box::new(Bad),
        ));
        let again = opened.clone();
        let result = std::thread::spawn(move || {
            let _ = again.read("a.png");
        })
        .join();
        assert!(result.is_err());
        // 锁被毒化了，但清单还能用，并且会换一个新的解码器（这个照旧会炸，只是不会卡死在毒化的锁上）
        assert_eq!(opened.size_of("a.png"), Some(3));
        let second =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| opened.read("a.png")));
        assert!(second.is_err());
    }

    #[test]
    fn read_errors_read_as_plain_chinese() {
        let kinds = [
            (io::ErrorKind::UnexpectedEof, "不完整"),
            (io::ErrorKind::InvalidData, "已损坏"),
            (io::ErrorKind::InvalidInput, "已损坏"),
            (io::ErrorKind::PermissionDenied, "读取压缩包失败"),
        ];
        for (kind, expect) in kinds {
            let text = explain(&io::Error::from(kind));
            assert!(text.contains(expect), "{kind:?} -> {text}");
        }
        assert!(explain(&io::Error::other(Changed)).contains("改动"));
    }

    #[test]
    fn read_errors_read_as_plain_english_when_asked_to() {
        with_lang(Lang::En, || {
            for (kind, said) in [
                (
                    io::ErrorKind::UnexpectedEof,
                    "The archive is incomplete; it may not have finished downloading",
                ),
                (io::ErrorKind::InvalidData, "The archive is damaged"),
                (io::ErrorKind::InvalidInput, "The archive is damaged"),
                (
                    io::ErrorKind::OutOfMemory,
                    "Not enough memory to extract this archive",
                ),
            ] {
                assert_eq!(explain(&io::Error::from(kind)), said, "{kind:?}");
            }
            let other = explain(&io::Error::new(io::ErrorKind::PermissionDenied, "no way"));
            assert_eq!(other, "Failed to read the archive: no way");
            assert_eq!(
                explain(&io::Error::other(Changed)),
                "The archive was just modified; please reopen it"
            );
        });
    }
}
