//! 测试与模糊测试用的 PVR 样本：手拼的头，后面接假的数据。

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

use super::super::samples::noise;
use super::{CCZ_MAGIC, MAGIC3, MAGIC_LEGACY, META_FOURCC, META_ORIENTATION};

/// 一个 PVR 3 文件：头、元数据，然后是第一级的数据，后面再跟一段当作更小几级的字节（证明只读第一级）。
pub(in crate::codec) struct Pvr3 {
    pub(in crate::codec) flags: u32,
    pub(in crate::codec) format: u64,
    pub(in crate::codec) color_space: u32,
    pub(in crate::codec) channel_type: u32,
    pub(in crate::codec) w: u32,
    pub(in crate::codec) h: u32,
    pub(in crate::codec) depth: u32,
    pub(in crate::codec) surfaces: u32,
    pub(in crate::codec) faces: u32,
    pub(in crate::codec) mips: u32,
    /// 元数据块：（键，值），标识都是 `PVR\x03`。
    pub(in crate::codec) meta: Vec<(u32, Vec<u8>)>,
}

impl Pvr3 {
    /// 压缩格式 `id` 的二维图。
    pub(in crate::codec) fn compressed(id: u32, w: u32, h: u32) -> Pvr3 {
        Pvr3 {
            flags: 0,
            format: u64::from(id),
            color_space: 0,
            channel_type: 0,
            w,
            h,
            depth: 1,
            surfaces: 1,
            faces: 1,
            mips: 1,
            meta: Vec::new(),
        }
    }

    /// 没压缩的图：`names` 是通道的名字（最多四个），`bits` 是各自的位数。
    pub(in crate::codec) fn plain(
        names: &[u8],
        bits: &[u8],
        channel_type: u32,
        w: u32,
        h: u32,
    ) -> Pvr3 {
        let (mut n, mut b) = ([0u8; 4], [0u8; 4]);
        n[..names.len()].copy_from_slice(names);
        b[..bits.len()].copy_from_slice(bits);
        let format = u64::from(u32::from_le_bytes(n)) | u64::from(u32::from_le_bytes(b)) << 32;
        Pvr3 {
            channel_type,
            format,
            ..Pvr3::compressed(0, w, h)
        }
    }

    /// 加上“图像朝向”的元数据（三个字节：横、纵、深）。
    pub(in crate::codec) fn oriented(mut self, axes: [u8; 3]) -> Pvr3 {
        self.meta.push((META_ORIENTATION, axes.to_vec()));
        self
    }

    pub(in crate::codec) fn build(&self, image: &[u8]) -> Vec<u8> {
        let mut blocks = Vec::new();
        for (key, value) in &self.meta {
            for v in [META_FOURCC, *key, value.len() as u32] {
                blocks.extend(v.to_le_bytes());
            }
            blocks.extend(value);
        }
        let mut out = MAGIC3.to_vec();
        out.extend(self.flags.to_le_bytes());
        out.extend(self.format.to_le_bytes());
        for v in [
            self.color_space,
            self.channel_type,
            self.h,
            self.w,
            self.depth,
            self.surfaces,
            self.faces,
            self.mips,
            blocks.len() as u32,
        ] {
            out.extend(v.to_le_bytes());
        }
        out.extend(blocks);
        out.extend(image);
        out.extend([0xEE; 24]);
        out
    }
}

/// 一个旧版（PVR 2）文件：52 字节的头，数据紧随其后；`kind` 是像素类型，`flags` 是它上面的标志位。
pub(in crate::codec) fn legacy(
    kind: u32,
    flags: u32,
    size: (u32, u32),
    surfaces: u32,
    image: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [
        52,
        size.1,
        size.0,
        0,
        kind | flags,
        image.len() as u32,
        0,
        0,
        0,
        0,
        0,
    ] {
        out.extend(u32::to_le_bytes(v));
    }
    out.extend(MAGIC_LEGACY);
    out.extend(surfaces.to_le_bytes());
    out.extend(image);
    out
}

/// 把一个 PVR 文件套上 CCZ（`CCZ!`，zlib，长度写成 `declared`）。
pub(in crate::codec) fn ccz(inner: &[u8], declared: u32) -> Vec<u8> {
    let mut out = CCZ_MAGIC.to_vec();
    // 压缩方式 0（zlib）、版本 2、保留
    out.extend(0u16.to_be_bytes());
    out.extend(2u16.to_be_bytes());
    out.extend(0u32.to_be_bytes());
    out.extend(declared.to_be_bytes());
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(inner).unwrap();
    out.extend(z.finish().unwrap());
    out
}

/// 模糊测试的种子：两种头、各种像素格式、方向、CCZ，都能解出画面（图都很小，突变起来快）。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let mut out = Vec::new();
    let mut add = |name: &'static str, file: Vec<u8>| out.push((name, file));

    // PVR 3：压缩的
    add(
        "pvrtc4.pvr",
        Pvr3::compressed(3, 16, 8).build(&noise(64, 40)),
    );
    add(
        "pvrtc2.pvr",
        Pvr3::compressed(1, 32, 8).build(&noise(64, 41)),
    );
    add(
        "pvrtc-rgb-tiny.pvr",
        Pvr3::compressed(2, 3, 5).build(&noise(32, 42)),
    );
    add(
        "etc2.pvr",
        Pvr3::compressed(23, 9, 7).build(&noise(3 * 2 * 16, 43)),
    );
    add(
        "bc3.pvr",
        Pvr3::compressed(11, 8, 8).build(&noise(2 * 2 * 16, 44)),
    );
    add(
        "astc6x5.pvr",
        Pvr3::compressed(27 + 4, 13, 11).build(&noise(3 * 3 * 16, 45)),
    );
    add(
        "rgb9e5.pvr",
        Pvr3::compressed(19, 5, 3).build(&noise(5 * 3 * 4, 46)),
    );
    // PVR 3：没压缩的（整字节的、打包的、浮点的），带方向的、立方体的
    add(
        "rgba8-oriented.pvr",
        Pvr3::plain(b"rgba", &[8; 4], 0, 6, 5)
            .oriented([1, 2, 0])
            .build(&noise(6 * 5 * 4, 47)),
    );
    add(
        "rgb565.pvr",
        Pvr3::plain(b"rgb", &[5, 6, 5], 4, 7, 3).build(&noise(7 * 3 * 2, 48)),
    );
    add(
        "rgba4444.pvr",
        Pvr3::plain(b"rgba", &[4; 4], 4, 5, 5).build(&noise(5 * 5 * 2, 49)),
    );
    add(
        "half.pvr",
        Pvr3::plain(b"rgba", &[16; 4], 12, 5, 3).build(&noise(5 * 3 * 8, 50)),
    );
    add(
        "r11g11b10.pvr",
        Pvr3::plain(b"bgr", &[10, 11, 11], 13, 5, 3).build(&noise(5 * 3 * 4, 51)),
    );
    add(
        "la8.pvr",
        Pvr3::plain(b"la", &[8, 8], 0, 5, 3).build(&noise(5 * 3 * 2, 52)),
    );
    let mut cube = Pvr3::compressed(22, 8, 8);
    cube.faces = 6;
    cube.surfaces = 2;
    cube.depth = 2;
    add("cube-array-volume.pvr", cube.build(&noise(2 * 2 * 8, 53)));

    // 旧版
    add(
        "legacy-pvrtc4.pvr",
        legacy(0x19, 1 << 15, (16, 8), 0, &noise(64, 54)),
    );
    add(
        "legacy-pvrtc2.pvr",
        legacy(0x18, 1 << 15, (16, 8), 1, &noise(32, 55)),
    );
    add(
        "legacy-rgba4444-flipped.pvr",
        legacy(0x10, 1 << 16, (5, 3), 1, &noise(5 * 3 * 2, 56)),
    );
    add(
        "legacy-rgb888.pvr",
        legacy(0x15, 0, (5, 3), 1, &noise(5 * 3 * 3, 57)),
    );
    add(
        "legacy-dxt3-cube.pvr",
        legacy(0x22, 1 << 12, (8, 8), 6, &noise(2 * 2 * 16, 58)),
    );

    // CCZ
    let inner = Pvr3::plain(b"rgba", &[8; 4], 0, 6, 5).build(&noise(6 * 5 * 4, 59));
    add("rgba8.pvr.ccz", ccz(&inner, inner.len() as u32));
    out
}

/// 另一批种子：本来就该被好好拒绝的。突变之后说不定就读得出来了。
pub(in crate::codec) fn rejected() -> Vec<(&'static str, Vec<u8>)> {
    let mut big_endian = Pvr3::compressed(3, 8, 8).build(&noise(32, 60));
    big_endian[..4].copy_from_slice(b"\x03RVP");
    let mut encrypted = ccz(&Pvr3::compressed(3, 8, 8).build(&noise(32, 61)), 100);
    encrypted[3] = b'p';
    vec![
        (
            "pvrtc2.pvr",
            Pvr3::compressed(5, 8, 8).build(&noise(32, 62)),
        ),
        (
            "basis.pvr",
            Pvr3::compressed(51, 8, 8).build(&noise(32, 63)),
        ),
        ("yuv.pvr", Pvr3::compressed(16, 8, 8).build(&noise(32, 64))),
        (
            "volume-astc.pvr",
            Pvr3::compressed(41, 8, 8).build(&noise(32, 65)),
        ),
        (
            "npot-pvrtc.pvr",
            Pvr3::compressed(3, 12, 8).build(&noise(64, 66)),
        ),
        (
            "signed.pvr",
            Pvr3::plain(b"rgba", &[8; 4], 1, 4, 4).build(&noise(64, 67)),
        ),
        (
            "legacy-unknown.pvr",
            legacy(0x77, 0, (4, 4), 1, &noise(64, 68)),
        ),
        ("big-endian.pvr", big_endian),
        ("encrypted.pvr.ccz", encrypted),
    ]
}
