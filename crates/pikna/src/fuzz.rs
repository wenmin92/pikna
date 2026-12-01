//! 模糊测试的公用部分（只在测试时编译）。
//!
//! 把样本截断、改字节、拼接之后交给被测的函数，要求它们遇到坏数据只返回错误：
//! 不 panic、不卡住、不一口气吃掉不成比例的内存。解码器、压缩包读取器、无损 JPEG、
//! 元数据解析器、配置文件与命令行各自准备样本与检查（见各处的 `fuzz_tests.rs`），变异、分线程跑、
//! 去重与报告都在这里。文本格式（配置、XMP）再带一份词典：把引号、括号、转义、多字节字符之类
//! 有分量的片段插进去或盖上去，比纯随机改字节更容易走到解析器的边角（见 [`mutate`]）。
//!
//! 变异是确定的（固定种子）：出了问题，失败信息里写明是哪个样本的哪一种变异，
//! 并把那份数据存进临时目录，可以原样重现。想挖得更深，用环境变量：
//!
//! - `PIKNA_FUZZ_ROUNDS`：跑几轮（默认 1；每一轮换一批新的随机变异）；
//! - `PIKNA_FUZZ_FIRST`：从第几轮起（默认 0），接着上一次没跑过的轮次往下挖；
//! - `PIKNA_FUZZ_THIN`：变异只取 1/N（默认 1，即全量；个别测试的默认值更大，见 [`campaign_thinned`]）；
//! - `PIKNA_FUZZ_CORPUS`：一个放着真实文件的目录，里面的文件也当样本（各处只取自己认得的那几种）；
//! - `PIKNA_FUZZ_PEAK_MIB`：一次检查里内存峰值的上限，单位 MiB（默认见 [`PEAK_MIB`]）；这是分配器的账：
//!   `vec![0; n]` 声称要多大就记多大，哪怕操作系统要到真正写入时才给；
//! - `PIKNA_FUZZ_SLOW_MS`：一次检查超过多少毫秒就算问题（默认见 [`SLOW`]）；调小了能把“虽然没卡死、但特别慢”的数据抓出来存盘；
//! - `PIKNA_FUZZ_RSS`：MiB 数；设了就改成单线程，逐次检查测进程实际多占了多少驻留内存（只有 Linux），
//!   超过算问题——比上面那条更接近“这份坏数据真正让用户的机器付出了什么”；
//! - `PIKNA_FUZZ_REPORT=1`：跑完列出每个样本里内存峰值最大的一次（测试要加 `--nocapture` 才看得到）；
//! - `PIKNA_FUZZ_TRACE=1`：改成单线程，并在每次检查之前把当前数据写到临时目录的
//!   `pikna-fuzz-last.bin`（说明在 `pikna-fuzz-last.txt`），测试进程因 panic 之外的原因
//!   （栈溢出、内存耗尽）消失时，留下的就是元凶；
//! - `PIKNA_FUZZ_RSS_CAP`：整个测试进程的驻留内存上限，单位 MiB（默认见 [`default_ceiling`]），超了看门狗就存下
//!   正在检查的数据、报告、结束进程（只有 Linux 与 macOS 量得到）；
//! - `PIKNA_FUZZ_HEARTBEAT=1`：看门狗每秒报一次各线程在检查什么与进程占了多少内存（直接写标准错误，
//!   不必加 `--nocapture`）。
//!
//! 出了问题之后：各处都有一个 `#[ignore]` 的 `replay` 测试，用 `PIKNA_FUZZ_REPLAY`（存下来的文件）、
//! `PIKNA_FUZZ_AS`（原样本的名字）、`PIKNA_FUZZ_SPOT`（MiB 数，打出每次大块分配的调用栈）重现那一份，
//! 说明在 [`replay`]；修完之后拿它验证。
//!
//! 一次检查超过 [`HANG`] 还没返回就当作死循环：把那份数据存下来、报告，然后直接结束进程。
//!
//! 程序里每个把文件交给解码器的工作线程都有 `guard` 兜底（见 `crate::guard`），第三方库漏网的
//! panic 不会拖垮进程；但这里仍然要求零 panic：被兜住的 panic 也意味着那张图打不开，
//! 往往还意味着一处能修的缺陷。

use std::alloc::{GlobalAlloc, Layout, System};
use std::backtrace::Backtrace;
use std::cell::Cell;
use std::cmp::Reverse;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::guard;
use crate::i18n::{tr, tr_fmt};

/// 一次检查最多允许多久；超过就算“跑上很久”。声称的画布再大，解码也是线性的、几秒之内的事，
/// 这个上限是留给死循环、平方级膨胀这类问题的，所以放得很宽（慢机器、并行跑测试都不该误报）。
pub(crate) const SLOW: Duration = Duration::from_secs(20);
/// 一次检查超过这么久还没返回，就当它死循环了。
const HANG: Duration = Duration::from_secs(120);
/// 整个测试进程的驻留内存超过这么多（字节）就当内存失控：所有测试是同一个进程里的线程，
/// 日常最多也就两三个 GiB（见 `app::tools` 的大图测试），再往上多半是出了毛病。
/// macOS 上的线按机器的内存放宽，见 [`rss_ceiling`]。
const RSS_CAP: usize = 5 << 30;
/// 一次检查里内存峰值的上限（MiB）：一张最大尺寸的位图（见 `codec::MAX_PIXELS`）约 1 GiB，
/// 解码途中再多出一份中间结果也说得过去；比这更多就是该查的。
pub(crate) const PEAK_MIB: usize = 2560;
/// 原样本检查一次超过这么久，就算“重样本”，变异只取 `HEAVY_THIN` 分之一。
const HEAVY: Duration = Duration::from_millis(10);
const HEAVY_THIN: usize = 8;
/// 目录里的样本文件大过这个就不要了。
const MAX_SAMPLE: u64 = 4 << 20;

/// “文件头”的长度：这一段里的每个字节都单独翻位试一遍（宽高、长度、偏移、标志位都在这里）。
const HEADER: usize = 160;
/// 每个样本每一轮的随机变异次数。
const RANDOM_BYTES: usize = 300;
const STOMPS: usize = 300;
const BURSTS: usize = 100;
const FILLS: usize = 100;
const SPLICES: usize = 60;
const APPENDS: usize = 10;
/// 词典变异（见 [`mutate`]）每一轮的次数；每次插一遍、盖一遍，各产生一份数据。
const WORDS: usize = 200;

/// 宽高、长度、偏移这类字段常见的坏值。
const EDGE_VALUES: [u32; 12] = [
    0,
    1,
    2,
    0x7F,
    0x80,
    0xFF,
    0x7FFF,
    0x8000,
    0xFFFF,
    0x7FFF_FFFF,
    0x8000_0000,
    0xFFFF_FFFF,
];

// ───────────────────────────── 内存峰值 ─────────────────────────────

thread_local! {
    /// 这个线程名下现有多少字节（分配减去释放）。别的线程释放的算在释放它的那个线程头上，
    /// 所以是近似值：被测的代码自己开帮手线程分配的那部分会漏记。
    static LIVE: Cell<isize> = const { Cell::new(0) };
    /// [`measure`] 开始之后 `LIVE` 的最高值。
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

fn grow(by: isize) {
    // 线程收尾时线程局部量可能已经没了：那时不记
    let _ = LIVE.try_with(|live| {
        let now = live.get() + by;
        live.set(now);
        let _ = PEAK.try_with(|peak| peak.set(peak.get().max(now)));
    });
}

/// 全部交给系统的分配器，只是顺手记个数。
struct Tracking;

/// 大块分配的哨兵（字节数；`usize::MAX` 就是没设）：见 [`replay`]。
static SPOT: AtomicUsize = AtomicUsize::new(usize::MAX);

/// 一次分配不小于哨兵，就把调用栈打到标准错误上：找“是谁要了那么多内存”。
fn spotted(size: usize) {
    thread_local! {
        /// 打调用栈本身也要分配内存，别绕回来。
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }
    if size < SPOT.load(Ordering::Relaxed)
        || INSIDE.try_with(|inside| inside.replace(true)) != Ok(false)
    {
        return;
    }
    eprintln!(
        "{}",
        tr_fmt!(
            "大块分配 {} MiB：\n{}",
            size >> 20,
            Backtrace::force_capture()
        )
    );
    let _ = INSIDE.try_with(|inside| inside.set(false));
}

// SAFETY: 每个方法都原样转给 `System`，只在旁边更新线程局部的计数。
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        spotted(layout.size());
        // SAFETY: 调用方保证 `layout` 合法，原样转交。
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grow(layout.size() as isize);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        spotted(layout.size());
        // SAFETY: 同 `alloc`。
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grow(layout.size() as isize);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` 与 `layout` 是调用方从同一次分配里拿到的。
        unsafe { System.dealloc(ptr, layout) };
        grow(-(layout.size() as isize));
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        spotted(new_size);
        // SAFETY: 参数的约定与 `System.realloc` 一致，原样转交。
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            grow(new_size as isize - layout.size() as isize);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Tracking = Tracking;

/// 运行 `work`，同时量它在当前线程上内存用量的峰值（比开始时多出多少字节）。
pub(crate) fn measure<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.with(Cell::get);
    PEAK.with(|peak| peak.set(base));
    let value = work();
    let top = PEAK.with(Cell::get);
    (value, usize::try_from(top - base).unwrap_or(0))
}

// ───────────────────────────── 变异 ─────────────────────────────

/// 确定性的伪随机数（xorshift64*）：测试要可重复。
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// `0..n` 里的一个数；`n` 不能是 0。
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// 对样本做了什么（出问题时用 `Debug` 写进报告；字段除此之外没有别的读者）。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Edit {
    /// 没动：原样本。
    Original,
    Cut {
        at: usize,
    },
    Flip {
        at: usize,
        mask: u8,
    },
    Set {
        at: usize,
        value: u8,
    },
    Stomp {
        at: usize,
        width: usize,
        value: u32,
        big_endian: bool,
    },
    Burst {
        at: usize,
        count: usize,
    },
    Fill {
        at: usize,
        count: usize,
        value: u8,
    },
    Insert {
        from: usize,
        count: usize,
        to: usize,
    },
    Remove {
        at: usize,
        count: usize,
    },
    Append {
        count: usize,
    },
    /// 词典里的第 `word` 个片段，插在 `at` 之前（`over` 为假），或盖在 `at` 起的同样长度上。
    Word {
        at: usize,
        word: usize,
        over: bool,
    },
}

/// 一个整数按宽度（2 或 4 字节）与字节序写成字节。
fn int_bytes(value: u32, width: usize, big_endian: bool) -> Vec<u8> {
    let all = if big_endian {
        value.to_be_bytes()
    } else {
        value.to_le_bytes()
    };
    if width == 2 {
        // 取低 16 位：大端在后两个字节，小端在前两个
        if big_endian {
            all[2..].to_vec()
        } else {
            all[..2].to_vec()
        }
    } else {
        all.to_vec()
    }
}

/// 把 `original` 变出一大批坏数据，一份一份交给 `visit`。
///
/// `thin` 是“稀疏程度”：1 为全量；检查一份数据本身就很慢的样本用更大的数，各类变异都只取 1/`thin`。
/// `fixed` 为真时才做那几批每一轮都一模一样的变异（逐个长度截断、文件头逐位翻转），多轮时只在头一轮做。
/// `words` 是词典：文本格式里有分量的片段（引号、括号、转义、多字节字符……）；给了才会多做一批
/// “把词典里的片段插进去或盖上去”的变异——随机改字节很难凑出一个完整的 `"""`，二进制格式不需要它。
pub(crate) fn mutate(
    original: &[u8],
    rng: &mut Rng,
    thin: usize,
    fixed: bool,
    words: &[&[u8]],
    visit: &mut dyn FnMut(Edit, &[u8]),
) {
    let len = original.len();
    if len == 0 {
        return;
    }
    let share = |count: usize| (count / thin).max(1);
    let mut buf = original.to_vec();
    if fixed {
        // 截断：开头的每个长度都试，往后等距取样，再加上“只差最后一个字节”
        let head = len.min(64);
        let stride = (len / 150).max(1) * thin;
        for at in (0..head)
            .step_by(thin)
            .chain((head..len).step_by(stride))
            .chain([len - 1])
        {
            visit(Edit::Cut { at }, &original[..at]);
        }
        // 文件头：每个字节分别翻几种位
        let mut n = 0;
        for at in 0..len.min(HEADER) {
            for mask in [0x01, 0x80, 0xFF] {
                n += 1;
                if (n - 1) % thin != 0 {
                    continue;
                }
                buf[at] ^= mask;
                visit(Edit::Flip { at, mask }, &buf);
                buf[at] ^= mask;
            }
        }
    }
    // 全文件随机改一个字节
    for _ in 0..share(RANDOM_BYTES) {
        let at = rng.below(len);
        let value = rng.next() as u8;
        let old = std::mem::replace(&mut buf[at], value);
        visit(Edit::Set { at, value }, &buf);
        buf[at] = old;
    }
    // 在随机位置盖上边界整数
    for _ in 0..share(STOMPS) {
        let width = if rng.next() & 1 == 0 { 2 } else { 4 };
        if len < width {
            continue;
        }
        let at = rng.below(len - width + 1);
        let value = EDGE_VALUES[rng.below(EDGE_VALUES.len())];
        let big_endian = rng.next() & 1 == 0;
        let saved = buf[at..at + width].to_vec();
        buf[at..at + width].copy_from_slice(&int_bytes(value, width, big_endian));
        let value = if width == 2 { value & 0xFFFF } else { value };
        visit(
            Edit::Stomp {
                at,
                width,
                value,
                big_endian,
            },
            &buf,
        );
        buf[at..at + width].copy_from_slice(&saved);
    }
    // 连着几个字节全换成随机的
    for _ in 0..share(BURSTS) {
        let count = 2 + rng.below(7);
        if len < count {
            continue;
        }
        let at = rng.below(len - count + 1);
        let saved = buf[at..at + count].to_vec();
        for byte in &mut buf[at..at + count] {
            *byte = rng.next() as u8;
        }
        visit(Edit::Burst { at, count }, &buf);
        buf[at..at + count].copy_from_slice(&saved);
    }
    // 一段全 0 或全 0xFF
    for _ in 0..share(FILLS) {
        let count = 1 + rng.below(len.min(16));
        let at = rng.below(len - count + 1);
        let value = if rng.next() & 1 == 0 { 0x00 } else { 0xFF };
        let saved = buf[at..at + count].to_vec();
        buf[at..at + count].fill(value);
        visit(Edit::Fill { at, count, value }, &buf);
        buf[at..at + count].copy_from_slice(&saved);
    }
    // 结构错位：把一段复制到别处，或者整段删掉
    for _ in 0..share(SPLICES) {
        let count = 1 + rng.below(len.min(64));
        let from = rng.below(len - count + 1);
        let to = rng.below(len + 1);
        let mut spliced = original.to_vec();
        spliced.splice(to..to, original[from..from + count].iter().copied());
        visit(Edit::Insert { from, count, to }, &spliced);
        let at = rng.below(len - count + 1);
        let mut removed = original.to_vec();
        removed.drain(at..at + count);
        visit(Edit::Remove { at, count }, &removed);
    }
    // 末尾多出一些垃圾
    for _ in 0..share(APPENDS) {
        let count = 1 + rng.below(64);
        let mut longer = original.to_vec();
        longer.extend((0..count).map(|_| rng.next() as u8));
        visit(Edit::Append { count }, &longer);
    }
    // 词典里的片段：随便找个位置插进去，再换个说法盖上去
    if !words.is_empty() {
        for _ in 0..share(WORDS) {
            let word = rng.below(words.len());
            let at = rng.below(len + 1);
            let mut inserted = original.to_vec();
            inserted.splice(at..at, words[word].iter().copied());
            visit(
                Edit::Word {
                    at,
                    word,
                    over: false,
                },
                &inserted,
            );
            let mut covered = original.to_vec();
            covered.splice(
                at..(at + words[word].len()).min(len),
                words[word].iter().copied(),
            );
            visit(
                Edit::Word {
                    at,
                    word,
                    over: true,
                },
                &covered,
            );
        }
    }
}

// ───────────────────────────── 样本 ─────────────────────────────

#[derive(Clone)]
pub(crate) struct Sample {
    /// 文件名；扩展名也交给被测的函数（TGA 没有文件头，靠它认）。
    pub(crate) name: String,
    pub(crate) data: Vec<u8>,
}

impl Sample {
    pub(crate) fn new(name: &str, data: Vec<u8>) -> Self {
        Self {
            name: name.to_string(),
            data,
        }
    }
}

pub(crate) fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
}

/// 目录里的文件（不含子目录），按名字排好；`keep` 挑出要的名字。读不了的、太大的略过。
pub(crate) fn files_in(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<Sample> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MAX_SAMPLE)
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| keep(name))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|name| {
            let data = fs::read(dir.join(&name)).ok()?;
            Some(Sample { name, data })
        })
        .collect()
}

/// 环境变量 `PIKNA_FUZZ_CORPUS` 指着的目录里的样本（没设就没有）。
pub(crate) fn corpus(keep: impl Fn(&str) -> bool) -> Vec<Sample> {
    std::env::var_os("PIKNA_FUZZ_CORPUS")
        .map(|dir| files_in(Path::new(&dir), keep))
        .unwrap_or_default()
}

// ───────────────────────────── 检查 ─────────────────────────────

/// 一项检查：拿到样本（为了认文件名）与变异之后的数据。坏数据返回错误不算问题；
/// 出了毛病（解出来的东西自相矛盾之类）才返回 `Err`，并写明是什么。panic、过慢、吃内存太多由这里负责发现。
pub(crate) type Check<'a> = &'a (dyn Fn(&Sample, &[u8]) -> Result<(), String> + Sync);

/// 每次跑多少、怎么判。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan {
    /// 从第几轮开始。
    pub(crate) first: u64,
    pub(crate) rounds: u64,
    /// 变异只取 1/`thin`（每次检查都慢的样本再另外稀疏，见 `HEAVY`）。
    pub(crate) thin: usize,
    /// 内存峰值上限（字节）。
    pub(crate) peak: usize,
    pub(crate) slow: Duration,
    /// 实际占用的内存上限（字节）；设了就改成单线程，逐次检查测进程驻留内存的增长（只有 Linux 测得了）。
    pub(crate) rss: Option<usize>,
    /// 词典（见 [`mutate`]）；空就是不做词典变异。
    pub(crate) words: &'static [&'static [u8]],
}

fn env_number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

fn env_flag(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

impl Plan {
    pub(crate) fn from_env() -> Self {
        Self::thinned(1)
    }

    /// 环境变量没指定 `PIKNA_FUZZ_THIN` 时，变异默认只取 1/`thin`。
    pub(crate) fn thinned(thin: usize) -> Self {
        Self {
            first: env_number("PIKNA_FUZZ_FIRST").unwrap_or(0),
            rounds: env_number("PIKNA_FUZZ_ROUNDS").unwrap_or(1),
            thin: env_number("PIKNA_FUZZ_THIN")
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(thin)
                .max(1),
            peak: usize::try_from(env_number("PIKNA_FUZZ_PEAK_MIB").unwrap_or(PEAK_MIB as u64))
                .unwrap_or(PEAK_MIB)
                << 20,
            slow: env_number("PIKNA_FUZZ_SLOW_MS").map_or(SLOW, Duration::from_millis),
            rss: env_number("PIKNA_FUZZ_RSS")
                .and_then(|mib| usize::try_from(mib).ok())
                .map(|mib| mib << 20),
            words: &[],
        }
    }
}

/// 本进程眼下驻留多少内存（字节）、历史峰值是多少。只有 Linux 读得到。
#[cfg(target_os = "linux")]
fn resident() -> Option<(usize, usize)> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let kib = |name: &str| -> Option<usize> {
        let line = status.lines().find(|line| line.starts_with(name))?;
        Some(line.split_whitespace().nth(1)?.parse::<usize>().ok()? << 10)
    };
    Some((kib("VmRSS:")?, kib("VmHWM:")?))
}

#[cfg(not(target_os = "linux"))]
fn resident() -> Option<(usize, usize)> {
    None
}

/// 本进程眼下占着多少内存（字节），看门狗用；读不到（Windows）就是 `None`。
fn footprint() -> Option<usize> {
    #[cfg(target_os = "macos")]
    {
        crate::memory::footprint(std::process::id()).and_then(|bytes| usize::try_from(bytes).ok())
    }
    #[cfg(not(target_os = "macos"))]
    {
        resident().map(|(now, _)| now)
    }
}

/// 把“驻留内存的历史峰值”重新计起（往 /proc/self/clear_refs 写 5）。
fn reset_resident_peak() {
    #[cfg(target_os = "linux")]
    let _ = fs::write("/proc/self/clear_refs", "5");
}

/// 检查一份数据：panic、过慢、吃内存太多都算问题，返回原因与这一次的内存峰值。
///
/// 内存有两种量法：`peak` 是被测代码要过多少内存（分配器记的账，申请了没碰也算——`vec![0; n]`
/// 声称的尺寸再大，操作系统也是用到才给），`plan.rss` 是进程实际多占了多少（更接近真正的代价）。
pub(crate) fn probe(
    sample: &Sample,
    data: &[u8],
    plan: &Plan,
    check: Check<'_>,
) -> (Result<(), String>, usize) {
    let before = plan.rss.and_then(|_| {
        reset_resident_peak();
        resident()
    });
    let started = Instant::now();
    let (outcome, peak) = measure(|| guard::run_fallible(tr("检查"), || check(sample, data)));
    let touched = before.and_then(|(base, _)| Some(resident()?.1.saturating_sub(base)));
    let outcome = outcome.and_then(|()| match started.elapsed() {
        took if took > plan.slow => Err(format!("耗时 {took:.1?}，超过 {:?}", plan.slow)),
        _ if peak > plan.peak => Err(tr_fmt!(
            "内存峰值 {} MiB，超过 {} MiB",
            peak >> 20,
            plan.peak >> 20
        )),
        _ => match (touched, plan.rss) {
            (Some(touched), Some(limit)) if touched > limit => Err(tr_fmt!(
                "实际多占了 {} MiB 内存，超过 {} MiB",
                touched >> 20,
                limit >> 20
            )),
            _ => Ok(()),
        },
    });
    (outcome, peak)
}

/// 同一类问题只报一次：把原因里的数字抹掉再比较（panic 信息里常带着下标、长度）。
fn gist(why: &str) -> String {
    why.chars().filter(|c| !c.is_ascii_digit()).collect()
}

pub(crate) struct Finding {
    sample: String,
    edit: Edit,
    why: String,
    /// 同一类问题出现了多少次。
    times: usize,
    /// 第一份触发它的数据存在哪里。
    dump: PathBuf,
}

fn tracing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_flag("PIKNA_FUZZ_TRACE"))
}

/// 留下“正要检查的那份数据”：进程若因 panic 之外的原因崩了，它就是元凶。
fn trace(sample: &Sample, edit: Edit, data: &[u8]) {
    if tracing() {
        let dir = std::env::temp_dir();
        let _ = fs::write(dir.join("pikna-fuzz-last.bin"), data);
        let _ = fs::write(
            dir.join("pikna-fuzz-last.txt"),
            format!("{}：{edit:?}", sample.name),
        );
    }
}

fn save(sample: &str, tag: &str, data: &[u8]) -> PathBuf {
    // 样本名里的冒号之类在 Windows 上不能当文件名（冒号会被当成数据流的名字）
    let name: String = sample
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = std::env::temp_dir().join(format!("pikna-fuzz-{name}-{tag}.bin"));
    let _ = fs::write(&path, data);
    path
}

/// 同一个样本、同一轮永远得到同一批变异。
fn seed_of(name: &str, round: u64) -> u64 {
    let hash = name.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    hash ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// 检查原样本要多久（取两次里快的那次，免得线程池第一次启动之类的一次性开销算进去）。
fn baseline(sample: &Sample, plan: &Plan, check: Check<'_>) -> Duration {
    (0..2)
        .map(|_| {
            let _turn = Turn::wait();
            let started = Instant::now();
            let _ = probe(sample, &sample.data, plan, check);
            started.elapsed()
        })
        .min()
        .unwrap_or_default()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 同时做检查的线程数上限：核数（最多 8），机器的内存撑不起这么多份时再少一些。
fn cores() -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    *CORES.get_or_init(|| {
        let cpus = thread::available_parallelism().map_or(2, |n| n.get());
        checks_at_once(cpus, crate::memory::total(), per_check_mib())
    })
}

/// 一份检查按多少 MiB 算：Linux 与 Windows 上就是 [`PEAK_MIB`]；macOS 上按两倍（理由见 [`checks_at_once`]）。
fn per_check_mib() -> usize {
    if cfg!(target_os = "macos") {
        PEAK_MIB * 2
    } else {
        PEAK_MIB
    }
}

/// 有 `cpus` 个核、`memory` 字节物理内存的机器，每份检查按 `per_check_mib` MiB 算，同时做几份。
///
/// 一次检查的内存峰值最多 [`PEAK_MIB`]，几份同时跑，加起来别超过机器的内存。Linux 与 Windows 上，
/// 声称要几个 GiB 的检查多半只碰几十 MiB（分配了没写的页不占内存），所以平时用不着管；macOS 不一样：
/// 大块释放回分配器的缓存、再要同样大的一块时，分配器得把整块清零，声称多少就真占多少，
/// 而且释放之后占用也不见得马上掉下来。7 GiB 内存的 CI 虚拟机上，三份检查一起跑时进程的占用到过 5.8 GiB，
/// 降到两份（日志里的心跳）仍有 5.9 GiB，离看门狗的线（见 [`default_ceiling`]）只剩 6%，所以 macOS 上
/// 每份按两倍算：这样的虚拟机一次只做一份。
fn checks_at_once(cpus: usize, memory: Option<u64>, per_check_mib: usize) -> usize {
    let by_memory = memory.map_or(usize::MAX, |bytes| {
        usize::try_from(bytes / ((per_check_mib as u64) << 20)).unwrap_or(usize::MAX)
    });
    cpus.min(8).min(by_memory).max(1)
}

static CHECKING: Mutex<usize> = Mutex::new(0);
static FREE_TURN: Condvar = Condvar::new();

/// 做一次检查的名额，全进程共用，总数不超过 [`cores`]。
///
/// 各个模糊测试都开一组线程，`cargo test` 又把它们并行地跑：十几组线程挤在几个核上，
/// 单次检查被拖慢好几倍，原本两三秒的一份坏数据能拖到二十多秒，白白触发 [`SLOW`] 的误报。
/// 所以每次检查之前先领名额，多出来的在这里排队；排队的时间不算进检查的耗时。
struct Turn;

impl Turn {
    fn wait() -> Turn {
        let mut checking = lock(&CHECKING);
        while *checking >= cores() {
            checking = FREE_TURN
                .wait(checking)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *checking += 1;
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *lock(&CHECKING) -= 1;
        FREE_TURN.notify_one();
    }
}

/// 一个工作线程眼下在检查什么（看门狗用）。
struct Busy<'a> {
    since: Instant,
    sample: &'a str,
    edit: Edit,
    data: Vec<u8>,
}

type Slot<'a> = Mutex<Option<Busy<'a>>>;

/// 直接写到标准错误。测试里的 `eprintln!` 会被 libtest 截走（连派生出来的线程也继承了这个设置），
/// 而看门狗的话是进程马上要结束时留下的遗言，不能被吞掉。
fn shout(message: &str) {
    let _ = std::io::stderr().lock().write_all(message.as_bytes());
}

/// 各个工作线程眼下在检查什么（一行一个），再加上进程的驻留内存。
fn busy_report(slots: &[Slot<'_>], rss: Option<usize>) -> String {
    let mut text = match rss {
        Some(bytes) => tr_fmt!("驻留内存 {} MiB\n", bytes >> 20),
        None => String::new(),
    };
    for slot in slots {
        if let Some(busy) = lock(slot).as_ref() {
            let _ = writeln!(
                text,
                "  {:>6.1?}  {}：{:?}（{} 字节）",
                busy.since.elapsed(),
                busy.sample,
                busy.edit,
                busy.data.len()
            );
        }
    }
    text
}

/// 看门狗认定“内存失控”的线（字节）：`PIKNA_FUZZ_RSS_CAP`（MiB）说了算，没设就是 [`default_ceiling`]。
fn rss_ceiling() -> usize {
    env_number("PIKNA_FUZZ_RSS_CAP")
        .and_then(|mib| usize::try_from(mib).ok())
        .map_or_else(|| default_ceiling(crate::memory::total()), |mib| mib << 20)
}

/// 没人指定时的线：[`RSS_CAP`]；macOS 上取它与机器内存的 7/8 里大的那个。
///
/// macOS 量的是 `phys_footprint`：被压缩、被换出的页也算，大块释放后再申请时被清零的页也算（见
/// [`checks_at_once`]）。7 GiB 内存的虚拟机上，两份各一个多 GiB 的检查再加上同时跑着的别的测试，
/// 正常也能到 5 GiB 开外；真正的失控是占用逼近整台机器的内存，那时系统马上就要动手杀进程了。
fn default_ceiling(memory: Option<u64>) -> usize {
    match memory {
        Some(bytes) if cfg!(target_os = "macos") => {
            RSS_CAP.max(usize::try_from(bytes / 8 * 7).unwrap_or(usize::MAX))
        }
        _ => RSS_CAP,
    }
}

/// 盯着各个工作线程：哪个在同一份数据上耗了超过 [`HANG`]，就存下数据、报告、结束整个进程
/// （死循环没法在进程内兜住，不如留下证据，让人立刻知道是哪份数据）。
///
/// 进程的驻留内存超过 [`RSS_CAP`]（`PIKNA_FUZZ_RSS_CAP` 可改，MiB）也一样处理：内存失控时
/// 系统很快会把整个测试进程杀掉，什么线索都不剩；抢在那之前把正在检查的数据都存下来。
/// `PIKNA_FUZZ_HEARTBEAT=1` 让它每秒报一次现状。
fn watch(slots: &[Slot<'_>], done: &AtomicBool) {
    let tick = Duration::from_millis(50);
    let mut waited = Duration::ZERO;
    let heartbeat = env_flag("PIKNA_FUZZ_HEARTBEAT");
    let ceiling = rss_ceiling();
    while !done.load(Ordering::Relaxed) {
        thread::sleep(tick);
        waited += tick;
        if waited < Duration::from_secs(1) {
            continue;
        }
        waited = Duration::ZERO;
        let rss = footprint();
        if heartbeat {
            shout(&busy_report(slots, rss));
        }
        if rss.is_some_and(|now| now > ceiling) {
            let mut text = tr_fmt!(
                "模糊测试：进程的驻留内存超过了 {} MiB，当作内存失控。\n{}",
                ceiling >> 20,
                busy_report(slots, rss)
            );
            for slot in slots {
                if let Some(busy) = lock(slot).as_ref() {
                    let dump = save(busy.sample, "memory", &busy.data);
                    let _ = writeln!(text, "数据存在 {}", dump.display());
                }
            }
            shout(&text);
            std::process::exit(101);
        }
        for slot in slots {
            let busy = lock(slot);
            let Some(busy) = busy.as_ref().filter(|b| b.since.elapsed() > HANG) else {
                continue;
            };
            let dump = save(busy.sample, "hang", &busy.data);
            shout(&format!(
                "模糊测试：{}：{:?} 检查了超过 {HANG:?} 还没返回，当作死循环。\n数据存在 {}\n",
                busy.sample,
                busy.edit,
                dump.display()
            ));
            std::process::exit(101);
        }
    }
}

/// 一个样本跑下来的统计：内存峰值最大的一次检查，以及总共用了多久、检查了多少份数据。
struct Worst {
    sample: String,
    edit: Edit,
    peak: usize,
    took: Duration,
    checks: usize,
    /// 单次检查最慢的一次，以及是哪一种变异。
    slowest: (Duration, Edit),
}

struct Run<'a> {
    plan: Plan,
    check: Check<'a>,
    findings: Mutex<Vec<Finding>>,
    worst: Mutex<Vec<Worst>>,
}

impl Run<'_> {
    fn sample<'s>(&self, sample: &'s Sample, slot: &Slot<'s>) {
        let plan = &self.plan;
        // 检查一次就要几十毫秒的样本（比如有损的 JPEG XL）拿全量变异去试要跑上几十秒：只取一部分
        let thin = plan.thin
            * if baseline(sample, plan, self.check) > HEAVY {
                HEAVY_THIN
            } else {
                1
            };
        let started = Instant::now();
        let mut found: Vec<Finding> = Vec::new();
        let mut worst = Worst {
            sample: sample.name.clone(),
            edit: Edit::Original,
            peak: 0,
            took: Duration::ZERO,
            checks: 0,
            slowest: (Duration::ZERO, Edit::Original),
        };
        for round in plan.first..plan.first + plan.rounds {
            let mut rng = Rng::new(seed_of(&sample.name, round));
            let fixed = round == 0;
            mutate(
                &sample.data,
                &mut rng,
                thin,
                fixed,
                plan.words,
                &mut |edit, data| {
                    let turn = Turn::wait();
                    trace(sample, edit, data);
                    *lock(slot) = Some(Busy {
                        since: Instant::now(),
                        sample: &sample.name,
                        edit,
                        data: data.to_vec(),
                    });
                    let checking = Instant::now();
                    let (outcome, peak) = probe(sample, data, plan, self.check);
                    *lock(slot) = None;
                    drop(turn);
                    worst.checks += 1;
                    if checking.elapsed() > worst.slowest.0 {
                        worst.slowest = (checking.elapsed(), edit);
                    }
                    if peak > worst.peak {
                        worst.edit = edit;
                        worst.peak = peak;
                    }
                    let Err(why) = outcome else {
                        return;
                    };
                    let key = gist(&why);
                    if let Some(known) = found.iter_mut().find(|f| gist(&f.why) == key) {
                        known.times += 1;
                        return;
                    }
                    found.push(Finding {
                        sample: sample.name.clone(),
                        edit,
                        why,
                        times: 1,
                        dump: save(&sample.name, &found.len().to_string(), data),
                    });
                },
            );
        }
        worst.took = started.elapsed();
        lock(&self.findings).extend(found);
        lock(&self.worst).push(worst);
    }
}

/// 用一组线程把所有样本各跑一遍。
pub(crate) fn fuzz(samples: &[Sample], plan: Plan, check: Check<'_>) -> Vec<Finding> {
    guard::install_hook();
    let run = Run {
        plan,
        check,
        findings: Mutex::new(Vec::new()),
        worst: Mutex::new(Vec::new()),
    };
    let workers = if tracing() || plan.rss.is_some() {
        1
    } else {
        cores()
    };
    let next = AtomicUsize::new(0);
    let done = AtomicBool::new(false);
    let slots: Vec<Slot<'_>> = (0..workers).map(|_| Mutex::new(None)).collect();
    thread::scope(|scope| {
        scope.spawn(|| watch(&slots, &done));
        let handles: Vec<_> = slots
            .iter()
            .map(|slot| {
                scope.spawn(|| {
                    while let Some(sample) = samples.get(next.fetch_add(1, Ordering::Relaxed)) {
                        run.sample(sample, slot);
                    }
                })
            })
            .collect();
        for handle in handles {
            if let Err(panic) = handle.join() {
                done.store(true, Ordering::Relaxed);
                std::panic::resume_unwind(panic);
            }
        }
        done.store(true, Ordering::Relaxed);
    });
    if env_flag("PIKNA_FUZZ_REPORT") {
        report(&mut lock(&run.worst));
    }
    let mut all = run
        .findings
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    all.sort_by(|a, b| a.sample.cmp(&b.sample));
    all
}

/// 把各样本的内存峰值、耗时各自从大到小列出前几名。
fn report(worst: &mut [Worst]) {
    worst.sort_by_key(|w| Reverse(w.peak));
    eprintln!("{}", tr("模糊测试：各样本里内存峰值最大的一次"));
    for w in worst.iter().take(15) {
        eprintln!("  {:>6} MiB  {}：{:?}", w.peak >> 20, w.sample, w.edit);
    }
    worst.sort_by_key(|w| Reverse(w.took));
    eprintln!("{}", tr("模糊测试：耗时最长的样本（各自检查了多少份数据）"));
    for w in worst.iter().take(10) {
        eprintln!(
            "{}",
            tr_fmt!(
                "  {}  {}：{} 份",
                format!("{:>8.1?}", w.took),
                w.sample,
                w.checks
            )
        );
    }
    worst.sort_by_key(|w| Reverse(w.slowest.0));
    eprintln!("{}", tr("模糊测试：单次检查最慢的"));
    for w in worst.iter().take(10) {
        eprintln!("  {:>8.1?}  {}：{:?}", w.slowest.0, w.sample, w.slowest.1);
    }
}

/// 跑完所有样本，有问题就让测试失败。
pub(crate) fn campaign(samples: &[Sample], check: Check<'_>) {
    assert_clean(&fuzz(samples, Plan::from_env(), check));
}

/// 同 [`campaign`]，只是变异默认只取 1/`thin`：每次检查都要碰文件系统的（压缩包）全量跑太慢，
/// 日常抽个样；要挖得深就设 `PIKNA_FUZZ_THIN=1`（环境变量说了算）。
pub(crate) fn campaign_thinned(samples: &[Sample], thin: usize, check: Check<'_>) {
    assert_clean(&fuzz(samples, Plan::thinned(thin), check));
}

/// 同 [`campaign_thinned`]，再带一份词典（见 [`mutate`]）：文本格式的解析器用这个。
pub(crate) fn campaign_with_words(
    samples: &[Sample],
    thin: usize,
    words: &'static [&'static [u8]],
    check: Check<'_>,
) {
    let plan = Plan {
        words,
        ..Plan::thinned(thin)
    };
    assert_clean(&fuzz(samples, plan, check));
}

/// 重现一份存下来的数据（各处 `#[ignore]` 的 `replay` 测试调用它）：只检查这一份、只跑一次，
/// 问题还在就让测试失败，所以修完之后拿它验证。
///
/// - `PIKNA_FUZZ_REPLAY`：存下来的文件（失败信息里的“数据存在”）；
/// - `PIKNA_FUZZ_AS`：原来样本的名字——检查靠它认扩展名与种类，而存盘时冒号之类已换成下划线；
///   不给就取文件名里的那一段；
/// - `PIKNA_FUZZ_SPOT`：MiB 数；每次不小于它的内存分配，都把调用栈打出来（找是谁要的）。
pub(crate) fn replay(check: Check<'_>) {
    let path = std::env::var_os("PIKNA_FUZZ_REPLAY")
        .map(PathBuf::from)
        .expect("要重现哪一份？用环境变量 PIKNA_FUZZ_REPLAY 指向存下来的文件");
    let data = fs::read(&path).unwrap_or_else(|e| panic!("{}：{e}", path.display()));
    let name = std::env::var("PIKNA_FUZZ_AS").unwrap_or_else(|_| {
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let file = file.strip_prefix("pikna-fuzz-").unwrap_or(file);
        file.rsplit_once('-')
            .map_or(file, |(name, _)| name)
            .to_owned()
    });
    if let Some(mib) = env_number("PIKNA_FUZZ_SPOT") {
        SPOT.store(
            usize::try_from(mib).unwrap_or(usize::MAX) << 20,
            Ordering::Relaxed,
        );
    }
    guard::install_hook();
    let (outcome, peak) = probe(
        &Sample::new(&name, data.clone()),
        &data,
        &Plan::from_env(),
        check,
    );
    eprintln!("{name}：内存峰值 {} MiB", peak >> 20);
    if let Err(why) = outcome {
        panic!("{name}：{why}");
    }
}

pub(crate) fn assert_clean(findings: &[Finding]) {
    if findings.is_empty() {
        return;
    }
    let mut report = String::new();
    for f in findings {
        let _ = writeln!(
            report,
            "- {}：{:?}\n  {}（同类共 {} 次）\n  数据存在 {}",
            f.sample,
            f.edit,
            f.why,
            f.times,
            f.dump.display()
        );
    }
    panic!("模糊测试发现 {} 类问题：\n{report}", findings.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只跑一轮、不设限的方案（不受环境变量影响）。
    fn plan() -> Plan {
        Plan {
            first: 0,
            rounds: 1,
            thin: 1,
            peak: PEAK_MIB << 20,
            slow: SLOW,
            rss: None,
            words: &[],
        }
    }

    #[test]
    fn mutations_are_reproducible_and_actually_change_the_data() {
        let original: Vec<u8> = (0..200u8).collect();
        let collect = |seed: u64, thin: usize, fixed: bool| {
            let mut seen: Vec<(String, Vec<u8>)> = Vec::new();
            mutate(
                &original,
                &mut Rng::new(seed),
                thin,
                fixed,
                &[],
                &mut |edit, data| {
                    seen.push((format!("{edit:?}"), data.to_vec()));
                },
            );
            seen
        };
        let (a, b) = (collect(7, 1, true), collect(7, 1, true));
        assert_eq!(a, b, "同一个种子应得到同一批变异");
        assert_ne!(a, collect(8, 1, true), "换种子应得到另一批");
        assert!(a.len() > 1500, "变异太少：{}", a.len());
        // 随机取的新值偶尔恰好等于旧值，所以允许极少数“没改动”的，但不能成批
        let unchanged = a.iter().filter(|(_, data)| *data == original).count();
        assert!(unchanged * 100 < a.len(), "{unchanged} 个变异什么也没改");
        // 稀疏模式：各类变异都还在，只是各取一部分
        let thin = collect(7, HEAVY_THIN, true);
        assert!(
            thin.len() * 4 < a.len() && thin.len() > 100,
            "稀疏后 {} 个，全量 {} 个",
            thin.len(),
            a.len()
        );
        let kinds = |seen: &[(String, Vec<u8>)]| {
            let mut names: Vec<&str> = seen
                .iter()
                .map(|(edit, _)| edit.split(' ').next().unwrap_or_default())
                .collect();
            names.sort_unstable();
            names.dedup();
            names.len()
        };
        assert_eq!(kinds(&thin), kinds(&a), "稀疏后有的变异种类消失了");
        // 不做“固定”的几批时，剩下的是随机的那些（逐个长度截断与文件头翻转没有了）
        let random_only = collect(7, 1, false);
        assert!(random_only.len() < a.len() - 500, "{}", random_only.len());
        assert!(
            random_only
                .iter()
                .all(|(edit, _)| !edit.starts_with("Cut") && !edit.starts_with("Flip")),
            "固定的变异不该出现"
        );
    }

    #[test]
    fn a_dictionary_adds_its_words_without_disturbing_the_other_mutations() {
        let original = b"key = \"value\"\n[table]\n".to_vec();
        let words: [&[u8]; 3] = [b"\"\"\"", "é".as_bytes(), b"[["];
        let collect = |words: &[&[u8]]| {
            let mut seen: Vec<(String, Vec<u8>)> = Vec::new();
            mutate(
                &original,
                &mut Rng::new(3),
                1,
                true,
                words,
                &mut |edit, data| seen.push((format!("{edit:?}"), data.to_vec())),
            );
            seen
        };
        let plain = collect(&[]);
        assert!(plain.iter().all(|(edit, _)| !edit.starts_with("Word")));
        let (from_words, rest): (Vec<_>, Vec<_>) = collect(&words)
            .into_iter()
            .partition(|(edit, _)| edit.starts_with("Word"));
        assert_eq!(rest, plain, "词典不该改动原来的那些变异");
        assert_eq!(from_words.len(), 2 * WORDS);
        for word in words {
            assert!(
                from_words
                    .iter()
                    .any(|(_, data)| data.windows(word.len()).any(|at| at == word)),
                "{word:?} 一次也没出现"
            );
        }
        let (inserted, covered): (Vec<_>, Vec<_>) = from_words
            .iter()
            .partition(|(edit, _)| edit.contains("over: false"));
        assert_eq!((inserted.len(), covered.len()), (WORDS, WORDS));
        assert!(
            inserted.iter().all(|(_, data)| data.len() > original.len()),
            "插进去总是变长"
        );
    }

    #[test]
    fn no_more_checks_run_at_once_than_there_are_cores() {
        // 别的模糊测试也在领名额，这里只能断言“从不超过上限”，不能断言“一定排上队”
        let inside = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..cores() * 4 {
                scope.spawn(|| {
                    let _turn = Turn::wait();
                    let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(5));
                    inside.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert!(most.load(Ordering::SeqCst) <= cores());
    }

    #[test]
    fn a_machine_short_of_memory_gets_fewer_checks_at_once() {
        const GIB: u64 = 1 << 30;
        // 3 个核、7 GiB 的虚拟机：每份检查最多 2.5 GiB，撑得起两份
        assert_eq!(checks_at_once(3, Some(7 * GIB), PEAK_MIB), 2);
        // 内存宽裕就只看核数，核再多也不超过 8
        assert_eq!(checks_at_once(4, Some(16 * GIB), PEAK_MIB), 4);
        assert_eq!(checks_at_once(64, Some(512 * GIB), PEAK_MIB), 8);
        // 量不到内存就当宽裕
        assert_eq!(checks_at_once(6, None, PEAK_MIB), 6);
        // 内存再少，也总得有一份在跑
        assert_eq!(checks_at_once(8, Some(GIB), PEAK_MIB), 1);
        assert_eq!(checks_at_once(8, Some(0), PEAK_MIB), 1);
        assert_eq!(checks_at_once(0, None, PEAK_MIB), 1);
    }

    #[test]
    fn macos_counts_each_check_twice() {
        const GIB: u64 = 1 << 30;
        assert_eq!(
            per_check_mib(),
            if cfg!(target_os = "macos") {
                2 * PEAK_MIB
            } else {
                PEAK_MIB
            }
        );
        // CI 里 7 GiB 的 macOS 虚拟机一次只做一份；16 GiB 的能做三份
        assert_eq!(checks_at_once(3, Some(7 * GIB), 2 * PEAK_MIB), 1);
        assert_eq!(checks_at_once(8, Some(16 * GIB), 2 * PEAK_MIB), 3);
    }

    #[test]
    fn the_watchdog_line_is_only_moved_on_macos() {
        const GIB: u64 = 1 << 30;
        if cfg!(target_os = "macos") {
            // 7 GiB 的机器：线在 7/8 处，比默认的 5 GiB 高；内存更大线跟着抬高
            assert_eq!(default_ceiling(Some(7 * GIB)), (7 * GIB / 8 * 7) as usize);
            assert_eq!(default_ceiling(Some(64 * GIB)), (64 * GIB / 8 * 7) as usize);
            // 内存小的机器也不会把线压到默认值以下；量不到内存就用默认值
            assert_eq!(default_ceiling(Some(4 * GIB)), RSS_CAP);
            assert_eq!(default_ceiling(None), RSS_CAP);
        } else {
            assert_eq!(default_ceiling(Some(7 * GIB)), RSS_CAP);
            assert_eq!(default_ceiling(Some(512 * GIB)), RSS_CAP);
            assert_eq!(default_ceiling(None), RSS_CAP);
        }
    }

    #[test]
    fn a_panic_a_complaint_and_slowness_are_each_reported_once_per_kind() {
        let sample = Sample::new("x.bin", (0..=255u8).collect());
        let check = |_: &Sample, data: &[u8]| match data.len() {
            3 => panic!("下标 {} 越界", data.len()),
            5 => Err("解出来的东西自相矛盾".to_string()),
            _ => Ok(()),
        };
        let found = fuzz(std::slice::from_ref(&sample), plan(), &check);
        assert_eq!(
            found.len(),
            2,
            "{:?}",
            found.iter().map(|f| &f.why).collect::<Vec<_>>()
        );
        assert!(found
            .iter()
            .any(|f| f.why.contains("越界") && f.why.contains("fuzz.rs")));
        assert!(found.iter().any(|f| f.why.contains("自相矛盾")));
        // 同一个长度（截成 3 个字节）只会出现一次，同类问题合并计数
        assert!(found.iter().all(|f| f.times >= 1));
        assert!(found.iter().all(|f| f.dump.exists()));
        // 报告里有样本名、变异、原因与数据的位置
        let report = std::panic::catch_unwind(|| assert_clean(&found)).unwrap_err();
        let text = report.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(
            text.contains("x.bin") && text.contains("发现 2 类问题"),
            "{text}"
        );

        let slow = Plan {
            slow: Duration::from_millis(30),
            ..plan()
        };
        let nap = |_: &Sample, data: &[u8]| {
            if data.len() == 4 {
                thread::sleep(Duration::from_millis(80));
            }
            Ok(())
        };
        let found = fuzz(std::slice::from_ref(&sample), slow, &nap);
        assert_eq!(found.len(), 1);
        assert!(found[0].why.contains("超过"), "{}", found[0].why);
    }

    #[test]
    fn memory_use_is_measured_and_a_big_appetite_is_reported() {
        let (_, small) = measure(|| vec![0u8; 1 << 20].len());
        assert!((1 << 20..4 << 20).contains(&small), "{small}");
        // 峰值不是结束时的用量：用完就还的也算
        let (_, spike) = measure(|| {
            let big = vec![1u8; 8 << 20];
            std::hint::black_box(big.len());
        });
        assert!(spike >= 8 << 20, "{spike}");
        let (_, nothing) = measure(|| 1 + 1);
        assert!(nothing < 4096, "{nothing}");

        let sample = Sample::new("y.bin", vec![0; 64]);
        let greedy = |_: &Sample, data: &[u8]| {
            if data.len() == 7 {
                std::hint::black_box(vec![9u8; 6 << 20]);
            }
            Ok(())
        };
        let strict = Plan {
            peak: 4 << 20,
            ..plan()
        };
        let found = fuzz(std::slice::from_ref(&sample), strict, &greedy);
        assert_eq!(found.len(), 1);
        assert!(found[0].why.contains("内存峰值"), "{}", found[0].why);
        assert!(fuzz(std::slice::from_ref(&sample), plan(), &greedy).is_empty());
    }

    #[test]
    fn files_in_picks_what_is_wanted_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("pikna-fuzz-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("b.jpg"), [1, 2, 3]).unwrap();
        fs::write(dir.join("a.jpg"), [4]).unwrap();
        fs::write(dir.join("c.txt"), [5]).unwrap();
        let got = files_in(&dir, |name| name.ends_with(".jpg"));
        let names: Vec<&str> = got.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["a.jpg", "b.jpg"], "排好序，不含子目录与别的类型");
        assert_eq!(got[1].data, [1, 2, 3]);
        assert!(files_in(&dir.join("nope"), |_| true).is_empty());
        assert_eq!(extension("A.TAR.GZ").as_deref(), Some("gz"));
        assert_eq!(extension("noext"), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
