//! 详细信息面板（`E` 键）：开关、滚动，以及让清单跟着当前这张图走。
//!
//! 面板是画面上的一层浮动内容，不抢键盘：翻页、缩放照常；`Esc` 先关它。
//! 指针在面板上时，滚轮滚面板、左键按下被面板吃掉（不会拖动图像）；在面板外一切照旧。

use std::sync::Arc;

use super::App;
use crate::picture::Picture;
use crate::sheet::{self, File, Sheet};
use crate::source::Source;
use crate::ui::canvas::Canvas;
use crate::ui::sheet::{self as panel, Layout};
use crate::ui::text::Text;

/// 滚轮每滚一格，面板滚几行。
const LINES_PER_NOTCH: f64 = 3.0;

/// 开着的面板。
pub(super) struct SheetView {
    /// 清单是为哪张图、哪个来源整理的；当前的图换了就重新整理。
    pic: Arc<Picture>,
    source: Option<Source>,
    sheet: Sheet,
    /// 第一行是第几行。
    top: usize,
    /// 滚轮攒下还没凑够一行的量（正数往下）。
    wheel: f64,
    /// 最近一次画出来的样子（没画出来，比如正在改图，就没有）：指针在不在面板上看它。
    seen: Option<Layout>,
}

impl SheetView {
    fn new(pic: Arc<Picture>, source: Option<Source>) -> Self {
        let name = source.as_ref().map(Source::label).unwrap_or_default();
        // 压缩包里的条目不去量大小：那要把压缩包的目录读一遍，不能在界面线程上做
        let bytes = match &source {
            Some(Source::File(path)) => std::fs::metadata(path).ok().map(|m| m.len()),
            Some(Source::Entry { .. }) | None => None,
        };
        let file = File {
            name: &name,
            summary: &pic.info,
            bytes,
        };
        let sheet = sheet::build(&file, &pic.meta);
        Self {
            pic,
            source,
            sheet,
            top: 0,
            wheel: 0.0,
            seen: None,
        }
    }

    /// 画面板。`shown` 为假（正在改图、图打不开）时不画，也不接管指针。
    pub fn paint(&mut self, c: &mut Canvas, text: &mut Text, em: u32, shown: bool) {
        self.seen = None;
        if !shown {
            return;
        }
        let Some(lay) = panel::layout(text, em, &self.sheet, (c.w as i32, c.h as i32)) else {
            return;
        };
        self.top = self.top.min(lay.max_top());
        panel::draw(c, text, &lay, self.top);
        self.seen = Some(lay);
    }
}

/// 滚轮的 `steps`（正数是往上滚）折成面板要挪几行（正数往下）；
/// 不满一行的零头留在 `acc` 里，下一次接着攒（触摸板的小幅滚动因此也是顺滑的）。
fn wheel_lines(acc: &mut f64, steps: f64) -> isize {
    if !steps.is_finite() {
        return 0;
    }
    let add = -steps * LINES_PER_NOTCH;
    // 换了方向，先前攒的零头作废
    if *acc * add < 0.0 {
        *acc = 0.0;
    }
    *acc += add;
    let whole = acc.trunc();
    *acc -= whole;
    whole as isize
}

impl App {
    /// 打开或关上详细信息面板。
    pub(super) fn toggle_sheet(&mut self) {
        if self.sheet.is_some() {
            self.sheet = None;
        } else {
            self.sheet = self.new_sheet();
        }
        self.request_redraw();
    }

    /// 关上面板；原来是开着的返回真。
    pub(super) fn close_sheet(&mut self) -> bool {
        let was_open = self.sheet.take().is_some();
        if was_open {
            self.request_redraw();
        }
        was_open
    }

    pub(super) fn sheet_is_open(&self) -> bool {
        self.sheet.is_some()
    }

    fn new_sheet(&self) -> Option<SheetView> {
        let pic = self.pic.clone()?;
        let source = self.shown.clone().or_else(|| self.list.current().cloned());
        Some(SheetView::new(pic, source))
    }

    /// 重画之前：面板开着，而当前的图换了（翻页、编辑），就按新的图重新整理。
    /// 还是同一个文件（只是编辑过了）就留在原来滚到的地方。
    pub(super) fn sheet_refresh(&mut self) {
        let Some(view) = &self.sheet else {
            return;
        };
        let Some(pic) = &self.pic else {
            return;
        };
        let source = self.shown.as_ref().or(self.list.current());
        if Arc::ptr_eq(&view.pic, pic) && view.source.as_ref() == source {
            return;
        }
        let (same_file, top) = (view.source.as_ref() == source, view.top);
        if let Some(mut fresh) = self.new_sheet() {
            if same_file {
                fresh.top = top;
            }
            self.sheet = Some(fresh);
        }
    }

    /// 指针此刻在不在面板上。
    fn pointer_on_sheet(&self) -> bool {
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        self.sheet
            .as_ref()
            .and_then(|view| view.seen.as_ref())
            .is_some_and(|lay| lay.panel().contains(x, y))
    }

    /// 滚轮：指针在面板上就滚面板并返回真（画面不再跟着缩放），不在就不管。
    pub(super) fn sheet_wheel(&mut self, steps: f64) -> bool {
        if !self.pointer_on_sheet() {
            return false;
        }
        let Some(view) = self.sheet.as_mut() else {
            return false;
        };
        let Some(lay) = &view.seen else {
            return false;
        };
        let by = wheel_lines(&mut view.wheel, steps);
        let top = lay.scrolled(view.top, by);
        let moved = top != view.top;
        view.top = top;
        if moved {
            self.request_redraw();
        }
        true
    }

    /// 左键按在面板上：吃掉这一下（不开始拖动图像，也不算双击的一半）。
    pub(super) fn sheet_pressed(&self) -> bool {
        self.pointer_on_sheet()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture;

    #[test]
    fn one_notch_scrolls_three_lines_in_the_direction_of_the_wheel() {
        let mut acc = 0.0;
        assert_eq!(
            wheel_lines(&mut acc, 1.0),
            -3,
            "向上滚：内容往上走，第一行变小"
        );
        assert_eq!(wheel_lines(&mut acc, -1.0), 3);
        assert_eq!(wheel_lines(&mut acc, -2.0), 6);
        assert_eq!(acc, 0.0);
    }

    #[test]
    fn small_scrolls_add_up_until_they_make_a_line() {
        // 触摸板一次只滚 0.2 格 = 0.6 行
        let mut acc = 0.0;
        let moved: Vec<isize> = (0..5).map(|_| wheel_lines(&mut acc, -0.2)).collect();
        assert_eq!(moved, [0, 1, 0, 1, 1]);
        assert_eq!(
            moved.iter().sum::<isize>(),
            3,
            "5 × 0.6 行 = 3 行，一行不多一行不少"
        );
    }

    #[test]
    fn turning_the_wheel_around_drops_the_leftover() {
        let mut acc = 0.0;
        assert_eq!(wheel_lines(&mut acc, -0.5), 1);
        assert!(acc > 0.0, "留着零头 0.5 行");
        // 反方向一下：不拿先前往下的零头去抵
        assert_eq!(wheel_lines(&mut acc, 0.1), 0);
        assert!((acc + 0.3).abs() < 1e-9, "{acc}");
    }

    #[test]
    fn nonsense_wheel_values_do_nothing() {
        let mut acc = 0.4;
        assert_eq!(wheel_lines(&mut acc, f64::NAN), 0);
        assert_eq!(wheel_lines(&mut acc, f64::INFINITY), 0);
        assert_eq!(acc, 0.4, "零头不受影响，也不会变成非数");
        // 巨大的量不溢出
        assert!(wheel_lines(&mut acc, -1e300) > 1_000_000);
    }

    #[test]
    fn the_list_starts_with_the_file_the_picture_came_from() {
        let dir = std::env::temp_dir().join(format!("imago-sheet-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("one.png");
        std::fs::write(&path, vec![0u8; 1234]).unwrap();

        let pic = Arc::new(picture::blank(4, 3));
        let view = SheetView::new(pic.clone(), Some(Source::file(&path)));
        let group = &view.sheet.groups[0];
        assert_eq!(group.title, "文件");
        let rows: Vec<(&str, &str)> = group
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("名称", "one.png"),
                ("格式", "TEST 4×3"),
                ("大小", "1.2 KB")
            ]
        );
        assert_eq!(view.top, 0);
        assert!(view.seen.is_none(), "没画过，就没有位置可言");

        // 压缩包里的条目：量不了大小也不去量（不在界面线程上读压缩包）
        let entry = Source::Entry {
            archive: path.clone(),
            name: "inner/two.jpg".into(),
        };
        let view = SheetView::new(pic.clone(), Some(entry));
        let labels: Vec<&str> = view.sheet.groups[0]
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(labels, ["名称", "格式"]);
        assert_eq!(
            view.sheet.groups[0].rows[0].value,
            "one.png › inner/two.jpg"
        );

        // 文件已经不在了（或根本没有来源）：照样整理，只是没有大小
        std::fs::remove_dir_all(&dir).unwrap();
        let view = SheetView::new(pic.clone(), Some(Source::file(&path)));
        assert_eq!(view.sheet.groups[0].rows.len(), 2);
        let view = SheetView::new(pic, None);
        assert_eq!(
            view.sheet.groups[0].rows.len(),
            1,
            "只有格式一行（名称是空的）"
        );
    }
}
