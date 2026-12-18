//! 文档（PDF、AI）的翻页：文档一次只渲一页，翻到哪一页就去要哪一页。
//!
//! 每一页是缓存与加载队列里独立的一项（见 [`Source::page`]）：翻过的页不必重渲，
//! 下一页也和相邻的文件一样提前在后台渲好。列表、标题、另存为认的仍是文件，
//! `shown` 记的是文件；页只是“眼前是文件里的哪一页”，记在眼前这张图里（[`crate::picture::Picture::doc`]）。

use std::time::Instant;

use winit::event_loop::ActiveEventLoop;

use super::animation::stepped;
use super::{App, Pending, FAILED_FLASH};
use crate::cache::Slot;
use crate::i18n::tr_fmt;
use crate::source::Source;
use crate::ui::overlay::Tone;

/// 翻页从第几页算起（从 0 数起）。连按翻页键时上一页往往还没渲好，要从“正在等的那一页”接着数，
/// 否则按快了会原地打转；正在等的是别的文件（用户已经翻走了），眼前的文档不再要紧，就不翻。
fn page_cursor(wanted: Option<&Source>, doc: &Source, shown: usize) -> Option<usize> {
    match wanted {
        Some(w) if w.document() == doc => Some(w.page_index()),
        Some(_) => None,
        None => Some(shown),
    }
}

impl App {
    /// 翻页的入口：换页会换掉眼前这张图，有未保存的修改要先问过用户，所以和翻文件一样走 [`App::attempt`]。
    pub(super) fn step_page(&mut self, el: &ActiveEventLoop, delta: isize) {
        self.attempt(el, Pending::Page(delta));
    }

    /// 真正去翻（已经问过，或没有要问的）：缓存里有就直接换上；没有就去后台渲，渲好再换，
    /// 其间旧的一页留在窗口里。走到头就绕回另一头。
    pub(super) fn step_page_now(&mut self, delta: isize) {
        let Some(doc) = self.pic.as_ref().and_then(|p| p.doc) else {
            return;
        };
        let Some(file) = self.shown.clone() else {
            return;
        };
        let Some(from) = page_cursor(self.wanted.as_ref(), &file, doc.index) else {
            return;
        };
        self.nav_dir = delta.signum();
        self.show_page(&file, stepped(from, delta, doc.count));
    }

    /// 显示文档 `file` 的第 `page` 页（从 0 数起）。
    pub(super) fn show_page(&mut self, file: &Source, page: usize) {
        let key = file.page(page);
        // Serve first, check later — same as `show_current` (#73)
        match self.cache.unvalidated(&key) {
            Some((Slot::Ready(pic), stamp)) => {
                self.validate_freshness(&key, stamp);
                self.stop_waiting();
                self.present(file, pic);
            }
            Some((Slot::Failed(why), stamp)) => {
                self.validate_freshness(&key, stamp);
                self.stop_waiting();
                self.flash_page_failed(page, &why);
            }
            None => {
                self.wanted = Some(key.clone());
                self.waiting_since = Some(Instant::now());
                self.loading_shown = false;
                self.slideshow_waiting();
                self.loader.request(&key);
                // 旧的预读已经过时；等这一页出来再安排新的，别和它抢 CPU
                self.loader.set_background(&[]);
            }
        }
    }

    /// 要翻到的那一页渲不出来：旧的一页仍留在窗口里，信息条上说明原因。
    pub(super) fn flash_page_failed(&mut self, page: usize, why: &str) {
        self.flash(
            tr_fmt!("第 {page} 页打不开：{why}", page = page + 1, why = why),
            Tone::Error,
            Some(FAILED_FLASH),
        );
    }

    /// 眼前这张图的来源，精确到页（文档的第一页就是文档自己）。还没有图时就是列表里的当前项。
    pub(super) fn shown_page(&self) -> Option<Source> {
        let file = self
            .shown
            .clone()
            .or_else(|| self.list.current().cloned())?;
        let page = self.pic.as_ref().and_then(|p| p.doc).map_or(0, |d| d.index);
        Some(file.page(page))
    }

    /// 眼前这份文档接下去要翻到的那一页（顺着最近一次翻页的方向）：还没有缓存、文档又不算太大才值得
    /// 提前渲。文档太大时每渲一页都得把整个文件喂一遍渲染进程，不值得在用户没要的时候做。
    pub(super) fn page_ahead(&mut self) -> Option<Source> {
        let doc = self.pic.as_ref()?.doc?;
        let file = self.shown.as_ref()?;
        if self
            .list
            .preload_len(file)
            .is_none_or(|n| n > self.preload_max)
        {
            return None;
        }
        let next = file.page(stepped(doc.index, self.nav_dir, doc.count));
        (!self.cache.peek(&next)).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paging_counts_from_the_page_being_waited_for() {
        let doc = Source::file("book.pdf");
        // 没在等：从眼前这一页算
        assert_eq!(page_cursor(None, &doc, 4), Some(4));
        // 在等同一份文档的另一页（上一下还没渲好）：从那一页接着数
        let waiting = doc.page(5);
        assert_eq!(page_cursor(Some(&waiting), &doc, 4), Some(5));
        // 在等第一页：页号是 0，不是“没在等”
        assert_eq!(page_cursor(Some(&doc), &doc, 4), Some(0));
        // 在等别的文件：眼前的文档不再要紧
        let other = Source::file("other.pdf");
        assert_eq!(page_cursor(Some(&other), &doc, 4), None);
        assert_eq!(page_cursor(Some(&other.page(2)), &doc, 4), None);
    }
}
