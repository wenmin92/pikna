//! 缩略图的落盘缓存：关上程序也还在，下次打开同一个文件夹不用再解码一遍。
//!
//! - 内存缓存仍是第一层（见 [`super::Cache`]）：worker 线程里先查内存，miss 了查盘，
//!   都没有才解码；盘上取到的照 [`super::Done`] 的形状送回，回填内存缓存，
//!   角标与原图尺寸一起复活，不用重解码；
//! - 一张图一种边长一条目：文件名是键的 FNV-1a 哈希（十六进制），指纹不进键——
//!   文件改了内容就覆盖同一条目，旧版本的垃圾不累积；碰撞靠文件头里存的两段键
//!   字符串对出来（对不上当没缓存）；
//! - 指纹（mtime+len，与 [`crate::cache::stamp_of`] 同口径）不符、格式版本不符、
//!   文件截断、PNG 解不出，一律当没缓存，顺手删掉重写——自愈，不报错不打扰；
//! - 上限 `cache.thumbs_disk`（MB，0 是不落盘）：第一次用的时候扫一遍目录，
//!   超限按 mtime 从老到新删（读中的条目会抹新 mtime，LRU 的 U 是“用”不是“写”）；
//!   写盘累计超限同样触发。多个实例同时写不讲究：后写覆盖先写，内容一样，无害。

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pikna_raster::Bitmap;

use super::Badge;
use crate::source::Source;

/// 缓存目录按当前环境找（缩略图落在其下的 `thumbs/` 子目录）；找不到合适的位置就是 `None`——
/// 不落盘，不是错误，内存缓存照旧干活。优先级从高到低：
///
/// 1. `PIKNA_CACHE_DIR` 环境变量——显式指定，测试与用户的后门；
/// 2. `PIKNA_CONFIG_DIR` 设了 → `<config目录>/cache`——独立试用环境的本意就是全隔离；
/// 3. 便携模式（exe 旁有 `pikna.toml`）→ `<exe目录>/pikna-cache`——便携的精神是不在系统上留痕；
/// 4. 平台默认：Windows `%LOCALAPPDATA%\pikna\cache`（不漫游）、
///    Linux `$XDG_CACHE_HOME/pikna/cache` 或 `~/.cache/pikna/cache`、
///    macOS `~/Library/Caches/pikna/cache`；环境变量缺失（如无 HOME）→ `None`。
pub fn locate() -> Option<PathBuf> {
    locate_with(
        |name| std::env::var_os(name),
        std::env::current_exe().ok().as_deref(),
    )
}

fn locate_with(env: impl Fn(&str) -> Option<OsString>, exe: Option<&Path>) -> Option<PathBuf> {
    let nonempty = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = nonempty("PIKNA_CACHE_DIR") {
        return Some(dir);
    }
    if let Some(dir) = nonempty("PIKNA_CONFIG_DIR") {
        return Some(dir.join("cache"));
    }
    if let Some(dir) = exe.and_then(Path::parent) {
        if dir.join("pikna.toml").is_file() {
            return Some(dir.join("pikna-cache"));
        }
    }
    let base = if cfg!(windows) {
        nonempty("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        nonempty("HOME").map(|home| home.join("Library").join("Caches"))
    } else {
        nonempty("XDG_CACHE_HOME")
            .filter(|dir| dir.is_absolute())
            .or_else(|| nonempty("HOME").map(|home| home.join(".cache")))
    };
    base.map(|base| base.join("pikna").join("cache"))
}

/// 文件头的 magic：8 个字节，末位是格式版本——以后改版自动作废全部旧缓存。
const MAGIC: &[u8; 8] = b"PKTHUMB1";
/// 条目的扩展名；写一半的临时文件名字里带 `.tmp-`，扫描时清掉。
const EXT: &str = "pkth";

/// 落盘缓存。`Clone` 出来的每一份共享同一个上限与扫描状态（worker 线程一人一份）。
#[derive(Clone)]
pub struct Disk {
    /// 条目所在的目录（`<缓存目录>/thumbs`）；第一次写的时候才建，不开缩略图的用户不多一个目录。
    dir: PathBuf,
    /// 上限（字节），0 是不落盘；设置里改了随时生效。
    cap: Arc<AtomicUsize>,
    state: Arc<Mutex<Scan>>,
}

enum Scan {
    /// 还没扫过：第一次用的时候扫（不开缩略图条/画廊就永远不扫）。
    Fresh,
    /// 扫过了，记下的总字节数（写盘往上加；淘汰后重算）。
    Done { total: u64 },
}

/// 取中的结果：位图、原图的像素尺寸、角标。
pub type Hit = (Bitmap, (usize, usize), Option<Badge>);

impl Disk {
    pub fn new(dir: PathBuf, cap_bytes: usize) -> Self {
        Self {
            dir,
            cap: Arc::new(AtomicUsize::new(cap_bytes)),
            state: Arc::new(Mutex::new(Scan::Fresh)),
        }
    }

    /// 上限的把手：设置里改了 `cache.thumbs_disk` 就写它（字节；0 是关掉落盘）。
    pub fn cap_handle(&self) -> Arc<AtomicUsize> {
        self.cap.clone()
    }

    fn cap(&self) -> usize {
        self.cap.load(Ordering::Relaxed)
    }

    fn lock(&self) -> MutexGuard<'_, Scan> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 取 `src` 按 `side` 做的条目：指纹、版本、键都对得上且 PNG 解得出来才认。
    /// 任何不顺利都返回 `None`（调用方去解码，不是错误）；认出的废条目顺手删掉（自愈）。
    pub fn get(&self, src: &Source, side: usize, stamp: (SystemTime, u64)) -> Option<Hit> {
        if self.cap() == 0 {
            return None;
        }
        let key = key_of(src)?;
        self.ensure_scanned();
        let path = self.dir.join(format!("{:016x}.{EXT}", key.hash(side)));
        let data = fs::read(&path).ok()?;
        let hit = match parse(&data) {
            Some(entry) if entry.matches(side, stamp, &key) => {
                decode_png(entry.payload).map(|bmp| (bmp, entry.from, entry.badge))
            }
            // 指纹不符（文件改过了）、版本不符、键对不上、头部截断：都是废条目
            _ => None,
        };
        match hit {
            Some(hit) => {
                touch(&path);
                Some(hit)
            }
            None => {
                // 文件读到了却用不了，就是废条目：删掉等重写（自愈）。
                // 解码失败的缩略图不落盘，所以废条目只会来自文件变更、版本升级与损坏。
                let _ = fs::remove_file(&path);
                None
            }
        }
    }

    /// 存一张做好的：PNG 编码在 worker 线程里做，不占主线程。
    /// 写临时文件再 rename（Windows 上 std 用 REPLACE_EXISTING，原子）；任何失败都只是这一次没落盘。
    pub fn put(
        &self,
        src: &Source,
        side: usize,
        stamp: (SystemTime, u64),
        bmp: &Bitmap,
        from: (usize, usize),
        badge: Option<Badge>,
    ) {
        if self.cap() == 0 {
            return;
        }
        let Some(key) = key_of(src) else {
            return;
        };
        let Some(payload) = encode_png(bmp) else {
            return;
        };
        self.ensure_scanned();
        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let mut bytes = header(side, from, stamp, badge, &key);
        bytes.extend_from_slice(&payload);
        let name = format!("{:016x}", key.hash(side));
        let tmp = self
            .dir
            .join(format!("{name}.tmp-{}-{}", std::process::id(), seq()));
        if fs::write(&tmp, &bytes).is_err() {
            return;
        }
        let size = bytes.len() as u64;
        let final_path = self.dir.join(format!("{name}.{EXT}"));
        // 覆盖同一条目（文件改过后重做）时旧条目的体积要还掉，否则总量只涨不还，淘汰越来越勤。
        let replaced = fs::metadata(&final_path).map_or(0, |m| m.len());
        if fs::rename(&tmp, &final_path).is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
        let over = {
            let mut scan = self.lock();
            match &mut *scan {
                Scan::Done { total } => {
                    *total = total.saturating_sub(replaced) + size;
                    *total > self.cap() as u64
                }
                Scan::Fresh => false,
            }
        };
        if over {
            self.evict();
        }
    }

    /// 第一次用的时候扫一遍目录：清掉写一半的临时文件，算总字节，超限就淘汰。
    /// 目录还不存在就是空的。扫描在 worker 线程里，不占主线程。
    fn ensure_scanned(&self) {
        {
            let scan = self.lock();
            if matches!(*scan, Scan::Done { .. }) {
                return;
            }
        }
        let entries = list(&self.dir);
        let total = entries.iter().map(|e| e.size).sum();
        {
            *self.lock() = Scan::Done { total };
        }
        if total > self.cap() as u64 {
            self.evict();
        }
    }

    /// 重扫目录，按 mtime 从老到新删到限内（读过的条目 mtime 被抹新，是真正的 LRU）。
    /// 删完把准确的总字节写回扫描状态。
    fn evict(&self) {
        let cap = self.cap() as u64;
        let mut entries = list(&self.dir);
        entries.sort_by_key(|e| e.mtime);
        let mut total: u64 = entries.iter().map(|e| e.size).sum();
        for entry in &entries {
            if total <= cap {
                break;
            }
            if fs::remove_file(&entry.path).is_ok() {
                total -= entry.size;
            }
        }
        *self.lock() = Scan::Done { total };
    }
}

/// 临时文件编号的单调来源：同一进程里不会撞。
fn seq() -> u64 {
    use std::sync::atomic::AtomicU64;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// 目录里条目文件的概况（淘汰排序用）。
struct Item {
    path: PathBuf,
    size: u64,
    /// 修改时间（纪元起的秒；淘汰排序用，读过的条目被抹新过）。
    mtime: u64,
}

/// 扫一遍目录：`.pkth` 条目连大小与 mtime 列出；写一半的 `.tmp-` 顺手删掉。
fn list(dir: &Path) -> Vec<Item> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.contains(".tmp-") {
            let _ = fs::remove_file(e.path());
            continue;
        }
        if !name.ends_with(&format!(".{EXT}")) {
            continue;
        }
        let Ok(meta) = e.metadata() else {
            continue;
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        out.push(Item {
            path: e.path(),
            size: meta.len(),
            mtime,
        });
    }
    out
}

/// 读中的条目把 mtime 抹成现在：淘汰照“最久没用”而不是“最久没写”。
/// `set_times` 要写权限的句柄；抹不上拉倒，只是淘汰顺序不准一点。
fn touch(path: &Path) {
    let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(path) else {
        return;
    };
    let _ = file.set_times(fs::FileTimes::new().set_modified(SystemTime::now()));
}

/// 键的内容：普通文件是路径本身；压缩包条目是压缩包路径加条目名。
/// 两段分开存、分开进哈希（各带长度前缀），拼不出歧义。
struct Key {
    container: String,
    entry: Option<String>,
}

impl Key {
    fn hash(&self, side: usize) -> u64 {
        let mut h = Fnv::new();
        h.bytes(&(self.container.len() as u32).to_le_bytes());
        h.bytes(self.container.as_bytes());
        let entry = self.entry.as_deref().unwrap_or("");
        h.bytes(&(entry.len() as u32).to_le_bytes());
        h.bytes(entry.as_bytes());
        h.bytes(&(side as u32).to_le_bytes());
        h.done()
    }
}

/// `src` 的落盘键：粘贴图没有稳定键；文档的页不单独缓存（缩略图名单里只有整个文件）；
/// 路径不是合法 UTF-8 的（Windows 上稀有的代理对残缺）也不缓存——键与碰撞校验都要它。
fn key_of(src: &Source) -> Option<Key> {
    match src {
        Source::File(path) => path.to_str().map(|s| Key {
            container: s.to_string(),
            entry: None,
        }),
        Source::Entry { archive, name } => archive.to_str().map(|s| Key {
            container: s.to_string(),
            entry: Some(name.clone()),
        }),
        _ => None,
    }
}

/// FNV-1a 64 位：跨版本稳定，零新依赖。
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn done(self) -> u64 {
        self.0
    }
}

/// 条目的头：定长字段，然后角标（变长），然后两段键字符串（各带长度前缀），最后是 PNG payload。
fn header(
    side: usize,
    from: (usize, usize),
    stamp: (SystemTime, u64),
    badge: Option<Badge>,
    key: &Key,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(side as u32).to_le_bytes());
    out.extend_from_slice(&(from.0 as u32).to_le_bytes());
    out.extend_from_slice(&(from.1 as u32).to_le_bytes());
    let (secs, nanos) = split_time(stamp.0);
    out.extend_from_slice(&secs.to_le_bytes());
    out.extend_from_slice(&nanos.to_le_bytes());
    out.extend_from_slice(&stamp.1.to_le_bytes());
    match badge {
        None => out.push(0),
        Some(Badge::Animated { frames, format }) => {
            out.push(1);
            out.extend_from_slice(&(frames as u32).to_le_bytes());
            out.push(format.len() as u8);
            out.extend_from_slice(format.as_bytes());
        }
        Some(Badge::Paged { pages }) => {
            out.push(2);
            out.extend_from_slice(&(pages as u32).to_le_bytes());
        }
    }
    out.extend_from_slice(&(key.container.len() as u32).to_le_bytes());
    out.extend_from_slice(key.container.as_bytes());
    let entry = key.entry.as_deref().unwrap_or("");
    out.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    out.extend_from_slice(entry.as_bytes());
    out
}

/// 文件时间拆成（纪元起的有符号秒数，纳秒）：纪元前的老文件用负数表示，不丢精度。
fn split_time(t: SystemTime) -> (i64, u32) {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            if d.subsec_nanos() == 0 {
                (-(d.as_secs() as i64), 0)
            } else {
                (-(d.as_secs() as i64) - 1, 1_000_000_000 - d.subsec_nanos())
            }
        }
    }
}

/// （秒，纳秒）拼回文件时间：`split_time` 拆出来的是欧几里得分解（纳秒永远非负、不足一秒），
/// 负秒的拼法是“先退整秒、再进纳秒”——直接 `UNIX_EPOCH - Duration::new(|secs|, nanos)` 会多退一段。
fn join_time(secs: i64, nanos: u32) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::new(secs as u64, nanos)
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
            + Duration::from_nanos(u64::from(nanos))
    }
}

struct Parsed<'a> {
    side: usize,
    from: (usize, usize),
    stamp: (SystemTime, u64),
    badge: Option<Badge>,
    container: &'a str,
    entry: Option<&'a str>,
    payload: &'a [u8],
}

impl Parsed<'_> {
    fn matches(&self, side: usize, stamp: (SystemTime, u64), key: &Key) -> bool {
        self.side == side
            && self.stamp == stamp
            && self.container == key.container
            && self.entry == key.entry.as_deref()
    }
}

/// 拆条目的头；版本不对、字段截断、字符串不是 UTF-8 都是 `None`（调用方当废条目处理）。
fn parse(data: &[u8]) -> Option<Parsed<'_>> {
    let mut r = Reader { data, at: 0 };
    if r.bytes(8)? != MAGIC {
        return None;
    }
    let side = r.u32()? as usize;
    let from = (r.u32()? as usize, r.u32()? as usize);
    let secs = r.i64()?;
    let nanos = r.u32()?;
    let len = r.u64()?;
    if nanos >= 1_000_000_000 {
        return None;
    }
    let stamp = (join_time(secs, nanos), len);
    let badge = match r.byte()? {
        0 => None,
        1 => {
            let frames = r.u32()? as usize;
            let flen = r.byte()? as usize;
            let format = std::str::from_utf8(r.bytes(flen)?).ok()?;
            // `Badge::Animated` 的格式名是编译期的 &'static str，盘上读回来的串没有这个寿命，
            // 只认解码器真正会报的几个名字；对不上号的降级成没有角标（图还是好的，
            // 别为一个角标废掉整张缩略图）。将来新的动画格式出现时在这里添。
            known_format(format).map(|format| Badge::Animated { frames, format })
        }
        2 => Some(Badge::Paged {
            pages: r.u32()? as usize,
        }),
        _ => return None,
    };
    let clen = r.u32()? as usize;
    let container = std::str::from_utf8(r.bytes(clen)?).ok()?;
    let elen = r.u32()? as usize;
    let entry = std::str::from_utf8(r.bytes(elen)?).ok()?;
    Some(Parsed {
        side,
        from,
        stamp,
        badge,
        container,
        entry: if entry.is_empty() { None } else { Some(entry) },
        payload: r.rest(),
    })
}

/// 会报动画的格式名（`anim::Sink::finish` 的调用处是编译期定死的全部五个）。
fn known_format(name: &str) -> Option<&'static str> {
    const NAMES: &[&str] = &["GIF", "APNG", "WebP", "ANI", "Aseprite"];
    NAMES.iter().copied().find(|&n| n == name)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.data.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(*self.bytes(1)?.first()?)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }

    fn rest(&self) -> &'a [u8] {
        &self.data[self.at.min(self.data.len())..]
    }
}

/// PNG 编码（Fast 档：缩略图一二十 KB，编码是毫秒级）。写出来的一定是 RGBA8，
/// 读的时候按这个核对，格式之外的变化（未来的滤波器之类）不与解码器纠缠。
/// 透明与不透亮的都按 RGBA 写：缓存条目不分这个，解码时 `from_rgba8` 会把 `opaque` 算回来。
fn encode_png(bmp: &Bitmap) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = ::png::Encoder::new(&mut out, bmp.w as u32, bmp.h as u32);
        enc.set_color(::png::ColorType::Rgba);
        enc.set_depth(::png::BitDepth::Eight);
        enc.set_compression(::png::Compression::Fast);
        let mut writer = enc.write_header().ok()?;
        let mut rgba = Vec::with_capacity(bmp.w * bmp.h * 4);
        for y in 0..bmp.h {
            bmp.push_rgba8_row(y, &mut rgba);
        }
        writer.write_image_data(&rgba).ok()?;
    }
    Some(out)
}

/// PNG 解码回位图：先读头核对格式与尺寸（上限与缩略图同，损坏的文件别想骗一片大内存），
/// 再读像素；任何一步不对都是 `None`（调用方当没缓存）。
fn decode_png(data: &[u8]) -> Option<Bitmap> {
    use std::io::Cursor;
    let decoder = ::png::Decoder::new(Cursor::new(data));
    let mut reader = decoder.read_info().ok()?;
    let (w, h, rgba8) = {
        let info = reader.info();
        (
            info.width as usize,
            info.height as usize,
            info.color_type == ::png::ColorType::Rgba && info.bit_depth == ::png::BitDepth::Eight,
        )
    };
    if !rgba8 || w == 0 || h == 0 || w > super::MAX_SIDE || h > super::MAX_SIDE {
        return None;
    }
    let size = reader.output_buffer_size()?;
    if size != w * h * 4 {
        return None;
    }
    let mut buf = vec![0; w * h * 4];
    reader.next_frame(&mut buf).ok()?;
    Some(Bitmap::from_rgba8(w, h, &buf))
}

#[cfg(test)]
mod tests;
