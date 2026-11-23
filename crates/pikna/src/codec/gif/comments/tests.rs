use super::*;
use crate::lossless::MAX_COMMENT_BYTES;

/// 一串子块：每块一个长度字节加内容，最后一个 0。
fn sub_blocks(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.push(part.len() as u8);
        out.extend_from_slice(part);
    }
    out.push(0);
    out
}

fn extension(label: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![0x21, label];
    out.extend(sub_blocks(parts));
    out
}

fn comment_block(text: &[u8]) -> Vec<u8> {
    let chunks: Vec<&[u8]> = text.chunks(255).collect();
    extension(0xFE, &chunks)
}

/// 一幅 1×1 的 GIF：全局颜色表两项，`before` 放在第一幅图像之前，`between` 在两幅之间，
/// `after` 在最后一幅之后、结尾之前。图像数据是随便填的：这里只看块的结构。
fn gif_with(before: &[u8], between: &[u8], after: &[u8]) -> Vec<u8> {
    let image = |packed: u8, table: &[u8]| {
        let mut out = vec![0x2C, 0, 0, 0, 0, 1, 0, 1, 0, packed];
        out.extend_from_slice(table);
        out.extend([2]);
        out.extend(sub_blocks(&[&[0x44, 0x01]]));
        out
    };
    let mut gif = b"GIF89a".to_vec();
    gif.extend([1, 0, 1, 0, 0x80, 0, 0]);
    gif.extend([0, 0, 0, 255, 255, 255]);
    gif.extend_from_slice(before);
    gif.extend(image(0, &[]));
    gif.extend_from_slice(between);
    // 第二幅带局部颜色表（四项）：跳过它才找得到后面的块
    gif.extend(image(0x81, &[0; 12]));
    gif.extend_from_slice(after);
    gif.push(0x3B);
    gif
}

fn texts(data: &[u8]) -> Vec<String> {
    comments(data)
        .iter()
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect()
}

#[test]
fn comments_are_found_wherever_they_sit_in_the_stream() {
    let gif = gif_with(
        &comment_block(b"first"),
        &comment_block(b"second"),
        &comment_block(b"third"),
    );
    assert_eq!(texts(&gif), ["first", "second", "third"]);
    assert!(texts(&gif_with(&[], &[], &[])).is_empty());
}

#[test]
fn a_comment_in_several_sub_blocks_is_put_back_together() {
    let long = "字".repeat(300); // 900 字节，要分四块
    let gif = gif_with(&comment_block(long.as_bytes()), &[], &[]);
    assert_eq!(texts(&gif), [long.as_str()]);
    // 空的注释块也是一条（内容为空）
    assert_eq!(texts(&gif_with(&extension(0xFE, &[]), &[], &[])), [""]);
}

#[test]
fn other_extensions_are_stepped_over() {
    let others = [
        // 图形控制：标志、延时、透明色下标
        extension(0xF9, &[&[0x05, 10, 0, 1]]),
        // 循环次数
        extension(0xFF, &[b"NETSCAPE2.0", &[1, 0, 0]]),
        // 纯文本：一个 12 字节的头，再跟文字子块
        extension(0x01, &[&[0; 12], b"hello", b" world"]),
        // 没人认识的
        extension(0x77, &[b"x", b"yz"]),
    ]
    .concat();
    let gif = gif_with(
        &[others.clone(), comment_block(b"after the others")].concat(),
        &others,
        &[],
    );
    assert_eq!(texts(&gif), ["after the others"]);
}

#[test]
fn a_damaged_file_gives_what_was_found_before_the_damage() {
    let gif = gif_with(&comment_block(b"one"), &comment_block(b"two"), &[]);
    // 在任何位置截断都不能出错，读到的是完整的那些
    for len in 0..gif.len() {
        let found = texts(&gif[..len]);
        assert!(found.len() <= 2, "{len}: {found:?}");
        for (i, text) in found.iter().enumerate() {
            assert_eq!(text, ["one", "two"][i], "{len}");
        }
    }
    assert_eq!(texts(&gif).len(), 2);
    // 块的标记不对：读到这里为止
    let bad = gif_with(&comment_block(b"one"), &[0x55], &comment_block(b"lost"));
    assert_eq!(texts(&bad), ["one"]);
    // 块的长度谎报：说有 200 个字节，文件到不了那么远
    let lying = gif_with(&[0x21, 0xFE, 200, b'a', b'b'], &[], &[]);
    assert!(texts(&lying).is_empty());
}

#[test]
fn what_is_not_a_gif_has_no_comments() {
    assert!(comments(b"").is_empty());
    assert!(comments(b"GIF").is_empty());
    assert!(comments(b"not a gif at all").is_empty());
    assert!(comments(&[0xFF, 0xD8, 0xFF, 0xFE, 0, 4, b'h', b'i']).is_empty());
}

#[test]
fn comments_become_the_notes_and_one_whole_comment() {
    let gif = gif_with(
        &[
            comment_block("拍于海边".as_bytes()),
            comment_block(b"  "),
            comment_block(b"a\0b"),
            comment_block(b"caf\xE9"),
        ]
        .concat(),
        &[],
        &[],
    );
    let meta = metadata(&gif);
    // 全部进“说明”：空白的不要，NUL 去掉，坏字节换成 U+FFFD
    let notes: Vec<&str> = meta.notes.iter().map(|n| n.1.as_str()).collect();
    assert_eq!(notes, ["拍于海边", "ab", "caf\u{FFFD}"]);
    assert!(meta.notes.iter().all(|n| n.0 == "注释"));
    // 合成一条：几段用换行隔开
    assert_eq!(meta.comment.as_deref(), Some("拍于海边\nab\ncaf\u{FFFD}"));
    assert_eq!(meta.exif, None);
    assert_eq!(meta.icc, None);
    // 没有注释：什么也没有
    assert_eq!(metadata(&gif_with(&[], &[], &[])), Metadata::default());
}

#[test]
fn a_comment_too_long_to_write_back_is_only_shown() {
    let long = "a".repeat(MAX_COMMENT_BYTES + 1);
    let gif = gif_with(&comment_block(long.as_bytes()), &[], &[]);
    let meta = metadata(&gif);
    assert_eq!(meta.comment, None, "写回去只能截断，宁可不带");
    assert_eq!(meta.notes.len(), 1);
    assert!(meta.notes[0].1.ends_with('…'), "说明里是截短的样子");
    // 条数也有上限
    let many = comment_block(b"x").repeat(meta::MAX_NOTES + 10);
    assert_eq!(
        metadata(&gif_with(&many, &[], &[])).notes.len(),
        meta::MAX_NOTES
    );
}
