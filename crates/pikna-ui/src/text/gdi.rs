//! Windows：界面文字交给系统的 GDI 栅格化。
//!
//! ab_glyph 画出来的字形是“没有提示”（hinting）的：横竖笔画不对着像素格，小字号下整段文字发虚、发灰。
//! 系统的 GDI 会用字体里自带的提示与 ClearType，笔画贴着像素格走，看起来与原生程序一模一样，
//! 用户在“调整 ClearType 文本”里的选择（开、关、灰度）也一并生效，这是我们自己没法仿的。
//!
//! 做法：在一块 32 位的内存位图（DIB）上，用白色把一个字符写到黑底上。此时位图里每个像素的红、绿、
//! 蓝三个字节，就是这个字符落在该像素三个子像素上的覆盖率（灰度渲染时三个相等）。取出来缓存，
//! 之后与 ab_glyph 的字形一样用来合成：窗口缓冲区由我们自己持有，GDI 只负责出“字形的模样”。
//!
//! 字体按族名（“Microsoft YaHei UI”）而不是文件找：系统里没有某个族时 GDI 会悄悄换一个别的字体，
//! 所以创建后要核对实际用上的族名，对不上就当没有这个字体，交给后面的候选或 ab_glyph。
//! 全部是 BMP 以内的字符；BMP 之外的（emoji 之类）本来就没有候选字体能画，交还 ab_glyph。

use std::collections::HashMap;
use std::ptr;

use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
    GetCharWidth32W, GetGlyphIndicesW, GetTextFaceW, GetTextMetricsW, SelectObject, SetBkMode,
    SetTextAlign, SetTextColor, TextOutW, ANTIALIASED_QUALITY, BITMAPINFO, BI_RGB,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DEFAULT_QUALITY, DIB_RGB_COLORS,
    FF_DONTCARE, FW_NORMAL, GDI_ERROR, GGI_MARK_NONEXISTING_GLYPHS, HBITMAP, HDC, HFONT, HGDIOBJ,
    OUT_TT_ONLY_PRECIS, TA_BASELINE, TA_LEFT, TEXTMETRICW, TRANSPARENT,
};

/// 一个字符栅格化的结果。
pub(super) struct Rendered {
    pub w: usize,
    pub h: usize,
    /// 蒙版左上角相对笔位（基线上的字形原点）的偏移；`top` 向上为负。
    pub left: i32,
    pub top: i32,
    pub advance: i32,
    /// 蒙版是不是 LCD 子像素的：是则每像素三个字节（红、绿、蓝的覆盖率），否则每像素一个字节。
    pub lcd: bool,
    pub coverage: Vec<u8>,
}

/// 一个创建好的字体：句柄与它的度量。
struct Font {
    handle: HFONT,
    /// 行高（含外部行距）与基线到行顶的距离，像素。
    height: i32,
    ascent: i32,
}

/// 写字用的内存位图：自顶向下的 32 位 DIB，像素字节依次是 B、G、R、（不用的）A。
struct Surface {
    bitmap: HBITMAP,
    bits: *mut u8,
    w: i32,
    h: i32,
}

pub(super) struct Gdi {
    dc: HDC,
    /// 候选字体族名（UTF-16，以 NUL 结尾），按优先级排列。
    faces: Vec<Vec<u16>>,
    /// （族序号，em）→ 字体；`None` 表示系统里没有这个族（已经试过，不再试）。
    fonts: HashMap<(usize, u32), Option<Font>>,
    surface: Option<Surface>,
    /// 现在选在 DC 里的字体。
    selected: Option<(usize, u32)>,
    /// DC 自带的字体与位图：销毁前要选回去，选在 DC 里的对象是删不掉的。
    stock_font: HGDIOBJ,
    stock_bitmap: HGDIOBJ,
    /// 传给 `CreateFontW` 的渲染质量：默认的跟随系统设置（ClearType、灰度或不平滑），也可以强制灰度。
    quality: u32,
    /// 要一个不存在的族时，GDI 换上的那个默认字体的族名；没探出来则为 `None`。见 [`Gdi::create`]。
    substitute: Option<String>,
}

impl Gdi {
    /// `faces` 是候选字体族名；`gray` 为真时不用 ClearType，一律灰度抗锯齿。
    /// 只在失败（建不出内存 DC）时返回 `None`；族在不在系统里等到用的时候才知道。
    pub fn new(faces: &[&str], gray: bool) -> Option<Self> {
        // SAFETY: 空句柄表示“与屏幕兼容”；返回的 DC 归本结构所有，`Drop` 里销毁。
        let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
        if dc.is_null() {
            return None;
        }
        // SAFETY: `dc` 是刚创建的有效 DC；以下只是设置它的绘制状态。白字、透明底、按基线对齐：
        // 之后每个字都是白色写在清零的位图上，位图里的值就是覆盖率。
        unsafe {
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FF_FFFF); // theme: semantic
            SetTextAlign(dc, TA_LEFT | TA_BASELINE);
        }
        let mut gdi = Self {
            dc,
            faces: faces
                .iter()
                .map(|f| f.encode_utf16().chain([0]).collect())
                .collect(),
            fonts: HashMap::new(),
            surface: None,
            selected: None,
            stock_font: ptr::null_mut(),
            stock_bitmap: ptr::null_mut(),
            quality: u32::from(if gray {
                ANTIALIASED_QUALITY
            } else {
                DEFAULT_QUALITY
            }),
            substitute: None,
        };
        gdi.substitute = gdi.probe_substitute();
        Some(gdi)
    }

    /// 要一个不可能存在的族，看系统换上的默认字体叫什么。
    fn probe_substitute(&mut self) -> Option<String> {
        let name: Vec<u16> = "Pikna-no-such-font".encode_utf16().chain([0]).collect();
        let (handle, previous, got, _) = self.open(&name, 16)?;
        // SAFETY: 把原来选着的对象选回去，刚创建的字体才删得掉。
        unsafe {
            SelectObject(self.dc, previous);
            DeleteObject(handle);
        }
        Some(got)
    }

    /// 第一个系统里真有的候选字体的（行高，基线到行顶的距离）；一个都没有则为 `None`。
    pub fn metrics(&mut self, em: u32) -> Option<(i32, i32)> {
        (0..self.faces.len()).find_map(|face| self.select(face, em))
    }

    /// 栅格化一个字符：依次问各个候选字体，用第一个真有这个字的。都没有（或在 BMP 之外）为 `None`。
    pub fn render(&mut self, c: char, em: u32) -> Option<Rendered> {
        let unit = u16::try_from(u32::from(c)).ok()?;
        for face in 0..self.faces.len() {
            if self.select(face, em).is_some() && self.has_glyph(unit) {
                return self.draw(unit, em);
            }
        }
        None
    }

    /// 创建（第一次时）并选入 `(face, em)` 的字体，返回它的（行高，基线到行顶的距离）。
    fn select(&mut self, face: usize, em: u32) -> Option<(i32, i32)> {
        let key = (face, em);
        if !self.fonts.contains_key(&key) {
            let font = self.create(face, em);
            self.fonts.insert(key, font);
        }
        let font = self.fonts.get(&key)?.as_ref()?;
        if self.selected != Some(key) {
            // SAFETY: `dc` 与 `font.handle` 都是本结构创建的、还活着的 GDI 对象。
            let old = unsafe { SelectObject(self.dc, font.handle) };
            if self.selected.is_none() {
                self.stock_font = old;
            }
            self.selected = Some(key);
        }
        Some((font.height, font.ascent))
    }

    /// 按族名创建字体并选进 DC，返回（字体，DC 原来选着的对象，系统实际用上的族名，度量）。
    /// 族名是 GDI 报的，不一定是我们要的那个：见 [`Gdi::create`]。
    fn open(&self, name: &[u16], em: i32) -> Option<(HFONT, HGDIOBJ, String, TEXTMETRICW)> {
        // SAFETY: `name` 以 NUL 结尾；其余都是整数。字高取负：按“字符高度”（em）而不是“格高”算，
        // 与 ab_glyph 那边的字号是同一个意思。只要 TrueType 字体，免得 GDI 退到点阵字体。
        let handle = unsafe {
            CreateFontW(
                -em,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_TT_ONLY_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                self.quality,
                u32::from(DEFAULT_PITCH | FF_DONTCARE),
                name.as_ptr(),
            )
        };
        if handle.is_null() {
            return None;
        }
        // SAFETY: 把新字体选进 DC，才能查它实际是哪个族、度量是多少；返回的是原来选着的对象。
        let previous = unsafe { SelectObject(self.dc, handle) };
        let mut buf = [0u16; 64];
        // SAFETY: 缓冲区长度如实传入；GDI 最多写这么多个 UTF-16 单元（含结尾的 NUL）。
        let n = unsafe { GetTextFaceW(self.dc, buf.len() as i32, buf.as_mut_ptr()) };
        let len = usize::try_from(n)
            .unwrap_or(0)
            .saturating_sub(1)
            .min(buf.len());
        let got = String::from_utf16_lossy(&buf[..len]);
        let mut tm = TEXTMETRICW::default();
        // SAFETY: `tm` 是可写的、大小正确的结构。
        if unsafe { GetTextMetricsW(self.dc, &mut tm) } == 0 {
            // SAFETY: 把原来的选回去，刚创建的字体才删得掉。
            unsafe {
                SelectObject(self.dc, previous);
                DeleteObject(handle);
            }
            return None;
        }
        Some((handle, previous, got, tm))
    }

    /// 创建字体，并核对系统有没有悄悄换成别的：GDI 找不到族时不报错，而是换一个默认字体
    /// （这台电脑上是 Arial）。所以先拿一个不可能存在的族名探一下，看系统“换”出来的是谁。
    /// 之后某个族实际用上的名字，要么就是我们要的（忽略大小写），要么至少不是那个默认字体——
    /// 后一种情况是系统自己的本地化名：中文系统上微软雅黑报“微软雅黑”、宋体报“宋体”。
    /// 创建成功时字体已经选在 DC 里。
    fn create(&mut self, face: usize, em: u32) -> Option<Font> {
        let height = i32::try_from(em).ok().filter(|&e| e > 0)?;
        let (handle, previous, got, tm) = self.open(&self.faces[face], height)?;
        let want = String::from_utf16_lossy(&self.faces[face][..self.faces[face].len() - 1]);
        // 没探出来默认字体是谁（`substitute` 为 `None`）时，保险起见只认名字完全对得上的。
        let substituted = self
            .substitute
            .as_deref()
            .is_none_or(|s| s.eq_ignore_ascii_case(&got));
        if substituted && !got.eq_ignore_ascii_case(&want) {
            // 系统换成了别的字体：不要它。先把原来的选回去，选着的字体是删不掉的。
            // SAFETY: `previous` 是 DC 原来选着的对象，`handle` 是刚创建的字体。
            unsafe {
                SelectObject(self.dc, previous);
                DeleteObject(handle);
            }
            return None;
        }
        // 创建成功就留在 DC 里；这是第一个选进去的字体时，`previous` 是 DC 自带的那个。
        if self.selected.is_none() {
            self.stock_font = previous;
        }
        self.selected = Some((face, em));
        Some(Font {
            handle,
            height: tm.tmHeight + tm.tmExternalLeading,
            ascent: tm.tmAscent,
        })
    }

    /// 选在 DC 里的字体有没有这个字的字形（“缺字框”不算）。
    fn has_glyph(&self, unit: u16) -> bool {
        let mut index = 0u16;
        // SAFETY: 传入一个 UTF-16 单元，写出一个字形序号，两个指针都指向局部变量。
        let r =
            unsafe { GetGlyphIndicesW(self.dc, &unit, 1, &mut index, GGI_MARK_NONEXISTING_GLYPHS) };
        r != GDI_ERROR as u32 && index != 0xFFFF
    }

    /// 把位图准备到至少 `w`×`h`：不够大才重建，同一次运行里只会长大。
    fn ensure_surface(&mut self, w: i32, h: i32) -> Option<()> {
        if self.surface.as_ref().is_some_and(|s| s.w >= w && s.h >= h) {
            return Some(());
        }
        let (w, h) = match &self.surface {
            Some(s) => (w.max(s.w), h.max(s.h)),
            None => (w, h),
        };
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h; // 负数：自顶向下
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits = ptr::null_mut();
        // SAFETY: `info` 描述一块 `w`×`h`、32 位的 DIB；GDI 把像素内存的地址写进 `bits`，
        // 内存随位图一起销毁。
        let bitmap = unsafe {
            CreateDIBSection(
                self.dc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                ptr::null_mut(),
                0,
            )
        };
        if bitmap.is_null() || bits.is_null() {
            return None;
        }
        // SAFETY: 把新位图选进 DC，之后的绘制都落在它上面；旧位图先选走再删。
        unsafe {
            let previous = SelectObject(self.dc, bitmap);
            match self.surface.take() {
                Some(old) => {
                    DeleteObject(old.bitmap);
                }
                None => self.stock_bitmap = previous,
            }
        }
        self.surface = Some(Surface {
            bitmap,
            bits: bits.cast(),
            w,
            h,
        });
        Some(())
    }

    /// 在选着的字体下画一个字（调用前 `has_glyph` 已确认有字形），取回覆盖率。
    fn draw(&mut self, unit: u16, em: u32) -> Option<Rendered> {
        let (font_h, ascent) = self.metrics_of_selected()?;
        let mut advance = 0i32;
        // SAFETY: 查一个字符的步进，结果写进局部变量。
        if unsafe { GetCharWidth32W(self.dc, u32::from(unit), u32::from(unit), &mut advance) } == 0
        {
            return None;
        }
        // 笔位的左边、基线的上边各留一个 em 的余地，装得下伸出去的笔画与 ClearType 滤波多出来的那一格。
        let em = em as i32;
        let (x0, y0) = (em, ascent + em);
        let (sw, sh) = (x0 + advance.max(0) + em, y0 + (font_h - ascent).max(0) + em);
        self.ensure_surface(sw, sh)?;
        let s = self.surface.as_ref()?;
        let stride = s.w as usize;
        // 先清零：上一个字留下的东西不能带进来。
        for row in 0..sh as usize {
            // SAFETY: `row < sh <= s.h`、`sw <= s.w`，这一段落在位图的像素内存里；上一次的绘制已经
            // `GdiFlush` 过，GDI 此刻不会再写它。
            unsafe { ptr::write_bytes(s.bits.add(row * stride * 4), 0, sw as usize * 4) };
        }
        // SAFETY: 一个 UTF-16 单元；坐标在位图内（上面留足了余地）。
        unsafe {
            TextOutW(self.dc, x0, y0, &unit, 1);
            // GDI 的绘制是批处理的，读位图之前必须冲出去。
            GdiFlush();
        }
        // SAFETY: 位图至少有 `stride * sh` 个像素；绘制已经冲出，之后只读。
        let pixels =
            unsafe { std::slice::from_raw_parts(s.bits.cast::<u32>(), stride * sh as usize) };
        Some(collect(
            pixels,
            stride,
            sw as usize,
            sh as usize,
            x0,
            y0,
            advance,
        ))
    }

    /// 选着的字体的度量（`select` 刚用过，一定在缓存里）。
    fn metrics_of_selected(&self) -> Option<(i32, i32)> {
        let font = self.fonts.get(&self.selected?)?.as_ref()?;
        Some((font.height, font.ascent))
    }
}

/// 从位图（`stride` 个像素一行，只看左上角 `sw`×`sh`）里量出字形的范围，取出覆盖率。
/// `(x0, y0)` 是写字时的笔位；三个分量处处相等的（灰度渲染）压成每像素一个字节。
fn collect(
    pixels: &[u32],
    stride: usize,
    sw: usize,
    sh: usize,
    x0: i32,
    y0: i32,
    advance: i32,
) -> Rendered {
    const INK: u32 = 0x00FF_FFFF; // theme: semantic
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..sh {
        for x in 0..sw {
            if pixels[y * stride + x] & INK != 0 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x == usize::MAX {
        // 空格之类没有墨迹的字符：只占位
        return Rendered {
            w: 0,
            h: 0,
            left: 0,
            top: 0,
            advance,
            lcd: false,
            coverage: Vec::new(),
        };
    }
    let (w, h) = (max_x - min_x + 1, max_y - min_y + 1);
    let mut gray = true;
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let p = pixels[y * stride + x];
            let (r, g, b) = ((p >> 16) as u8, (p >> 8) as u8, p as u8);
            gray &= r == g && g == b;
            rgb.extend_from_slice(&[r, g, b]);
        }
    }
    let coverage = if gray {
        rgb.chunks_exact(3).map(|p| p[0]).collect()
    } else {
        rgb
    };
    Rendered {
        w,
        h,
        left: min_x as i32 - x0,
        top: min_y as i32 - y0,
        advance,
        lcd: !gray,
        coverage,
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        // SAFETY: 选在 DC 里的对象删不掉，所以先把 DC 自带的字体与位图选回去；
        // 所有句柄都是本结构创建的，且只在这里释放一次。
        unsafe {
            if !self.stock_font.is_null() {
                SelectObject(self.dc, self.stock_font);
            }
            if !self.stock_bitmap.is_null() {
                SelectObject(self.dc, self.stock_bitmap);
            }
            for font in self.fonts.values().flatten() {
                DeleteObject(font.handle);
            }
            if let Some(s) = self.surface.take() {
                DeleteObject(s.bitmap);
            }
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 系统里几乎一定有的西文字体族。
    const LATIN: &[&str] = &["Segoe UI", "Arial", "Tahoma"];

    fn latin() -> Option<Gdi> {
        let mut g = Gdi::new(LATIN, false)?;
        g.metrics(16).map(|_| g)
    }

    #[test]
    fn metrics_are_plausible_and_every_size_has_its_own() {
        let Some(mut g) = latin() else {
            eprintln!("系统里没有常见的西文字体，跳过");
            return;
        };
        let (h16, a16) = g.metrics(16).unwrap();
        assert!((16..=26).contains(&h16), "行高 {h16}");
        assert!(a16 > 8 && a16 < h16, "基线 {a16} 行高 {h16}");
        let (h32, a32) = g.metrics(32).unwrap();
        assert!(
            h32 > h16 * 3 / 2 && a32 > a16 * 3 / 2,
            "放大一倍，度量也跟着大：{h32} {a32}"
        );
    }

    #[test]
    fn a_letter_has_ink_above_the_baseline_and_a_sensible_advance() {
        let Some(mut g) = latin() else {
            return;
        };
        let h = g.render('H', 16).expect("H 一定有字形");
        assert!(h.w > 3 && h.h > 6, "{}×{}", h.w, h.h);
        assert!(
            h.top < 0 && h.top + h.h as i32 <= 1,
            "大写字母立在基线上：top {} h {}",
            h.top,
            h.h
        );
        assert!((7..=16).contains(&h.advance), "步进 {}", h.advance);
        let per_px = if h.lcd { 3 } else { 1 };
        assert_eq!(h.coverage.len(), h.w * h.h * per_px);
        assert!(h.coverage.contains(&255), "笔画中间应当是满的");
        // 蒙版的四条边上都得有墨迹（范围是量出来的，不该留空边）
        let inked = |x: usize, y: usize| {
            h.coverage[(y * h.w + x) * per_px..][..per_px]
                .iter()
                .any(|&v| v != 0)
        };
        assert!((0..h.w).any(|x| inked(x, 0)), "上边");
        assert!((0..h.w).any(|x| inked(x, h.h - 1)), "下边");
        assert!((0..h.h).any(|y| inked(0, y)), "左边");
        assert!((0..h.h).any(|y| inked(h.w - 1, y)), "右边");
    }

    #[test]
    fn a_space_takes_room_but_draws_nothing() {
        let Some(mut g) = latin() else {
            return;
        };
        let sp = g.render(' ', 16).expect("空格有字形");
        assert_eq!((sp.w, sp.h), (0, 0));
        assert!(sp.coverage.is_empty());
        assert!(sp.advance > 2, "空格占位 {}", sp.advance);
    }

    #[test]
    fn a_letter_missing_from_every_candidate_is_left_to_the_fallback() {
        let Some(mut g) = latin() else {
            return;
        };
        assert!(g.render('\u{FFFF}', 16).is_none(), "非字符码位没有字形");
        assert!(g.render('😀', 16).is_none(), "BMP 之外的不管");
    }

    #[test]
    fn a_family_the_system_does_not_have_is_not_silently_replaced() {
        // GDI 找不到族时会悄悄换一个别的字体；不核对的话，这里会“成功”
        let mut g = Gdi::new(&["No Such Font Family 7"], false).expect("DC 建得出来");
        assert!(g.metrics(16).is_none());
        assert!(g.render('a', 16).is_none());
        // 缺的族排在前面，后面的候选照样能用
        if let Some(mut g) = Gdi::new(&["No Such Font Family 7", "Segoe UI", "Arial"], false) {
            if g.metrics(16).is_some() {
                assert!(g.render('a', 16).is_some());
            }
        }
    }

    #[test]
    fn gray_rendering_has_one_byte_per_pixel_and_still_has_ink() {
        let Some(mut g) = Gdi::new(LATIN, true) else {
            return;
        };
        if g.metrics(16).is_none() {
            return;
        }
        let a = g.render('a', 16).expect("a 一定有字形");
        assert!(!a.lcd, "灰度渲染不该出 LCD 蒙版");
        assert_eq!(a.coverage.len(), a.w * a.h);
        assert!(a.coverage.iter().any(|&v| v > 200));
    }

    #[test]
    fn the_surface_grows_for_large_sizes_without_leaving_ink_from_before() {
        let Some(mut g) = latin() else {
            return;
        };
        let small = g.render('I', 12).expect("I 有字形");
        let big = g.render('I', 48).expect("I 有字形");
        assert!(
            big.h > small.h * 2,
            "大号的字更高：{} 对 {}",
            big.h,
            small.h
        );
        // 再画回小号：和第一次一模一样（位图重建、清零都不影响结果）
        let again = g.render('I', 12).expect("I 有字形");
        assert_eq!(
            (again.w, again.h, again.left, again.top),
            (small.w, small.h, small.left, small.top)
        );
        assert_eq!(again.coverage, small.coverage);
    }
}
