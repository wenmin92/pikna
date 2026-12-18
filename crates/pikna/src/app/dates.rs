//! 按拍摄日期排序时读日期。
//!
//! 排序本身不读文件，只查已经读好的缓存（见 [`crate::folder`]）；缓存里缺的日期到后台去读，
//! 读完再排一次，当前这张不动。一个文件夹的几千张图要读几秒：读得久了信息条里报进度。
//! 换了文件夹、换了排法，这一轮就作废，后台的线程在读完手上这几张之后停下。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{App, FAILED_FLASH};
use crate::folder::{read_dates, FileList, Order};
use crate::i18n::{tr_fmt, trn};
use crate::jobs::{Emitter, Finished};
use crate::source::Source;
use crate::ui::overlay::Tone;

/// 读了这么久（毫秒）还没读完才开始报进度：一眨眼就读完的小文件夹不必闪一下。
const REPORT_AFTER_MS: u64 = 400;
/// 进度最快隔这么久（毫秒）报一次。
const REPORT_EVERY_MS: u64 = 150;
/// 进度那一条留多久：有新进展就被换掉，没有（作业卡住了、被丢下了）就自己收掉。
const READING_FLASH: Duration = Duration::from_secs(2);
/// 读完了的提示留多久：里面有一句要读的话（几张没有日期）。
const DATES_FLASH: Duration = Duration::from_secs(3);

/// 读拍摄日期这件事的记账。
#[derive(Default)]
pub(super) struct DateScan {
    /// 最近一轮的编号。后台的线程拿它对：编号变了，就是这一轮已经没人要了，赶紧停。
    latest: Arc<AtomicU64>,
    /// 信息条上留着这一轮的进度：读完了要把它换成结果。
    reporting: bool,
    /// 这一轮是用户刚选了按拍摄日期排才开的：读完要说一声有几张没有日期。
    /// 别的缘由（打开文件夹、存了新文件）开的一轮平时不出声，免得盖掉那些事自己的提示。
    announce: bool,
}

impl DateScan {
    /// 开一轮新的，之前那一轮作废；返回新一轮的编号。
    fn begin(&mut self, announce: bool) -> u64 {
        self.reporting = false;
        self.announce = announce;
        self.latest.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_current(&self, ticket: u64) -> bool {
        self.latest.load(Ordering::SeqCst) == ticket
    }
}

/// 后台目录重枚举（刷新列表）的结果，由 `refresh_result` 共享槽递回事件循环。
pub(super) struct RefreshScan {
    /// 发出时的编号：之后又有新的刷新发出，这一份就过期了。
    ticket: u64,
    /// 扫描的目录：合并时眼前这张还得是它里面的文件，否则用户已经去了别处。
    dir: std::path::PathBuf,
    /// 扫描时用的排法：合并时排法变了，这份顺序就不对了（重排要探元数据，界面线程上做不得）。
    order: Order,
    /// 枚举的结果：`Err` 是目录够不着（网络盘断线）——合并时留着旧列表，不换成空的。
    result: std::io::Result<crate::folder::Listing>,
}

impl App {
    /// 列表按拍摄日期排着、而有的文件日期还没读（或读过之后文件变了）：到后台去读，读完重排（见 [`App::on_dates`]）。
    /// 换了列表、换了排法、列表里多了文件之后都该调一下；每调一次，之前还没读完的一轮就作废。
    /// `announce` 是用户刚选了这种排法：读完之后要在信息条里说一声结果。
    pub(super) fn scan_dates(&mut self, announce: bool) {
        let ticket = self.dates.begin(announce);
        let paths = self.list.dates_to_read();
        if paths.is_empty() {
            // 日期都在缓存里，用不着读：刚选的排法，现在就能说有几张没有日期
            if announce {
                self.say_dates_done(false);
            }
            return;
        }
        let latest = Arc::clone(&self.dates.latest);
        let total = paths.len();
        let started = Instant::now();
        let work = move |out: &Emitter| {
            // 几个线程同时读完文件，进度只由抢到的那一个来报
            let last_report = AtomicU64::new(0);
            let report = |done: usize| {
                let now = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let last = last_report.load(Ordering::Relaxed);
                if now < REPORT_AFTER_MS || now < last.saturating_add(REPORT_EVERY_MS) {
                    return;
                }
                if last_report
                    .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
                {
                    out.send(Finished::DatesProgress {
                        ticket,
                        done,
                        total,
                    });
                }
            };
            read_dates(&paths, || latest.load(Ordering::SeqCst) == ticket, report);
            out.send(Finished::Dates { ticket });
        };
        // 只读的活：退出程序时不必等它
        if let Err(why) = self.jobs.spawn_detached_streaming("pikna-dates", work) {
            self.flash(
                tr_fmt!("没法去读拍摄日期：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            );
        }
    }

    /// 磁盘上多了、少了文件：把列表重新列一遍（当前项不变）；按拍摄日期排着的话，新来的文件的日期到后台去读。
    ///
    /// 重枚举（`scan_folder`：读目录、按修改时间/大小排还要逐个探元数据）在后台线程做——
    /// 本地盘上毫秒级的事，网络盘断线时一次 `read_dir` 就是二十几秒的 SMB 超时，在界面
    /// 线程做就是窗口冻结（Issue #71）。结果由 `finish_refresh_scan` 在事件循环里收下来合并。
    /// 缩略图核对不依赖枚举结果，照旧的时机先办。
    pub(super) fn refresh_list(&mut self) {
        // 磁盘上动过文件（存回、转换出新图……）：缩略图条上的缩略图下次要用时重新核对
        self.thumbs.touch();
        // 只有普通文件构成的列表才有目录可重列：压缩包里、粘贴来的图不受磁盘枚举影响
        let Some(Source::File(cur)) = self.list.current().cloned() else {
            return;
        };
        let dir = cur
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        self.refresh_ticket += 1;
        let ticket = self.refresh_ticket;
        let order = self.list.order();
        let slot = self.refresh_result.clone();
        let proxy = self.proxy.clone();
        // 线程起不来（内存枯竭）就静默：刷新本是顺手的事，触发它的动作自己有提示
        let _ = std::thread::Builder::new()
            .name("pikna-refresh".into())
            .spawn(move || {
                let result = crate::folder::scan_folder(&dir, order);
                if let Ok(mut guard) = slot.lock() {
                    // 只盖掉编号更老的：两轮扫描几乎同时完成时，后到的那轮旧扫描
                    // 不该把新结果顶掉（顶掉了，事件循环读到旧的只能丢，这次刷新就丢了）
                    if guard.as_ref().is_none_or(|s| ticket > s.ticket) {
                        *guard = Some(RefreshScan {
                            ticket,
                            dir,
                            order,
                            result,
                        });
                    }
                }
                let _ = proxy.send_event(crate::app::UserEvent::ListRefreshed);
            });
    }

    /// 后台重枚举的结果回来了：编号对得上、眼前还是同一个文件夹、排法也没变过，才合并——
    /// 用户已经去了别处（或换了排法，排出来的顺序就不是这一份了），这次刷新就算过期，整个丢掉。
    /// 枚举失败的（网络盘扫描中途断线）也丢掉：留着旧列表，不把“够不着”当成“文件夹空了”。
    pub(super) fn finish_refresh_scan(&mut self) {
        let scan = self
            .refresh_result
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        let Some(scan) = scan else {
            return;
        };
        if scan.ticket != self.refresh_ticket {
            return;
        }
        // 眼前这张还是扫描的那个文件夹里的普通文件吗？不是（去了别处、打开了压缩包）就过期
        let Some(Source::File(cur)) = self.list.current().cloned() else {
            return;
        };
        let cur_dir = cur
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."));
        if cur_dir != scan.dir || self.list.order() != scan.order {
            return;
        }
        let Ok(listing) = scan.result else {
            return;
        };
        self.list = FileList::from_scanned(listing, &cur, scan.order);
        self.scan_dates(false);
        // 画廊开着：文件多了或少了，游标凭文件找回它原来那一张
        self.gallery_resync();
        // 前后相邻的可能换了（新存的图、还原的图进了列表）：按新邻居重新预备
        self.preload();
    }

    /// 后台读拍摄日期的进展：信息条里说读到哪了。编号对不上的（这一轮已经作废）直接丢掉。
    pub(super) fn on_dates_progress(&mut self, ticket: u64, done: usize, total: usize) {
        if !self.dates.is_current(ticket) {
            return;
        }
        self.dates.reporting = true;
        self.flash(
            tr_fmt!("正在读拍摄日期… {done}/{total}", done = done, total = total),
            Tone::Normal,
            Some(READING_FLASH),
        );
    }

    /// 这一轮日期都读好了：按它们把列表重排一次，当前这张不动。
    /// 平时无声无息；读得久（报过进度，信息条上的进度要换掉），或者是用户刚选的排法而有文件没有日期，
    /// 才在信息条里说一声。
    pub(super) fn on_dates(&mut self, ticket: u64) {
        if !self.dates.is_current(ticket) {
            return;
        }
        let was_reporting = std::mem::take(&mut self.dates.reporting);
        let announce = std::mem::take(&mut self.dates.announce);
        self.list.resort(self.list.order());
        self.reordered();
        if announce || was_reporting {
            // 报过进度的，没有要说的也得把“正在读…”换掉
            self.say_dates_done(was_reporting);
        }
        self.request_redraw();
    }

    /// 在信息条里说一声排好了：排法，以及有几张没有拍摄日期；没有这样的文件、`always` 又是假，就不说。
    fn say_dates_done(&mut self, always: bool) {
        let undated = self.list.undated();
        if undated == 0 && !always {
            return;
        }
        let order = self.list.order().describe();
        let text = if undated > 0 {
            trn!(
                undated,
                "{order} · {undated} 张没有拍摄日期，排在最后",
                order = order,
                undated = undated
            )
        } else {
            order.to_owned()
        };
        self.flash(text, Tone::Normal, Some(DATES_FLASH));
    }
}
