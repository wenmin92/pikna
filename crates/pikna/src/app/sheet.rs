//! 详细信息面板（`E` 键）：开关、滚动，以及让清单跟着当前这张图走。
//!
//! 面板是画面上的一层浮动内容，不抢键盘：翻页、缩放照常；`Esc` 先关它。
//! 指针在面板上时，滚轮滚面板、左键按下被面板吃掉（不会拖动图像）；在面板外一切照旧。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pikna_raster::{Counter, Stats};

use super::App;
use crate::archive;
use crate::jobs::Finished;
use crate::picture::Picture;
use crate::sheet::{self, File, Sheet, Tally};
use crate::source::Source;
use crate::ui::canvas::Canvas;
use crate::ui::sheet::{self as panel, Layout};
use crate::ui::text::Text;

/// 滚轮每滚一格，面板滚几行。
const LINES_PER_NOTCH: f64 = 3.0;

/// 开着的面板。
pub(super) struct SheetView {
    /// 面板的编号：后台数出的颜色统计带着它回来，对不上的（面板关了、换图了）就丢掉。
    id: u64,
    /// 清单是为哪张图、哪个来源整理的；当前的图换了就重新整理。
    pic: Arc<Picture>,
    source: Option<Source>,
    /// “文件”一组里的名称与大小：统计出来要重排清单时还得用。
    name: String,
    bytes: Option<u64>,
    /// 颜色统计数到哪了。
    tally: Tally,
    sheet: Sheet,
    scroll: Scroll,
    /// 后台统计看着这面旗：面板没了（关了、换图了、退出了）就不用数完。
    stop: Arc<AtomicBool>,
}

impl Drop for SheetView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl SheetView {
    fn new(id: u64, pic: Arc<Picture>, source: Option<Source>) -> Self {
        let name = source.as_ref().map(Source::label).unwrap_or_default();
        // size is never measured here: reading a file or an archive's index on the
        // interface thread would freeze the window for a disconnected network drive —
        // [`SheetView::look_up_size`] does it in the background and fills the row in;
        // a pasted picture has no file, hence no size at all
        let bytes = None;
        let mut view = Self {
            id,
            pic,
            source,
            name,
            bytes,
            tally: Tally::Pending,
            sheet: Sheet::default(),
            scroll: Scroll::default(),
            stop: Arc::new(AtomicBool::new(false)),
        };
        view.rebuild();
        view
    }

    /// 按现有的材料重新整理清单。
    fn rebuild(&mut self) {
        let file = File {
            name: &self.name,
            summary: &self.pic.info,
            bytes: self.bytes,
        };
        self.sheet =
            sheet::build(&file, &self.pic.meta).with_colors_per(&self.tally, self.pic.paged);
    }

    /// 颜色统计有了结果（或者没数成）。
    fn set_tally(&mut self, tally: Tally) {
        self.tally = tally;
        self.rebuild();
    }

    /// 后台量到了来源的大小（量不到就是 `None`，“大小”一行照旧不出现）。
    fn set_bytes(&mut self, bytes: Option<u64>) {
        self.bytes = bytes;
        self.rebuild();
    }

    /// Measuring the size touches the disk (an archive entry takes its index, a file
    /// takes a stat): hand back the work for a background thread. A pasted picture has
    /// no size and needs nothing (returns `None`).
    fn look_up_size(&self) -> Option<impl FnOnce() -> Finished + Send + 'static> {
        let source = self
            .source
            .clone()
            .filter(|source| matches!(source, Source::Entry { .. } | Source::File(_)))?;
        let id = self.id;
        Some(move || {
            let bytes = source.byte_len();
            // 量的时候压缩包可能被重新打开了：用完放手，别让它在查看期间被占着删不掉、写不了
            archive::release_idle();
            Finished::SourceSize { id, bytes }
        })
    }

    /// 后台数颜色要做的事：把这张图的所有帧合起来数（动画的内存预算限着总帧数，总量有限）。
    /// 面板没了就半路停手。
    fn count_colours(&self) -> impl FnOnce() -> Finished + Send + 'static {
        let (id, pic, stop) = (self.id, self.pic.clone(), self.stop.clone());
        move || {
            let stopped = || stop.load(Ordering::Relaxed);
            let mut counter = Counter::new();
            let done = pic
                .frames
                .iter()
                .all(|frame| counter.add(frame.pyr.base(), stopped));
            Finished::Stats {
                id,
                stats: done.then(|| Box::new(counter.finish())),
            }
        }
    }

    /// 画面板。`shown` 为假（正在改图、图打不开）时不画，也不接管指针。
    pub fn paint(&mut self, c: &mut Canvas, text: &mut Text, em: u32, shown: bool) {
        self.scroll.paint(c, text, em, &self.sheet, shown);
    }
}

/// 浮在画面上的清单面板的滚动状态（详细信息与操作一览共用）：
/// 第一行是第几行、滚轮攒下的零头，以及最近一次画出来的样子。
#[derive(Default)]
pub(super) struct Scroll {
    /// 第一行是第几行。
    top: usize,
    /// 滚轮攒下还没凑够一行的量（正数往下）。
    wheel: f64,
    /// 最近一次画出来的样子（没画出来，比如正在改图，就没有）：指针在不在面板上看它。
    seen: Option<Layout>,
}

impl Scroll {
    /// 把 `sheet` 画成面板，第一行是滚到的那一行。`shown` 为假时不画，也不接管指针。
    pub fn paint(&mut self, c: &mut Canvas, text: &mut Text, em: u32, sheet: &Sheet, shown: bool) {
        self.seen = None;
        if !shown {
            return;
        }
        let Some(lay) = panel::layout(text, em, sheet, (c.w as i32, c.h as i32)) else {
            return;
        };
        self.top = self.top.min(lay.max_top());
        panel::draw(c, text, &lay, self.top);
        self.seen = Some(lay);
    }

    /// 指针（窗口内的位置）此刻在不在面板上；面板没画出来就不在。
    pub fn contains(&self, at: (f64, f64)) -> bool {
        let (x, y) = (at.0 as i32, at.1 as i32);
        self.seen
            .as_ref()
            .is_some_and(|lay| lay.panel().contains(x, y))
    }

    /// 滚轮滚了 `steps` 格（正数往上）：面板跟着滚。返回面板有没有真的动了。
    pub fn scroll(&mut self, steps: f64) -> bool {
        let Some(lay) = &self.seen else {
            return false;
        };
        let by = wheel_lines(&mut self.wheel, steps);
        let top = lay.scrolled(self.top, by);
        let moved = top != self.top;
        self.top = top;
        moved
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
            // 两块面板位置相同，不同时开
            self.close_help();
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

    /// 为眼前这张图新做一块面板，并叫后台去数它的颜色。
    fn new_sheet(&mut self) -> Option<SheetView> {
        let pic = self.pic.clone()?;
        let source = self.shown.clone().or_else(|| self.list.current().cloned());
        self.sheet_serial += 1;
        let mut view = SheetView::new(self.sheet_serial, pic, source);
        if self
            .jobs
            .spawn("pikna-stats", view.count_colours())
            .is_err()
        {
            view.set_tally(Tally::Failed);
        }
        if let Some(work) = view.look_up_size() {
            // 起不了线程就算了：只是少一行大小
            let _ = self.jobs.spawn("pikna-size", work);
        }
        Some(view)
    }

    /// 后台数出了颜色：是眼下这块面板要的，就填进去。
    pub(super) fn on_stats(&mut self, id: u64, stats: Option<Box<Stats>>) {
        let Some(view) = self.sheet.as_mut().filter(|view| view.id == id) else {
            return;
        };
        view.set_tally(stats.map_or(Tally::Failed, Tally::Ready));
        self.request_redraw();
    }

    /// 后台量出了压缩包条目的大小：是眼下这块面板要的，就补进“文件”一组。
    pub(super) fn on_source_size(&mut self, id: u64, bytes: Option<u64>) {
        let Some(view) = self.sheet.as_mut().filter(|view| view.id == id) else {
            return;
        };
        view.set_bytes(bytes);
        self.request_redraw();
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
        let (same_file, top) = (view.source.as_ref() == source, view.scroll.top);
        if let Some(mut fresh) = self.new_sheet() {
            if same_file {
                fresh.scroll.top = top;
            }
            self.sheet = Some(fresh);
        }
    }

    /// 指针此刻在不在面板上。
    fn pointer_on_sheet(&self) -> bool {
        self.sheet
            .as_ref()
            .is_some_and(|view| view.scroll.contains(self.overlay_cursor()))
    }

    /// 滚轮：指针在面板上就滚面板并返回真（画面不再跟着缩放），不在就不管。
    pub(super) fn sheet_wheel(&mut self, steps: f64) -> bool {
        let at = self.overlay_cursor();
        let Some(view) = self.sheet.as_mut().filter(|view| view.scroll.contains(at)) else {
            return false;
        };
        if view.scroll.scroll(steps) {
            self.request_redraw();
        }
        true
    }

    /// 左键按在面板上：吃掉这一下（不开始拖动图像，也不算双击的一半）。
    pub(super) fn sheet_pressed(&self) -> bool {
        self.pointer_on_sheet()
    }
}

impl Drop for App {
    /// 退出时先叫后台的颜色统计停手：作业表析构时要等在跑的作业，别让它白等一场。
    fn drop(&mut self) {
        self.sheet = None;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pikna_raster::Bitmap;

    use super::*;
    use crate::archive::testkit::{build, Item, Options};
    use crate::codec::{self, Decoded};
    use crate::keymap::Keymap;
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
    fn a_panel_that_was_never_painted_has_no_place_and_does_not_scroll() {
        let mut scroll = Scroll::default();
        assert!(!scroll.contains((10.0, 10.0)));
        assert!(!scroll.scroll(-3.0));
        assert_eq!(scroll.top, 0);
    }

    #[test]
    fn a_painted_panel_knows_where_it_is_and_scrolls_with_the_wheel() {
        let mut text = Text::new();
        if !text.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let list = crate::guide::sheet(&Keymap::defaults());
        let (w, h) = (480usize, 300usize);
        let mut buf = vec![0xFF000000u32; w * h];
        let mut scroll = Scroll::default();
        scroll.paint(&mut Canvas::new(&mut buf, w, h), &mut text, 14, &list, true);
        assert!(scroll.contains((20.0, 20.0)), "面板贴着左上角");
        assert!(!scroll.contains((470.0, 290.0)), "右下角不是面板");

        // 滚轮向下一格：第一行往后走三行；清单比窗口长，滚得动
        assert!(scroll.scroll(-1.0));
        assert_eq!(scroll.top, 3);
        // 往回滚到头，再往回滚就没有动静了
        assert!(scroll.scroll(1.0));
        assert_eq!(scroll.top, 0);
        assert!(!scroll.scroll(1.0));

        // 不画（正在改图）：不再认指针，也滚不动
        scroll.paint(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            14,
            &list,
            false,
        );
        assert!(!scroll.contains((20.0, 20.0)));
        assert!(!scroll.scroll(-1.0));
    }

    #[test]
    fn the_list_starts_with_the_file_the_picture_came_from() {
        let dir = std::env::temp_dir().join(format!("pikna-sheet-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("one.png");
        std::fs::write(&path, vec![0u8; 1234]).unwrap();

        let pic = Arc::new(picture::blank(4, 3));
        let mut view = SheetView::new(1, pic.clone(), Some(Source::file(&path)));
        let group = &view.sheet.groups[0];
        assert_eq!(group.title, "文件");
        let rows: Vec<(&str, &str)> = group
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect();
        // the size row is not there yet: measuring it touches the disk, which the
        // interface thread must not do — the background job fills it in
        assert_eq!(rows, [("名称", "one.png"), ("格式", "TEST 4×3")]);
        let work = view.look_up_size().expect("文件的大小去后台量");
        let Finished::SourceSize { bytes, .. } = work() else {
            panic!("交回来的不是大小")
        };
        assert_eq!(bytes, Some(1234));
        view.set_bytes(bytes);
        let rows: Vec<(&str, &str)> = view.sheet.groups[0]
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
        assert_eq!(view.scroll.top, 0);
        assert!(view.scroll.seen.is_none(), "没画过，就没有位置可言");

        // 压缩包里的条目：量不了大小也不去量（不在界面线程上读压缩包）
        let entry = Source::Entry {
            archive: path.clone(),
            name: "inner/two.jpg".into(),
        };
        let view = SheetView::new(1, pic.clone(), Some(entry));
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
        let view = SheetView::new(1, pic.clone(), Some(Source::file(&path)));
        assert_eq!(view.sheet.groups[0].rows.len(), 2);
        let view = SheetView::new(1, pic, None);
        assert_eq!(
            view.sheet.groups[0].rows.len(),
            1,
            "只有格式一行（名称是空的）"
        );
    }

    /// “文件”一组里各行的（名称，内容）。
    fn file_rows(view: &SheetView) -> Vec<(&str, &str)> {
        view.sheet.groups[0]
            .rows
            .iter()
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect()
    }

    #[test]
    fn the_size_of_an_archive_entry_is_looked_up_in_the_background_and_filled_in() {
        let dir = std::env::temp_dir().join(format!("pikna-sheet-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("pack.zip");
        let packed = build(
            &[Item::deflated("inner/a.png", &[1u8; 4321])],
            &Options::default(),
        );
        std::fs::write(&zip, packed).unwrap();
        let pic = Arc::new(picture::blank(4, 3));
        let entry = |name: &str| Source::Entry {
            archive: zip.clone(),
            name: name.into(),
        };

        let mut view = SheetView::new(5, pic.clone(), Some(entry("inner/a.png")));
        assert_eq!(
            file_rows(&view),
            [("名称", "pack.zip › inner/a.png"), ("格式", "TEST 4×3")],
            "界面线程上不去读压缩包"
        );
        // 后台做的事：量出来，带着面板的编号回去
        let work = view.look_up_size().expect("压缩包里的条目要去后台量");
        let Finished::SourceSize { id, bytes } = work() else {
            panic!("交回来的不是大小")
        };
        assert_eq!(
            (id, bytes),
            (5, Some(4321)),
            "解压后的大小，不是压缩包的大小"
        );
        view.set_bytes(bytes);
        assert_eq!(
            file_rows(&view),
            [
                ("名称", "pack.zip › inner/a.png"),
                ("格式", "TEST 4×3"),
                ("大小", "4.2 KB")
            ]
        );

        // 量不到（条目不在了）：没有“大小”一行，也不出错
        let mut gone = SheetView::new(6, pic.clone(), Some(entry("nope.png")));
        let Finished::SourceSize { bytes, .. } = (gone.look_up_size().unwrap())() else {
            panic!("交回来的不是大小")
        };
        assert_eq!(bytes, None);
        gone.set_bytes(bytes);
        assert_eq!(file_rows(&gone).len(), 2);

        // 文件的大小同样去后台量（界面线程不碰磁盘，断线的网络盘不冻面板）；
        // 粘贴来的图没有大小，用不着后台
        let file = SheetView::new(1, pic.clone(), Some(Source::file(&zip)));
        let work = file.look_up_size().expect("文件也去后台量");
        let Finished::SourceSize { bytes, .. } = work() else {
            panic!("交回来的不是大小")
        };
        assert_eq!(
            bytes,
            Some(std::fs::metadata(&zip).unwrap().len()),
            "文件的大小后台量出来"
        );
        assert!(SheetView::new(1, pic, None).look_up_size().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// “颜色”一组里“颜色数”的内容；没有这一组就是 `None`。
    fn colours_row(view: &SheetView) -> Option<&str> {
        let group = view.sheet.groups.iter().find(|g| g.title == "颜色")?;
        group.rows.first().map(|r| r.value.as_str())
    }

    #[test]
    fn a_new_panel_waits_for_the_count_and_fills_it_in_when_it_comes() {
        let pic = Arc::new(picture::blank(4, 3));
        let mut view = SheetView::new(7, pic, None);
        assert_eq!(colours_row(&view), Some("正在数…"));

        // 后台要做的事：数这张图，带着面板的编号回来
        let Finished::Stats { id, stats } = (view.count_colours())() else {
            panic!("交回来的不是颜色统计")
        };
        assert_eq!(id, 7);
        let stats = stats.expect("没人叫停，该数完");
        assert_eq!((stats.colors, stats.pixels), (1, 12), "整张图都是同一种灰");

        let rows_before = view.sheet.groups.len();
        view.set_tally(Tally::Ready(stats));
        assert_eq!(colours_row(&view), Some("1"));
        assert_eq!(view.sheet.groups.len(), rows_before, "只是填内容，组数不变");

        // 没数成：这一组不再出现
        view.set_tally(Tally::Failed);
        assert_eq!(colours_row(&view), None);
    }

    #[test]
    fn closing_the_panel_calls_the_counting_off() {
        let view = SheetView::new(1, Arc::new(picture::blank(4, 3)), None);
        let work = view.count_colours();
        drop(view);
        let Finished::Stats { stats, .. } = work() else {
            panic!("交回来的不是颜色统计")
        };
        assert!(stats.is_none(), "面板没了，不必数");
    }

    fn animation(colours: &[u32]) -> Arc<Picture> {
        let frame = |argb: u32| codec::Frame {
            bmp: Bitmap::from_argb(2, 2, vec![argb; 4], true),
            delay: Duration::from_millis(40),
        };
        Arc::new(Picture::from_decoded(Decoded::of(
            colours.iter().map(|&argb| frame(argb)).collect(),
            "GIF",
            None,
        )))
    }

    #[test]
    fn an_animation_is_counted_over_all_of_its_frames() {
        let view = SheetView::new(
            1,
            animation(&[0xFF112233, 0xFF445566, 0xFF112233, 0xFF778899]),
            None,
        );
        let Finished::Stats { stats, .. } = (view.count_colours())() else {
            panic!("交回来的不是颜色统计")
        };
        let stats = stats.unwrap();
        assert_eq!(
            (stats.colors, stats.pixels, stats.frames),
            (3, 16, 4),
            "四帧里三种颜色，第一帧与第三帧的那种只算一种"
        );
        assert_eq!(stats.bins[0][0x11], 8, "第一帧与第三帧的红");
        assert_eq!(stats.bins[0][0x44], 4, "第二帧的红");
        assert_eq!(
            stats.bins[0][0x77], 4,
            "最后一帧的红：只数第一帧是看不到它的"
        );
    }

    #[test]
    fn the_panel_of_an_animation_says_how_many_frames_it_counted() {
        let mut view = SheetView::new(1, animation(&[0xFF112233, 0xFF445566]), None);
        let Finished::Stats { stats, .. } = (view.count_colours())() else {
            panic!("交回来的不是颜色统计")
        };
        view.set_tally(Tally::Ready(stats.unwrap()));
        assert_eq!(colours_row(&view), Some("2（2 帧合计）"));
        // 静止的图不带这句
        let mut still = SheetView::new(1, Arc::new(picture::blank(4, 3)), None);
        let Finished::Stats { stats, .. } = (still.count_colours())() else {
            panic!("交回来的不是颜色统计")
        };
        still.set_tally(Tally::Ready(stats.unwrap()));
        assert_eq!(colours_row(&still), Some("1"));
    }

    #[test]
    fn closing_the_panel_stops_the_count_of_an_animation_too() {
        let view = SheetView::new(1, animation(&[0xFF112233; 5]), None);
        let work = view.count_colours();
        drop(view);
        let Finished::Stats { stats, .. } = work() else {
            panic!("交回来的不是颜色统计")
        };
        assert!(stats.is_none(), "面板没了，不必数");
    }
}
