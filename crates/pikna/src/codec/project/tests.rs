//! 工程文件预览的测试。样本由 [`super::samples`] 现拼；`.clip` 来自 `tests/fixtures/`，数据库是真的 SQLite 库。

use super::samples::{
    affinity_file, base64_of, cdr_riff, cdr_x3, dib_of, disp, gray_png, indesign_file,
    paint_net_file, paint_net_xml, pixel_bytes, png_with_comment, riff_block, zip_of, zip_project,
    DEEP_CLIP, GRADIENT_JPEG, QUAD_BMP, QUAD_BMP_8, QUAD_CLIP, QUAD_ORA, QUAD_PNG, THUMB_JPEG,
};
use super::sqlite::Database;
use super::*;
use crate::archive::zip::testkit::{build, Item, Options};
use crate::codec::fixture_tests::{assert_quads, still, OPAQUE};
use crate::codec::{decode_hint, sniff as sniff_any, Kind};

fn open(data: &[u8], ext: &str) -> Decoded {
    decode_hint(data, Some(ext)).unwrap_or_else(|why| panic!("{ext}: {why:?}"))
}

fn why(result: Result<Decoded, Error>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "（不认得）".into(),
        Ok(d) => panic!("本该失败，却解出了 {} 帧", d.frames.len()),
    }
}

fn note(d: &Decoded) -> String {
    d.note.clone().unwrap_or_default()
}

fn size(d: &Decoded) -> (usize, usize) {
    (d.frames[0].bmp.w, d.frames[0].bmp.h)
}

/// 取一幅 JPEG 的面积。
fn area_of(jpeg_bytes: &[u8]) -> usize {
    let d = jpeg::decode(jpeg_bytes).unwrap();
    d.frames[0].bmp.w * d.frames[0].bmp.h
}

const ZIP_PROJECTS: [(&str, Project, &str, &str); 8] = [
    ("ora", Project::OpenRaster, "OpenRaster", "合成图"),
    ("kra", Project::Krita, "Krita", "合成图"),
    ("procreate", Project::Procreate, "Procreate", "预览图"),
    ("sketch", Project::Sketch, "Sketch", "预览图"),
    ("xd", Project::Xd, "Adobe XD", "预览图"),
    ("fig", Project::Figma, "Figma", "预览图"),
    ("cdr", Project::Corel, "CorelDRAW", "预览图"),
    ("cdt", Project::Corel, "CorelDRAW", "预览图"),
];

// ───────────────────────────── 识别 ─────────────────────────────

#[test]
fn zip_projects_are_told_apart_by_extension_the_rest_by_header() {
    for (ext, project, _, _) in ZIP_PROJECTS {
        let file = zip_project(project);
        assert_eq!(sniff(&file, Some(ext)), Some(project), "{ext}");
        assert_eq!(
            sniff_any(&file, Some(ext)),
            Some(Kind::Project(project)),
            "{ext}"
        );
        // ZIP 的魔数谁都用：没有扩展名、或者是别的扩展名，就不是工程文件
        assert_eq!(sniff(&file, None), None, "{ext}");
        for other in ["zip", "png", "docx", "cbz", "epub", "bin"] {
            assert_eq!(sniff(&file, Some(other)), None, "{ext} 存成 .{other}");
            assert!(
                !matches!(sniff_any(&file, Some(other)), Some(Kind::Project(_))),
                "{ext} 存成 .{other}"
            );
        }
    }
    let affinity_bytes = affinity_file(&[QUAD_PNG]);
    let pdn_bytes = paint_net_file(QUAD_PNG, (1, 1));
    let indd_bytes = indesign_file(&[THUMB_JPEG]);
    let cdr_bytes = cdr_x3();
    let mut lower_riff = cdr_x3();
    lower_riff[8..12].copy_from_slice(b"cdrF");
    let headers: [(&[u8], Project); 9] = [
        (&affinity_bytes, Project::Affinity),
        (&pdn_bytes, Project::PaintNet),
        (QUAD_CLIP, Project::ClipStudio),
        (DEEP_CLIP, Project::ClipStudio),
        (&indd_bytes, Project::InDesign),
        (&cdr_bytes, Project::CorelRiff),
        (&lower_riff, Project::CorelRiff),
        (b"fig-kiwi\x05\0\0\0", Project::Figma),
        (b"fig-makr\x01\0\0\0", Project::Figma),
    ];
    for (data, project) in headers {
        // 认文件头，扩展名对不对都无所谓
        for ext in [None, Some("png"), Some("bin"), Some("clip")] {
            assert_eq!(sniff(data, ext), Some(project), "{project:?} {ext:?}");
            assert_eq!(sniff_any(data, ext), Some(Kind::Project(project)));
        }
    }
}

#[test]
fn other_files_are_not_taken_for_projects() {
    let webp = b"RIFF\x24\0\0\0WEBPVP8 ";
    let wav = b"RIFF\x24\0\0\0WAVEfmt ";
    let avi = b"RIFF\x24\0\0\0AVI LIST";
    for data in [
        &webp[..],
        &wav[..],
        &avi[..],
        b"",
        b"PDN",
        b"CSFCHUN",
        &[0x00, 0xFF, 0x4B],
    ] {
        assert_eq!(sniff(data, Some("cdr")), None, "{data:?}");
    }
    // 别的格式认出来的还是它们自己
    assert_eq!(sniff_any(QUAD_PNG, Some("clip")), Some(Kind::Png));
    assert_eq!(sniff_any(GRADIENT_JPEG, Some("ora")), Some(Kind::Jpeg));
}

#[test]
fn project_extensions_are_listed_as_images() {
    for ext in [
        "ora",
        "kra",
        "procreate",
        "sketch",
        "xd",
        "fig",
        "cdr",
        "cdt",
        "afphoto",
        "afdesign",
        "afpub",
        "pdn",
        "clip",
        "indd",
        "indt",
    ] {
        assert!(crate::codec::is_image_ext(ext), "{ext}");
        assert!(crate::codec::is_image_ext(&ext.to_uppercase()), "{ext}");
    }
}

// ───────────────────────────── ZIP 型 ─────────────────────────────

#[test]
fn zip_projects_show_the_preview_they_carry() {
    for (ext, project, format, words) in ZIP_PROJECTS {
        let d = open(&zip_project(project), ext);
        assert_eq!(d.format, format, "{ext}");
        assert!(note(&d).contains(words), "{ext}: {}", note(&d));
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
fn an_openraster_file_written_by_another_tool_reads_too() {
    // quad.ora 是 Python 的 zipfile 写的：mimetype 在最前面、存储不压缩，别的 deflate，
    // 缩略图的位置放的是别的图（THUMB_JPEG），合成图是四象限图
    assert_eq!(sniff(QUAD_ORA, Some("ora")), Some(Project::OpenRaster));
    let d = open(QUAD_ORA, "ora");
    assert_eq!(d.format, "OpenRaster");
    assert!(note(&d).contains("合成图"), "{}", note(&d));
    assert_quads(&still(d), OPAQUE, 0);
    // 合成图改名让它找不到，只剩缩略图时就退到缩略图
    let mut no_merged = QUAD_ORA.to_vec();
    for at in no_merged
        .windows(15)
        .enumerate()
        .filter(|(_, w)| *w == b"mergedimage.png")
        .map(|(i, _)| i)
        .collect::<Vec<_>>()
    {
        no_merged[at] = b'X';
    }
    let d = open(&no_merged, "ora");
    assert!(note(&d).contains("预览图"), "{}", note(&d));
    assert!(!note(&d).contains("合成图"), "{}", note(&d));
}

#[test]
fn the_merged_image_beats_the_thumbnail() {
    // 样本里缩略图的位置放的是别的图（THUMB_JPEG），合成图是四象限图：看到四象限图就是取对了
    for (project, ext) in [(Project::OpenRaster, "ora"), (Project::Krita, "kra")] {
        let d = open(&zip_project(project), ext);
        assert!(note(&d).contains("合成图"), "{ext}");
        assert_eq!(size(&d), (16, 8), "{ext}");
    }
    // XD 里 preview.png 排在 thumbnail.png 前面
    let d = open(&zip_project(Project::Xd), "xd");
    assert_eq!(size(&d), (16, 8));
}

#[test]
fn a_preview_that_does_not_open_falls_back_to_the_next_place() {
    for (ext, broken, fallback) in [
        ("ora", "mergedimage.png", "Thumbnails/thumbnail.png"),
        ("kra", "mergedimage.png", "preview.png"),
        ("xd", "preview.png", "thumbnail.png"),
    ] {
        let file = zip_of(&[
            ("mimetype", b"x"),
            (broken, b"this is not an image"),
            (fallback, QUAD_PNG),
        ]);
        let d = open(&file, ext);
        // 退到的是缩略图：信息条里不能再说是合成图
        assert!(!note(&d).contains("合成图"), "{ext}: {}", note(&d));
        assert!(note(&d).contains("预览图"), "{ext}: {}", note(&d));
        assert_quads(&still(d), OPAQUE, 0);
    }
    // 都不行，报最先遇到的那个原因
    let file = zip_of(&[
        ("mimetype", b"x"),
        ("mergedimage.png", b"not an image"),
        ("Thumbnails/thumbnail.png", &QUAD_PNG[..40]),
    ]);
    let reason = why(decode_hint(&file, Some("ora")));
    assert!(reason.starts_with("OpenRaster: "), "{reason}");
    assert!(reason.contains("不是 PNG、JPEG 或 BMP"), "{reason}");
}

#[test]
fn the_preview_may_be_a_jpeg_or_a_png_whatever_it_is_called() {
    // 按内容认，不按条目的名字
    let file = zip_of(&[("preview.png", GRADIENT_JPEG)]);
    let d = open(&file, "xd");
    assert_eq!(d.format, "Adobe XD");
    assert!(d.frames[0].bmp.w > 0);
    let file = zip_of(&[("thumbnail.png", QUAD_BMP)]);
    assert_quads(&still(open(&file, "xd")), OPAQUE, 0);
}

#[test]
fn entry_names_match_without_regard_to_case() {
    let file = zip_of(&[("QUICKLOOK/THUMBNAIL.PNG", QUAD_PNG)]);
    assert_quads(&still(open(&file, "procreate")), OPAQUE, 0);
    let file = zip_of(&[("Previews/Preview.PNG", QUAD_PNG)]);
    assert_quads(&still(open(&file, "sketch")), OPAQUE, 0);
    // 同名的目录不算
    let file = zip_of(&[("QuickLook/Thumbnail.png/", b"")]);
    assert!(why(decode_hint(&file, Some("procreate"))).contains("没有预览图"));
}

#[test]
fn a_zip_without_the_preview_says_where_it_looked() {
    let file = zip_of(&[
        ("mimetype", b"image/openraster"),
        ("stack.xml", b"<image/>"),
    ]);
    let reason = why(decode_hint(&file, Some("ora")));
    assert!(reason.starts_with("OpenRaster: "), "{reason}");
    assert!(reason.contains("没有预览图"), "{reason}");
    assert!(reason.contains("mergedimage.png"), "{reason}");
    assert!(reason.contains("Thumbnails/thumbnail.png"), "{reason}");
    // 不是 ZIP 的 Figma 文件
    let reason = why(decode_hint(
        b"fig-kiwi\x05\0\0\0\x10\0\0\0abcdef",
        Some("fig"),
    ));
    assert!(reason.starts_with("Figma: "), "{reason}");
    assert!(reason.contains("fig-kiwi"), "{reason}");
}

/// 把 ZIP 中央目录里第一条记录的“解压后大小”改成 `size`（本地头不动）。
fn claim_size(zip: &mut [u8], size: u32) {
    let at = zip
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("中央目录");
    zip[at + 24..at + 28].copy_from_slice(&size.to_le_bytes());
}

#[test]
fn an_oversized_preview_is_refused_before_it_is_read() {
    let mut file = zip_of(&[("QuickLook/Thumbnail.png", QUAD_PNG)]);
    claim_size(&mut file, (MAX_PREVIEW + 1) as u32);
    let reason = why(decode_hint(&file, Some("procreate")));
    assert!(reason.contains("太大"), "{reason}");
    // 声称的大小与实际对不上（比上限小）：读的时候由 ZIP 读取器发现
    let mut file = zip_of(&[("QuickLook/Thumbnail.png", QUAD_PNG)]);
    claim_size(&mut file, 50);
    assert!(decode_hint(&file, Some("procreate")).is_err());
}

#[test]
fn encrypted_or_exotic_entries_are_errors_not_panics() {
    let mut encrypted = Item::stored("QuickLook/Thumbnail.png", QUAD_PNG);
    encrypted.encrypted = true;
    let file = build(&[encrypted], &Options::default());
    let reason = why(decode_hint(&file, Some("procreate")));
    assert!(reason.starts_with("Procreate: "), "{reason}");
    let mut lzma = Item::stored("QuickLook/Thumbnail.png", QUAD_PNG);
    lzma.method = Some(14);
    let file = build(&[lzma], &Options::default());
    assert!(why(decode_hint(&file, Some("procreate"))).starts_with("Procreate: "));
    // 压缩包本身是坏的
    let file = zip_project(Project::Procreate);
    for cut in [file.len() - 3, file.len() / 2, 30, 5] {
        assert!(
            decode_hint(&file[..cut], Some("procreate")).is_err(),
            "截到 {cut}"
        );
    }
}

#[test]
fn what_comes_out_describes_the_pixels_not_the_inner_file() {
    // 内层 PNG 带着注释、内层 JPEG 记着方向，这些是预览自己的，不是这个工程文件的
    let commented = png_with_comment(QUAD_PNG, "secret note");
    let raw = decode_hint(&commented, Some("png")).unwrap();
    assert_eq!(raw.meta.comment.as_deref(), Some("secret note"));
    assert!(jpeg::decode(GRADIENT_JPEG)
        .unwrap()
        .jpeg_orientation
        .is_some());
    for inner in [&commented[..], GRADIENT_JPEG] {
        let d = open(&zip_of(&[("preview.png", inner)]), "xd");
        assert_eq!(d.format, "Adobe XD");
        assert_eq!(d.frames.len(), 1);
        assert!(!d.paged);
        assert_eq!(d.jpeg_orientation, None);
        assert_eq!(d.meta.comment, None);
        assert!(d.meta.notes.is_empty() && d.meta.texts.is_empty());
        assert!(d.meta.exif.is_none() && d.meta.xmp.is_none() && d.meta.iptc.is_none());
    }
}

// ───────────────────────────── Affinity ─────────────────────────────

#[test]
fn affinity_shows_the_largest_plain_png_in_the_file() {
    let small = gray_png(4, 2);
    let medium = gray_png(12, 6);
    for order in [
        vec![&small[..], QUAD_PNG],
        vec![QUAD_PNG, &small[..]],
        vec![&small[..], QUAD_PNG, &medium[..]],
        vec![&medium[..], &small[..], QUAD_PNG],
    ] {
        let d = open(&affinity_file(&order), "afphoto");
        assert_eq!(d.format, "Affinity");
        assert!(note(&d).contains("预览图"), "{}", note(&d));
        assert_quads(&still(d), OPAQUE, 0);
    }
    // 一样大的先出现的算数
    let other = png_with_comment(&gray_png(16, 8), "second");
    let d = open(&affinity_file(&[QUAD_PNG, &other]), "afdesign");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
fn affinity_ignores_png_lookalikes_and_cut_off_pngs() {
    let huge_but_cut = {
        let png = gray_png(400, 300);
        png[..png.len() - 20].to_vec()
    };
    let mut fake = PNG_MAGIC.to_vec();
    fake.extend(b"not a real png at all");
    // 声称的宽高很大、却没有 IEND 的，和只有签名的，都不算；也不会盖过真的那张
    let file = affinity_file(&[&fake, &huge_but_cut, &fake, QUAD_PNG]);
    assert_quads(&still(open(&file, "afpub")), OPAQUE, 0);
    // 一张也没有
    let reason = why(decode_hint(
        &affinity_file(&[&fake, &huge_but_cut]),
        Some("afphoto"),
    ));
    assert!(reason.starts_with("Affinity: "), "{reason}");
    assert!(reason.contains("没有找到预览图"), "{reason}");
    assert!(why(decode_hint(&affinity_file(&[]), Some("afphoto"))).contains("没有找到预览图"));
}

#[test]
fn affinity_does_not_chase_signatures_forever() {
    // 几百处假的签名挡在真的 PNG 前面：只留意前面一小部分，找不到就说没有，不卡住
    let mut file = AFFINITY_MAGIC.to_vec();
    for _ in 0..(MAX_PNG_SEEN * 3) {
        file.extend(PNG_MAGIC);
        file.extend(b"xxxxxxxx");
    }
    file.extend(QUAD_PNG);
    let reason = why(decode_hint(&file, Some("afphoto")));
    assert!(reason.contains("没有找到预览图"), "{reason}");
    // 一串零长度的块：走得完，也不会死循环
    let mut file = AFFINITY_MAGIC.to_vec();
    file.extend(PNG_MAGIC);
    file.extend([0, 0, 0, 13]);
    file.extend(b"IHDR");
    file.extend([0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0, 0, 0, 0, 0]);
    for _ in 0..10_000 {
        file.extend([0, 0, 0, 0, b'z', b'Z', b'z', b'Z', 0, 0, 0, 0]);
    }
    assert!(decode_hint(&file, Some("afphoto")).is_err());
}

// ───────────────────────────── Paint.NET ─────────────────────────────

#[test]
fn paint_net_shows_the_header_thumbnail_and_names_the_canvas() {
    let d = open(&paint_net_file(QUAD_PNG, (800, 600)), "pdn");
    assert_eq!(d.format, "Paint.NET");
    let words = note(&d);
    assert!(words.contains("800×600"), "{words}");
    assert!(words.contains("16×8"), "{words}");
    assert_quads(&still(d), OPAQUE, 0);
    // 单引号的属性、属性顺序不同、多余的空白
    let xml = format!(
        "<pdnImage layers='2'  height = '20' width='10'><custom><thumb  png='{}' /></custom></pdnImage>",
        base64_of(QUAD_PNG)
    );
    let d = open(&paint_net_xml(xml.as_bytes()), "pdn");
    // 等号两侧有空格的写法不认，画布尺寸就没有；缩略图照样取到
    assert!(!note(&d).contains("画布（"), "{}", note(&d));
    let xml = format!(
        "<pdnImage layers='2' height='20' width='10'><custom><thumb png='{}' /></custom></pdnImage>",
        base64_of(QUAD_PNG)
    );
    let d = open(&paint_net_xml(xml.as_bytes()), "pdn");
    assert!(note(&d).contains("10×20"), "{}", note(&d));
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
fn paint_net_thumbnails_may_wrap_lines_in_the_base64() {
    let text = base64_of(QUAD_PNG);
    let wrapped: Vec<&str> = text
        .as_bytes()
        .chunks(20)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect();
    let xml = format!(
        "<pdnImage width=\"3\" height=\"3\"><thumb png=\"{}\"/></pdnImage>",
        wrapped.join("\r\n")
    );
    assert_quads(
        &still(open(&paint_net_xml(xml.as_bytes()), "pdn")),
        OPAQUE,
        0,
    );
}

#[test]
fn a_damaged_paint_net_header_is_reported() {
    let cases: [(&str, Vec<u8>); 7] = [
        (
            "没有缩略图",
            paint_net_xml(b"<pdnImage width=\"1\" height=\"1\"></pdnImage>"),
        ),
        (
            "没有缩略图",
            paint_net_xml(b"<pdnImage><thumb/></pdnImage>"),
        ),
        (
            "不是有效的 base64",
            paint_net_xml(b"<pdnImage><thumb png=\"@@@@\"/></pdnImage>"),
        ),
        (
            "不是 PNG、JPEG 或 BMP",
            paint_net_xml(
                format!(
                    "<pdnImage><thumb png=\"{}\"/></pdnImage>",
                    base64_of(b"hello world")
                )
                .as_bytes(),
            ),
        ),
        ("文件头不完整", b"PDN3".to_vec()),
        ("文件头不完整", b"PDN3\xFF\xFF\xFF<pdnImage>".to_vec()),
        ("没有缩略图", b"PDN3\x00\x00\x00".to_vec()),
    ];
    for (expect, file) in cases {
        let reason = why(decode_hint(&file, Some("pdn")));
        assert!(reason.starts_with("Paint.NET: "), "{reason}");
        assert!(reason.contains(expect), "{expect}：{reason}");
    }
}

// ───────────────────────────── CorelDRAW X3 及更早 ─────────────────────────────

/// 带 `chunks` 的 RIFF 文件，里面的预览是 `bmp` 的像素与调色板。
fn cdr_with(bmp: &[u8], size_image: Option<u32>, prefix: bool, in_list: bool) -> Vec<u8> {
    let dib = dib_of(bmp, size_image);
    let content = if prefix { disp(&dib) } else { dib };
    let chunk = riff_block(b"DISP", &content);
    let chunks = if in_list {
        let mut list = b"cmpr".to_vec();
        list.extend(riff_block(b"info", b"odd"));
        list.extend(&chunk);
        vec![riff_block(b"vrsn", b"\x05"), riff_block(b"LIST", &list)]
    } else {
        vec![riff_block(b"vrsn", b"\x05"), chunk]
    };
    cdr_riff(&chunks)
}

#[test]
fn old_coreldraw_files_show_the_dib_in_the_disp_chunk() {
    let d = open(&cdr_x3(), "cdr");
    assert_eq!(d.format, "CorelDRAW");
    assert!(note(&d).contains("预览图"), "{}", note(&d));
    assert_quads(&still(d), OPAQUE, 0);
    for bmp in [QUAD_BMP, QUAD_BMP_8] {
        let exact = pixel_bytes(bmp);
        // biSizeImage 写对了、没写（0）、写得比整个 DIB 还大（撒谎）：像素的起点都要找得对
        for size_image in [None, Some(exact), Some(0), Some(u32::MAX), Some(1 << 24)] {
            for prefix in [true, false] {
                for in_list in [false, true] {
                    let file = cdr_with(bmp, size_image, prefix, in_list);
                    let label = format!("{size_image:?} 前缀 {prefix} 列表 {in_list}");
                    let d = decode_hint(&file, Some("cdr"))
                        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
                    assert_quads(&still(d), OPAQUE, 0);
                }
            }
        }
    }
}

#[test]
fn a_riff_without_a_usable_preview_is_reported() {
    let none = cdr_riff(&[
        riff_block(b"vrsn", b"\x05\x00"),
        riff_block(b"LIST", b"page...."),
    ]);
    let reason = why(decode_hint(&none, Some("cdr")));
    assert!(reason.starts_with("CorelDRAW: "), "{reason}");
    assert!(reason.contains("DISP"), "{reason}");
    // DISP 里不是位图
    let junk = cdr_riff(&[riff_block(b"DISP", b"12345678abcdefgh")]);
    assert!(why(decode_hint(&junk, Some("cdr"))).contains("不是认得的位图"));
    // OS/2 的 12 字节头（预览不会用）
    let mut os2 = 8u32.to_le_bytes().to_vec();
    os2.extend(12u32.to_le_bytes());
    os2.extend([0u8; 20]);
    assert!(why(decode_hint(
        &cdr_riff(&[riff_block(b"DISP", &os2)]),
        Some("cdr")
    ))
    .contains("DISP"));
    // 块声称比文件还长；嵌套得比允许的深
    let mut cut = cdr_x3();
    cut.truncate(40);
    assert!(decode_hint(&cut, Some("cdr")).is_err());
    let mut nested = riff_block(b"DISP", &disp(&dib_of(QUAD_BMP, None)));
    for _ in 0..(MAX_RIFF_DEPTH + 2) {
        let mut list = b"cmpr".to_vec();
        list.extend(&nested);
        nested = riff_block(b"LIST", &list);
    }
    assert!(why(decode_hint(&cdr_riff(&[nested]), Some("cdr"))).contains("DISP"));
    // 只有头
    assert!(decode_hint(b"RIFF\x00\x00\x00\x00CDR6", Some("cdr")).is_err());
}

// ───────────────────────────── InDesign ─────────────────────────────

#[test]
fn indesign_shows_the_largest_xmp_thumbnail() {
    assert_ne!(
        area_of(THUMB_JPEG),
        area_of(GRADIENT_JPEG),
        "两张样本得不一样大"
    );
    let bigger = if area_of(THUMB_JPEG) > area_of(GRADIENT_JPEG) {
        THUMB_JPEG
    } else {
        GRADIENT_JPEG
    };
    for order in [[THUMB_JPEG, GRADIENT_JPEG], [GRADIENT_JPEG, THUMB_JPEG]] {
        let d = open(&indesign_file(&order), "indd");
        assert_eq!(d.format, "InDesign");
        assert!(note(&d).contains("XMP"), "{}", note(&d));
        let (w, h) = size(&d);
        assert_eq!(w * h, area_of(bigger));
    }
}

#[test]
fn indesign_without_a_thumbnail_explains_how_to_get_one() {
    let mut file = INDESIGN_MAGIC.to_vec();
    file.extend(b"DOCUMENT");
    file.extend(vec![0u8; 1000]);
    let reason = why(decode_hint(&file, Some("indd")));
    assert!(reason.starts_with("InDesign: "), "{reason}");
    assert!(reason.contains("总是存储文档预览图像"), "{reason}");
}

// ───────────────────────────── Clip Studio ─────────────────────────────

#[test]
fn clip_studio_shows_the_canvas_preview_from_its_database() {
    for (name, file) in [("quad.clip", QUAD_CLIP), ("quad-deep.clip", DEEP_CLIP)] {
        let d = open(file, "clip");
        assert_eq!(d.format, "Clip Studio", "{name}");
        assert!(note(&d).contains("预览图"), "{name}: {}", note(&d));
        // 夹具里的 PNG 带着注释：不属于这个工程文件
        assert_eq!(d.meta.comment, None, "{name}");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
fn the_deep_fixture_really_needs_interior_pages_and_overflow_chains() {
    let at = find(DEEP_CLIP, b"SQLite format 3\0").unwrap();
    let bytes = &DEEP_CLIP[at..];
    let database = Database::open(bytes).unwrap();
    // 第 1 页是 sqlite_master 的根：三十几张表的建表语句一页装不下，根是内部页
    assert_eq!(bytes[100], 0x05, "sqlite_master 的根应是内部页");
    assert!(database.table_root("CanvasPreview").unwrap().is_some());
    assert!(database.table_root("Junk17").unwrap().is_some());
    assert!(
        database.table_root("canvaspreview").unwrap().is_some(),
        "表名不分大小写"
    );
    assert_eq!(database.table_root("NoSuchTable").unwrap(), None);
    let png = clip::preview(DEEP_CLIP).unwrap();
    assert!(png.starts_with(PNG_MAGIC));
    // 512 字节的页，PNG 有三千多字节：放不进一页，走了溢出链
    assert!(png.len() > 3000, "{}", png.len());
}

#[test]
fn clip_studio_falls_back_to_the_database_signature_when_chunks_are_damaged() {
    // 第一个块（CHNKHead）的长度被改成离谱的值：沿着块走走不通，直接找数据库的魔数
    let mut file = QUAD_CLIP.to_vec();
    file[24 + 8..24 + 16].copy_from_slice(&u64::MAX.to_be_bytes());
    assert_quads(&still(open(&file, "clip")), OPAQUE, 0);
    // 第一个块的位置指到文件外
    let mut file = QUAD_CLIP.to_vec();
    file[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
    assert_quads(&still(open(&file, "clip")), OPAQUE, 0);
    // 块名不是 CHNK 开头
    let mut file = DEEP_CLIP.to_vec();
    file[24..28].copy_from_slice(b"XXXX");
    assert_quads(&still(open(&file, "clip")), OPAQUE, 0);
}

#[test]
fn a_damaged_clip_file_is_reported_not_misread() {
    let at = find(QUAD_CLIP, b"SQLite format 3\0").unwrap();
    // 数据库被截断：只剩 100 字节的头
    let cut = &QUAD_CLIP[..at + 100];
    let reason = why(decode_hint(cut, Some("clip")));
    assert!(reason.starts_with("Clip Studio: "), "{reason}");
    assert!(reason.contains("不完整"), "{reason}");
    // 容器里没有数据库
    let reason = why(decode_hint(&QUAD_CLIP[..at - 16], Some("clip")));
    assert!(reason.contains("找不到内嵌的数据库"), "{reason}");
    // 没有 CanvasPreview 这张表（改名，长度不变）
    let mut file = QUAD_CLIP.to_vec();
    for at in file
        .windows(13)
        .enumerate()
        .filter(|(_, w)| *w == b"CanvasPreview")
        .map(|(i, _)| i)
        .collect::<Vec<_>>()
    {
        file[at + 12] = b'X';
    }
    let reason = why(decode_hint(&file, Some("clip")));
    assert!(reason.contains("没有 CanvasPreview 表"), "{reason}");
    // 表里的 BLOB 不是 PNG
    let mut file = QUAD_CLIP.to_vec();
    let png = find(&file, PNG_MAGIC).unwrap();
    file[png + 1] = b'X';
    let reason = why(decode_hint(&file, Some("clip")));
    assert!(reason.contains("没有预览图"), "{reason}");
    // 块里装的不是数据库
    let mut file = QUAD_CLIP.to_vec();
    file[at..at + 16].copy_from_slice(b"Not a database!!");
    assert!(decode_hint(&file, Some("clip")).is_err());
    // 页大小被改成非法值
    let mut file = QUAD_CLIP.to_vec();
    file[at + 16..at + 18].copy_from_slice(&1000u16.to_be_bytes());
    assert!(decode_hint(&file, Some("clip")).is_err());
}

// ───────────────────────────── 抗损坏 ─────────────────────────────

#[test]
fn every_prefix_of_every_sample_is_survivable() {
    let mut samples = super::samples::files();
    samples.push(("quad.clip", QUAD_CLIP.to_vec()));
    for (name, data) in samples {
        let ext = name.rsplit('.').next();
        for cut in (0..data.len()).step_by((data.len() / 64).max(1)) {
            let _ = decode_hint(&data[..cut], ext);
        }
    }
}

#[test]
fn all_generated_samples_decode_and_say_they_are_previews() {
    for (name, data) in super::samples::files() {
        let ext = name.rsplit('.').next();
        match decode_hint(&data, ext) {
            Ok(d) => {
                assert!(d.note.is_some(), "{name}: 预览必须说明自己是预览");
                assert!(d.frames[0].bmp.w > 0, "{name}");
            }
            Err(error) => assert!(name.contains("fig-kiwi"), "{name} 本该解得开：{error:?}"),
        }
    }
}
