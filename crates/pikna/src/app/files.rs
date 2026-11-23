//! 文件操作：删除当前文件。
//!
//! “删除”只是放进回收站，随时找得回来，所以不再多问一句；这和翻看大量照片时随手清理的节奏相配。
//! 回收站放不下时（外接磁盘上没有）绝不悄悄永久删除：说明情况，文件原样留着。

use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::platform::{self, trash};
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
}
