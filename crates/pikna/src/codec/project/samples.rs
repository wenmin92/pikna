//! 自造的工程文件样本：单元测试与模糊测试共用。`tests/fixtures/` 里放了两种不是自己的代码写的：
//! `quad.ora`（Python 的 zipfile 写的 OpenRaster）与 `.clip`（`quad.clip`、`quad-deep.clip`，Python 的 sqlite3
//! 写的数据库，外面套 `CSFCHUNK` 的块容器），其余的按各软件文件布局的说明（见 [`super`] 的文档）现拼。

use super::{Project, AFFINITY_MAGIC, INDESIGN_MAGIC, PAINT_NET_MAGIC};
use crate::archive::zip::testkit::{build, Item, Options};

pub(super) const QUAD_PNG: &[u8] = include_bytes!("../../../tests/fixtures/quad.png");
pub(super) const QUAD_BMP: &[u8] = include_bytes!("../../../tests/fixtures/24bit.bmp");
pub(super) const QUAD_BMP_8: &[u8] = include_bytes!("../../../tests/fixtures/8bit.bmp");
pub(super) const GRADIENT_JPEG: &[u8] = include_bytes!("../../../tests/fixtures/gradient.jpg");
pub(super) const THUMB_JPEG: &[u8] = include_bytes!("../../../tests/fixtures/thumb.jpg");
pub(super) const QUAD_ORA: &[u8] = include_bytes!("../../../tests/fixtures/quad.ora");
pub(super) const QUAD_CLIP: &[u8] = include_bytes!("../../../tests/fixtures/quad.clip");
pub(super) const DEEP_CLIP: &[u8] = include_bytes!("../../../tests/fixtures/quad-deep.clip");

/// 一个 ZIP：第一项（`mimetype` 这类）原样存，别的压缩。
pub(super) fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let items: Vec<Item> = entries
        .iter()
        .enumerate()
        .map(|(i, (name, data))| {
            if i == 0 {
                Item::stored(name, data)
            } else {
                Item::deflated(name, data)
            }
        })
        .collect();
    build(&items, &Options::default())
}

/// 四象限图的预览放在 `project` 约定的位置（连同几项无关的条目）的 ZIP 型工程文件。
pub(super) fn zip_project(project: Project) -> Vec<u8> {
    let junk: &[u8] = b"not an image";
    match project {
        Project::OpenRaster => zip_of(&[
            ("mimetype", b"image/openraster"),
            ("stack.xml", junk),
            ("data/layer0.png", junk),
            ("Thumbnails/thumbnail.png", THUMB_JPEG),
            ("mergedimage.png", QUAD_PNG),
        ]),
        Project::Krita => zip_of(&[
            ("mimetype", b"application/x-krita"),
            ("maindoc.xml", junk),
            ("preview.png", THUMB_JPEG),
            ("mergedimage.png", QUAD_PNG),
        ]),
        Project::Procreate => zip_of(&[
            ("Document.archive", junk),
            ("QuickLook/Thumbnail.png", QUAD_PNG),
        ]),
        Project::Sketch => zip_of(&[
            ("meta.json", junk),
            ("pages/0.json", junk),
            ("previews/preview.png", QUAD_PNG),
        ]),
        Project::Xd => zip_of(&[
            ("mimetype", b"application/vnd.adobe.sparkler.project+dcx"),
            ("thumbnail.png", THUMB_JPEG),
            ("preview.png", QUAD_PNG),
        ]),
        Project::Figma => zip_of(&[
            ("canvas.fig", junk),
            ("meta.json", junk),
            ("thumbnail.png", QUAD_PNG),
        ]),
        Project::Corel => zip_of(&[
            ("mimetype", b"application/x-vnd.corel.zcf.draw.document+zip"),
            ("content/root.dat", junk),
            ("metadata/thumbnails/thumbnail.bmp", QUAD_BMP),
        ]),
        other => panic!("{other:?} 不是 ZIP 型的"),
    }
}

/// `png` 的复本，在 IHDR 之后插一个 `tEXt` 块（关键字 `Comment`）。
pub(super) fn png_with_comment(png: &[u8], comment: &str) -> Vec<u8> {
    let ihdr_end = 8 + 4 + 4 + 13 + 4;
    let mut body = b"Comment\0".to_vec();
    body.extend(comment.as_bytes());
    let mut chunk = (body.len() as u32).to_be_bytes().to_vec();
    chunk.extend(b"tEXt");
    chunk.extend(&body);
    let mut crc_input = b"tEXt".to_vec();
    crc_input.extend(&body);
    chunk.extend(crc32(&crc_input).to_be_bytes());
    let mut out = png[..ihdr_end].to_vec();
    out.extend(chunk);
    out.extend(&png[ihdr_end..]);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                crc >> 1 ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// 一幅灰度 PNG（每个像素都一样）：造不同尺寸的预览用。
pub(super) fn gray_png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = ::png::Encoder::new(&mut out, w, h);
    encoder.set_color(::png::ColorType::Grayscale);
    encoder.set_depth(::png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&vec![0x80; (w * h) as usize]))
        .expect("灰度 PNG 样本");
    out
}

/// Affinity 文件：魔数，一堆别的东西，几段 PNG（含一段被截断的、一处假的签名）。
pub(super) fn affinity_file(pngs: &[&[u8]]) -> Vec<u8> {
    let mut out = AFFINITY_MAGIC.to_vec();
    out.extend((0..300u32).map(|i| (i * 7) as u8));
    for png in pngs {
        out.extend(*png);
        out.extend(b"zstd-compressed-document-body".repeat(5));
    }
    out
}

pub(super) fn base64_of(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for group in data.chunks(3) {
        let n = group
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= group.len() {
                text.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// Paint.NET 文件：`PDN3`、3 字节小端长度、XML 头，后面是（这里随便填的）图层数据。
pub(super) fn paint_net_file(thumb: &[u8], canvas: (u32, u32)) -> Vec<u8> {
    let xml = format!(
        "<pdnImage width=\"{}\" height=\"{}\" layers=\"1\" savedWithVersion=\"5.1.2.0\">\
         <custom><thumb png=\"{}\" /></custom></pdnImage>",
        canvas.0,
        canvas.1,
        base64_of(thumb)
    );
    paint_net_xml(xml.as_bytes())
}

pub(super) fn paint_net_xml(xml: &[u8]) -> Vec<u8> {
    let mut out = PAINT_NET_MAGIC.to_vec();
    out.extend(&(xml.len() as u32).to_le_bytes()[..3]);
    out.extend(xml);
    out.extend([
        0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF,
    ]);
    out.extend(b"layers".repeat(20));
    out
}

/// RIFF 的一个块：名字、小端长度、内容，奇数长度补一个字节。
pub(super) fn riff_block(id: &[u8; 4], content: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((content.len() as u32).to_le_bytes());
    out.extend(content);
    if content.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// 带 `chunks` 的 CorelDRAW 6 文件（RIFF，类型 `CDR6`）。总长度写得不准，和真实的文件一样不能依赖它。
pub(super) fn cdr_riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend(0x0001_0000u32.to_le_bytes());
    out.extend(b"CDR6");
    for chunk in chunks {
        out.extend(chunk);
    }
    out
}

/// BMP 文件去掉 14 字节的文件头就是 DIB；`size_image` 是 `Some` 就把头里的 `biSizeImage` 改成它。
pub(super) fn dib_of(bmp: &[u8], size_image: Option<u32>) -> Vec<u8> {
    let mut dib = bmp[14..].to_vec();
    if let Some(size) = size_image {
        dib[20..24].copy_from_slice(&size.to_le_bytes());
    }
    dib
}

/// `DISP` 块的内容：剪贴板格式编号 8（DIB），然后是 DIB。
pub(super) fn disp(dib: &[u8]) -> Vec<u8> {
    let mut out = 8u32.to_le_bytes().to_vec();
    out.extend(dib);
    out
}

/// InDesign 文件：魔数加 `DOCUMENT`，一大段别的东西，然后是带缩略图的 XMP 数据包。
pub(super) fn indesign_file(jpegs: &[&[u8]]) -> Vec<u8> {
    let mut out = INDESIGN_MAGIC.to_vec();
    out.extend(b"DOCUMENT");
    out.extend(vec![0u8; 4096]);
    out.extend(b"<?xpacket begin='' id='W5M0MpCehiHzreSzNTczkc9d'?>\n<x:xmpmeta xmlns:x='adobe:ns:meta/'>\n");
    for jpeg in jpegs {
        let text = base64_of(jpeg);
        // XMP 里 base64 每 76 个字符折一行，换行写成字符实体
        let wrapped: Vec<&str> = text
            .as_bytes()
            .chunks(76)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        out.extend(
            format!(
                "<xmpTPg:PageNumber>1</xmpTPg:PageNumber><xmpGImg:format>JPEG</xmpGImg:format>\
                 <xmpGImg:image>{}</xmpGImg:image>\n",
                wrapped.join("&#xA;")
            )
            .into_bytes(),
        );
    }
    out.extend(b"</x:xmpmeta>\n<?xpacket end='w'?>");
    out.extend(vec![0u8; 2048]);
    out
}

/// 模糊测试用的全套样本：各种工程文件各一份（名字带扩展名），含 `tests/fixtures/` 里的两份 `.clip`。
pub(crate) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let wide = png_with_comment(QUAD_PNG, &"text ".repeat(400));
    vec![
        ("merged.ora", zip_project(Project::OpenRaster)),
        ("quad.kra", zip_project(Project::Krita)),
        ("quad.procreate", zip_project(Project::Procreate)),
        ("quad.sketch", zip_project(Project::Sketch)),
        ("quad.xd", zip_project(Project::Xd)),
        ("quad.fig", zip_project(Project::Figma)),
        ("quad.cdr", zip_project(Project::Corel)),
        ("quad-x3.cdr", cdr_x3()),
        (
            "quad.afphoto",
            affinity_file(&[&gray_png(4, 2), QUAD_PNG, &wide]),
        ),
        ("quad.pdn", paint_net_file(QUAD_PNG, (800, 600))),
        ("quad.indd", indesign_file(&[THUMB_JPEG, GRADIENT_JPEG])),
        (
            "quad-fig-kiwi.fig",
            b"fig-kiwi\x05\0\0\0\x10\0\0\0abcdefghijklmnop".to_vec(),
        ),
    ]
}

/// BMP 文件里像素数据的字节数（文件长度减去头里记的像素数据起点）。
pub(super) fn pixel_bytes(bmp: &[u8]) -> u32 {
    let offset = u32::from_le_bytes(bmp[10..14].try_into().unwrap());
    bmp.len() as u32 - offset
}

/// CorelDRAW X3 及更早的文件：`vrsn`、`DISP`（8 位调色板的预览，`biSizeImage` 写着）、一个 `LIST`。
pub(super) fn cdr_x3() -> Vec<u8> {
    let dib = dib_of(QUAD_BMP_8, Some(pixel_bytes(QUAD_BMP_8)));
    cdr_riff(&[
        riff_block(b"vrsn", &[0x00, 0x05, 0x00]),
        riff_block(b"DISP", &disp(&dib)),
        riff_block(b"LIST", b"page....."),
    ])
}
