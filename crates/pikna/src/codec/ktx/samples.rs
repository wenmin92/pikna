//! KTX 的测试样本：手工拼出来的容器（像素是已知的，才好核对），以及模糊测试的种子。

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use ruzstd::encoding::{compress_to_vec, CompressionLevel};

use super::{KTX1_MAGIC, KTX2_MAGIC};

/// 键值对：每项 4 字节的长度，接着是“键、一个 0、值、一个 0”，补齐到 4 字节的倍数。
fn pairs_bytes(pairs: &[(&str, &str)], big_endian: bool) -> Vec<u8> {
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
    out
}

/// 另一批种子：本来就该被好好拒绝的（Basis、不认识的格式）。突变之后说不定就读得出来了。
pub(in crate::codec) fn rejected() -> Vec<(&'static str, Vec<u8>)> {
    let mut basis = Ktx2::new(0, 8, 8);
    basis.model = 166;
    let mut blz = Ktx2::new(0, 8, 8);
    blz.model = 163;
    vec![
        ("basis-uastc.ktx2", basis.build(&noise(64, 20))),
        ("basis-etc1s.ktx2", blz.build(&noise(64, 21))),
        (
            "pvrtc.ktx",
            Ktx1::compressed(0x8C02, 8, 8).build(&noise(32, 22)),
        ),
        ("signed.ktx2", Ktx2::new(38, 4, 4).build(&noise(64, 23))),
    ]
}
