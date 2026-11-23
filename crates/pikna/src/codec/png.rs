//! PNG / APNG：png 解码；动画帧在画布上按 dispose / blend 合成。

use std::io::Cursor;

use ::png::{BlendOp, ColorType, DisposeOp, Info, OutputInfo, Reader, Transformations};
use pikna_raster::Bitmap;

use super::anim::{check_canvas, Blend, Canvas, Dispose, Sink};
use super::{check, check_size, comment, exif, fail, Decoded, Error};
use crate::meta::{self, Metadata};

type PngReader<'a> = Reader<Cursor<&'a [u8]>>;

/// 压缩的文字块最多解开到多少字节：一个几百字节的块能膨胀成几个 GB。
const TEXT_LIMIT: usize = 4 << 20;

/// 把图像数据之后的块也读进来（eXIf 与文本块可以写在那里）。读出了岔子不要紧：已经读到的照用。
fn read_trailing_chunks(reader: &mut PngReader) {
    let _ = reader.finish();
}

/// iCCP 与 eXIf 块（EXIF 的方向已按“像素摆正之后”改好），以及夹带的文字与注释。
fn metadata(reader: &PngReader) -> Metadata {
    let info = reader.info();
    Metadata {
        exif: info.exif_metadata.as_deref().and_then(exif::portable),
        icc: info.icc_profile.as_deref().map(<[u8]>::to_vec),
        notes: text_notes(info),
        comment: comment_text(info),
        ..Metadata::default()
    }
}

/// tEXt、zTXt、iTXt 块里的（关键字，文字），按在文件里出现的种类排：普通的、压缩的、UTF-8 的。
/// 压缩的块解不开（或者膨胀得太大，见 [`TEXT_LIMIT`]）文字就是 `None`。
fn texts<'a>(info: &'a Info<'_>) -> impl Iterator<Item = (&'a str, Option<String>)> + 'a {
    let plain = info
        .uncompressed_latin1_text
        .iter()
        .map(|t| (t.keyword.as_str(), Some(t.text.clone())));
    let zipped = info.compressed_latin1_text.iter().map(|chunk| {
        let mut opened = chunk.clone();
        let text = opened
            .decompress_text_with_limit(TEXT_LIMIT)
            .ok()
            .and_then(|()| opened.get_text().ok());
        (chunk.keyword.as_str(), text)
    });
    let utf8 = info.utf8_text.iter().map(|chunk| {
        let mut opened = chunk.clone();
        let text = opened
            .decompress_text_with_limit(TEXT_LIMIT)
            .ok()
            .and_then(|()| opened.get_text().ok());
        (chunk.keyword.as_str(), text)
    });
    plain.chain(zipped).chain(utf8)
}

/// tEXt、zTXt、iTXt 块里的文字（作者、软件、AI 绘图的提示词……）；读不出来的块跳过。
fn text_notes(info: &Info) -> Vec<(String, String)> {
    texts(info)
        .filter(|(keyword, _)| !is_machine_text(keyword))
        .filter_map(|(keyword, text)| meta::note(keyword, &text?))
        .take(meta::MAX_NOTES)
        .collect()
}

/// 关键字叫 [`meta::PNG_COMMENT`] 的文字块是这张图的注释（不分大小写）；几块用换行隔开。
/// 与 `text_notes` 不同，这里不截断：保存时要原样写回去。
fn comment_text(info: &Info) -> Option<String> {
    let found: Vec<String> = texts(info)
        .filter(|(keyword, _)| keyword.eq_ignore_ascii_case(meta::PNG_COMMENT))
        .filter_map(|(_, text)| text)
        .collect();
    comment::join(found.iter().map(String::as_str))
}

/// 不是写给人看的文字：ImageMagick 把 EXIF、IPTC 十六进制倾倒在 “Raw profile type …” 块里，
/// XMP 是一大段 XML。
fn is_machine_text(keyword: &str) -> bool {
    let k = keyword.to_ascii_lowercase();
    k.starts_with("raw profile type") || k == "xml:com.adobe.xmp"
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut dec = ::png::Decoder::new(Cursor::new(data));
    dec.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(fail("PNG"))?;
    let (w, h) = {
        let i = reader.info();
        (i.width as usize, i.height as usize)
    };
    check_size(w, h)?;
    if reader.info().animation_control().is_some() {
        check_canvas(w, h)?;
        let mut d = decode_animated(&mut reader, w, h)?;
        read_trailing_chunks(&mut reader);
        d.meta = metadata(&reader);
        return Ok(d);
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| Error::Failed("PNG: 图像尺寸超出范围".into()))?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(fail("PNG"))?;
    let bmp = to_bitmap(&info, &buf)?;
    read_trailing_chunks(&mut reader);
    let orientation = exif::orientation_or_default(reader.info().exif_metadata.as_deref());
    let mut d = Decoded::still("PNG", bmp.oriented(orientation));
    d.meta = metadata(&reader);
    Ok(d)
}

fn to_bitmap(info: &OutputInfo, buf: &[u8]) -> Result<Bitmap, Error> {
    let (w, h) = (info.width as usize, info.height as usize);
    let buf = &buf[..info.buffer_size().min(buf.len())];
    match info.color_type {
        ColorType::Rgba => check(w, h, 4, buf.len()).map(|_| Bitmap::from_rgba8(w, h, buf)),
        ColorType::Rgb => check(w, h, 3, buf.len()).map(|_| Bitmap::from_rgb8(w, h, buf)),
        ColorType::Grayscale => check(w, h, 1, buf.len()).map(|_| Bitmap::from_gray8(w, h, buf)),
        ColorType::GrayscaleAlpha => {
            check(w, h, 2, buf.len()).map(|_| Bitmap::from_gray_alpha8(w, h, buf))
        }
        ColorType::Indexed => Err(Error::Failed("PNG: 调色板图像未能展开".into())),
    }
}

/// 子帧数据 → 非预乘 RGBA8，供画布合成。
fn to_rgba8(info: &OutputInfo, buf: &[u8]) -> Result<Vec<u8>, Error> {
    let n = (info.width as usize) * (info.height as usize);
    let buf = &buf[..info.buffer_size().min(buf.len())];
    let short = || Error::Failed("PNG: 解码数据不完整".into());
    let mut out = Vec::with_capacity(n * 4);
    match info.color_type {
        ColorType::Rgba => out.extend_from_slice(buf.get(..n * 4).ok_or_else(short)?),
        ColorType::Rgb => {
            for p in buf.get(..n * 3).ok_or_else(short)?.chunks_exact(3) {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        ColorType::Grayscale => {
            for &g in buf.get(..n).ok_or_else(short)? {
                out.extend_from_slice(&[g, g, g, 255]);
            }
        }
        ColorType::GrayscaleAlpha => {
            for p in buf.get(..n * 2).ok_or_else(short)?.chunks_exact(2) {
                out.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
        }
        ColorType::Indexed => return Err(Error::Failed("PNG: 调色板图像未能展开".into())),
    }
    Ok(out)
}

fn decode_animated(reader: &mut PngReader, w: usize, h: usize) -> Result<Decoded, Error> {
    let frames = reader
        .info()
        .animation_control()
        .map_or(0, |a| a.num_frames);
    // IDAT 前没有 fcTL：默认图像不属于动画，仅供不认识 APNG 的解码器显示，跳过它
    if reader.info().frame_control().is_none() {
        reader.next_frame_info().map_err(fail("PNG"))?;
    }
    let mut canvas = Canvas::new(w, h);
    let mut sink = Sink::new();
    let mut buf = vec![0u8; w * h * 4];
    for index in 0..frames {
        let info = match reader.next_frame(&mut buf) {
            Ok(info) => info,
            Err(e) if sink.is_empty() => return Err(fail("PNG")(e)),
            Err(_) => {
                sink.mark_incomplete();
                break;
            }
        };
        let Some(fc) = reader.info().frame_control().cloned() else {
            return Err(Error::Failed("PNG: 动画帧缺少控制信息".into()));
        };
        let rgba = to_rgba8(&info, &buf)?;
        let (x, y) = (fc.x_offset as usize, fc.y_offset as usize);
        let (fw, fh) = (info.width as usize, info.height as usize);
        let dispose = match fc.dispose_op {
            // 规范：第一帧的 Previous 按 Background 处理
            DisposeOp::Previous if index == 0 => Dispose::Background,
            DisposeOp::Previous => Dispose::Previous,
            DisposeOp::Background => Dispose::Background,
            DisposeOp::None => Dispose::Keep,
        };
        let blend = match fc.blend_op {
            BlendOp::Source => Blend::Source,
            BlendOp::Over => Blend::Over,
        };
        canvas.begin(dispose);
        canvas.draw(x, y, fw, fh, &rgba, blend);
        // 分母为 0 视为 100
        let den = if fc.delay_den == 0 { 100 } else { fc.delay_den } as u32;
        let ms = (fc.delay_num as u32 * 1000 / den).min(u32::MAX / 2);
        let fits = sink.push(canvas.snapshot(), ms);
        canvas.dispose(x, y, fw, fh, dispose);
        if !fits {
            break;
        }
    }
    sink.finish("APNG")
        .ok_or_else(|| Error::Failed("PNG: 动画不含任何帧".into()))
}

#[cfg(test)]
mod tests {
    use ::png::text_metadata::TEXtChunk;

    use super::*;
    use crate::codec::decode as decode_any;

    fn encode_png(w: u32, h: u32, color: ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = ::png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(::png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    fn one(d: Decoded) -> pikna_raster::Bitmap {
        assert_eq!(d.frames.len(), 1);
        d.frames.into_iter().next().unwrap().bmp
    }

    #[test]
    fn rgba_roundtrip_is_premultiplied() {
        let bytes = encode_png(2, 1, ColorType::Rgba, &[255, 0, 0, 255, 0, 255, 0, 128]);
        let b = one(decode_any(&bytes).unwrap());
        assert_eq!((b.w, b.h), (2, 1));
        assert!(!b.opaque);
        assert_eq!(b.px[0], 0xFFFF0000);
        assert_eq!(b.px[1] >> 24, 128);
    }

    #[test]
    fn gray_expands_to_rgb() {
        let bytes = encode_png(2, 1, ColorType::Grayscale, &[0, 200]);
        let b = one(decode_any(&bytes).unwrap());
        assert!(b.opaque);
        assert_eq!(b.px, vec![0xFF000000, 0xFFC8C8C8]);
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];

    /// 4x1 的 APNG：第一帧整幅红色（100 ms），第二帧在 x=2 处覆盖 2 像素绿色（200 ms）。
    fn apng(sep_default: bool, second_dispose: ::png::DisposeOp) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = ::png::Encoder::new(&mut out, 4, 1);
        enc.set_color(ColorType::Rgba);
        enc.set_depth(::png::BitDepth::Eight);
        enc.set_animated(2, 0).unwrap();
        enc.set_sep_def_img(sep_default).unwrap();
        let mut w = enc.write_header().unwrap();
        if sep_default {
            // 默认图像：全蓝，不属于动画
            w.write_image_data(&[0, 0, 255, 255].repeat(4)).unwrap();
        }
        w.set_frame_delay(1, 10).unwrap();
        w.write_image_data(&RED.repeat(4)).unwrap();
        w.set_frame_delay(1, 5).unwrap();
        w.set_frame_dimension(2, 1).unwrap();
        w.set_frame_position(2, 0).unwrap();
        w.set_blend_op(::png::BlendOp::Source).unwrap();
        w.set_dispose_op(second_dispose).unwrap();
        w.write_image_data(&GREEN.repeat(2)).unwrap();
        w.finish().unwrap();
        out
    }

    #[test]
    fn apng_composes_subframes_and_reads_delays() {
        let d = decode_any(&apng(false, ::png::DisposeOp::None)).unwrap();
        assert_eq!(d.format, "APNG");
        assert_eq!(d.frames.len(), 2);
        assert_eq!(d.frames[0].delay.as_millis(), 100);
        assert_eq!(d.frames[1].delay.as_millis(), 200);
        assert!(d.frames[0].bmp.px.iter().all(|&p| p == 0xFFFF0000));
        // 第二帧：左半保持红色，右半被绿色覆盖
        assert_eq!(
            d.frames[1].bmp.px,
            vec![0xFFFF0000, 0xFFFF0000, 0xFF00FF00, 0xFF00FF00]
        );
    }

    #[test]
    fn apng_skips_default_image_outside_animation() {
        let d = decode_any(&apng(true, ::png::DisposeOp::None)).unwrap();
        assert_eq!(d.frames.len(), 2, "默认图像不应算作一帧");
        assert!(d.frames[0].bmp.px.iter().all(|&p| p == 0xFFFF0000));
    }

    #[test]
    fn apng_dispose_previous_restores_canvas() {
        // 第二帧用 Previous：显示完后回到第一帧的画面，但帧本身仍含绿色
        let d = decode_any(&apng(false, ::png::DisposeOp::Previous)).unwrap();
        assert_eq!(d.frames[1].bmp.px[3], 0xFF00FF00);
        assert_eq!(d.frames.len(), 2);
    }

    /// PNG 块的 CRC-32。
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    0xEDB8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn an_apng_claiming_a_huge_canvas_is_refused_up_front() {
        // 默认图像与动画分开：第一个 fcTL 在 IDAT 之后，读文件头时不会先被解码库拦下
        let mut data = apng(true, ::png::DisposeOp::None);
        // IHDR 紧跟 8 字节签名与 4 字节长度，再是 4 字节类型和宽、高（各 4 字节，大端）；改完重算 CRC。
        // 8192×8192 过得了通用的尺寸校验，却不是动画该有的大小
        data[16..20].copy_from_slice(&8192u32.to_be_bytes());
        data[20..24].copy_from_slice(&8192u32.to_be_bytes());
        let crc = crc32(&data[12..29]);
        data[29..33].copy_from_slice(&crc.to_be_bytes());
        let why = decode_any(&data).err().map(|e| format!("{e:?}"));
        let why = why.expect("画布过大的动画不该解得出来");
        assert!(why.contains("画布") && why.contains("过大"), "{why}");
    }

    /// 1×1 的 PNG，带文字：`early` 写在图像数据之前（依次轮流用 tEXt、zTXt、iTXt），
    /// `late` 是图像数据之后的 tEXt。
    fn png_with_text(early: &[(&str, &str)], late: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = ::png::Encoder::new(&mut out, 1, 1);
        enc.set_color(ColorType::Rgb);
        enc.set_depth(::png::BitDepth::Eight);
        for (i, (keyword, text)) in early.iter().enumerate() {
            let (keyword, text) = ((*keyword).to_string(), (*text).to_string());
            match i % 3 {
                0 => enc.add_text_chunk(keyword, text).unwrap(),
                1 => enc.add_ztxt_chunk(keyword, text).unwrap(),
                _ => enc.add_itxt_chunk(keyword, text).unwrap(),
            }
        }
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[1, 2, 3]).unwrap();
        for (keyword, text) in late {
            w.write_text_chunk(&TEXtChunk::new(*keyword, *text))
                .unwrap();
        }
        w.finish().unwrap();
        out
    }

    fn notes_of(png: &[u8]) -> Vec<(String, String)> {
        decode_any(png).unwrap().meta.notes
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn text_chunks_of_every_kind_are_read() {
        let png = png_with_text(
            &[
                ("Software", "pikna"),
                ("Description", &"a long line ".repeat(20)),
                ("Title", "一只猫"),
            ],
            &[],
        );
        assert_eq!(
            notes_of(&png),
            [
                pair("Software", "pikna"),
                pair("Description", "a long line ".repeat(20).trim()),
                pair("Title", "一只猫"),
            ]
        );
    }

    #[test]
    fn text_written_after_the_image_is_found_too() {
        let png = png_with_text(&[("Early", "before")], &[("Late", "after")]);
        assert_eq!(
            notes_of(&png),
            [pair("Early", "before"), pair("Late", "after")]
        );
    }

    #[test]
    fn machine_text_and_empty_text_are_left_out() {
        let png = png_with_text(
            &[
                ("Raw profile type exif", "\nexif\n      20\n4d4d002a"),
                ("XML:com.adobe.xmp", "<x:xmpmeta/>"),
                ("Blank", "   "),
                ("Comment", "kept"),
            ],
            &[],
        );
        assert_eq!(notes_of(&png), [pair("Comment", "kept")]);
        assert!(notes_of(&encode_png(1, 1, ColorType::Rgb, &[1, 2, 3])).is_empty());
    }

    /// 一条 ComfyUI 的工作流就有几百 KB：只留够看的前面一段，条数也有上限。
    #[test]
    fn huge_and_numerous_notes_are_capped() {
        let big = "x".repeat(meta::MAX_NOTE_CHARS * 3);
        let png = png_with_text(&[("workflow", &big)], &[]);
        let notes = notes_of(&png);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].1.chars().count(), meta::MAX_NOTE_CHARS + 1);
        assert!(notes[0].1.ends_with('…'));

        let names: Vec<String> = (0..meta::MAX_NOTES + 10).map(|i| format!("k{i}")).collect();
        let many: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "v")).collect();
        let notes = notes_of(&png_with_text(&many, &[]));
        assert_eq!(notes.len(), meta::MAX_NOTES);
        assert_eq!(notes[0].0, "k0");
    }

    #[test]
    fn animated_pictures_carry_their_text_too() {
        let mut out = Vec::new();
        let mut enc = ::png::Encoder::new(&mut out, 2, 1);
        enc.set_color(ColorType::Rgba);
        enc.set_depth(::png::BitDepth::Eight);
        enc.set_animated(2, 0).unwrap();
        enc.add_text_chunk("Author".into(), "someone".into())
            .unwrap();
        let mut w = enc.write_header().unwrap();
        for _ in 0..2 {
            w.write_image_data(&RED.repeat(2)).unwrap();
        }
        w.write_text_chunk(&TEXtChunk::new("Late", "tail")).unwrap();
        w.finish().unwrap();
        let d = decode_any(&out).unwrap();
        assert_eq!(d.format, "APNG");
        assert_eq!(
            d.meta.notes,
            [pair("Author", "someone"), pair("Late", "tail")]
        );
    }
}
