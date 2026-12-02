use super::*;

fn pixels(d: &Decoded) -> Vec<u32> {
    d.frames[0].bmp.px.clone()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

fn message(r: Result<Decoded, Error>) -> String {
    match r {
        Err(Error::Failed(m)) => m,
        Err(Error::Unrecognized) => "Unrecognized".into(),
        Ok(_) => panic!("本该失败"),
    }
}

// ---- PCX ----

/// 128 字节的 PCX 头（版本 5、RLE）。
fn pcx_head(w: u16, h: u16, bpp: u8, planes: u8, bpl: u16, palette: &[u8]) -> Vec<u8> {
    let mut v = vec![0x0A, 5, 1, bpp, 0, 0, 0, 0];
    v.extend((w - 1).to_le_bytes());
    v.extend((h - 1).to_le_bytes());
    v.extend([0; 4]);
    let mut pal = palette.to_vec();
    pal.resize(48, 0);
    v.extend(pal);
    v.extend([0, planes]);
    v.extend(bpl.to_le_bytes());
    v.resize(128, 0);
    v
}

#[test]
fn pcx_24_bit_planes_and_runs() {
    // 4×2，每行：R 面、G 面、B 面各 4 字节（每个面补成偶数，这里本来就是 4）
    let mut f = pcx_head(4, 2, 8, 3, 4, &[]);
    // 第一行 R=255 重复 4 次（0xC4 0xFF）、G=0 重复 4 次（0xC4 0x00）、B 面 4 个原样的字节
    f.extend([0xC4, 0xFF, 0xC4, 0x00, 1, 2, 3, 4]);
    // 第二行：0x80 重复 12 次（三个色面各 4 字节）
    f.extend([0xCC, 0x80]);
    let d = pcx(&f).unwrap();
    assert_eq!(
        &pixels(&d)[..4],
        [
            rgb(255, 0, 1),
            rgb(255, 0, 2),
            rgb(255, 0, 3),
            rgb(255, 0, 4)
        ]
    );
    assert_eq!(pixels(&d)[4], rgb(128, 128, 128));
}

#[test]
fn pcx_256_colors_use_the_trailing_palette() {
    let mut f = pcx_head(2, 1, 8, 1, 2, &[]);
    f.extend([1, 0]);
    f.push(0x0C);
    let mut pal = vec![0u8; 768];
    pal[3..6].copy_from_slice(&[10, 20, 30]);
    f.extend(pal);
    assert_eq!(pixels(&pcx(&f).unwrap()), [rgb(10, 20, 30), rgb(0, 0, 0)]);
    // 没有调色板：当灰度
    let mut g = pcx_head(2, 1, 8, 1, 2, &[]);
    // 200 ≥ 0xC0，不能原样写，要写成长度为 1 的一段：0xC1 0xC8
    g.extend([7, 0xC1, 200]);
    assert_eq!(
        pixels(&pcx(&g).unwrap()),
        [rgb(7, 7, 7), rgb(200, 200, 200)]
    );
}

#[test]
fn pcx_16_colors_from_four_one_bit_planes_and_unset_monochrome() {
    // 16 色：每个像素的 4 个位分别来自 4 个色面。2 个像素：第一个 0b0101 = 5，第二个 0b1010 = 10
    let mut pal = vec![0u8; 48];
    pal[15..18].copy_from_slice(&[1, 2, 3]);
    pal[30..33].copy_from_slice(&[4, 5, 6]);
    let mut f = pcx_head(2, 1, 1, 4, 2, &pal);
    // 色面 0：位 0 = 1,0 → 0b1000_0000；色面 1：0,1；色面 2：1,0；色面 3：0,1
    f.extend([
        0b1000_0000,
        0,
        0b0100_0000,
        0,
        0b1000_0000,
        0,
        0b0100_0000,
        0,
    ]);
    assert_eq!(pixels(&pcx(&f).unwrap()), [rgb(1, 2, 3), rgb(4, 5, 6)]);
    // 单色、调色板没填：0 黑 1 白
    let mut m = pcx_head(2, 1, 1, 1, 2, &[]);
    m.extend([0b0100_0000, 0]);
    assert_eq!(
        pixels(&pcx(&m).unwrap()),
        [rgb(0, 0, 0), rgb(255, 255, 255)]
    );
}

#[test]
fn pcx_monochrome_palette_is_used_only_when_it_tells_the_colors_apart() {
    let mono = |palette: &[u8]| {
        let mut f = pcx_head(2, 1, 1, 1, 2, palette);
        f.extend([0b0100_0000, 0]); // 第一个像素 0，第二个 1
        pixels(&pcx(&f).unwrap())
    };
    // 照常的 [黑, 白]
    assert_eq!(
        mono(&[0, 0, 0, 255, 255, 255]),
        [rgb(0, 0, 0), rgb(255, 255, 255)]
    );
    // [白, 黑]：1 是黑墨水，照调色板画（有的软件这样写，ImageMagick 早先的版本也是）
    assert_eq!(
        mono(&[255, 255, 255, 0, 0, 0]),
        [rgb(255, 255, 255), rgb(0, 0, 0)]
    );
    // 别的两种颜色也照画
    assert_eq!(
        mono(&[10, 20, 30, 200, 190, 180]),
        [rgb(10, 20, 30), rgb(200, 190, 180)]
    );
    // 填的是垃圾：Photoshop 写的两个只差 1 的暗灰，两种颜色分不出来，当没填，0 黑 1 白
    assert_eq!(
        mono(&[15, 15, 15, 14, 14, 14]),
        [rgb(0, 0, 0), rgb(255, 255, 255)]
    );
}

#[test]
fn pcx_broken_files_are_errors() {
    assert!(message(pcx(&[0x0A; 10])).contains("截断"));
    let mut f = pcx_head(4, 4, 8, 1, 4, &[]);
    assert!(message(pcx(&f)).contains("截断"));
    // 每行的字节数与宽度对不上
    f[66] = 200;
    assert!(message(pcx(&f)).contains("每行"));
    let g = pcx_head(4, 4, 3, 1, 4, &[]);
    assert!(message(pcx(&g)).contains("不支持"));
}

// ---- SGI ----

fn sgi_head(storage: u8, bpc: u8, w: u16, h: u16, z: u16) -> Vec<u8> {
    let mut v = vec![0x01, 0xDA, storage, bpc, 0, 3];
    for n in [w, h, z] {
        v.extend(n.to_be_bytes());
    }
    v.resize(512, 0);
    v
}

#[test]
fn sgi_verbatim_is_stored_bottom_up_and_16_bit_keeps_the_high_byte() {
    // 2×2 灰度，下面一行先存
    let mut f = sgi_head(0, 1, 2, 2, 1);
    f.extend([10, 20, 30, 40]);
    let d = sgi(&f).unwrap();
    assert_eq!(
        pixels(&d),
        [
            rgb(30, 30, 30),
            rgb(40, 40, 40),
            rgb(10, 10, 10),
            rgb(20, 20, 20)
        ]
    );
    let mut g = sgi_head(0, 2, 1, 1, 3);
    g.extend([0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
    assert_eq!(pixels(&sgi(&g).unwrap()), [rgb(0x12, 0x56, 0x9A)]);
}

#[test]
fn sgi_rle_runs_and_literals() {
    // 4×1 灰度，一行：重复 3 次的 9，再一个字面的 5
    let mut f = sgi_head(1, 1, 4, 1, 1);
    let row = [3u8, 9, 0x81, 5, 0];
    f.extend(((512 + 8) as u32).to_be_bytes()); // 起点表
    f.extend((row.len() as u32).to_be_bytes()); // 长度表
    f.extend(row);
    assert_eq!(
        pixels(&sgi(&f).unwrap()),
        [rgb(9, 9, 9), rgb(9, 9, 9), rgb(9, 9, 9), rgb(5, 5, 5)]
    );
    // 起点指到文件外
    let mut g = f.clone();
    g[512..516].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(message(sgi(&g)).contains("截断"));
}

#[test]
fn sgi_gray_with_alpha_and_bad_headers() {
    let mut f = sgi_head(0, 1, 1, 1, 2);
    f.extend([200, 128]);
    assert_eq!(
        pixels(&sgi(&f).unwrap()),
        [Bitmap::from_rgba8(1, 1, &[200, 200, 200, 128]).px[0]]
    );
    let mut g = sgi_head(0, 1, 1, 1, 5);
    g.extend([0; 5]);
    assert!(message(sgi(&g)).contains("通道数"));
    let mut h = sgi_head(0, 1, 1, 1, 1);
    h[104..108].copy_from_slice(&1u32.to_be_bytes());
    assert!(message(sgi(&h)).contains("颜色表"));
}

// ---- Sun Raster ----

fn sun_head(w: u32, h: u32, depth: u32, kind: u32, map_kind: u32, map_len: u32) -> Vec<u8> {
    let mut v = Vec::new();
    for n in [0x59A6_6A95, w, h, depth, 0, kind, map_kind, map_len] {
        v.extend(n.to_be_bytes());
    }
    v
}

#[test]
fn sun_24_bit_is_bgr_unless_the_type_says_rgb() {
    let mut f = sun_head(1, 1, 24, 1, 0, 0);
    f.extend([30, 20, 10, 0]); // 一行补到 2 的倍数：3 字节 → 4 字节
    assert_eq!(pixels(&sun(&f).unwrap()), [rgb(10, 20, 30)]);
    let mut g = sun_head(1, 1, 24, 3, 0, 0);
    g.extend([10, 20, 30, 0]);
    assert_eq!(pixels(&sun(&g).unwrap()), [rgb(10, 20, 30)]);
}

#[test]
fn sun_32_bit_takes_the_first_byte_as_alpha_only_when_it_is_used() {
    // 第一个字节有非 0 的值：透明度（类型 3 是 A、R、G、B 的次序）
    let mut f = sun_head(2, 1, 32, 3, 0, 0);
    f.extend([0, 1, 2, 3, 255, 10, 20, 30]);
    assert_eq!(pixels(&sun(&f).unwrap()), [0, rgb(10, 20, 30)]);
    // 全是 0 的是填充，图像不透明
    let mut g = sun_head(2, 1, 32, 1, 0, 0);
    g.extend([0, 3, 2, 1, 0, 30, 20, 10]);
    assert_eq!(pixels(&sun(&g).unwrap()), [rgb(1, 2, 3), rgb(10, 20, 30)]);
}

#[test]
fn sun_palette_monochrome_and_rle() {
    // 8 位带调色板（2 种颜色）
    let mut f = sun_head(2, 1, 8, 1, 1, 6);
    f.extend([255, 0, 0, 255, 0, 0]); // R 段 [255, 0]、G 段 [0, 255]、B 段 [0, 0]
    f.extend([1, 0]);
    assert_eq!(pixels(&sun(&f).unwrap()), [rgb(0, 255, 0), rgb(255, 0, 0)]);
    // 1 位：1 是黑
    let mut m = sun_head(2, 1, 1, 1, 0, 0);
    m.extend([0b0100_0000, 0]);
    assert_eq!(
        pixels(&sun(&m).unwrap()),
        [rgb(255, 255, 255), rgb(0, 0, 0)]
    );
    // RLE：0x80 0x03 0x41 是四个 0x41；0x80 0x00 是字面的 0x80
    let mut r = sun_head(4, 1, 8, 2, 0, 0);
    r.extend([0x80, 3, 0x41]);
    assert_eq!(pixels(&sun(&r).unwrap()), [rgb(0x41, 0x41, 0x41); 4]);
    let mut e = sun_head(2, 1, 8, 2, 0, 0);
    e.extend([0x80, 0, 7]);
    assert_eq!(
        pixels(&sun(&e).unwrap()),
        [rgb(0x80, 0x80, 0x80), rgb(7, 7, 7)]
    );
}

#[test]
fn sun_broken_files_are_errors() {
    assert!(message(sun(&[0x59, 0xA6, 0x6A, 0x95])).contains("截断"));
    assert!(message(sun(&sun_head(1, 1, 16, 1, 0, 0))).contains("不支持"));
    let f = sun_head(4, 4, 8, 1, 0, 0);
    assert!(message(sun(&f)).contains("截断"));
    let g = sun_head(1, 1, 8, 1, 1, 9999);
    assert!(message(sun(&g)).contains("截断"));
}

// ---- XBM ----

#[test]
fn xbm_bits_run_low_to_high_and_one_is_black() {
    let text = b"#define t_width 10\n#define t_height 2\nstatic unsigned char t_bits[] = {\n 0x01, 0x02, 3,\n 0x00 };\n";
    let d = xbm(text).unwrap();
    let px = pixels(&d);
    // 第一行：0x01 → 第 0 个像素黑；第二个字节 0x02 → 第 9 个像素（第二字节的位 1）黑
    assert_eq!(px[0], rgb(0, 0, 0));
    assert_eq!(px[1], rgb(255, 255, 255));
    assert_eq!(px[9], rgb(0, 0, 0));
    // 第二行：3 → 前两个像素黑
    assert_eq!(
        &px[10..13],
        [rgb(0, 0, 0), rgb(0, 0, 0), rgb(255, 255, 255)]
    );
    assert!(message(xbm(b"#define a_width 8\n#define a_height 1\n{ 0x1FF };")).contains("看不懂"));
    assert!(message(xbm(b"#define a_width 8\n#define a_height 2\n{ 0x01 };")).contains("截断"));
    assert!(message(xbm(b"int x;")).contains("宽度"));
}

// ---- XPM ----

#[test]
fn xpm_colors_transparency_and_names() {
    let text = br##"/* XPM */
static char * t[] = {
"3 2 4 1",
"  c None",
". c #FF0000",
"x c #0F0 s ignored",
"o m white c light gray",
" .x",
"o.o"
};"##;
    let d = xpm(text).unwrap();
    let px = pixels(&d);
    assert_eq!(px[0], 0);
    assert_eq!(px[1], rgb(255, 0, 0));
    assert_eq!(px[2], rgb(0, 255, 0));
    // 多个单词的颜色名：“light gray” 去掉空格后认得
    assert_eq!(px[3], rgb(211, 211, 211));
}

#[test]
fn xpm_color_values() {
    assert_eq!(xpm_color("#FFF"), Some([255, 255, 255, 255]));
    assert_eq!(xpm_color("#80FF00"), Some([128, 255, 0, 255]));
    assert_eq!(xpm_color("#FFFF80008000"), Some([255, 128, 128, 255]));
    assert_eq!(xpm_color("#FFF800800"), Some([255, 128, 128, 255]));
    assert_eq!(xpm_color("gray50"), Some([128, 128, 128, 255]));
    assert_eq!(xpm_color("Dark Gray"), Some([169, 169, 169, 255]));
    assert_eq!(xpm_color("None"), Some([0; 4]));
    assert_eq!(xpm_color("gray101"), None);
    assert_eq!(xpm_color("#12"), None);
    assert_eq!(xpm_color("#ééé"), None);
    assert_eq!(xpm_color("papayawhip"), None);
}

#[test]
fn xpm_two_characters_per_pixel_and_errors() {
    let text = b"/* XPM */\n\"2 1 2 2\",\"aa c #000000\",\"bb c #FFFFFF\",\"aabb\"";
    assert_eq!(
        pixels(&xpm(text).unwrap()),
        [rgb(0, 0, 0), rgb(255, 255, 255)]
    );
    assert!(message(xpm(b"/* XPM */\n\"2 1 2 2\",\"aa c #000000\"")).contains("截断"));
    assert!(
        message(xpm(b"/* XPM */\n\"1 1 1 1\",\"a c papayawhip\",\"a\"")).contains("papayawhip")
    );
    assert!(message(xpm(b"/* XPM */\n\"1 1 1 1\",\"a c #000\",\"b\"")).contains("没有定义"));
    assert!(message(xpm(b"/* XPM */\n\"x\"")).contains("文件头"));
}

// ---- WBMP ----

#[test]
fn wbmp_one_is_white_and_sizes_may_take_several_bytes() {
    let f = [0, 0, 3, 2, 0b1010_0000, 0b0100_0000];
    assert_eq!(
        pixels(&wbmp(&f).unwrap()),
        [
            rgb(255, 255, 255),
            rgb(0, 0, 0),
            rgb(255, 255, 255),
            rgb(0, 0, 0),
            rgb(255, 255, 255),
            rgb(0, 0, 0)
        ]
    );
    // 宽度 130 = 0x81 0x02
    let mut g = vec![0, 0, 0x81, 0x02, 1];
    g.extend(vec![0xFF; 17]);
    let d = wbmp(&g).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (130, 1));
    assert!(message(wbmp(&[0, 0, 8])).contains("截断"));
    assert!(message(wbmp(&[1, 0, 8, 8])).contains("0 型"));
}

// ---- 认格式 ----

#[test]
fn sniffing() {
    let mut pcx = vec![0x0A, 5, 1, 8];
    pcx.resize(128, 0);
    assert_eq!(sniff(&pcx, None), Some(Format::Pcx));
    assert_eq!(sniff(&pcx[..100], None), None);
    assert_eq!(sniff(&[0x01, 0xDA, 1, 2, 0], None), Some(Format::Sgi));
    assert_eq!(sniff(&[0x59, 0xA6, 0x6A, 0x95], None), Some(Format::Sun));
    assert_eq!(sniff(b"/* XPM */ static", None), Some(Format::Xpm));
    assert_eq!(sniff(b"#define a_width 1", Some("xbm")), Some(Format::Xbm));
    assert_eq!(sniff(b"#define a_width 1", Some("h")), None);
    assert_eq!(sniff(&[0, 0, 8, 8], Some("wbmp")), Some(Format::Wbmp));
    // 与图标、TGA 的头撞不上
    assert_eq!(sniff(&[0, 0, 1, 0, 1, 0], Some("ico")), None);
    assert_eq!(sniff(b"", None), None);
}
