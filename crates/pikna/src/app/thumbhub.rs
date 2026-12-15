//! 缩略图的后台生成与内存缓存在应用里的落脚处：缩略图条与画廊共用。
//!
//! 谁要缩略图就报上名单（[`Hub::ask`]），做好的由后台线程送回、放进缓存（[`Hub::drain`]），
//! 画的时候按名字与边长去取（[`Hub::peek`]）。后台的线程是第一次有人要的时候才起的，
//! 没开过缩略图条的程序一条也不多开。

use std::sync::Arc;

use crate::source::Source;
use crate::thumbs::disk::Disk;
use crate::thumbs::{About, Cache, Slot, Thumbs, MIN_SIDE};

/// 缩略图服务。
pub(super) struct Hub {
    /// 做好一张时叫醒主线程的事件循环。
    wake: Arc<dyn Fn() + Send + Sync>,
    /// 第一次要用才建。
    engine: Option<Thumbs>,
    cache: Cache,
    /// 落盘缓存（`None` 是系统上找不到合适的位置）：worker 先查它再解码，做好的顺手写进去。
    disk: Option<Disk>,
    /// 上一次交给后台的名单与边长：一样就不必再交（每次重绘都会问一遍）。
    asked: Option<(Vec<Source>, usize)>,
    /// 下一次报名单时，把缓存里的指纹重新核对一遍（文件可能在别处改过）。
    recheck: bool,
}

impl Hub {
    pub fn new(
        wake: impl Fn() + Send + Sync + 'static,
        budget_bytes: usize,
        disk: Option<Disk>,
    ) -> Self {
        Self {
            wake: Arc::new(wake),
            engine: None,
            cache: Cache::new(budget_bytes),
            disk,
            asked: None,
            recheck: false,
        }
    }

    /// 报上现在要看的缩略图（按先后，都按最长边 `side`）：缓存里有效的不再做，其余交给后台，
    /// 上一份没开始的作废。名单与边长跟上次一样、文件也没被动过就什么也不做。
    pub fn ask(&mut self, wanted: Vec<Source>, side: usize) {
        let same = self
            .asked
            .as_ref()
            .is_some_and(|(list, was)| *was == side && *list == wanted);
        if same && !self.recheck {
            return;
        }
        self.recheck = false;
        let todo: Vec<Source> = wanted
            .iter()
            .filter(|src| !self.cache.fresh(src, side))
            .cloned()
            .collect();
        self.asked = Some((wanted, side));
        if todo.is_empty() && self.engine.is_none() {
            return;
        }
        let wake = &self.wake;
        let disk = &self.disk;
        let engine = self.engine.get_or_insert_with(|| {
            let wake = wake.clone();
            Thumbs::new(move || wake(), disk.clone())
        });
        engine.want(&todo, side);
    }

    /// 不要了（缩略图条关了）：还没开始做的作废。
    pub fn stop(&mut self) {
        self.asked = None;
        if let Some(engine) = &self.engine {
            engine.want(&[], MIN_SIDE);
        }
    }

    /// 把后台做好的收进缓存；`pinned` 是眼前正画着的几张，不会被淘汰。有新东西进来返回真。
    pub fn drain(&mut self, pinned: &[&Source]) -> bool {
        let Some(engine) = &self.engine else {
            return false;
        };
        let results = engine.poll();
        let any = !results.is_empty();
        for done in results {
            self.cache.put(done, pinned);
        }
        any
    }

    /// 取现成的缩略图；没做好（或还没人要过）就是 `None`。
    pub fn peek(&self, src: &Source, side: usize) -> Option<&Slot> {
        self.cache.peek(src, side)
    }

    /// 这张图做好了的缩略图顺带记下的情况（原图多大、文件的指纹）；没做好是 `None`（见 [`Cache::about`]）。
    pub fn about(&self, src: &Source) -> Option<About> {
        self.cache.about(src)
    }

    /// 别的大小里最接近 `side` 的、做好了的那一张，连同它是按多大的边长做的（见 [`Cache::nearest`]）。
    pub fn nearest(&self, src: &Source, side: usize) -> Option<(usize, &Slot)> {
        self.cache.nearest(src, side)
    }

    /// 改内存上限（设置里改了）。
    pub fn set_budget(&mut self, budget_bytes: usize, pinned: &[&Source]) {
        self.cache.set_budget(budget_bytes, pinned);
    }

    /// 改落盘上限（设置里改了；0 是关掉落盘）。即刻生效：worker 读写前都看它。
    pub fn set_disk_budget(&mut self, budget_bytes: usize) {
        if let Some(disk) = &self.disk {
            disk.cap_handle()
                .store(budget_bytes, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// 磁盘上的文件可能变了（存过了、重新载入、窗口回到前台）：下次报名单时重新核对。
    pub fn touch(&mut self) {
        self.recheck = true;
    }

    /// 丢掉一个文件的缩略图（它被存过、改名、删了）。
    pub fn forget(&mut self, src: &Source) {
        self.cache.remove(src);
        self.touch();
    }
}

#[cfg(test)]
mod tests;
