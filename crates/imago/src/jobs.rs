//! 后台作业：保存、转换这类可能花上几秒的事不能卡住界面。
//!
//! 每个作业一个线程，结果经通道交回主线程；作业还没做完时退出程序，会先等它写完，
//! 免得留下写到一半的文件。

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::edit::EditOp;
use crate::picture::Picture;

/// 退出时最多等作业多久。
const EXIT_WAIT: Duration = Duration::from_secs(60);

/// 作业的结果。
pub enum Finished {
    /// 一次保存：目标路径；成功时是写出的字节数。`version` 是被保存内容的编号。
    Saved {
        path: PathBuf,
        result: Result<u64, String>,
        version: u64,
    },
    /// 一步编辑：在 `base` 上做的 `op`，结果是新图。`ticket` 是这次编辑的编号。
    /// 回来时若编号已经不是主线程在等的那个（放弃了、翻到别的图了），结果作废。
    Edited {
        ticket: u64,
        base: Arc<Picture>,
        op: EditOp,
        result: Result<Picture, String>,
    },
}

type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Jobs {
    tx: Sender<Finished>,
    rx: Receiver<Finished>,
    wake: Wake,
    running: Arc<AtomicUsize>,
}

impl Jobs {
    /// `wake` 在每个作业完成后被调用，用来叫醒主线程的事件循环。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            wake: Arc::new(wake),
            running: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// 在新线程里做 `work`；线程建不出来就报错（此时 `work` 不会执行）。
    pub fn spawn(
        &self,
        name: &str,
        work: impl FnOnce() -> Finished + Send + 'static,
    ) -> io::Result<()> {
        let (tx, wake, running) = (self.tx.clone(), self.wake.clone(), self.running.clone());
        running.fetch_add(1, Ordering::SeqCst);
        let counted = running.clone();
        thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let outcome = work();
                let _ = tx.send(outcome);
                running.fetch_sub(1, Ordering::SeqCst);
                wake();
            })
            .map(|_| ())
            .inspect_err(|_| {
                counted.fetch_sub(1, Ordering::SeqCst);
            })
    }

    /// 取走已完成的作业。
    pub fn poll(&self) -> Vec<Finished> {
        self.rx.try_iter().collect()
    }

    /// 还在做的作业数。
    pub fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        let start = Instant::now();
        while self.running() > 0 && start.elapsed() < EXIT_WAIT {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    fn saved(name: &str) -> Finished {
        Finished::Saved {
            path: name.into(),
            result: Ok(1),
            version: 0,
        }
    }

    fn wait_for(jobs: &Jobs, n: usize) -> Vec<Finished> {
        let mut got = Vec::new();
        let start = Instant::now();
        while got.len() < n && start.elapsed() < Duration::from_secs(5) {
            got.extend(jobs.poll());
            thread::sleep(Duration::from_millis(2));
        }
        got
    }

    #[test]
    fn results_come_back_and_the_main_thread_is_woken() {
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let jobs = Jobs::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        jobs.spawn("t1", || saved("a")).unwrap();
        jobs.spawn("t2", || saved("b")).unwrap();
        let got = wait_for(&jobs, 2);
        assert_eq!(got.len(), 2);
        // 结果入队之后才叫醒，所以叫醒时一定取得到
        let start = Instant::now();
        while woken.load(Ordering::SeqCst) < 2 && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(woken.load(Ordering::SeqCst), 2);
        assert_eq!(jobs.running(), 0);
    }

    #[test]
    fn dropping_waits_for_running_jobs() {
        let done = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(AtomicBool::new(false));
        let jobs = Jobs::new(|| {});
        let (d, g) = (done.clone(), gate.clone());
        jobs.spawn("slow", move || {
            while !g.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(2));
            }
            d.store(true, Ordering::SeqCst);
            saved("slow")
        })
        .unwrap();
        assert_eq!(jobs.running(), 1);
        // 过一会儿才放开闸门：丢掉 Jobs 时应当一直等到作业做完
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            gate.store(true, Ordering::SeqCst);
        });
        drop(jobs);
        assert!(done.load(Ordering::SeqCst), "退出前作业应当已经完成");
        releaser.join().unwrap();
    }
}
