//! Windows 记在 `UserChoice` 下的校验哈希：用户选定的默认程序要带一个哈希，哈希对不上，系统就当没这回事
//! （还会把它删掉，回到系统自己的默认）。微软没公开算法；这里照社区逆向出来的做法算。
//!
//! 哈希的输入是一串小写的文字：扩展名（带点，如 `.png`）、用户的 SID、程序的 ProgID、
//! `UserChoice` 键最后写入的时间（FILETIME，截到分钟，写成 16 位十六进制）、
//! 再接 shell32 里写死的那句话（[`EXPERIENCE`]）；转成 UTF-16（小端，结尾带一个 0 字符）之后，
//! 先取 MD5，再用 MD5 的前八个字节当参数，把整串按 8 字节一组过两遍混合，最后两遍的结果异或，得到 8 个字节，写成 Base64。
//!
//! 算法最早由 LMongrain 用 PureBasic 写出（见 PS-SFTA 的署名），Christoph Kolbicz 在
//! [SetUserFTA: UserChoice Hash defeated](https://kolbi.cz/blog/2017/10/25/setuserfta-userchoice-hash-defeated-set-file-type-associations-per-user/)
//! 里讲了它的来龙去脉；本文件是照 Danysys 的 [PS-SFTA](https://github.com/DanysysTeam/PS-SFTA)
//! （MIT 许可，版权归 © 2022 Danysys）改写的 Rust 版，常数与步骤一一对应，
//! Windows 版的随程序发布的 THIRD-PARTY-NOTICES.txt 里附了它的许可声明。
//!
//! 核对过两件事：一，用 PS-SFTA 的原函数在一批长短不一的输入上算，与这里逐个一致（见 `tests` 里的向量）；
//! 二，开发机（Windows 10 19045）上系统自己写下的 115 个 `UserChoice` 哈希，用同一台机器的 SID、ProgID 与键的写入时间重算，
//! 一个不差。所以算法本身是对的；写进去之后系统认不认，还要看这台电脑的 Windows 版本
//! （新版 Windows 11 另有一套校验，见 [`super::claim`]），那一步靠查询系统来确认。

// 非 Windows 的构建里只有测试在用它（纯函数，各系统上都能测）
#![cfg_attr(not(windows), allow(dead_code))]

/// 哈希里写死的那句话（出自 shell32.dll；Windows 8 之后到现在的经典哈希都用它）。
const EXPERIENCE: &str =
    "User Choice set via Windows User Experience {D18B6DD5-6124-4341-9318-804003BAFA0B}";

/// 一分钟有多少个 FILETIME 刻度（每刻度 100 纳秒）。
const TICKS_PER_MINUTE: u64 = 60 * 10_000_000;

/// 键的最后写入时间（FILETIME）截到分钟。
pub fn minute_of(filetime: u64) -> u64 {
    filetime / TICKS_PER_MINUTE * TICKS_PER_MINUTE
}

/// 截到分钟之后写成 16 位小写十六进制（高 32 位在前，与系统的写法一致）。
fn stamp(filetime: u64) -> String {
    format!("{:016x}", minute_of(filetime))
}

/// 该写进 `UserChoice\Hash` 的值。`ext` 带点（`.png`），`sid` 是用户的 SID，
/// `prog_id` 是要设成默认的程序，`last_write` 是 `UserChoice` 键最后写入的时间（FILETIME）。
/// 大小写不论：系统是整串转成小写再算的。
pub fn hash(ext: &str, sid: &str, prog_id: &str, last_write: u64) -> String {
    let base = format!("{ext}{sid}{prog_id}{}{EXPERIENCE}", stamp(last_write)).to_lowercase();
    mix(&base)
}

/// 从 `at` 起读四个字节当小端整数；不够四个字节读 0（算法里不会走到，只是不让它 panic）。
fn word(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// 把整串文字算成哈希（文字已经转成小写）。所有运算都是 32 位回绕，右移是逻辑右移。
fn mix(base: &str) -> String {
    let mut bytes: Vec<u8> = base.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.extend([0, 0]);
    let digest = md5(&bytes);
    let (m0, m1) = (word(&digest, 0), word(&digest, 4));

    // 按 4 字节一个“字”数，两个字一组：一共过几组
    let size = bytes.len() as u32;
    let length = u32::from(size & 4 == 0) + (size >> 2) - 1;
    if length <= 1 {
        return String::new();
    }
    let rounds = ((length - 2) >> 1) + 1;

    // 第一遍
    let md51 = (m0 | 1).wrapping_add(0x69FB_0000);
    let md52 = (m1 | 1).wrapping_add(0x13DB_0000);
    let (mut a1, mut a2, mut cache, mut at) = (0u32, 0u32, 0u32, 0usize);
    for _ in 0..rounds {
        let r0 = word(&bytes, at).wrapping_add(a1);
        let r1 = word(&bytes, at + 4);
        at += 8;
        let r2 = r0
            .wrapping_mul(md51)
            .wrapping_sub(0x10FA_9605u32.wrapping_mul(r0 >> 16));
        let r2 = 0x79F8_A395u32
            .wrapping_mul(r2)
            .wrapping_add(0x689B_6B9Fu32.wrapping_mul(r2 >> 16));
        let r3 = 0xEA97_0001u32
            .wrapping_mul(r2)
            .wrapping_sub(0x3C10_1569u32.wrapping_mul(r2 >> 16));
        let r4 = r3.wrapping_add(r1);
        let r5 = cache.wrapping_add(r3);
        let r6 = r4
            .wrapping_mul(md52)
            .wrapping_sub(0x3CE8_EC25u32.wrapping_mul(r4 >> 16));
        let r6 = 0x59C3_AF2Du32
            .wrapping_mul(r6)
            .wrapping_sub(0x2232_E0F1u32.wrapping_mul(r6 >> 16));
        a1 = 0x1EC9_0001u32
            .wrapping_mul(r6)
            .wrapping_add(0x35BD_1EC9u32.wrapping_mul(r6 >> 16));
        a2 = r5.wrapping_add(a1);
        cache = a2;
    }

    // 第二遍
    let md51 = m0 | 1;
    let md52 = m1 | 1;
    let (mut b1, mut b2, mut cache, mut at) = (0u32, 0u32, 0u32, 0usize);
    for _ in 0..rounds {
        let r0 = word(&bytes, at).wrapping_add(b1);
        let next = word(&bytes, at + 4);
        at += 8;
        let r1 = r0.wrapping_mul(md51);
        let r1 = 0xB111_0000u32
            .wrapping_mul(r1)
            .wrapping_sub(0x3067_4EEFu32.wrapping_mul(r1 >> 16));
        let r2 = 0x5B9F_0000u32
            .wrapping_mul(r1)
            .wrapping_sub(0x78F7_A461u32.wrapping_mul(r1 >> 16));
        let r2 = 0x12CE_B96Du32
            .wrapping_mul(r2 >> 16)
            .wrapping_sub(0x4693_0000u32.wrapping_mul(r2));
        let r3 = 0x1D83_0000u32
            .wrapping_mul(r2)
            .wrapping_add(0x257E_1D83u32.wrapping_mul(r2 >> 16));
        let r4 = md52.wrapping_mul(r3.wrapping_add(next));
        let r4 = 0x16F5_0000u32
            .wrapping_mul(r4)
            .wrapping_sub(0x5D8B_E90Bu32.wrapping_mul(r4 >> 16));
        let r5 = 0x96FF_0000u32
            .wrapping_mul(r4)
            .wrapping_sub(0x2C7C_6901u32.wrapping_mul(r4 >> 16));
        let r5 = 0x2B89_0000u32
            .wrapping_mul(r5)
            .wrapping_add(0x7C93_2B89u32.wrapping_mul(r5 >> 16));
        b1 = 0x9F69_0000u32
            .wrapping_mul(r5)
            .wrapping_sub(0x405B_6097u32.wrapping_mul(r5 >> 16));
        b2 = b1.wrapping_add(cache).wrapping_add(r3);
        cache = b2;
    }

    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&(b1 ^ a1).to_le_bytes());
    out[4..].copy_from_slice(&(b2 ^ a2).to_le_bytes());
    base64(&out)
}

/// 标准 Base64（带 `=` 补位）。
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                text.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// MD5（RFC 1321）。哈希的第一步要它；为这一处不值得加一个依赖。
fn md5(data: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    // 2^32 × |sin(i + 1)| 的整数部分
    const SINES: [u32; 64] = [
        0xd76a_a478,
        0xe8c7_b756,
        0x2420_70db,
        0xc1bd_ceee,
        0xf57c_0faf,
        0x4787_c62a,
        0xa830_4613,
        0xfd46_9501,
        0x6980_98d8,
        0x8b44_f7af,
        0xffff_5bb1,
        0x895c_d7be,
        0x6b90_1122,
        0xfd98_7193,
        0xa679_438e,
        0x49b4_0821,
        0xf61e_2562,
        0xc040_b340,
        0x265e_5a51,
        0xe9b6_c7aa,
        0xd62f_105d,
        0x0244_1453,
        0xd8a1_e681,
        0xe7d3_fbc8,
        0x21e1_cde6,
        0xc337_07d6,
        0xf4d5_0d87,
        0x455a_14ed,
        0xa9e3_e905,
        0xfcef_a3f8,
        0x676f_02d9,
        0x8d2a_4c8a,
        0xfffa_3942,
        0x8771_f681,
        0x6d9d_6122,
        0xfde5_380c,
        0xa4be_ea44,
        0x4bde_cfa9,
        0xf6bb_4b60,
        0xbebf_bc70,
        0x289b_7ec6,
        0xeaa1_27fa,
        0xd4ef_3085,
        0x0488_1d05,
        0xd9d4_d039,
        0xe6db_99e5,
        0x1fa2_7cf8,
        0xc4ac_5665,
        0xf429_2244,
        0x432a_ff97,
        0xab94_23a7,
        0xfc93_a039,
        0x655b_59c3,
        0x8f0c_cc92,
        0xffef_f47d,
        0x8584_5dd1,
        0x6fa8_7e4f,
        0xfe2c_e6e0,
        0xa301_4314,
        0x4e08_11a1,
        0xf753_7e82,
        0xbd3a_f235,
        0x2ad7_d2bb,
        0xeb86_d391,
    ];
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u64).wrapping_mul(8).to_le_bytes());
    for block in message.chunks_exact(64) {
        let mut words = [0u32; 16];
        for (i, w) in words.iter_mut().enumerate() {
            *w = word(block, i * 4);
        }
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (mixed, index) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let sum = mixed
                .wrapping_add(a)
                .wrapping_add(SINES[i])
                .wrapping_add(words[index]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(sum.rotate_left(SHIFTS[i]));
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut digest = [0u8; 16];
    for (chunk, s) in digest.chunks_exact_mut(4).zip(state) {
        chunk.copy_from_slice(&s.to_le_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md5_hex(text: &str) -> String {
        md5(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// RFC 1321 附录 A.5 的全部测试向量。
    #[test]
    fn md5_matches_the_rfc_test_suite() {
        for (text, digest) in [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("a", "0cc175b9c0f1b6a831c399e269772661"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (
                "abcdefghijklmnopqrstuvwxyz",
                "c3fcd3d76192e4007dfb496cca67e13b",
            ),
            (
                "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
                "d174ab98d277d9f5a5611c2c9f419d9f",
            ),
            (
                "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
                "57edf4a22be3c955ac49da2e2107b67a",
            ),
        ] {
            assert_eq!(md5_hex(text), digest, "{text:?}");
        }
    }

    /// 刚好卡在补位边界上的长度（55、56、63、64 字节）也要对（摘要用 .NET 的 MD5 算的）。
    #[test]
    fn md5_handles_the_padding_boundaries() {
        for (n, digest) in [
            (55, "ef1772b6dff9a122358552954ad0df65"),
            (56, "3b0c8ac703f828b04c6c197006d17218"),
            (63, "b06521f39153d618550606be297466d5"),
            (64, "014842d480b571495a4a0363793f7367"),
        ] {
            assert_eq!(md5_hex(&"a".repeat(n)), digest, "{n} 个 a");
        }
    }

    #[test]
    fn base64_pads_like_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        // 哈希是 8 个字节，总是 11 个字符加一个 =
        assert_eq!(base64(&[0xff; 8]), "//////////8=");
    }

    const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";

    /// 参照 PS-SFTA 的 `Get-Hash` 在同样的输入上算出来的值（SID 是编的）。
    #[test]
    fn the_hash_agrees_with_the_reference_implementation() {
        for (ext, prog_id, last_write, expected) in [
            (
                ".jpg",
                "pikna.jpeg",
                134_400_000_012_345_678,
                "gn9twQxL50o=",
            ),
            (".png", "pikna.png", 134_400_123_456_789_012, "7Cdowz2KYsA="),
            (
                ".heic",
                "pikna.heif",
                133_900_000_000_000_000,
                "/j7CsTy6D6c=",
            ),
            (
                ".webp",
                r"Applications\pikna.exe",
                134_500_987_654_321_098,
                "Hwy5eRzrhzE=",
            ),
        ] {
            assert_eq!(
                hash(ext, SID, prog_id, last_write),
                expected,
                "{ext} {prog_id}"
            );
        }
    }

    #[test]
    fn the_time_counts_by_the_minute_and_the_letter_case_does_not_count() {
        let t = 134_400_123_456_789_012;
        let minute = minute_of(t);
        assert!(minute <= t && t - minute < TICKS_PER_MINUTE);
        let base = hash(".png", SID, "pikna.png", t);
        // 同一分钟里的任何一刻都一样，下一分钟就不一样了
        assert_eq!(hash(".png", SID, "pikna.png", minute), base);
        assert_eq!(
            hash(".png", SID, "pikna.png", minute + TICKS_PER_MINUTE - 1),
            base
        );
        assert_ne!(
            hash(".png", SID, "pikna.png", minute + TICKS_PER_MINUTE),
            base
        );
        assert_ne!(hash(".png", SID, "pikna.png", minute - 1), base);
        // 大小写不论
        assert_eq!(hash(".PNG", &SID.to_lowercase(), "Pikna.PNG", t), base);
        // 扩展名、用户、程序不同，哈希也不同
        assert_ne!(hash(".jpg", SID, "pikna.png", t), base);
        assert_ne!(hash(".png", "S-1-5-21-1-2-3-1001", "pikna.png", t), base);
        assert_ne!(hash(".png", SID, "pikna.jpeg", t), base);
    }

    #[test]
    fn the_stamp_is_sixteen_lowercase_hex_digits_high_half_first() {
        assert_eq!(stamp(0), "0000000000000000");
        // 0x01DD7C16_81D00000 是 minute_of(134400000012345678)
        assert_eq!(stamp(134_400_000_012_345_678), "01dd7c1681d00000");
        assert_eq!(stamp(u64::MAX).len(), 16);
    }

    /// 不管输入多长（字数是奇数还是偶数），都得出 12 个字符的 Base64，且不 panic；
    /// 短得只有一两个字（连同结尾的 0 不满 8 个字节）时算法没有可混合的内容，给空串（真实的输入有几十个字，碰不到）。
    #[test]
    fn any_length_of_input_gives_a_well_formed_hash() {
        for len in 1..200 {
            let name = "x".repeat(len);
            let h = mix(&name);
            if len <= 2 {
                assert!(h.is_empty(), "{len}: {h:?}");
            } else {
                assert_eq!(h.len(), 12, "{len}: {h:?}");
                assert!(h.ends_with('='), "{len}: {h}");
            }
        }
    }
}
