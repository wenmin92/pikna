//! PNG：在灰度、索引色、RGB、RGBA 里挑最省的一种，默认一个像素都不改。
//!
//! 索引色的下标按调色板大小装成每像素 1、2、4 或 8 位。用户指定了颜色数
//! （[`Options::colors`]）时，颜色比它多的画面先减色再存索引色——那是有损的，画面会变。

use std::borrow::Cow;
use std::io::Write;

use pikna_raster::Bitmap;
use png::text_metadata::{ITXtChunk, TEXtChunk, ZTXtChunk};
use png::{BitDepth, ColorType, Compression, Encoder, EncodingError, Info};

use super::{palette, Options};
use crate::i18n::{n_, reason, Msg};
use crate::meta::{Model, PNG_COMMENT};

/// PNG 的压缩力度：越狠越慢、文件越小；画面一个像素也不变。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PngLevel {
    /// 最快：文件大一截，几乎不花时间。
    Fast,
    /// 速度与体积折中。
    #[default]
    Normal,
    /// 最小：多花些时间，再省几个百分点。
    Best,
}

impl PngLevel {
    /// 面板上选项的顺序。
    pub const ALL: [PngLevel; 3] = [PngLevel::Fast, PngLevel::Normal, PngLevel::Best];

    /// 界面上的叫法。
    fn name(self) -> Msg {
        match self {
            PngLevel::Fast => n_("快速"),
            PngLevel::Normal => n_("标准"),
            PngLevel::Best => n_("最小"),
        }
    }

    /// 界面上的写法。
    pub fn label(self) -> &'static str {
        self.name().tr()
    }

    /// 存进状态文件、命令行里敲的写法。
    pub fn key(self) -> &'static str {
        match self {
            PngLevel::Fast => "fast",
            PngLevel::Normal => "normal",
            PngLevel::Best => "best",
        }
    }

    /// 认 [`PngLevel::key`] 的写法，也认界面上的叫法（中文，或眼下界面语言里的）；不分大小写。
    pub fn parse(text: &str) -> Option<PngLevel> {
        let text = text.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|l| l.key() == text || l.name().matches(&text))
    }

    fn compression(self) -> Compression {
        match self {
            PngLevel::Fast => Compression::Fast,
            // Balanced：zlib 默认等级配自适应滤波，与旧版“Default + Adaptive”等价
            PngLevel::Normal => Compression::Balanced,
            PngLevel::Best => Compression::High,
        }
    }
}

pub fn encode(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    write(bmp, opts).map_err(|e| format!("PNG: {}", reason::library(&e.to_string())))
}

/// 索引色下标每像素 `bits` 位，对应 PNG 头里的位深。
fn depth_of(bits: u8) -> BitDepth {
    match bits {
        1 => BitDepth::One,
        2 => BitDepth::Two,
        4 => BitDepth::Four,
        _ => BitDepth::Eight,
    }
}

/// 注释写成关键字 [`PNG_COMMENT`] 的文字块：每个字符都在 Latin-1 里（英文与西文，tEXt 的本分）
/// 就用 tEXt，哪个读图软件都认；中文这类装不下的用 iTXt（UTF-8，不压缩）。
fn put_comment(info: &mut Info, text: &str) {
    if text.chars().all(|c| c <= '\u{FF}') {
        info.uncompressed_latin1_text
            .push(TEXtChunk::new(PNG_COMMENT, text));
    } else {
        info.utf8_text.push(ITXtChunk::new(PNG_COMMENT, text));
    }
}

/// 文字长到这么多字节就压缩：短的压缩了反而更长。
const COMPRESS_FROM: usize = 256;

/// 随元数据带来的别的文字块（作者、标题、描述……，见 [`crate::meta::Metadata::texts`]）原样写回：
/// Latin-1 装得下的用 tEXt（长的用 zTXt 压缩），中文这类装不下的用 iTXt（UTF-8，长的压缩）。
/// 关键字不合 PNG 的规矩（空的、超过 79 个字符、有 Latin-1 之外的字符）的块跳过，
/// 宁可少写一块也不让整张图存不成；关键字叫 [`PNG_COMMENT`] 的也跳过，注释有它自己的路
/// （[`put_comment`]），免得写出两份。文字里的 NUL 去掉（文件格式里装不下）。
fn put_texts(info: &mut Info, texts: &[(String, String)]) {
    for (keyword, text) in texts {
        let fits = (1..=79).contains(&keyword.chars().count())
            && keyword.chars().all(|c| c != '\0' && c <= '\u{FF}');
        if !fits || keyword.eq_ignore_ascii_case(PNG_COMMENT) {
            continue;
        }
        let text: String = text.chars().filter(|&c| c != '\0').collect();
        let long = text.len() >= COMPRESS_FROM;
        if text.chars().all(|c| c <= '\u{FF}') {
            if long {
                info.compressed_latin1_text
                    .push(ZTXtChunk::new(keyword.as_str(), text));
            } else {
                info.uncompressed_latin1_text
                    .push(TEXtChunk::new(keyword.as_str(), text));
            }
        } else {
            let mut chunk = ITXtChunk::new(keyword.as_str(), text);
            chunk.compressed = long;
            info.utf8_text.push(chunk);
        }
    }
}

fn write(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, EncodingError> {
    let limit = opts.palette_limit();
    // 灰度图本身就是一个字节一个像素，不必再找调色板；要减到不足 256 色时才改走索引色
    let gray = bmp.is_gray() && limit.is_none_or(|n| n >= 256);
    let indexed = match (gray, limit) {
        (true, _) => None,
        (false, None) => palette::index(bmp, 256),
        (false, Some(n)) => Some(palette::fit(bmp, n, opts.dither, opts.background, true)),
    };
    let bits = indexed
        .as_ref()
        .map_or(8, |ix| palette::bits_for(ix.colors.len()));

    // 元数据：iCCP、eXIf 与文字块要在文件头部、图像数据之前，所以随头信息一起交给编码器
    let mut info = Info::with_size(bmp.w as u32, bmp.h as u32);
    if let Some(meta) = &opts.meta {
        let model = if gray { Model::Gray } else { Model::Rgb };
        info.icc_profile = meta.icc_for(model).map(Cow::Borrowed);
        info.exif_metadata = meta.exif.as_deref().map(Cow::Borrowed);
        put_texts(&mut info, &meta.texts);
    }
    if let Some(text) = opts.comment_to_write() {
        put_comment(&mut info, &text);
    }

    let mut out = Vec::new();
    let mut enc = Encoder::with_info(&mut out, info)?;
    enc.set_depth(depth_of(bits));
    enc.set_compression(opts.png_level.compression());
    if gray {
        enc.set_color(ColorType::Grayscale);
    } else if let Some(ix) = &indexed {
        let straight: Vec<[u8; 4]> = ix.colors.iter().map(|&c| palette::straight(c)).collect();
        enc.set_color(ColorType::Indexed);
        enc.set_palette(
            straight
                .iter()
                .flat_map(|c| [c[0], c[1], c[2]])
                .collect::<Vec<u8>>(),
        );
        if straight.iter().any(|c| c[3] != 255) {
            enc.set_trns(straight.iter().map(|c| c[3]).collect::<Vec<u8>>());
        }
    } else {
        enc.set_color(if bmp.opaque {
            ColorType::Rgb
        } else {
            ColorType::Rgba
        });
    }
    let mut writer = enc.write_header()?;
    {
        let mut w = writer.stream_writer()?;
        if gray {
            w.write_all(&bmp.to_gray8())?;
        } else if let Some(ix) = &indexed {
            w.write_all(&palette::pack(&ix.pixels, bmp.w, bits))?;
        } else {
            let mut row = Vec::with_capacity(bmp.w * 4);
            for y in 0..bmp.h {
                row.clear();
                if bmp.opaque {
                    bmp.push_rgb8_row_over(y, 0, &mut row);
                } else {
                    bmp.push_rgba8_row(y, &mut row);
                }
                w.write_all(&row)?;
            }
        }
        w.finish()?;
    }
    writer.finish()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_listed_in_order_and_found_by_key_or_label() {
        assert_eq!(PngLevel::default(), PngLevel::Normal);
        for level in PngLevel::ALL {
            assert_eq!(PngLevel::parse(level.key()), Some(level));
            assert_eq!(PngLevel::parse(level.label()), Some(level));
            assert_eq!(PngLevel::parse(&level.key().to_uppercase()), Some(level));
        }
        assert_eq!(PngLevel::parse(" Best "), Some(PngLevel::Best));
        assert_eq!(PngLevel::parse("ultra"), None);
        assert_eq!(PngLevel::parse(""), None);
        let keys: Vec<&str> = PngLevel::ALL.iter().map(|l| l.key()).collect();
        assert_eq!(keys, vec!["fast", "normal", "best"]);
    }
}
