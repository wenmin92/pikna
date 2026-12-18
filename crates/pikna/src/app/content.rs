//! 当前显示的内容：图像、错误与占位的呈现，翻页、预读与后台解码结果的接收。

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use pikna_raster::Quality;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;

use super::{
    open_failed_title, reload, App, Pending, ToastKind, CATCH_UP_LIMIT, DONE_FLASH, EMPTY_WIN,
    LOADING_HINT_DELAY,
};
use crate::cache::Slot;
use crate::folder::FileList;
use crate::i18n::{tr, tr_fmt};
use crate::loader::Done;
use crate::memory;
use crate::picture::Picture;
use crate::platform;
use crate::source::Source;
use crate::ui::overlay::Tone;
use crate::view::{self, OpenZoom, Rect, View};

/// “新窗口”开出来的窗口，相对第一个窗口的位置往右下错开多少（100% 缩放下的像素数）。
const CASCADE_SHIFT: f64 = 36.0;

/// 后台列目录跑完的结果（见 [`App::open_listed`]）。
pub(super) struct OpenOutcome {
    /// 发出时的打开编号：只采纳还对得上的。
    pub ticket: u64,
    pub path: PathBuf,
    pub arrival: Option<(String, bool)>,
    pub result: Result<FileList, OpenError>,
}

#[derive(Debug)]
pub(super) enum OpenError {
    /// 真的不存在（`NotFound`）：在最近打开里的条目该摘掉了。
    Gone,
    /// 存在（或够不着）但打不开：原因已经组织好。够不着不归进 Gone——
    /// 网络盘只是暂时够不着时文件还在，不该把它从最近打开里摘掉。
    Failed(String),
}

/// Whether the error is a positive "the file is not there" answer — the only verdict
/// that may trim a recent-files entry. On Windows that means ERROR_FILE_NOT_FOUND or
/// ERROR_PATH_NOT_FOUND: the disk or the server itself answered. Network-level codes
/// (ERROR_BAD_NETPATH 53, ERROR_NETWORK_UNREACHABLE 1231, …) mean the server could
/// not even be asked — yet std maps some of them to `ErrorKind::NotFound` all the
/// same, so a kind-based check would trim entries whose files are only temporarily
/// unreachable (Issue #63). On unix ENOENT already is the positive answer:
/// unreachable network filesystems fail with EIO/ETIMEDOUT-like errors instead.
#[cfg(windows)]
fn gone(e: &std::io::Error) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    matches!(
        e.raw_os_error().map(|code| code as u32),
        Some(ERROR_FILE_NOT_FOUND) | Some(ERROR_PATH_NOT_FOUND)
    )
}

/// See the Windows half: unix classifies purely by kind.
#[cfg(not(windows))]
fn gone(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound
}

/// 后台线程里的一次打开探测：先问 metadata（够不着的网络盘在这里吃超时——
/// 在后台吃不冻界面），真的不存在是 Gone；其余打不开按 FileList 的原因说。
fn open_probe(path: &Path, sort: crate::folder::Order) -> Result<FileList, OpenError> {
    match std::fs::metadata(path) {
        Err(e) if gone(&e) => Err(OpenError::Gone),
        Err(e) => Err(OpenError::Failed(crate::i18n::reason::io_error(&e))),
        Ok(_) => FileList::open(path, sort).map_err(OpenError::Failed),
    }
}

impl App {
    pub(super) fn title(&self) -> String {
        if let Some((title, why)) = &self.error {
            return format!("pikna - {title}: {why}");
        }
        match self.list.current() {
            Some(src) => {
                let info = self
                    .pic
                    .as_ref()
                    .map(|pic| format!(" [{}]", pic.info))
                    .unwrap_or_default();
                format!(
                    "{} ({}/{}){info} - pikna",
                    src.label(),
                    self.list.position() + 1,
                    self.list.len()
                )
            }
            None => "pikna".into(),
        }
    }

    /// 第一次有东西可看时才显示窗口。
    pub(super) fn reveal(&mut self) {
        if self.visible {
            return;
        }
        if let Some(w) = &self.window {
            self.visible = true;
            w.set_visible(true);
            w.focus_window();
        }
    }

    /// 为当前内容计算窗口大小与位置（保持现有窗口中心），并重置视图。
    pub(super) fn layout_for_picture(&mut self, wa: Rect) -> ((u32, u32), (i32, i32)) {
        let kept = self.kept_zoom();
        // 窗口随图：窗口 = 图 + 给工具栏、状态栏与参数面板留的边（编辑视图才有），图只在剩下的那一块里摆
        let (ins, min) = (self.insets(), self.frame_min());
        let room = (wa.w - ins.horizontal(), wa.h - ins.vertical());
        let (img, zoom) = match &self.pic {
            Some(p) => (
                p.size(),
                view::opening_zoom(self.open_zoom, p.size(), room, kept),
            ),
            None => (EMPTY_WIN, 1.0),
        };
        let w = (img.0 * zoom + ins.horizontal())
            .round()
            .max(min.0)
            .min(wa.w);
        let h = (img.1 * zoom + ins.vertical()).round().max(min.1).min(wa.h);
        let (cx, cy) = match self
            .window
            .as_ref()
            .filter(|_| self.visible)
            .and_then(|win| win.outer_position().ok().map(|p| (p, win.inner_size())))
        {
            Some((p, s)) => (
                p.x as f64 + s.width as f64 / 2.0,
                p.y as f64 + s.height as f64 / 2.0,
            ),
            // 还没显示出来：摆在工作区正中；“新窗口”开出来的往右下错开一点，才看得出是另一个
            None => {
                let shift = if self.cascade {
                    CASCADE_SHIFT * self.scale
                } else {
                    0.0
                };
                (wa.x + wa.w / 2.0 + shift, wa.y + wa.h / 2.0 + shift)
            }
        };
        let x = (cx - w / 2.0).clamp(wa.x, (wa.x + wa.w - w).max(wa.x));
        let y = (cy - h / 2.0).clamp(wa.y, (wa.y + wa.h - h).max(wa.y));
        self.view = View::at_open_in(self.open_zoom, img, ins.area((w, h)), zoom);
        // 沿用上一张的缩放时，这个缩放仍算手动调出来的：再下一张也接着沿用
        self.view_pristine = kept.is_none();
        self.laid_frame = self.frame();
        ((w as u32, h as u32), (x.round() as i32, y.round() as i32))
    }

    /// “沿用上一张的缩放”（`view.open_zoom = "keep"`）时，上一张手动调出来的缩放；
    /// 别的方式、或者从没缩放过，就是 `None`。
    pub(super) fn kept_zoom(&self) -> Option<f64> {
        (self.open_zoom == OpenZoom::Keep && !self.view_pristine && self.pic.is_some())
            .then_some(self.view.zoom)
    }

    /// 按当前内容重新排布窗口（全屏时只重新适应视图）。
    /// 画廊开着时不排：窗口归它管（撑大了的窗口里排着缩略图墙），画面也看不见。这时换了图
    /// （删掉了眼前这张、开画廊时图才载完）窗口都不动，等画廊关了再按现在的图排（见 [`App::close_gallery`]）。
    pub(super) fn relayout(&mut self) {
        let Some(win) = self.window.clone() else {
            return;
        };
        if self.gallery.is_some() {
            return;
        }
        if self.fullscreen {
            // 全屏时窗口大小固定，只重新适应视图
            self.refit_to_window();
            return;
        }
        let wa = platform::work_area(win.current_monitor());
        let ((w, h), (x, y)) = self.layout_for_picture(wa);
        // 编辑视图里窗口不能小过工具栏的按钮与参数面板要的大小
        self.apply_min_size();
        let _ = win.request_inner_size(PhysicalSize::new(w, h));
        win.set_outer_position(PhysicalPosition::new(x, y));
    }

    /// 显示一张已解码的图像：排布窗口、重置视图、立即以高质量重绘。
    pub(super) fn present(&mut self, src: &Source, pic: Arc<Picture>) {
        self.error = None;
        self.frame = 0;
        self.anim_paused = false;
        // 重新载入出来的图和原来一样大：窗口与视图都不动
        let kept = reload::reusable(self.keep_view.take(), src, pic.size());
        self.pic = Some(pic);
        // 只看着某个通道翻到这张图：它没有的通道（透明度）就退回彩色
        self.channel_fit();
        self.restart_animation();
        self.shown = Some(src.clone());
        self.forget_edits();
        match kept {
            Some(view) => {
                self.view = view;
                // 重新载入关掉了钉在编辑视图右边的参数面板：那一列还给画面
                self.sync_frame();
            }
            None => self.relayout(),
        }
        self.quality = Quality::Good;
        self.hq_at = None;
        self.toast(ToastKind::Info);
        self.announce_arrival();
        self.finish_present();
        self.preload();
    }

    /// 当前列表项打不开：窗口里显示原因。
    pub(super) fn present_error(&mut self, src: &Source, why: &str) {
        self.fail(tr_fmt!("无法打开 {}", src.label()), why.to_owned());
    }

    /// 窗口里显示一条错误，不再显示图像。窗口已经在屏幕上就保持大小不变。
    pub(super) fn fail(&mut self, title: String, why: String) {
        self.pic = None;
        self.shown = None;
        self.keep_view = None;
        self.anim_at = None;
        self.frame = 0;
        self.toast = None;
        self.arrival = None;
        self.forget_edits();
        self.error = Some((title, why));
        if !self.visible {
            self.relayout();
        }
        self.finish_present();
        self.preload();
    }

    pub(super) fn finish_present(&mut self) {
        if let Some(win) = &self.window {
            win.set_title(&self.title());
        }
        // 先画好再显示，首次显示时才不会闪一下空白窗口
        self.redraw();
        self.reveal();
        // 幻灯片从这一张真正显示出来才开始计时（还在等后台解码时不算）
        if self.wanted.is_none() {
            self.slideshow_shown();
        }
    }

    /// 列表里没有文件（没有命令行参数）：显示欢迎说明。
    pub(super) fn show_empty(&mut self) {
        self.wanted = None;
        self.waiting_since = None;
        self.pic = None;
        self.shown = None;
        self.keep_view = None;
        self.error = None;
        self.forget_edits();
        self.relayout();
        self.finish_present();
    }

    /// 显示当前列表项：缓存里有就直接显示，否则交给后台解码。
    pub(super) fn show_current(&mut self) {
        let Some(src) = self.list.current().cloned() else {
            self.show_empty();
            return;
        };
        // Serve first, check later (#73): the hit goes on screen without a validating stat —
        // on a network drive down that stat is one SMB timeout per flip, and its failure
        // would wrongfully kill the entry. Freshness is validated in the background.
        match self.cache.unvalidated(&src) {
            Some((Slot::Ready(pic), stamp)) => {
                self.validate_freshness(&src, stamp);
                self.stop_waiting();
                self.present(&src, pic);
            }
            Some((Slot::Failed(why), stamp)) => {
                self.validate_freshness(&src, stamp);
                self.stop_waiting();
                self.present_error(&src, &why);
            }
            None => {
                self.wanted = Some(src.clone());
                self.waiting_since = Some(Instant::now());
                self.loading_shown = false;
                self.slideshow_waiting();
                self.loader.request(&src);
                // 旧的预读已经过时；等当前图出来再安排新的，别和它抢 CPU
                self.loader.set_background(&[]);
            }
        }
    }

    pub(super) fn stop_waiting(&mut self) {
        self.wanted = None;
        self.waiting_since = None;
        self.loading_shown = false;
    }

    /// 把前后相邻的图（文档还有下一页）排进后台预读队列（已缓存的、太大的文件不排）。
    pub(super) fn preload(&mut self) {
        // 用户关了预读：只管眼前这一张（后台队列清空，已排的也不再解）
        if !self.preload {
            self.loader.set_background(&[]);
            return;
        }
        // 并排对比开着：不翻页，没有相邻的图可预读，后台队列是对比态还在等的那些
        if let Some(missing) = self.sideby_preload() {
            self.loader.set_background(&missing);
            return;
        }
        // 读文档是一页一页往下翻，下一页排在最前
        let mut queue: Vec<Source> = self.page_ahead().into_iter().collect();
        if self.list.len() < 2 && queue.is_empty() {
            return;
        }
        if self.list.len() >= 2 {
            let dir = self.nav_dir;
            for delta in [dir, -dir] {
                // 头尾不绕圈时，那一头没有下一张
                if !self.wrap && !self.list.reaches(delta) {
                    continue;
                }
                let Some(src) = self.list.peek(delta).cloned() else {
                    continue;
                };
                let big = self
                    .list
                    .preload_len(&src)
                    .is_none_or(|n| n > self.preload_max);
                if big || queue.contains(&src) || Some(&src) == self.shown.as_ref() {
                    continue;
                }
                if !self.cache.peek(&src) {
                    queue.push(src);
                }
            }
        }
        self.loader.set_background(&queue);
    }

    pub(super) fn on_done(&mut self, done: Done) {
        // 对比态在等的图：成功的由 prepare 落格，没成的记下原因（内存不足也在内，见 sideby）。
        // 先喂：`done.result` 下面就挪进缓存槽了
        self.sideby_feed(&done);
        let slot = match done.result {
            Ok(pic) => Slot::Ready(Arc::new(pic)),
            Err(why) => Slot::Failed(why),
        };
        // 内存不足只和当时的内存有关，不记进缓存：腾出内存之后再翻到这张，应当重新试一次
        if !matches!(&slot, Slot::Failed(why) if memory::is_shortage(why)) {
            let current = self.list.current().cloned();
            // 眼前的若是文档的第 2 页起，它在缓存里另有一项，也不能被淘汰
            let shown = self.shown_page();
            let mut pinned: Vec<&Source> = [current.as_ref(), shown.as_ref()]
                .into_iter()
                .flatten()
                .collect();
            // 并排对比在用的几张也钉着：淘汰出去了格子就空了（克隆到局部，同 current/shown 的手法）
            let sidebys = self.sideby_pinned();
            pinned.extend(sidebys.iter());
            self.cache
                .put(done.src.clone(), done.stamp, slot.clone(), &pinned);
        }
        if self.wanted.as_ref() == Some(&done.src) {
            self.stop_waiting();
            match (slot, done.src.page_index()) {
                // 文档的某一页：列表、标题认的是文档本身
                (Slot::Ready(pic), _) => self.present(done.src.document(), pic),
                (Slot::Failed(why), 0) => self.present_error(&done.src, &why),
                // 翻到的那一页渲不出来：文档本身是好的，旧的一页留着，只说明这一页的原因
                (Slot::Failed(why), page) => self.flash_page_failed(page, &why),
            }
            // 命令行要求一开始就开画廊：等的这张图显示出来（或打不开）了，现在开
            self.open_gallery_when_ready();
        }
    }

    pub(super) fn drain_loader(&mut self) {
        for done in self.loader.poll() {
            self.on_done(done);
        }
    }

    /// 打开图像文件、文件夹或压缩包。文件夹与压缩包打不开时列表保持原样，窗口里说明原因。
    /// （有未保存的修改时要先问用户，见 `attempt`；这里是问过之后真正去做。）
    pub(super) fn open_now(&mut self, path: &Path) {
        self.open_listed(path, None);
    }

    /// `open_now`，另带一句“到了哪里”（见 [`App::open_folder_now`]），第一张图显示出来时说。
    ///
    /// 列目录（`FileList::open`：is_dir 探测、目录枚举、压缩包目录）在后台线程做——
    /// 本地固态盘上这一切都是亚毫秒，但够不着的网络盘一个探测就是二十几秒，
    /// 在界面线程做就是窗口冻结（Issue #63）。界面先亮“正在打开…”，结果由
    /// `finish_open_listed` 在事件循环里收下；再点别的打开会顶掉这一次。
    pub(super) fn open_listed(&mut self, path: &Path, arrival: Option<(String, bool)>) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.open_ticket += 1;
        let ticket = self.open_ticket;
        let slot = self.open_result.clone();
        let proxy = self.proxy.clone();
        let sort = self.settings.state.sort;
        let probe_path = path.clone();
        let spawned = thread::Builder::new()
            .name("pikna-open".into())
            .spawn(move || {
                let result = open_probe(&probe_path, sort);
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(OpenOutcome {
                        ticket,
                        path: probe_path,
                        arrival,
                        result,
                    });
                }
                let _ = proxy.send_event(crate::app::UserEvent::FileListed);
            });
        if let Err(why) = spawned {
            // 线程都起不来（内存枯竭）：没有后台可等了，直接说清楚
            self.stop_waiting();
            self.fail(open_failed_title(&path), why.to_string());
            return;
        }
        // 过渡态：眼前的图原样留着（换新图一贯如此），信息条说在打开什么
        let text = tr_fmt!("正在打开 {name}…", name = crate::source::file_name(&path));
        self.flash(text.clone(), Tone::Normal, None);
        self.opening_flash = Some(text);
        // 载入提示的计时从这里起算：启动时的打开还在路上、窗口还藏着时，过了宽限期
        // on_loading_slow 会把说着“正在打开…”的占位窗口亮出来，别让用户对着空气等
        // （Issue #71）。窗口已经亮着的途中打开，这一手只是多一次无害的重绘。
        self.waiting_since = Some(Instant::now());
        self.loading_shown = false;
    }

    /// 后台列目录的结果回来了：编号对得上才采用——之后的打开已经把它顶掉了就整个丢掉。
    pub(super) fn finish_open_listed(&mut self) {
        let outcome = self
            .open_result
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        let Some(outcome) = outcome else {
            return;
        };
        if outcome.ticket != self.open_ticket {
            return;
        }
        // “正在打开…”该收了——除非中途有别的提示把它换掉了
        if self
            .opening_flash
            .as_ref()
            .is_some_and(|opening| self.flash.as_ref().is_some_and(|f| &f.text == opening))
        {
            self.flash = None;
        }
        self.opening_flash = None;
        match outcome.result {
            Ok(list) => {
                // 并排对比对着的是原来那几张：开了别的文件夹（拖进来的、命令行来的），
                // 钉着的图还在但“刚打开的东西”永远被盖在下面看不见，对比到这里就散了
                //（画廊不一样：它跟着文件夹走，新文件夹的内容直接换进去，看得见）
                self.sideby = None;
                self.list = list;
                // 用户点名要的才记进“最近打开”；翻到相邻文件夹是顺着走的，不算
                if outcome.arrival.is_none() {
                    self.remember_opened(&outcome.path);
                }
                self.arrival = outcome.arrival;
                // 启动点名的路径落定：起始参数现在照办——放幻灯片要看列表有没有内容，
                // 全屏要赶在第一次显示之前，才不会有窗口先小后大的闪变
                self.apply_startup_flags();
                self.show_current();
                // 按拍摄日期排着的话，这个文件夹里还没读的日期到后台去读
                self.scan_dates(false);
            }
            Err(OpenError::Gone) => {
                self.arrival = None;
                self.stop_waiting();
                // 真的不存在：在最近打开里就摘掉（够不着不算——网络回来它还在，见 `open_probe`）
                let name = outcome.path.to_string_lossy().into_owned();
                // 只亮提示条不说面板的收法，是以屏幕上还有东西看为前提的（途中打开：
                // 眼前的图还在）。启动时的打开落空时屏幕上什么都没有，窗口还藏着——
                // 得把原因用面板亮出来，不然用户对着空气（Issue #71）
                let something_on_screen = self.pic.is_some() || self.error.is_some();
                if self.settings.state.forget_file(&name) && something_on_screen {
                    self.settings.save_state();
                    self.welcome_recent_changed();
                    self.flash(
                        tr_fmt!(
                            "找不到 {name}，已从最近打开里去掉",
                            name = super::welcome::short_name(&name)
                        ),
                        Tone::Error,
                        Some(super::FAILED_FLASH),
                    );
                } else {
                    self.fail(open_failed_title(&outcome.path), tr("文件不存在").into());
                }
            }
            Err(OpenError::Failed(why)) => {
                self.arrival = None;
                // 之前请求的图就算解完了也不该顶掉这条说明
                self.stop_waiting();
                self.fail(open_failed_title(&outcome.path), why);
            }
        }
        // 打不开时起始参数也照办（全屏的错误面板与同步列目录的时代一致）；
        // 成功分支里已经办过的，到这里是空操作
        self.apply_startup_flags();
    }

    /// 翻页的入口：只有一张图时什么也不做；否则（必要时先问过用户）再真正翻。
    pub(super) fn step_file(&mut self, el: &ActiveEventLoop, delta: isize) {
        if self.list.len() < 2 {
            return;
        }
        self.attempt(el, Pending::Step(delta));
    }

    /// 直接转到翻页顺序里的第 `index` 项（从 0 数起；文件列表面板选定的）。已经在那一张、
    /// 或列表在这之间变短了就什么也不做；有未保存的修改时和翻页一样先问用户。
    pub(super) fn goto_file(&mut self, el: &ActiveEventLoop, index: usize) {
        if index >= self.list.len() || index == self.list.position() {
            return;
        }
        // 相对当前位置走过去：翻页走的是同一条路（问过用户之后再换图、预读照常跟着方向走）
        let delta = index as isize - self.list.position() as isize;
        self.attempt(el, Pending::Step(delta));
    }

    /// 翻页。配置里关了“翻到头后接着翻”，到了头尾就停在原地并说一声。
    pub(super) fn step_now(&mut self, delta: isize) {
        if !self.wrap && !self.list.reaches(delta) && self.list.len() >= 2 {
            let text = if delta > 0 {
                tr("已经是最后一张")
            } else {
                tr("已经是第一张")
            };
            self.flash(text.into(), Tone::Normal, Some(DONE_FLASH));
            return;
        }
        self.step_through(delta);
    }

    /// 翻页，不管首尾（幻灯片循环播放要靠它绕回第一张）。
    pub(super) fn step_through(&mut self, delta: isize) {
        if self.list.len() < 2 {
            return;
        }
        self.nav_dir = delta.signum();
        self.list.step(delta);
        self.show_current();
    }

    /// 动画切到下一帧并安排再下一帧。
    pub(super) fn advance_frame(&mut self, now: Instant) {
        let Some(pic) = self.pic.clone().filter(|p| p.animated()) else {
            self.anim_at = None;
            return;
        };
        self.frame = (self.frame + 1) % pic.frames.len();
        let delay = pic.frames[self.frame].delay;
        // 以计划时刻而非当前时刻累加，绘制耗时才不会让动画越播越慢；
        // 落后太多（例如系统挂起过）则重新对齐，避免连续补帧。
        let planned = self.anim_at.unwrap_or(now) + delay;
        self.anim_at = Some(if planned + CATCH_UP_LIMIT < now {
            now + delay
        } else {
            planned
        });
        // 最小化时不必绘制，帧序号照常推进
        let hidden = self
            .window
            .as_ref()
            .is_some_and(|w| w.is_minimized() == Some(true));
        if !hidden {
            self.redraw();
        }
    }

    /// 解码迟迟没好：窗口还没显示就先亮出占位窗口，已经显示就重绘出“正在载入”。
    pub(super) fn on_loading_slow(&mut self) {
        self.loading_shown = true;
        if self.visible {
            self.request_redraw();
        } else {
            self.relayout();
            self.finish_present();
        }
    }

    /// 载入提示的触发时刻；已触发或没在等待则为 `None`。
    pub(super) fn loading_due(&self) -> Option<Instant> {
        self.waiting_since
            .filter(|_| !self.loading_shown)
            .map(|t| t + LOADING_HINT_DELAY)
    }
}
