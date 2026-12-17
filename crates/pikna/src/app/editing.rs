//! 编辑：旋转、翻转这类操作在后台做，做完换上新图；撤销/重做；
//! 有未保存的修改时，离开这张图之前先问一声。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pikna_raster::Quality;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::edit::EditOp;
use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::jobs::Finished;
use crate::memory;
use crate::picture::Picture;
use crate::source::Source;
use crate::ui::overlay::Tone;

/// 上一步还没做完时最多再排几步。
const MAX_QUEUED: usize = 8;
/// 编辑超过这个时间还没好，就在信息条里说一声“正在处理”。
const BUSY_HINT_DELAY: Duration = Duration::from_millis(250);
const BUSY_TEXT: Msg = n_("正在处理…");

/// 被“有未保存的修改”拦下、等用户拿主意的动作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pending {
    /// 翻页（相对当前位置）。
    Step(isize),
    /// 文档（PDF、AI）翻页：眼前这份文档里进退若干页。
    Page(isize),
    First,
    Last,
    Open(PathBuf),
    /// 跳到同级的另一个文件夹（或压缩包）：同 `Open`，打开之后还要在信息条里说一声到了哪里
    /// （`wrapped` 是从另一头绕过来的，见 [`App::hop_folder`]）。
    Folder {
        path: PathBuf,
        wrapped: bool,
    },
    /// 显示从剪贴板粘贴来的图（来源是 [`Source::Pasted`]）。
    Paste(Source),
    /// 重新载入眼前这一张（见 [`App::reload_now`]）。
    Reload,
    Exit,
}

/// 盖在画面上、拦住其他操作的提问。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Modal {
    /// 有未保存的修改：保存、放弃，还是取消。
    Unsaved(Pending),
    /// 检查更新找到了新版本（版本标签）：回车去它的下载页，Esc 知道了。
    UpdateNewer(String),
    /// 检查更新没查成（组织好的原因）：回车去发布页自己看，Esc 知道了。
    UpdateFailed(String),
}

impl App {
    /// 后台正在做编辑。
    pub(super) fn editing(&self) -> bool {
        self.edit_busy.is_some()
    }

    /// 有没有还没存盘的修改（包括还在后台做的）。
    pub(super) fn has_unsaved(&self) -> bool {
        self.pic.is_some() && (self.history.dirty() || self.editing())
    }

    /// 换了一张图（或没有图了）：历史、排队的编辑、提问、打开着的工具面板都作废。
    pub(super) fn forget_edits(&mut self) {
        self.history.reset();
        self.abandon_edit();
        // 面板关了，窗口不在这里重排：接着要按新图排一遍（见 `relayout`）
        self.close_tool_in_place();
        self.compare_for_new_picture();
        self.modal = None;
        self.after_save = None;
    }

    /// 上一步编辑还在后台做，现在不能开始需要原图的操作。
    pub(super) fn flash_busy(&mut self) {
        self.flash(
            tr("正在处理，请稍候").into(),
            Tone::Normal,
            Some(DONE_FLASH),
        );
    }

    /// 不要后台那一步编辑的结果了：排着的编辑作废，“正在处理…”收起来。
    /// 后台还在算的那一步回来时编号对不上，会被丢掉。
    fn abandon_edit(&mut self) {
        self.edit_queue.clear();
        self.edit_busy = None;
        self.busy_hinted = false;
        if self.flash_is_busy_hint() {
            self.flash = None;
        }
    }

    /// 对当前图做一步编辑：在后台做，做完换上新图。上一步没做完就排队。
    pub(super) fn edit(&mut self, op: EditOp) {
        if self.pic.is_none() {
            return;
        }
        if self.editing() {
            if self.edit_queue.len() < MAX_QUEUED {
                self.edit_queue.push_back(op);
            }
            return;
        }
        self.start_edit(op);
    }

    fn start_edit(&mut self, op: EditOp) {
        let Some(base) = self.pic.clone() else {
            self.edit_queue.clear();
            return;
        };
        self.edit_ticket += 1;
        let ticket = self.edit_ticket;
        let job = move || Finished::Edited {
            ticket,
            // 内存不够的话不动手（申请失败整个程序就没了，没存的修改也跟着丢）。
            // 处理出了岔子（panic）也要交回一个失败的结果，否则界面会一直停在“正在处理”
            result: memory::ensure(op.memory_needed(&base), tr("这一步编辑"))
                .and_then(|()| guard::run(tr("处理"), || op.apply_to(&base))),
            base,
            op,
        };
        match self.jobs.spawn("pikna-edit", job) {
            Ok(()) => {
                self.edit_busy = Some(Instant::now());
                self.busy_hinted = false;
            }
            Err(e) => {
                self.edit_queue.clear();
                self.flash(
                    tr_fmt!("无法编辑：{e}", e = e),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
            }
        }
    }

    /// 编辑作业回来了。
    pub(super) fn on_edited(
        &mut self,
        ticket: u64,
        base: Arc<Picture>,
        op: EditOp,
        result: Result<Picture, String>,
    ) {
        // 已经放弃了（放弃修改、翻页了）：结果作废，状态早已清掉
        let current = self.editing()
            && ticket == self.edit_ticket
            && self.pic.as_ref().is_some_and(|p| Arc::ptr_eq(p, &base));
        if !current {
            return;
        }
        self.edit_busy = None;
        self.busy_hinted = false;
        match result {
            Ok(new) => {
                self.history.push(base);
                self.commit_picture(Arc::new(new));
                if self.edit_queue.is_empty() {
                    self.flash(op.done_text(), Tone::Normal, Some(DONE_FLASH));
                }
            }
            Err(why) => {
                self.edit_queue.clear();
                self.flash(
                    tr_fmt!("编辑失败：{why}", why = why),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
                return;
            }
        }
        if let Some(next) = self.edit_queue.pop_front() {
            self.start_edit(next);
        } else if self.flash_is_busy_hint() {
            self.flash = None;
        }
    }

    /// 信息条上留着的还是“正在处理…”。
    fn flash_is_busy_hint(&self) -> bool {
        self.flash
            .as_ref()
            .is_some_and(|f| f.text == BUSY_TEXT.tr())
    }

    /// “正在处理…”提示该出现的时刻；已经出现过或没在处理则为 `None`。
    pub(super) fn busy_due(&self) -> Option<Instant> {
        self.edit_busy
            .filter(|_| !self.busy_hinted)
            .map(|t| t + BUSY_HINT_DELAY)
    }

    /// 处理太久了：告诉用户还在做。
    pub(super) fn on_busy_slow(&mut self) {
        self.busy_hinted = true;
        self.flash(BUSY_TEXT.tr().into(), Tone::Normal, None);
    }

    /// 换上编辑/撤销/重做得到的图。尺寸变了就重新排布窗口，没变就保持视图不动。
    fn commit_picture(&mut self, pic: Arc<Picture>) {
        let same_size = self
            .pic
            .as_ref()
            .is_some_and(|old| old.size() == pic.size());
        self.frame = self.frame.min(pic.frames.len() - 1);
        self.pic = Some(pic);
        self.restart_animation();
        if !same_size {
            self.relayout();
        }
        self.quality = Quality::Good;
        self.hq_at = None;
        self.finish_present();
    }

    /// 撤销分两步看：画廊开着时对的是文件——撤销最近一批删除；看图界面先撤销图像的编辑，
    /// 没有可撤的编辑了，才轮到撤销删除（删除的是文件，不是图）。
    /// 一个也没有时和原来一样什么都不做。
    pub(super) fn undo(&mut self) {
        if self.editing() {
            self.flash_busy();
            return;
        }
        if self.gallery.is_some() {
            self.undo_delete();
            return;
        }
        let mut undone = false;
        if let Some(cur) = self.pic.clone() {
            if let Some(prev) = self.history.undo(cur) {
                self.commit_picture(prev);
                self.flash(tr("已撤销").into(), Tone::Normal, Some(DONE_FLASH));
                undone = true;
            }
        }
        if !undone {
            self.undo_delete();
        }
    }

    pub(super) fn redo(&mut self) {
        if self.editing() {
            self.flash_busy();
            return;
        }
        let Some(cur) = self.pic.clone() else { return };
        if let Some(next) = self.history.redo(cur) {
            self.commit_picture(next);
            self.flash(tr("已重做").into(), Tone::Normal, Some(DONE_FLASH));
        }
    }

    /// 要做的事会离开当前图：有未保存的修改就先问用户，没有就直接做。
    pub(super) fn attempt(&mut self, el: &ActiveEventLoop, what: Pending) {
        // 要换图、换文件夹或退出了：画廊盖着画面，先收起来，后面的提示与提问才看得见
        self.close_gallery();
        // 批量转换进行中：换图会把转换面板关掉、把整批叫停，不能悄悄做；退出则照常放行
        if self.converting() && what != Pending::Exit {
            self.flash(
                tr("正在批量转换：请等它做完，或先取消").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        if self.has_unsaved() {
            self.modal = Some(Modal::Unsaved(what));
            self.request_redraw();
        } else {
            self.perform(el, what);
        }
    }

    /// 真正去做（已经问过，或没有要问的）。
    pub(super) fn perform(&mut self, el: &ActiveEventLoop, what: Pending) {
        match what {
            Pending::Step(delta) => self.step_now(delta),
            Pending::Page(delta) => self.step_page_now(delta),
            Pending::First => {
                self.nav_dir = 1;
                self.list.first();
                self.show_current();
            }
            Pending::Last => {
                self.nav_dir = -1;
                self.list.last();
                self.show_current();
            }
            Pending::Open(path) => self.open_now(&path),
            Pending::Folder { path, wrapped } => self.open_folder_now(&path, wrapped),
            Pending::Paste(src) => self.open_pasted(src),
            Pending::Reload => self.reload_now(),
            Pending::Exit => {
                // 后台的转换与外部的对话框先叫停：程序退出时要等后台作业收工，不叫停就得等
                // 整批转完、等用户把对话框操作完
                self.cancel_convert();
                self.cancel_dialog();
                // 在做的那几张（保存、转换）收工可能还要几秒：窗口先藏起来，免得挂着一个没反应的窗口
                if let Some(window) = &self.window {
                    window.set_visible(false);
                }
                el.exit();
            }
        }
    }

    /// 提问开着时的按键：S 或回车保存，D 放弃，Esc 或 C 取消。
    pub(super) fn on_modal_key(&mut self, el: &ActiveEventLoop, key: &Key) {
        match self.modal.clone() {
            Some(Modal::Unsaved(what)) => self.unsaved_key(el, key, what),
            Some(Modal::UpdateNewer(tag)) => {
                self.update_modal_key(key, crate::update::tag_page(&tag))
            }
            Some(Modal::UpdateFailed(_)) => {
                self.update_modal_key(key, crate::update::RELEASES_PAGE.to_string())
            }
            None => {}
        }
    }

    fn unsaved_key(&mut self, el: &ActiveEventLoop, key: &Key, what: Pending) {
        match key {
            Key::Named(NamedKey::Escape) => self.dismiss_modal(),
            Key::Named(NamedKey::Enter) => self.modal_save(what),
            Key::Character(c) => match c.as_str() {
                "s" | "S" => self.modal_save(what),
                "d" | "D" | "n" | "N" => {
                    // 放弃：把现状当作“不用存了”，免得之后又被拦；还在算的那一步也不要了
                    self.modal = None;
                    self.history.mark_saved(self.history.current_id());
                    self.abandon_edit();
                    self.perform(el, what);
                }
                "c" | "C" => self.dismiss_modal(),
                _ => {}
            },
            _ => {}
        }
    }

    /// 检查更新的提问只有两个键：回车用浏览器打开说的那一页（联网的是浏览器），Esc 或 C 知道了。
    fn update_modal_key(&mut self, key: &Key, page: String) {
        match key {
            Key::Named(NamedKey::Enter) => {
                self.modal = None;
                if let Err(why) = crate::platform::open_in_browser(&page) {
                    self.flash(why, Tone::Error, Some(FAILED_FLASH));
                }
                self.request_redraw();
            }
            Key::Named(NamedKey::Escape) => self.dismiss_modal(),
            Key::Character(c) if matches!(c.as_str(), "c" | "C") => self.dismiss_modal(),
            _ => {}
        }
    }

    fn dismiss_modal(&mut self) {
        self.modal = None;
        self.request_redraw();
    }

    /// 提问里选“保存”：弹出另存为，存完再继续刚才被拦下的事。
    fn modal_save(&mut self, what: Pending) {
        if self.editing() {
            self.flash(
                tr("正在处理，请稍候再保存").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        self.modal = None;
        // 存完接着做刚才被拦下的事。对话框被取消、保存开始不了时，由 `save_as` 与
        // `finish_save_dialog` 清掉这个安排：回到图像，什么也没发生
        self.after_save = Some(what);
        self.save_as();
        self.request_redraw();
    }
}
