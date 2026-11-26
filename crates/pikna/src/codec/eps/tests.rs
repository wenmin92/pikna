use super::*;
use crate::codec::fixture_tests::{assert_quads, OPAQUE};
use crate::codec::preview::{base64, MAX_XMP_ELEMENT};
use crate::codec::{decode_hint, sniff, Kind};

const DEFLATE_TIFF: &[u8] = include_bytes!("../../../tests/fixtures/deflate.tif");
const GRADIENT_JPEG: &[u8] = include_bytes!("../../../tests/fixtures/gradient.jpg");
const THUMB_JPEG: &[u8] = include_bytes!("../../../tests/fixtures/thumb.jpg");
#[cfg(feature = "metafile")]
const QUAD_WMF: &[u8] = include_bytes!("../../../tests/fixtures/quad.wmf");

/// 没有预览的 PostScript 正文。
const PLAIN: &[u8] = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 16 8\n%%EndComments\n\
    1 0 0 setrgbcolor 0 0 16 8 rectfill\nshowpage\n";

/// 按 EPSF 规范拼 DOS 二进制头的文件：魔数，PostScript、WMF、TIFF 各自的位置与长度，校验和；
/// 后面依次接 PostScript、WMF、TIFF（空的那段在头里记成位置 0、长度 0）。
fn dos(postscript: &[u8], wmf: &[u8], tiff: &[u8]) -> Vec<u8> {
    let ps_at = DOS_HEADER;
    let wmf_at = ps_at + postscript.len();
    let tiff_at = wmf_at + wmf.len();
    let mut out = DOS_MAGIC.to_vec();
    for (at, len) in [
        (ps_at, postscript.len()),
        (wmf_at, wmf.len()),
        (tiff_at, tiff.len()),
    ] {
        let at = if len == 0 { 0 } else { at };
        out.extend((at as u32).to_le_bytes());
        out.extend((len as u32).to_le_bytes());
    }
    out.extend([0xFF, 0xFF]);
    assert_eq!(out.len(), DOS_HEADER);
    out.extend(postscript);
    out.extend(wmf);
    out.extend(tiff);
    out
}

/// 带 EPSI 预览的 PostScript：`rows` 里每个字符串是一行数据（写在 `% ` 后面）。
fn epsi_file(width: usize, height: usize, depth: usize, rows: &[&str]) -> Vec<u8> {
    let mut text = format!(
        "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 {width} {height}\n%%EndComments\n\
         %%BeginPreview: {width} {height} {depth} {}\n",
        rows.len()
    );
    for row in rows {
        text.push_str("% ");
        text.push_str(row);
        text.push('\n');
    }
    text.push_str("%%EndPreview\n%%BeginProlog\n%%EndProlog\nshowpage\n");
    text.into_bytes()
}

fn grays(d: &Decoded) -> Vec<u8> {
    d.frames[0]
        .bmp
        .px
        .iter()
        .map(|&p| (p & 0xFF) as u8)
        .collect()
}

fn why(result: Result<Decoded, Error>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "（不认得）".into(),
        Ok(d) => panic!("本该失败，却解出了 {} 帧", d.frames.len()),
    }
}

// ───────────────────────────── 识别 ─────────────────────────────

#[test]
fn eps_is_recognized_by_its_magic_not_by_its_name() {
    assert!(is_eps(&dos(PLAIN, &[], &[])));
    assert!(is_eps(PLAIN));
    assert!(is_eps(b"%!PS"));
    assert!(!is_eps(b"%PDF-1.4"));
    assert!(!is_eps(b"%!"));
    assert!(!is_eps(b""));
    assert!(!is_eps(&DOS_MAGIC[..3]));
    // 总入口按魔数认，不看扩展名；别的格式的数据不会被它抢走
    assert_eq!(sniff(PLAIN, None), Some(Kind::Eps));
    assert_eq!(sniff(PLAIN, Some("png")), Some(Kind::Eps));
    assert_eq!(sniff(&dos(PLAIN, &[], &[]), None), Some(Kind::Eps));
    assert_ne!(
        sniff(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n", None),
        Some(Kind::Eps)
    );
    assert_ne!(
        sniff(b"<svg xmlns='http://www.w3.org/2000/svg'/>", None),
        Some(Kind::Eps)
    );
}

// ───────────────────────────── DOS 二进制头 ─────────────────────────────

#[test]
fn a_tiff_preview_in_the_dos_header_is_shown() {
    let file = dos(PLAIN, &[], DEFLATE_TIFF);
    let d = decode(&file).unwrap();
    assert_eq!(d.format, "EPS");
    assert!(d.note.as_deref().unwrap().contains("预览"));
    assert_eq!(d.frames.len(), 1);
    assert_quads(&d.frames[0].bmp, OPAQUE, 0);
}

#[test]
fn the_sections_may_come_in_any_order_and_the_checksum_is_not_checked() {
    // TIFF 在前、PostScript 在后，校验和乱填
    let mut file = DOS_MAGIC.to_vec();
    let tiff_at = DOS_HEADER;
    let ps_at = tiff_at + DEFLATE_TIFF.len();
    for (at, len) in [(ps_at, PLAIN.len()), (0, 0), (tiff_at, DEFLATE_TIFF.len())] {
        file.extend((at as u32).to_le_bytes());
        file.extend((len as u32).to_le_bytes());
    }
    file.extend([0x12, 0x34]);
    file.extend(DEFLATE_TIFF);
    file.extend(PLAIN);
    let d = decode(&file).unwrap();
    assert_quads(&d.frames[0].bmp, OPAQUE, 0);
}

#[test]
fn a_tiff_preview_beats_the_epsi_one() {
    let epsi = epsi_file(8, 2, 1, &["FF", "00"]);
    let d = decode(&dos(&epsi, &[], DEFLATE_TIFF)).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (16, 8));
}

#[test]
fn a_tiff_preview_does_not_pass_on_its_own_metadata_or_pages() {
    let pages: &[u8] = include_bytes!("../../../tests/fixtures/pages3.tif");
    let d = decode(&dos(PLAIN, &[], pages)).unwrap();
    assert_eq!(d.frames.len(), 1);
    assert!(!d.paged);
    assert!(d.meta.exif.is_none() && d.meta.xmp.is_none() && d.meta.iptc.is_none());
}

#[test]
fn a_broken_tiff_preview_falls_back_to_the_epsi_one() {
    let epsi = epsi_file(8, 2, 1, &["FF", "00"]);
    let d = decode(&dos(&epsi, &[], b"II*\0 this is not a tiff at all")).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (8, 2));
}

#[test]
fn a_broken_tiff_preview_without_a_fallback_says_so() {
    let message = why(decode(&dos(PLAIN, &[], b"II*\0 this is not a tiff at all")));
    assert!(message.contains("TIFF 预览打不开"), "{message}");
}

#[test]
fn a_metafile_only_preview_is_explained() {
    let message = why(decode(&dos(
        PLAIN,
        &[0xD7, 0xCD, 0xC6, 0x9A, 0, 0, 0, 0],
        &[],
    )));
    assert!(message.contains("WMF"), "{message}");
    assert!(message.contains("Ghostscript"), "{message}");
}

/// 图元文件预览（Windows 才画得了）：画出来是 2:1 的四象限图。
#[cfg(all(windows, feature = "metafile"))]
fn assert_wmf_preview(d: &Decoded) {
    assert_eq!(d.format, "EPS");
    assert!(
        d.note.as_deref().unwrap().contains("图元文件"),
        "{:?}",
        d.note
    );
    assert_eq!(d.frames.len(), 1);
    let bmp = &d.frames[0].bmp;
    assert_eq!(bmp.w, 2048);
    assert!(bmp.h.abs_diff(1024) <= 1, "{}×{}", bmp.w, bmp.h);
    crate::codec::metafile::samples::assert_picture(bmp, OPAQUE, 1);
}

#[cfg(all(windows, feature = "metafile"))]
#[test]
fn a_wmf_preview_in_the_dos_header_is_drawn() {
    assert_wmf_preview(&decode(&dos(PLAIN, QUAD_WMF, &[])).unwrap());
}

#[cfg(all(windows, feature = "metafile"))]
#[test]
fn a_wmf_preview_beats_the_epsi_one_and_loses_to_the_tiff_one() {
    let epsi = epsi_file(8, 2, 1, &["FF", "00"]);
    assert_wmf_preview(&decode(&dos(&epsi, QUAD_WMF, &[])).unwrap());
    let d = decode(&dos(&epsi, QUAD_WMF, DEFLATE_TIFF)).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (16, 8));
}

#[cfg(all(windows, feature = "metafile"))]
#[test]
fn a_broken_tiff_preview_falls_back_to_the_wmf_one() {
    let file = dos(PLAIN, QUAD_WMF, b"II*\0 this is not a tiff at all");
    assert_wmf_preview(&decode(&file).unwrap());
}

#[cfg(all(not(windows), feature = "metafile"))]
#[test]
fn a_wmf_preview_is_explained_when_this_system_cannot_draw_it() {
    let message = why(decode(&dos(PLAIN, QUAD_WMF, &[])));
    assert!(message.contains("WMF"), "{message}");
    assert!(message.contains("Windows"), "{message}");
    assert!(message.contains("Ghostscript"), "{message}");
}

#[test]
fn a_wmf_segment_that_points_outside_the_file_does_not_spoil_the_other_previews() {
    let epsi = epsi_file(8, 2, 1, &["FF", "00"]);
    let mut file = dos(&epsi, &[0xD7, 0xCD, 0xC6, 0x9A, 0, 0, 0, 0], &[]);
    // WMF 段的位置记到了文件外面
    file[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    let d = decode(&file).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (8, 2));
}

#[test]
fn a_section_past_the_end_of_the_file_is_reported() {
    let file = dos(PLAIN, &[], DEFLATE_TIFF);
    for cut in [
        file.len() - 1,
        file.len() - DEFLATE_TIFF.len() / 2,
        DOS_HEADER + 1,
    ] {
        let message = why(decode(&file[..cut]));
        assert!(message.contains("不完整"), "切到 {cut}：{message}");
    }
}

#[test]
fn a_truncated_header_is_reported() {
    let file = dos(PLAIN, &[], DEFLATE_TIFF);
    for cut in 4..DOS_HEADER {
        let message = why(decode(&file[..cut]));
        assert!(message.contains("文件头不完整"), "切到 {cut}：{message}");
    }
}

#[test]
fn absurd_positions_and_lengths_in_the_header_do_not_panic() {
    let file = dos(PLAIN, &[], DEFLATE_TIFF);
    for field in [4, 8, 12, 16, 20, 24] {
        for value in [u32::MAX, u32::MAX - 1, 0x8000_0000, 1, 29, 30, 31] {
            let mut bad = file.clone();
            bad[field..field + 4].copy_from_slice(&value.to_le_bytes());
            // 结果不论，别崩
            let _ = decode(&bad);
        }
    }
}

#[test]
fn a_wrong_postscript_record_does_not_hide_a_good_tiff_preview() {
    let mut file = dos(PLAIN, &[], DEFLATE_TIFF);
    file[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_quads(&decode(&file).unwrap().frames[0].bmp, OPAQUE, 0);
}

// ───────────────────────────── EPSI ─────────────────────────────

#[test]
fn one_bit_previews_are_black_where_the_bit_is_set_and_start_at_the_top() {
    // 上一行全 1，下一行全 0
    let d = decode(&epsi_file(8, 2, 1, &["FF", "00"])).unwrap();
    assert_eq!(d.format, "EPS");
    assert!(d.note.as_deref().unwrap().contains("预览"));
    let mut expected = vec![0u8; 8];
    expected.extend([255; 8]);
    assert_eq!(grays(&d), expected);
}

#[test]
fn bits_run_from_the_high_end_and_rows_are_padded_to_whole_bytes() {
    // 宽 10：每行 2 字节，后 6 位是补的；B5 40 = 1011 0101 01|00 0000
    let d = decode(&epsi_file(10, 2, 1, &["B540", "0000"])).unwrap();
    let bw = |bit: u8| if bit == 1 { 0 } else { 255 };
    let mut expected: Vec<u8> = [1, 0, 1, 1, 0, 1, 0, 1, 0, 1].map(bw).to_vec();
    expected.extend([255; 10]);
    assert_eq!(grays(&d), expected);
}

#[test]
fn two_four_and_eight_bit_previews_run_from_white_to_black() {
    // 2 位：0、1、2、3 → 白、浅灰、深灰、黑
    let d = decode(&epsi_file(4, 1, 2, &["1B"])).unwrap();
    assert_eq!(grays(&d), [255, 170, 85, 0]);
    // 4 位：0、15、5、10
    let d = decode(&epsi_file(4, 1, 4, &["0F5A"])).unwrap();
    assert_eq!(grays(&d), [255, 0, 170, 85]);
    // 8 位
    let d = decode(&epsi_file(3, 1, 8, &["0080FF"])).unwrap();
    assert_eq!(grays(&d), [255, 127, 0]);
}

#[test]
fn epsi_rows_may_be_split_and_stray_characters_are_ignored() {
    // 一行数据折成几行；夹着空格、制表符、百分号和大小写混用的字母；行尾 CRLF 或 CR
    for newline in ["\n", "\r\n", "\r"] {
        let text = [
            "%!PS-Adobe-2.0 EPSF-1.2",
            "%%BoundingBox: 0 0 16 2",
            "%%BeginPreview: 16 2 1 4",
            "% F\tF ",
            "%% 00 is a comment-looking line, but the data goes on below",
        ]
        .join(newline);
        // `%%` 打头的行结束预览：这里故意放在数据中间，剩下的数据拿不到，应当报告不完整
        let message = why(decode(text.as_bytes()));
        assert!(message.contains("不完整"), "{newline:?}：{message}");

        let text = [
            "%!PS-Adobe-2.0 EPSF-1.2",
            "%%BoundingBox: 0 0 16 2",
            "%%BeginPreview: 16 2 1 4",
            "% F\tF ",
            "%",
            "%  F f",
            "% %0 %x 0",
            "% 0 0",
            "%%EndPreview",
            "showpage",
        ]
        .join(newline);
        let d = decode(text.as_bytes()).unwrap();
        let mut expected = vec![0u8; 16];
        expected.extend([255; 16]);
        assert_eq!(grays(&d), expected, "{newline:?}");
    }
}

#[test]
fn an_odd_number_of_hex_digits_is_not_enough_for_the_last_byte() {
    let message = why(decode(&epsi_file(8, 2, 1, &["FF", "0"])));
    assert!(message.contains("不完整"), "{message}");
    // 半个字节也不凑数：完整的字节数够了就行，多出来的忽略
    let d = decode(&epsi_file(8, 1, 1, &["FF0"])).unwrap();
    assert_eq!(grays(&d), [0; 8]);
}

#[test]
fn data_beyond_the_declared_size_is_ignored() {
    let d = decode(&epsi_file(8, 1, 1, &["FF", "00", "AA"])).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (8, 1));
    assert_eq!(grays(&d), [0; 8]);
}

#[test]
fn the_end_markers_stop_the_data_even_when_their_letters_look_like_hex() {
    // “%%EndImage”里的 E、d 也是十六进制字符，不能被当成数据
    let text = "%!PS-Adobe-2.0 EPSF-1.2\n%%BeginPreview: 8 2 1 2\n% FF\n%%EndImage\n%%EndPreview\n";
    let message = why(decode(text.as_bytes()));
    assert!(message.contains("不完整"), "{message}");
    let text =
        "%!PS-Adobe-2.0 EPSF-1.2\n%%BeginPreview: 8 2 1 2\n% FF\n% 00\n%%EndImage\n%%EndPreview\n";
    assert!(decode(text.as_bytes()).is_ok());
}

#[test]
fn a_preview_that_is_not_data_lines_ends_where_the_data_ends() {
    let text = "%!PS-Adobe-2.0 EPSF-1.2\n%%BeginPreview: 8 2 1 2\n% FF\nshowpage\n% 00\n";
    let message = why(decode(text.as_bytes()));
    assert!(message.contains("不完整"), "{message}");
}

#[test]
fn bad_preview_headers_are_reported() {
    for (header, expect) in [
        ("%%BeginPreview:", "缺宽"),
        ("%%BeginPreview: 8", "缺宽"),
        ("%%BeginPreview: 8 2", "缺宽"),
        ("%%BeginPreview: eight 2 1 2", "缺宽"),
        ("%%BeginPreview: -8 2 1 2", "缺宽"),
        ("%%BeginPreview: 8 2 3 2", "位深"),
        ("%%BeginPreview: 8 2 16 2", "位深"),
        ("%%BeginPreview: 8 2 0 2", "位深"),
        ("%%BeginPreview: 0 2 1 2", ""),
        ("%%BeginPreview: 8 0 1 2", ""),
        ("%%BeginPreview: 99999999 99999999 8 2", ""),
    ] {
        let text = format!("%!PS-Adobe-2.0 EPSF-1.2\n{header}\n% FF\n% 00\n%%EndPreview\n");
        let message = why(decode(text.as_bytes()));
        assert!(message.contains(expect), "{header}：{message}");
    }
}

#[test]
fn a_huge_declared_preview_with_little_data_is_refused_without_allocating_it() {
    for (w, h) in [
        (16384, 16384),
        (8, 33_554_432),
        (33_554_432, 8),
        (1 << 28, 1),
    ] {
        let text =
            format!("%!PS-Adobe-2.0 EPSF-1.2\n%%BeginPreview: {w} {h} 8 2\n% FFFF\n%%EndPreview\n");
        let (outcome, peak) = crate::fuzz::measure(|| decode(text.as_bytes()));
        assert!(matches!(outcome, Err(Error::Failed(_))), "{w}×{h}");
        assert!(
            peak < 8 << 20,
            "{w}×{h}：拒绝它不该分配大块内存，实际 {peak}"
        );
    }
}

#[test]
fn a_preview_comment_far_from_the_start_is_not_looked_for() {
    let mut text = b"%!PS-Adobe-3.0 EPSF-3.0\n".to_vec();
    text.extend(b"% filler\n".repeat(PREVIEW_WITHIN / 9 + 2));
    text.extend(b"%%BeginPreview: 8 1 1 1\n% FF\n%%EndPreview\n");
    let message = why(decode(&text));
    assert!(message.contains("没有预览"), "{message}");
}

#[test]
fn postscript_without_a_preview_explains_why_it_cannot_be_drawn() {
    let message = why(decode(PLAIN));
    assert!(message.contains("没有预览"), "{message}");
    assert!(message.contains("PostScript"), "{message}");
    assert!(message.contains("Ghostscript"), "{message}");
}

// ───────────────────────────── XMP 缩略图 ─────────────────────────────

/// 标准 base64（带补位），每 `wrap` 个字符断一行，换行写成 XML 字符实体 `&#xA;`。
fn encode(data: &[u8], wrap: usize) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                text.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    let mut wrapped = String::new();
    for (i, c) in text.chars().enumerate() {
        if wrap > 0 && i > 0 && i % wrap == 0 {
            wrapped.push_str("&#xA;");
        }
        wrapped.push(c);
    }
    wrapped
}

/// 一份只有 XMP 缩略图的 EPS（没有预览，没有 DOS 头）。
fn with_thumbnails(jpegs: &[&[u8]]) -> Vec<u8> {
    let mut text =
        String::from("%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 16 8\n%%EndComments\n");
    text.push_str("%%BeginProlog\n<?xpacket begin='' id='W5M0MpCehiHzreSzNTczkc9d'?>\n<x:xmpmeta xmlns:x='adobe:ns:meta/'>\n");
    for jpeg in jpegs {
        text.push_str("<xmp:Thumbnails><rdf:Alt><rdf:li><xmpGImg:format>JPEG</xmpGImg:format>");
        text.push_str(&format!(
            "<xmpGImg:image>{}</xmpGImg:image>",
            encode(jpeg, 76)
        ));
        text.push_str("</rdf:li></rdf:Alt></xmp:Thumbnails>\n");
    }
    text.push_str("</x:xmpmeta>\n%%EndProlog\nshowpage\n");
    text.into_bytes()
}

#[test]
fn base64_follows_the_standard_alphabet() {
    // RFC 4648 第 10 节的测试向量
    for (plain, text) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64(text.as_bytes()).unwrap(), plain.as_bytes(), "{text}");
    }
    // 不补位也行，空白与实体换行跳过
    assert_eq!(base64(b"Zm9vYg").unwrap(), b"foob");
    assert_eq!(base64(b"Zm9v&#xA;Yg==").unwrap(), b"foob");
    assert_eq!(base64(b" Zm 9v\r\nYg\t").unwrap(), b"foob");
    assert_eq!(base64(b"Zm9v&#10;Yg==").unwrap(), b"foob");
    assert_eq!(base64(b"+/+/").unwrap(), [0xFB, 0xFF, 0xBF]);
}

#[test]
fn base64_refuses_what_is_not_base64() {
    for text in [
        &b"Zm9v!"[..],
        b"Zm9v-_",
        b"Zm9v&#xA",
        b"Zm9v&;",
        b"Zm9v&#x0000000000;Yg",
        "Zm9v你".as_bytes(),
    ] {
        assert!(
            base64(text).is_none(),
            "{:?}",
            String::from_utf8_lossy(text)
        );
    }
}

#[test]
fn base64_round_trips_binary_data_of_every_small_length() {
    let data: Vec<u8> = (0..200u32).map(|i| (i * 37 + i / 3) as u8).collect();
    for len in 0..data.len() {
        for wrap in [0, 7, 76] {
            let text = encode(&data[..len], wrap);
            assert_eq!(
                base64(text.as_bytes()).unwrap(),
                &data[..len],
                "{len}/{wrap}"
            );
        }
    }
}

#[test]
fn an_xmp_thumbnail_is_used_when_nothing_else_is_there() {
    let d = decode(&with_thumbnails(&[GRADIENT_JPEG])).unwrap();
    assert_eq!(d.format, "EPS");
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (16, 8));
    assert!(d.note.as_deref().unwrap().contains("缩略图"));
    // 缩略图的像素不是这个文件里的 JPEG：不能被当成可无损存回去的 JPEG
    assert!(d.jpeg_orientation.is_none());
}

#[test]
fn the_largest_xmp_thumbnail_wins() {
    for order in [[THUMB_JPEG, GRADIENT_JPEG], [GRADIENT_JPEG, THUMB_JPEG]] {
        let d = decode(&with_thumbnails(&order)).unwrap();
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (16, 8));
    }
}

#[test]
fn a_broken_xmp_thumbnail_is_skipped_for_a_good_one() {
    let mut text = with_thumbnails(&[THUMB_JPEG]);
    let junk = b"<xmpGImg:image>not base64 at all!</xmpGImg:image>\n<xmpGImg:image>/9j/4AAQ</xmpGImg:image>\n";
    let at = find(&text, b"</x:xmpmeta>").unwrap();
    text.splice(at..at, junk.iter().copied());
    let d = decode(&text).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (8, 4));
}

#[test]
fn a_dos_header_epsi_and_xmp_preview_come_in_that_order_of_preference() {
    // EPSI 在 XMP 之前
    let mut with_both = epsi_file(8, 2, 1, &["FF", "00"]);
    with_both.extend(with_thumbnails(&[GRADIENT_JPEG]));
    let d = decode(&with_both).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (8, 2));
    // XMP 要在整个文件里找：DOS 头指出的 PostScript 段之外也找得到
    assert!(matches!(
        decode(&dos(PLAIN, &[], &[])),
        Err(Error::Failed(_))
    ));
    let mut file = dos(PLAIN, &[], &[]);
    file.extend(with_thumbnails(&[GRADIENT_JPEG]));
    assert!(decode(&file).is_ok());
}

// ───────────────────────────── 经由总入口 ─────────────────────────────

#[test]
fn the_front_door_hands_eps_files_to_this_decoder() {
    let file = dos(PLAIN, &[], DEFLATE_TIFF);
    for ext in [None, Some("eps"), Some("epsf"), Some("epsi"), Some("ai")] {
        let d = decode_hint(&file, ext).unwrap();
        assert_eq!(d.format, "EPS", "{ext:?}");
    }
    let message = why(decode_hint(PLAIN, Some("eps")));
    assert!(message.contains("没有预览"), "{message}");
}

#[test]
fn find_returns_the_first_complete_occurrence() {
    assert_eq!(find(b"abcabd", b"abd"), Some(3));
    assert_eq!(find(b"aaab", b"aab"), Some(1));
    assert_eq!(find(b"%%%BeginPreview:", BEGIN_PREVIEW), Some(1));
    assert_eq!(find(b"abc", b"abc"), Some(0));
    assert_eq!(find(b"ab", b"abc"), None);
    assert_eq!(find(b"abc", b"d"), None);
    assert_eq!(find(b"", b"a"), None);
    assert_eq!(find(b"abc", b""), None);
}

#[test]
fn an_xmp_thumbnail_far_into_a_big_file_is_still_found() {
    // Adobe 的软件有把 XMP 放在正文后面的：前面几十 MB 的图像数据不能挡住它
    let mut file = b"%!PS-Adobe-3.0 EPSF-3.0\n".to_vec();
    file.extend(b"0123456789abcdef\n".repeat(2 << 20));
    file.extend(with_thumbnails(&[GRADIENT_JPEG]));
    assert!(file.len() > 32 << 20);
    let d = decode(&file).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (16, 8));
}

#[test]
fn a_thumbnail_element_that_never_ends_is_not_decoded() {
    let mut file = b"%!PS-Adobe-3.0 EPSF-3.0\n<xmpGImg:image>".to_vec();
    file.extend(b"A".repeat(MAX_XMP_ELEMENT + 1000));
    let (found, peak) = crate::fuzz::measure(|| xmp_thumbnail(&file, FORMAT));
    assert!(found.is_none());
    assert!(peak < 1 << 20, "实际 {peak}");
    // 刚好在上限之内的不算过长（解不出 JPEG 而已）
    let mut file = b"<xmpGImg:image>".to_vec();
    file.extend(b"A".repeat(MAX_XMP_ELEMENT));
    file.extend(b"</xmpGImg:image>");
    assert!(xmp_thumbnail(&file, FORMAT).is_none());
}

#[test]
fn the_thumbnail_search_alone_is_cheap_on_big_files() {
    // 几十 MB 的 PostScript 里没有缩略图：整个扫一遍就该结束，不留下大块内存
    let big = b"0 0 moveto 100 100 lineto stroke\n".repeat(1 << 20);
    let (found, peak) = crate::fuzz::measure(|| xmp_thumbnail(&big, FORMAT));
    assert!(found.is_none());
    assert!(peak < 1 << 20, "实际 {peak}");
}
