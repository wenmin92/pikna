use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use pikna_raster::Bitmap;

use super::*;
use crate::encode::{self, Format, Frame, Options};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-hub-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// 写一张纯色的 PNG，返回它的来源。
    fn png(&self, name: &str, w: usize, h: usize) -> Source {
        let bmp = Bitmap::from_argb(w, h, vec![0xFF336699; w * h], true);
        let frame = Frame {
            bmp: &bmp,
            delay: Duration::ZERO,
        };
        let data = encode::encode(&[frame], Format::Png, &Options::default()).unwrap();
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        Source::file(&path)
    }

    fn garbage(&self, name: &str) -> Source {
        let path = self.0.join(name);
        fs::write(&path, b"this is not a picture").unwrap();
        Source::file(&path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn hub() -> (Hub, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = wakes.clone();
    let hub = Hub::new(
        move || {
            counted.fetch_add(1, Ordering::SeqCst);
        },
        64 << 20,
        None,
    );
    (hub, wakes)
}

/// 收满 `want` 张（最多等 30 秒），返回实际收到的张数。
fn collect(hub: &mut Hub, want: usize) -> usize {
    let started = Instant::now();
    let mut got = 0;
    while got < want && started.elapsed() < Duration::from_secs(30) {
        let before = hub.cache.len();
        if hub.drain(&[]) {
            got += hub.cache.len().saturating_sub(before).max(1);
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    got
}

/// 等一会儿，看有没有多出来的结果。
fn nothing_more(hub: &mut Hub) -> bool {
    std::thread::sleep(Duration::from_millis(120));
    !hub.drain(&[])
}

fn ready_size(hub: &Hub, src: &Source, side: usize) -> Option<(usize, usize)> {
    match hub.peek(src, side) {
        Some(Slot::Ready(bmp)) => Some((bmp.w, bmp.h)),
        _ => None,
    }
}

#[test]
fn asked_pictures_are_made_in_the_background_and_end_up_in_the_cache() {
    let dir = TempDir::new("make");
    let list = vec![
        dir.png("a.png", 200, 100),
        dir.png("b.png", 100, 200),
        dir.png("c.png", 50, 50),
    ];
    let (mut hub, wakes) = hub();
    assert!(hub.peek(&list[0], 64).is_none(), "没人要过就没有");
    hub.ask(list.clone(), 64);
    assert_eq!(collect(&mut hub, 3), 3);
    assert_eq!(ready_size(&hub, &list[0], 64), Some((64, 32)));
    assert_eq!(ready_size(&hub, &list[1], 64), Some((32, 64)));
    // 本来就小：不放大
    assert_eq!(ready_size(&hub, &list[2], 64), Some((50, 50)));
    assert!(wakes.load(Ordering::SeqCst) >= 3, "做好一张就叫醒一次");
    // 没做过的边长就是没有
    assert!(hub.peek(&list[0], 128).is_none());
}

#[test]
fn what_is_already_in_the_cache_is_not_made_again() {
    let dir = TempDir::new("again");
    let list = vec![dir.png("a.png", 200, 100), dir.png("b.png", 100, 100)];
    let (mut hub, _) = hub();
    hub.ask(list.clone(), 64);
    assert_eq!(collect(&mut hub, 2), 2);
    // 换个名单又包含它们：缓存里有效的不再做
    hub.touch();
    hub.ask(list.clone(), 64);
    assert!(nothing_more(&mut hub));
    // 同一份名单再问一遍也是
    hub.ask(list, 64);
    assert!(nothing_more(&mut hub));
}

#[test]
fn a_changed_file_is_made_again_after_a_touch() {
    let dir = TempDir::new("changed");
    let src = dir.png("a.png", 200, 100);
    let (mut hub, _) = hub();
    hub.ask(vec![src.clone()], 64);
    assert_eq!(collect(&mut hub, 1), 1);
    assert_eq!(ready_size(&hub, &src, 64), Some((64, 32)));

    // 文件被换成了另一幅（形状与大小都变了）
    let again = dir.png("a.png", 300, 300);
    assert_eq!(again, src);
    // 还没“碰”之前，缓存里的旧缩略图原样留着
    assert_eq!(ready_size(&hub, &src, 64), Some((64, 32)));
    hub.touch();
    hub.ask(vec![src.clone()], 64);
    assert_eq!(collect(&mut hub, 1), 1);
    assert_eq!(ready_size(&hub, &src, 64), Some((64, 64)));
}

#[test]
fn a_forgotten_file_is_made_again_on_the_next_ask() {
    let dir = TempDir::new("forget");
    let src = dir.png("a.png", 200, 100);
    let (mut hub, _) = hub();
    hub.ask(vec![src.clone()], 64);
    assert_eq!(collect(&mut hub, 1), 1);
    hub.forget(&src);
    assert!(hub.peek(&src, 64).is_none());
    hub.ask(vec![src.clone()], 64);
    assert_eq!(collect(&mut hub, 1), 1);
    assert_eq!(ready_size(&hub, &src, 64), Some((64, 32)));
}

#[test]
fn two_sizes_of_one_picture_live_side_by_side() {
    let dir = TempDir::new("sizes");
    let src = dir.png("a.png", 400, 200);
    let (mut hub, _) = hub();
    hub.ask(vec![src.clone()], 64);
    assert_eq!(collect(&mut hub, 1), 1);
    hub.ask(vec![src.clone()], 128);
    assert_eq!(collect(&mut hub, 1), 1);
    assert_eq!(ready_size(&hub, &src, 64), Some((64, 32)));
    assert_eq!(ready_size(&hub, &src, 128), Some((128, 64)));
}

#[test]
fn a_picture_that_cannot_be_read_is_remembered_as_a_failure() {
    let dir = TempDir::new("bad");
    let bad = dir.garbage("bad.png");
    let (mut hub, _) = hub();
    hub.ask(vec![bad.clone()], 64);
    assert_eq!(collect(&mut hub, 1), 1);
    assert!(matches!(hub.peek(&bad, 64), Some(Slot::Failed(_))));
    // 记着失败：再要不会反复去试
    hub.touch();
    hub.ask(vec![bad], 64);
    assert!(nothing_more(&mut hub));
}

#[test]
fn stopping_drops_what_has_not_started() {
    let dir = TempDir::new("stop");
    let list: Vec<Source> = (0..40)
        .map(|i| dir.png(&format!("{i:02}.png"), 300, 200))
        .collect();
    let (mut hub, _) = hub();
    hub.ask(list, 64);
    hub.stop();
    // 已经在做的会做完，没开始的不做：远远少于 40 张
    std::thread::sleep(Duration::from_millis(400));
    hub.drain(&[]);
    assert!(
        hub.cache.len() < 40,
        "停了之后还是做了 {} 张",
        hub.cache.len()
    );
    // 停了之后可以再要
    let again = vec![dir.png("again.png", 100, 100)];
    hub.ask(again.clone(), 64);
    assert!(collect(&mut hub, 1) >= 1);
    assert!(ready_size(&hub, &again[0], 64).is_some());
}

#[test]
fn without_any_request_there_is_nothing_to_drain_and_no_thread_to_stop() {
    let (mut hub, wakes) = hub();
    assert!(!hub.drain(&[]));
    hub.stop();
    hub.touch();
    hub.ask(Vec::new(), 64);
    assert!(hub.engine.is_none(), "没人要缩略图就不该起后台线程");
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
}

#[test]
fn lowering_the_budget_keeps_the_pinned_ones() {
    let dir = TempDir::new("budget");
    let list: Vec<Source> = (0..6)
        .map(|i| dir.png(&format!("{i}.png"), 100, 100))
        .collect();
    let (mut hub, _) = hub();
    hub.ask(list.clone(), 64);
    assert_eq!(collect(&mut hub, 6), 6);
    hub.set_budget(1, &[&list[2]]);
    assert!(hub.peek(&list[2], 64).is_some(), "钉着的不能淘汰");
    assert_eq!(hub.cache.len(), 1, "其余的都该淘汰");
}
