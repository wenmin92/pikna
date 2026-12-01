//! 压缩包读取器的模糊测试：ZIP、7z、TAR（含 gzip、xz、zstd）、RAR 的样本被截断、改字节之后，
//! 列清单、读条目都只能返回错误——不 panic、不跑上很久、不吃掉不成比例的内存，
//! 读得出来的内容与头里写的大小对得上。
//!
//! 走的是对外的那几个函数（`list_images`、`read`、`entry_size`），连认格式、缓存、文件映射都在内：
//! 每份数据写进临时目录里一个独一无二的文件。变异、分线程跑与报告见 `crate::fuzz`。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "rar")]
use super::testkit::rar5;
#[cfg(feature = "zstd")]
use super::testkit::zstd_frame;
use super::testkit::{build, gzip, tar, Item, Options};
use super::{entry_size, is_archive, list_images, read, release_idle};
use crate::fuzz::{self, Sample};
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

/// 一份数据最多读几个条目：样本里没有那么多，变异出来的“成千上万个条目”不必都读。
const MAX_READS: usize = 24;
/// 条目解压后的上限（与各读取器里的 `MAX_ENTRY` 一致）。
const MAX_ENTRY: u64 = 1 << 30;

// ───────────────────────────── 样本 ─────────────────────────────

/// 有点花样、压得动的内容。
fn pattern(len: usize, step: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i / 7) * step) as u8 ^ (i % 5) as u8)
        .collect()
}

fn zips() -> Vec<Sample> {
    let (small, big, flat) = (pattern(300, 3), pattern(3000, 5), vec![0x55; 4000]);
    let items = [
        Item::stored("a.bmp", &small),
        Item::deflated("dir/b.png", &big),
        Item::deflated("dir/sub/c.jpg", &flat),
        Item::stored("dir/", &[]),
        Item::stored("__MACOSX/._a.bmp", &[1, 2, 3]),
        Item::stored("note.txt", b"hello"),
    ];
    let unicode = [
        Item {
            utf8_flag: true,
            ..Item::deflated("图集/风景.bmp", &big)
        },
        Item {
            unicode_extra: Some("图集/人像.png"),
            ..Item::stored("legacy-name.png", &small)
        },
    ];
    // 加密的、压缩方法不认得的条目：列得出来，读的时候要说清楚为什么不行
    let odd = [
        Item {
            encrypted: true,
            ..Item::stored("secret.png", &small)
        },
        Item {
            method: Some(99),
            ..Item::stored("exotic.jpg", &small)
        },
        Item::stored("fine.bmp", &small),
    ];
    vec![
        Sample::new("plain.zip", build(&items, &Options::default())),
        Sample::new("odd.zip", build(&odd, &Options::default())),
        Sample::new(
            "zip64.zip",
            build(
                &items,
                &Options {
                    zip64: true,
                    ..Options::default()
                },
            ),
        ),
        // 前面有一段别的东西（自解压程序之类），注释里还有个假的结尾签名
        Sample::new(
            "prefixed.zip",
            build(
                &items,
                &Options {
                    prefix: b"MZ stub ".repeat(30),
                    comment: b"PK\x05\x06 not the end".to_vec(),
                    ..Options::default()
                },
            ),
        ),
        Sample::new("names.zip", build(&unicode, &Options::default())),
    ]
}

fn tars() -> Vec<Sample> {
    let (small, big) = (pattern(700, 3), pattern(2500, 5));
    let plain = tar(&[
        ("a.bmp", b'0', &small),
        ("dir/", b'5', &[]),
        ("dir/b.png", b'0', &big),
        ("link.png", b'2', &[]),
        ("note.txt", b'0', b"hello"),
    ]);
    let mut out = vec![
        Sample::new("plain.tar", plain.clone()),
        Sample::new("plain.tar.gz", gzip(&plain)),
    ];
    out.extend(zstd_tars(&plain));
    out
}

#[cfg(feature = "zstd")]
fn zstd_tars(plain: &[u8]) -> Vec<Sample> {
    vec![Sample::new("plain.tar.zst", zstd_frame(plain))]
}

#[cfg(not(feature = "zstd"))]
fn zstd_tars(_plain: &[u8]) -> Vec<Sample> {
    Vec::new()
}

#[cfg(feature = "rar")]
fn rars() -> Vec<Sample> {
    let (small, big) = (pattern(700, 3), pattern(2500, 5));
    vec![Sample::new(
        "stored.rar",
        rar5(&[("a.bmp", &small), ("dir/b.png", &big)]),
    )]
}

#[cfg(not(feature = "rar"))]
fn rars() -> Vec<Sample> {
    Vec::new()
}

/// 真实工具做的样本（7z、RAR、TAR、xz 各种写法）、拼出来的，以及 `PIKNA_FUZZ_CORPUS` 里的压缩包。
fn seeds() -> Vec<Sample> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/archive/testdata");
    let mut out = fuzz::files_in(&dir, |_| true);
    assert!(out.len() >= 30, "样本少得不对劲：{}", out.len());
    out.extend(zips());
    out.extend(tars());
    out.extend(rars());
    out.extend(fuzz::corpus(|name| is_archive(Path::new(name))));
    out
}

// ───────────────────────────── 检查 ─────────────────────────────

/// 一个测试专用的临时目录。测试是并行跑的，不能共用同一个目录（谁先跑完就把它删了，别人写文件会失败），
/// 所以各用各的，离开时整个删掉。
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("pikna-fuzz-archive-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建不了临时目录");
        Self(dir)
    }

    fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 列清单、挨个读：错误随便，成功的要自洽。
fn exercise(path: &Path) -> Result<(), String> {
    let Ok(names) = list_images(path) else {
        return Ok(());
    };
    if names.is_empty() {
        return Err("列出来的清单是空的却没有报错".into());
    }
    for name in names.iter().take(MAX_READS) {
        let size = entry_size(path, name);
        if let Ok(bytes) = read(path, name) {
            let len = bytes.len() as u64;
            if len > MAX_ENTRY {
                return Err(format!("{name}：读出了 {len} 字节，超过上限"));
            }
            if size.is_some_and(|declared| declared != len) {
                return Err(format!("{name}：头里写 {size:?} 字节，读出来 {len} 字节"));
            }
        }
    }
    // 清单里没有的名字当然读不出来
    if read(path, "no such entry.png").is_ok() {
        return Err("读出了清单里没有的条目".into());
    }
    Ok(())
}

/// 同 [`exercise`] 走一遍，只看读取器说的话：英文界面下不许有汉字与中文标点。
fn speak_english(path: &Path) -> Result<(), String> {
    fn said(outcome: Result<(), String>) -> Result<(), String> {
        match outcome {
            Err(why) if has_cjk(&why) => Err(format!("英文界面里出现了汉字：{why}")),
            _ => Ok(()),
        }
    }
    with_lang(Lang::En, || {
        let names = match list_images(path) {
            Ok(names) => names,
            Err(why) => return said(Err(why)),
        };
        for name in names.iter().take(MAX_READS) {
            said(read(path, name).map(|_| ()))?;
        }
        said(read(path, "no such entry.png").map(|_| ()))
    })
}

/// 这份数据写成文件（扩展名跟着样本，认格式要用），交给 `how`（走哪一遍检查），用完收拾干净。
fn check(
    scratch: &Scratch,
    sample: &Sample,
    data: &[u8],
    how: fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = scratch.join(format!(
        "{}-{}",
        NEXT.fetch_add(1, Ordering::Relaxed),
        sample.name
    ));
    fs::write(&path, data).map_err(|e| format!("临时文件写不了：{e}"))?;
    let outcome = how(&path);
    // 放掉压缩包占着的文件（RAR 的映射在 Windows 上会让文件删不掉）
    release_idle();
    let _ = fs::remove_file(&path);
    outcome
}

// ───────────────────────────── 测试 ─────────────────────────────

#[test]
fn archive_readers_survive_mutation() {
    // 每次检查都要写一个临时文件、过一遍文件系统（Windows 上还有杀毒软件盯着），全量要几分钟：日常抽八分之一
    let scratch = Scratch::new("campaign");
    fuzz::campaign_thinned(&seeds(), 8, &|sample, data| {
        check(&scratch, sample, data, exercise)
    });
}

/// 稀疏地变异一遍（约十六分之一），各个读取器的各条失败路径都会走到一些。
#[test]
fn what_the_archive_readers_say_in_english_has_no_chinese_in_it() {
    let scratch = Scratch::new("english");
    fuzz::campaign_thinned(&seeds(), 16, &|sample, data| {
        check(&scratch, sample, data, speak_english)
    });
}

#[test]
#[ignore = "重现一份存下来的数据：用法见 fuzz.rs"]
fn replay() {
    let scratch = Scratch::new("replay");
    fuzz::replay(&|sample, data| check(&scratch, sample, data, exercise));
}

#[test]
fn the_generated_seeds_are_readable_to_begin_with() {
    let scratch = Scratch::new("seeds");
    let all: Vec<Sample> = [zips(), tars(), rars()].concat();
    assert!(all.len() >= 6);
    for sample in &all {
        check(&scratch, sample, &sample.data, exercise)
            .unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        let path = scratch.join(format!("readable-{}", sample.name));
        fs::write(&path, &sample.data).unwrap();
        let names = list_images(&path).unwrap_or_else(|e| panic!("{}：{e}", sample.name));
        assert!(!names.is_empty(), "{}", sample.name);
        for name in &names {
            let outcome = read(&path, name);
            if sample.name == "odd.zip" && name != "fine.bmp" {
                assert!(outcome.is_err_and(|why| !why.is_empty()), "{name}");
                continue;
            }
            let bytes = outcome.unwrap_or_else(|e| panic!("{}：{name}：{e}", sample.name));
            assert_eq!(entry_size(&path, name), Some(bytes.len() as u64), "{name}");
        }
        release_idle();
        let _ = fs::remove_file(&path);
    }
}

#[test]
fn most_of_the_real_samples_open_and_the_rest_say_why_not() {
    let real = fuzz::files_in(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/archive/testdata"),
        |_| true,
    );
    let scratch = Scratch::new("real");
    let mut opened = 0;
    for sample in &real {
        let path = scratch.join(format!("real-{}", sample.name));
        fs::write(&path, &sample.data).unwrap();
        match list_images(&path) {
            Ok(names) => {
                opened += 1;
                assert!(!names.is_empty(), "{}", sample.name);
            }
            Err(why) => assert!(!why.is_empty(), "{}", sample.name),
        }
        release_idle();
        let _ = fs::remove_file(&path);
    }
    assert!(
        opened * 3 >= real.len() * 2,
        "{opened}/{} 个能列出清单",
        real.len()
    );
}
