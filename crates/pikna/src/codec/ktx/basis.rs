//! Basis Universal：KTX2 里的 ETC1S 与 UASTC（LDR 4×4），以及单独的 `.basis` 文件。
//!
//! Basis Universal（Binomial）是“可转码”的贴图格式：文件里存的不是哪一种 GPU 格式，而是一份中间表示，
//! 加载时再转成显卡认得的（BC7、ASTC、ETC2 ……）。看图不用显卡的格式，转码只做到 RGBA8 这一步：
//! * **ETC1S**（KTX2 描述符里的颜色模型 163）：ETC1 的子集，码本加 BasisLZ 熵编码，体积小、有损；
//! * **UASTC LDR 4×4**（颜色模型 166）：每块 128 位，画质高；KTX2 里可以再套 Zstandard 或 zlib。
//!
//! 转码是 `vendor/basisu` 做的（官方转码器的纯 Rust 移植，精简成只出 RGBA8，见它的 README.md）。
//! 这里管三件事：在 KTX2 里认出 Basis（`vkFormat` 为 0、描述符里写着颜色模型）并按 KTX2 的规矩
//! 处理朝向、“颜色已乘透明度”的标志与立方体、数组；把转码器要的解压回调接到我们自己的 Zstandard 与
//! zlib（限制内存）；认出 `.basis` 文件。
//!
//! 不支持的会说明：UASTC HDR、XUASTC（新版 Basis Universal 的）、`.basis` 里的 ASTC 与 HDR、
//! 引用全局码本的 `.basis`、ETC1S 视频里靠上一帧的 P 帧（只显示第一帧，那是 I 帧）。
//! 只显示最大的一级、第一张图；同一个文件里有好几张的（数组、视频）会说明。

use std::io::Read;

use basisu::{Compression, Error as BasisError, Texture};
use flate2::read::ZlibDecoder;
use pikna_raster::Bitmap;

use super::{bad, describe_extent, flip, Flip, MAX_IMAGE_BYTES};
use crate::codec::zstd::Frames;
use crate::codec::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, reason, tr, tr_fmt};
use crate::memory;

/// 描述符里的颜色模型是 Basis Universal 的：ETC1S（163）、UASTC LDR（166）、两种 HDR（167、168），
/// 以及 XUASTC 的各种块大小（169 到 182）。后几种转码器会说明暂不支持。
pub(super) fn is_model(model: Option<u8>) -> bool {
    matches!(model, Some(163 | 166..=182))
}

/// 是 `.basis` 文件：签名、版本与头长度都对。
pub(super) fn is_basis_file(data: &[u8]) -> bool {
    basisu::is_basis(data)
}

/// KTX2 的文件头与键值对里和画面有关的几项。
pub(super) struct Ktx2Layout {
    /// 颜色已经乘过透明度。
    pub premultiplied: bool,
    pub flip: Flip,
    /// 立方体贴图、纹理数组：只取第一个，并告知。
    pub cube: bool,
    pub array: bool,
}

/// 哪种容器：错误里的名字，以及格式名。
#[derive(Clone, Copy)]
enum Container {
    Ktx2,
    Basis,
}

impl Container {
    fn format(self) -> &'static str {
        match self {
            Container::Ktx2 => "KTX2",
            Container::Basis => "Basis",
        }
    }

    /// 转码器的话套上容器的名字（KTX 一族的错误一律以“KTX: ”开头）。
    fn refuse(self, why: &BasisError) -> Error {
        let why = say(why);
        match self {
            Container::Ktx2 => bad(tr_fmt!("Basis Universal：{why}", why = why)),
            Container::Basis => Error::Failed(format!("Basis: {why}")),
        }
    }
}

/// 转码器的话，按现在的界面语言说。`vendor/basisu` 不依赖 pikna、没法自己查译文，
/// 它的错误里带的是汉字原文（`&'static str`），在这里拿来当语言包的键。
/// 这些原文在语言包里都得有译文，由 `migrate.py check` 把关（见它的 `EXTERNAL_KEY_FILES`）。
fn say(error: &BasisError) -> String {
    match error {
        BasisError::Unsupported(what) => tr_fmt!("{what}，暂不支持", what = tr(what)),
        BasisError::Invalid(what) => tr(what).to_string(),
        BasisError::Inflate(why) => tr_fmt!("解压失败（{why}）", why = why),
    }
}

/// KTX2 里的 Basis Universal（`vkFormat` 为 0，描述符里的颜色模型是 [`is_model`] 认的那些）。
pub(super) fn decode_ktx2(data: &[u8], layout: Ktx2Layout) -> Result<Decoded, Error> {
    let texture = Texture::from_ktx2(data, inflate).map_err(|e| Container::Ktx2.refuse(&e))?;
    let mut notes = Vec::new();
    describe_extent(&mut notes, layout.cube, layout.array, false);
    finish(
        Container::Ktx2,
        &texture,
        layout.premultiplied,
        layout.flip,
        notes,
    )
}

/// 单独的 `.basis` 文件。里面有好几张图的是视频（只有第一帧能画）或者贴图数组。
pub(super) fn decode_file(data: &[u8]) -> Result<Decoded, Error> {
    let texture = Texture::from_basis(data).map_err(|e| Container::Basis.refuse(&e))?;
    let mut notes = Vec::new();
    if texture.layer_count() > 1 {
        notes.push(tr("文件里有好几张图（视频或贴图数组），只显示第一张"));
    }
    finish(Container::Basis, &texture, false, Flip::default(), notes)
}

/// 转出最大一级的第一张图。
fn finish(
    container: Container,
    texture: &Texture,
    premultiplied: bool,
    orientation: Flip,
    notes: Vec<&'static str>,
) -> Result<Decoded, Error> {
    let (w, h) = (texture.width() as usize, texture.height() as usize);
    check_size(w, h)?;
    let rgba = texture.rgba(0, 0, 0).map_err(|e| container.refuse(&e))?;
    let mut bitmap = if premultiplied {
        Bitmap::from_premul_rgba8(w, h, &rgba)
    } else {
        Bitmap::from_rgba8(w, h, &rgba)
    };
    drop(rgba);
    flip(&mut bitmap, orientation);
    let mut decoded = Decoded::still(container.format(), bitmap);
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    Ok(decoded)
}

/// 转码器要 UASTC 的某一级（Zstandard 或 zlib 超压缩的）解压后的开头 `want` 字节：
/// 后面是别的张、别的层，用不着，不解。
fn inflate(compression: Compression, stored: &[u8], want: usize) -> Result<Vec<u8>, String> {
    if want > MAX_IMAGE_BYTES {
        return Err(tr("图像数据过大").into());
    }
    memory::ensure(want as u64, tr("解压这张贴图"))?;
    let mut out = Vec::new();
    out.try_reserve_exact(want)
        .map_err(|_| tr("内存不足").to_string())?;
    let limit = want as u64;
    let read = match compression {
        Compression::Zstd => Frames::new(stored).take(limit).read_to_end(&mut out),
        Compression::Zlib => ZlibDecoder::new(stored).take(limit).read_to_end(&mut out),
    };
    read.map_err(|e| reason::io_error(&e))?;
    if out.len() < want {
        return Err(tr("数据比声明的短").into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
