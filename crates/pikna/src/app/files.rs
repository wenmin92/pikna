//! 文件操作：删除当前文件，给当前文件改名，看当前文件的属性。
//!
//! “删除”只是放进回收站，随时找得回来，所以不再多问一句；这和翻看大量照片时随手清理的节奏相配。
//! 回收站放不下时（外接磁盘上没有）绝不悄悄永久删除：说明情况，文件原样留着。
//!
//! 改名不动画面：看到的图、缩放与位置、没保存的修改都原样留着，只有各处记着的名字换成新的。

use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::cache::Slot;
use crate::guard;
use crate::jobs::Finished;
use crate::platform::{self, properties, trash};
use crate::rename;
use crate::source::{self, Source};
use crate::ui::overlay::Tone;

/// 用户语境里的“回收站”：macOS 叫废纸篓。
const TRASH_NAME: &str = if cfg!(target_os = "macos") {
    "废纸篓"
} else {
    "回收站"
};

impl App {
    /// 删除当前文件：放进回收站，从列表里去掉，接着显示相邻的一张（删的是最后一张就退到前一张，
    /// 没有图了就回到欢迎页）。压缩包里的页不能单独删；批量转换正在读这个文件夹时也不删。
    /// 当前图有未保存的修改也不用问：文件都送走了，修改没有地方可存。
    pub(super) fn delete_current(&mut self) {
        let Some(Source::File(path)) = self.list.current().cloned() else {
            return;
        };
        if self.converting() {
            self.flash(
                "正在批量转换：请等它做完，或先取消".into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        let name = source::file_name(&path);
        let owner = self.window.as_deref().map_or(0, platform::native_handle);
        match trash::delete(&path, owner) {
            Ok(()) => {
                let gone = Source::File(path);
                self.cache.remove(&gone);
                self.list.remove_current();
                // 正在等的那张可能就是它：别再等了，按新的当前项重新显示
                self.stop_waiting();
                self.show_current();
                self.flash(
                    format!("已删除 {name}（在{TRASH_NAME}里找得回来）"),
                    Tone::Normal,
                    Some(DONE_FLASH),
                );
            }
            Err(trash::Failure::Unavailable) => self.flash(
                format!("这里放不进{TRASH_NAME}，没有删除 {name}（可以在文件管理器里删）"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
            Err(trash::Failure::Declined) => {
                self.flash(format!("已取消删除 {name}"), Tone::Normal, Some(DONE_FLASH))
            }
            Err(trash::Failure::Failed(why)) => self.flash(
                format!("无法删除 {name}：{why}"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 把当前文件改成 `name`（改名面板已经查过名字合不合规矩）。
    /// 改成了就关掉面板：列表、缓存、图里记的 JPEG 来源都跟上新名字，窗口标题也换掉。
    /// 没改成（名字被占了、文件被别的程序开着……）就把原因写回面板，面板留着让人接着改。
    pub(super) fn rename_current_to(&mut self, name: &str) {
        let Some(Source::File(from)) = self.list.current().cloned() else {
            self.close_tool();
            return;
        };
        let to = match rename::apply(&from, name) {
            Ok(to) => to,
            Err(why) => {
                if let Some(tool) = self.tool.as_mut() {
                    tool.rename_failed(&why);
                }
                return;
            }
        };
        self.close_tool();
        rename::follow(
            &from,
            &to,
            &mut self.list,
            &mut self.cache,
            self.pic.iter().chain(self.history.pictures()),
        );
        let (old, new) = (Source::File(from), Source::File(to));
        if self.shown.as_ref() == Some(&old) {
            self.shown = Some(new.clone());
        }
        // 后台正在为旧名字解码（文档的某一页也算）：交回来也对不上了，按新名字重新要一次
        if let Some(pending) = self.wanted.clone().filter(|w| w.document() == &old) {
            let moved = new.page(pending.page_index());
            self.wanted = Some(moved.clone());
            self.loader.request(&moved);
        }
        // 眼前是“这个文件打不开”的说明：标题里写着旧名字，按新名字重新写
        if self.pic.is_none() {
            if let Some(Slot::Failed(why)) = self.cache.get(&new) {
                self.present_error(&new, &why);
            }
        }
        if let Some(win) = &self.window {
            win.set_title(&self.title());
        }
        // 名字变了，前后相邻的是哪几张也可能跟着变
        self.preload();
        self.flash(format!("已重命名为 {name}"), Tone::Normal, Some(DONE_FLASH));
        self.request_redraw();
    }

    /// 打开系统自带的属性窗口看当前文件（图在压缩包里时看的是压缩包本身）。
    /// 窗口弹出来就是回应，不另外说话；弹不出来（没有文件管理器服务……）才在信息条里说原因。
    pub(super) fn show_properties(&mut self) {
        let Some(file) = self.list.current().and_then(Source::container) else {
            return;
        };
        let file = file.to_path_buf();
        let owner = self.owner_handle();
        if !properties::IN_BACKGROUND {
            self.on_properties(properties::show(owner, &file));
            return;
        }
        // 借外部命令的系统要等它跑完：放到后台，出了岔子（panic）也要交回结果
        let spawned = self.jobs.spawn("pikna-properties", move || {
            Finished::Properties(guard::run_fallible("显示属性", move || {
                properties::show(owner, &file)
            }))
        });
        if let Err(e) = spawned {
            self.on_properties(Err(format!("无法开始：{e}")));
        }
    }

    /// 属性窗口的结果：失败时说原因。
    pub(super) fn on_properties(&mut self, result: Result<(), String>) {
        if let Err(why) = result {
            self.flash(
                format!("无法显示属性：{why}"),
                Tone::Error,
                Some(FAILED_FLASH),
            );
        }
    }
}
