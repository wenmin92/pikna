//! 后台解码：一个“当前图”线程加一个“预读”线程，主线程只负责收结果。
//!
//! - 当前图只有最新的一个请求有意义：连按翻页键时，还没开始解码的旧请求会被新请求顶掉；
//! - 预读队列由主线程整体替换（翻页后相邻的图变了，旧的预读就作废）；
//! - 正在解码的文件不会被重复排队，结果统一由主线程按路径认领；
//! - 正在解码、却已经没人要的文件（用户翻走了）：能中途收手的解码（另起进程画 SVG）会收手，
//!   见 [`cancel`]；收手的这一个不产生结果，用户翻回来再要时重新解；
//! - 预读线程降低优先级，不和界面抢 CPU。

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::archive;
use crate::cache::{stamp_of, Stamp};
use crate::cancel;
use crate::guard;
use crate::i18n::tr;
use crate::picture::Picture;
use crate::platform;
use crate::source::Source;

pub struct Done {
    pub src: Source,
    /// 开始解码之前取的文件指纹；解码期间文件被改动也能被缓存识别出来。
    pub stamp: Stamp,
    pub result: Result<Picture, String>,
}

type Decode = fn(&Source) -> Result<Picture, String>;
type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Queue {
    urgent: Option<Source>,
    background: VecDeque<Source>,
    running: Vec<Source>,
    /// 最近一次点名要立刻看的文件（不论还排着、正在解还是已经解完）。
    wanted: Option<Source>,
    /// 最近一次排给预读的名单，含已经开始解的；`background` 里只剩还没开始的。
    ahead: Vec<Source>,
    closed: bool,
}

impl Queue {
    /// `src` 的结果还有人要吗：被点名要看的、还在预读名单里的有人要；程序要退出了就都不要了。
    fn unwanted(&self, src: &Source) -> bool {
        self.closed || (self.wanted.as_ref() != Some(src) && !self.ahead.contains(src))
    }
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

pub struct Loader {
    shared: Arc<Shared>,
    done: Receiver<Done>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Urgent,
    Background,
}

impl Loader {
    /// `wake` 在每个结果入队后被调用，用来叫醒主线程的事件循环。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_decoder(wake, Picture::load)
    }

    fn with_decoder(wake: impl Fn() + Send + Sync + 'static, decode: Decode) -> Self {
        Self::with_decoder_and_priority(wake, decode, true)
    }

    /// Timing tests use a normal-priority preload worker: they exercise queue ownership, not the
    /// operating-system scheduler, and CPU-bound fuzz tests can starve a below-normal worker.
    #[cfg(test)]
    fn with_test_decoder(wake: impl Fn() + Send + Sync + 'static, decode: Decode) -> Self {
        Self::with_decoder_and_priority(wake, decode, false)
    }

    fn with_decoder_and_priority(
        wake: impl Fn() + Send + Sync + 'static,
        decode: Decode,
        lower_preload_priority: bool,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake_workers: Condvar::new(),
        });
        let (tx, done) = channel();
        let wake: Wake = Arc::new(wake);
        for (role, name) in [
            (Role::Urgent, "pikna-decode"),
            (Role::Background, "pikna-preload"),
        ] {
            let (shared, tx, wake) = (shared.clone(), tx.clone(), wake.clone());
            thread::Builder::new()
                .name(name.into())
                .spawn(move || worker(role, &shared, &tx, &wake, decode, lower_preload_priority))
                .expect("无法创建解码线程");
        }
        Self { shared, done }
    }

    /// 要立刻显示的文件：顶掉尚未开始的上一个“当前图”请求。
    pub fn request(&self, src: &Source) {
        let mut q = self.shared.lock();
        q.wanted = Some(src.clone());
        if q.running.contains(src) {
            // 正在解的就是它（预读到一半也算）：之前排着的“当前图”请求已经过时
            q.urgent = None;
            return;
        }
        q.background.retain(|s| s != src);
        q.urgent = Some(src.clone());
        drop(q);
        self.shared.wake_workers.notify_all();
    }

    /// 整体替换预读队列（正在解码和已排在“当前图”位置的不重复排队）。
    pub fn set_background(&self, srcs: &[Source]) {
        let mut q = self.shared.lock();
        q.ahead = srcs.to_vec();
        let list: VecDeque<Source> = srcs
            .iter()
            .filter(|s| !q.running.contains(s) && q.urgent.as_ref() != Some(*s))
            .cloned()
            .collect();
        q.background = list;
        drop(q);
        self.shared.wake_workers.notify_all();
    }

    /// 取走已完成的结果。
    pub fn poll(&self) -> Vec<Done> {
        self.done.try_iter().collect()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake_workers.notify_all();
    }
}

fn worker(
    role: Role,
    shared: &Arc<Shared>,
    tx: &Sender<Done>,
    wake: &Wake,
    decode: Decode,
    lower_preload_priority: bool,
) {
    if lower_preload_priority && role == Role::Background {
        platform::lower_thread_priority();
    }
    loop {
        let src = {
            let mut q = shared.lock();
            loop {
                if q.closed {
                    return;
                }
                let next = match role {
                    Role::Urgent => q.urgent.take(),
                    Role::Background => q.background.pop_front(),
                };
                if let Some(p) = next {
                    q.running.push(p.clone());
                    break p;
                }
                q = shared
                    .wake_workers
                    .wait(q)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let stamp = stamp_of(&src);
        let result = decode_wanted(shared, &src, decode);
        let idle = {
            let mut q = shared.lock();
            if result.is_some() {
                q.running.retain(|s| s != &src);
            }
            q.running.is_empty() && q.urgent.is_none() && q.background.is_empty()
        };
        if idle {
            // 都忙完了：压缩包的解码器与文件映射不必再占着
            archive::release_idle();
        }
        // 中途收了手的没有结果可送
        let Some(result) = result else { continue };
        if tx.send(Done { src, stamp, result }).is_err() {
            return;
        }
        wake();
    }
}

/// 解码 `src`；解到一半发现没人要了、而解码又能收手，就收手并返回 `None`（“正在解码”的记录同时撤掉）。
fn decode_wanted(
    shared: &Arc<Shared>,
    src: &Source,
    decode: Decode,
) -> Option<Result<Picture, String>> {
    loop {
        let unwanted = {
            let (shared, src) = (shared.clone(), src.clone());
            move || shared.lock().unwanted(&src)
        };
        // 解码库遇到损坏的文件偶尔会 panic：只算这一个文件失败，线程要接着干活
        let (result, gave_up) = cancel::watching(unwanted, || {
            guard::run_fallible(tr("解码"), || decode(src))
        });
        if !gave_up {
            return Some(result);
        }
        let mut q = shared.lock();
        if q.unwanted(src) {
            // 撤记录与这次判断在同一把锁里：之后再来的请求才会老老实实重新排队，不会被当成“正在解”吞掉
            q.running.retain(|s| s != src);
            return None;
        }
        // 收手的当口用户又回头要这张图了：重来
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::picture::blank;

    /// 解码器调用记录。
    static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// 已放行的“门”。各测试用自己的前缀，互不干扰。
    static OPEN_GATES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn name(s: &Source) -> String {
        s.label()
    }

    fn file(name: &str) -> Source {
        Source::file(name)
    }

    fn open_gate(prefix: &str) {
        OPEN_GATES.lock().unwrap().push(prefix.to_owned());
    }

    fn gate_is_open(file: &str) -> bool {
        let prefix = file
            .split("-gate")
            .next()
            .and_then(|p| p.split("-watch").next())
            .unwrap_or("");
        OPEN_GATES.lock().unwrap().iter().any(|g| g == prefix)
    }

    /// Thread priorities seen by the priority probe decoder.
    static PROBE_PRIORITIES: Mutex<Vec<bool>> = Mutex::new(Vec::new());

    fn priority_probe(_: &Source) -> Result<Picture, String> {
        PROBE_PRIORITIES
            .lock()
            .unwrap()
            .push(crate::platform::is_gentle_thread());
        Ok(blank(2, 2))
    }

    /// 记录调用；名字含 `-gate` 的文件要等对应前缀被放行；含 `-watch` 的文件像另起进程画图那样，
    /// 一边等放行一边问“还有人要吗”，没人要了就收手；含 `bad` 的文件失败。
    fn fake(src: &Source) -> Result<Picture, String> {
        let n = name(src);
        CALLS.lock().unwrap().push(n.clone());
        if n.contains("-watch") {
            let t = Instant::now();
            while !gate_is_open(&n) && t.elapsed() < Duration::from_secs(5) {
                if cancel::abandoned() {
                    return Err(format!("{n} 中止了"));
                }
                thread::sleep(Duration::from_millis(2));
            }
            return Ok(blank(4, 3));
        }
        if n.contains("-gate") {
            let t = Instant::now();
            while !gate_is_open(&n) && t.elapsed() < Duration::from_secs(5) {
                thread::sleep(Duration::from_millis(2));
            }
        } else {
            thread::sleep(Duration::from_millis(10));
        }
        if n.starts_with("boom-") {
            panic!("{n} 炸了");
        }
        if n.contains("bad") {
            Err(format!("{n} 坏了"))
        } else {
            Ok(blank(4, 3))
        }
    }

    fn calls_of(prefix: &str) -> Vec<String> {
        CALLS
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn wait_until_called(prefix: &str) {
        let t = Instant::now();
        // When the whole workspace suite saturates the CPU, a worker can wait seconds for a slice.
        while calls_of(prefix).is_empty() && t.elapsed() < Duration::from_secs(30) {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(!calls_of(prefix).is_empty(), "{prefix} 没有开始解码");
    }

    fn loader() -> (Loader, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let l = Loader::with_test_decoder(
            move || {
                w.fetch_add(1, Ordering::SeqCst);
            },
            fake,
        );
        (l, wakes)
    }

    fn collect(l: &Loader, want: usize) -> Vec<Done> {
        let t = Instant::now();
        let mut got = Vec::new();
        while got.len() < want && t.elapsed() < Duration::from_secs(5) {
            got.extend(l.poll());
            thread::sleep(Duration::from_millis(2));
        }
        got
    }

    #[test]
    fn an_injected_preload_decoder_is_not_deprioritized() {
        let l = Loader::with_test_decoder(|| {}, priority_probe);
        l.set_background(&[file("priority-probe.png")]);
        assert_eq!(collect(&l, 1).len(), 1);
        let seen = PROBE_PRIORITIES.lock().unwrap().clone();
        assert_eq!(seen, vec![false]);
    }

    #[test]
    fn delivers_results_and_wakes_the_main_thread() {
        let (l, wakes) = loader();
        l.request(&file("deliver-ok.png"));
        let got = collect(&l, 1);
        assert_eq!(got.len(), 1);
        assert_eq!(name(&got[0].src), "deliver-ok.png");
        assert!(got[0].result.is_ok());

        l.request(&file("deliver-bad.png"));
        let got = collect(&l, 1);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].result.as_ref().err().map(String::as_str),
            Some("deliver-bad.png 坏了")
        );
        assert!(wakes.load(Ordering::SeqCst) >= 2);
    }

    #[test]
    fn a_panicking_decoder_fails_that_file_and_the_worker_lives_on() {
        let (l, _) = loader();
        for round in 1..=2 {
            // 同一个文件连着来两次：第一次的“正在解码”记录若泄漏，第二次会被当成重复请求吞掉
            l.request(&file("boom-1.png"));
            let got = collect(&l, 1);
            assert_eq!(got.len(), 1, "第 {round} 次没有结果");
            let why = got[0].result.as_ref().err().expect("panic 应变成错误");
            assert!(
                why.contains("解码过程中程序内部出错") && why.contains("boom-1.png 炸了"),
                "{why}"
            );
        }
        // 干活的线程还在
        l.request(&file("fine-after-boom.png"));
        let got = collect(&l, 1);
        assert_eq!(got.len(), 1);
        assert!(got[0].result.is_ok());
    }

    #[test]
    fn a_panicking_preload_does_not_stop_the_background_worker() {
        let (l, _) = loader();
        l.set_background(&[file("boom-2.png"), file("after-boom-2.png")]);
        let got = collect(&l, 2);
        assert_eq!(got.len(), 2, "预读线程 panic 后没有继续");
        let ok = got.iter().filter(|d| d.result.is_ok()).count();
        assert_eq!(ok, 1);
    }

    #[test]
    fn newer_urgent_request_replaces_one_that_has_not_started() {
        let (l, _) = loader();
        // 先让“当前图”线程卡在 gate 文件上
        l.request(&file("replace-gate.png"));
        wait_until_called("replace-gate");
        l.request(&file("replace-middle.png"));
        l.request(&file("replace-last.png"));
        open_gate("replace");
        let got = collect(&l, 2);
        let names: Vec<String> = got.iter().map(|d| name(&d.src)).collect();
        assert!(names.contains(&"replace-gate.png".to_string()), "{names:?}");
        assert!(names.contains(&"replace-last.png".to_string()), "{names:?}");
        assert!(
            calls_of("replace-middle").is_empty(),
            "被顶掉的请求不应解码"
        );
    }

    #[test]
    fn running_file_is_not_queued_twice() {
        let (l, _) = loader();
        l.request(&file("dup-gate.png"));
        wait_until_called("dup-gate");
        // 正在解码时，再次请求（当前图或预读）都不应重复排队
        l.request(&file("dup-gate.png"));
        l.set_background(&[file("dup-gate.png")]);
        open_gate("dup");
        assert_eq!(collect(&l, 1).len(), 1);
        thread::sleep(Duration::from_millis(60));
        assert!(l.poll().is_empty(), "不应有第二个结果");
        assert_eq!(calls_of("dup-gate").len(), 1);
    }

    #[test]
    fn background_queue_is_replaced_wholesale() {
        let (l, _) = loader();
        // 预读线程先被 gate 文件卡住，随后排进去的队列可以被整体替换
        l.set_background(&[file("bg-gate.png")]);
        wait_until_called("bg-gate");
        l.set_background(&[file("bg-old1.png"), file("bg-old2.png")]);
        l.set_background(&[file("bg-new.png")]);
        open_gate("bg");
        let got = collect(&l, 2);
        let names: Vec<String> = got.iter().map(|d| name(&d.src)).collect();
        assert!(names.contains(&"bg-gate.png".to_string()), "{names:?}");
        assert!(names.contains(&"bg-new.png".to_string()), "{names:?}");
        assert!(calls_of("bg-old").is_empty(), "被替换掉的预读不应解码");
    }

    #[test]
    fn request_promotes_a_queued_background_job() {
        let (l, _) = loader();
        l.set_background(&[file("promo-gate.png")]);
        wait_until_called("promo-gate");
        // 预读线程被卡住；排在它后面的 promo-next 被用户点名要看，应由“当前图”线程立刻解码
        l.set_background(&[file("promo-next.png")]);
        l.request(&file("promo-next.png"));
        let got = collect(&l, 1);
        assert_eq!(got.len(), 1);
        assert_eq!(name(&got[0].src), "promo-next.png");
        open_gate("promo");
    }

    #[test]
    fn a_running_decode_nobody_wants_any_more_is_abandoned() {
        let (l, _) = loader();
        l.request(&file("drop-watch.png"));
        wait_until_called("drop-watch");
        // 用户翻到了下一张：正在画的这张没人要了，收手让路
        l.request(&file("drop-next.png"));
        let got = collect(&l, 1);
        assert_eq!(name(&got[0].src), "drop-next.png");
        thread::sleep(Duration::from_millis(100));
        assert!(l.poll().is_empty(), "收手的那张不该有结果");
        // 它不再算“正在解码”：用户翻回来再要，重新来过
        open_gate("drop");
        l.request(&file("drop-watch.png"));
        let got = collect(&l, 1);
        assert_eq!(got.len(), 1);
        assert!(got[0].result.is_ok());
        assert_eq!(calls_of("drop-watch").len(), 2);
    }

    #[test]
    fn a_preload_that_left_the_list_is_abandoned() {
        let (l, _) = loader();
        l.set_background(&[file("gone-watch.png")]);
        wait_until_called("gone-watch");
        l.set_background(&[]);
        l.request(&file("gone-now.png"));
        let got = collect(&l, 1);
        assert_eq!(name(&got[0].src), "gone-now.png");
        thread::sleep(Duration::from_millis(100));
        assert!(l.poll().is_empty(), "不在名单里的预读不该有结果");
    }

    #[test]
    fn a_preload_still_on_the_list_is_left_alone() {
        let (l, _) = loader();
        l.set_background(&[file("stay-watch.png")]);
        wait_until_called("stay-watch");
        // 名单换了一版，它还在里面
        l.set_background(&[file("stay-watch.png"), file("stay-other.png")]);
        thread::sleep(Duration::from_millis(100));
        open_gate("stay");
        let got = collect(&l, 2);
        let ok: Vec<String> = got
            .iter()
            .filter(|d| d.result.is_ok())
            .map(|d| name(&d.src))
            .collect();
        assert!(ok.contains(&"stay-watch.png".to_string()), "{ok:?}");
        assert_eq!(calls_of("stay-watch").len(), 1, "不该被中止后重来");
    }

    #[test]
    fn a_preload_the_user_asks_for_is_not_abandoned() {
        let (l, _) = loader();
        l.set_background(&[file("ask-watch.png")]);
        wait_until_called("ask-watch");
        // 预读到一半，用户点名要看它；界面随后把预读名单清空
        l.request(&file("ask-watch.png"));
        l.set_background(&[]);
        thread::sleep(Duration::from_millis(100));
        open_gate("ask");
        let got = collect(&l, 1);
        assert_eq!(got.len(), 1);
        assert!(got[0].result.is_ok());
        assert_eq!(calls_of("ask-watch").len(), 1);
    }

    /// 第一次解码里模拟“收手的当口用户又要了这张图”。
    static RETRY_SHARED: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
    static RETRY_ROUNDS: AtomicUsize = AtomicUsize::new(0);

    fn retrying(src: &Source) -> Result<Picture, String> {
        if RETRY_ROUNDS.fetch_add(1, Ordering::SeqCst) == 0 {
            while !cancel::abandoned() {
                thread::sleep(Duration::from_millis(1));
            }
            let shared = RETRY_SHARED.lock().unwrap().clone().unwrap();
            shared.lock().wanted = Some(src.clone());
            return Err("中止了".into());
        }
        Ok(blank(2, 2))
    }

    #[test]
    fn a_decode_wanted_again_while_giving_up_is_started_over() {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake_workers: Condvar::new(),
        });
        let src = file("again.png");
        shared.lock().running.push(src.clone());
        *RETRY_SHARED.lock().unwrap() = Some(shared.clone());
        let got = decode_wanted(&shared, &src, retrying);
        assert!(got.is_some_and(|r| r.is_ok()));
        assert_eq!(RETRY_ROUNDS.load(Ordering::SeqCst), 2);
        assert!(shared.lock().running.contains(&src), "要重来，记录得留着");
    }
}
