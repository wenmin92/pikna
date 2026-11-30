//! 翻页顺序的切换：重排列表、记进状态、提示结果。
//!
//! 排序方式是用户的偏好，存在状态文件里，下次启动还是这样；
//! 打开新的文件夹时按它排，看着看着换顺序则当前这一张不变。
//! 按拍摄日期排要读文件头里的 EXIF，放在后台读，见 [`super::dates`]。

use super::{App, DONE_FLASH};
use crate::folder::{reshuffle, Order, SortKey};
use crate::ui::overlay::Tone;

impl App {
    /// 换排序依据，方向不变。选随机时每次都重新洗牌（已经是随机也洗），别的依据选了又选没有新意。
    pub(super) fn sort_by(&mut self, key: SortKey) {
        if key == SortKey::Random {
            reshuffle();
        }
        let order = Order {
            key,
            ..self.settings.state.sort
        };
        self.apply_sort(order);
    }

    /// 正序与倒序互换，依据不变。
    pub(super) fn reverse_sort(&mut self) {
        let sort = self.settings.state.sort;
        self.apply_sort(Order {
            reverse: !sort.reverse,
            ..sort
        });
    }

    fn apply_sort(&mut self, order: Order) {
        self.settings.state.sort = order;
        self.settings.save_state();
        self.list.resort(order);
        self.reordered();
        // 压缩包里只有名字可排，提示说实际用上的
        let text = self.list.order().describe().to_owned();
        self.flash(text, Tone::Normal, Some(DONE_FLASH));
        // 按拍摄日期排：还没读的日期到后台去读，读完再排一次
        self.scan_dates(true);
    }

    /// 列表重排之后：当前这张没变，序号与邻居变了，窗口标题里的“第几张”、预读都要跟着换。
    pub(super) fn reordered(&mut self) {
        if let Some(win) = &self.window {
            win.set_title(&self.title());
        }
        self.preload();
        // 画廊开着：格子的顺序变了，游标凭文件找回它原来那一张
        self.gallery_resync();
    }
}
