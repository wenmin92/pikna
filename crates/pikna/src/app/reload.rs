//! 重新载入：文件在别处改过、或文件夹里多了少了文件之后，重新读一遍。
//!
//! 缓存认的是文件的大小与修改时间，翻回一张改过的图时会自己重新解码；但眼前正在看的这一张，
//! 文件改了它并不知道。重新载入就是把眼前这一张从缓存里踢出去、从文件里重新解码，
//! 顺带重新列一遍文件夹。图的大小没变就保持视图不动（别处改了几笔再看，不必重新缩放、重新找位置），
//! 变了才像刚打开那样重新排布窗口。

use winit::event_loop::ActiveEventLoop;

use super::{App, Pending};
use crate::source::Source;
use crate::view::View;

/// 重新载入之前记下的（文件，图的大小，视图）：对得上新解出来的图才能继续用。
pub(super) type KeptView = (Source, (f64, f64), View);

/// 记下的视图在 `src`、大小为 `size` 的新图上还能不能用：同一个文件、同样的大小才行。
pub(super) fn reusable(kept: Option<KeptView>, src: &Source, size: (f64, f64)) -> Option<View> {
    kept.filter(|(file, was, _)| file == src && *was == size)
        .map(|(_, _, view)| view)
}

impl App {
    /// 重新载入的入口：没存的修改会被放弃，所以和翻页一样先问一声（见 [`App::attempt`]）。
    pub(super) fn reload(&mut self, el: &ActiveEventLoop) {
        self.attempt(el, Pending::Reload);
    }

    /// 真正去做（已经问过，或没有要问的）：重新列一遍文件夹；眼前这一张（文档是眼前这一页）
    /// 的缓存作废，从文件里重新解码。新图出来之前，旧图留在窗口里。
    pub(super) fn reload_now(&mut self) {
        let Some(file) = self.list.current().cloned() else {
            return;
        };
        // 眼前若是这份文档的某一页，重新载入的也是这一页
        let page = self
            .shown_page()
            .filter(|shown| shown.document() == &file)
            .map_or(0, |shown| shown.page_index());
        // 磁盘上多了、少了的文件进出列表；当前项不变。压缩包里的列表不会因此变化
        self.refresh_list();
        // 缓存里的这一份作废，才会真的重新解码（缓存认不出大小与时间都没变的改动）
        self.cache.remove(&file.page(page));
        // 缩略图也一样：重新载入就是要看文件现在的样子
        self.thumbs.forget(&file);
        self.keep_view = self.kept_view(&file);
        if page == 0 {
            self.show_current();
        } else {
            self.show_page(&file, page);
        }
    }

    /// 眼前这张图是 `file` 的话，记下它的大小与此刻的视图。
    pub(super) fn kept_view(&self, file: &Source) -> Option<KeptView> {
        let shown = self
            .shown
            .as_ref()
            .filter(|shown| shown.document() == file)?;
        let size = self.pic.as_ref()?.size();
        Some((shown.clone(), size, self.view))
    }
}

#[cfg(test)]
mod tests;
