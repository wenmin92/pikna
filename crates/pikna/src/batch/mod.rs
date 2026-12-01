//! 批量转换：把一批输入按同一套设置转成目标格式，命令行与转换面板共用。
//!
//! 流程：[`plan`] 在动手之前排好每个输入的格式与输出路径（单线程、结果确定；文档可以选页，见 [`Pages`]），
//! [`run`] 再用一组线程各做各的。线程之间只共享“下一个任务的序号”和一份内存预算，
//! 每个任务读自己的输入、写自己的输出，互不相干。
//!
//! 中途出错只算那一个任务失败，其余照做；被取消时已经开始的任务做完（写文件是先写临时文件再改名，
//! 不会留下写了一半的文件），没开始的不做。

mod pages;
mod plan;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

pub use self::pages::Pages;
pub use self::plan::{native_format, plan, Conflict, Target, Task};
use crate::codec::Decoded;
use crate::convert::{self, Done, Request};
use crate::encode::Format;
use crate::guard;
use crate::i18n::{tr, tr_fmt};
use crate::platform;
use crate::source::Source;

/// 同时在内存里的图像大致不超过这么多字节（见 [`Budget`]）。
const MEMORY_BUDGET: usize = 1 << 30;
/// 解码之前只知道文件大小：压缩过的图解出来约是它的这么多倍（JPEG 十几倍，PNG 几倍）。
const EXPANSION: u64 = 24;
const MIN_COST: usize = 16 << 20;
/// 连大小都不知道的输入先按这么多算。
const UNKNOWN_COST: usize = 64 << 20;

/// 线程怎么安排。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    pub workers: usize,
    /// 调低工作线程的优先级，让窗口保持流畅（在窗口里转换时用；命令行里没有必要）。
    pub gentle: bool,
}

impl Pool {
    /// 按处理器核数开线程。
    pub fn automatic(gentle: bool) -> Self {
        Self {
            workers: default_workers(),
            gentle,
        }
    }
}

/// 一整批转换要做的事。
pub struct Job {
    pub sources: Vec<Source>,
    /// 文档（PDF、AI、多页 TIFF）转哪几页；别的输入算 1 页：转第一页（或 `all`）照常，点名别的页就是那一页没有。
    pub pages: Pages,
    pub target: Target,
    /// 输出格式；`None` 表示各自沿用输入的格式（写不出的改成 PNG）。
    pub format: Option<Format>,
    pub conflict: Conflict,
    pub request: Request,
    pub pool: Pool,
}

/// 一个任务转成功了。
#[derive(Debug, PartialEq, Eq)]
pub struct Converted {
    pub output: PathBuf,
    pub done: Done,
    /// 输入占的字节数（文件大小或条目解压后的大小；不知道是 0）。
    pub input_bytes: u64,
}

/// 一个任务做完了（成功或失败）。
#[derive(Debug)]
pub struct Item {
    /// 在计划里的序号，从 0 起。
    pub index: usize,
    pub source: Source,
    /// 转的是文档的哪一页（从 0 数起）；`None` 是整个文件当一张图转。
    pub page: Option<usize>,
    pub result: Result<Converted, String>,
}

impl Item {
    /// 给人看的名字：文件名；转的是文档的某一页时带上页码。
    pub fn label(&self) -> String {
        match self.page {
            Some(page) => tr_fmt!("{} 第 {} 页", self.source.label(), page + 1),
            None => self.source.label(),
        }
    }
}

/// 一批做完的总账。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub ok: usize,
    pub failed: usize,
    /// 因为输出已存在而跳过的输入个数。
    pub skipped: usize,
    /// 中途被取消，有任务没做。
    pub cancelled: bool,
    pub input_bytes: u64,
    pub output_bytes: u64,
    /// 设了 JPEG 大小上限、压到最低质量仍超出的个数（它们照样写出了）。
    pub over_limit: usize,
}

impl Summary {
    fn add(&mut self, item: &Item) {
        match &item.result {
            Ok(done) => {
                self.ok += 1;
                self.input_bytes += done.input_bytes;
                self.output_bytes += done.done.bytes;
                self.over_limit += usize::from(done.done.over_limit);
            }
            Err(_) => self.failed += 1,
        }
    }
}

/// [`execute`] 对外报告的进展。
#[derive(Debug)]
pub enum Event {
    /// 排好了：要做 `total` 个（跳过的不算，数目在最后的 [`Summary`] 里）。
    Planned { total: usize },
    /// 一个任务做完了；多个线程同时做，到达的先后不一定是序号的顺序。
    Item(Item),
    /// 全部结束；排计划时就出错（比如指定的输出文件已存在）则是 `Err`，此时一个任务也没做。
    Done(Result<Summary, String>),
}

/// 默认开几个线程。
pub fn default_workers() -> usize {
    thread::available_parallelism()
        .map_or(2, |n| n.get())
        .min(8)
}

/// 排计划并执行，进展经 `emit` 报告（可能在多个线程里同时调用）。
/// `cancel` 变为真之后不再开始新的任务。
pub fn execute(job: &Job, cancel: &AtomicBool, emit: &(dyn Fn(Event) + Sync)) {
    // 只转某一页用不着页数；要转好几页，得先知道每个文档有几页
    let counts = if job.pages.single().is_some() {
        Vec::new()
    } else {
        pages::count_all(&job.sources, job.pool.workers, cancel)
    };
    let planned = match plan(
        &job.sources,
        &job.pages,
        &counts,
        &job.target,
        job.format,
        job.conflict,
    ) {
        Ok(planned) => planned,
        Err(why) => {
            emit(Event::Done(Err(why)));
            return;
        }
    };
    emit(Event::Planned {
        total: planned.tasks.len(),
    });
    let mut summary = run(&planned.tasks, &job.request, job.pool, cancel, &|item| {
        emit(Event::Item(item));
    });
    summary.skipped = planned.skipped;
    emit(Event::Done(Ok(summary)));
}

/// 按 `pool` 的安排做完 `tasks`；每个任务一做完就交给 `on_item`。
pub fn run(
    tasks: &[Task],
    req: &Request,
    pool: Pool,
    cancel: &AtomicBool,
    on_item: &(dyn Fn(Item) + Sync),
) -> Summary {
    let next = AtomicUsize::new(0);
    let budget = Budget::new(MEMORY_BUDGET);
    let totals = Mutex::new(Summary::default());
    let worker = || {
        if pool.gentle {
            platform::lower_thread_priority();
        }
        work_through(tasks, req, &next, &budget, cancel, &|item| {
            lock(&totals).add(&item);
            on_item(item);
        });
    };
    let count = pool.workers.clamp(1, tasks.len().max(1));
    thread::scope(|scope| {
        let mut started = 0;
        for n in 0..count {
            let spawned = thread::Builder::new()
                .name(format!("pikna-convert-{n}"))
                .spawn_scoped(scope, worker);
            if spawned.is_ok() {
                started += 1;
            }
        }
        // 一个线程都开不出来（资源耗尽）：就在当前线程里做
        if started == 0 {
            worker();
        }
    });
    let mut summary = totals.into_inner().unwrap_or_else(PoisonError::into_inner);
    summary.cancelled = cancel.load(Ordering::Relaxed) && summary.ok + summary.failed < tasks.len();
    summary
}

/// 一个线程的活：不断领下一个任务，做完交给 `done`，直到没有了或被取消。
fn work_through(
    tasks: &[Task],
    req: &Request,
    next: &AtomicUsize,
    budget: &Budget,
    cancel: &AtomicBool,
    done: &dyn Fn(Item),
) {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some(task) = tasks.get(index) else {
            return;
        };
        done(work(index, task, req, budget));
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 做一个任务：向预算要内存 → 解码 → 处理、编码、写盘。
fn work(index: usize, task: &Task, req: &Request, budget: &Budget) -> Item {
    let size = task.source.byte_len().unwrap_or(0);
    let mut hold = budget.acquire(estimate(size));
    // 解码库遇到损坏的文件偶尔会 panic：只算这一个任务失败，同一批里其余的照做
    let result = guard::run_fallible(tr("转换"), || {
        task.decode().and_then(|decoded| {
            // 解出来了：按真正的像素数重新记账
            hold.set(cost_of(&decoded));
            convert::convert_decoded(decoded, &task.output, task.format, req)
        })
    })
    .map(|done| Converted {
        output: task.output.clone(),
        done,
        // 同一个文档转出好几页，它的大小只记一次
        input_bytes: if task.counts_input { size } else { 0 },
    });
    drop(hold);
    Item {
        index,
        source: task.source.clone(),
        page: task.page,
        result,
    }
}

/// 解码之前按文件大小估一估要多少内存。
fn estimate(input_bytes: u64) -> usize {
    if input_bytes == 0 {
        return UNKNOWN_COST;
    }
    usize::try_from(input_bytes.saturating_mul(EXPANSION))
        .unwrap_or(usize::MAX)
        .clamp(MIN_COST, MEMORY_BUDGET / 2)
}

/// 解出来的图占的内存：全部像素，再加一份处理时的副本。
fn cost_of(decoded: &Decoded) -> usize {
    let pixels: usize = decoded.frames.iter().map(|f| f.bmp.px.len()).sum();
    pixels.saturating_mul(4 * 2)
}

/// 内存预算：线程开工前先按估计的用量“占座”，座位不够就等别人做完。
///
/// 没有它，几十张几千万像素的照片同时解码会各占几百 MB，把机器拖进交换甚至耗尽内存。
/// 总有一个任务能进：没人占着座时，再大的任务也放行（否则一张超大的图永远做不了）。
struct Budget {
    limit: usize,
    used: Mutex<usize>,
    freed: Condvar,
}

/// 占着的座位；丢掉就还回去。
struct Hold<'a> {
    budget: &'a Budget,
    held: usize,
}

impl Budget {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            used: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// 占 `want` 字节（超过上限的按上限算）；预算不够就等到够，或者没有别人占着为止。
    fn acquire(&self, want: usize) -> Hold<'_> {
        let want = want.min(self.limit);
        let mut used = lock(&self.used);
        while *used > 0 && *used + want > self.limit {
            used = self
                .freed
                .wait(used)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *used += want;
        Hold {
            budget: self,
            held: want,
        }
    }
}

impl Hold<'_> {
    /// 改成实际占用的数量。图已经解出来了，涨了也不拦；少了就让别人进。
    fn set(&mut self, actual: usize) {
        let mut used = lock(&self.budget.used);
        *used = *used - self.held + actual;
        let freed = actual < self.held;
        self.held = actual;
        drop(used);
        if freed {
            self.budget.freed.notify_all();
        }
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        let mut used = lock(&self.budget.used);
        *used -= self.held;
        drop(used);
        self.budget.freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    use pikna_raster::{Bitmap, Filter};

    use super::*;
    use crate::convert::Step;
    use crate::edit::EditOp;
    use crate::encode::{self, Options};
    use crate::i18n::{with_lang, Lang};

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikna-batch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 写一张 `w`×`h` 的渐变 PNG；`seed` 让每张略有不同。
    fn write_png(path: &Path, w: usize, h: usize, seed: u32) {
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as u32, (i / w) as u32);
                0xFF00_0000 | ((x * 7 + seed * 31) & 0xFF) << 16 | ((y * 5 + seed) & 0xFF) << 8
            })
            .collect();
        let bmp = Bitmap::from_argb(w, h, px, true);
        let frame = encode::Frame {
            bmp: &bmp,
            delay: Duration::ZERO,
        };
        fs::write(
            path,
            encode::encode(&[frame], Format::Png, &Options::default()).unwrap(),
        )
        .unwrap();
    }

    /// `n` 张输入，加上写到 `out` 文件夹里的计划。
    fn folder_job(dir: &Path, n: usize, steps: Vec<Step>) -> Job {
        let sources = (0..n)
            .map(|i| {
                let p = dir.join(format!("img{i:02}.png"));
                write_png(&p, 24 + i, 16, i as u32);
                Source::file(p)
            })
            .collect();
        Job {
            sources,
            pages: Pages::default(),
            target: Target::Dir(dir.join("out")),
            format: Some(Format::Jpeg),
            conflict: Conflict::Rename,
            request: Request {
                steps,
                options: Options::default(),
                keep_meta: false,
                recycle_old: false,
            },
            pool: Pool {
                workers: 2,
                gentle: false,
            },
        }
    }

    fn collect(job: &Job) -> (Vec<Event>, usize) {
        let events = Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        execute(job, &cancel, &|e| events.lock().unwrap().push(e));
        let events = events.into_inner().unwrap();
        let items = events
            .iter()
            .filter(|e| matches!(e, Event::Item(_)))
            .count();
        (events, items)
    }

    fn summary_of(events: &[Event]) -> Summary {
        match events.last() {
            Some(Event::Done(Ok(s))) => s.clone(),
            other => panic!("最后应当是完成的总账：{other:?}"),
        }
    }

    fn output_files(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    fs::read(e.path()).unwrap(),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn every_task_is_done_exactly_once_and_reported_between_plan_and_summary() {
        let dir = temp("all");
        let mut job = folder_job(&dir, 9, vec![]);
        job.pool.workers = 4;
        let (events, items) = collect(&job);
        assert_eq!(items, 9);
        assert!(matches!(events.first(), Some(Event::Planned { total: 9 })));
        let seen: BTreeSet<usize> = events
            .iter()
            .filter_map(|e| match e {
                Event::Item(i) => Some(i.index),
                _ => None,
            })
            .collect();
        assert_eq!(seen, (0..9).collect());
        let s = summary_of(&events);
        assert_eq!((s.ok, s.failed, s.skipped, s.cancelled), (9, 0, 0, false));
        assert!(s.output_bytes > 0 && s.input_bytes > 0);
        let written = output_files(&dir.join("out"));
        assert_eq!(written.len(), 9);
        assert!(
            written.iter().all(|(n, _)| n.ends_with(".jpg")),
            "{written:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_result_does_not_depend_on_how_many_threads_do_the_work() {
        let dir = temp("same");
        let steps = vec![
            Step::Fit {
                max: 20,
                filter: Filter::Bilinear,
            },
            Step::Edit(EditOp::RotateRight),
        ];
        let mut job = folder_job(&dir, 8, steps);
        job.pool.workers = 1;
        collect(&job);
        let single = output_files(&dir.join("out"));
        fs::remove_dir_all(dir.join("out")).unwrap();
        job.pool.workers = 6;
        collect(&job);
        let many = output_files(&dir.join("out"));
        assert_eq!(single.len(), 8);
        assert_eq!(single, many, "单线程与多线程做出来的文件应当逐字节相同");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_that_stay_over_the_jpeg_limit_are_counted_but_still_written() {
        let dir = temp("limit");
        let mut job = folder_job(&dir, 4, vec![]);
        // 1 字节的上限谁也做不到：照最低质量写出，总账里记上
        job.request.options.jpeg_max_bytes = Some(1);
        let (events, _) = collect(&job);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.over_limit), (4, 4));
        assert_eq!(output_files(&dir.join("out")).len(), 4);
        // 宽松的上限：一个也不超
        fs::remove_dir_all(dir.join("out")).unwrap();
        job.request.options.jpeg_max_bytes = Some(10_000_000);
        let s = summary_of(&collect(&job).0);
        assert_eq!((s.ok, s.over_limit), (4, 0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gentle_workers_get_the_same_work_done() {
        let dir = temp("gentle");
        let mut job = folder_job(&dir, 5, vec![]);
        job.pool = Pool::automatic(true);
        let (events, items) = collect(&job);
        assert_eq!(items, 5);
        assert_eq!(summary_of(&events).ok, 5);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_bad_input_fails_alone() {
        let dir = temp("bad");
        let mut job = folder_job(&dir, 5, vec![]);
        let bad = dir.join("broken.png");
        fs::write(&bad, b"not an image at all").unwrap();
        job.sources.insert(2, Source::file(&bad));
        job.sources.push(Source::file(dir.join("missing.png")));
        job.pool.workers = 3;
        let (events, _) = collect(&job);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.failed), (5, 2));
        let failed: BTreeSet<usize> = events
            .iter()
            .filter_map(|e| match e {
                Event::Item(i) if i.result.is_err() => Some(i.index),
                _ => None,
            })
            .collect();
        assert_eq!(failed, BTreeSet::from([2, 6]));
        assert_eq!(output_files(&dir.join("out")).len(), 5, "失败的不留文件");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelling_stops_new_tasks_but_finishes_the_ones_started() {
        let dir = temp("cancel");
        let mut job = folder_job(&dir, 10, vec![]);
        job.pool.workers = 1;
        let cancel = AtomicBool::new(false);
        let events = Mutex::new(Vec::new());
        execute(&job, &cancel, &|e| {
            // 第一个任务做完就取消
            if matches!(e, Event::Item(_)) {
                cancel.store(true, Ordering::SeqCst);
            }
            events.lock().unwrap().push(e);
        });
        let events = events.into_inner().unwrap();
        let s = summary_of(&events);
        assert_eq!(s.ok, 1);
        assert!(s.cancelled);
        assert_eq!(output_files(&dir.join("out")).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plan_error_is_reported_before_anything_is_done() {
        let dir = temp("planerr");
        let mut job = folder_job(&dir, 3, vec![]);
        job.target = Target::File(dir.join("one.jpg"));
        let (events, items) = collect(&job);
        assert_eq!(items, 0);
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], Event::Done(Err(e)) if e.contains("3 个输入")));
        assert!(!dir.join("one.jpg").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skipped_outputs_are_counted_in_the_summary() {
        let dir = temp("skipped");
        let mut job = folder_job(&dir, 4, vec![]);
        job.conflict = Conflict::Skip;
        collect(&job);
        // 第二次：全都已经存在
        let (events, items) = collect(&job);
        assert_eq!(items, 0);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.skipped), (0, 4));
        assert!(matches!(events.first(), Some(Event::Planned { total: 0 })));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_to_do_is_fine() {
        let job = Job {
            sources: vec![],
            pages: Pages::default(),
            target: Target::Beside,
            format: None,
            conflict: Conflict::Rename,
            request: Request {
                steps: vec![],
                options: Options::default(),
                keep_meta: false,
                recycle_old: false,
            },
            pool: Pool::automatic(true),
        };
        let (events, items) = collect(&job);
        assert_eq!(items, 0);
        assert_eq!(summary_of(&events), Summary::default());
    }

    #[test]
    fn a_task_bigger_than_the_whole_budget_still_runs_alone() {
        let budget = Budget::new(1000);
        let big = budget.acquire(5000);
        assert_eq!(big.held, 1000, "超出上限的按上限算");
        drop(big);
        // 释放之后别人照常进来
        let small = budget.acquire(10);
        assert_eq!(small.held, 10);
    }

    #[test]
    fn the_budget_holds_back_tasks_that_would_not_fit_together() {
        let budget = Budget::new(1000);
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    let _hold = budget.acquire(600);
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(15));
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(peak.load(Ordering::SeqCst), 1, "两个 600 放不进 1000");
        // 小的可以并排
        let both = (budget.acquire(400), budget.acquire(400));
        assert_eq!(*lock(&budget.used), 800);
        drop(both);
        assert_eq!(*lock(&budget.used), 0);
    }

    #[test]
    fn resetting_a_hold_adjusts_the_account_without_blocking() {
        let budget = Budget::new(1000);
        let mut hold = budget.acquire(100);
        // 解出来比估计的大得多：照实记账，不拦自己
        hold.set(900);
        assert_eq!(*lock(&budget.used), 900);
        hold.set(50);
        assert_eq!(*lock(&budget.used), 50);
        drop(hold);
        assert_eq!(*lock(&budget.used), 0);
    }

    #[test]
    fn estimates_scale_with_file_size_within_sane_bounds() {
        assert_eq!(estimate(0), UNKNOWN_COST);
        assert_eq!(estimate(1), MIN_COST);
        assert_eq!(estimate(10 << 20), (10 << 20) * EXPANSION as usize);
        assert_eq!(estimate(u64::MAX), MEMORY_BUDGET / 2);
        assert!(default_workers() >= 1 && default_workers() <= 8);
    }

    // ---------- 文档选页 ----------

    const PAGES3_PDF: &[u8] = include_bytes!("../../tests/fixtures/pages3.pdf");
    const PAGES3_TIF: &[u8] = include_bytes!("../../tests/fixtures/pages3.tif");
    const MIXED_TIF: &[u8] = include_bytes!("../../tests/fixtures/pages-mixed.tif");
    const LOCKED_PDF: &[u8] = include_bytes!("../../tests/fixtures/locked.pdf");

    const RED: u32 = 0xFFFF_0000;
    const GREEN: u32 = 0xFF00_FF00;
    const BLUE: u32 = 0xFF00_00FF;

    /// 把样本文档写进 `dir`。
    fn put(dir: &Path, name: &str, bytes: &[u8]) -> Source {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        Source::file(path)
    }

    /// 文档转 PNG，写进 `dir/out`；转哪几页由 `pages` 说。
    fn document_job(dir: &Path, sources: Vec<Source>, pages: &str) -> Job {
        Job {
            sources,
            pages: Pages::parse(pages).unwrap(),
            target: Target::Dir(dir.join("out")),
            format: Some(Format::Png),
            conflict: Conflict::Rename,
            request: Request {
                steps: vec![],
                options: Options::default(),
                keep_meta: false,
                recycle_old: false,
            },
            pool: Pool {
                workers: 2,
                gentle: false,
            },
        }
    }

    /// 写出来的 PNG 的尺寸与正中央那个像素。
    fn look_at(path: &Path) -> ((usize, usize), u32) {
        let decoded = crate::codec::load(path).unwrap();
        let bmp = &decoded.frames[0].bmp;
        ((bmp.w, bmp.h), bmp.px[bmp.h / 2 * bmp.w + bmp.w / 2])
    }

    fn names(dir: &Path) -> Vec<String> {
        output_files(dir)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    fn failures(events: &[Event]) -> Vec<&Item> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Item(item) if item.result.is_err() => Some(item),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_default_is_the_first_page_alone_under_the_plain_name() {
        let dir = temp("page-default");
        let doc = put(&dir, "pages3.tif", PAGES3_TIF);
        let (events, items) = collect(&document_job(&dir, vec![doc], "1"));
        assert_eq!(items, 1);
        assert_eq!(summary_of(&events).ok, 1);
        let out = dir.join("out");
        assert_eq!(names(&out), ["pages3.png"]);
        assert_eq!(look_at(&out.join("pages3.png")), ((16, 8), RED));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_page_of_a_tiff_is_its_own_size_not_the_biggest_pages() {
        // 各页大小不一的 TIFF，看图时画布统一成最大的那页；转第一页得到的是这一页自己
        let dir = temp("page-first-own-size");
        let doc = put(&dir, "mixed.tif", MIXED_TIF);
        let (events, _) = collect(&document_job(&dir, vec![doc], "1"));
        assert_eq!(summary_of(&events).ok, 1);
        let out = dir.join("out");
        assert_eq!(names(&out), ["mixed.png"]);
        assert_eq!(look_at(&out.join("mixed.png")), ((16, 8), RED));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_the_page_route_cannot_open_is_still_converted_the_ordinary_way() {
        // 按页取走不通（内置解码器不认、只有系统解码器能解之类）时，退回整个文件的解法；
        // 这里用一个叫 TIFF 的 PNG 代表“按页走不通”
        let dir = temp("page-first-fallback");
        write_png(&dir.join("disguised.tif"), 12, 6, 3);
        let doc = Source::file(dir.join("disguised.tif"));
        let (events, _) = collect(&document_job(&dir, vec![doc], "1"));
        assert_eq!(summary_of(&events).ok, 1, "{events:?}");
        let out = dir.join("out");
        assert_eq!(names(&out), ["disguised.png"]);
        assert_eq!(look_at(&out.join("disguised.png")).0, (12, 6));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_page_of_a_tiff_is_converted_at_its_own_size() {
        let dir = temp("page-tiff-all");
        let doc = put(&dir, "mixed.tif", MIXED_TIF);
        let (events, items) = collect(&document_job(&dir, vec![doc], "all"));
        assert_eq!(items, 2);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.failed), (2, 0));
        assert_eq!(s.input_bytes, MIXED_TIF.len() as u64, "文档的大小只记一次");
        let out = dir.join("out");
        assert_eq!(names(&out), ["mixed-1.png", "mixed-2.png"]);
        assert_eq!(look_at(&out.join("mixed-1.png")), ((16, 8), RED));
        assert_eq!(look_at(&out.join("mixed-2.png")), ((32, 24), GREEN));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_named_page_of_a_tiff_is_converted_alone() {
        let dir = temp("page-tiff-one");
        let doc = put(&dir, "pages3.tif", PAGES3_TIF);
        let (events, items) = collect(&document_job(&dir, vec![doc], "3"));
        assert_eq!(items, 1);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.input_bytes), (1, PAGES3_TIF.len() as u64));
        let out = dir.join("out");
        assert_eq!(names(&out), ["pages3-3.png"]);
        assert_eq!(look_at(&out.join("pages3-3.png")), ((16, 8), BLUE));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_range_of_pdf_pages_is_rendered_page_by_page() {
        let dir = temp("page-pdf-range");
        let doc = put(&dir, "pages3.pdf", PAGES3_PDF);
        let (events, items) = collect(&document_job(&dir, vec![doc], "2-"));
        assert_eq!(items, 2);
        assert_eq!(summary_of(&events).ok, 2);
        let out = dir.join("out");
        assert_eq!(names(&out), ["pages3-2.png", "pages3-3.png"]);
        // 各页按自己的页面尺寸渲染（长边 2048）
        assert_eq!(look_at(&out.join("pages3-2.png")), ((1024, 2048), GREEN));
        assert_eq!(look_at(&out.join("pages3-3.png")), ((2048, 2048), BLUE));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn named_pages_the_document_does_not_have_fail_one_by_one_with_the_reason() {
        let dir = temp("page-missing");
        let doc = put(&dir, "pages3.tif", PAGES3_TIF);
        let (events, items) = collect(&document_job(&dir, vec![doc], "2,9"));
        assert_eq!(items, 2);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.failed), (1, 1));
        let failed = failures(&events);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].page, Some(8));
        assert_eq!(
            failed[0].result.as_ref().unwrap_err(),
            "只有 3 页，没有第 9 页"
        );
        assert!(
            failed[0].label().ends_with("第 9 页"),
            "{}",
            failed[0].label()
        );
        assert_eq!(names(&dir.join("out")), ["pages3-2.png"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_document_that_cannot_be_counted_fails_once_with_its_real_reason() {
        let dir = temp("page-locked");
        let doc = put(&dir, "locked.pdf", LOCKED_PDF);
        let (events, items) = collect(&document_job(&dir, vec![doc], "all"));
        assert_eq!(items, 1);
        let failed = failures(&events);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].page, None);
        let why = failed[0].result.as_ref().unwrap_err();
        assert!(why.contains("打开密码"), "{why}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_images_next_to_documents_are_converted_whole_whatever_the_page_choice() {
        let dir = temp("page-mixed");
        write_png(&dir.join("photo.png"), 20, 10, 1);
        let sources = vec![
            Source::file(dir.join("photo.png")),
            put(&dir, "pages3.tif", PAGES3_TIF),
        ];
        let (events, items) = collect(&document_job(&dir, sources, "all"));
        assert_eq!(items, 4);
        let s = summary_of(&events);
        assert_eq!((s.ok, s.failed), (4, 0));
        assert_eq!(
            names(&dir.join("out")),
            ["pages3-1.png", "pages3-2.png", "pages3-3.png", "photo.png"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn item_labels_say_which_page_was_converted() {
        let item = |page| Item {
            index: 0,
            source: Source::file("dir/book.pdf"),
            page,
            result: Err(String::new()),
        };
        assert_eq!(item(None).label(), "book.pdf");
        assert_eq!(item(Some(0)).label(), "book.pdf 第 1 页");
        assert_eq!(item(Some(11)).label(), "book.pdf 第 12 页");
        with_lang(Lang::En, || {
            assert_eq!(item(None).label(), "book.pdf");
            assert_eq!(item(Some(0)).label(), "book.pdf page 1");
            assert_eq!(item(Some(11)).label(), "book.pdf page 12");
        });
    }
}
