//! 后台解码：一个“当前图”线程加一个“预读”线程，主线程只负责收结果。
//!
//! - 当前图只有最新的一个请求有意义：连按翻页键时，还没开始解码的旧请求会被新请求顶掉；
//! - 预读队列由主线程整体替换（翻页后相邻的图变了，旧的预读就作废）；
//! - 正在解码的文件不会被重复排队，结果统一由主线程按路径认领；
//! - 预读线程降低优先级，不和界面抢 CPU。

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::archive;
use crate::cache::{stamp_of, Stamp};
use crate::guard;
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
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake_workers: Condvar::new(),
        });
        let (tx, done) = channel();
        let wake: Wake = Arc::new(wake);
        for (role, name) in [
            (Role::Urgent, "imago-decode"),
            (Role::Background, "imago-preload"),
        ] {
            let (shared, tx, wake) = (shared.clone(), tx.clone(), wake.clone());
            thread::Builder::new()
                .name(name.into())
                .spawn(move || worker(role, &shared, &tx, &wake, decode))
                .expect("无法创建解码线程");
        }
        Self { shared, done }
    }

    /// 要立刻显示的文件：顶掉尚未开始的上一个“当前图”请求。
    pub fn request(&self, src: &Source) {
        let mut q = self.shared.lock();
        if q.running.contains(src) {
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

fn worker(role: Role, shared: &Shared, tx: &Sender<Done>, wake: &Wake, decode: Decode) {
    if role == Role::Background {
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
        // 解码库遇到损坏的文件偶尔会 panic：只算这一个文件失败，线程要接着干活
        let result = guard::run_fallible("解码", || decode(&src));
        let idle = {
            let mut q = shared.lock();
            q.running.retain(|s| s != &src);
            q.running.is_empty() && q.urgent.is_none() && q.background.is_empty()
        };
        if idle {
            // 都忙完了：压缩包的解码器与文件映射不必再占着
            archive::release_idle();
        }
        if tx.send(Done { src, stamp, result }).is_err() {
            return;
        }
        wake();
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
        let prefix = file.split("-gate").next().unwrap_or("");
        OPEN_GATES.lock().unwrap().iter().any(|g| g == prefix)
    }

    /// 记录调用；名字含 `-gate` 的文件要等对应前缀被放行；含 `bad` 的文件失败。
    fn fake(src: &Source) -> Result<Picture, String> {
        let n = name(src);
        CALLS.lock().unwrap().push(n.clone());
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
        while calls_of(prefix).is_empty() && t.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(!calls_of(prefix).is_empty(), "{prefix} 没有开始解码");
    }

    fn loader() -> (Loader, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let l = Loader::with_decoder(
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
}
