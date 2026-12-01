//! RAR / CBR 压缩包。
//!
//! 解码交给 `vendor/rar-codec`（纯 Rust，Apache-2.0，带 pikna 的修补，见该 crate 的 `lib.rs`）；
//! 这里管文件映射、条目清单、文件名与中文错误信息。
//!
//! 两个与 ZIP 不同的地方：
//!
//! - 解码器带状态：固实压缩包里的一张图要从它所在那一组的开头顺着解出来，翻页时顺着往下解才划算。
//!   所以解码器放在一把锁后面，全进程共用一个；清单是只读的，不必等锁。
//! - 解码器借着内存映射读文件，而 Windows 上被映射的文件删不掉也写不了。所以映射只在忙的时候开着：
//!   后台线程闲下来就 [`release_idle`]，固实解码的进度另存起来，下次接着用。

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use memmap2::Mmap;
use rar_codec::{Archive, Entry, EntryKind, Error, SolidState};

use super::slot::Slot;
use super::{is_image_entry, names, Stamp};
use crate::i18n::{tr, tr_fmt};

/// 单个条目解压后的上限，与 ZIP 一致。
const MAX_ENTRY: u64 = 1 << 30;

/// 压缩包里的一个普通文件。
struct Item {
    /// 统一用 `/` 分隔。
    name: String,
    /// 在压缩包条目表里的下标。
    index: usize,
    /// 解压后的大小；头里没写时为 `None`。
    size: Option<u64>,
}

/// 一个已打开的压缩包：清单常驻，解码器随用随开。
pub struct Opened {
    path: PathBuf,
    items: Vec<Item>,
    work: Mutex<Work>,
}

/// 解码相关的可变状态，一把锁管住。
#[derive(Default)]
struct Work {
    /// 正在用的解码器；闲下来就放掉。
    engine: Option<Engine>,
    /// 解码器放掉时带走的固实解码进度。
    parked: Option<SolidState>,
}

struct Engine {
    // 字段顺序就是析构顺序：`archive` 借着 `_map` 里的字节，必须先释放。
    archive: Archive<'static>,
    _map: Mmap,
}

impl Engine {
    fn open(path: &Path) -> Result<Engine, String> {
        let file = File::open(path).map_err(|e| tr_fmt!("无法打开压缩包: {e}", e = e))?;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len == 0 {
            return Err(not_rar());
        }
        // SAFETY: 只读映射。压缩包在查看期间被别的程序截短时，读到映射之外的页会出错——这是内存映射
        // 固有的风险（字体文件也是同样的取舍）；Windows 上被映射着的文件本来就不允许截短，
        // 而且映射只在解码忙的时候开着。
        let map = unsafe { Mmap::map(&file) }.map_err(|e| tr_fmt!("无法读取压缩包: {e}", e = e))?;
        // SAFETY: 这段字节只借给同一个 `Engine` 里的 `Archive`：映射的地址在 `Mmap` 存活期间不变，
        // 而 `Engine` 的字段顺序保证 `Archive` 先于 `Mmap` 释放；这个 `'static` 引用不会交给任何别处。
        let bytes: &'static [u8] = unsafe { std::slice::from_raw_parts(map.as_ptr(), map.len()) };
        let archive = Archive::open(bytes).map_err(|e| explain(&e))?;
        Ok(Engine { archive, _map: map })
    }
}

impl Opened {
    /// 清单里所有条目的名字。
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|item| item.name.as_str())
    }

    /// 条目解压后的大小；没有这个条目，或头里没写大小时为 `None`。
    pub fn size_of(&self, name: &str) -> Option<u64> {
        self.find(name)?.size
    }

    /// 读出一个条目的全部内容。
    pub fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        let item = self
            .find(name)
            .ok_or_else(|| tr_fmt!("压缩包里找不到 {name}", name = name))?;
        if item.size.is_some_and(|n| n > MAX_ENTRY) {
            return Err(tr_fmt!("{name} 太大，无法打开", name = name));
        }
        let mut work = self.work();
        if work.engine.is_none() {
            let engine = Engine::open(&self.path)?;
            if let Some(state) = work.parked.take() {
                engine.archive.restore_solid_state(state);
            }
            work.engine = Some(engine);
        }
        let Some(engine) = work.engine.as_ref() else {
            return Err(tr("解压器没有准备好").into());
        };
        // 清单是按打开时的文件建的；文件在这之后被换掉的话，下标指向的就不是这个名字了
        let current = engine
            .archive
            .entries()
            .get(item.index)
            .filter(|entry| display_name(entry) == item.name);
        if current.is_none() {
            return Err(tr("压缩包刚刚被改动过，请重新打开").into());
        }
        engine
            .archive
            .extract_at(item.index)
            .ok_or_else(|| tr("压缩包的条目表与清单对不上").to_string())?
            .map_err(|e| explain(&e))
    }

    /// 放掉解码器（连同文件映射），固实解码的进度留下。
    fn release(&self) {
        let mut work = self.work();
        if let Some(engine) = work.engine.take() {
            work.parked = Some(engine.archive.take_solid_state());
        }
    }

    fn work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|poisoned| {
            // 上一次解码中途 panic：解码器的内部状态不可信了，丢掉重来
            self.work.clear_poison();
            let mut work = poisoned.into_inner();
            *work = Work::default();
            work
        })
    }

    /// 同名条目取最后一个：压缩包被反复追加更新时，后写入的才是新版。
    fn find(&self, name: &str) -> Option<&Item> {
        self.items.iter().rev().find(|item| item.name == name)
    }
}

/// 缓存里已有的这份（路径和指纹都对得上才算）。
pub fn cached(path: &Path, stamp: Option<Stamp>) -> Option<Arc<Opened>> {
    CURRENT.get(path, stamp?)
}

/// 打开压缩包，并记进缓存（有指纹时）。
pub fn open_cached(path: &Path, stamp: Option<Stamp>) -> Result<Arc<Opened>, String> {
    let opened = Arc::new(open(path, is_image_entry)?);
    if let Some(stamp) = stamp {
        CURRENT.put(path, stamp, opened.clone());
    }
    Ok(opened)
}

/// 后台线程闲下来了：放掉解码器和文件映射，免得压缩包一直被占着删不掉、写不了。
pub fn release_idle() {
    if let Some(opened) = CURRENT.current() {
        opened.release();
    }
}

/// 全进程共用的最近一个压缩包：所有解码线程用同一个解码器，固实压缩包才不会各解各的。
static CURRENT: Slot<Opened> = Slot::new();

/// 打开压缩包，清单只留下 `keep` 认可的名字。打开时用的解码器马上放掉：
/// 清单建好之后，要读哪一张才有必要再开。
fn open(path: &Path, keep: fn(&str) -> bool) -> Result<Opened, String> {
    let engine = Engine::open(path)?;
    let items = files(&engine.archive)
        .into_iter()
        .filter(|item| keep(&item.name))
        .collect();
    let opened = Opened {
        path: path.to_path_buf(),
        items,
        work: Mutex::new(Work {
            engine: Some(engine),
            parked: None,
        }),
    };
    opened.release();
    Ok(opened)
}

/// 条目表里所有普通文件（不含目录、符号链接、注释与恢复记录之类的附属块）。
fn files(archive: &Archive<'_>) -> Vec<Item> {
    archive
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches!(entry.kind, EntryKind::File))
        .map(|(index, entry)| Item {
            name: display_name(entry),
            index,
            size: (!entry.size_unknown).then_some(entry.unpacked_size),
        })
        .collect()
}

/// RAR 4 里没带 Unicode 的名字是压缩者机器上的 OEM 代码页字节，交给与 ZIP 共用的名字解码去猜；
/// 路径分隔符统一成 `/`。
fn display_name(entry: &Entry<'_>) -> String {
    let name = match &entry.oem_name {
        Some(raw) => names::decode(raw, false),
        None => entry.name.to_string(),
    };
    name.replace('\\', "/")
}

fn not_rar() -> String {
    tr("不是有效的 RAR 文件，或文件不完整").into()
}

/// 解码器的错误翻成人话。
fn explain(error: &Error) -> String {
    match error {
        Error::Truncated => tr("压缩包不完整，可能没有下载完").into(),
        Error::BadMagic => not_rar(),
        Error::Malformed(_) => tr("压缩包已损坏").into(),
        Error::BadCrc(_) => tr("压缩包已损坏（数据校验没有通过）").into(),
        Error::Unsupported(what) => match *what {
            "encrypted payload" | "encrypted headers" => tr("压缩包有密码保护，暂不支持").into(),
            "member spans volumes" => tr("这张图跨分卷存放，暂不支持分卷压缩包").into(),
            "RAR 2.x compression" => tr("压缩包用了 RAR 2.x 的老压缩方式，暂不支持").into(),
            "RAR 7.x compression" => tr("压缩包用了 RAR 7 的新压缩方式，暂不支持").into(),
            "dictionary too large" => tr("压缩包的字典太大，暂不支持").into(),
            other => tr_fmt!("压缩包用了暂不支持的功能（{other}）", other = other),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    use super::super::stamp_of;
    use super::super::testkit::{rar4_flags, rar5, Rar4, TempFile};
    use super::*;
    use crate::codec;
    use crate::i18n::{with_lang, Lang};

    // RAR 5：WinRAR 7.23 现做的（`-m3`，非固实与固实各一份），内容是几张 16×16 左右的 BMP。
    const RAR5_NORMAL: &[u8] = include_bytes!("testdata/rar5-normal.rar");
    const RAR5_SOLID: &[u8] = include_bytes!("testdata/rar5-solid.rar");
    // RAR 4：取自 libarchive 的测试数据（BSD-2-Clause）。真实工具现在做不出 RAR 4，
    // 老压缩包里的名字编码、子块、缺结束标记等情形只能靠这些。
    const RAR4_NORMAL: &[u8] = include_bytes!("testdata/rar4-normal.rar");
    const RAR4_UNICODE: &[u8] = include_bytes!("testdata/rar4-unicode.rar");
    const RAR4_WINDOWS: &[u8] = include_bytes!("testdata/rar4-windows.rar");
    const RAR4_ENCRYPTED: &[u8] = include_bytes!("testdata/rar4-encrypted.rar");
    const RAR4_ENCRYPTED_NAMES: &[u8] = include_bytes!("testdata/rar4-encrypted-names.rar");
    const RAR4_NOEOF: &[u8] = include_bytes!("testdata/rar4-noeof.rar");
    const RAR4_SUBBLOCK: &[u8] = include_bytes!("testdata/rar4-subblock.rar");

    fn any(_: &str) -> bool {
        true
    }

    /// 写成临时文件再打开，清单里保留所有普通文件（不只是图像）。
    fn open_all(file: &TempFile) -> Result<Opened, String> {
        open(file.path(), any)
    }

    fn names_of(opened: &Opened) -> Vec<String> {
        let mut names: Vec<String> = opened.names().map(str::to_owned).collect();
        names.sort();
        names
    }

    #[test]
    fn rar4_unicode_names_are_decoded_and_directories_left_out() {
        let file = TempFile::new("rar4-unicode.rar", RAR4_UNICODE);
        let opened = open_all(&file).unwrap();
        assert_eq!(
            names_of(&opened),
            [
                "abcdefghijklmnopqrsテスト.txt",
                "表だよ/ファイル",
                "表だよ/新しいフォルダ/新規テキスト ドキュメント.txt",
                "表だよ/漢字長いファイル名long-filename-in-漢字.txt",
            ]
        );
    }

    #[test]
    fn rar4_windows_paths_use_forward_slashes() {
        let file = TempFile::new("rar4-windows.rar", RAR4_WINDOWS);
        let opened = open_all(&file).unwrap();
        assert_eq!(
            names_of(&opened),
            ["test.txt", "testdir/test.txt", "testshortcut.lnk"]
        );
        assert_eq!(opened.size_of("testdir/test.txt"), Some(16));
    }

    #[test]
    fn rar4_compressed_members_extract_and_pass_their_crc() {
        let file = TempFile::new("rar4-normal.rar", RAR4_NORMAL);
        let opened = open_all(&file).unwrap();
        let page = opened.read("LibarchiveAddingTest.html").unwrap();
        assert_eq!(page.len(), 20111);
        assert!(page.starts_with(b"<!DOCTYPE") || page.starts_with(b"<html") || page.is_ascii());
        assert_eq!(opened.read("testdir/test.txt").unwrap().len(), 20);
    }

    #[test]
    fn rar4_encrypted_members_are_refused_one_by_one() {
        let file = TempFile::new("rar4-encrypted.rar", RAR4_ENCRYPTED);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.txt", "b.txt", "c.txt", "d.txt"]);
        // 这个样本里只有 b 和 d 加了密
        assert!(opened.read("a.txt").is_ok());
        assert!(opened.read("c.txt").is_ok());
        for name in ["b.txt", "d.txt"] {
            assert!(opened.read(name).unwrap_err().contains("密码"), "{name}");
        }
    }

    #[test]
    fn rar4_encrypted_headers_refuse_the_whole_archive() {
        let file = TempFile::new("rar4-encrypted-names.rar", RAR4_ENCRYPTED_NAMES);
        assert!(open_all(&file).err().unwrap().contains("密码"));
    }

    #[test]
    fn rar4_without_end_marker_and_with_sub_blocks_still_lists() {
        let file = TempFile::new("rar4-noeof.rar", RAR4_NOEOF);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["test.txt"]);
        assert_eq!(opened.read("test.txt").unwrap().len(), 20);

        // 子块（注释、恢复记录之类）带着自己的数据区：必须跳过，否则下一个“头”会读到数据中间
        let file = TempFile::new("rar4-subblock.rar", RAR4_SUBBLOCK);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["test.txt"]);
        assert_eq!(opened.read("test.txt").unwrap().len(), 20);
    }

    #[test]
    fn rar4_blocks_with_a_data_area_are_skipped_whatever_their_type() {
        let bytes = Rar4::new()
            .file(b"a.png", 0, b"AAAA")
            // 类型 0x7A（子块）：正文开头 4 字节是数据区长度，数据紧跟在头后面
            .block_with_data(0x7A, 0x8000, &[5, 0, 0, 0, 0, 0], b"12345")
            // 一个没见过的类型，也带数据区
            .block_with_data(0x77, 0x8000, &[3, 0, 0, 0], b"xyz")
            .file(b"dir/b.png", 0, b"BBBB")
            .finish();
        let file = TempFile::new("rar4-blocks.rar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "dir/b.png"]);
        assert_eq!(opened.read("dir/b.png").unwrap(), b"BBBB");
    }

    #[test]
    fn rar4_directory_and_password_flags_are_not_confused() {
        let bytes = Rar4::new()
            .file(b"folder", rar4_flags::DIRECTORY, b"")
            .file(b"folder\\open.png", 0, b"open")
            .file(b"folder\\locked.png", rar4_flags::PASSWORD, b"locked")
            .finish();
        let file = TempFile::new("rar4-flags.rar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["folder/locked.png", "folder/open.png"]);
        assert_eq!(opened.read("folder/open.png").unwrap(), b"open");
        assert!(opened
            .read("folder/locked.png")
            .unwrap_err()
            .contains("密码"));
    }

    #[test]
    fn rar4_names_without_the_unicode_flag_are_utf8_or_guessed() {
        // 合法的 UTF-8 原样用；其余的要按代码页猜，猜出什么取决于系统，这里只看它没有丢掉条目
        let bytes = Rar4::new()
            .file("图/一.png".as_bytes(), 0, b"1")
            .file(b"plain.png", 0, b"2")
            .file(b"legacy-\xE9\xE9.png", 0, b"3")
            .finish();
        let file = TempFile::new("rar4-oem.rar", &bytes);
        let opened = open_all(&file).unwrap();
        let names = names_of(&opened);
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"plain.png".to_owned()));
        assert!(names.contains(&"图/一.png".to_owned()));
    }

    #[test]
    fn rar4_unicode_flag_uses_the_encoded_name() {
        // 明文部分 "ab?.png"，加密部分：高字节 0；复制 2 个字符；一个 UTF-16 字符 0x4E00；再复制 4 个字符
        let mut raw = b"ab?.png".to_vec();
        raw.push(0);
        raw.extend([0x00, 0xEC, 0x00, 0x00, 0x4E, 0x02]);
        let bytes = Rar4::new()
            .file(&raw, rar4_flags::UNICODE, b"data")
            .finish();
        let file = TempFile::new("rar4-unicode-flag.rar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["ab一.png"]);
    }

    #[test]
    fn rar5_stored_archives_round_trip() {
        let bytes = rar5(&[
            ("a.png", b"AAAA"),
            ("sub/b.jpg", b"BB"),
            ("c.txt", b"not an image"),
        ]);
        let file = TempFile::new("rar5-stored.rar", &bytes);
        let opened = open(file.path(), is_image_entry).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "sub/b.jpg"]);
        assert_eq!(opened.read("a.png").unwrap(), b"AAAA");
        assert_eq!(opened.size_of("sub/b.jpg"), Some(2));
        assert!(opened.read("c.txt").unwrap_err().contains("找不到"));
        assert_eq!(opened.size_of("missing.png"), None);
    }

    #[test]
    fn a_name_that_appears_twice_resolves_to_the_later_entry() {
        let bytes = rar5(&[("a.png", b"old"), ("a.png", b"newer")]);
        let file = TempFile::new("rar5-dup.rar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(opened.read("a.png").unwrap(), b"newer");
        assert_eq!(opened.size_of("a.png"), Some(5));
    }

    #[test]
    fn real_winrar_archives_decode_to_real_images() {
        let file = TempFile::new("rar5-real.rar", RAR5_NORMAL);
        let opened = open(file.path(), is_image_entry).unwrap();
        assert_eq!(
            names_of(&opened),
            ["ch2/p1.bmp", "p1.bmp", "p10.bmp", "p2.bmp", "图集/风景.bmp"]
        );
        for name in opened.names() {
            let data = opened.read(name).unwrap();
            assert_eq!(Some(data.len() as u64), opened.size_of(name), "{name}");
            let decoded = codec::load_bytes(&data, name).unwrap();
            assert!(!decoded.frames.is_empty(), "{name}");
        }
    }

    #[test]
    fn solid_archives_give_the_same_bytes_in_any_order() {
        let normal = TempFile::new("rar5-normal-ref.rar", RAR5_NORMAL);
        let solid = TempFile::new("rar5-solid-ref.rar", RAR5_SOLID);
        let reference = open(normal.path(), is_image_entry).unwrap();
        let opened = open(solid.path(), is_image_entry).unwrap();
        assert_eq!(names_of(&reference), names_of(&opened));
        // 顺着翻、倒着翻、跳着翻、重复读同一张：解码器往回走不了，必须能重新开始
        let order = [
            "p1.bmp",
            "p2.bmp",
            "p10.bmp",
            "ch2/p1.bmp",
            "p2.bmp",
            "图集/风景.bmp",
            "p1.bmp",
            "p1.bmp",
            "ch2/p1.bmp",
        ];
        for (turn, name) in order.into_iter().enumerate() {
            assert_eq!(
                opened.read(name).unwrap(),
                reference.read(name).unwrap(),
                "{name}"
            );
            // 隔一次放掉解码器：进度另存，下次接着用，结果不能变
            if turn % 2 == 0 {
                opened.release();
            }
        }
    }

    #[test]
    fn the_file_is_not_held_open_while_nobody_is_reading() {
        for (name, bytes) in [
            ("rar5-free.rar", RAR5_NORMAL),
            ("rar5-free-solid.rar", RAR5_SOLID),
        ] {
            let file = TempFile::new(name, bytes);
            let opened = open(file.path(), is_image_entry).unwrap();
            // 刚打开：清单建好了，映射已经放掉。Windows 上被映射着的文件写不了（os error 1224）
            file.rewrite(bytes);
            let first = opened.names().next().unwrap().to_owned();
            assert!(opened.read(&first).is_ok());
            opened.release();
            file.rewrite(bytes);
            // 放掉之后还能接着读
            assert!(opened.read(&first).is_ok());
        }
    }

    #[test]
    fn a_file_replaced_behind_the_listing_is_noticed_not_misread() {
        let file = TempFile::new(
            "rar5-swapped.rar",
            &rar5(&[("a.png", b"AA"), ("b.png", b"BB")]),
        );
        let opened = open(file.path(), any).unwrap();
        // 条目顺序换了：下标对应的名字变了
        file.rewrite(&rar5(&[("b.png", b"BB"), ("a.png", b"AA")]));
        assert!(opened.read("a.png").unwrap_err().contains("改动"));
    }

    #[test]
    fn damaged_data_is_an_error_not_a_picture() {
        // 只动第一个条目的压缩数据：头没变，压缩包照常能打开，这一张读不出来
        let archive = Archive::open(RAR5_NORMAL).unwrap();
        let first = &archive.entries()[0];
        assert!(first.packed_size > 16);
        let name = display_name(first);
        let at = first.data_offset.unwrap() + 4;
        let mut bytes = RAR5_NORMAL.to_vec();
        for b in &mut bytes[at..at + 8] {
            *b ^= 0xFF;
        }
        let file = TempFile::new("rar5-damaged.rar", &bytes);
        let opened = open_all(&file).unwrap();
        assert!(opened.read(&name).is_err(), "{name}");
        // 别的条目不受牵连
        let others = opened.names().filter(|n| *n != name).collect::<Vec<_>>();
        assert!(others.iter().any(|n| opened.read(n).is_ok()));
    }

    #[test]
    fn an_archive_cut_short_lists_what_arrived() {
        // 砍掉后半截：前面完整的条目仍然要能看
        let cut = &RAR5_NORMAL[..RAR5_NORMAL.len() * 2 / 3];
        let file = TempFile::new("rar5-cut.rar", cut);
        let opened = open(file.path(), is_image_entry).unwrap();
        let first = opened.names().next().unwrap().to_owned();
        assert!(opened.read(&first).is_ok());
    }

    #[test]
    fn files_that_are_not_rar_say_so() {
        let text = TempFile::new("not-a-rar.rar", b"just some text, definitely not a rar");
        assert!(open_all(&text).err().unwrap().contains("不是有效的 RAR"));
        let empty = TempFile::new("empty.rar", b"");
        assert!(open_all(&empty).err().unwrap().contains("不是有效的 RAR"));
        let tiny = TempFile::new("tiny.rar", b"x");
        assert!(open_all(&tiny).err().unwrap().contains("不是有效的 RAR"));
        let missing = std::env::temp_dir().join("pikna-no-such-archive.rar");
        assert!(open(&missing, any).err().unwrap().contains("无法打开"));
    }

    #[test]
    fn decoder_errors_read_as_plain_chinese() {
        for (error, expect) in [
            (Error::Truncated, "不完整"),
            (Error::BadMagic, "不是有效的 RAR"),
            (Error::Malformed("x"), "已损坏"),
            (Error::BadCrc("x"), "校验"),
            (Error::Unsupported("encrypted payload"), "密码"),
            (Error::Unsupported("encrypted headers"), "密码"),
            (Error::Unsupported("member spans volumes"), "分卷"),
            (Error::Unsupported("RAR 2.x compression"), "RAR 2.x"),
            (Error::Unsupported("RAR 7.x compression"), "RAR 7"),
            (Error::Unsupported("dictionary too large"), "字典"),
            (Error::Unsupported("something new"), "something new"),
        ] {
            let text = explain(&error);
            assert!(text.contains(expect), "{error:?} -> {text}");
        }
    }

    #[test]
    fn decoder_errors_read_as_plain_english_when_asked_to() {
        with_lang(Lang::En, || {
            for (error, said) in [
                (
                    Error::Truncated,
                    "The archive is incomplete; it may not have finished downloading",
                ),
                (
                    Error::BadMagic,
                    "Not a valid RAR file, or the file is incomplete",
                ),
                (Error::Malformed("x"), "The archive is damaged"),
                (
                    Error::BadCrc("x"),
                    "The archive is damaged (the data check failed)",
                ),
                (
                    Error::Unsupported("encrypted payload"),
                    "The archive is password-protected, which isn’t supported yet",
                ),
                (
                    Error::Unsupported("member spans volumes"),
                    "This image is stored across several volumes; multi-volume archives aren’t supported yet",
                ),
                (
                    Error::Unsupported("RAR 2.x compression"),
                    "The archive uses the old RAR 2.x compression method, which isn’t supported yet",
                ),
                (
                    Error::Unsupported("RAR 7.x compression"),
                    "The archive uses the new RAR 7 compression method, which isn’t supported yet",
                ),
                (
                    Error::Unsupported("dictionary too large"),
                    "The archive’s dictionary is too large, which isn’t supported yet",
                ),
                (
                    Error::Unsupported("something new"),
                    "The archive uses a feature that isn’t supported yet (something new)",
                ),
            ] {
                assert_eq!(explain(&error), said, "{error:?}");
            }
            let missing = std::env::temp_dir().join("pikna-no-such-archive.rar");
            let why = open(&missing, any).err().unwrap();
            assert!(why.starts_with("Cannot open the archive: "), "{why}");
        });
    }

    /// 确定性的伪随机数（xorshift），测试要可重复。
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// 打开并解开每一个条目；任何错误都可以，就是不能 panic
    /// （工作线程虽然兜得住，被兜住也意味着那个压缩包打不开，往往是一处能修的缺陷）。
    fn exercise(bytes: &[u8]) {
        if let Ok(archive) = Archive::open(bytes) {
            for index in 0..archive.entries().len() {
                let _ = archive.extract_at(index);
            }
            let _ = files(&archive);
        }
    }

    fn assert_never_panics(label: &str, bytes: &[u8]) {
        if catch_unwind(AssertUnwindSafe(|| exercise(bytes))).is_err() {
            let dump = std::env::temp_dir().join("pikna-rar-panic.rar");
            let _ = std::fs::write(&dump, bytes);
            panic!("{label}: 解码时 panic，样本已存到 {}", dump.display());
        }
    }

    #[test]
    fn flipped_bits_and_cut_off_tails_never_panic() {
        let samples = [
            ("rar5-normal", RAR5_NORMAL, 1500),
            ("rar5-solid", RAR5_SOLID, 1500),
            ("rar4-normal", RAR4_NORMAL, 300),
            ("rar4-unicode", RAR4_UNICODE, 800),
            ("rar4-windows", RAR4_WINDOWS, 800),
            ("rar4-subblock", RAR4_SUBBLOCK, 800),
        ];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for (label, original, rounds) in samples {
            // 随机翻位 / 改字节
            for round in 0..rounds {
                let mut bytes = original.to_vec();
                for _ in 0..1 + rng.next() % 3 {
                    let at = (rng.next() % bytes.len() as u64) as usize;
                    if rng.next() & 1 == 0 {
                        bytes[at] ^= 1 << (rng.next() % 8);
                    } else {
                        bytes[at] = rng.next() as u8;
                    }
                }
                assert_never_panics(&format!("{label} 第 {round} 轮"), &bytes);
            }
            // 在任意位置截断
            let step = (original.len() / 400).max(1);
            for len in (0..original.len()).step_by(step) {
                assert_never_panics(&format!("{label} 截到 {len}"), &original[..len]);
            }
        }
    }

    #[test]
    fn the_slot_keeps_one_archive_and_a_change_invalidates_it() {
        // 用自己的缓存槽：全局那个会被并行跑的别的测试顶掉
        let slot = Slot::new();
        let file = TempFile::new("rar5-cache.rar", &rar5(&[("a.png", b"1")]));
        let stamp = stamp_of(file.path()).unwrap();
        let first = Arc::new(open(file.path(), any).unwrap());
        slot.put(file.path(), stamp, first.clone());
        assert!(Arc::ptr_eq(&slot.get(file.path(), stamp).unwrap(), &first));

        // 换一个路径或指纹都不命中
        assert!(slot.get(Path::new("other.rar"), stamp).is_none());
        file.rewrite(&rar5(&[("a.png", b"1"), ("b.png", b"22")]));
        let changed = stamp_of(file.path()).unwrap();
        assert_ne!(changed, stamp);
        assert!(slot.get(file.path(), changed).is_none());

        // 换成新的之后，旧的就不在槽里了
        let second = Arc::new(open(file.path(), any).unwrap());
        slot.put(file.path(), changed, second.clone());
        assert!(Arc::ptr_eq(&slot.current().unwrap(), &second));
        assert!(slot.get(file.path(), changed).is_some());
    }

    #[test]
    fn names_that_differ_only_in_case_are_kept_apart() {
        let bytes = rar5(&[("A.png", b"upper"), ("a.png", b"lower")]);
        let file = TempFile::new("rar5-case.rar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(opened.read("A.png").unwrap(), b"upper");
        assert_eq!(opened.read("a.png").unwrap(), b"lower");
        let unique: HashSet<_> = opened.names().collect();
        assert_eq!(unique.len(), 2);
    }
}
