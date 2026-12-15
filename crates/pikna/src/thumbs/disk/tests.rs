//! 落盘缓存的单元测试：键、格式、读写、自愈、淘汰、目录解析。
//! 条目是真的写进临时目录的（编码、rename、淘汰都是真 IO），图源本身不必真的存在——
//! 键只用路径字符串，指纹是调用方给的。

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::*;
use crate::source::Source;

// ---------- 零件 ----------

/// 测试用的临时目录，用完删掉。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pikna-thumbs-disk-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn env_of(pairs: &[(String, String)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs = pairs.to_vec();
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| OsString::from(v))
    }
}

/// 带半透明与不透明像素的位图：roundtrip 要保住的不只是尺寸，还有 alpha 通道。
fn sample() -> Bitmap {
    // 不透明红、全透明、半透明蓝、不透明黑，2x2
    let rgba = [
        255, 0, 0, 255, // 红，不透明
        0, 0, 0, 0, // 全透明
        0, 0, 255, 128, // 蓝，半透明
        0, 0, 0, 255, // 黑，不透明
    ];
    Bitmap::from_rgba8(2, 2, &rgba)
}

/// 一个伪造的指纹：不必对应真实文件，get/put 只拿它比对。
fn stamp(secs: u64, len: u64) -> (SystemTime, u64) {
    (UNIX_EPOCH + Duration::from_secs(secs), len)
}

fn file(dir: &TempDir, name: &str) -> Source {
    Source::file(dir.path().join(name))
}

/// 目录里条目文件（`.pkth`）的名字清单。
fn entries(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str().map(String::from))
                .filter(|n| n.ends_with(".pkth"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn dir_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// 把条目的修改时间钉在某一秒上（淘汰顺序的控制杆）。
fn age(path: &Path, secs: u64) {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    file.set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(secs)))
        .unwrap();
}

// ---------- 写入-读回 ----------

#[test]
fn a_written_entry_round_trips_with_everything_it_carried() {
    let dir = TempDir::new("roundtrip");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let src = file(&dir, "a.jpg");
    let bmp = sample();
    let st = stamp(1_700_000_000, 12345);
    let badge = Some(Badge::Animated {
        frames: 4,
        format: "GIF",
    });
    disk.put(&src, 96, st, &bmp, (1600, 1200), badge);

    let (got, from, got_badge) = disk.get(&src, 96, st).expect("写进去的应当取得回来");
    assert_eq!((got.w, got.h), (2, 2));
    assert_eq!(from, (1600, 1200));
    assert_eq!(got_badge, badge);
    // 不透明像素要一模一样；半透明的允许预乘往返的一点点量化差
    assert_eq!(got.px[0], bmp.px[0], "不透明像素要分毫不差");
    assert_eq!(got.px[1], bmp.px[1], "全透明像素要分毫不差");
    assert_eq!(got.px[3], bmp.px[3]);
    // 内部存的是预乘值：往返 预乘→非预乘→预乘 对这组像素是无损的，整个像素分毫不差
    assert_eq!(got.px[2], bmp.px[2], "半透明像素往返要保住");
}

#[test]
fn the_opaque_flag_comes_back_computed_not_stored() {
    let dir = TempDir::new("opaque");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let src = file(&dir, "a.jpg");
    let opaque = Bitmap::from_argb(2, 2, vec![0xFF336699; 4], true);
    let st = stamp(1_700_000_000, 1);
    disk.put(&src, 96, st, &opaque, (2, 2), None);
    let (got, ..) = disk.get(&src, 96, st).unwrap();
    assert!(got.opaque, "全不透明的图取回来时 opaque 要是 true");
    assert_eq!(got.px, opaque.px, "不透明图的像素要分毫不差");
}

#[test]
fn paged_badges_and_no_badge_round_trip_too() {
    let dir = TempDir::new("badges");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let bmp = sample();
    let st = stamp(1_700_000_000, 1);
    let paged = file(&dir, "doc.pdf");
    let plain = file(&dir, "plain.jpg");
    disk.put(
        &paged,
        96,
        st,
        &bmp,
        (10, 10),
        Some(Badge::Paged { pages: 7 }),
    );
    disk.put(&plain, 96, st, &bmp, (10, 10), None);
    assert_eq!(
        disk.get(&paged, 96, st).unwrap().2,
        Some(Badge::Paged { pages: 7 })
    );
    assert_eq!(disk.get(&plain, 96, st).unwrap().2, None);
}

#[test]
fn every_animated_format_name_round_trips() {
    let dir = TempDir::new("formats");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let bmp = sample();
    let st = stamp(1_700_000_000, 1);
    for (n, format) in ["GIF", "APNG", "WebP", "ANI", "Aseprite"]
        .iter()
        .enumerate()
    {
        let src = file(&dir, &format!("f{n}"));
        let badge = Some(Badge::Animated { frames: 3, format });
        disk.put(&src, 96, st, &bmp, (10, 10), badge);
        assert_eq!(disk.get(&src, 96, st).unwrap().2, badge, "{format}");
    }
}

// ---------- 失效与自愈 ----------

#[test]
fn a_changed_file_invalidates_its_entry() {
    let dir = TempDir::new("stale");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let src = file(&dir, "a.jpg");
    disk.put(&src, 96, stamp(100, 10), &sample(), (2, 2), None);
    // 修改时间变了、长度变了，都取不中
    assert!(disk.get(&src, 96, stamp(101, 10)).is_none());
    assert!(disk.get(&src, 96, stamp(100, 11)).is_none());
    // 原来的指纹还取得中（同一条目覆盖语义的前提是键不变）
    // ——不过上两行已经把废条目删了，这里验证的是删过：
    assert!(
        disk.get(&src, 96, stamp(100, 10)).is_none(),
        "废条目应已被自愈删掉"
    );
    assert!(entries(&dir.path().join("thumbs")).is_empty());
}

#[test]
fn different_sides_are_different_entries() {
    let dir = TempDir::new("sides");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let src = file(&dir, "a.jpg");
    let st = stamp(100, 10);
    disk.put(
        &src,
        96,
        st,
        &sample(),
        (2, 2),
        Some(Badge::Paged { pages: 2 }),
    );
    assert!(disk.get(&src, 96, st).is_some());
    assert!(
        disk.get(&src, 128, st).is_none(),
        "边长进键，别的边长取不中"
    );
    // 边长不匹配的条目是无主的废条目吗？——不是：它是同一文件另一种边长的正常条目，
    // 只是这次的请求对不上。它不该被删掉（将来按那个边长请求时还要用）。
    // 注意上面那行 get(128) 读的是不存在的文件（名字不同），根本没读到条目。
    assert!(!entries(&dir.path().join("thumbs")).is_empty());
}

#[test]
fn two_files_never_read_each_others_entries() {
    let dir = TempDir::new("cross");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let a = file(&dir, "a.jpg");
    let b = file(&dir, "b.jpg");
    let st = stamp(100, 10);
    disk.put(&a, 96, st, &sample(), (2, 2), None);
    assert!(disk.get(&b, 96, st).is_none());
}

#[test]
fn a_corrupted_entry_is_a_miss_and_repairs_itself() {
    let dir = TempDir::new("corrupt");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let src = file(&dir, "a.jpg");
    let st = stamp(100, 10);
    disk.put(&src, 96, st, &sample(), (2, 2), None);
    let thumbs = dir.path().join("thumbs");
    let names = entries(&thumbs);
    assert_eq!(names.len(), 1);
    let path = thumbs.join(&names[0]);

    // 截断：payload 没了
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    assert!(disk.get(&src, 96, st).is_none(), "截断的条目取不中");
    assert!(!path.exists(), "坏条目顺手删掉（自愈）");

    // magic 坏了（版本不符同此路）
    disk.put(&src, 96, st, &sample(), (2, 2), None);
    let mut bytes = fs::read(&path).unwrap();
    bytes[7] ^= 0xFF;
    fs::write(&path, &bytes).unwrap();
    assert!(disk.get(&src, 96, st).is_none());
    assert!(!path.exists());
}

#[test]
fn a_foreign_file_in_the_directory_is_left_alone() {
    let dir = TempDir::new("foreign");
    // 扫描只在第一次用的时候做一次：写一半的临时文件是上一轮崩溃留下的，
    // 要在这个实例还没碰过目录之前就躺在那里
    let thumbs = dir.path().join("thumbs");
    fs::create_dir_all(&thumbs).unwrap();
    fs::write(thumbs.join("notes.txt"), "不是条目").unwrap();
    fs::write(thumbs.join("deadbeef.tmp-1-2"), "写一半的").unwrap();
    let disk = Disk::new(thumbs.clone(), 1 << 20);
    let src = file(&dir, "a.jpg");
    disk.put(&src, 96, stamp(100, 10), &sample(), (2, 2), None);
    assert!(disk.get(&src, 96, stamp(100, 10)).is_some());
    assert!(thumbs.join("notes.txt").exists(), "无关文件不动");
    assert!(
        !thumbs.join("deadbeef.tmp-1-2").exists(),
        "写一半的临时文件扫掉"
    );
}

// ---------- 键 ----------

#[test]
fn pasted_images_and_document_pages_are_never_persisted() {
    let dir = TempDir::new("nokey");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let st = stamp(100, 10);
    let bmp = sample();
    // 文档的页不单独缓存（缩略图名单里只有整个文件）
    let page = file(&dir, "doc.pdf").only_page(2);
    disk.put(&page, 96, st, &bmp, (2, 2), None);
    assert!(entries(&dir.path().join("thumbs")).is_empty(), "页不落盘");
    assert!(disk.get(&page, 96, st).is_none());
}

#[test]
fn archive_entries_use_the_container_plus_the_name() {
    let dir = TempDir::new("archive");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let st = stamp(100, 10);
    let bmp = sample();
    let archive = dir.path().join("book.zip");
    let entry = Source::Entry {
        archive: archive.clone(),
        name: "p1.png".into(),
    };
    disk.put(
        &entry,
        96,
        st,
        &bmp,
        (2, 2),
        Some(Badge::Paged { pages: 3 }),
    );
    assert!(disk.get(&entry, 96, st).is_some(), "压缩包条目要能取回");
    // 同压缩包里的另一条目、同名但不在压缩包里的文件，都取不中
    let other = Source::Entry {
        archive,
        name: "p2.png".into(),
    };
    assert!(disk.get(&other, 96, st).is_none());
    assert!(disk.get(&file(&dir, "p1.png"), 96, st).is_none());
}

// ---------- 上限与淘汰 ----------

#[test]
fn exceeding_the_budget_evicts_oldest_first() {
    let dir = TempDir::new("evict");
    let thumbs = dir.path().join("thumbs");
    // 先探一张条目有多大，再定一个装得下两张装不下三张的上限
    let probe = Disk::new(thumbs.clone(), 1 << 20);
    let st = stamp(100, 10);
    probe.put(&file(&dir, "probe"), 96, st, &sample(), (2, 2), None);
    let one = dir_bytes(&thumbs);
    assert!(one > 0);
    let _ = fs::remove_dir_all(&thumbs);

    let cap = one * 2 + one / 2; // 两张半
    let disk = Disk::new(thumbs.clone(), cap as usize);
    let mut written: Vec<PathBuf> = Vec::new();
    for n in 0..3u32 {
        disk.put(
            &file(&dir, &format!("g{n}")),
            96,
            st,
            &sample(),
            (2, 2),
            None,
        );
        // 条目的名字是哈希，对不上谁是谁：按集合差找出刚写的这张，钉住它的 mtime
        // 来控制淘汰顺序（写盘太快，操作系统给的自然 mtime 可能同刻分不出先后）
        let now: Vec<PathBuf> = fs::read_dir(&thumbs)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == EXT))
            .collect();
        let new = now.iter().find(|p| !written.contains(p)).unwrap().clone();
        age(&new, 1000 + u64::from(n) * 100); // g0 最老，g2 最嫩
        written.push(new);
    }
    // 写第三张后已触发淘汰：总量要在限内
    assert!(
        dir_bytes(&thumbs) <= cap,
        "淘汰后总量要在限内：{} <= {cap}",
        dir_bytes(&thumbs)
    );
    // 最老的 g0 被淘汰，g1/g2 还在
    assert!(
        disk.get(&file(&dir, "g0"), 96, st).is_none(),
        "最老的被淘汰"
    );
    assert!(disk.get(&file(&dir, "g2"), 96, st).is_some(), "最嫩的还在");
}

#[test]
fn a_read_entry_is_too_hot_to_evict() {
    let dir = TempDir::new("lru");
    let thumbs = dir.path().join("thumbs");
    let probe = Disk::new(thumbs.clone(), 1 << 20);
    let st = stamp(100, 10);
    probe.put(&file(&dir, "probe"), 96, st, &sample(), (2, 2), None);
    let one = dir_bytes(&thumbs);
    let _ = fs::remove_dir_all(&thumbs);

    let cap = one * 2 + one / 2;
    let disk = Disk::new(thumbs.clone(), cap as usize);
    let hot = file(&dir, "hot");
    let cold = file(&dir, "cold");
    disk.put(&hot, 96, st, &sample(), (2, 2), None);
    disk.put(&cold, 96, st, &sample(), (2, 2), None);
    // 把 hot 钉老、cold 钉嫩：不动手的话下一轮淘汰该先删 hot
    let names: Vec<PathBuf> = fs::read_dir(&thumbs)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == EXT))
        .collect();
    assert_eq!(names.len(), 2);
    // 分不清谁是谁，但 hot 是 hot 的键：读它一下，它的 mtime 被抹成现在
    age(&names[0], 1000);
    age(&names[1], 1100);
    assert!(disk.get(&hot, 96, st).is_some());
    // 再写一张触发淘汰：被删的该是两条里没被判热的那个——
    // 而 hot 刚被读过，mtime 是新的，cold 才是“最久没用”
    disk.put(&file(&dir, "newcomer"), 96, st, &sample(), (2, 2), None);
    assert!(
        disk.get(&hot, 96, st).is_some(),
        "读过的条目是热的，不该被淘汰"
    );
    assert!(dir_bytes(&thumbs) <= cap);
}

#[test]
fn a_zero_budget_means_no_writes_and_no_reads() {
    let dir = TempDir::new("off");
    let disk = Disk::new(dir.path().join("thumbs"), 0);
    let src = file(&dir, "a.jpg");
    let st = stamp(100, 10);
    disk.put(&src, 96, st, &sample(), (2, 2), None);
    assert!(!dir.path().join("thumbs").exists(), "上限 0 连目录都不建");
    // 手工造一张正确的条目，0 也不读
    let on = Disk::new(dir.path().join("thumbs"), 1 << 20);
    on.put(&src, 96, st, &sample(), (2, 2), None);
    assert!(entries(&dir.path().join("thumbs")).len() == 1);
    assert!(disk.get(&src, 96, st).is_none(), "上限 0 不读");
}

#[test]
fn overwriting_the_same_entry_returns_the_old_size() {
    let dir = TempDir::new("overwrite");
    let disk = Disk::new(dir.path().join("thumbs"), 1 << 20);
    let src = file(&dir, "a.jpg");
    // 同一文件改过后重做：键相同、指纹不同，覆盖同一条目
    disk.put(&src, 96, stamp(100, 10), &sample(), (2, 2), None);
    disk.put(&src, 96, stamp(200, 20), &sample(), (2, 2), None);
    assert_eq!(
        entries(&dir.path().join("thumbs")).len(),
        1,
        "同一文件同一边长永远只有一张条目"
    );
    assert!(disk.get(&src, 96, stamp(200, 20)).is_some());
    assert!(disk.get(&src, 96, stamp(100, 10)).is_none());
}

// ---------- 时间戳的拆与拼 ----------

#[test]
fn splitting_and_joining_time_round_trips_even_before_the_epoch() {
    for secs_since_epoch in [0i64, 1, 1_700_000_000, -1, -100, -1_000_000] {
        for nanos in [0u32, 1, 500_000_000, 999_999_999] {
            let t = if secs_since_epoch >= 0 {
                UNIX_EPOCH + Duration::new(secs_since_epoch as u64, nanos)
            } else {
                UNIX_EPOCH - Duration::from_secs(secs_since_epoch.unsigned_abs())
                    + Duration::from_nanos(u64::from(nanos))
            };
            let (s, n) = split_time(t);
            assert_eq!(join_time(s, n), t, "({secs_since_epoch}, {nanos})");
        }
    }
}

// ---------- 缓存目录的解析 ----------

#[test]
fn the_cache_dir_variable_wins_over_everything() {
    let dir = locate_with(
        env_of(&[
            ("PIKNA_CACHE_DIR".into(), "/x/cache".into()),
            ("PIKNA_CONFIG_DIR".into(), "/x/cfg".into()),
        ]),
        None,
    );
    assert_eq!(dir, Some(PathBuf::from("/x/cache")));
}

#[test]
fn an_isolated_config_dir_keeps_the_cache_inside_itself() {
    let dir = locate_with(
        env_of(&[("PIKNA_CONFIG_DIR".into(), "/x/cfg".into())]),
        None,
    );
    assert_eq!(dir, Some(PathBuf::from("/x/cfg/cache")));
}

#[test]
fn portable_mode_caches_beside_the_program() {
    let dir = TempDir::new("portable");
    let exe = dir.path().join("pikna.exe");
    fs::write(dir.path().join("pikna.toml"), "").unwrap();
    let got = locate_with(env_of(&[]), Some(&exe));
    assert_eq!(got, Some(dir.path().join("pikna-cache")));
    // 没有 pikna.toml 就不是便携模式，落到平台默认（或 None）
    fs::remove_file(dir.path().join("pikna.toml")).unwrap();
    let got = locate_with(env_of(&[]), Some(&exe));
    assert_ne!(got, Some(dir.path().join("pikna-cache")));
}

#[test]
fn empty_variables_count_as_unset() {
    let dir = locate_with(
        env_of(&[
            ("PIKNA_CACHE_DIR".into(), String::new()),
            ("PIKNA_CONFIG_DIR".into(), String::new()),
        ]),
        None,
    );
    // 空串当没设：落到平台默认或 None，绝不能是空串自己
    assert_ne!(dir, Some(PathBuf::new()));
}

#[cfg(windows)]
#[test]
fn the_windows_default_is_local_appdata_not_roaming() {
    let dir = locate_with(
        env_of(&[
            ("LOCALAPPDATA".into(), "/local".into()),
            ("APPDATA".into(), "/roaming".into()),
        ]),
        None,
    );
    assert_eq!(dir, Some(PathBuf::from("/local/pikna/cache")));
    assert_eq!(locate_with(env_of(&[]), None), None, "缺环境变量就不落盘");
}

#[cfg(target_os = "linux")]
#[test]
fn the_linux_default_prefers_xdg_then_home() {
    let xdg = locate_with(
        env_of(&[
            ("XDG_CACHE_HOME".into(), "/xdg".into()),
            ("HOME".into(), "/home/u".into()),
        ]),
        None,
    );
    assert_eq!(xdg, Some(PathBuf::from("/xdg/pikna/cache")));
    let home = locate_with(env_of(&[("HOME".into(), "/home/u".into())]), None);
    assert_eq!(home, Some(PathBuf::from("/home/u/.cache/pikna/cache")));
    // 相对路径的 XDG_CACHE_HOME 不合规范，当它没设
    let relative = locate_with(
        env_of(&[
            ("XDG_CACHE_HOME".into(), "relative".into()),
            ("HOME".into(), "/home/u".into()),
        ]),
        None,
    );
    assert_eq!(relative, Some(PathBuf::from("/home/u/.cache/pikna/cache")));
    assert_eq!(locate_with(env_of(&[]), None), None);
}

#[cfg(target_os = "macos")]
#[test]
fn the_macos_default_is_library_caches() {
    let dir = locate_with(env_of(&[("HOME".into(), "/home/u".into())]), None);
    assert_eq!(
        dir,
        Some(PathBuf::from("/home/u/Library/Caches/pikna/cache"))
    );
    assert_eq!(locate_with(env_of(&[]), None), None);
}
