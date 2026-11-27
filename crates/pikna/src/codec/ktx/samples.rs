//! KTX 的测试样本：手工拼出来的容器（像素是已知的，才好核对），以及模糊测试的种子。

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use ruzstd::encoding::{compress_to_vec, CompressionLevel};

use super::{KTX1_MAGIC, KTX2_MAGIC};

/// 键值对：每项 4 字节的长度，接着是“键、一个 0、值、一个 0”，补齐到 4 字节的倍数。
pub(in crate::codec) fn pairs_bytes(pairs: &[(&str, &str)], big_endian: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (key, value) in pairs {
        let mut entry = key.as_bytes().to_vec();
        entry.push(0);
        entry.extend(value.as_bytes());
        entry.push(0);
        let size = entry.len() as u32;
        out.extend(if big_endian {
            size.to_be_bytes()
        } else {
            size.to_le_bytes()
        });
        out.extend(entry);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// 一个 KTX1 文件：头、键值对，只有一级 mipmap。
#[derive(Clone)]
pub(in crate::codec) struct Ktx1 {
    pub gl_type: u32,
    pub type_size: u32,
    pub gl_format: u32,
    pub gl_internal: u32,
    pub size: (u32, u32),
    pub depth: u32,
    pub array: u32,
    pub faces: u32,
    pub pairs: Vec<(&'static str, &'static str)>,
    pub big_endian: bool,
}

impl Ktx1 {
    /// 没压缩的 RGBA8（`glType` 是 UNSIGNED_BYTE）。
    pub(in crate::codec) fn rgba8(w: u32, h: u32) -> Ktx1 {
        Ktx1 {
            gl_type: 0x1401,
            type_size: 1,
            gl_format: 0x1908,
            gl_internal: 0x8058,
            size: (w, h),
            depth: 0,
            array: 0,
            faces: 1,
            pairs: Vec::new(),
            big_endian: false,
        }
    }

    /// 压缩格式：`glType`、`glFormat` 为 0，`glInternalFormat` 说明是哪一种。
    pub(in crate::codec) fn compressed(internal: u32, w: u32, h: u32) -> Ktx1 {
        Ktx1 {
            gl_type: 0,
            type_size: 1,
            gl_format: 0,
            gl_internal: internal,
            ..Ktx1::rgba8(w, h)
        }
    }

    /// 没压缩的，自己指定 `glFormat`、`glType` 与样本大小。
    pub(in crate::codec) fn plain(
        gl_format: u32,
        gl_type: u32,
        type_size: u32,
        w: u32,
        h: u32,
    ) -> Ktx1 {
        Ktx1 {
            gl_type,
            type_size,
            gl_format,
            ..Ktx1::rgba8(w, h)
        }
    }

    /// 拼成文件：`image` 是第一级的数据（要有的行补齐已经做好）。
    pub(in crate::codec) fn build(&self, image: &[u8]) -> Vec<u8> {
        let word = |v: u32| {
            if self.big_endian {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            }
        };
        let pairs = pairs_bytes(&self.pairs, self.big_endian);
        let mut out = KTX1_MAGIC.to_vec();
        for v in [
            0x0403_0201,
            self.gl_type,
            self.type_size,
            self.gl_format,
            self.gl_internal,
            self.gl_format,
            self.size.0,
            self.size.1,
            self.depth,
            self.array,
            self.faces,
            1,
            pairs.len() as u32,
        ] {
            out.extend(word(v));
        }
        out.extend(pairs);
        out.extend(word(image.len() as u32));
        out.extend(image);
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }
}

/// 超压缩的方式（KTX2 的 `supercompressionScheme`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::codec) enum Scheme {
    None,
    Zstd,
    Zlib,
}

/// 一个 KTX2 文件：头、级别索引、描述符、键值对，只有一级 mipmap。
#[derive(Clone)]
pub(in crate::codec) struct Ktx2 {
    pub vk: u32,
    pub size: (u32, u32),
    pub depth: u32,
    pub layers: u32,
    pub faces: u32,
    pub scheme: Scheme,
    pub pairs: Vec<(&'static str, &'static str)>,
    /// 描述符里的颜色模型（0 是没有特别说明）。
    pub model: u8,
    /// 描述符里“颜色已乘透明度”的标志。
    pub premultiplied: bool,
}

impl Ktx2 {
    pub(in crate::codec) fn new(vk: u32, w: u32, h: u32) -> Ktx2 {
        Ktx2 {
            vk,
            size: (w, h),
            depth: 0,
            layers: 0,
            faces: 1,
            scheme: Scheme::None,
            pairs: Vec::new(),
            model: 0,
            premultiplied: false,
        }
    }

    /// 数据格式描述符：总长度，加一个只有块头（没有样本）的基本描述符块。
    fn descriptor(&self) -> Vec<u8> {
        let mut dfd = Vec::new();
        dfd.extend(28u32.to_le_bytes());
        dfd.extend(0u32.to_le_bytes());
        dfd.extend(((24u32 << 16) | 2).to_le_bytes());
        dfd.extend([self.model, 1, 2, u8::from(self.premultiplied)]);
        dfd.extend([0; 12]);
        dfd
    }

    /// 拼成文件：`image` 是第一级没压缩时的数据，按 `scheme` 压缩后放进去。
    pub(in crate::codec) fn build(&self, image: &[u8]) -> Vec<u8> {
        let level = match self.scheme {
            Scheme::None => image.to_vec(),
            Scheme::Zstd => compress_to_vec(image, CompressionLevel::Fastest),
            Scheme::Zlib => {
                let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
                z.write_all(image).unwrap();
                z.finish().unwrap()
            }
        };
        let dfd = self.descriptor();
        let pairs = pairs_bytes(&self.pairs, false);
        let dfd_at = 80 + 24;
        let pairs_at = dfd_at + dfd.len();
        let level_at = (pairs_at + pairs.len()).next_multiple_of(8);

        let mut out = KTX2_MAGIC.to_vec();
        for v in [
            self.vk,
            1,
            self.size.0,
            self.size.1,
            self.depth,
            self.layers,
            self.faces,
            1,
            match self.scheme {
                Scheme::None => 0,
                Scheme::Zstd => 2,
                Scheme::Zlib => 3,
            },
            dfd_at as u32,
            dfd.len() as u32,
            pairs_at as u32,
            pairs.len() as u32,
        ] {
            out.extend(v.to_le_bytes());
        }
        // 超压缩的全局数据：没有
        out.extend([0u8; 16]);
        // 级别索引：偏移、压缩后的长度、压缩前的长度
        for v in [level_at, level.len(), image.len()] {
            out.extend((v as u64).to_le_bytes());
        }
        out.extend(dfd);
        out.extend(pairs);
        out.resize(level_at, 0);
        out.extend(level);
        out
    }
}

/// 把单级、没超压缩的 KTX2 文件改成超压缩的（`scheme` 为 2 是 Zstandard，3 是 zlib），像素一点不变：
/// 级别索引的第一项改成压缩后的长度与原来的长度，数据换成压缩后的。
pub(in crate::codec) fn supercompressed(raw: &[u8], scheme: u32) -> Vec<u8> {
    let word = |at: usize| u64::from_le_bytes(raw[at..at + 8].try_into().unwrap()) as usize;
    assert_eq!(&raw[40..44], &1u32.to_le_bytes(), "只改单级的");
    assert_eq!(&raw[44..48], &[0; 4], "已经是超压缩的");
    let (at, len) = (word(80), word(88));
    let level = &raw[at..at + len];
    let packed = match scheme {
        2 => compress_to_vec(level, CompressionLevel::Fastest),
        3 => {
            let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
            z.write_all(level).unwrap();
            z.finish().unwrap()
        }
        _ => panic!("不是超压缩的方式：{scheme}"),
    };
    let mut out = raw[..at].to_vec();
    out.extend(&packed);
    out[44..48].copy_from_slice(&scheme.to_le_bytes());
    out[88..96].copy_from_slice(&(packed.len() as u64).to_le_bytes());
    out[96..104].copy_from_slice(&(len as u64).to_le_bytes());
    out
}

/// Basis Universal 的样本 `tests/fixtures/basis/uastc_rgba_raw.ktx2` 改成 Zstandard 与 zlib 超压缩的两种写法：
/// 编码器自己只写 Zstandard，zlib 的是规范允许的，所以照规范重新打包。模糊测试用，也给 Basis 的测试用。
pub(in crate::codec) fn basis_rewrapped() -> Vec<(&'static str, Vec<u8>)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/basis/uastc_rgba_raw.ktx2");
    let raw = std::fs::read(&path).unwrap_or_else(|e| panic!("读不了 {}：{e}", path.display()));
    vec![
        ("uastc-zstd.ktx2", supercompressed(&raw, 2)),
        ("uastc-zlib.ktx2", supercompressed(&raw, 3)),
    ]
}

/// 一个 `.astc` 文件：魔数、块的宽高深（各 1 字节）、图的宽高深（各 3 字节，小端），后面是 `blocks`。
pub(in crate::codec) fn astc_file(
    block: (u8, u8, u8),
    size: (u32, u32, u32),
    blocks: &[u8],
) -> Vec<u8> {
    let mut out = vec![0x13, 0xAB, 0xA1, 0x5C, block.0, block.1, block.2];
    for v in [size.0, size.1, size.2] {
        out.extend(&v.to_le_bytes()[..3]);
    }
    out.extend(blocks);
    out
}

/// 一个 `.pkm` 文件：`PKM ` 加版本（`10` 或 `20`），格式、补齐后的宽高、真实的宽高（都是大端的 16 位），后面是 `blocks`。
pub(in crate::codec) fn pkm_file(
    version: &[u8; 2],
    kind: u16,
    padded: (u16, u16),
    shown: (u16, u16),
    blocks: &[u8],
) -> Vec<u8> {
    let mut out = b"PKM ".to_vec();
    out.extend(version);
    for v in [kind, padded.0, padded.1, shown.0, shown.1] {
        out.extend(v.to_be_bytes());
    }
    out.extend(blocks);
    out
}

/// 一串看不出规律的字节，同一个种子给出同一串。
pub(in crate::codec) fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// 模糊测试的种子：各种容器、各种像素格式，都能解出画面（图都很小，突变起来快）。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let mut out = Vec::new();
    let mut add = |name: &'static str, file: Vec<u8>| out.push((name, file));

    // KTX1：没压缩的（带方向的键值对）、行要补齐的 RGB、压缩的、大端的 16 位
    let mut one = Ktx1::rgba8(6, 5);
    one.pairs = vec![("KTXorientation", "S=r,T=u")];
    add("rgba8.ktx", one.build(&noise(6 * 5 * 4, 1)));
    let mut rgb = Ktx1::plain(0x1907, 0x1401, 1, 5, 3);
    rgb.gl_internal = 0x8051;
    add("rgb8-padded.ktx", rgb.build(&noise(16 * 3, 2)));
    add(
        "etc2.ktx",
        Ktx1::compressed(0x9278, 9, 7).build(&noise(3 * 2 * 16, 3)),
    );
    add(
        "bc7.ktx",
        Ktx1::compressed(0x8E8C, 8, 8).build(&noise(2 * 2 * 16, 4)),
    );
    add(
        "astc.ktx",
        Ktx1::compressed(0x93B5, 11, 9).build(&noise(2 * 2 * 16, 5)),
    );
    let mut big = Ktx1::plain(0x1908, 0x1403, 2, 3, 2);
    big.big_endian = true;
    add("rgba16-big-endian.ktx", big.build(&noise(3 * 2 * 8, 6)));
    let mut cube = Ktx1::compressed(0x83F3, 8, 8);
    cube.faces = 6;
    add("cube-bc3.ktx", cube.build(&noise(2 * 2 * 16, 7)));

    // KTX2：各种格式，各种超压缩
    let rgba = noise(7 * 5 * 4, 8);
    add("rgba8.ktx2", Ktx2::new(37, 7, 5).build(&rgba));
    let mut zstd = Ktx2::new(43, 7, 5);
    zstd.scheme = Scheme::Zstd;
    add("rgba8-zstd.ktx2", zstd.build(&rgba));
    let mut zlib = Ktx2::new(43, 7, 5);
    zlib.scheme = Scheme::Zlib;
    add("rgba8-zlib.ktx2", zlib.build(&rgba));
    let mut up = Ktx2::new(37, 7, 5);
    up.pairs = vec![("KTXorientation", "ru")];
    up.premultiplied = true;
    add("rgba8-up-premultiplied.ktx2", up.build(&rgba));
    add(
        "etc2.ktx2",
        Ktx2::new(151, 9, 7).build(&noise(3 * 2 * 16, 9)),
    );
    add(
        "eac.ktx2",
        Ktx2::new(155, 9, 7).build(&noise(3 * 2 * 16, 10)),
    );
    add(
        "bc1.ktx2",
        Ktx2::new(133, 9, 7).build(&noise(3 * 2 * 8, 11)),
    );
    add(
        "bc6h.ktx2",
        Ktx2::new(143, 8, 8).build(&noise(2 * 2 * 16, 12)),
    );
    add(
        "astc.ktx2",
        Ktx2::new(165, 12, 10).build(&noise(2 * 2 * 16, 13)),
    );
    // 半精度浮点：随机的位里各种指数都有，包括负数、无穷与非数
    add(
        "half.ktx2",
        Ktx2::new(97, 5, 3).build(&noise(5 * 3 * 4 * 2, 14)),
    );
    add(
        "shared.ktx2",
        Ktx2::new(123, 5, 3).build(&noise(5 * 3 * 4, 15)),
    );
    add(
        "small-floats.ktx2",
        Ktx2::new(122, 5, 3).build(&noise(5 * 3 * 4, 16)),
    );
    let mut array = Ktx2::new(37, 7, 5);
    array.layers = 3;
    array.faces = 6;
    array.depth = 2;
    add("array-cube-volume.ktx2", array.build(&rgba));

    // 单个文件的 ASTC 与 PKM：块大小、补齐前后的尺寸各取一种“不整齐”的
    add(
        "6x5.astc",
        astc_file((6, 5, 1), (13, 11, 1), &noise(3 * 3 * 16, 24)),
    );
    add(
        "etc2.pkm",
        pkm_file(b"20", 1, (12, 8), (11, 7), &noise(3 * 2 * 8, 25)),
    );
    add(
        "rgba8.pkm",
        pkm_file(b"20", 3, (8, 8), (8, 8), &noise(2 * 2 * 16, 26)),
    );
    add(
        "etc1.pkm",
        pkm_file(b"10", 0, (4, 4), (0, 0), &noise(8, 27)),
    );
    // PVRTC（4 位的 RGBA）在 KTX1 里
    add(
        "pvrtc.ktx",
        Ktx1::compressed(0x8C02, 8, 8).build(&noise(32, 22)),
    );
    out.extend(super::pvr::samples::files());
    out
}

/// 另一批种子：本来就该被好好拒绝的（描述符写着 Basis 却没有像样的数据、PVRTC2、不认识的格式）。
/// 突变之后说不定就读得出来了。真的 Basis 文件在 `tests/fixtures/basis/`，模糊测试另外读。
pub(in crate::codec) fn rejected() -> Vec<(&'static str, Vec<u8>)> {
    let mut basis = Ktx2::new(0, 8, 8);
    basis.model = 166;
    let mut blz = Ktx2::new(0, 8, 8);
    blz.model = 163;
    let mut out = vec![
        ("basis-uastc.ktx2", basis.build(&noise(64, 20))),
        ("basis-etc1s.ktx2", blz.build(&noise(64, 21))),
        (
            "pvrtc2.ktx",
            Ktx1::compressed(0x9137, 8, 8).build(&noise(32, 22)),
        ),
        ("signed.ktx2", Ktx2::new(38, 4, 4).build(&noise(64, 23))),
        // 三维的 ASTC、早期版本的 ETC2 RGBA
        (
            "volume.astc",
            astc_file((4, 4, 4), (8, 8, 8), &noise(64, 28)),
        ),
        (
            "old-rgba.pkm",
            pkm_file(b"20", 2, (8, 8), (8, 8), &noise(64, 29)),
        ),
    ];
    out.extend(super::pvr::samples::rejected());
    out
}
