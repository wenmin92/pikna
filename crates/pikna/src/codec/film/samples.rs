//! 测试用的 DPX 与 Cineon 样本：照标准的字段表逐字节拼出来，不借用解码器的任何一段代码。

/// 一行样本装成字节：8 位一个字节；16 位两个字节；12 位放在 16 位里（`filled_a` 为真左对齐、否则右对齐）；
/// 10 位三个一组放进 32 位字（`filled_a` 为真放高 30 位、否则放低 30 位），不满三个的补 0。
pub(super) fn pack_row(samples: &[u16], bits: u8, filled_a: bool, big: bool) -> Vec<u8> {
    let u16_bytes = |v: u16| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    match bits {
        8 => samples.iter().map(|&v| v as u8).collect(),
        16 => samples.iter().flat_map(|&v| u16_bytes(v)).collect(),
        12 => samples
            .iter()
            .flat_map(|&v| u16_bytes(if filled_a { v << 4 } else { v }))
            .collect(),
        10 => samples
            .chunks(3)
            .flat_map(|group| {
                let at = |i: usize| u32::from(group.get(i).copied().unwrap_or(0));
                let word = if filled_a {
                    at(0) << 22 | at(1) << 12 | at(2) << 2
                } else {
                    at(0) << 20 | at(1) << 10 | at(2)
                };
                if big {
                    word.to_be_bytes()
                } else {
                    word.to_le_bytes()
                }
            })
            .collect(),
        other => panic!("样本拼不了 {other} 位的"),
    }
}

/// 一个 DPX 文件的各项设定；`build` 拼出文件。
#[derive(Clone, Debug)]
pub(in crate::codec) struct Dpx {
    pub big: bool,
    pub w: u32,
    pub h: u32,
    /// 像素类型：50 RGB、51 RGBA、52 ABGR、6 亮度。
    pub descriptor: u8,
    pub bits: u8,
    /// 0 紧密排列、1 填充方法 A、2 填充方法 B。
    pub packing: u16,
    pub transfer: u8,
    pub encoding: u16,
    pub sign: u32,
    pub orientation: u16,
    pub elements: u16,
    pub line_padding: u32,
    /// 8 位与 16 位的行补到 32 位字的边界（标准的写法）。
    pub aligned: bool,
}

impl Dpx {
    pub(in crate::codec) fn new(w: u32, h: u32, descriptor: u8, bits: u8) -> Self {
        Self {
            big: true,
            w,
            h,
            descriptor,
            bits,
            packing: if matches!(bits, 10 | 12) { 1 } else { 0 },
            transfer: 0,
            encoding: 0,
            sign: 0,
            orientation: 0,
            elements: 1,
            line_padding: 0,
            aligned: true,
        }
    }

    pub(in crate::codec) fn components(&self) -> usize {
        match self.descriptor {
            51 | 52 => 4,
            50 => 3,
            _ => 1,
        }
    }

    pub(in crate::codec) fn build(&self, samples: &[u16]) -> Vec<u8> {
        let comps = self.components();
        let row_samples = self.w as usize * comps;
        assert_eq!(samples.len(), row_samples * self.h as usize);
        let put32 = |bytes: &mut [u8], at: usize, v: u32| {
            let v = if self.big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            };
            bytes[at..at + 4].copy_from_slice(&v);
        };
        let put16 = |bytes: &mut [u8], at: usize, v: u16| {
            let v = if self.big {
                v.to_be_bytes()
            } else {
                v.to_le_bytes()
            };
            bytes[at..at + 2].copy_from_slice(&v);
        };

        let mut body = Vec::new();
        for row in samples.chunks(row_samples) {
            let mut bytes = pack_row(row, self.bits, self.packing != 2, self.big);
            if self.aligned {
                bytes.resize(bytes.len().next_multiple_of(4), 0);
            }
            body.extend(bytes);
            body.extend(std::iter::repeat_n(0, self.line_padding as usize));
        }

        let mut head = vec![0u8; 2048];
        head[..4].copy_from_slice(if self.big { b"SDPX" } else { b"XPDS" });
        put32(&mut head, 4, 2048);
        head[8..12].copy_from_slice(b"V2.0");
        put32(&mut head, 16, (2048 + body.len()) as u32);
        put32(&mut head, 24, 1664);
        put32(&mut head, 28, 384);
        put16(&mut head, 768, self.orientation);
        put16(&mut head, 770, self.elements);
        put32(&mut head, 772, self.w);
        put32(&mut head, 776, self.h);
        let e = 780;
        put32(&mut head, e, self.sign);
        put32(&mut head, e + 4, 0xFFFF_FFFF);
        put32(&mut head, e + 12, 0xFFFF_FFFF);
        head[e + 20] = self.descriptor;
        head[e + 21] = self.transfer;
        head[e + 23] = self.bits;
        put16(&mut head, e + 24, self.packing);
        put16(&mut head, e + 26, self.encoding);
        put32(&mut head, e + 28, 2048);
        put32(&mut head, e + 32, self.line_padding);
        head.extend(body);
        head
    }
}

/// 一个 Cineon 文件的各项设定；`build` 拼出文件（一律大端，像素交错时的样子）。
#[derive(Clone, Debug)]
pub(in crate::codec) struct Cineon {
    pub w: u32,
    pub h: u32,
    pub channels: u8,
    pub bits: u8,
    /// 3、4：16 位的左端、右端对齐；5、6：32 位字的左端、右端对齐。
    pub packing: u8,
    pub interleave: u8,
    pub sign: u8,
    pub orientation: u8,
    pub line_padding: u32,
}

impl Cineon {
    pub(in crate::codec) fn new(w: u32, h: u32, channels: u8, bits: u8) -> Self {
        Self {
            w,
            h,
            channels,
            bits,
            packing: match bits {
                10 => 5,
                12 => 3,
                _ => 0,
            },
            interleave: 0,
            sign: 0,
            orientation: 0,
            line_padding: 0,
        }
    }

    pub(in crate::codec) fn build(&self, samples: &[u16]) -> Vec<u8> {
        let row_samples = self.w as usize * usize::from(self.channels);
        assert_eq!(samples.len(), row_samples * self.h as usize);
        let filled_a = matches!(self.packing, 3 | 5);
        let mut body = Vec::new();
        for row in samples.chunks(row_samples) {
            let mut bytes = pack_row(row, self.bits, filled_a, true);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
            body.extend(bytes);
            body.extend(std::iter::repeat_n(0, self.line_padding as usize));
        }

        let mut head = vec![0u8; 2048];
        head[..4].copy_from_slice(&[0x80, 0x2A, 0x5F, 0xD7]);
        head[4..8].copy_from_slice(&2048u32.to_be_bytes());
        head[8..12].copy_from_slice(&1024u32.to_be_bytes());
        head[12..16].copy_from_slice(&1024u32.to_be_bytes());
        head[20..24].copy_from_slice(&((2048 + body.len()) as u32).to_be_bytes());
        head[24..28].copy_from_slice(b"V4.5");
        head[192] = self.orientation;
        head[193] = self.channels;
        for c in 0..usize::from(self.channels) {
            let at = 196 + 28 * c;
            head[at + 1] = c as u8 + 1;
            head[at + 2] = self.bits;
            head[at + 4..at + 8].copy_from_slice(&self.w.to_be_bytes());
            head[at + 8..at + 12].copy_from_slice(&self.h.to_be_bytes());
        }
        head[680] = self.interleave;
        head[681] = self.packing;
        head[682] = self.sign;
        head[684..688].copy_from_slice(&self.line_padding.to_be_bytes());
        head.extend(body);
        head
    }
}

/// 确定性的伪随机样本：`count` 个，不超过 `bits` 位。
pub(in crate::codec) fn noise(count: usize, bits: u8, seed: u32) -> Vec<u16> {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..count)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((state >> 8) & ((1 << bits) - 1)) as u16
        })
        .collect()
}

/// 模糊测试的种子：各种位数、排列、字节序、像素类型的小文件，外加两个 Cineon。
/// 名字带着扩展名，`generated()` 要求每个样本都读得出来。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let mut files = Vec::new();
    for (name, big, descriptor, bits, packing) in [
        ("rgb8.dpx", true, 50, 8, 0),
        ("rgb10.dpx", true, 50, 10, 1),
        ("rgb10-b.dpx", true, 50, 10, 2),
        ("rgb10-le.dpx", false, 50, 10, 1),
        ("rgba12.dpx", true, 51, 12, 1),
        ("abgr16.dpx", false, 52, 16, 0),
        ("gray10.dpx", true, 6, 10, 1),
    ] {
        let mut spec = Dpx::new(7, 5, descriptor, bits);
        spec.big = big;
        spec.packing = packing;
        let samples = noise(
            7 * 5 * spec.components(),
            bits,
            u32::from(bits) + u32::from(descriptor),
        );
        files.push((name, spec.build(&samples)));
    }
    let mut log = Dpx::new(6, 4, 50, 10);
    log.transfer = 3;
    files.push(("log10.dpx", log.build(&noise(6 * 4 * 3, 10, 7))));
    let mut linear = Dpx::new(6, 4, 6, 16);
    linear.transfer = 2;
    files.push(("linear16.dpx", linear.build(&noise(6 * 4, 16, 8))));
    files.push((
        "rgb10.cin",
        Cineon::new(7, 5, 3, 10).build(&noise(7 * 5 * 3, 10, 9)),
    ));
    files.push((
        "gray10.cin",
        Cineon::new(7, 5, 1, 10).build(&noise(7 * 5, 10, 10)),
    ));
    files
}
