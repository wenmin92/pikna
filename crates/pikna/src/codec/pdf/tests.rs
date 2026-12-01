use super::samples::{assemble, pdf, red_corner, soft_masked_image, stream, Page};
use super::*;
use crate::archive::testkit::{build, Item, Options};
use crate::codec::isolated::Limits;
use crate::codec::{load_bytes_page, load_page};
use crate::i18n::{with_lang, Lang};
use crate::source::Source;
use std::time::Duration;

fn render_page(data: &[u8], page: usize) -> Rendered {
    render(data, page).unwrap_or_else(|why| panic!("{why}"))
}

/// 渲染结果里 (x, y) 处的像素（RGBA，y 从上往下数）。
fn px(r: &Rendered, x: usize, y: usize) -> [u8; 4] {
    let at = (y * r.width + x) * 4;
    [r.rgba[at], r.rgba[at + 1], r.rgba[at + 2], r.rgba[at + 3]]
}

fn limits(seconds: u64) -> Limits {
    Limits {
        memory: 2 << 30,
        timeout: Duration::from_secs(seconds),
    }
}

#[test]
fn a_page_is_drawn_on_opaque_white_with_the_long_edge_at_the_minimum() {
    let r = render_page(&red_corner(), 0);
    // 200×100 点放大到长边 2048
    assert_eq!((r.width, r.height), (2048, 1024));
    assert_eq!(r.pages, 1);
    assert!(r.note.is_none(), "{:?}", r.note);
    // PDF 的原点在左下：红块在图的左下四分之一
    assert_eq!(px(&r, 500, 800), [255, 0, 0, 255]);
    assert_eq!(px(&r, 1500, 200), [255, 255, 255, 255]);
    assert_eq!(px(&r, 500, 200), [255, 255, 255, 255]);
    assert_eq!(px(&r, 1500, 800), [255, 255, 255, 255]);
}

#[test]
fn every_pixel_is_opaque_so_the_page_never_shows_the_window_behind_it() {
    let r = render_page(&red_corner(), 0);
    assert!(r.rgba.chunks_exact(4).all(|p| p[3] == 255));
}

#[test]
fn a_big_page_is_scaled_down_and_says_so() {
    // 14400 点是 PDF 规定的上限（200 英寸）
    let data = pdf(&[Page::new(14400.0, 7200.0, "0 0 1 rg 0 0 7200 7200 re f")]);
    let r = render_page(&data, 0);
    assert_eq!((r.width, r.height), (4096, 2048));
    assert!(
        r.note.as_deref().unwrap().contains("14400×7200"),
        "{:?}",
        r.note
    );
    assert_eq!(px(&r, 100, 100), [0, 0, 255, 255]);
    assert_eq!(px(&r, 3000, 1000), [255, 255, 255, 255]);
}

#[test]
fn a_tiny_page_is_scaled_up() {
    let data = pdf(&[Page::new(10.0, 20.0, "0 1 0 rg 0 0 10 20 re f")]);
    let r = render_page(&data, 0);
    assert_eq!((r.width, r.height), (1024, 2048));
    assert_eq!(px(&r, 500, 1000), [0, 255, 0, 255]);
}

#[test]
fn a_rotated_page_comes_out_upright_for_the_viewer() {
    let mut page = Page::new(200.0, 100.0, "1 0 0 rg 0 0 100 50 re f");
    page.rotate = 90;
    let r = render_page(&pdf(&[page]), 0);
    // 顺时针转 90°：宽高对调，左下角的红块转到左上角
    assert_eq!((r.width, r.height), (1024, 2048));
    assert_eq!(px(&r, 200, 200), [255, 0, 0, 255]);
    assert_eq!(px(&r, 800, 1800), [255, 255, 255, 255]);
}

#[test]
fn each_page_of_a_document_can_be_asked_for() {
    let data = pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(300.0, 100.0, "0 0 1 rg 0 0 300 100 re f"),
        Page::new(100.0, 200.0, "0 1 0 rg 0 0 100 200 re f"),
    ]);
    let first = render_page(&data, 0);
    let second = render_page(&data, 1);
    let third = render_page(&data, 2);
    assert_eq!((first.pages, second.pages, third.pages), (3, 3, 3));
    assert_eq!((first.width, first.height), (2048, 2048));
    assert_eq!((second.width, second.height), (2048, 683));
    assert_eq!((third.width, third.height), (1024, 2048));
    assert_eq!(px(&first, 10, 10), [255, 0, 0, 255]);
    assert_eq!(px(&second, 10, 10), [0, 0, 255, 255]);
    assert_eq!(px(&third, 10, 10), [0, 255, 0, 255]);
}

#[test]
fn a_document_with_several_pages_says_how_many_and_which_one_is_shown() {
    let data = pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 0 1 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 1 0 rg 0 0 100 100 re f"),
    ]);
    let first = decode(&data, Some("pdf"), 0).unwrap();
    assert_eq!(first.doc, Some(DocPage { index: 0, count: 3 }));
    assert!(first.paged, "文档的页不是动画");
    assert_eq!(first.frames.len(), 1, "一次只渲一页");
    // 页数在 `doc` 里，不再混进说明
    assert!(first.note.is_none(), "{:?}", first.note);
    let last = decode(&data, Some("pdf"), 2).unwrap();
    assert_eq!(last.doc, Some(DocPage { index: 2, count: 3 }));
    assert!(
        matches!(decode(&data, Some("pdf"), 3), Err(Error::Failed(why)) if why.contains("只有 3 页"))
    );
    // 只有一页的文档没有页可翻，也没什么好说的
    let single = decode(&red_corner(), Some("pdf"), 0).unwrap();
    assert!(single.note.is_none(), "{:?}", single.note);
    assert_eq!(single.doc, None);
    assert!(!single.paged);
}

#[test]
fn the_page_count_does_not_displace_the_other_notes() {
    // 页面超大，要说缩小渲染；共几页另有地方说，不挤掉它
    let data = pdf(&[
        Page::new(14400.0, 7200.0, "0 0 1 rg 0 0 7200 7200 re f"),
        Page::new(100.0, 100.0, ""),
    ]);
    let decoded = decode(&data, Some("pdf"), 0).unwrap();
    let note = decoded.note.unwrap();
    assert!(note.contains("14400×7200"), "{note}");
    assert_eq!(decoded.doc, Some(DocPage { index: 0, count: 2 }));
}

#[test]
fn a_page_that_is_not_there_is_refused_with_the_page_count() {
    let why = render(&red_corner(), 1).unwrap_err();
    assert_eq!(why, "只有 1 页，没有第 2 页");
    let why = render(&red_corner(), usize::MAX - 1).unwrap_err();
    assert!(why.contains("只有 1 页"), "{why}");
}

#[test]
fn what_is_said_about_a_page_follows_the_language() {
    let two = pdf(&[Page::new(100.0, 100.0, ""), Page::new(100.0, 100.0, "")]);
    let big = pdf(&[Page::new(14400.0, 7200.0, "0 0 1 rg 0 0 7200 7200 re f")]);
    with_lang(Lang::En, || {
        assert_eq!(
            render(&red_corner(), 1).unwrap_err(),
            "the file has only 1 page, so there is no page 2"
        );
        assert_eq!(
            render(&two, 5).unwrap_err(),
            "the file has only 2 pages, so there is no page 6"
        );
        assert_eq!(
            render_page(&big, 0).note.as_deref(),
            Some("the page measures 14400×7200 points and was rendered at 4096×2048")
        );
    });
}

#[test]
fn text_in_a_standard_font_needs_no_embedded_font() {
    let data = pdf(&[Page::new(200.0, 100.0, "BT /F1 48 Tf 10 30 Td (Hi) Tj ET")]);
    let r = render_page(&data, 0);
    assert!(r.note.is_none(), "{:?}", r.note);
    // 文字在纸的左半、中间偏下；那一带有深色的笔画，右上角没有
    let dark = |x0: usize, y0: usize, x1: usize, y1: usize| {
        (y0..y1).any(|y| (x0..x1).any(|x| px(&r, x, y)[0] < 64))
    };
    assert!(dark(100, 450, 1000, 800), "字没画出来");
    assert!(!dark(1200, 0, 2048, 300), "不该有东西");
}

#[test]
fn an_image_with_a_soft_mask_blends_by_its_alpha_over_the_paper() {
    let r = render_page(&soft_masked_image(), 0);
    assert_eq!((r.width, r.height), (2048, 1024));
    assert_eq!(px(&r, 512, 512), [255, 0, 0, 255]);
    // alpha 128 的红色铺在白纸上：约 (255, 127, 127)
    let [red, green, blue, alpha] = px(&r, 1536, 512);
    assert_eq!((red, alpha), (255, 255));
    assert!(
        green.abs_diff(127) <= 3 && blue.abs_diff(127) <= 3,
        "{green} {blue}"
    );
}

#[test]
fn a_cmyk_fill_is_converted_the_way_printers_expect_not_the_naive_way() {
    let data = pdf(&[Page::new(200.0, 100.0, "0 1 1 0 k 0 0 100 50 re f")]);
    let r = render_page(&data, 0);
    // 朴素的换算会得到纯红 (255, 0, 0)；PDFium 与 hayro 都画成 (238, 29, 35) 上下
    let [red, green, blue, _] = px(&r, 500, 800);
    assert!(red.abs_diff(238) <= 6 && green.abs_diff(29) <= 6 && blue.abs_diff(35) <= 6);
}

#[test]
fn a_font_that_is_not_in_the_file_is_mentioned_but_the_standard_ones_are_not() {
    // 没嵌入的 Helvetica 是 PDF 规定必须有的标准字体，不提
    let standard = pdf(&[Page::new(200.0, 100.0, "BT /F1 48 Tf 10 30 Td (Hi) Tj ET")]);
    assert!(render_page(&standard, 0).note.is_none());
    // 没嵌入的宋体（Adobe-GB1 的 CID 字体，用预定义的 UniGB-UCS2-H 编码）：自带的替代字体里没有汉字，
    // 画不出来，要说一声
    let data = assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] \
         /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .into(),
        "<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H \
         /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 2 >> \
         /FontDescriptor << /Type /FontDescriptor /FontName /STSong-Light /Flags 6 \
         /FontBBox [-25 -254 1000 880] /ItalicAngle 0 /Ascent 880 /Descent -120 \
         /CapHeight 880 /StemV 80 >> >>] >>"
            .into(),
        stream("", "BT /F1 48 Tf 10 30 Td <4E2D6587> Tj ET"),
    ]);
    let note = render_page(&data, 0).note.expect("该有说明");
    assert!(note.contains("没嵌入文件"), "{note}");
}

#[test]
fn the_header_may_be_preceded_by_a_little_junk_but_not_a_lot() {
    let plain = red_corner();
    assert!(is_pdf(&plain));
    let mut junk = b"\xEF\xBB\xBFsome mail header\r\n".to_vec();
    junk.extend(&plain);
    assert!(is_pdf(&junk));
    let mut far = vec![b' '; 2000];
    far.extend(&plain);
    assert!(!is_pdf(&far));
    // 恰好卡在界线上：1024 字节之后才开始的不算
    let mut edge = vec![b' '; 1024];
    edge.extend(&plain);
    assert!(is_pdf(&edge));
    let mut over = vec![b' '; 1025];
    over.extend(&plain);
    assert!(!is_pdf(&over));
    assert!(!is_pdf(b""));
    assert!(!is_pdf(b"%PDF"));
    assert!(!is_pdf(b"<svg xmlns='http://www.w3.org/2000/svg'/>"));
}

#[test]
fn a_document_with_junk_before_the_header_still_opens() {
    let mut data = b"junk junk\r\n".to_vec();
    data.extend(red_corner());
    // 偏移被前面的杂物挪动了：渲染库要么修好，要么说明白，不能 panic
    match render(&data, 0) {
        Ok(r) => assert_eq!(r.pages, 1),
        Err(why) => assert!(!why.is_empty()),
    }
}

#[test]
fn garbage_and_cut_off_files_are_explained_not_crashed_on() {
    for data in [
        b"".to_vec(),
        b"%PDF-1.4\n".to_vec(),
        b"%PDF-1.4\nnot a pdf at all".to_vec(),
        red_corner()[..60].to_vec(),
        vec![0; 4096],
    ] {
        match render(&data, 0) {
            Ok(_) => {}
            Err(why) => assert!(!why.is_empty()),
        }
    }
    // 交叉引用表丢了的 PDF 渲染库会重建
    let mut data = red_corner();
    let cut = data.windows(4).position(|w| w == b"xref").unwrap();
    data.truncate(cut);
    assert_eq!(render_page(&data, 0).pages, 1);
}

#[test]
fn a_document_without_pages_is_refused() {
    let data = assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [] /Count 0 >>".into(),
    ]);
    let why = render(&data, 0).unwrap_err();
    assert!(why.contains("没有可显示的页面"), "{why}");
}

#[test]
fn a_zero_sized_page_is_drawn_as_a_sheet_of_paper_rather_than_failing() {
    let data = pdf(&[Page::new(0.0, 0.0, "1 0 0 rg 0 0 100 100 re f")]);
    let r = render_page(&data, 0);
    // 渲染库对没有面积的页面按 A4 算
    assert_eq!((r.width, r.height), (1448, 2048));
}

#[test]
fn the_decoder_names_the_format_after_the_extension() {
    let data = red_corner();
    let pdf = decode(&data, Some("pdf"), 0).unwrap();
    assert_eq!(pdf.format, "PDF");
    assert!(!pdf.paged);
    let ai = decode(&data, Some("ai"), 0).unwrap();
    assert_eq!(ai.format, "AI");
    let sniffed = decode(&data, None, 0).unwrap();
    assert_eq!(sniffed.format, "PDF");
    assert_eq!(pdf.frames.len(), 1);
    assert_eq!((pdf.frames[0].bmp.w, pdf.frames[0].bmp.h), (2048, 1024));
}

#[test]
fn a_pdf_is_recognised_by_its_header_not_its_name() {
    let data = red_corner();
    for name in ["x.pdf", "x.ai", "x.png", "x"] {
        let decoded = crate::codec::load_bytes(&data, name).unwrap();
        assert_eq!(decoded.frames[0].bmp.w, 2048, "{name}");
    }
}

#[test]
fn the_real_helper_process_renders_the_page_and_reports_the_page_count() {
    let data = pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 0 1 rg 0 0 100 100 re f"),
    ]);
    let second = match isolated::run_with(JOB, 1, &data, &limits(120)) {
        Ok(r) => r,
        Err(Failure::Failed(why)) | Err(Failure::NoHelper(why)) => panic!("{why}"),
    };
    assert_eq!(second.pages, 2);
    assert_eq!(px(&second, 5, 5), [0, 0, 255, 255]);
    // 页码越界：原因是子进程里说的，原样传回来
    match isolated::run_with(JOB, 5, &data, &limits(120)) {
        Err(Failure::Failed(why)) => assert_eq!(why, "只有 2 页，没有第 6 页"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn the_real_helper_process_reports_in_the_language_of_the_window() {
    let data = pdf(&[Page::new(100.0, 100.0, ""), Page::new(100.0, 100.0, "")]);
    // 帮手进程不读配置，说话用的语言是拉起它时交给它的
    with_lang(Lang::En, || {
        match isolated::run_with(JOB, 5, &data, &limits(120)) {
            Err(Failure::Failed(why)) => {
                assert_eq!(why, "the file has only 2 pages, so there is no page 6");
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
    });
}

#[test]
fn the_real_helper_process_counts_the_pages_without_drawing_them() {
    let data = pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 0 1 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 1 0 rg 0 0 100 100 re f"),
    ]);
    let counted = match isolated::run_with(COUNT_JOB, 0, &data, &limits(120)) {
        Ok(r) => r,
        Err(Failure::Failed(why)) | Err(Failure::NoHelper(why)) => panic!("{why}"),
    };
    assert_eq!(counted.pages, 3);
    // 回复里的图只是个占位，不是渲染出来的页
    assert_eq!((counted.width, counted.height), (1, 1));
    // 数不出来：原因是子进程里说的，原样传回来
    match isolated::run_with(COUNT_JOB, 0, b"%PDF-1.4 broken", &limits(120)) {
        Err(Failure::Failed(why)) => assert!(why.contains("损坏"), "{why}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn pages_are_counted_and_the_reason_is_given_when_they_cannot_be() {
    assert_eq!(page_count(&three_pages()), Ok(3));
    assert_eq!(page_count(&red_corner()), Ok(1));
    let locked: &[u8] = include_bytes!("../../../tests/fixtures/locked.pdf");
    let why = page_count(locked).unwrap_err();
    assert!(why.contains("打开密码"), "{why}");
    let none = assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [] /Count 0 >>".into(),
    ]);
    assert!(page_count(&none).unwrap_err().contains("没有可显示的页面"));
    assert!(page_count(b"not a pdf at all").is_err());
}

/// 取自模糊测试：页面里 JPX 图像的头被改坏，声称是 4096×4096 的画布切成 1×1 的瓦片（一千六百多万个）。
/// 解码库曾为每个瓦片先备好一份内存，一份一千多字节的 PDF 就能吃掉几十 GiB，
/// 在 macOS 上（子进程没有内存上限）与整个模糊测试进程一起被系统杀掉。库里现在按规范的上限
/// （瓦片序号 16 位，最多 65 535 个）当场拒绝，见 `vendor/hayro-jpeg2000`。
#[test]
fn a_jpx_image_claiming_millions_of_tiles_costs_no_memory() {
    let jp2: &[u8] = include_bytes!("../../../tests/fixtures/quad.jp2");
    let at = jp2
        .windows(4)
        .position(|w| w == b"\xFF\x4F\xFF\x51")
        .unwrap();
    let mut damaged = jp2.to_vec();
    // SIZ：画布 4096×4096（从码流起头往后 8 字节处是宽、高），瓦片 1×1（再往后 16 字节处）
    damaged[at + 8..at + 16].copy_from_slice(&[0, 0, 0x10, 0, 0, 0, 0x10, 0]);
    damaged[at + 24..at + 32].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
    let data = samples::filtered_with(&damaged);
    let (outcome, peak) = crate::fuzz::measure(|| render(&data, 0));
    // 页面照常画出来，只是那张坏图画不出
    assert!(outcome.is_ok(), "{:?}", outcome.map(|r| r.pages));
    assert!(peak < 256 << 20, "内存峰值 {} MiB", peak >> 20);
}

/// 手工拼的各类文档（也是模糊测试的样本）本身要是好的：能画出来，而且画出了东西。
#[test]
fn the_generated_documents_all_render_and_draw_something() {
    for (name, data) in samples::documents() {
        let r = render(&data, 0).unwrap_or_else(|why| panic!("{name}：{why}"));
        assert!(r.pages >= 1, "{name}");
        let drawn = r.rgba.chunks_exact(4).any(|p| p[..3] != [255, 255, 255]);
        assert!(drawn, "{name}：整页都是白的");
    }
}

/// 红、蓝、绿三页，每页铺满一种颜色。
fn three_pages() -> Vec<u8> {
    pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 0 1 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 1 0 rg 0 0 100 100 re f"),
    ])
}

/// 解出来的图左上角的像素（0xAARRGGBB）。
fn corner(d: &Decoded) -> u32 {
    d.frames[0].bmp.px[0]
}

#[test]
fn a_page_of_a_file_or_an_archive_entry_is_asked_for_by_its_number() {
    let dir = std::env::temp_dir().join(format!("pikna-pdf-pages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let book = dir.join("book.pdf");
    std::fs::write(&book, three_pages()).unwrap();

    // 直接读文件
    let second = load_page(&book, 1).unwrap();
    assert_eq!(second.doc, Some(DocPage { index: 1, count: 3 }));
    assert_eq!(corner(&second), 0xFF00_00FF);
    // 通过来源：第一页就是文档自己，别的页是另一个来源，各是各的样子
    let file = Source::file(&book);
    assert_eq!(corner(&file.decode().unwrap()), 0xFFFF_0000);
    let third = file.page(2).decode().unwrap();
    assert_eq!(corner(&third), 0xFF00_FF00);
    assert_eq!(third.doc, Some(DocPage { index: 2, count: 3 }));
    assert_eq!(
        file.page(2).byte_len(),
        file.byte_len(),
        "页的大小说的是整份文档"
    );
    // 压缩包里的文档
    let zip = dir.join("books.zip");
    let packed = build(
        &[Item::deflated("docs/book.pdf", &three_pages())],
        &Options::default(),
    );
    std::fs::write(&zip, packed).unwrap();
    let entry = Source::Entry {
        archive: zip,
        name: "docs/book.pdf".into(),
    };
    assert_eq!(corner(&entry.page(1).decode().unwrap()), 0xFF00_00FF);
    // 页码越界：说明共有几页
    let why = file.page(7).decode().err().unwrap();
    assert!(why.contains("只有 3 页"), "{why}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_is_not_a_paged_document_has_no_pages_to_ask_for() {
    let jpeg = include_bytes!("../../../tests/fixtures/gradient.jpg");
    let why = load_bytes_page(jpeg, "gradient.jpg", 1).err().unwrap();
    assert_eq!(why, "这个文件不是分页的文档");
    // 只有一页的文档：第一页照常，没有第二页
    let one = red_corner();
    assert!(load_bytes_page(&one, "one.pdf", 0).unwrap().doc.is_none());
    let why = load_bytes_page(&one, "one.pdf", 1).err().unwrap();
    assert!(why.contains("只有 1 页，没有第 2 页"), "{why}");
}

// ---------- 瓦片：按当前的缩放比补渲清晰的一块 ----------

/// 一页 200×100 点的纸（打开时 2048×1024，一个点约 10.24 个像素）：一块红色，边落在不是整像素的位置上
/// （右边在 60.3 点），再加一条细蓝线。
fn ruled() -> Vec<u8> {
    pdf(&[Page::new(
        200.0,
        100.0,
        "1 0 0 rg 10 10 50.3 50.2 re f 0 0 1 RG 0.1 w 10 10 m 190 90 l S",
    )])
}

fn tile_of(zoom: f64, ox: f64, oy: f64, w: u32, h: u32) -> Tile {
    Tile { zoom, ox, oy, w, h }
}

fn is_near(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tolerance)
}

#[test]
fn a_tile_at_the_opening_scale_is_the_opening_page() {
    let data = ruled();
    let base = render_page(&data, 0);
    let (w, h) = (base.width as u32, base.height as u32);
    let tile = render_tile(&data, 0, tile_of(1.0, 0.0, 0.0, w, h)).unwrap();
    assert_eq!((tile.width, tile.height), (base.width, base.height));
    assert!(
        tile.rgba == base.rgba,
        "同一个倍数、同一个位置，渲出来该一模一样"
    );
    assert_eq!(tile.pages, 1);
}

#[test]
fn a_rotated_page_gets_its_tile_the_right_way_up_too() {
    // 旋转 90°：打开时是 1024×2048，红块在右下
    let page = Page {
        media: [0.0, 0.0, 200.0, 100.0],
        rotate: 90,
        content: "1 0 0 rg 0 0 100 50 re f 0 0 1 rg 150 70 30 20 re f".into(),
    };
    let data = pdf(&[page]);
    let base = render_page(&data, 0);
    assert_eq!((base.width, base.height), (1024, 2048));
    let tile = render_tile(&data, 0, tile_of(1.0, 0.0, 0.0, 1024, 2048)).unwrap();
    assert!(tile.rgba == base.rgba);
}

#[test]
fn a_tile_is_the_matching_crop_of_a_bigger_render() {
    let data = ruled();
    // 放大 2 倍（一个点 ≈ 20.5 个像素），渲放大后 x 在 1000 到 2000、y 在 600 到 1600 的一块：
    // 红块的右边（60.3 点处，放大后 x ≈ 1235）与上边（y ≈ 815）都在里面
    let big = render_tile(&data, 0, tile_of(2.0, -1000.0, -600.0, 1000, 1000)).unwrap();
    // 同一个倍数，渲 x 从 1150、y 从 700 起的 200×200：就是上面那张里从 (150, 100) 起的一块
    let small = render_tile(&data, 0, tile_of(2.0, -1150.0, -700.0, 200, 200)).unwrap();
    assert_eq!((small.width, small.height), (200, 200));
    let mut worst = 0u8;
    let mut red = 0;
    for y in 0..200 {
        for x in 0..200 {
            let (a, b) = (px(&small, x, y), px(&big, 150 + x, 100 + y));
            worst = worst.max(a.iter().zip(b).map(|(&p, q)| p.abs_diff(q)).max().unwrap());
            red += usize::from(is_near(a, [255, 0, 0, 255], 0));
        }
    }
    assert!(worst <= 4, "裁下来的一块与单独渲的差了 {worst}");
    assert!(red > 1000, "这一块里该有一大片红色：{red}");
}

#[test]
fn a_tile_keeps_the_edges_crisp_where_enlarging_the_opening_page_blurs_them() {
    let data = ruled();
    let base = render_page(&data, 0);
    // 放大 8 倍，看红块的右边（x = 60.3 点，打开时 ≈ 617.5 像素，放大后 ≈ 4940）：
    // 取 y = 30 点附近的一行，从放大后的 x = 4840 起 200 个像素
    let (zoom, left, top, row_y) = (8.0, 4840usize, 5732usize, 2usize);
    let tile = render_tile(
        &data,
        0,
        tile_of(zoom, -(left as f64), -(top as f64), 200, 5),
    )
    .unwrap();
    let (white, red) = ([255, 255, 255, 255], [255, 0, 0, 255]);
    let crisp: Vec<[u8; 4]> = (0..200).map(|x| px(&tile, x, row_y)).collect();
    assert!(crisp.contains(&red) && crisp.contains(&white));
    // 只放大打开时那张位图（最近邻，放大 3 倍以上就是这么画的）：同一行，同样的位置
    let magnified: Vec<[u8; 4]> = (0..200)
        .map(|x| px(&base, (left + x) / 8, (top + row_y) / 8))
        .collect();
    let blurred = |row: &[[u8; 4]]| {
        row.iter()
            .filter(|&&p| !is_near(p, white, 3) && !is_near(p, red, 3))
            .count()
    };
    assert!(blurred(&crisp) <= 2, "补渲的这一块，边缘只该有一个过渡像素");
    assert!(
        blurred(&magnified) >= 8,
        "放大的位图一个过渡像素被放成了 8 个：{}",
        blurred(&magnified)
    );
}

#[test]
fn a_tile_comes_from_the_page_that_was_asked_for() {
    let data = pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 1 0 rg 0 0 100 100 re f"),
    ]);
    let tile = tile_of(1.0, 0.0, 0.0, 16, 16);
    let first = render_tile(&data, 0, tile).unwrap();
    let second = render_tile(&data, 1, tile).unwrap();
    assert_eq!(px(&first, 5, 5), [255, 0, 0, 255]);
    assert_eq!(px(&second, 5, 5), [0, 255, 0, 255]);
    assert_eq!(second.pages, 2, "回复里也说文档共几页");
    let why = render_tile(&data, 5, tile).unwrap_err();
    assert!(why.contains("只有 2 页，没有第 6 页"), "{why}");
}

#[test]
fn the_decoded_page_keeps_the_file_and_its_page_number_for_tiles() {
    let data = pdf(&[
        Page::new(100.0, 100.0, "1 0 0 rg 0 0 100 100 re f"),
        Page::new(100.0, 100.0, "0 1 0 rg 0 0 100 100 re f"),
    ]);
    let second = decode(&data, None, 1).unwrap();
    let vector = second.vector.expect("PDF 要留着内容供放大后补渲");
    assert_eq!(vector.bytes(), data.len());
    // 另一个进程里按保存的页码渲：是第二页的绿色
    let bmp = vector.render(&tile_of(1.0, 0.0, 0.0, 16, 16)).unwrap();
    assert_eq!(bmp.px[5 * 16 + 5], 0xFF00_FF00);
}

#[test]
fn the_tile_job_refuses_requests_that_make_no_sense() {
    let data = ruled();
    assert!(tile_job(b"%PDF-", 0).is_err(), "连瓦片的说明都没有");
    let huge = tile_of(1.0, 0.0, 0.0, 20000, 20000).encode(&data);
    assert!(tile_job(&huge, 0).is_err());
    let broken = tile_of(1.0, 0.0, 0.0, 8, 8).encode(b"%PDF-1.4 broken");
    assert_eq!(
        tile_job(&broken, 0).unwrap_err(),
        render(b"%PDF-1.4 broken", 0).unwrap_err()
    );
}
