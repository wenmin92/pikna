//! The two container front-ends (KTX2 and `.basis`) and the RGBA8 transcode
//! entry point.
//!
//! This replaces the upstream crate's `api.rs`, `ktx2.rs`, `basis.rs`,
//! `transcoder.rs` and `dispatch.rs`. The container rules (what the reference
//! transcoder accepts, where the slices live) are the same; what differs is that
//! every offset and length read from the file goes through checked arithmetic
//! and bounds-checked slicing, so a damaged file yields an [`Error`] instead of
//! a panic, and that only ETC1S and UASTC LDR to RGBA8 are implemented.

use std::borrow::Cow;
use std::fmt;

use crate::basislz::etc1s::Etc1sTranscoder;
use crate::uastc::unpack::unpack_uastc;

/// How a KTX2 level is supercompressed (a UASTC level may be; ETC1S has its own
/// entropy coding instead).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    /// Zstandard.
    Zstd,
    /// A zlib stream. The reference transcoder refuses these (KTX-Software
    /// inflates them itself before transcoding); the KTX2 specification allows
    /// them for UASTC, so they are accepted here.
    Zlib,
}

/// Inflate the start of a supercompressed stream: the arguments are the
/// compression, the compressed data, and how many bytes of the decompressed
/// stream are wanted. The result must be exactly that long (a stream that ends
/// sooner, or is damaged, is an `Err` carrying a short explanation).
///
/// The crate has no decompressors of its own, so the caller supplies them.
pub type Inflate = fn(Compression, &[u8], usize) -> Result<Vec<u8>, String>;

/// Which Basis Universal codec a texture carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// ETC1S: small codebooks plus BasisLZ entropy-coded block indices.
    Etc1s,
    /// UASTC LDR 4x4: 128 bits per 4x4 block.
    Uastc,
}

/// Why a texture could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A valid Basis Universal file that uses something this trimmed copy does
    /// not implement (HDR, XUASTC, video, a global codebook, ...).
    Unsupported(&'static str),
    /// Not a Basis Universal texture, or damaged.
    Invalid(&'static str),
    /// The caller's [`Inflate`] failed.
    Inflate(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(what) => write!(f, "{what}，暂不支持"),
            Error::Invalid(what) => f.write_str(what),
            Error::Inflate(why) => write!(f, "解压失败（{why}）"),
        }
    }
}

impl std::error::Error for Error {}

const TRUNCATED: Error = Error::Invalid("文件被截断");
const DAMAGED: Error = Error::Invalid("数据损坏");

// ---------------------------------------------------------------------------
// byte helpers

fn le_u16(d: &[u8], at: usize) -> Option<u32> {
    let b: [u8; 2] = d.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_le_bytes(b) as u32)
}

fn le_u24(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(3)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}

fn le_u32(d: &[u8], at: usize) -> Option<u32> {
    let b: [u8; 4] = d.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn le_u64(d: &[u8], at: usize) -> Option<u64> {
    let b: [u8; 8] = d.get(at..at.checked_add(8)?)?.try_into().ok()?;
    Some(u64::from_le_bytes(b))
}

/// `data[offset .. offset + length]`, or `None` if it does not fit.
fn bytes_at(data: &[u8], offset: u64, length: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(length).ok()?)?;
    data.get(start..end)
}

/// A zeroed buffer for a `w`×`h` RGBA8 image; fails instead of aborting when
/// the size is absurd or the memory is not there.
fn rgba_buffer(w: u32, h: u32) -> Result<Vec<u8>, Error> {
    let len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(Error::Invalid("图像尺寸过大"))?;
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| Error::Invalid("内存不足，放不下解码后的图像"))?;
    out.resize(len, 0);
    Ok(out)
}

// ---------------------------------------------------------------------------
// KTX2

const KTX2_MAGIC: [u8; 12] = [
    0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
];
/// The fixed part of the file header; the level index follows it.
const KTX2_HEADER: usize = 80;
/// One level-index entry: offset, length, uncompressed length (64 bits each).
const KTX2_LEVEL_ENTRY: usize = 24;
/// Mip chains are capped at 16 levels (the reference transcoder's limit).
const KTX2_MAX_LEVELS: u32 = 16;

/// Data Format Descriptor colour models (`khr_df_model_e` and the Basis ones).
const MODEL_ETC1S: u32 = 163;
const MODEL_UASTC: u32 = 166;
const MODEL_UASTC_HDR_4X4: u32 = 167;
const MODEL_UASTC_HDR_6X6_INTERMEDIATE: u32 = 168;
/// XUASTC LDR has one model per ASTC block size (4x4 to 12x12: fourteen).
const MODEL_XUASTC_LDR_FIRST: u32 = 169;
const MODEL_XUASTC_LDR_LAST: u32 = 182;

const SCHEME_BASISLZ: u32 = 1;
const SCHEME_ZSTD: u32 = 2;
const SCHEME_ZLIB: u32 = 3;

/// The only two transfer functions the reference transcoder accepts.
const TRANSFER_LINEAR: u32 = 1;
const TRANSFER_SRGB: u32 = 2;

/// UASTC channel ids that carry alpha: RGBA and RRRG (luma + alpha).
const CHANNEL_RGBA: u32 = 3;
const CHANNEL_RRRG: u32 = 5;

/// An ETC1S image descriptor flag marking a predicted video frame.
const IMAGE_IS_P_FRAME: u32 = 2;

/// One level-index entry.
#[derive(Clone, Copy, Debug)]
struct Level {
    offset: u64,
    length: u64,
    uncompressed_length: u64,
}

/// One ETC1S image's slices: offsets are relative to the start of its level.
#[derive(Clone, Copy, Debug)]
struct ImageDesc {
    flags: u32,
    rgb_offset: u32,
    rgb_length: u32,
    alpha_offset: u32,
    alpha_length: u32,
}

// ---------------------------------------------------------------------------
// .basis

/// `.basis` signature `sB`, then the version and header size the reference
/// transcoder accepts.
const BASIS_SIGNATURE: u16 = 0x4273;
const BASIS_VERSION: u16 = 0x13;
const BASIS_HEADER: usize = 77;
const BASIS_SLICE_DESC: usize = 23;

/// `basis_tex_format`: 0 is ETC1S, 1 is UASTC LDR 4x4; the rest (HDR,
/// XUASTC, raw ASTC) are not implemented here.
const BASIS_FORMAT_ETC1S: u8 = 0;
const BASIS_FORMAT_UASTC: u8 = 1;
const BASIS_FORMAT_LAST_KNOWN: u8 = 32;

const BASIS_FLAG_HAS_ALPHA_SLICES: u32 = 4;
const BASIS_FLAG_GLOBAL_CODEBOOK: u32 = 8;
const BASIS_SLICE_HAS_ALPHA: u8 = 1;
const BASIS_SLICE_IS_IFRAME: u8 = 2;
const BASIS_TYPE_VIDEO_FRAMES: u8 = 3;

/// One `basis_slice_desc`.
#[derive(Clone, Copy, Debug)]
struct Slice {
    image: u32,
    level: u32,
    flags: u8,
    width: u32,
    height: u32,
    blocks_x: u32,
    blocks_y: u32,
    offset: u32,
    size: u32,
}

/// Whether `data` starts like a `.basis` file: signature, version and header size.
pub fn is_basis(data: &[u8]) -> bool {
    data.len() > BASIS_HEADER
        && le_u16(data, 0) == Some(BASIS_SIGNATURE as u32)
        && le_u16(data, 2) == Some(BASIS_VERSION as u32)
        && le_u16(data, 4) == Some(BASIS_HEADER as u32)
}

// ---------------------------------------------------------------------------
// the texture

enum Layout {
    Ktx2 {
        levels: Vec<Level>,
        scheme: u32,
        images: Vec<ImageDesc>,
        inflate: Inflate,
    },
    Basis {
        slices: Vec<Slice>,
        video: bool,
    },
}

/// A parsed Basis Universal texture, ready to be transcoded to RGBA8.
pub struct Texture<'a> {
    data: &'a [u8],
    codec: Codec,
    width: u32,
    height: u32,
    has_alpha: bool,
    levels: u32,
    /// Images along the array axis (at least 1).
    layers: u32,
    faces: u32,
    layout: Layout,
    etc1s: Option<Etc1sTranscoder>,
}

impl<'a> Texture<'a> {
    /// Parse a KTX2 file whose pixel format is "undefined" (`vkFormat` 0) and
    /// whose colour model is ETC1S or UASTC LDR. `inflate` is only called for
    /// UASTC levels that are supercompressed (Zstandard or zlib).
    pub fn from_ktx2(data: &'a [u8], inflate: Inflate) -> Result<Self, Error> {
        if data.len() < KTX2_HEADER || data[..12] != KTX2_MAGIC {
            return Err(Error::Invalid("不是 KTX2 文件"));
        }
        let word = |at: usize| le_u32(data, at).ok_or(TRUNCATED);

        if word(12)? != 0 {
            return Err(Error::Invalid(
                "像素格式不是“未定义”，不是 Basis Universal 贴图",
            ));
        }
        if word(16)? != 1 {
            return Err(Error::Invalid("typeSize 应为 1"));
        }
        let (width, height, depth) = (word(20)?, word(24)?, word(28)?);
        let (layer_count, face_count, level_count) = (word(32)?, word(36)?, word(40)?);
        let scheme = word(44)?;
        if width < 1 || height < 1 || depth > 0 {
            return Err(Error::Invalid("只认二维贴图"));
        }
        if face_count != 1 && face_count != 6 {
            return Err(Error::Invalid("面数应为 1 或 6"));
        }
        if face_count == 6 && width != height {
            return Err(Error::Invalid("立方体贴图的面应是正方形"));
        }
        if !(1..=KTX2_MAX_LEVELS).contains(&level_count) {
            return Err(Error::Invalid("mipmap 级数不对"));
        }
        match scheme {
            0..=SCHEME_ZLIB => {}
            // the schemes newer Basis Universal versions give XUASTC and UASTC HDR 6x6
            4..=6 => {
                return Err(Error::Unsupported("XUASTC 与 UASTC HDR 6x6 贴图"));
            }
            _ => return Err(Error::Invalid("不认识的超压缩方式")),
        }

        let (dfd_offset, dfd_length) = (word(48)?, word(52)?);
        let (kvd_offset, kvd_length) = (word(56)?, word(60)?);
        let sgd_offset = le_u64(data, 64).ok_or(TRUNCATED)?;
        let sgd_length = le_u64(data, 72).ok_or(TRUNCATED)?;

        // The Data Format Descriptor names the codec; only the two sizes the
        // encoder writes are accepted (one sample, or two for ETC1S with alpha).
        if dfd_length != 44 && dfd_length != 60 {
            return Err(Error::Invalid("数据格式描述符的长度不对"));
        }
        let dfd = bytes_at(data, dfd_offset.into(), dfd_length.into()).ok_or(TRUNCATED)?;
        let dfd_bits = le_u32(dfd, 12).ok_or(TRUNCATED)?;
        let model = dfd_bits & 255;
        let transfer = (dfd_bits >> 16) & 255;
        let channel0 = (le_u32(dfd, 28).ok_or(TRUNCATED)? >> 24) & 15;
        if transfer != TRANSFER_LINEAR && transfer != TRANSFER_SRGB {
            return Err(Error::Invalid("传递函数不是线性或 sRGB"));
        }
        let (codec, has_alpha) = match model {
            MODEL_ETC1S => (Codec::Etc1s, dfd_length == 60),
            MODEL_UASTC => (
                Codec::Uastc,
                channel0 == CHANNEL_RGBA || channel0 == CHANNEL_RRRG,
            ),
            MODEL_UASTC_HDR_4X4 => return Err(Error::Unsupported("UASTC HDR 4x4 贴图")),
            MODEL_UASTC_HDR_6X6_INTERMEDIATE => {
                return Err(Error::Unsupported("UASTC HDR 6x6 贴图"))
            }
            MODEL_XUASTC_LDR_FIRST..=MODEL_XUASTC_LDR_LAST => {
                return Err(Error::Unsupported("XUASTC 贴图"))
            }
            _ => return Err(Error::Invalid("不认识的颜色模型")),
        };
        // ETC1S is always BasisLZ; UASTC is stored raw or supercompressed.
        match (codec, scheme) {
            (Codec::Etc1s, SCHEME_BASISLZ) | (Codec::Uastc, 0 | SCHEME_ZSTD | SCHEME_ZLIB) => {}
            _ => return Err(Error::Invalid("超压缩方式与压缩格式对不上")),
        }

        // The level index: one entry per level, smallest data last.
        let index_end = KTX2_HEADER + level_count as usize * KTX2_LEVEL_ENTRY;
        if data.len() < index_end {
            return Err(TRUNCATED);
        }
        let mut levels = Vec::with_capacity(level_count as usize);
        for i in 0..level_count as usize {
            let at = KTX2_HEADER + i * KTX2_LEVEL_ENTRY;
            let level = Level {
                offset: le_u64(data, at).ok_or(TRUNCATED)?,
                length: le_u64(data, at + 8).ok_or(TRUNCATED)?,
                uncompressed_length: le_u64(data, at + 16).ok_or(TRUNCATED)?,
            };
            if (scheme == SCHEME_ZSTD || scheme == SCHEME_ZLIB) && level.uncompressed_length == 0 {
                return Err(Error::Invalid("超压缩的一级没有写解压后的长度"));
            }
            levels.push(level);
        }

        let layers = layer_count.max(1);
        let mut images = Vec::new();
        let mut etc1s = None;
        if codec == Codec::Etc1s {
            let sgd = bytes_at(data, sgd_offset, sgd_length).ok_or(TRUNCATED)?;
            // BasisLZ global data: a 20-byte header (endpoint and selector
            // counts, then the byte lengths of the endpoint codebook, selector
            // codebook and tables), one 20-byte descriptor per image, then the
            // three payloads in that order.
            if sgd.len() < 20 {
                return Err(Error::Invalid("BasisLZ 的全局数据太短"));
            }
            let (endpoint_count, selector_count) = (
                le_u16(sgd, 0).ok_or(TRUNCATED)?,
                le_u16(sgd, 2).ok_or(TRUNCATED)?,
            );
            let (endpoints_len, selectors_len, tables_len) = (
                le_u32(sgd, 4).ok_or(TRUNCATED)? as usize,
                le_u32(sgd, 8).ok_or(TRUNCATED)? as usize,
                le_u32(sgd, 12).ok_or(TRUNCATED)? as usize,
            );
            let image_count = u64::from(level_count) * u64::from(layers) * u64::from(face_count);
            let descs_end = image_count
                .checked_mul(20)
                .and_then(|n| n.checked_add(20))
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&n| n <= sgd.len())
                .ok_or(Error::Invalid("BasisLZ 的图像描述装不下"))?;
            let endpoints_end = descs_end.checked_add(endpoints_len).ok_or(TRUNCATED)?;
            let selectors_end = endpoints_end.checked_add(selectors_len).ok_or(TRUNCATED)?;
            let tables_end = selectors_end.checked_add(tables_len).ok_or(TRUNCATED)?;
            if tables_end > sgd.len() {
                return Err(TRUNCATED);
            }
            images.reserve(image_count as usize);
            for i in 0..image_count as usize {
                let at = 20 + 20 * i;
                images.push(ImageDesc {
                    flags: le_u32(sgd, at).ok_or(TRUNCATED)?,
                    rgb_offset: le_u32(sgd, at + 4).ok_or(TRUNCATED)?,
                    rgb_length: le_u32(sgd, at + 8).ok_or(TRUNCATED)?,
                    alpha_offset: le_u32(sgd, at + 12).ok_or(TRUNCATED)?,
                    alpha_length: le_u32(sgd, at + 16).ok_or(TRUNCATED)?,
                });
            }
            let mut transcoder = Etc1sTranscoder::new();
            if !transcoder.decode_palettes(
                endpoint_count,
                &sgd[descs_end..endpoints_end],
                selector_count,
                &sgd[endpoints_end..selectors_end],
            ) || !transcoder.decode_tables(&sgd[selectors_end..tables_end])
            {
                return Err(Error::Invalid("ETC1S 的码本损坏"));
            }
            etc1s = Some(transcoder);
        }
        // The key/value block is not read: pikna reads the orientation itself,
        // and an animation marker (`KTXanimData`) does not matter for the first
        // frame, which is always a stand-alone image.
        let _ = (kvd_offset, kvd_length);

        Ok(Texture {
            data,
            codec,
            width,
            height,
            has_alpha,
            levels: level_count,
            layers,
            faces: face_count,
            layout: Layout::Ktx2 {
                levels,
                scheme,
                images,
                inflate,
            },
            etc1s,
        })
    }

    /// Parse a self-contained `.basis` file (one with its own codebooks).
    pub fn from_basis(data: &'a [u8]) -> Result<Self, Error> {
        if !is_basis(data) {
            return Err(Error::Invalid("不是 .basis 文件"));
        }
        let data_size = le_u32(data, 8).ok_or(TRUNCATED)? as usize;
        if data.len() < BASIS_HEADER.saturating_add(data_size) {
            return Err(TRUNCATED);
        }
        let total_slices = le_u24(data, 14).ok_or(TRUNCATED)?;
        let total_images = le_u24(data, 17).ok_or(TRUNCATED)?;
        if total_slices == 0 || total_images == 0 {
            return Err(Error::Invalid("没有图像"));
        }
        let tex_format = *data.get(20).ok_or(TRUNCATED)?;
        let flags = le_u16(data, 21).ok_or(TRUNCATED)?;
        let tex_type = *data.get(23).ok_or(TRUNCATED)?;

        let codec = match tex_format {
            BASIS_FORMAT_ETC1S => Codec::Etc1s,
            BASIS_FORMAT_UASTC => Codec::Uastc,
            2..=BASIS_FORMAT_LAST_KNOWN => {
                return Err(Error::Unsupported("HDR、XUASTC 或 ASTC 的 .basis 文件"))
            }
            _ => return Err(Error::Invalid("不认识的 .basis 像素格式")),
        };
        if codec == Codec::Etc1s && flags & BASIS_FLAG_GLOBAL_CODEBOOK != 0 {
            return Err(Error::Unsupported("引用全局码本的 .basis 文件"));
        }

        // The slice descriptors, each with its data at an absolute file offset.
        let descs_offset = le_u32(data, 65).ok_or(TRUNCATED)? as usize;
        let descs_len = BASIS_SLICE_DESC
            .checked_mul(total_slices as usize)
            .ok_or(TRUNCATED)?;
        let descs = data
            .get(descs_offset..descs_offset.checked_add(descs_len).ok_or(TRUNCATED)?)
            .ok_or(TRUNCATED)?;
        let mut slices = Vec::with_capacity(total_slices as usize);
        for desc in descs.chunks_exact(BASIS_SLICE_DESC) {
            let slice = Slice {
                image: le_u24(desc, 0).ok_or(TRUNCATED)?,
                level: desc[3] as u32,
                flags: desc[4],
                width: le_u16(desc, 5).ok_or(TRUNCATED)?,
                height: le_u16(desc, 7).ok_or(TRUNCATED)?,
                blocks_x: le_u16(desc, 9).ok_or(TRUNCATED)?,
                blocks_y: le_u16(desc, 11).ok_or(TRUNCATED)?,
                offset: le_u32(desc, 13).ok_or(TRUNCATED)?,
                size: le_u32(desc, 17).ok_or(TRUNCATED)?,
            };
            // The block counts must be the ones the pixel size implies; every
            // transcode below relies on it.
            if slice.width == 0
                || slice.height == 0
                || slice.blocks_x != slice.width.div_ceil(4)
                || slice.blocks_y != slice.height.div_ceil(4)
            {
                return Err(Error::Invalid("图像描述里的尺寸对不上"));
            }
            slices.push(slice);
        }

        let has_alpha = match codec {
            Codec::Etc1s => flags & BASIS_FLAG_HAS_ALPHA_SLICES != 0,
            Codec::Uastc => slices.iter().any(|s| s.flags & BASIS_SLICE_HAS_ALPHA != 0),
        };
        let video = tex_type == BASIS_TYPE_VIDEO_FRAMES
            || slices.iter().any(|s| s.flags & BASIS_SLICE_IS_IFRAME != 0);

        // Size and level count come from image 0.
        let base = slices
            .iter()
            .find(|s| s.image == 0 && s.level == 0)
            .ok_or(Error::Invalid("没有第一张图"))?;
        let (width, height) = (base.width, base.height);
        let levels = image_levels(&slices, 0);

        let etc1s = if codec == Codec::Etc1s {
            let endpoint_count = le_u16(data, 39).ok_or(TRUNCATED)?;
            let endpoints = file_range(
                data,
                le_u32(data, 41).ok_or(TRUNCATED)?,
                le_u24(data, 45).ok_or(TRUNCATED)?,
            )?;
            let selector_count = le_u16(data, 48).ok_or(TRUNCATED)?;
            let selectors = file_range(
                data,
                le_u32(data, 50).ok_or(TRUNCATED)?,
                le_u24(data, 54).ok_or(TRUNCATED)?,
            )?;
            let tables = file_range(
                data,
                le_u32(data, 57).ok_or(TRUNCATED)?,
                le_u32(data, 61).ok_or(TRUNCATED)?,
            )?;
            let mut transcoder = Etc1sTranscoder::new();
            if !transcoder.decode_palettes(endpoint_count, endpoints, selector_count, selectors)
                || !transcoder.decode_tables(tables)
            {
                return Err(Error::Invalid("ETC1S 的码本损坏"));
            }
            Some(transcoder)
        } else {
            None
        };

        Ok(Texture {
            data,
            codec,
            width,
            height,
            has_alpha,
            levels,
            layers: total_images,
            faces: 1,
            layout: Layout::Basis { slices, video },
            etc1s,
        })
    }

    /// The codec the texture carries.
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Whether the texture has an alpha channel.
    pub fn has_alpha(&self) -> bool {
        self.has_alpha
    }

    /// Width of the largest level, in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height of the largest level, in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Number of mipmap levels.
    pub fn level_count(&self) -> u32 {
        self.levels
    }

    /// Images along the array axis (at least 1; the image count of a `.basis`).
    pub fn layer_count(&self) -> u32 {
        self.layers
    }

    /// 6 for a cube map, otherwise 1.
    pub fn face_count(&self) -> u32 {
        self.faces
    }

    /// Size in pixels of a mipmap level (of image 0, for `.basis`).
    pub fn level_size(&self, level: u32) -> Option<(u32, u32)> {
        if level >= self.levels {
            return None;
        }
        match &self.layout {
            Layout::Ktx2 { .. } => {
                Some(((self.width >> level).max(1), (self.height >> level).max(1)))
            }
            Layout::Basis { slices, .. } => slices
                .iter()
                .find(|s| s.image == 0 && s.level == level)
                .map(|s| (s.width, s.height)),
        }
    }

    /// Transcode one image to RGBA8 (straight alpha unless the file says the
    /// colour is premultiplied; rows top to bottom as stored, `width * 4`
    /// bytes each). `layer` is the array layer (the image index in `.basis`)
    /// and `face` the cube face; both are 0 for a plain texture. The caller
    /// should have bounded the texture's size before asking: the result is
    /// `width * height * 4` bytes.
    pub fn rgba(&self, level: u32, layer: u32, face: u32) -> Result<Vec<u8>, Error> {
        if level >= self.levels || layer >= self.layers || face >= self.faces {
            return Err(Error::Invalid("没有这一张图"));
        }
        match &self.layout {
            Layout::Ktx2 {
                levels,
                scheme,
                images,
                inflate,
            } => self.rgba_ktx2(levels, *scheme, images, *inflate, level, layer, face),
            Layout::Basis { slices, video } => self.rgba_basis(slices, *video, level, layer),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rgba_ktx2(
        &self,
        levels: &[Level],
        scheme: u32,
        images: &[ImageDesc],
        inflate: Inflate,
        level: u32,
        layer: u32,
        face: u32,
    ) -> Result<Vec<u8>, Error> {
        let (w, h) = ((self.width >> level).max(1), (self.height >> level).max(1));
        let (bx, by) = (w.div_ceil(4), h.div_ceil(4));
        let info = levels.get(level as usize).ok_or(DAMAGED)?;
        let mut out = rgba_buffer(w, h)?;

        match self.codec {
            Codec::Etc1s => {
                // Images are stored level by level, then layer by layer, then
                // face by face.
                let index = (level as usize * self.layers as usize + layer as usize)
                    * self.faces as usize
                    + face as usize;
                let desc = images.get(index).ok_or(DAMAGED)?;
                if desc.flags & IMAGE_IS_P_FRAME != 0 {
                    return Err(Error::Unsupported("ETC1S 视频的预测帧"));
                }
                let at = |offset: u32, length: u32| {
                    info.offset
                        .checked_add(u64::from(offset))
                        .and_then(|from| bytes_at(self.data, from, length.into()))
                        .ok_or(TRUNCATED)
                };
                if desc.rgb_length == 0 || (self.has_alpha && desc.alpha_length == 0) {
                    return Err(Error::Invalid("缺了一片数据"));
                }
                let rgb = at(desc.rgb_offset, desc.rgb_length)?;
                let alpha = if self.has_alpha {
                    Some(at(desc.alpha_offset, desc.alpha_length)?)
                } else {
                    None
                };
                self.etc1s
                    .as_ref()
                    .ok_or(DAMAGED)?
                    .transcode_rgba32(rgb, alpha, bx, by, w, h, &mut out)
                    .ok_or(DAMAGED)?;
            }
            Codec::Uastc => {
                // Each image is bx*by blocks of 16 bytes; a level holds them
                // layer by layer, then face by face.
                let image_len = (bx as usize)
                    .checked_mul(by as usize)
                    .and_then(|n| n.checked_mul(16))
                    .ok_or(DAMAGED)?;
                let start = (layer as usize)
                    .checked_mul(self.faces as usize)
                    .and_then(|n| n.checked_add(face as usize))
                    .and_then(|n| n.checked_mul(image_len))
                    .ok_or(DAMAGED)?;
                let end = start.checked_add(image_len).ok_or(DAMAGED)?;
                let stored = bytes_at(self.data, info.offset, info.length).ok_or(TRUNCATED)?;
                let compression = match scheme {
                    SCHEME_ZSTD => Some(Compression::Zstd),
                    SCHEME_ZLIB => Some(Compression::Zlib),
                    _ => None,
                };
                let level_data: Cow<[u8]> = if let Some(compression) = compression {
                    // only as much as the wanted image needs is inflated
                    if info.uncompressed_length < end as u64 {
                        return Err(Error::Invalid("这一级解压后的长度比图像需要的短"));
                    }
                    Cow::Owned(inflate(compression, stored, end).map_err(Error::Inflate)?)
                } else {
                    Cow::Borrowed(stored)
                };
                let image = level_data.get(start..end).ok_or(TRUNCATED)?;
                unpack_blocks(image, bx, w, h, &mut out)?;
            }
        }
        Ok(out)
    }

    fn rgba_basis(
        &self,
        slices: &[Slice],
        video: bool,
        level: u32,
        image: u32,
    ) -> Result<Vec<u8>, Error> {
        let index = slices
            .iter()
            .position(|s| s.image == image && s.level == level)
            .ok_or(Error::Invalid("没有这一张图"))?;
        let slice = &slices[index];
        if video && slice.flags & BASIS_SLICE_IS_IFRAME == 0 {
            return Err(Error::Unsupported("视频的预测帧"));
        }
        let (w, h) = (slice.width, slice.height);
        let mut out = rgba_buffer(w, h)?;
        let data_of =
            |s: &Slice| bytes_at(self.data, s.offset.into(), s.size.into()).ok_or(TRUNCATED);

        match self.codec {
            Codec::Etc1s => {
                // a colour slice, immediately followed by its alpha slice
                if slice.flags & BASIS_SLICE_HAS_ALPHA != 0 {
                    return Err(DAMAGED);
                }
                let rgb = data_of(slice)?;
                let alpha = if self.has_alpha {
                    let next = slices.get(index + 1).ok_or(DAMAGED)?;
                    if next.flags & BASIS_SLICE_HAS_ALPHA == 0
                        || next.blocks_x != slice.blocks_x
                        || next.blocks_y != slice.blocks_y
                    {
                        return Err(DAMAGED);
                    }
                    Some(data_of(next)?)
                } else {
                    None
                };
                self.etc1s
                    .as_ref()
                    .ok_or(DAMAGED)?
                    .transcode_rgba32(rgb, alpha, slice.blocks_x, slice.blocks_y, w, h, &mut out)
                    .ok_or(DAMAGED)?;
            }
            Codec::Uastc => {
                let image_len = (slice.blocks_x as usize)
                    .checked_mul(slice.blocks_y as usize)
                    .and_then(|n| n.checked_mul(16))
                    .ok_or(DAMAGED)?;
                let stored = data_of(slice)?;
                let blocks = stored.get(..image_len).ok_or(TRUNCATED)?;
                unpack_blocks(blocks, slice.blocks_x, w, h, &mut out)?;
            }
        }
        Ok(out)
    }
}

/// `data[offset .. offset + length]` for the 32-bit fields of a `.basis` header.
fn file_range(data: &[u8], offset: u32, length: u32) -> Result<&[u8], Error> {
    if length == 0 {
        return Err(Error::Invalid("缺了一段数据"));
    }
    bytes_at(data, offset.into(), length.into()).ok_or(TRUNCATED)
}

/// The mip levels of one image: one more than the highest level index in the
/// run of slices that belong to it.
fn image_levels(slices: &[Slice], image: u32) -> u32 {
    let Some(start) = slices.iter().position(|s| s.image == image && s.level == 0) else {
        return 1;
    };
    let mut total = 1;
    for s in &slices[start + 1..] {
        if s.image != image {
            break;
        }
        total = total.max(s.level + 1);
    }
    total
}

/// Unpack UASTC blocks (16 bytes each, row by row, `blocks_x` per row) into an
/// RGBA8 image of `w`×`h` pixels; blocks that overhang the edge are cropped.
fn unpack_blocks(
    blocks: &[u8],
    blocks_x: u32,
    w: u32,
    h: u32,
    out: &mut [u8],
) -> Result<(), Error> {
    let (blocks_x, w, h) = (blocks_x as usize, w as usize, h as usize);
    if blocks_x == 0 {
        return Err(DAMAGED);
    }
    for (b, block) in blocks.chunks_exact(16).enumerate() {
        let block: [u8; 16] = block.try_into().map_err(|_| DAMAGED)?;
        let pixels = unpack_uastc(&block, false).ok_or(Error::Invalid("UASTC 的一块数据损坏"))?;
        let (x0, y0) = ((b % blocks_x) * 4, (b / blocks_x) * 4);
        for y in 0..4usize.min(h.saturating_sub(y0)) {
            for x in 0..4usize.min(w.saturating_sub(x0)) {
                let c = pixels[y * 4 + x];
                let at = ((y0 + y) * w + x0 + x) * 4;
                out[at..at + 4].copy_from_slice(&[c.r(), c.g(), c.b(), c.a()]);
            }
        }
    }
    Ok(())
}
