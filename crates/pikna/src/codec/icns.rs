//! ICNS（macOS 的图标文件）：一个文件装着同一个图标的好几个尺寸，这里取最大的那一个。
//! 新式的元素（`ic07` 到 `ic14` 等）里是 PNG 或 JPEG 2000，直接交给对应的解码器；
//! 老式的 24 位元素（`is32` `il32` `ih32` `it32`，透明度另放在 `s8mk` `l8mk` `h8mk` `t8mk` 里）
//! 与 macOS 11 起的 ARGB 元素（`ic04` `ic05` `icsb`）是按通道分开存的，各通道再用 PackBits 的一个变体压缩，
//! 这里自己解。Mac OS 9 以前的调色板图标（`icl8` 之类）与单色图标（`ICN#`）不支持。
//!
//! 按不可信的数据对待：元素的长度只用来限定范围；像素数由类型对应的边长决定，不由文件说了算。

use pikna_raster::Bitmap;

#[cfg(feature = "jp2")]
use super::jp2;
use super::{png, Decoded, Error, PNG_MAGIC};
use crate::i18n::{tr, tr_fmt};

const NAME: &str = "ICNS";

/// 文件头与元素头一样长：四个字符的类型，加上 4 字节大端的长度（元素的长度含这 8 字节）。
const HEAD: usize = 8;
/// ARGB 元素的正文以这四个字符开头，后面依次是 A、R、G、B 四个通道。
const ARGB_TAG: &[u8] = b"ARGB";

pub fn is_icns(data: &[u8]) -> bool {
    data.starts_with(b"icns")
}

struct Element<'a> {
    kind: [u8; 4],
    body: &'a [u8],
}

fn be32(bytes: &[u8]) -> usize {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}

/// 文件里的元素，按先后顺序。文件头里的总长度只用来限定范围，对不上文件的实际长度就不理它；
/// 最后一个元素声称的长度超出范围的，只取到范围末尾（截断的文件能读多少读多少）；
/// 长度小于元素头的是损坏，到此为止。
fn elements(data: &[u8]) -> impl Iterator<Item = Element<'_>> {
    let declared = data.get(4..HEAD).map_or(0, be32);
    let end = if (HEAD..=data.len()).contains(&declared) {
        declared
    } else {
        data.len()
    };
    let mut at = HEAD;
    std::iter::from_fn(move || {
        let head = data.get(at..at.checked_add(HEAD)?.min(end))?;
        if head.len() < HEAD {
            return None;
        }
        let len = be32(&head[4..]);
        if len < HEAD {
            return None;
        }
        let stop = at.saturating_add(len).min(end);
        let element = Element {
            kind: [head[0], head[1], head[2], head[3]],
            body: &data[at + HEAD..stop],
        };
        at = stop;
        Some(element)
    })
}

/// 能显示的图像元素与它的边长（像素）。带 @2x 的 Retina 版本写的是实际像素，不是点数。
fn edge(kind: &[u8; 4]) -> Option<usize> {
    Some(match kind {
        b"icp4" | b"ic04" | b"is32" => 16,
        b"icsb" => 18,
        b"sb24" => 24,
        b"icp5" | b"ic05" | b"ic11" | b"il32" => 32,
        b"icsB" => 36,
        b"icp6" | b"ih32" | b"SB24" => 48,
        b"ic12" => 64,
        b"ic07" | b"it32" => 128,
        b"ic08" | b"ic13" => 256,
        b"ic09" | b"ic14" => 512,
        b"ic10" => 1024,
        _ => return None,
    })
}

/// 老式 24 位图像的透明度掩码放在哪个元素里：按边长对应。
fn mask_kind(edge: usize) -> Option<&'static [u8; 4]> {
    Some(match edge {
        16 => b"s8mk",
        32 => b"l8mk",
        48 => b"h8mk",
        128 => b"t8mk",
        _ => return None,
    })
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let all: Vec<Element<'_>> = elements(data).collect();
    let mut pictures: Vec<(usize, &Element<'_>)> = all
        .iter()
        .filter_map(|e| Some((edge(&e.kind)?, e)))
        .collect();
    if pictures.is_empty() {
        return Err(failed(tr(
            "里面没有能显示的图像（只有 Mac OS 9 以前的调色板或单色图标，或者是空的）",
        )));
    }
    // 最大的先试；一样大的，文件里靠前的先试（排序是稳定的）
    pictures.sort_by_key(|&(edge, _)| std::cmp::Reverse(edge));
    let mut skipped: Option<(usize, String)> = None;
    for (edge, element) in pictures {
        match decode_element(&all, element, edge) {
            Ok(decoded) => {
                let note = skipped.map(|(larger, why)| {
                    tr_fmt!(
                        "图标里最大的 {larger}×{larger} 没能解开（{why}），显示的是更小的一张",
                        larger = larger,
                        why = why
                    )
                });
                return Ok(Decoded {
                    format: NAME,
                    note: note.or(decoded.note),
                    ..decoded
                });
            }
            Err(e) => {
                skipped.get_or_insert_with(|| (edge, reason(&e)));
            }
        }
    }
    let (_, why) = skipped.unwrap_or_default();
    Err(failed(&why))
}

fn failed(why: &str) -> Error {
    Error::Failed(format!("{NAME}: {why}"))
}

/// 错误里给人看的那段话（不带格式名前缀，信息条里再套一层就啰嗦了）。
fn reason(error: &Error) -> String {
    let text = error.reason();
    text.strip_prefix(&format!("{NAME}: "))
        .unwrap_or(text)
        .to_owned()
}

fn truncated() -> Error {
    failed(tr("图像数据不完整"))
}

fn decode_element(
    all: &[Element<'_>],
    element: &Element<'_>,
    edge: usize,
) -> Result<Decoded, Error> {
    let body = element.body;
    // PNG 与 JPEG 2000 可以出现在新式的元素里，也可以出现在老式 24 位的元素里（`it32` 前面还有 4 个字节）
    if let Some(image) = [body, body.get(4..).unwrap_or_default()]
        .into_iter()
        .find(|b| b.starts_with(PNG_MAGIC) || is_jpeg_2000(b))
    {
        return embedded(image);
    }
    if let Some(planes) = body.strip_prefix(ARGB_TAG) {
        let [a, r, g, b] = unpack_planes::<4>(planes, edge)?;
        return Ok(Decoded::still(NAME, bitmap(edge, [&r, &g, &b], Some(&a))));
    }
    let Some(mask_kind) = mask_kind(edge).filter(|_| is_rgb(&element.kind)) else {
        return Err(failed(tr("这个元素里的图像不是认识的编码")));
    };
    // `it32` 的正文以 4 个零字节开头（别的类型没有）
    let planes = if &element.kind == b"it32" {
        body.get(4..).ok_or_else(truncated)?
    } else {
        body
    };
    let area = edge * edge;
    let [r, g, b] = if planes.len() == area * 3 {
        // 没压缩的：R、G、B 三个平面依次排着
        let (r, rest) = planes.split_at(area);
        let (g, b) = rest.split_at(area);
        [r.to_vec(), g.to_vec(), b.to_vec()]
    } else {
        unpack_planes::<3>(planes, edge)?
    };
    // 透明度在另一个元素里，没有就是不透明；掩码不够长的也不用
    let mask = all
        .iter()
        .find(|e| &e.kind == mask_kind)
        .map(|e| e.body)
        .filter(|m| m.len() >= area)
        .map(|m| &m[..area]);
    Ok(Decoded::still(NAME, bitmap(edge, [&r, &g, &b], mask)))
}

fn is_rgb(kind: &[u8; 4]) -> bool {
    matches!(
        kind,
        b"is32" | b"il32" | b"ih32" | b"it32" | b"icp4" | b"icp5" | b"icp6"
    )
}

/// JP2 容器的签名盒子：图标里的 JPEG 2000 都带容器。认得它，缺解码器时才说得出原因。
fn is_jpeg_2000(data: &[u8]) -> bool {
    data.starts_with(&[
        0, 0, 0, 0x0C, b'j', b'P', b' ', b' ', 0x0D, 0x0A, 0x87, 0x0A,
    ])
}

fn embedded(image: &[u8]) -> Result<Decoded, Error> {
    if image.starts_with(PNG_MAGIC) {
        png::decode(image)
    } else {
        jpeg_2000(image)
    }
}

#[cfg(feature = "jp2")]
fn jpeg_2000(image: &[u8]) -> Result<Decoded, Error> {
    jp2::decode(image)
}

#[cfg(not(feature = "jp2"))]
fn jpeg_2000(_image: &[u8]) -> Result<Decoded, Error> {
    Err(failed(tr(
        "这张图是 JPEG 2000 编码的，这个版本没有带 JPEG 2000 解码器",
    )))
}

/// 苹果的 PackBits 变体：控制字节小于 0x80，后面跟 n+1 个原样的字节；不小于 0x80，后面跟一个字节，
/// 重复 n−0x80+3 次。从 `src` 的前面消耗，解满 `count` 个字节为止；行程冲过了头，多出来的丢掉。
fn unpack(src: &mut &[u8], count: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let (&control, rest) = src.split_first().ok_or_else(truncated)?;
        *src = rest;
        if control < 0x80 {
            let n = usize::from(control) + 1;
            let run = src.get(..n).ok_or_else(truncated)?;
            out.extend_from_slice(run);
            *src = &src[n..];
        } else {
            let n = usize::from(control) - 0x80 + 3;
            let (&byte, rest) = src.split_first().ok_or_else(truncated)?;
            *src = rest;
            out.resize(out.len() + n, byte);
        }
    }
    out.truncate(count);
    Ok(out)
}

/// 依次解出 `N` 个边长为 `edge` 的方形通道。
fn unpack_planes<const N: usize>(mut src: &[u8], edge: usize) -> Result<[Vec<u8>; N], Error> {
    let mut planes = Vec::with_capacity(N);
    for _ in 0..N {
        planes.push(unpack(&mut src, edge * edge)?);
    }
    planes.try_into().map_err(|_| truncated())
}

/// 三个颜色通道加上透明度（没有就是不透明），拼成预乘的位图。
fn bitmap(edge: usize, [r, g, b]: [&[u8]; 3], alpha: Option<&[u8]>) -> Bitmap {
    let mut rgba = Vec::with_capacity(edge * edge * 4);
    for i in 0..edge * edge {
        rgba.extend([r[i], g[i], b[i], alpha.map_or(255, |a| a[i])]);
    }
    Bitmap::from_rgba8(edge, edge, &rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 不涉及文件结构的小零件：压缩一段数据（与规范里的伪代码同一个思路，测试用来造数据）。
    fn pack(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let run = data[i..]
                .iter()
                .take(130)
                .take_while(|&&b| b == data[i])
                .count();
            if run >= 3 {
                out.extend([0x80 + (run - 3) as u8, data[i]]);
                i += run;
                continue;
            }
            let mut n = 1;
            while n < 128 && i + n < data.len() {
                let j = i + n;
                if j + 2 < data.len() && data[j] == data[j + 1] && data[j] == data[j + 2] {
                    break;
                }
                n += 1;
            }
            out.push((n - 1) as u8);
            out.extend(&data[i..i + n]);
            i += n;
        }
        out
    }

    fn element(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [
            kind.as_slice(),
            &(body.len() as u32 + 8).to_be_bytes(),
            body,
        ]
        .concat()
    }

    fn file(elements: &[Vec<u8>]) -> Vec<u8> {
        let body = elements.concat();
        [
            b"icns".as_slice(),
            &(body.len() as u32 + 8).to_be_bytes(),
            &body,
        ]
        .concat()
    }

    /// 单色的 `edge`×`edge` 图像，三个通道各压一段，依次排开。
    fn rgb_body(edge: usize, [r, g, b]: [u8; 3]) -> Vec<u8> {
        [r, g, b]
            .iter()
            .flat_map(|&v| pack(&vec![v; edge * edge]))
            .collect()
    }

    fn argb_body(edge: usize, [a, r, g, b]: [u8; 4]) -> Vec<u8> {
        let planes = [a, r, g, b]
            .iter()
            .flat_map(|&v| pack(&vec![v; edge * edge]))
            .collect::<Vec<_>>();
        [ARGB_TAG, &planes].concat()
    }

    fn pixels(decoded: Decoded) -> Bitmap {
        assert_eq!(decoded.frames.len(), 1);
        decoded.frames.into_iter().next().unwrap().bmp
    }

    fn reason_of(result: Result<Decoded, Error>) -> String {
        match result {
            Ok(_) => panic!("本该失败"),
            Err(error) => reason(&error),
        }
    }

    #[test]
    fn the_documented_pack_bits_example() {
        let packed = [0x02, 0x01, 0x02, 0x02, 0x80, 0x03, 0x81, 0x04, 0x82, 0x05];
        let plain = [1, 2, 2, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 5];
        assert_eq!(unpack(&mut &packed[..], plain.len()).unwrap(), plain);
        assert_eq!(pack(&plain), packed);
    }

    #[test]
    fn unpacking_stops_at_the_count_and_leaves_the_rest() {
        let mut src = &[0x80, 9, 0x00, 5][..];
        assert_eq!(unpack(&mut src, 3).unwrap(), [9, 9, 9]);
        assert_eq!(src, [0x00, 5]);
        // 行程冲过了头：多的丢掉
        assert_eq!(unpack(&mut &[0x82, 7][..], 3).unwrap(), [7, 7, 7]);
    }

    #[test]
    fn short_streams_are_errors() {
        assert!(unpack(&mut &[][..], 1).is_err());
        assert!(unpack(&mut &[0x05, 1, 2][..], 6).is_err());
        assert!(unpack(&mut &[0x81][..], 4).is_err());
        assert!(unpack(&mut &[0x00, 1][..], 2).is_err());
    }

    #[test]
    fn long_runs_and_literals_survive_a_round_trip() {
        let mixed: Vec<u8> = (0..1000u32)
            .map(|i| {
                if i % 300 < 200 {
                    7
                } else {
                    (i * 31 % 251) as u8
                }
            })
            .collect();
        assert_eq!(unpack(&mut &pack(&mixed)[..], mixed.len()).unwrap(), mixed);
    }

    #[test]
    fn the_documented_argb_example_is_opaque_blue() {
        // 来自格式说明的示例：16×16，四个通道依次是 A=FF、R=00、G=00、B=FF
        let body = [
            b"ARGB".as_slice(),
            &[0xFF, 0xFF, 0xFB, 0xFF, 0xFF, 0x00, 0xFB, 0x00],
            &[0xFF, 0x00, 0xFB, 0x00, 0xFF, 0xFF, 0xFB, 0xFF],
        ]
        .concat();
        for tail in [&[][..], &[0x00][..]] {
            let data = file(&[element(b"ic04", &[&body[..], tail].concat())]);
            let d = decode(&data).unwrap();
            assert_eq!(d.format, "ICNS");
            let b = pixels(d);
            assert_eq!((b.w, b.h), (16, 16));
            assert!(b.opaque);
            assert!(b.px.iter().all(|&p| p == 0xFF00_00FF));
        }
    }

    #[test]
    fn argb_keeps_each_channel_where_it_belongs() {
        // 半透明的红：预乘后 R = 255×64/255
        let data = file(&[element(b"ic05", &argb_body(32, [64, 255, 0, 0]))]);
        let b = pixels(decode(&data).unwrap());
        assert_eq!((b.w, b.h), (32, 32));
        assert!(!b.opaque);
        assert!(b.px.iter().all(|&p| p == 0x4040_0000));
    }

    #[test]
    fn old_style_rgb_takes_its_transparency_from_the_mask_element() {
        let rgb = element(b"is32", &rgb_body(16, [255, 0, 0]));
        let mask = element(b"s8mk", &[0x40; 256]);
        let b = pixels(decode(&file(&[rgb.clone(), mask])).unwrap());
        assert!(b.px.iter().all(|&p| p == 0x4040_0000));
        // 掩码在前在后都一样
        let mask = element(b"s8mk", &[0x40; 256]);
        let b = pixels(decode(&file(&[mask, rgb.clone()])).unwrap());
        assert!(b.px.iter().all(|&p| p == 0x4040_0000));
        // 没有掩码，或者掩码不够长：不透明
        let b = pixels(decode(&file(std::slice::from_ref(&rgb))).unwrap());
        assert!(b.opaque && b.px.iter().all(|&p| p == 0xFFFF_0000));
        let short = element(b"s8mk", &[0x40; 100]);
        let b = pixels(decode(&file(&[rgb, short])).unwrap());
        assert!(b.opaque);
    }

    #[test]
    fn the_128_pixel_element_has_four_bytes_in_front_and_raw_planes_are_accepted() {
        let body = [&[0u8; 4][..], &rgb_body(128, [0, 255, 0])].concat();
        let b = pixels(decode(&file(&[element(b"it32", &body)])).unwrap());
        assert_eq!((b.w, b.h), (128, 128));
        assert!(b.px.iter().all(|&p| p == 0xFF00_FF00));
        // 没压缩的老文件：R、G、B 三个平面直接排着
        let raw: Vec<u8> = [1u8, 2, 3].iter().flat_map(|&v| vec![v; 256]).collect();
        let b = pixels(decode(&file(&[element(b"is32", &raw)])).unwrap());
        assert!(b.px.iter().all(|&p| p == 0xFF01_0203));
    }

    #[test]
    fn the_largest_picture_wins_whatever_the_order() {
        let small = element(b"is32", &rgb_body(16, [255, 0, 0]));
        let argb = element(b"ic04", &argb_body(16, [255, 0, 255, 0]));
        let big = element(b"il32", &rgb_body(32, [0, 0, 255]));
        for order in [
            [small.clone(), argb.clone(), big.clone()],
            [big.clone(), small.clone(), argb.clone()],
            [argb.clone(), big.clone(), small.clone()],
        ] {
            let b = pixels(decode(&file(&order)).unwrap());
            assert_eq!((b.w, b.h), (32, 32));
            assert_eq!(b.px[0], 0xFF00_00FF);
        }
        // 一样大的取文件里靠前的
        let b = pixels(decode(&file(&[small, argb])).unwrap());
        assert_eq!(b.px[0], 0xFFFF_0000);
    }

    #[test]
    fn an_unreadable_largest_picture_falls_back_to_a_smaller_one_and_says_so() {
        let broken = element(b"ic05", b"ARGB\x05\x01\x02"); // 32×32，数据远远不够
        let fine = element(b"is32", &rgb_body(16, [9, 9, 9]));
        let d = decode(&file(&[broken, fine])).unwrap();
        let note = d.note.clone().expect("要说明");
        assert!(
            note.contains("32×32") && note.contains("没能解开"),
            "{note}"
        );
        let b = pixels(d);
        assert_eq!((b.w, b.h), (16, 16));
    }

    #[test]
    fn nothing_to_show_says_why() {
        for body in [
            vec![],
            vec![element(b"TOC ", &[]), element(b"icnV", &[0; 4])],
            // Mac OS 9 以前的单色与调色板图标不支持
            vec![element(b"ICN#", &[0; 256]), element(b"icl8", &[0; 1024])],
        ] {
            let why = reason_of(decode(&file(&body)));
            assert!(why.contains("没有能显示的图像"), "{why}");
        }
    }

    #[test]
    fn an_element_that_is_not_an_image_in_a_known_encoding_is_an_error() {
        // 24 位元素的数据既没压缩也没用对长度：解到一半没了
        let why = reason_of(decode(&file(&[element(b"is32", &[1, 2, 3])])));
        assert!(why.contains("不完整"), "{why}");
        let why = reason_of(decode(&file(&[element(b"ic08", b"not an image at all")])));
        assert!(why.contains("不是认识的编码"), "{why}");
    }

    #[test]
    fn lengths_only_limit_the_reading() {
        let good = file(&[element(b"is32", &rgb_body(16, [1, 2, 3]))]);
        // 总长度写大了、写成零、写小到连元素头都装不下：以文件实际长度为准或判为没有图像，都不出事
        for declared in [u32::MAX, 0, 8, 12, good.len() as u32 + 100] {
            let mut data = good.clone();
            data[4..8].copy_from_slice(&declared.to_be_bytes());
            let result = decode(&data);
            if declared == 8 || declared == 12 {
                assert!(result.is_err());
            } else {
                assert!(result.is_ok(), "{declared}");
            }
        }
        // 元素声称比文件还长：只取到文件末尾，数据不够就是普通的解码错误
        let mut cut = good.clone();
        cut.truncate(cut.len() - 5);
        assert!(decode(&cut).is_err());
        // 元素长度小于元素头：到此为止
        let mut bad = good;
        bad[12..16].copy_from_slice(&3u32.to_be_bytes());
        assert!(decode(&bad).is_err());
    }

    #[test]
    fn every_truncation_is_an_error_or_a_picture_never_a_panic() {
        for fixture in [
            &include_bytes!("../../tests/fixtures/quad.icns")[..],
            &include_bytes!("../../tests/fixtures/quad-rle.icns")[..],
            &include_bytes!("../../tests/fixtures/quad-argb.icns")[..],
        ] {
            for n in 0..fixture.len() {
                let _ = decode(&fixture[..n]);
            }
        }
    }

    #[test]
    fn png_data_in_an_old_style_element_is_recognised() {
        let fixture = include_bytes!("../../tests/fixtures/quad.icns");
        let png = elements(fixture)
            .find(|e| &e.kind == b"ic12")
            .expect("夹具里有 ic12")
            .body;
        for (kind, prefix) in [(b"is32", &[][..]), (b"it32", &[0u8; 4][..])] {
            let body = [prefix, png].concat();
            let b = pixels(decode(&file(&[element(kind, &body)])).unwrap());
            assert_eq!((b.w, b.h), (64, 64));
        }
    }

    #[test]
    fn jpeg_2000_that_cannot_be_read_is_reported_not_skipped() {
        let mut body = vec![
            0, 0, 0, 0x0C, b'j', b'P', b' ', b' ', 0x0D, 0x0A, 0x87, 0x0A,
        ];
        body.extend([0xAB; 40]);
        let why = reason_of(decode(&file(&[element(b"ic08", &body)])));
        assert!(!why.is_empty());
        #[cfg(not(feature = "jp2"))]
        assert!(why.contains("JPEG 2000"), "{why}");
    }

    #[test]
    fn the_sniffer_wants_the_magic_not_the_extension() {
        assert!(is_icns(b"icns\0\0\0\x08"));
        assert!(!is_icns(b"icn"));
        assert!(!is_icns(b"\x89PNG"));
    }
}
