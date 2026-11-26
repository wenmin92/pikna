//! 手工拼的 PDF：单元测试的素材，也是模糊测试的样本（见 `codec/fuzz_tests.rs`）。
//!
//! 交叉引用表的偏移是真算出来的，所以任何阅读器都认。[`documents`] 里每一份都带着一类渲染库
//! 容易出岔子的东西：渐变与各种函数、透明度、文字、各种色彩空间与图像、批注、嵌套的页面树、
//! 对象流与交叉引用流、压缩的流，还有一环扣一环的引用。

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

/// 手工拼的一页：纸的大小（左、下、右、上，单位点）、旋转角度、内容流。
pub(super) struct Page {
    pub(super) media: [f64; 4],
    pub(super) rotate: i32,
    pub(super) content: String,
}

impl Page {
    pub(super) fn new(width: f64, height: f64, content: &str) -> Self {
        Self {
            media: [0.0, 0.0, width, height],
            rotate: 0,
            content: content.to_string(),
        }
    }
}

/// 拼一份 PDF：对象 1 是目录，2 是页面树，3 是没嵌入的 Helvetica，之后每页两个对象（页面与内容流）。
pub(super) fn pdf(pages: &[Page]) -> Vec<u8> {
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    let mut kids = Vec::new();
    for page in pages {
        let page_id = objects.len() + 1;
        kids.push(format!("{page_id} 0 R"));
        let [l, b, r, t] = page.media;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [{l} {b} {r} {t}] /Rotate {} \
             /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
            page.rotate,
            page_id + 1
        ));
        objects.push(stream("", &page.content));
    }
    objects[1] = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        pages.len()
    );
    assemble(&objects)
}

/// 把对象文本排成一个完整的 PDF 文件（含交叉引用表与尾部）。
pub(super) fn assemble(objects: &[String]) -> Vec<u8> {
    let bodies: Vec<Vec<u8>> = objects
        .iter()
        .map(|body| body.clone().into_bytes())
        .collect();
    assemble_bytes(&bodies)
}

/// 同 [`assemble`]，对象里可以有二进制的流。
pub(super) fn assemble_bytes(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

/// 左下角一块 100×50 的红色，在 200×100 的纸上。
pub(super) fn red_corner() -> Vec<u8> {
    pdf(&[Page::new(200.0, 100.0, "1 0 0 rg 0 0 100 50 re f")])
}

/// 带长度的流对象：`dict` 是字典里除 `/Length` 之外的条目，`body` 是流的内容（要全是 ASCII）。
pub(super) fn stream(dict: &str, body: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    )
}

/// 同 [`stream`]，内容可以是二进制。
fn stream_bytes(dict: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", body.len()).into_bytes();
    out.extend(body);
    out.extend(b"\nendstream");
    out
}

/// 一页 20×10 点的纸，上面铺一张 2×1 的红色图像，带软蒙版：左边的像素不透明，右边的一半透明。
pub(super) fn soft_masked_image() -> Vec<u8> {
    assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20 10] \
         /Resources << /XObject << /Im1 4 0 R >> >> /Contents 5 0 R >>"
            .into(),
        stream(
            "/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 /Filter /ASCIIHexDecode /SMask 6 0 R",
            "FF0000FF0000>",
        ),
        stream("", "q 20 0 0 10 0 0 cm /Im1 Do Q"),
        stream(
            "/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8 /Filter /ASCIIHexDecode",
            "FF80>",
        ),
    ])
}

/// 一页 200×100 点的纸：页面字典里再加 `page_extra`，资源字典是 `resources`，内容是 `content`；
/// `extra` 从 5 号对象起依次排在后面，资源与内容里可以按号引用。
fn one_page(page_extra: &str, resources: &str, content: &str, extra: &[String]) -> Vec<u8> {
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] {page_extra} \
             /Resources << {resources} >> /Contents 4 0 R >>"
        ),
        stream("", content),
    ];
    objects.extend(extra.iter().cloned());
    assemble(&objects)
}

/// zlib 压缩（`/FlateDecode` 的流用）。
fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("写进内存不会失败");
    encoder.finish().expect("写进内存不会失败")
}

/// 给图像的每一行前面加上 PNG 的“Sub”滤波字节并做差分（`/Predictor 15` 的流用）。
fn sub_filtered(rows: &[&[u8]], bytes_per_pixel: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in rows {
        out.push(1);
        for (i, byte) in row.iter().enumerate() {
            let left = if i >= bytes_per_pixel {
                row[i - bytes_per_pixel]
            } else {
                0
            };
            out.push(byte.wrapping_sub(left));
        }
    }
    out
}

/// 渐变（轴向、径向）、各种函数（指数、拼接、采样、PostScript 计算器）、渐变图案与平铺图案。
fn shadings() -> Vec<u8> {
    one_page(
        "",
        "/Shading << /Sh1 5 0 R /Sh2 6 0 R /Sh3 7 0 R >> /Pattern << /P1 8 0 R /P2 14 0 R >>",
        "/Sh1 sh q 50 0 0 50 100 0 cm /Sh2 sh Q q 0 0 80 40 re W n /Sh3 sh Q \
         /Pattern cs /P1 scn 100 60 80 30 re f /P2 scn 10 60 80 30 re f",
        &[
            "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 200 0] \
             /Function 9 0 R /Extend [true true] >>"
                .into(),
            "<< /ShadingType 3 /ColorSpace /DeviceRGB /Coords [0.5 0.5 0 0.5 0.5 0.5] \
             /Function 10 0 R /Extend [false true] >>"
                .into(),
            "<< /ShadingType 2 /ColorSpace /DeviceCMYK /Coords [0 0 0 100] /Function 11 0 R >>"
                .into(),
            "<< /PatternType 2 /Shading 5 0 R /Matrix [1 0 0 1 0 0] >>".into(),
            "<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>".into(),
            "<< /FunctionType 3 /Domain [0 1] /Functions [12 0 R 13 0 R] /Bounds [0.5] \
             /Encode [0 1 0 1] >>"
                .into(),
            stream(
                "/FunctionType 4 /Domain [0 1] /Range [0 1 0 1 0 1 0 1]",
                "{ dup 0.5 gt { 1 exch sub } if dup dup dup }",
            ),
            "<< /FunctionType 2 /Domain [0 1] /C0 [0 1 0] /C1 [1 1 0] /N 2 >>".into(),
            "<< /FunctionType 2 /Domain [0 1] /C0 [1 1 0] /C1 [0 1 1] /N 0.5 >>".into(),
            stream(
                "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 \
                 /Resources << >>",
                "1 0 0 rg 0 0 5 5 re f 0 0 1 rg 5 5 5 5 re f",
            ),
        ],
    )
}

/// 透明度：混合模式、不透明度、亮度软蒙版、透明组。
fn transparency() -> Vec<u8> {
    one_page(
        "",
        "/ExtGState << /G1 << /ca 0.5 /CA 0.5 /BM /Multiply >> \
         /G2 << /SMask << /Type /Mask /S /Luminosity /G 6 0 R >> >> \
         /G3 << /SMask /None /BM /Screen >> >> /XObject << /Fm1 5 0 R >>",
        "/G1 gs 1 0 0 rg 10 10 80 60 re f 0 0 1 rg 50 20 80 60 re f \
         /G2 gs /Fm1 Do /G3 gs 0 1 0 rg 0 0 40 40 re f",
        &[
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 200 100] \
                 /Group << /S /Transparency /CS /DeviceRGB /I true /K false >> /Resources << >>",
                "0.8 g 20 20 100 50 re f",
            ),
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 200 100] \
                 /Group << /S /Transparency /CS /DeviceGray >> \
                 /Resources << /Shading << /S 7 0 R >> >>",
                "/S sh",
            ),
            "<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 200 0] \
             /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> >>"
                .into(),
        ],
    )
}

/// 文字：标准字体、符号字体、改过编码的字体、Type3 字体，各种渲染模式（含用文字做剪裁）、字距调整。
fn text() -> Vec<u8> {
    one_page(
        "",
        "/Font << /F1 5 0 R /F2 6 0 R /F3 7 0 R /F4 8 0 R /F5 9 0 R >>",
        "BT /F1 12 Tf 10 80 Td (Hello, World) Tj 0 -14 Td [(K) 120 (erning) -300 (TJ)] TJ ET \
         BT /F2 14 Tf 2 Tr 1 0 0 RG 0.5 w 10 40 Td (Symbol abc) Tj ET \
         BT /F3 14 Tf 0 Tr 10 20 Td 2 Tc 5 Tw (abcd) Tj ET \
         q BT /F4 20 Tf 7 Tr 100 40 Td (AB) Tj ET 0 0 1 rg 0 0 200 100 re f Q \
         BT /F5 10 Tf 150 10 Td (TU) Tj ET",
        &[
            "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold \
             /Encoding << /Type /Encoding /Differences [65 /Aacute /Bacute] >> >>"
                .into(),
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] \
             /FontMatrix [0.1 0 0 0.1 0 0] /CharProcs << /sq 10 0 R /tri 11 0 R >> \
             /Encoding << /Type /Encoding /Differences [84 /sq /tri] >> \
             /FirstChar 84 /LastChar 85 /Widths [10 10] >>"
                .into(),
            stream("", "10 0 0 0 10 10 d1 0 0 10 10 re f"),
            stream("", "10 0 d0 1 0 0 rg 0 0 m 10 0 l 5 10 l f"),
        ],
    )
}

/// 图像与色彩空间：索引色、图像蒙版、颜色键蒙版、专色、Lab、CalRGB、ICC（内容是假的）、DeviceN、内联图像。
fn images() -> Vec<u8> {
    one_page(
        "",
        "/XObject << /Im1 5 0 R /Im2 6 0 R /Im3 7 0 R /Im4 8 0 R >> \
         /ColorSpace << /CS2 [/Separation /Spot /DeviceRGB 9 0 R] \
         /CS3 [/Lab << /WhitePoint [0.95 1 1.09] /Range [-100 100 -100 100] >>] \
         /CS4 [/CalRGB << /WhitePoint [0.95 1 1.09] /Gamma [2.2 2.2 2.2] >>] \
         /CS5 [/ICCBased 10 0 R] /CS6 [/DeviceN [/A /B] /DeviceRGB 11 0 R] >>",
        "q 80 0 0 40 0 60 cm /Im1 Do Q q 40 0 0 40 90 60 cm /Im2 Do Q \
         q 40 0 0 40 140 60 cm 1 0 0 rg /Im3 Do Q q 20 0 0 20 0 10 cm /Im4 Do Q \
         /CS2 cs 0.7 scn 30 10 20 20 re f /CS3 cs 50 20 -30 sc 60 10 20 20 re f \
         /CS4 cs 0.2 0.5 0.9 sc 90 10 20 20 re f /CS5 cs 0.1 0.2 0.3 sc 120 10 20 20 re f \
         /CS6 cs 0.3 0.6 sc 150 10 20 20 re f \
         q 20 0 0 20 175 10 cm BI /W 2 /H 2 /CS /RGB /BPC 8 /F /AHx ID FF0000 00FF00 0000FF FFFF00> EI Q",
        &[
            stream(
                "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8 /Filter /ASCIIHexDecode",
                "FF0000 00FF00 0000FF FFFF00>",
            ),
            stream(
                "/Type /XObject /Subtype /Image /Width 4 /Height 2 \
                 /ColorSpace [/Indexed /DeviceRGB 3 <FF0000 00FF00 0000FF FFFFFF>] \
                 /BitsPerComponent 2 /Filter /ASCIIHexDecode",
                "1BE4>",
            ),
            stream(
                "/Type /XObject /Subtype /Image /Width 8 /Height 2 /ImageMask true \
                 /BitsPerComponent 1 /Decode [1 0] /Filter /ASCIIHexDecode",
                "AA55>",
            ),
            stream(
                "/Type /XObject /Subtype /Image /Width 4 /Height 1 /ColorSpace /DeviceGray \
                 /BitsPerComponent 4 /Mask [0 3] /Decode [1 0] /Filter /ASCIIHexDecode",
                "038F>",
            ),
            "<< /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [0.8 0 0.2] /N 1 >>".into(),
            stream("/N 3 /Alternate /DeviceRGB", "not an icc profile"),
            stream(
                "/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1]",
                "{ 2 copy add 2 div }",
            ),
        ],
    )
}

/// 批注：带外观流的、没有外观流的（渲染库得自己想办法）、表单控件、链接。
fn annotations() -> Vec<u8> {
    one_page(
        "/Annots [6 0 R 7 0 R 8 0 R 9 0 R]",
        "/Font << /Helv 5 0 R >>",
        "BT /Helv 10 Tf 10 50 Td (page text) Tj ET",
        &[
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            "<< /Type /Annot /Subtype /Square /Rect [10 10 90 40] /C [1 0 0] /F 4 \
             /AP << /N 10 0 R >> >>"
                .into(),
            "<< /Type /Annot /Subtype /Link /Rect [100 10 190 40] /Border [0 0 2] /C [0 0 1] \
             /A << /S /URI /URI (http://example.com) >> >>"
                .into(),
            "<< /Type /Annot /Subtype /Widget /FT /Tx /Rect [10 70 190 95] /V (field) \
             /DA (/Helv 12 Tf 0 g) /F 4 /MK << /BC [0 0 0] /BG [0.9 0.9 0.9] >> >>"
                .into(),
            "<< /Type /Annot /Subtype /Highlight /Rect [10 50 90 62] \
             /QuadPoints [10 62 90 62 10 50 90 50] /C [1 1 0] /F 4 >>"
                .into(),
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 80 30] /Matrix [1 0 0 1 0 0]",
                "1 0 0 RG 2 w 1 1 78 28 re S",
            ),
        ],
    )
}

/// 嵌套的页面树：从上层继承纸张、资源与旋转；裁剪框、用户单位、负的旋转角。要的是第一页。
fn page_tree() -> Vec<u8> {
    assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 3 /MediaBox [0 0 300 200] \
         /Resources << /Font << /F1 8 0 R >> >> >>"
            .into(),
        "<< /Type /Pages /Parent 2 0 R /Kids [4 0 R 5 0 R] /Count 2 /Rotate 90 >>".into(),
        "<< /Type /Page /Parent 3 0 R /Contents 7 0 R /CropBox [10 10 150 100] /UserUnit 2 >>"
            .into(),
        "<< /Type /Page /Parent 3 0 R /Contents 7 0 R /MediaBox [0 0 100 100] >>".into(),
        "<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Rotate -90 >>".into(),
        stream(
            "",
            "0 0 1 rg 20 20 100 60 re f BT /F1 18 Tf 30 40 Td (tree) Tj ET",
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Oblique >>".into(),
    ])
}

/// PDF 1.5 的写法：对象放进压缩的对象流，交叉引用是一个带预测器的压缩流，没有 `xref` 表。
fn compressed() -> Vec<u8> {
    let texts = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Contents 4 0 R >>",
    ];
    // 对象流：先是一串“对象号 偏移”，再是各对象的文本；偏移从第一个对象的文本算起
    let (mut header, mut body) = (String::new(), String::new());
    for (i, text) in texts.iter().enumerate() {
        header.push_str(&format!("{} {} ", i + 1, body.len()));
        body.push_str(text);
        body.push(' ');
    }
    let first = header.len();
    let object_stream = deflate(format!("{header}{body}").as_bytes());

    let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let content_at = out.len();
    out.extend(b"4 0 obj\n");
    out.extend(stream("", "0 0.6 0 rg 10 10 60 30 re f").bytes());
    out.extend(b"\nendobj\n");
    let objects_at = out.len();
    out.extend(b"5 0 obj\n");
    out.extend(stream_bytes(
        &format!("/Type /ObjStm /N 3 /First {first} /Filter /FlateDecode"),
        &object_stream,
    ));
    out.extend(b"\nendobj\n");

    // 交叉引用流：每行 6 字节（类型、4 字节的第二栏、1 字节的第三栏），再套一层“与上一行相减”的预测器
    let xref_at = out.len();
    let offset = |at: usize| u32::try_from(at).expect("样本很小").to_be_bytes();
    let rows: Vec<[u8; 6]> = [
        (0, [0, 0, 0, 0], 255),
        (2, 5u32.to_be_bytes(), 0),
        (2, 5u32.to_be_bytes(), 1),
        (2, 5u32.to_be_bytes(), 2),
        (1, offset(content_at), 0),
        (1, offset(objects_at), 0),
        (1, offset(xref_at), 0),
    ]
    .map(|(kind, second, third)| [kind, second[0], second[1], second[2], second[3], third])
    .to_vec();
    let mut predicted = Vec::new();
    let mut previous = [0u8; 6];
    for row in &rows {
        predicted.push(2);
        predicted.extend(
            row.iter()
                .zip(previous)
                .map(|(now, before)| now.wrapping_sub(before)),
        );
        previous = *row;
    }
    out.extend(b"6 0 obj\n");
    out.extend(stream_bytes(
        "/Type /XRef /Size 7 /W [1 4 1] /Root 1 0 R /Filter /FlateDecode \
         /DecodeParms << /Predictor 12 /Columns 6 >>",
        &deflate(&predicted),
    ));
    out.extend(format!("\nendobj\nstartxref\n{xref_at}\n%%EOF\n").bytes());
    out
}

/// 压缩过的内容流，和带“Sub”预测器的压缩图像；再来一张 JPEG 2000 图像。
fn filtered() -> Vec<u8> {
    filtered_with(include_bytes!("../../../tests/fixtures/quad.jp2"))
}

/// 同 [`filtered`]，JPEG 2000 图像的数据由调用方给（拿损坏的数据试渲染库）。
pub(super) fn filtered_with(jpx: &[u8]) -> Vec<u8> {
    let rows: [&[u8]; 2] = [&[0xFF, 0, 0, 0, 0xFF, 0], &[0, 0, 0xFF, 0xFF, 0xFF, 0]];
    assemble_bytes(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] \
          /Resources << /XObject << /Im1 5 0 R /Im2 6 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        stream_bytes(
            "/Filter /FlateDecode",
            &deflate(b"q 80 0 0 80 10 10 cm /Im1 Do Q q 80 0 0 80 110 10 cm /Im2 Do Q"),
        ),
        stream_bytes(
            "/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 /Filter /FlateDecode \
             /DecodeParms << /Predictor 15 /Colors 3 /Columns 2 /BitsPerComponent 8 >>",
            &deflate(&sub_filtered(&rows, 3)),
        ),
        stream_bytes(
            "/Type /XObject /Subtype /Image /Width 4 /Height 4 /Filter /JPXDecode",
            jpx,
        ),
    ])
}

/// 一环扣一环：表单在自己里面画自己，平铺图案的内容用到它自己。
fn cycles() -> Vec<u8> {
    one_page(
        "",
        "/XObject << /Fm1 5 0 R >> /Pattern << /P1 6 0 R >>",
        "/Fm1 Do /Pattern cs /P1 scn 100 0 100 50 re f",
        &[
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 200 100] \
                 /Resources << /XObject << /Fm1 5 0 R >> >>",
                "0 0 1 rg 0 0 20 20 re f q 0.9 0 0 0.9 5 5 cm /Fm1 Do Q",
            ),
            stream(
                "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 \
                 /Resources << /Pattern << /P1 6 0 R >> >>",
                "/Pattern cs /P1 scn 0 0 5 5 re f",
            ),
        ],
    )
}

/// 带着各类内容的小文档：（文件名，内容）。每一份都能画出来。
pub(in crate::codec) fn documents() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("shadings.pdf", shadings()),
        ("transparency.pdf", transparency()),
        ("text.pdf", text()),
        ("images.pdf", images()),
        ("annotations.pdf", annotations()),
        ("page-tree.pdf", page_tree()),
        ("compressed.pdf", compressed()),
        ("filtered.pdf", filtered()),
        ("cycles.pdf", cycles()),
    ]
}
