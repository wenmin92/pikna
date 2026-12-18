use std::io;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{tr_fmt, with_lang, Lang};

/// 某种语言里，一个 `io::Error` 说成什么。
fn said(lang: Lang, e: &io::Error) -> String {
    with_lang(lang, || io_error(e))
}

/// 某种语言里，一段第三方原话说成什么。
fn quoted(lang: Lang, text: &str) -> String {
    with_lang(lang, || library(text))
}

/// 认得的种类（见 `kind_text`）。
const KINDS: &[io::ErrorKind] = &[
    io::ErrorKind::NotFound,
    io::ErrorKind::PermissionDenied,
    io::ErrorKind::AlreadyExists,
    io::ErrorKind::StorageFull,
    io::ErrorKind::ReadOnlyFilesystem,
    io::ErrorKind::InvalidFilename,
    io::ErrorKind::IsADirectory,
    io::ErrorKind::NotADirectory,
    io::ErrorKind::DirectoryNotEmpty,
    io::ErrorKind::FileTooLarge,
    io::ErrorKind::ResourceBusy,
    io::ErrorKind::ExecutableFileBusy,
    io::ErrorKind::OutOfMemory,
    io::ErrorKind::UnexpectedEof,
    io::ErrorKind::InvalidData,
    io::ErrorKind::InvalidInput,
    io::ErrorKind::TimedOut,
    io::ErrorKind::Unsupported,
];

#[test]
fn every_known_kind_is_said_in_each_language_and_not_in_the_systems_words() {
    for &kind in KINDS {
        let e = io::Error::from(kind);
        let zh = said(Lang::Zh, &e);
        let en = said(Lang::En, &e);
        assert!(has_cjk(&zh), "{kind:?}：中文界面里是 {zh:?}");
        assert!(
            !en.is_empty() && !has_cjk(&en),
            "{kind:?}：英文界面里是 {en:?}"
        );
        // 标准库给的是英文：中文界面里一个字也不能漏进来
        assert_ne!(zh, e.to_string(), "{kind:?}");
    }
}

#[test]
fn the_common_kinds_use_the_wording_the_rest_of_the_program_already_has() {
    let missing = io::Error::from(io::ErrorKind::NotFound);
    assert_eq!(said(Lang::Zh, &missing), "找不到这个文件");
    assert_eq!(said(Lang::En, &missing), "File not found");
    let denied = io::Error::from(io::ErrorKind::PermissionDenied);
    assert_eq!(said(Lang::Zh, &denied), "没有权限");
    assert_eq!(said(Lang::En, &denied), "No permission");
    // 说“内存不足”的话，别处靠这句话认出这一类失败（不记进缓存），两种语言都得带着
    let memory = io::Error::from(io::ErrorKind::OutOfMemory);
    for lang in Lang::ALL {
        assert!(
            memory::is_shortage(&said(lang, &memory)),
            "{lang:?}：{}",
            said(lang, &memory)
        );
    }
}

#[cfg(windows)]
#[test]
fn windows_codes_without_a_kind_mean_in_use() {
    for code in [32, 33, 1224] {
        let e = io::Error::from_raw_os_error(code);
        assert_eq!(said(Lang::Zh, &e), "文件正被其他程序使用", "{code}");
        assert_eq!(
            said(Lang::En, &e),
            "The file is in use by another program",
            "{code}"
        );
    }
}

/// Network-level failures (server unreachable, share gone) must not be read as
/// "file not found" even where std maps them to `NotFound` — the file may be
/// back when the network is (Issue #63).
#[cfg(windows)]
#[test]
fn windows_network_codes_say_the_network_is_away_not_the_file() {
    for code in [51, 53, 64, 67, 1231] {
        let e = io::Error::from_raw_os_error(code);
        assert_eq!(
            said(Lang::Zh, &e),
            "网络位置够不着，服务器没有应答",
            "{code}"
        );
        assert_eq!(
            said(Lang::En, &e),
            "The network location can’t be reached; the server didn’t answer",
            "{code}"
        );
    }
    // ERROR_BAD_NETPATH (53) really does map to `NotFound` in std — the reason this
    // interception has to come before the kind-based wording
    assert_eq!(
        io::Error::from_raw_os_error(53).kind(),
        io::ErrorKind::NotFound
    );
}

#[cfg(windows)]
#[test]
fn a_system_error_nobody_knows_keeps_the_systems_own_words() {
    // ERROR_INVALID_FUNCTION：标准库没给它种类。没话好说时，系统的原话（带错误码）比什么都不说强
    let e = io::Error::from_raw_os_error(1);
    assert!(kind_text(e.kind()).is_none(), "换个没有种类的错误码：{e}");
    for lang in Lang::ALL {
        assert_eq!(said(lang, &e), e.to_string());
    }
}

#[test]
fn an_error_with_words_of_its_own_is_said_with_those_not_with_its_kind() {
    // 别的库造的，说明才是原因：认得的换成人话
    let flate = io::Error::new(io::ErrorKind::InvalidData, "corrupt deflate stream");
    assert_eq!(said(Lang::Zh, &flate), "压缩数据已损坏");
    assert_eq!(said(Lang::En, &flate), "The compressed data is damaged");
    // 自己的话（已经是界面语言的）原样，不再包一层
    let own = io::Error::other("已取消");
    for lang in Lang::ALL {
        assert_eq!(said(lang, &own), "已取消");
    }
    // 认不得的英文原话：中文界面标明是原文，英文界面本来就是英文，原样
    let odd = io::Error::new(io::ErrorKind::InvalidData, "something odd happened.");
    assert_eq!(said(Lang::Zh, &odd), "原始报错：something odd happened");
    assert_eq!(said(Lang::En, &odd), "something odd happened");
}

#[test]
fn the_wording_for_each_known_library_phrase_exists_in_english() {
    for (needle, msg) in KNOWN {
        assert_eq!(
            *needle,
            needle.to_ascii_lowercase(),
            "片段要写成小写：{needle}"
        );
        assert!(has_cjk(msg.zh()), "{needle}：原文要是中文");
        let en = with_lang(Lang::En, || msg.tr());
        assert!(
            !en.is_empty() && !has_cjk(en),
            "{needle}：英文界面里是 {en:?}"
        );
    }
}

#[test]
fn library_phrases_are_recognised_whatever_their_case_and_surroundings() {
    for text in [
        "failed to fill whole buffer",
        "IO Error: failed to fill whole buffer",
        "I/O errors Not enough bytes, expected 64 but found 56",
        "unexpected end of file",
    ] {
        assert_eq!(
            quoted(Lang::Zh, text),
            "文件不完整，数据提前结束了",
            "{text}"
        );
        assert_eq!(
            quoted(Lang::En, text),
            "The file is incomplete: its data ends too early",
            "{text}"
        );
    }
    assert_eq!(
        quoted(
            Lang::Zh,
            "CRC error: expected 0x1 have 0x2 while decoding ChunkType { type: IHDR }"
        ),
        "数据校验没有通过，文件可能已损坏"
    );
    assert_eq!(
        quoted(Lang::Zh, "\"Found a marker with invalid length:0\\n\""),
        "文件里有读不懂的部分，可能已损坏"
    );
    assert_eq!(
        quoted(
            Lang::En,
            "corrupt gzip stream does not have a matching checksum"
        ),
        "The compressed data is damaged"
    );
}

#[test]
fn what_a_library_says_that_nobody_translated_is_quoted_tidily() {
    // `Debug` 出来的带引号与 `\n`，句末的句号也不要；中文界面里标明是原文
    assert_eq!(
        quoted(
            Lang::Zh,
            "\"Encountered Huffman table with excessive length in DHT\\n\""
        ),
        "原始报错：Encountered Huffman table with excessive length in DHT"
    );
    assert_eq!(
        quoted(
            Lang::En,
            "\"Encountered Huffman table with excessive length in DHT\\n\""
        ),
        "Encountered Huffman table with excessive length in DHT"
    );
    assert_eq!(
        quoted(Lang::En, "  tag `BitsPerSample` is wrong.\n"),
        "tag `BitsPerSample` is wrong"
    );
}

/// 某种语言里，解码器的一段原话说成什么。
fn decoded(lang: Lang, text: &str) -> String {
    with_lang(lang, || decoder(text))
}

#[test]
fn what_decoders_say_about_a_short_or_oversized_file_is_said_plainly() {
    // 各家解码库说“数据不够”的说法
    for text in [
        "image truncated",
        "Premature End of image",
        "frame data is incomplete",
        "reader ended before parsing image header",
        "ExhaustedData",
    ] {
        assert_eq!(
            decoded(Lang::Zh, text),
            "文件不完整，数据提前结束了",
            "{text}"
        );
        assert_eq!(
            decoded(Lang::En, text),
            "The file is incomplete: its data ends too early",
            "{text}"
        );
    }
    // 超出了解码库自己的上限：说图太大，别说文件坏了
    for text in [
        "Memory limit exceeded",
        "Image width 64512 greater than width limit 16384. If use `set_limits` if you want to support huge images",
        "Format error decoding Bmp: Image too large (one of (16, 16777224) > soft limit of 65535)",
        "LargeDimensions(16384)",
        "image is too large",
    ] {
        assert_eq!(decoded(Lang::Zh, text), "图像太大", "{text}");
        assert_eq!(decoded(Lang::En, text), "the image is too large", "{text}");
    }
    // PNG 的块次序不对：原话里一大段块类型的调试输出，没有读的价值
    let chunk = "ChunkType { type: IHAT, critical: true, private: false, reserved: false, safecopy: false } chunk appeared before IHDR chunk";
    assert_eq!(decoded(Lang::Zh, chunk), "文件里有读不懂的部分，可能已损坏");
}

#[test]
fn a_decoder_phrase_nobody_knows_gets_a_general_sentence_with_the_original_in_brackets() {
    let odd = "\"Bogus Huffman table definition\\n\"";
    assert_eq!(
        decoded(Lang::Zh, odd),
        "文件已损坏，或者用了不支持的特性（原始报错：Bogus Huffman table definition）"
    );
    assert_eq!(
        decoded(Lang::En, odd),
        "The file is damaged, or uses a feature that isn’t supported (original error: Bogus Huffman table definition)"
    );
    // 认得的与已经是人话的，同 `library`
    for lang in Lang::ALL {
        assert_eq!(
            decoded(lang, "unexpected end of file"),
            quoted(lang, "unexpected end of file")
        );
        assert_eq!(decoded(lang, "文件被截断"), "文件被截断");
        assert_eq!(decoded(lang, "0x80004005"), "0x80004005");
    }
}

#[test]
fn text_that_is_already_in_a_language_or_is_not_words_passes_through() {
    for lang in Lang::ALL {
        assert_eq!(quoted(lang, "文件被截断"), "文件被截断");
        assert_eq!(quoted(lang, "PNG: 数据损坏"), "PNG: 数据损坏");
        assert_eq!(quoted(lang, "0x80004005"), "0x80004005");
        assert_eq!(quoted(lang, ""), "");
    }
}

#[test]
fn our_own_english_wording_is_not_mistaken_for_a_library_phrase() {
    // 英文界面里，自己的译文也有 “restart marker”“unexpected end of data” 这类字眼，不能被换掉
    for text in [
        "a restart marker is missing",
        "the file ended before the EOI marker",
        "unexpected end of data",
        "an SOI marker appears in the middle of the file",
    ] {
        assert_eq!(quoted(Lang::En, text), text);
    }
}

#[test]
fn an_io_error_among_the_arguments_is_said_in_the_interface_language() {
    let e = io::Error::from(io::ErrorKind::NotFound);
    let by_ref = &e;
    let by_ref_ref = &by_ref;
    for (lang, named, positional) in [
        (
            Lang::Zh,
            "读取失败: 找不到这个文件",
            "找不到文件 找不到这个文件",
        ),
        (
            Lang::En,
            "Read failed: File not found",
            "File not found: File not found",
        ),
    ] {
        with_lang(lang, || {
            assert_eq!(tr_fmt!("读取失败: {e}", e = e), named);
            assert_eq!(tr_fmt!("读取失败: {e}", e = by_ref), named);
            assert_eq!(tr_fmt!("读取失败: {e}", e = by_ref_ref), named);
            assert_eq!(tr_fmt!("找不到文件 {}", e), positional);
        });
    }
}

#[test]
fn the_other_arguments_are_shown_exactly_as_before() {
    let name = String::from("a.png");
    let path = std::path::Path::new("dir/a.png");
    with_lang(Lang::En, || {
        assert_eq!(
            tr_fmt!("找不到 {path}", path = path.display()),
            "can’t find dir/a.png"
        );
        assert_eq!(tr_fmt!("找不到 {}", name), "Can’t find a.png");
        assert_eq!(
            tr_fmt!("跳过 {} 张（输出已存在）", 3),
            "Skipped: 3 (output already exists)"
        );
    });
}
