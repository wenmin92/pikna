//! 贴图的整图快照撤销栈：旋转、翻转与标注会话铺平这些「位图整体变形」之前，
//! 把当时的图整个压进来。`Ctrl+Z` 退回上一张，`Ctrl+Y` 再走回来；新的变更清空重做的一边。
//!
//! 标注会话期间用不到它——会话内的笔笔撤销走操作表（[`crate::annotate::Session`]），
//! 只有会话铺平进位图那一刻在这里记一步。

use std::collections::VecDeque;

use pikna_raster::Bitmap;

/// 撤销栈的深度上限（步数）。
const UNDO_DEPTH: usize = 8;
/// 撤销栈占用的内存上限（字节）：贴图可以是 4K 截屏级别的大图，快照是整图克隆，不能没顶。
const UNDO_BYTES: usize = 128 * 1024 * 1024;

/// 一张贴图的本地撤销：每一次位图整体变更（旋转、翻转、标注铺平）之前把当时的图整个压进来。
/// `Ctrl+Z` 退回上一张，`Ctrl+Y` 再走回来；新的变更清空重做的一边。
pub struct Undo {
    past: VecDeque<Bitmap>,
    future: Vec<Bitmap>,
    /// `past` 里全部快照的字节数（`future` 不动它：它的量天然被 `past` 的深度约束）。
    bytes: usize,
}

fn bytes_of(bitmap: &Bitmap) -> usize {
    bitmap.w * bitmap.h * 4
}

impl Undo {
    pub fn new() -> Self {
        Self {
            past: VecDeque::new(),
            future: Vec::new(),
            bytes: 0,
        }
    }

    /// 还能不能撤销/重做（host 决定要不要理会按键用）。
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// 变更之前压入当时的图 `before`。超过深度或字节上限时丢掉最旧的；
    /// 单张快照自己就超上限时也留住它（刚压的这张不能丢，否则这步变更撤销不了）。
    pub fn push(&mut self, before: Bitmap) {
        self.future.clear();
        self.bytes += bytes_of(&before);
        self.past.push_back(before);
        while self.past.len() > 1 && (self.past.len() > UNDO_DEPTH || self.bytes > UNDO_BYTES) {
            if let Some(old) = self.past.pop_front() {
                self.bytes -= bytes_of(&old);
            }
        }
    }

    /// 撤销一步：`now` 是现在的图（换进重做的一边），返回要换回去的图；没有可撤销的是 `None`。
    pub fn undo(&mut self, now: Bitmap) -> Option<Bitmap> {
        let before = self.past.pop_back()?;
        self.bytes -= bytes_of(&before);
        self.future.push(now);
        Some(before)
    }

    /// 重做一步：与撤销对称。
    pub fn redo(&mut self, now: Bitmap) -> Option<Bitmap> {
        let after = self.future.pop()?;
        self.bytes += bytes_of(&now);
        self.past.push_back(now);
        Some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(w: usize, h: usize) -> Bitmap {
        Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true)
    }

    #[test]
    fn undo_restores_snapshots_in_reverse_order() {
        let mut undo = Undo::new();
        let v0 = bitmap(2, 2);
        let v1 = bitmap(4, 4);
        undo.push(v0.clone());
        // 第一步撤销：交出 v1（现在的图），拿回 v0
        let back = undo.undo(v1.clone()).expect("可撤销");
        assert_eq!(back.w, 2);
        assert!(!undo.can_undo());
        // 重做：交出 v0，拿回 v1
        let fwd = undo.redo(back).expect("可重做");
        assert_eq!(fwd.w, 4);
        assert!(!undo.can_redo());
    }

    #[test]
    fn new_change_clears_redo_side() {
        let mut undo = Undo::new();
        undo.push(bitmap(2, 2));
        undo.undo(bitmap(4, 4));
        assert!(undo.can_redo());
        undo.push(bitmap(6, 6));
        assert!(!undo.can_redo(), "新变更清空重做");
    }

    #[test]
    fn depth_cap_drops_oldest() {
        let mut undo = Undo::new();
        for i in 1..=10usize {
            undo.push(bitmap(i, 1));
        }
        // 深度上限 8：最早的 1×1 与 2×1 被丢掉，最旧剩 3×1
        let mut size = bitmap(99, 1);
        let mut sizes = Vec::new();
        while let Some(back) = undo.undo(size) {
            sizes.push(back.w);
            size = bitmap(0, 0); // 占位，不再关心
        }
        assert_eq!(sizes.len(), 8);
        assert_eq!(*sizes.last().unwrap(), 3, "最旧剩第三步");
    }

    #[test]
    fn byte_cap_drops_oldest_but_keeps_the_fresh_one() {
        let mut undo = Undo::new();
        // 128 MiB 上限：2 MiB 一张（512×1024×4）的图压 64 张到顶，再压就丢最旧的
        let small = || bitmap(512, 1024);
        for _ in 0..64 {
            undo.push(small());
        }
        assert!(undo.can_undo());
        let before = undo.past.len();
        undo.push(small());
        assert_eq!(undo.past.len(), before, "到顶后压一张丢一张");
        // 单张自己就超上限的（200 MiB）：也留住，这步变更得能撤销
        let mut undo = Undo::new();
        undo.push(bitmap(5120, 10240));
        assert!(undo.can_undo(), "单张超上限的也留住");
    }

    #[test]
    fn undo_nothing_when_empty() {
        let mut undo = Undo::new();
        assert!(undo.undo(bitmap(2, 2)).is_none());
        assert!(undo.redo(bitmap(2, 2)).is_none());
    }
}
