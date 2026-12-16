use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use super::*;
use crate::encode::{self, Format, Frame, Options};

// ---------- 零件 ----------

fn solid(w: usize, h: usize, argb: u32) -> Bitmap {
    Bitmap::from_argb(w, h, vec![argb; w * h], argb >> 24 == 0xFF)
}

fn size_of(bmp: &Bitmap) -> (usize, usize) {
    (bmp.w, bmp.h)
}

fn file(name: &str) -> Source {
    Source::file(name)
}

fn ready(w: usize, h: usize) -> Slot {
    Slot::Ready(Arc::new(solid(w, h, 0xFF336699)))
}

fn done(src: &Source, side: usize, slot: Slot) -> Done {
    Done {
        src: src.clone(),
        stamp: None,
        side,
        slot,
        from: (0, 0),
        badge: None,
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-thumbs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---------- 缩小 ----------

#[test]
fn a_big_picture_is_scaled_so_its_long_side_is_the_asked_one() {
    assert_eq!(
        size_of(&shrink(solid(1000, 500, 0xFF000000), 100)),
        (100, 50)
    );
    assert_eq!(
        size_of(&shrink(solid(500, 1000, 0xFF000000), 100)),
        (50, 100)
    );
    assert_eq!(size_of(&shrink(solid(300, 300, 0xFF000000), 64)), (64, 64));
    // 缩得不多（不到 4 倍）与缩得很多，走的滤波不同，尺寸的规矩一样
    assert_eq!(size_of(&shrink(solid(150, 90, 0xFF000000), 100)), (100, 60));
    assert_eq!(
        size_of(&shrink(solid(6000, 4000, 0xFF000000), 150)),
        (150, 100)
    );
}

#[test]
fn a_picture_that_is_not_bigger_is_left_as_it_is() {
    for (w, h) in [(80, 60), (100, 60), (100, 100), (1, 1), (60, 80)] {
        let kept = shrink(solid(w, h, 0xFF123456), 100);
        assert_eq!(size_of(&kept), (w, h), "{w}×{h}");
        assert!(kept.px.iter().all(|&p| p == 0xFF123456));
    }
}

#[test]
fn extreme_shapes_keep_at_least_one_pixel_on_the_short_side() {
    assert_eq!(size_of(&shrink(solid(4000, 10, 0xFF000000), 100)), (100, 1));
    assert_eq!(size_of(&shrink(solid(10, 4000, 0xFF000000), 100)), (1, 100));
}

#[test]
fn an_empty_picture_does_not_divide_by_zero() {
    let empty = Bitmap::from_argb(0, 0, Vec::new(), true);
    assert_eq!(size_of(&shrink(empty, 64)), (0, 0));
}

#[test]
fn a_solid_colour_stays_exactly_that_colour() {
    for side in [40, 64, 150] {
        let small = shrink(solid(640, 480, 0xFF336699), side);
        assert!(
            small.px.iter().all(|&p| p == 0xFF336699),
            "边长 {side} 缩出了别的颜色"
        );
        assert!(small.opaque);
    }
}

#[test]
fn transparency_survives_the_shrinking() {
    // 预乘的半透明像素：缩小之后还是同一个值，也还记着“不是全不透明”
    let px = 0x80402010;
    let small = shrink(solid(400, 400, px), 50);
    assert_eq!(size_of(&small), (50, 50));
    assert!(small.px.iter().all(|&p| p == px));
    assert!(!small.opaque);
}

#[test]
fn the_asked_side_is_kept_within_sane_limits() {
    // 小得没法看：按下限算
    assert_eq!(
        size_of(&shrink(solid(100, 100, 0xFF000000), 1)),
        (MIN_SIDE, MIN_SIDE)
    );
    // 大得离谱：按上限算，小图原样
    assert_eq!(
        size_of(&shrink(solid(100, 100, 0xFF000000), 1 << 30)),
        (100, 100)
    );
    let huge = shrink(solid(MAX_SIDE + 500, 10, 0xFF000000), 1 << 30);
    assert_eq!(huge.w, MAX_SIDE);
}

// ---------- 真正去解码 ----------

/// 左上红、右上绿、左下蓝、右下白的 `w`×`h` 的 PNG。
fn quadrants_png(w: usize, h: usize) -> Vec<u8> {
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            px.push(match (x < w / 2, y < h / 2) {
                (true, true) => 0xFFFF0000,
                (false, true) => 0xFF00FF00,
                (true, false) => 0xFF0000FF,
                (false, false) => 0xFFFFFFFF,
            });
        }
    }
    let bmp = Bitmap::from_argb(w, h, px, true);
    let frame = Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    };
    encode::encode(&[frame], Format::Png, &Options::default()).unwrap()
}

#[test]
fn a_real_picture_becomes_a_small_one_with_the_same_look() {
    let dir = TempDir::new("real");
    let path = dir.write("quad.png", &quadrants_png(400, 200));
    let (thumb, from, badge) = make(&Source::file(&path), 50).unwrap();
    assert_eq!(badge, None, "静态图没有角标");
    assert_eq!(size_of(&thumb), (50, 25));
    assert_eq!(from, (400, 200), "原图的尺寸是缩小之前的");
    // 四块的中心还是各自的颜色
    let at = |x: usize, y: usize| thumb.px[y * thumb.w + x];
    assert_eq!(at(12, 6), 0xFFFF0000);
    assert_eq!(at(37, 6), 0xFF00FF00);
    assert_eq!(at(12, 18), 0xFF0000FF);
    assert_eq!(at(37, 18), 0xFFFFFFFF);
}

#[test]
fn a_picture_that_is_missing_or_not_a_picture_is_an_error_not_a_panic() {
    let dir = TempDir::new("bad");
    let missing = dir.0.join("nothing.png");
    assert!(make(&Source::file(&missing), 64).is_err());
    let text = dir.write("fake.png", b"this is not a picture at all");
    assert!(make(&Source::file(&text), 64).is_err());
    let empty = dir.write("empty.png", b"");
    assert!(make(&Source::file(&empty), 64).is_err());
}

#[test]
#[cfg(feature = "gif")]
fn an_animation_is_badged_with_its_format_and_frame_count() {
    let dir = TempDir::new("badge-anim");
    let path = dir.write("anim.gif", include_bytes!("../../tests/fixtures/anim.gif"));
    let (_, _, badge) = make(&Source::file(&path), 50).unwrap();
    assert_eq!(
        badge,
        Some(Badge::Animated {
            frames: 3,
            format: "GIF"
        })
    );
    assert_eq!(badge.unwrap().text(), "GIF·3", "格式名是专名，不译");
}

#[test]
#[cfg(feature = "tiff")]
fn a_paged_document_is_badged_with_its_page_count() {
    let dir = TempDir::new("badge-paged");
    let path = dir.write(
        "pages.tif",
        include_bytes!("../../tests/fixtures/pages-mixed.tif"),
    );
    let (_, _, badge) = make(&Source::file(&path), 50).unwrap();
    assert_eq!(badge, Some(Badge::Paged { pages: 2 }));
}

#[test]
fn the_badge_text_inflects_with_the_page_count_in_english() {
    use crate::i18n::{with_lang, Lang};
    with_lang(Lang::En, || {
        assert_eq!(Badge::Paged { pages: 1 }.text(), "1 page");
        assert_eq!(Badge::Paged { pages: 12 }.text(), "12 pages");
    });
    assert_eq!(Badge::Paged { pages: 12 }.text(), "12 页");
}

// ---------- 缓存 ----------

const SIDE: usize = 64;

/// 一条缩略图占的记账字节数（`w`×`h` 的位图）。
fn cost(w: usize, h: usize) -> usize {
    ready(w, h).bytes()
}

/// 指纹取自真实文件的一份结果。
fn done_for_file(src: &Source, side: usize) -> Done {
    let mut result = done(src, side, ready(8, 8));
    result.stamp = stamp_of(src);
    assert!(result.stamp.is_some(), "{src:?} 该有指纹");
    result
}

#[test]
fn a_stored_thumbnail_can_be_looked_at_and_is_fresh() {
    let mut cache = Cache::new(1 << 20);
    let src = file("a.png");
    assert!(cache.peek(&src, SIDE).is_none());
    assert!(!cache.fresh(&src, SIDE));
    cache.put(done(&src, SIDE, ready(40, 30)), &[]);
    assert!(matches!(cache.peek(&src, SIDE), Some(Slot::Ready(bmp)) if size_of(bmp) == (40, 30)));
    // 不来自文件的图（指纹是 None）永远有效
    assert!(cache.fresh(&src, SIDE));
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.bytes(), cost(40, 30));
}

#[test]
fn what_the_thumbnail_learned_about_the_original_stays_with_it() {
    let mut cache = Cache::new(1 << 20);
    let src = file("a.png");
    assert_eq!(cache.about(&src), None, "还没做");
    let mut first = done(&src, SIDE, ready(40, 30));
    first.from = (4000, 3000);
    cache.put(first, &[]);
    let known = About {
        from: (4000, 3000),
        stamp: None,
        badge: None,
    };
    assert_eq!(cache.about(&src), Some(known));
    // 别的大小也做好了：说的还是同一张原图
    let mut second = done(&src, 160, ready(160, 120));
    second.from = (4000, 3000);
    cache.put(second, &[]);
    assert_eq!(cache.about(&src), Some(known));
    cache.remove(&src);
    assert_eq!(cache.about(&src), None, "缩略图丢了，记着的也一起没了");
}

#[test]
fn a_failure_has_nothing_to_say_about_the_original_but_a_success_of_another_size_does() {
    let mut cache = Cache::new(1 << 20);
    let src = file("odd.png");
    cache.put(done(&src, 64, Slot::Failed("坏了".into())), &[]);
    assert_eq!(cache.about(&src), None);
    let mut good = done(&src, 160, ready(160, 120));
    good.from = (1600, 1200);
    cache.put(good, &[]);
    assert_eq!(cache.about(&src).map(|a| a.from), Some((1600, 1200)));
}

#[test]
fn the_files_fingerprint_comes_back_with_the_original_size() {
    let dir = TempDir::new("about");
    let path = dir.write("about.png", b"x");
    let src = Source::file(&path);
    let mut cache = Cache::new(1 << 20);
    let mut result = done_for_file(&src, SIDE);
    result.from = (8, 8);
    let stamp = result.stamp;
    cache.put(result, &[]);
    assert_eq!(
        cache.about(&src),
        Some(About {
            from: (8, 8),
            stamp,
            badge: None,
        })
    );
}

#[test]
fn failures_are_remembered_too() {
    let mut cache = Cache::new(1 << 20);
    let src = file("bad.png");
    cache.put(done(&src, SIDE, Slot::Failed("坏了".into())), &[]);
    assert!(matches!(cache.peek(&src, SIDE), Some(Slot::Failed(why)) if why == "坏了"));
    assert!(cache.fresh(&src, SIDE));
}

#[test]
fn one_picture_keeps_each_size_apart() {
    let mut cache = Cache::new(1 << 20);
    let src = file("a.png");
    cache.put(done(&src, 64, ready(64, 48)), &[]);
    cache.put(done(&src, 160, ready(160, 120)), &[]);
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.bytes(), cost(64, 48) + cost(160, 120));
    assert!(matches!(cache.peek(&src, 64), Some(Slot::Ready(b)) if b.w == 64));
    assert!(matches!(cache.peek(&src, 160), Some(Slot::Ready(b)) if b.w == 160));
    // 没做过的大小就是没有
    assert!(cache.peek(&src, 96).is_none());
    assert!(!cache.fresh(&src, 96));
    // 同一种大小再来一份：顶替，不重复记账
    cache.put(done(&src, 64, ready(32, 24)), &[]);
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.bytes(), cost(32, 24) + cost(160, 120));
    // 丢一个文件，各种大小一起丢
    cache.remove(&src);
    assert_eq!((cache.len(), cache.bytes()), (0, 0));
    // 没有的再删一次：什么也不发生
    cache.remove(&src);
    assert_eq!(cache.bytes(), 0);
}

#[test]
fn a_size_not_made_yet_can_borrow_the_nearest_one_that_is() {
    let mut cache = Cache::new(1 << 20);
    let src = file("a.png");
    // 什么都没有：没得借
    assert!(cache.nearest(&src, 160).is_none());
    cache.put(done(&src, 64, ready(64, 48)), &[]);
    cache.put(done(&src, 160, ready(160, 120)), &[]);
    // 要的大小有现成的：就是它（连同它是按多大的边长做的）
    assert!(matches!(cache.nearest(&src, 160), Some((160, Slot::Ready(b))) if b.w == 160));
    // 没有：取差得最少的那一种（两头各偏一点，看谁近）
    assert!(matches!(cache.nearest(&src, 176), Some((160, Slot::Ready(b))) if b.w == 160));
    assert!(matches!(cache.nearest(&src, 80), Some((64, Slot::Ready(b))) if b.w == 64));
    assert!(matches!(cache.nearest(&src, 4000), Some((160, Slot::Ready(b))) if b.w == 160));
    // 借不会算一次使用，也不核对文件：什么都没变
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.bytes(), cost(64, 48) + cost(160, 120));
}

#[test]
fn a_failure_is_not_worth_borrowing() {
    let mut cache = Cache::new(1 << 20);
    let src = file("bad.png");
    cache.put(done(&src, 64, Slot::Failed("坏了".into())), &[]);
    assert!(cache.nearest(&src, 64).is_none());
    assert!(cache.nearest(&src, 160).is_none());
    // 别的大小做成了就借那一个，不管离得多远
    cache.put(done(&src, 256, ready(256, 256)), &[]);
    assert!(matches!(cache.nearest(&src, 64), Some((256, Slot::Ready(b))) if b.w == 256));
    // 别的图的不借
    assert!(cache.nearest(&file("other.png"), 64).is_none());
}

#[test]
fn a_file_changed_after_its_thumbnail_was_made_makes_the_thumbnail_stale() {
    let dir = TempDir::new("stale");
    let path = dir.write("a.png", b"first version");
    let src = Source::file(&path);
    let mut cache = Cache::new(1 << 20);
    cache.put(done_for_file(&src, SIDE), &[]);
    assert!(cache.fresh(&src, SIDE));

    // 长度变了
    fs::write(&path, b"a longer second version").unwrap();
    assert!(!cache.fresh(&src, SIDE), "文件变了，缩略图该作废");
    assert!(cache.peek(&src, SIDE).is_none(), "作废的要丢掉");
    assert_eq!(cache.bytes(), 0);
}

#[test]
fn a_new_modification_time_alone_also_makes_it_stale() {
    let dir = TempDir::new("mtime");
    let path = dir.write("a.png", b"same length");
    let src = Source::file(&path);
    let mut cache = Cache::new(1 << 20);
    cache.put(done_for_file(&src, SIDE), &[]);

    let later = SystemTime::now() + Duration::from_secs(3600);
    let handle = fs::File::options().write(true).open(&path).unwrap();
    handle.set_modified(later).unwrap();
    drop(handle);
    assert!(!cache.fresh(&src, SIDE));
}

#[test]
fn a_stale_picture_takes_every_size_with_it() {
    let dir = TempDir::new("sizes");
    let path = dir.write("a.png", b"first version");
    let src = Source::file(&path);
    let mut cache = Cache::new(1 << 20);
    cache.put(done_for_file(&src, 64), &[]);
    fs::write(&path, b"second, longer version").unwrap();
    // 文件变了之后做的新一份（另一种大小）进来：旧文件的那份不能留着
    cache.put(done_for_file(&src, 160), &[]);
    assert!(cache.peek(&src, 64).is_none(), "旧版本的缩略图该一并丢掉");
    assert!(cache.peek(&src, 160).is_some());
    assert_eq!(cache.len(), 1);
}

#[test]
fn the_longest_unused_go_first_when_over_budget() {
    let each = cost(10, 10);
    let mut cache = Cache::new(each * 3);
    let (a, b, c, d) = (file("a.png"), file("b.png"), file("c.png"), file("d.png"));
    for src in [&a, &b, &c] {
        cache.put(done(src, SIDE, ready(10, 10)), &[]);
    }
    assert_eq!(cache.len(), 3);
    // 用一下 a：最久没用的成了 b
    assert!(cache.fresh(&a, SIDE));
    cache.put(done(&d, SIDE, ready(10, 10)), &[]);
    assert_eq!(cache.len(), 3);
    assert!(cache.peek(&b, SIDE).is_none(), "最久没用的 b 该被淘汰");
    for kept in [&a, &c, &d] {
        assert!(cache.peek(kept, SIDE).is_some());
    }
    assert!(cache.bytes() <= each * 3);
}

#[test]
fn eviction_looks_at_every_size_of_every_picture() {
    let each = cost(10, 10);
    let mut cache = Cache::new(each * 2);
    let (a, b) = (file("a.png"), file("b.png"));
    cache.put(done(&a, 64, ready(10, 10)), &[]);
    cache.put(done(&a, 160, ready(10, 10)), &[]);
    // 超了：最久没用的是 a 的 64 那份，a 的 160 与 b 留下
    cache.put(done(&b, 64, ready(10, 10)), &[]);
    assert!(cache.peek(&a, 64).is_none());
    assert!(cache.peek(&a, 160).is_some());
    assert!(cache.peek(&b, 64).is_some());
    assert_eq!(cache.len(), 2);
}

#[test]
fn pinned_thumbnails_are_never_evicted() {
    let each = cost(10, 10);
    let mut cache = Cache::new(each * 2);
    let (a, b, c) = (file("a.png"), file("b.png"), file("c.png"));
    cache.put(done(&a, SIDE, ready(10, 10)), &[]);
    cache.put(done(&b, SIDE, ready(10, 10)), &[]);
    // a 是最久没用的，但眼前正画着它
    cache.put(done(&c, SIDE, ready(10, 10)), &[&a]);
    assert!(cache.peek(&a, SIDE).is_some(), "正在画的不能淘汰");
    assert!(cache.peek(&b, SIDE).is_none());
    assert!(cache.peek(&c, SIDE).is_some());
}

#[test]
fn everything_pinned_may_go_over_budget_rather_than_vanish() {
    let each = cost(10, 10);
    let mut cache = Cache::new(each);
    let (a, b) = (file("a.png"), file("b.png"));
    cache.put(done(&a, SIDE, ready(10, 10)), &[]);
    cache.put(done(&b, SIDE, ready(10, 10)), &[&a, &b]);
    assert_eq!(cache.len(), 2);
}

#[test]
fn lowering_the_budget_evicts_at_once() {
    let each = cost(10, 10);
    let mut cache = Cache::new(each * 4);
    let names = ["a.png", "b.png", "c.png", "d.png"].map(file);
    for src in &names {
        cache.put(done(src, SIDE, ready(10, 10)), &[]);
    }
    cache.set_budget(each * 2, &[&names[0]]);
    assert!(cache.bytes() <= each * 2);
    assert!(cache.peek(&names[0], SIDE).is_some(), "钉着的留下");
    assert!(cache.peek(&names[3], SIDE).is_some(), "最近放进来的留下");
    assert_eq!(cache.len(), 2);
}

#[test]
fn putting_the_same_picture_again_replaces_it_without_double_counting() {
    let mut cache = Cache::new(1 << 20);
    let src = file("a.png");
    cache.put(done(&src, SIDE, ready(10, 10)), &[]);
    cache.put(done(&src, SIDE, ready(20, 20)), &[]);
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.bytes(), cost(20, 20));
}

// ---------- 后台线程 ----------

/// 解码器调用记录：（名字，边长）。
static CALLS: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
/// 已放行的“门”。各测试用自己的前缀，互不干扰。
static OPEN_GATES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn open_gate(prefix: &str) {
    OPEN_GATES.lock().unwrap().push(prefix.to_owned());
}

fn gate_is_open(name: &str) -> bool {
    let prefix = name.split("-gate").next().unwrap_or("");
    OPEN_GATES.lock().unwrap().iter().any(|g| g == prefix)
}

/// 记录调用；名字含 `-gate` 的要等对应前缀被放行；含 `bad` 的失败；`boom-` 开头的 panic。
fn fake(src: &Source, side: usize) -> Result<Made, String> {
    let name = src.label();
    CALLS.lock().unwrap().push((name.clone(), side));
    let started = Instant::now();
    while name.contains("-gate")
        && !gate_is_open(&name)
        && started.elapsed() < Duration::from_secs(5)
    {
        std::thread::sleep(Duration::from_millis(2));
    }
    if name.starts_with("boom-") {
        panic!("{name} 炸了");
    }
    if name.contains("bad") {
        return Err(format!("{name} 坏了"));
    }
    Ok((solid(side.min(8), 3, 0xFF112233), FAKE_ORIGINAL, None))
}

/// `fake` 声称原图有多大。
const FAKE_ORIGINAL: (usize, usize) = (640, 480);

fn calls_of(prefix: &str) -> Vec<(String, usize)> {
    CALLS
        .lock()
        .unwrap()
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .cloned()
        .collect()
}

fn wait_until_called(prefix: &str) {
    let started = Instant::now();
    // 线程的优先级调低了：整个工作区的测试一起跑、CPU 吃满时，它可能好几秒轮不到
    while calls_of(prefix).is_empty() && started.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!calls_of(prefix).is_empty(), "{prefix} 没有开始做");
}

fn engine(workers: usize) -> (Thumbs, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = wakes.clone();
    let thumbs = Thumbs::with_maker(
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
        },
        fake,
        workers,
        None,
    );
    (thumbs, wakes)
}

fn collect(thumbs: &Thumbs, want: usize) -> Vec<Done> {
    let started = Instant::now();
    let mut got = Vec::new();
    while got.len() < want && started.elapsed() < Duration::from_secs(30) {
        got.extend(thumbs.poll());
        std::thread::sleep(Duration::from_millis(2));
    }
    got
}

fn names(done: &[Done]) -> Vec<String> {
    done.iter().map(|d| d.src.label()).collect()
}

#[test]
fn results_come_back_with_their_side_and_wake_the_main_thread() {
    let (thumbs, wakes) = engine(2);
    thumbs.want(&[file("deliver-ok.png"), file("deliver-bad.png")], 96);
    let mut got = collect(&thumbs, 2);
    assert_eq!(got.len(), 2);
    got.sort_by_key(|d| d.src.label());
    assert_eq!(names(&got), ["deliver-bad.png", "deliver-ok.png"]);
    assert!(got.iter().all(|d| d.side == 96));
    assert!(matches!(&got[0].slot, Slot::Failed(why) if why == "deliver-bad.png 坏了"));
    assert!(matches!(&got[1].slot, Slot::Ready(bmp) if size_of(bmp) == (8, 3)));
    assert_eq!(got[1].from, FAKE_ORIGINAL, "做好的带着原图的尺寸");
    assert_eq!(got[0].from, (0, 0), "做不出来的没有尺寸可报");
    assert!(wakes.load(Ordering::SeqCst) >= 2);
}

#[test]
fn the_files_fingerprint_is_taken_before_making() {
    let dir = TempDir::new("stamp");
    let path = dir.write("stamp-a.png", b"whatever");
    let (thumbs, _) = engine(1);
    thumbs.want(&[Source::file(&path)], 64);
    let got = collect(&thumbs, 1);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].stamp, stamp_of(&Source::file(&path)));
    assert!(got[0].stamp.is_some());
}

#[test]
fn a_panicking_maker_fails_that_file_only_and_the_worker_lives_on() {
    let (thumbs, _) = engine(1);
    thumbs.want(&[file("boom-1.png"), file("after-boom-1.png")], 64);
    let got = collect(&thumbs, 2);
    assert_eq!(got.len(), 2, "panic 之后线程没有继续");
    let boom = got.iter().find(|d| d.src.label() == "boom-1.png").unwrap();
    assert!(
        matches!(&boom.slot, Slot::Failed(why) if why.contains("boom-1.png 炸了")),
        "panic 应变成这一张的失败原因"
    );
    let after = got
        .iter()
        .find(|d| d.src.label() == "after-boom-1.png")
        .unwrap();
    assert!(matches!(after.slot, Slot::Ready(_)));
}

#[test]
fn one_worker_goes_through_the_list_in_the_order_given() {
    let (thumbs, _) = engine(1);
    let order: Vec<Source> = (0..6).map(|i| file(&format!("order-{i}.png"))).collect();
    thumbs.want(&order, 64);
    let got = collect(&thumbs, 6);
    assert_eq!(
        names(&got),
        (0..6).map(|i| format!("order-{i}.png")).collect::<Vec<_>>()
    );
}

#[test]
fn a_new_list_replaces_the_one_that_has_not_started() {
    let (thumbs, _) = engine(1);
    // 唯一的线程先被门卡住，随后排进去的名单可以被整体替换
    thumbs.want(&[file("swap-gate.png")], 64);
    wait_until_called("swap-gate");
    thumbs.want(&[file("swap-old1.png"), file("swap-old2.png")], 64);
    thumbs.want(&[file("swap-new.png")], 64);
    open_gate("swap");
    let got = collect(&thumbs, 2);
    let done = names(&got);
    assert!(done.contains(&"swap-gate.png".to_string()), "{done:?}");
    assert!(done.contains(&"swap-new.png".to_string()), "{done:?}");
    assert!(calls_of("swap-old").is_empty(), "被换掉的名单不该去做");
}

#[test]
fn a_file_being_made_is_not_queued_again() {
    let (thumbs, _) = engine(2);
    thumbs.want(&[file("dup-gate.png")], 64);
    wait_until_called("dup-gate");
    // 正在做的又出现在新名单里：不重复排
    thumbs.want(&[file("dup-gate.png"), file("dup-next.png")], 64);
    open_gate("dup");
    let got = collect(&thumbs, 2);
    assert_eq!(got.len(), 2);
    std::thread::sleep(Duration::from_millis(60));
    assert!(thumbs.poll().is_empty(), "不应有多余的结果");
    assert_eq!(calls_of("dup-gate").len(), 1);
}

#[test]
fn the_side_asked_for_last_is_the_one_used_for_files_not_started() {
    let (thumbs, _) = engine(1);
    thumbs.want(&[file("side-gate.png")], 64);
    wait_until_called("side-gate");
    thumbs.want(&[file("side-later.png")], 200);
    open_gate("side");
    let got = collect(&thumbs, 2);
    assert_eq!(got.len(), 2);
    let side_of = |name: &str| got.iter().find(|d| d.src.label() == name).unwrap().side;
    assert_eq!(side_of("side-gate.png"), 64, "已经开始的按开始时的边长");
    assert_eq!(side_of("side-later.png"), 200);
    assert_eq!(
        calls_of("side-later"),
        [("side-later.png".to_string(), 200)]
    );
}

#[test]
fn an_empty_list_clears_the_queue() {
    let (thumbs, _) = engine(1);
    thumbs.want(&[file("clear-gate.png")], 64);
    wait_until_called("clear-gate");
    thumbs.want(&[file("clear-a.png"), file("clear-b.png")], 64);
    thumbs.want(&[], 64);
    open_gate("clear");
    let got = collect(&thumbs, 1);
    assert_eq!(names(&got), ["clear-gate.png"]);
    std::thread::sleep(Duration::from_millis(60));
    assert!(calls_of("clear-a").is_empty() && calls_of("clear-b").is_empty());
}

#[test]
fn dropping_the_engine_lets_the_workers_go() {
    let (thumbs, _) = engine(2);
    thumbs.want(&[file("drop-ok.png")], 64);
    assert_eq!(collect(&thumbs, 1).len(), 1);
    // 不该卡住，也不该 panic
    drop(thumbs);
}

#[test]
fn the_default_worker_count_is_small_but_never_zero() {
    let n = workers();
    assert!((2..=4).contains(&n), "{n}");
}

// ---------- 落盘缓存的管线集成 ----------

/// 带角标的 fake：记录调用，交回固定尺寸与 GIF 角标。
fn fake_badged(src: &Source, _side: usize) -> Result<Made, String> {
    CALLS.lock().unwrap().push((src.label(), 0));
    Ok((
        solid(8, 3, 0xFF112233),
        FAKE_ORIGINAL,
        Some(Badge::Animated {
            frames: 5,
            format: "GIF",
        }),
    ))
}

/// 第二轮的 maker：盘要真的顶用，它一次都不该被调用；调用了就记下，断言会抓出来。
fn unexpected(src: &Source, _side: usize) -> Result<Made, String> {
    CALLS
        .lock()
        .unwrap()
        .push((format!("unexpected:{}", src.label()), 0));
    Err("不该解码：盘上该全命中".to_string())
}

fn with_disk(make: Make, disk_dir: &std::path::Path) -> Thumbs {
    Thumbs::with_maker(
        || {},
        make,
        2,
        Some(disk::Disk::new(disk_dir.to_path_buf(), 1 << 20)),
    )
}

fn entry_count(disk_dir: &std::path::Path) -> usize {
    fs::read_dir(disk_dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_str().is_some_and(|n| n.ends_with(".pkth")))
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn the_second_run_is_served_by_the_disk_without_decoding() {
    let dir = TempDir::new("disk-pipeline");
    let pics = dir.path().join("pics");
    fs::create_dir_all(&pics).unwrap();
    let path = pics.join("disk-hit.png");
    fs::write(&path, b"whatever").unwrap();
    let src = Source::file(&path);
    let disk_dir = dir.path().join("cache").join("thumbs");

    // 第一轮（相当于第一次开程序）：maker 被调用，成果落盘
    let first = with_disk(fake_badged, &disk_dir);
    first.want(std::slice::from_ref(&src), 96);
    let got = collect(&first, 1);
    assert_eq!(got.len(), 1);
    assert!(matches!(got[0].slot, Slot::Ready(_)));
    assert_eq!(entry_count(&disk_dir), 1, "做好的要落到盘上");
    drop(first);

    // 第二轮（相当于关掉再开）：同一个盘目录，maker 一次都不该被调用。
    // 数的是 unexpected 推的条目——CALLS 是全体并行测试共用的，总长会被别家测试撑大，
    // 只有这个测试用 unexpected 这个 maker，带它前缀的条目只会来自这一轮（macOS CI 上踩过竞态）
    let second = with_disk(unexpected, &disk_dir);
    second.want(std::slice::from_ref(&src), 96);
    let got = collect(&second, 1);
    assert_eq!(got.len(), 1);
    assert!(
        matches!(got[0].slot, Slot::Ready(_)),
        "盘上取回的要是做好的"
    );
    assert_eq!(got[0].from, FAKE_ORIGINAL, "原图尺寸从盘上复活");
    assert_eq!(
        got[0].badge,
        Some(Badge::Animated {
            frames: 5,
            format: "GIF"
        }),
        "角标从盘上复活，不用重解码"
    );
    let decodes = CALLS
        .lock()
        .unwrap()
        .iter()
        .filter(|(label, _)| label.starts_with("unexpected:"))
        .count();
    assert_eq!(decodes, 0, "第二轮一次解码都不该有");
}

#[test]
fn failures_stay_in_memory_and_are_never_persisted() {
    let dir = TempDir::new("disk-failures");
    let pics = dir.path().join("pics");
    fs::create_dir_all(&pics).unwrap();
    // fake 对名字里带 bad 的失败；文件要真的存在，指纹才拿得到
    let path = pics.join("disk-bad.png");
    fs::write(&path, b"whatever").unwrap();
    let src = Source::file(&path);
    let disk_dir = dir.path().join("cache").join("thumbs");

    let first = with_disk(fake, &disk_dir);
    first.want(std::slice::from_ref(&src), 96);
    let got = collect(&first, 1);
    assert_eq!(got.len(), 1);
    assert!(matches!(got[0].slot, Slot::Failed(_)));
    assert_eq!(
        entry_count(&disk_dir),
        0,
        "做不出来的不落盘：重试成本与没有缓存一样"
    );
    drop(first);

    // 第二轮：它还得再失败一次（而不是被盘上什么坏东西骗到）
    let second = with_disk(fake, &disk_dir);
    second.want(&[src], 96);
    let got = collect(&second, 1);
    assert_eq!(got.len(), 1);
    assert!(matches!(got[0].slot, Slot::Failed(_)));
}
