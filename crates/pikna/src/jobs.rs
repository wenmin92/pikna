//! 后台作业：保存、转换这类可能花上几秒的事不能卡住界面。
//!
//! 每个作业一个线程，结果经通道交回主线程；作业还没做完时退出程序，会先等它写完，
//! 免得留下写到一半的文件。

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pikna_raster::{Bitmap, Stats};

use crate::batch;
use crate::edit::EditOp;
use crate::encode::{Measured, Written};
use crate::ocr::{self, Recognized};
use crate::picture::Picture;
use crate::platform::Answer;

/// 退出时最多等作业多久。
const EXIT_WAIT: Duration = Duration::from_secs(60);

/// 作业的结果。
pub enum Finished {
    /// 一次保存：目标路径；成功时是写出了什么。`version` 是被保存内容的编号。
    Saved {
        path: PathBuf,
        result: Result<Written, String>,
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
    /// 批量转换的一条进展（一批会陆续交回很多条）。`id` 是转换面板发起这次转换时取的编号，
    /// 面板已经关了或换成别的一批时，编号对不上的进展直接丢掉。
    Convert { id: u64, event: batch::Event },
    /// 文件对话框的答案。`id` 是弹出它时取的编号：对话框已经被叫停（关窗、退出）时，
    /// 编号对不上的答案直接丢掉。
    Dialog { id: u64, answer: Answer },
    /// 另存为面板量出来的文件大小（与压缩后的样子）。`ticket` 是量的那一次的编号：
    /// 面板已经关了或换了一次新的量法时，编号对不上的结果直接丢掉。
    Estimate {
        ticket: u64,
        result: Result<Measured, String>,
    },
    /// 放进剪贴板的结果：成功时是给用户看的一句话（“已复制图像（1920×1080）”）。
    Copied(Result<String, String>),
    /// 水印面板要的图片解码的结果：成功是（给人看的名字、预乘 alpha 的第一帧），失败是原因。
    /// `ticket` 是这一次解码的编号：又挑了一张、面板已经关了时，迟到的结果编号对不上，直接丢掉。
    WatermarkImage {
        ticket: u64,
        result: Result<(std::path::PathBuf, String, pikna_raster::Bitmap), String>,
    },
    /// 读剪贴板的结果：里面能打开的东西（`None` 是什么也没有），或失败的原因。`ticket` 是这一次读的编号：
    /// 读得太久被丢下重来的那一次，迟到的结果编号对不上，直接丢掉。
    Pasted {
        ticket: u64,
        result: Result<crate::app::Picked, String>,
    },
    /// 交给系统去打印的结果：失败时是给用户看的原因。
    Printed(Result<(), String>),
    /// 请系统的文件管理器显示文件属性的结果：失败时是给用户看的原因。
    Properties(Result<(), String>),
    /// 贴图的结果：贴出来了是给用户看的一句话（“已贴图（800×600）”），没贴成是原因。
    Pinned(Result<String, String>),
    /// 设成桌面壁纸的结果：失败时是给用户看的原因。
    Wallpaper(Result<(), String>),
    /// 导出全部帧的结果：成功了是给用户看的一句话（“已把 12 帧导出到……”），没导成是原因。
    Frames(Result<String, String>),
    /// 一张图的颜色统计（详细信息面板里的直方图与颜色数）。`id` 是要它的那块面板的编号：
    /// 面板已经关了或换成别的图了，编号对不上的结果直接丢掉。`None` 是没数完（半路被叫停）。
    Stats { id: u64, stats: Option<Box<Stats>> },
    /// 压缩包里一个条目解压后的大小（详细信息面板“文件”一组里的“大小”）：量它要读压缩包的目录，放在后台。
    /// `id` 是要它的那块面板的编号，对不上的结果直接丢掉；`None` 是量不到（压缩包打不开、头里没写大小）。
    SourceSize { id: u64, bytes: Option<u64> },
    /// 矢量图（SVG、PDF）按当前倍率补渲的一块清晰的瓦片。`ticket` 是发出这次请求时取的编号：
    /// 视图又动了、图换了，编号就对不上，结果直接丢掉。
    Tile {
        ticket: u64,
        result: Result<Bitmap, String>,
    },
    /// 识别文字面板要的一次识别的结果。`ticket` 是这一次识别的编号：面板已经关了、
    /// 或点了“重新识别”，迟到的结果编号对不上，直接丢掉。
    Ocr {
        ticket: u64,
        result: Result<Recognized, ocr::Error>,
    },
    /// 对比参照图的解码结果：`name` 是它的文件名（给提示用）。`ticket` 是发起这次载入时取的编号：
    /// 后来又换了参照或取消了，迟到的结果编号对不上，直接丢掉。
    Reference {
        ticket: u64,
        name: String,
        result: Result<Picture, String>,
    },
    /// 按拍摄日期排序时，后台读各文件日期的进展：读完了 `done` 个，共 `total` 个。`ticket` 是这一轮读的编号：
    /// 后来又发起了新的一轮，迟到的进展编号对不上，直接丢掉。
    DatesProgress {
        ticket: u64,
        done: usize,
        total: usize,
    },
    /// 一轮读拍摄日期做完了：日期已经进了缓存（见 [`crate::folder::read_dates`]），主线程据此重排列表。
    /// 编号对不上的（后来又发起了新的一轮，这一轮是半路被叫停的）直接丢掉。
    Dates { ticket: u64 },
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// 作业线程把结果交回主线程的口子：可以陆续交很多条。
pub struct Emitter {
    tx: Sender<Finished>,
    wake: Wake,
    /// 已经有一次叫醒在路上，主线程还没来取。
    pending: Arc<AtomicBool>,
}

impl Emitter {
    /// 交一条结果并叫醒主线程。
    ///
    /// 主线程来取的时候会把队里的一并取走，所以已经有叫醒在路上就不再叫了：
    /// 转几千张小图时，事件循环不必被叫醒几千次。
    pub fn send(&self, msg: Finished) {
        let _ = self.tx.send(msg);
        if !self.pending.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
    }
}

/// 作业线程的“在跑”记账：线程结束（哪怕是 panic 展开）时自动减一。
struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Jobs {
    tx: Sender<Finished>,
    rx: Receiver<Finished>,
    wake: Wake,
    pending: Arc<AtomicBool>,
    running: Arc<AtomicUsize>,
}

impl Jobs {
    /// `wake` 在有作业结果交回来时被调用，用来叫醒主线程的事件循环。
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            wake: Arc::new(wake),
            pending: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// 在新线程里做 `work`，做完交回它的结果；线程建不出来就报错（此时 `work` 不会执行）。
    pub fn spawn(
        &self,
        name: &str,
        work: impl FnOnce() -> Finished + Send + 'static,
    ) -> io::Result<()> {
        self.spawn_streaming(name, move |out| out.send(work()))
    }

    /// 在新线程里做 `work`，做完交回它的结果；与 [`Jobs::spawn`] 不同，退出时不等它。
    ///
    /// 给只读、又可能被别的程序拖住的事用（读剪贴板：对方是个卡死的程序时，读的人也跟着卡住）。
    /// 它们没有写到一半的文件要保护，不该拖得程序退不出去。线程建不出来就报错（此时 `work` 不会执行）。
    pub fn spawn_detached(
        &self,
        name: &str,
        work: impl FnOnce() -> Finished + Send + 'static,
    ) -> io::Result<()> {
        self.spawn_detached_streaming(name, move |out| out.send(work()))
    }

    /// 同 [`Jobs::spawn_detached`]，期间可以经 [`Emitter`] 陆续交回结果（读一个文件夹的拍摄日期：
    /// 一路报进度，最后交总的）。退出时同样不等它。
    pub fn spawn_detached_streaming(
        &self,
        name: &str,
        work: impl FnOnce(&Emitter) + Send + 'static,
    ) -> io::Result<()> {
        let out = self.emitter();
        thread::Builder::new()
            .name(name.into())
            .spawn(move || work(&out))
            .map(|_| ())
    }

    fn emitter(&self) -> Emitter {
        Emitter {
            tx: self.tx.clone(),
            wake: self.wake.clone(),
            pending: self.pending.clone(),
        }
    }

    /// 主线程自己交一条结果：与作业线程交回的走同一条通道，下一轮事件循环里一起处理。
    /// 同步完成的事（比如 Windows 的原生对话框）借它和异步的走同一套后续流程。
    pub fn post(&self, msg: Finished) {
        self.emitter().send(msg);
    }

    /// 在新线程里做 `work`，期间可以经 [`Emitter`] 陆续交回结果；线程建不出来就报错。
    pub fn spawn_streaming(
        &self,
        name: &str,
        work: impl FnOnce(&Emitter) + Send + 'static,
    ) -> io::Result<()> {
        let out = self.emitter();
        self.running.fetch_add(1, Ordering::SeqCst);
        // 记账跟着闭包走：线程做完（或 panic）、或线程根本没建出来（闭包被丢掉）时都会减回去
        let counted = Running(self.running.clone());
        thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _counted = counted;
                work(&out);
            })
            .map(|_| ())
    }

    /// 取走已交回的结果。
    pub fn poll(&self) -> Vec<Finished> {
        // 先放下“叫醒在路上”的标记再取：取完之后再来的结果会重新叫醒，不会漏
        self.pending.store(false, Ordering::Release);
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
    use super::*;

    fn saved(name: &str) -> Finished {
        Finished::Saved {
            path: name.into(),
            result: Ok(Written {
                bytes: 1,
                trimmed: false,
                commented: false,
            }),
            version: 0,
        }
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_for(jobs: &Jobs, n: usize) -> Vec<Finished> {
        let mut got = Vec::new();
        wait_until(|| {
            got.extend(jobs.poll());
            got.len() >= n
        });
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
        wait_until(|| jobs.running() == 0);
        assert_eq!(jobs.running(), 0);
        // 结果入队之后才叫醒；两个结果赶在主线程来取之前先后到达时，叫醒合并成一次
        let wakes = woken.load(Ordering::SeqCst);
        assert!((1..=2).contains(&wakes), "叫醒了 {wakes} 次");
    }

    #[test]
    fn the_main_thread_can_post_a_result_to_itself_and_is_woken() {
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let jobs = Jobs::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        jobs.post(saved("self"));
        assert_eq!(woken.load(Ordering::SeqCst), 1);
        assert_eq!(jobs.poll().len(), 1);
        assert_eq!(jobs.running(), 0, "不是作业线程，不计入在跑的作业");
    }

    #[test]
    fn a_burst_wakes_the_main_thread_once_until_it_comes_to_collect() {
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let jobs = Jobs::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        let burst = |jobs: &Jobs| {
            jobs.spawn_streaming("burst", |out| {
                for i in 0..50 {
                    out.send(saved(&i.to_string()));
                }
            })
            .unwrap();
            wait_until(|| jobs.running() == 0);
        };
        burst(&jobs);
        assert_eq!(woken.load(Ordering::SeqCst), 1, "50 条只叫醒一次");
        assert_eq!(jobs.poll().len(), 50, "一条都没丢");
        // 取走之后再来的结果要重新叫醒，不然主线程就再也不知道有新结果了
        burst(&jobs);
        assert_eq!(woken.load(Ordering::SeqCst), 2);
        assert_eq!(jobs.poll().len(), 50);
    }

    #[test]
    fn a_job_that_panics_is_still_counted_as_finished() {
        let jobs = Jobs::new(|| {});
        jobs.spawn_streaming("expected-panic", |_| panic!("测试里故意的"))
            .unwrap();
        wait_until(|| jobs.running() == 0);
        assert_eq!(jobs.running(), 0, "否则退出时要白等一分钟");
    }

    #[test]
    fn a_detached_job_reports_back_but_is_not_waited_for_on_drop() {
        let nothing = |ticket| Finished::Pasted {
            ticket,
            result: Ok(crate::app::Picked::Nothing),
        };
        let jobs = Jobs::new(|| {});
        jobs.spawn_detached("quick", move || nothing(7)).unwrap();
        let got = wait_for(&jobs, 1);
        assert!(matches!(
            got[..],
            [Finished::Pasted {
                ticket: 7,
                result: Ok(crate::app::Picked::Nothing)
            }]
        ));
        assert_eq!(jobs.running(), 0, "不计入在跑的作业");

        // 卡住的那种：丢掉 Jobs 时不能等它（否则要白等一分钟）
        let release = Arc::new(AtomicBool::new(false));
        let r = release.clone();
        jobs.spawn_detached("stuck", move || {
            while !r.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(2));
            }
            nothing(8)
        })
        .unwrap();
        let start = Instant::now();
        drop(jobs);
        assert!(start.elapsed() < Duration::from_secs(5), "不该等卡住的读取");
        release.store(true, Ordering::SeqCst);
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
