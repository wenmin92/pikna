//! 缩略图：后台生成，缓存在内存里；缩略图条与画廊共用。
//!
//! - 生成：缩略图要把整幅图解出来再缩小（和翻到它时是同一种解码，方向、色彩都已校正），
//!   所以放在几条低优先级的后台线程里做，主线程只收结果；只做眼前用得上的——
//!   要看的那几张（见 [`Thumbs::want`]），名单一换，还没开始的就作废；
//! - 缓存：按最近使用淘汰，总内存有上限；做不出来的也记下来，不会一遍遍重试；
//!   条目带文件的修改时间与长度，文件被改过就视为过期（做法同 [`crate::cache`]），
//!   还带着原图的像素尺寸（缩小之后就没处知道了，画廊的底栏要写）；
//! - 缩略图只缩小、不放大：本来就比格子小的图保持原样，由画的人居中；
//! - 落盘：内存缓存之外还有一层盘上的（见 [`disk`] 模块）：worker 线程里先查内存、
//!   miss 了查盘，都没有才真解码；关上程序再开，同一个文件夹不用再解码一遍。
//!   `cache.thumbs_disk` 设成 0 就只剩内存层。

pub mod disk;

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use pikna_raster::{Bitmap, Filter};

use crate::archive;
use crate::cache::{stamp_of, Stamp};
use crate::codec;
use crate::guard;
use crate::i18n::{tr, trn};
use crate::platform;
use crate::source::Source;

/// 缩略图最长边的下限与上限（像素）。
pub const MIN_SIDE: usize = 32;
pub const MAX_SIDE: usize = 1024;

/// 每条缩略图记账时额外算上的开销（字节）：键、哈希表项与失败原因之类。
const OVERHEAD: usize = 128;

/// 缩得比这个倍数还多时用双线性（缩小时是真正的平均，又快又够用），否则用双三次，边缘更清楚。
const BIG_REDUCTION: usize = 4;

/// 把 `bmp` 缩到最长边不超过 `side`（保持宽高比，各边至少 1 像素）；
/// 本来就不比 `side` 大的原样交回，不放大。
pub fn shrink(bmp: Bitmap, side: usize) -> Bitmap {
    let side = side.clamp(MIN_SIDE, MAX_SIDE);
    let long = bmp.w.max(bmp.h);
    if long <= side || bmp.w == 0 || bmp.h == 0 {
        return bmp;
    }
    let scale = side as f64 / long as f64;
    let fit = |len: usize| ((len as f64 * scale).round() as usize).clamp(1, side);
    let filter = if long >= side * BIG_REDUCTION {
        Filter::Bilinear
    } else {
        Filter::Bicubic
    };
    bmp.resized(fit(bmp.w), fit(bmp.h), filter)
}

/// 缩略图，连同原图的像素尺寸（宽，高）与角标：缩小之后就不知道了，只有解码的这一刻看得到。
type Made = (Bitmap, (usize, usize), Option<Badge>);

/// “这不是一张静态图”的标记：动画（格式与帧数），或分页的文档（页数）。
/// 解码的这一刻顺带认出（`frames` 与 `doc` 都在解码结果里，不另读文件），随缩略图记在缓存里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// 动画：帧数（载入的帧数，大过内存预算的动画只是前若干帧，与播放一致）与格式名（专名，不译）。
    Animated { frames: usize, format: &'static str },
    /// 分页的文档：页数（至少 2）。
    Paged { pages: usize },
}

/// 从解码结果里认角标；静态图是 `None`。
/// 逐页渲染的文档（PDF、DCX，以及批量转换里一页页取的 TIFF）页数在 `doc` 里；
/// 缩略图走的全解码路径上，多页 TIFF 把各页当作一串帧载入（`paged` 标记，`doc` 是 `None`）——
/// 两条路都要认。动画的帧数是载入的帧数：大过内存预算的动画只留前若干帧（界面亦如此播报与播放），
/// 角标与之一致。多尺寸的格式（ICNS 只取最大一张、DDS 只取 mipmap 0）只有一帧，不会误报成动画。
fn badge_of(d: &codec::Decoded) -> Option<Badge> {
    if let Some(doc) = &d.doc {
        return Some(Badge::Paged { pages: doc.count });
    }
    if d.frames.len() > 1 {
        return Some(if d.paged {
            Badge::Paged {
                pages: d.frames.len(),
            }
        } else {
            Badge::Animated {
                frames: d.frames.len(),
                format: d.format,
            }
        });
    }
    None
}

impl Badge {
    /// 角标上的字：动画是“格式·帧数”（格式名是专名，不译），文档是页数（随数量分单复数）。
    pub fn text(&self) -> String {
        match self {
            Badge::Animated { frames, format } => format!("{format}·{frames}"),
            Badge::Paged { pages } => trn!(*pages, "{n} 页", n = pages),
        }
    }
}

/// 解出 `src` 的第一帧（动画只取头一幅，多页文档只取第一页），缩成缩略图，
/// 并交回原图有多大、是不是动画或分页的文档。
fn make(src: &Source, side: usize) -> Result<Made, String> {
    let decoded = src.decode()?;
    let badge = badge_of(&decoded);
    let first = codec::first_frame(decoded)?;
    let from = (first.w, first.h);
    Ok((shrink(first, side), from, badge))
}

/// 一张图的缩略图：做好了，或者做不出来（附原因，画占位符时用）。
#[derive(Clone)]
pub enum Slot {
    Ready(Arc<Bitmap>),
    Failed(String),
}

impl Slot {
    fn bytes(&self) -> usize {
        OVERHEAD
            + match self {
                Slot::Ready(bmp) => bmp.px.len() * std::mem::size_of::<u32>(),
                Slot::Failed(why) => why.len(),
            }
    }
}

/// 后台做完的一张。
pub struct Done {
    pub src: Source,
    /// 开始做之前取的文件指纹；做的期间文件被改动也能被缓存识别出来。
    pub stamp: Stamp,
    /// 这一张是按多大的边长做的。
    pub side: usize,
    pub slot: Slot,
    /// 原图的像素尺寸（宽，高）；做不出来的是 `(0, 0)`。
    pub from: (usize, usize),
    /// 动画或分页文档的角标；静态图与做不出来的是 `None`。
    pub badge: Option<Badge>,
}

/// 缩略图顺带记下的原图的情况，画廊的底栏与角标用（见 [`Cache::about`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About {
    /// 原图的像素尺寸（宽，高）。
    pub from: (usize, usize),
    /// 开始做时文件的修改时间与长度；不来自磁盘的图是 `None`。
    /// 压缩包里的条目取到的是压缩包本身的，别当成条目的。
    pub stamp: Stamp,
    /// 动画或分页文档的角标；静态图是 `None`。
    pub badge: Option<Badge>,
}

struct Entry {
    /// 这一张是按多大的边长做的。
    side: usize,
    stamp: Stamp,
    slot: Slot,
    from: (usize, usize),
    badge: Option<Badge>,
    used: u64,
}

/// 做好的缩略图：按最近使用淘汰，总内存有上限。
/// 同一张图可以有几种大小（缩略图条与画廊的格子大小不同）：各存各的，互不顶替，
/// 不再用的大小（改了设置之后的旧大小）自然会被淘汰。
pub struct Cache {
    /// 每个文件名下的各种大小；通常只有一种。
    map: HashMap<Source, Vec<Entry>>,
    /// 单调递增的使用序号，越小越久没用。
    tick: u64,
    budget: usize,
    total: usize,
}

impl Cache {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            map: HashMap::new(),
            tick: 0,
            budget: budget_bytes,
            total: 0,
        }
    }

    /// 缩略图在不在、还有没有效：文件的修改时间与长度对得上才算，过期的（连同它的各种大小）丢掉。
    /// 命中算一次使用。要读文件的元数据，所以只在“决定要做哪几张”的时候用；画的时候用 [`Cache::peek`]。
    pub fn fresh(&mut self, src: &Source, side: usize) -> bool {
        let Some(entries) = self.map.get(src) else {
            return false;
        };
        let Some(known) = entries.iter().find(|e| e.side == side).map(|e| e.stamp) else {
            return false;
        };
        if known != stamp_of(src) {
            self.remove(src);
            return false;
        }
        self.tick += 1;
        let tick = self.tick;
        if let Some(entry) = self
            .map
            .get_mut(src)
            .and_then(|entries| entries.iter_mut().find(|e| e.side == side))
        {
            entry.used = tick;
        }
        true
    }

    /// 取现成的，不核对文件、不算使用：每帧要画很多格，每格都去问文件系统太贵。
    pub fn peek(&self, src: &Source, side: usize) -> Option<&Slot> {
        self.map
            .get(src)?
            .iter()
            .find(|e| e.side == side)
            .map(|e| &e.slot)
    }

    /// 这张图做好了的缩略图顺带记下的情况（不论哪种大小）；还没做好、做失败的是 `None`。
    /// 同样不核对文件、不算使用（见 [`Cache::peek`]）。
    pub fn about(&self, src: &Source) -> Option<About> {
        self.map
            .get(src)?
            .iter()
            .find(|e| matches!(e.slot, Slot::Ready(_)))
            .map(|e| About {
                from: e.from,
                stamp: e.stamp,
                badge: e.badge,
            })
    }

    /// 同一张图别的大小里最接近 `side` 的、做好了的那一张（没有就是 `None`；做失败的不算）：
    /// 要的大小还没做好时拿它先顶着，做好了再换。返回（它是按多大的边长做的，它）；
    /// 同样不核对文件、不算使用（见 [`Cache::peek`]）。
    pub fn nearest(&self, src: &Source, side: usize) -> Option<(usize, &Slot)> {
        self.map
            .get(src)?
            .iter()
            .filter(|e| matches!(e.slot, Slot::Ready(_)))
            .min_by_key(|e| e.side.abs_diff(side))
            .map(|e| (e.side, &e.slot))
    }

    /// 收下一张做好的，随后淘汰最久没用的直到不超预算；`pinned` 是眼前正在画的几张，不会被淘汰。
    /// 同一张图同样大小的旧结果被它顶替；文件已经换了样子（指纹对不上）的别种大小也一并丢掉。
    pub fn put(&mut self, done: Done, pinned: &[&Source]) {
        let others_stale = self
            .map
            .get(&done.src)
            .is_some_and(|entries| entries.iter().any(|e| e.stamp != done.stamp));
        if others_stale {
            self.remove(&done.src);
        }
        self.tick += 1;
        let entry = Entry {
            side: done.side,
            stamp: done.stamp,
            used: self.tick,
            slot: done.slot,
            from: done.from,
            badge: done.badge,
        };
        self.total += entry.slot.bytes();
        let entries = self.map.entry(done.src).or_default();
        if let Some(at) = entries.iter().position(|e| e.side == entry.side) {
            self.total -= entries[at].slot.bytes();
            entries[at] = entry;
        } else {
            entries.push(entry);
        }
        self.evict(pinned);
    }

    /// 改内存上限；已经超出新上限的，淘汰最久没用的（`pinned` 照旧不动）。
    pub fn set_budget(&mut self, budget_bytes: usize, pinned: &[&Source]) {
        self.budget = budget_bytes;
        self.evict(pinned);
    }

    fn evict(&mut self, pinned: &[&Source]) {
        while self.total > self.budget {
            let victim = self
                .map
                .iter()
                .filter(|(src, _)| !pinned.contains(src))
                .flat_map(|(src, entries)| entries.iter().map(move |e| (src, e.side, e.used)))
                .min_by_key(|&(_, _, used)| used)
                .map(|(src, side, _)| (src.clone(), side));
            match victim {
                Some((src, side)) => self.drop_one(&src, side),
                None => break,
            }
        }
    }

    /// 丢掉一种大小的一张；那个文件名下没有别的了就把文件名也去掉。
    fn drop_one(&mut self, src: &Source, side: usize) {
        let Some(entries) = self.map.get_mut(src) else {
            return;
        };
        if let Some(at) = entries.iter().position(|e| e.side == side) {
            self.total -= entries.remove(at).slot.bytes();
        }
        if entries.is_empty() {
            self.map.remove(src);
        }
    }

    /// 丢掉一个文件的全部大小（文件改了、删了、存过了）；本来就没有就什么也不做。
    pub fn remove(&mut self, src: &Source) {
        if let Some(entries) = self.map.remove(src) {
            self.total -= entries.iter().map(|e| e.slot.bytes()).sum::<usize>();
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.values().map(Vec::len).sum()
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.total
    }
}

type Make = fn(&Source, usize) -> Result<Made, String>;
type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Queue {
    /// 还没开始做的，按先后。
    wanted: VecDeque<Source>,
    /// 这份名单要的缩略图边长。
    side: usize,
    /// 正在做的。
    running: Vec<Source>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake_workers: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 后台生成缩略图：几条低优先级的线程照名单做，主线程只收结果。
pub struct Thumbs {
    shared: Arc<Shared>,
    done: Receiver<Done>,
}

/// 干活的线程数：一半的核，至少 2 条、至多 4 条。缩略图是顺带的事，不该把整台机器吃满。
fn workers() -> usize {
    thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 4))
}

impl Thumbs {
    /// `wake` 在每个结果入队后被调用，用来叫醒主线程的事件循环。
    /// `disk` 是落盘缓存（`None` 就只靠内存层）：worker 先查它再解码，做好的顺手写进去。
    pub fn new(wake: impl Fn() + Send + Sync + 'static, disk: Option<disk::Disk>) -> Self {
        Self::with_maker(wake, make, workers(), disk)
    }

    fn with_maker(
        wake: impl Fn() + Send + Sync + 'static,
        make: Make,
        workers: usize,
        disk: Option<disk::Disk>,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake_workers: Condvar::new(),
        });
        let (tx, done) = channel();
        let wake: Wake = Arc::new(wake);
        for n in 0..workers.max(1) {
            let (shared, tx, wake, disk) = (shared.clone(), tx.clone(), wake.clone(), disk.clone());
            thread::Builder::new()
                .name(format!("pikna-thumbs-{n}"))
                .spawn(move || worker(&shared, &tx, &wake, make, disk))
                .expect("无法创建缩略图线程");
        }
        Self { shared, done }
    }

    /// 换一份要做的名单（按先后）：还没开始的旧名单作废，正在做的不重复排。
    /// `side` 是这一批缩略图的最长边（像素）。
    pub fn want(&self, srcs: &[Source], side: usize) {
        let mut q = self.shared.lock();
        let list: VecDeque<Source> = srcs
            .iter()
            .filter(|src| !q.running.contains(src))
            .cloned()
            .collect();
        q.wanted = list;
        q.side = side;
        drop(q);
        self.shared.wake_workers.notify_all();
    }

    /// 取走已做完的。
    pub fn poll(&self) -> Vec<Done> {
        self.done.try_iter().collect()
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake_workers.notify_all();
    }
}

fn worker(
    shared: &Arc<Shared>,
    tx: &Sender<Done>,
    wake: &Wake,
    make: Make,
    disk: Option<disk::Disk>,
) {
    platform::lower_thread_priority();
    loop {
        let (src, side) = {
            let mut q = shared.lock();
            loop {
                if q.closed {
                    return;
                }
                if let Some(src) = q.wanted.pop_front() {
                    q.running.push(src.clone());
                    let side = q.side;
                    break (src, side);
                }
                q = shared
                    .wake_workers
                    .wait(q)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let stamp = stamp_of(&src);
        // 先查盘：指纹拿得到才谈得上核对（粘贴图之类没有稳定键的自然落空）。
        // 盘上取到的照解码成功的形状送回，回填内存缓存，角标与原图尺寸一起复活
        let hit = match (&disk, stamp) {
            (Some(disk), Some(stamp)) => disk.get(&src, side, stamp),
            _ => None,
        };
        let (slot, from, badge) = match hit {
            Some((bmp, from, badge)) => (Slot::Ready(Arc::new(bmp)), from, badge),
            None => {
                // 解码库遇到损坏的文件偶尔会 panic：只算这一张做不出来，线程要接着干活
                match guard::run_fallible(tr("生成缩略图"), || make(&src, side)) {
                    Ok((bmp, from, badge)) => {
                        // 做好的顺手落盘（编码在 worker 线程里，不占主线程）；
                        // 做不出来的不落盘：重试成本与没有缓存一样
                        if let (Some(disk), Some(stamp)) = (&disk, stamp) {
                            disk.put(&src, side, stamp, &bmp, from, badge);
                        }
                        (Slot::Ready(Arc::new(bmp)), from, badge)
                    }
                    Err(why) => (Slot::Failed(why), (0, 0), None),
                }
            }
        };
        let idle = {
            let mut q = shared.lock();
            q.running.retain(|s| s != &src);
            q.running.is_empty() && q.wanted.is_empty()
        };
        if idle {
            // 都做完了：压缩包的解码器与文件映射不必再占着
            archive::release_idle();
        }
        if tx
            .send(Done {
                src,
                stamp,
                side,
                slot,
                from,
                badge,
            })
            .is_err()
        {
            return;
        }
        wake();
    }
}

#[cfg(test)]
mod tests;
