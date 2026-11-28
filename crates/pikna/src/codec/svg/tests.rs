use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use flate2::write::GzEncoder;
use flate2::Compression;

use self::base64_free::encode;
use super::sniff::PROLOG;
use super::source::MAX_TEXT;
use super::*;
use crate::codec::isolated::Limits;

fn rect(w: u32, h: u32, color: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">\
         <rect width=\"{w}\" height=\"{h}\" fill=\"{color}\"/></svg>"
    )
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn decoded(text: &str) -> Decoded {
    decode(text.as_bytes()).unwrap_or_else(|e| panic!("{e:?}"))
}

fn size_of(d: &Decoded) -> (usize, usize) {
    (d.frames[0].bmp.w, d.frames[0].bmp.h)
}

#[test]
fn the_root_element_decides_whether_it_is_an_svg() {
    let yes: &[&[u8]] = &[
        b"<svg width=\"1\" height=\"1\"/>",
        b"  \r\n\t<svg>",
        b"<svg/>",
        b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<svg>",
        b"<?xml version=\"1.0\"?><!-- made by hand --><!DOCTYPE svg><svg>",
        // 内部子集里有 `>`、引号里有 `]` 与 `>`
        b"<!DOCTYPE svg [ <!ENTITY a \"]>\"> <!ELEMENT b ANY> ]><svg>",
        b"<!-- a > b ? --><svg>",
    ];
    for data in yes {
        assert!(is_svg(data, None), "{:?}", String::from_utf8_lossy(data));
    }
    let no: &[&[u8]] = &[
        b"",
        b"<",
        b"<html><svg></svg></html>",
        b"<svgx>",
        b"<?xml version=\"1.0\"?><feed/>",
        b"<?xml never ends",
        b"<!-- never ends <svg>",
        b"<!DOCTYPE svg [ never ends <svg>",
        b"svg <svg>",
        b"GIF89a",
    ];
    for data in no {
        assert!(!is_svg(data, None), "{:?}", String::from_utf8_lossy(data));
    }
}

#[test]
fn the_root_must_come_within_the_first_64_kib() {
    let late = format!("<!--{}--><svg>", " ".repeat(PROLOG));
    assert!(!is_svg(late.as_bytes(), None));
    let early = format!("<!--{}--><svg>", " ".repeat(PROLOG - 100));
    assert!(is_svg(early.as_bytes(), None));
}

#[test]
fn gzip_is_an_svgz_only_when_the_extension_says_svg() {
    let z = gzip(rect(4, 4, "red").as_bytes());
    assert!(is_svg(&z, Some("svgz")) && is_svg(&z, Some("svg")));
    assert!(!is_svg(&z, None) && !is_svg(&z, Some("gz")));
}

#[test]
fn small_canvases_are_enlarged_and_big_ones_shrunk_keeping_the_ratio() {
    assert_eq!(size_of(&decoded(&rect(24, 24, "red"))), (2048, 2048));
    assert_eq!(size_of(&decoded(&rect(100, 50, "red"))), (2048, 1024));
    assert_eq!(size_of(&decoded(&rect(2048, 1000, "red"))), (2048, 1000));
    assert_eq!(size_of(&decoded(&rect(3000, 1500, "red"))), (3000, 1500));
    let big = decoded(&rect(20000, 10000, "red"));
    assert_eq!(size_of(&big), (4096, 2048));
    assert!(big
        .note
        .as_deref()
        .is_some_and(|n| n.contains("20000×10000")));
    // 放大不用说明
    assert!(decoded(&rect(24, 24, "red")).note.is_none());
    // 极细长的画布：短边至少 1 像素
    assert_eq!(size_of(&decoded(&rect(100_000, 1, "red"))), (4096, 1));
}

#[test]
fn the_picture_is_painted_and_keeps_its_transparency() {
    let d = decoded(&rect(8, 8, "#ff0000"));
    let bmp = &d.frames[0].bmp;
    assert_eq!(bmp.px[bmp.w * 100 + 100], 0xFFFF_0000);
    assert!(bmp.opaque);
    let d = decoded(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\">\
         <circle cx=\"4\" cy=\"4\" r=\"2\" fill=\"#0000ff\"/></svg>",
    );
    let bmp = &d.frames[0].bmp;
    assert_eq!(bmp.px[0], 0, "角上是透明的");
    assert_eq!(bmp.px[bmp.w * (bmp.h / 2) + bmp.w / 2], 0xFF00_00FF);
    assert!(!bmp.opaque);
}

#[test]
fn units_are_converted_at_96_dpi() {
    // 2in × 1in = 192 × 96 px，放大后比例仍是 2:1
    let d = decoded("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2in\" height=\"1in\"/>");
    assert_eq!(size_of(&d), (2048, 1024));
}

#[test]
fn a_canvas_without_a_size_is_as_big_as_what_is_drawn_on_it() {
    // 没有宽高也没有 viewBox：取内容的范围；空白的画布按 100×100
    let d = decoded(
        "<svg xmlns=\"http://www.w3.org/2000/svg\">\
         <rect width=\"40\" height=\"20\" fill=\"#00ff00\"/></svg>",
    );
    assert_eq!(size_of(&d), (2048, 1024));
    assert_eq!(d.frames[0].bmp.px[0], 0xFF00_FF00);
    let d = decoded("<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
    assert_eq!(size_of(&d), (2048, 2048));
    assert!(d.frames[0].bmp.px.iter().all(|&p| p == 0));
}

#[test]
fn a_bad_size_and_broken_documents_are_errors_not_panics() {
    for text in [
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"0\" height=\"5\"/>",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"-4\" height=\"5\"/>",
        "<svg width=\"5\" height=\"5\"><rect>",
        "<svg width=\"5\" height=\"5\"></g>",
        "<not-svg width=\"5\" height=\"5\"/>",
        "",
    ] {
        match decode(text.as_bytes()) {
            Err(Error::Failed(why)) => assert!(why.starts_with("SVG: "), "{why}"),
            other => panic!("{text:?}: {:?}", other.map(|_| ())),
        }
    }
}

#[test]
fn a_canvas_too_small_to_scale_up_is_an_error_not_garbage() {
    // 比 f32 能表示的最小正常数还小：放大的倍数会溢出
    let tiny = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1e-40\" height=\"1e-40\"/>";
    match decode(tiny.as_bytes()) {
        Err(Error::Failed(why)) => assert!(why.starts_with("SVG: "), "{why}"),
        Ok(d) => assert!(size_of(&d).0 <= MAX_EDGE as usize),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[test]
fn svgz_is_unpacked_with_a_cap_on_its_size() {
    let z = gzip(rect(8, 8, "#00ff00").as_bytes());
    let d = decode(&z).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(d.frames[0].bmp.px[0], 0xFF00_FF00);
    // 损坏的 gzip
    assert!(decode(&z[..z.len() / 2]).is_err());
    assert!(decode(&[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3]).is_err());
    // 压缩炸弹：解压后超过上限（全是空白的“SVG”）
    let bomb = gzip(&vec![b' '; MAX_TEXT as usize + 1]);
    assert!(bomb.len() < 1 << 20, "{}", bomb.len());
    let why = match decode(&bomb) {
        Err(Error::Failed(why)) => why,
        other => panic!("{:?}", other.map(|_| ())),
    };
    assert!(why.contains("解压后超过"), "{why}");
}

#[test]
fn utf16_and_latin1_documents_are_read() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\">\
               <title>é</title><rect width=\"8\" height=\"8\" fill=\"#0000ff\"/></svg>";
    let mut le = vec![0xFF, 0xFE];
    le.extend(svg.encode_utf16().flat_map(u16::to_le_bytes));
    let mut be = vec![0xFE, 0xFF];
    be.extend(svg.encode_utf16().flat_map(u16::to_be_bytes));
    let latin1 = format!("<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>{svg}")
        .chars()
        .map(|c| c as u8)
        .collect::<Vec<u8>>();
    for data in [le, be, latin1] {
        let d = decode(&data).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(d.frames[0].bmp.px[0], 0xFF00_00FF);
    }
    // 没声明的非 UTF-8 不猜
    assert!(decode(b"<svg width=\"1\" height=\"1\"><title>\xE9</title></svg>").is_err());
}

#[test]
fn a_utf8_bom_is_ignored() {
    let mut data = vec![0xEF, 0xBB, 0xBF];
    data.extend(rect(8, 8, "#ff0000").bytes());
    assert!(decode(&data).is_ok());
}

#[test]
fn files_the_svg_names_are_never_read() {
    // 当前目录是 crate 根；resvg 的默认做法会把这张图画进来
    let inline = |href: &str| {
        decoded(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" \
             xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"8\" height=\"8\">\
             <image width=\"8\" height=\"8\" xlink:href=\"{href}\"/></svg>"
        ))
    };
    for href in [
        "tests/fixtures/p3.png",
        "tests/fixtures/p3.jpg",
        "./tests/fixtures/p3.png",
        "Cargo.toml",
        "http://example.com/a.png",
    ] {
        let d = inline(href);
        assert!(
            d.frames[0].bmp.px.iter().all(|&p| p == 0),
            "{href}：不该有任何内容"
        );
    }
}

fn png_header(w: u32, h: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(w.to_be_bytes());
    png.extend(h.to_be_bytes());
    png.extend([8, 6, 0, 0, 0]);
    png
}

#[test]
fn embedded_pictures_are_measured_before_anything_decodes_them() {
    let resolve = ImageHrefResolver::default_data_resolver();
    let guarded = guarded(resolve);
    let opt = Options::default();
    let kind = |w, h| guarded("image/png", Arc::new(png_header(w, h)), &opt);
    assert!(kind(8, 8).is_some());
    assert!(kind(8192, 8192).is_some());
    // 声称几十亿像素：不交给解码器
    assert!(kind(65535, 65535).is_none());
    assert!(kind(u32::MAX, u32::MAX).is_none());
    // 认不出的、不是图的
    assert!(guarded("image/png", Arc::new(vec![1, 2, 3]), &opt).is_none());
    assert!(guarded("application/x", Arc::new(png_header(8, 8)), &opt).is_none());
}

#[test]
fn an_svg_inside_an_svg_is_drawn_but_cannot_read_files_either() {
    let inner = "<svg xmlns=\"http://www.w3.org/2000/svg\" \
                 xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"8\" height=\"8\">\
                 <rect width=\"8\" height=\"8\" fill=\"#ff0000\"/>\
                 <image width=\"8\" height=\"8\" xlink:href=\"tests/fixtures/p3.png\"/></svg>";
    let outer = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"8\" height=\"8\">\
         <image width=\"8\" height=\"8\" xlink:href=\"data:image/svg+xml;base64,{}\"/></svg>",
        encode(inner.as_bytes())
    );
    let d = decoded(&outer);
    let bmp = &d.frames[0].bmp;
    assert_eq!(bmp.px[bmp.w * 100 + 100], 0xFFFF_0000);
}

/// 测试用的 base64 编码（不为一个测试多加依赖）。
mod base64_free {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(data: &[u8]) -> String {
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }
}

#[cfg(feature = "svg-text")]
#[test]
fn text_does_not_stop_the_picture_whether_or_not_fonts_exist() {
    let d = decoded(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"40\">\
         <rect width=\"100\" height=\"40\" fill=\"#ffffff\"/>\
         <text x=\"4\" y=\"28\" font-family=\"sans-serif\" font-size=\"24\" \
         fill=\"#000000\">Pikna 看图</text></svg>",
    );
    assert_eq!(size_of(&d), (2048, 819));
    assert_eq!(d.frames[0].bmp.px[0], 0xFFFF_FFFF);
}

#[cfg(feature = "svg-text")]
#[test]
fn fonts_are_only_loaded_for_documents_that_have_text() {
    use super::fonts::needed;
    assert!(needed("<svg><text>a</text></svg>"));
    assert!(needed(
        "<svg><image href=\"data:image/svg+xml;base64,AA\"/></svg>"
    ));
    assert!(!needed(&rect(1, 1, "red")));
}

// ---------- 另起进程渲染 ----------

/// 一份“链”：`n` 个元素，每个都引用前一个，最后一个被用来画图。渲染库对这种引用是递归处理的。
#[cfg(any(windows, target_os = "linux"))]
fn chain(element: &str, link: &str, n: usize) -> String {
    let mut svg = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         width=\"100\" height=\"100\"><defs>",
    );
    for i in 0..n {
        let prev = if i == 0 {
            String::new()
        } else {
            format!(" {link}=\"url(#e{})\"", i - 1)
        };
        svg.push_str(&format!(
            "<{element} id=\"e{i}\"{prev}><rect width=\"100\" height=\"100\" fill=\"white\"/></{element}>"
        ));
    }
    svg.push_str(&format!(
        "</defs><rect width=\"100\" height=\"100\" fill=\"red\" {link}=\"url(#e{})\"/></svg>",
        n - 1
    ));
    svg
}

fn limits(megabytes: u64, seconds: u64) -> Limits {
    Limits {
        memory: megabytes << 20,
        timeout: Duration::from_secs(seconds),
    }
}

#[test]
fn rendering_in_another_process_gives_the_same_picture() {
    for text in [rect(24, 24, "#336699"), rect(20000, 10000, "red")] {
        let (apart, here) = (
            decode_apart(text.as_bytes()).unwrap_or_else(|e| panic!("{e:?}")),
            decode_here(text.as_bytes()).unwrap_or_else(|e| panic!("{e:?}")),
        );
        assert_eq!(size_of(&apart), size_of(&here));
        assert_eq!(apart.frames[0].bmp.px, here.frames[0].bmp.px);
        assert_eq!(apart.note, here.note);
        assert_eq!(apart.format, "SVG");
    }
}

#[test]
fn a_failure_in_another_process_reads_like_one_in_this_process() {
    for text in [
        "<svg width=\"5\" height=\"5\"><rect>",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"0\" height=\"5\"/>",
    ] {
        let (apart, here) = (decode_apart(text.as_bytes()), decode_here(text.as_bytes()));
        match (apart, here) {
            (Err(Error::Failed(a)), Err(Error::Failed(h))) => assert_eq!(a, h),
            other => panic!("{text:?}: {:?}", other.0.map(|_| ())),
        }
    }
}

#[test]
fn a_document_nested_too_deep_is_refused_with_a_reason() {
    let deep = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"5\" height=\"5\">{}{}</svg>",
        "<g>".repeat(2000),
        "</g>".repeat(2000)
    );
    match decode(deep.as_bytes()) {
        Err(Error::Failed(why)) => assert!(why.contains("嵌套太深"), "{why}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

/// 慢的样本：卷积核 100 阶，画一次要好几分钟。时限一到就被放弃，主进程不受影响。
#[test]
fn a_picture_that_takes_forever_is_given_up_on() {
    let order = 100;
    let kernel = vec!["1"; order * order].join(" ");
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2000\" height=\"2000\">\
         <filter id=\"f\" x=\"0\" y=\"0\" width=\"1\" height=\"1\">\
         <feConvolveMatrix order=\"{order}\" kernelMatrix=\"{kernel}\"/></filter>\
         <rect width=\"2000\" height=\"2000\" fill=\"red\" filter=\"url(#f)\"/></svg>"
    );
    let started = Instant::now();
    match isolated::run_with(JOB, 0, svg.as_bytes(), &limits(4096, 3)) {
        Err(Failure::Failed(why)) => assert!(why.contains("超过 3 秒"), "{why}"),
        Ok(_) => return, // 这台机器快得出奇：没什么可测的
        Err(Failure::NoHelper(why)) => panic!("{why}"),
    }
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// 吃内存的样本：两百层套着的裁剪，每层都要一整张画布。没有内存上限的话，几个 GiB 一眨眼就没了。
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_picture_that_wants_far_too_much_memory_is_stopped_at_the_ceiling() {
    let svg = chain("clipPath", "clip-path", 200);
    let started = Instant::now();
    match isolated::run_with(JOB, 0, svg.as_bytes(), &limits(1024, 60)) {
        Err(Failure::Failed(why)) => assert!(!why.is_empty()),
        Ok(r) => assert_eq!((r.width, r.height), (2048, 2048)), // 画下来了也没有错
        Err(Failure::NoHelper(why)) => panic!("{why}"),
    }
    assert!(started.elapsed() < Duration::from_secs(60));
    // 这个进程毫发无损，接着画
    assert!(decode_apart(rect(8, 8, "red").as_bytes()).is_ok());
}

// ---------- 瓦片：按当前的缩放比补渲清晰的一块 ----------

/// 100×100 的画布（打开时长边 2048，一个单位约 20.48 像素），米色底，一圈细红线，一条细蓝曲线。
fn drawing() -> String {
    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\" viewBox=\"0 0 100 100\">\
     <rect width=\"100\" height=\"100\" fill=\"#fffbe6\"/>\
     <circle cx=\"50\" cy=\"50\" r=\"30\" fill=\"none\" stroke=\"#c0392b\" stroke-width=\"0.2\"/>\
     <path d=\"M10 90 C 30 10, 70 10, 90 90\" fill=\"none\" stroke=\"#2c3e50\" stroke-width=\"0.3\"/>\
     </svg>"
        .into()
}

fn tile_of(zoom: f64, ox: f64, oy: f64, w: u32, h: u32) -> Tile {
    Tile { zoom, ox, oy, w, h }
}

/// 一个像素的 RGBA 四个字节。
fn pixel(rendered: &Rendered, x: usize, y: usize) -> [u8; 4] {
    let at = (y * rendered.width + x) * 4;
    [
        rendered.rgba[at],
        rendered.rgba[at + 1],
        rendered.rgba[at + 2],
        rendered.rgba[at + 3],
    ]
}

fn close(a: [u8; 4], b: [u8; 4], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tolerance)
}

#[test]
fn a_tile_at_the_opening_scale_is_the_opening_picture() {
    let svg = drawing();
    let base = render(svg.as_bytes()).unwrap();
    let (w, h) = (base.width as u32, base.height as u32);
    let tile = render_tile(svg.as_bytes(), tile_of(1.0, 0.0, 0.0, w, h)).unwrap();
    assert_eq!((tile.width, tile.height), (base.width, base.height));
    assert!(
        tile.rgba == base.rgba,
        "同一个倍数、同一个位置，渲出来该一模一样"
    );
}

#[test]
fn a_tile_is_the_matching_crop_of_a_bigger_render() {
    let svg = drawing();
    // 放大 2 倍（一个单位 ≈ 41 个像素），渲放大后 x 在 400 到 1424、y 在 1500 到 2524 的一块：
    // 圆的左边那一段线（x = 20 处，放大后在 x ≈ 819）正好穿过它
    let big = render_tile(svg.as_bytes(), tile_of(2.0, -400.0, -1500.0, 1024, 1024)).unwrap();
    // 同一个倍数，渲 x 从 700、y 从 1900 起的 256×300：就是上面那张里从 (300, 400) 起的一块
    let small = render_tile(svg.as_bytes(), tile_of(2.0, -700.0, -1900.0, 256, 300)).unwrap();
    assert_eq!((small.width, small.height), (256, 300));
    // 线条的边缘不会逐像素一样：tiny-skia 抗锯齿时每个像素只取 4×4 个样点，视窗不同，被裁开的曲线
    // 分段也不同，边缘的像素覆盖率会差一档（四分之一，对本图的颜色就是 49 左右）。
    // 而位置若错了半个像素，差距会大得多（九十以上），整整错一个像素则接近一百九。
    let (mut worst, mut off, mut inked) = (0u8, 0, 0);
    for y in 0..300 {
        for x in 0..256 {
            let (a, b) = (pixel(&small, x, y), pixel(&big, 300 + x, 400 + y));
            let gap = a.iter().zip(b).map(|(&p, q)| p.abs_diff(q)).max().unwrap();
            worst = worst.max(gap);
            off += usize::from(gap > 4);
            inked += usize::from(!close(a, [0xFF, 0xFB, 0xE6, 0xFF], 6));
        }
    }
    assert!(inked > 100, "这一块里该有线条（{inked} 个像素不是底色）");
    assert!(
        worst <= 56,
        "裁下来的一块与单独渲的位置对不上：最大差 {worst}"
    );
    assert!(
        off * 4 <= inked,
        "差得超过抗锯齿噪声的像素太多：{off}/{inked}"
    );
}

/// 一行里不是底色也不是线色的像素有几个：边缘的抗锯齿像素，越少边越利落。
fn blurred_pixels(row: &[[u8; 4]], background: [u8; 4], ink: [u8; 4]) -> usize {
    row.iter()
        .filter(|&&p| !close(p, background, 6) && !close(p, ink, 6))
        .count()
}

#[test]
fn a_tile_keeps_the_edges_crisp_where_enlarging_the_opening_picture_blurs_them() {
    let svg = drawing();
    let base = render(svg.as_bytes()).unwrap();
    // 放大 8 倍，看圆的左边那一段线（x = 20）：一个单位是 20.48 × 8 ≈ 164 个像素，线宽 0.2 个单位 ≈ 33 个像素。
    // 取画布 y = 50 处的一行，从放大后的 x = 3177 起 200 个像素
    let (zoom, left, top, row_y) = (8.0, 3177usize, 8190usize, 2usize);
    let tile = render_tile(
        svg.as_bytes(),
        tile_of(zoom, -(left as f64), -(top as f64), 200, 5),
    )
    .unwrap();
    let background = [0xFF, 0xFB, 0xE6, 0xFF];
    let ink = [0xC0, 0x39, 0x2B, 0xFF];
    let crisp: Vec<[u8; 4]> = (0..200).map(|x| pixel(&tile, x, row_y)).collect();
    assert!(crisp.iter().any(|&p| close(p, ink, 6)), "这一行该穿过红线");
    // 只放大打开时那张位图（最近邻，放大 3 倍以上就是这么画的）：同一行，同样的位置
    let magnified: Vec<[u8; 4]> = (0..200)
        .map(|x| pixel(&base, (left + x) / 8, (top + row_y) / 8))
        .collect();
    let (sharp, soft) = (
        blurred_pixels(&crisp, background, ink),
        blurred_pixels(&magnified, background, ink),
    );
    assert!(
        sharp <= 4,
        "补渲的这一块，边缘的过渡像素该只有一两个：{sharp}"
    );
    assert!(
        soft >= 8,
        "放大的位图一个过渡像素被放成了 8 个：{soft}（{sharp}）"
    );
}

#[test]
fn the_decoded_picture_keeps_the_file_for_tiles() {
    let svg = drawing();
    let d = decoded(&svg);
    let vector = d.vector.expect("SVG 要留着内容供放大后补渲");
    assert_eq!(vector.bytes(), svg.len());
}

#[test]
fn a_tile_rendered_in_another_process_matches_the_one_made_here() {
    let svg = drawing();
    let vector = Vector::keep(TILE_JOB, 0, svg.as_bytes()).unwrap();
    let tile = tile_of(3.5, -1500.25, -900.5, 120, 90);
    let apart = vector.render(&tile).unwrap_or_else(|why| panic!("{why}"));
    let here = render_tile(svg.as_bytes(), tile).unwrap();
    assert_eq!((apart.w, apart.h), (120, 90));
    assert_eq!(apart.px, Bitmap::from_premul_rgba8(120, 90, &here.rgba).px);
}

#[test]
fn the_tile_job_refuses_requests_that_make_no_sense() {
    let svg = drawing();
    // 说明都没有
    assert!(tile_job(b"<svg/>", 0).is_err());
    // 太大：一块渲不了这么多像素
    let huge = tile_of(1.0, 0.0, 0.0, 20000, 20000).encode(svg.as_bytes());
    assert!(tile_job(&huge, 0).is_err());
    // 文件内容坏了，原因和打开时一样
    let broken = tile_of(1.0, 0.0, 0.0, 8, 8).encode(b"<svg width=\"5\" height=\"5\"><rect>");
    let why = tile_job(&broken, 0).unwrap_err();
    assert_eq!(
        why,
        render(b"<svg width=\"5\" height=\"5\"><rect>").unwrap_err()
    );
}
