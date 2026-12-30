//! 界面文字：按需加载系统字体，逐字形栅格化并缓存。
//!
//! - 字体文件内存映射、永不卸载：CJK 字体常有近 20 MB，整块读入既慢又占内存；
//!   映射后只有用到的页才会被系统调入（实测解析 < 1 ms，常驻增量不到 1 MB）。
//! - 第一次需要某个字体时才打开它；一直不画文字（多数时候都是）就不会碰字体文件。
//! - 候选字体按优先级排列，缺字的字符依次往后找，所有字体都没有才画第一个字体的“缺字框”。
//!   界面是中文时中日韩字体排在前面，其他语言则先用西文字体（原因见 `ordered`）。
//! - 排版只做最简单的从左到右：字形原点取整，不做字距调整、连字与双向文字。
//! - Windows 上字形优先交给系统的 GDI 栅格化（`gdi` 模块）：带字体自己的提示与 ClearType，
//!   小字号下比 ab_glyph 的无提示轮廓清晰得多，宽度、行高也与原生程序一致。系统没有对应的字体族、
//!   字体没有这个字、或设了 `PIKNA_TEXT=builtin` 时，照旧用 ab_glyph。其他系统默认用 ab_glyph；
//!   Linux 另有默认关闭的实验性 skrifa 提示栅格化路径（#54）。

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use memmap2::Mmap;

use super::canvas::Canvas;

static CJK_FIRST: AtomicBool = AtomicBool::new(true);

thread_local! {
    static CJK_FIRST_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Returns whether CJK fonts are currently prioritized ahead of Latin fallback faces.
pub fn cjk_first() -> bool {
    CJK_FIRST_OVERRIDE
        .with(Cell::get)
        .unwrap_or_else(|| CJK_FIRST.load(Ordering::Relaxed))
}

/// Set process-wide font fallback priority (`true` for CJK-first, `false` for Latin-first).
pub fn set_cjk_first(on: bool) {
    CJK_FIRST.store(on, Ordering::Relaxed);
}

/// Temporarily override font fallback priority on the current thread.
pub fn with_cjk_first<R>(on: bool, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CJK_FIRST_OVERRIDE.with(|o| o.set(self.0));
        }
    }
    let _restore = Restore(CJK_FIRST_OVERRIDE.with(|o| o.replace(Some(on))));
    f()
}

/// Returns `true` for CJK ideographs, kana, fullwidth forms, and CJK punctuation
/// where line wrapping may break between characters without spaces.
/// Hangul is excluded because Korean separates words with spaces.
pub fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{2E80}'..='\u{2FDF}'    // radicals
        | '\u{3000}'..='\u{303F}'  // CJK symbols and punctuation
        | '\u{3040}'..='\u{30FF}'  // hiragana and katakana
        | '\u{3100}'..='\u{312F}'  // bopomofo
        | '\u{31F0}'..='\u{31FF}'  // katakana phonetic extensions
        | '\u{3200}'..='\u{33FF}'  // enclosed CJK letters and compatibility
        | '\u{3400}'..='\u{4DBF}'  // extension A
        | '\u{4E00}'..='\u{9FFF}'  // unified ideographs
        | '\u{F900}'..='\u{FAFF}'  // compatibility ideographs
        | '\u{FE30}'..='\u{FE4F}'  // compatibility forms
        | '\u{FF00}'..='\u{FFEF}'  // halfwidth and fullwidth forms
    )
}

#[allow(unused_imports)]
use Cow as _;

#[cfg(windows)]
mod gdi;
mod raster_slot;
#[cfg(all(target_os = "linux", feature = "text-hinting"))]
mod skrifa_hint;

/// 打开了的字体：ab_glyph 的解析结果与原始字节（整形要给 harfrust）。
#[cfg_attr(not(feature = "shaping"), allow(dead_code))]
struct Face {
    font: FontRef<'static>,
    bytes: &'static [u8],
    index: u32,
    /// harfrust 的字体对象，第一次整形时才建。
    #[cfg(feature = "shaping")]
    hr: Option<harfrust::Font>,
}

enum Slot {
    Pending(PathBuf, u32),
    /// 装箱避免撑大整个枚举。
    Ready(Box<Face>),
    /// 文件不存在或解析失败。
    Unusable,
}

struct Glyph {
    w: usize,
    h: usize,
    /// 蒙版左上角相对笔位（基线上的字形原点）的偏移；`top` 向上为负。
    left: i32,
    top: i32,
    advance: i32,
    /// 蒙版是不是 LCD 子像素的：是则每像素三个字节（红、绿、蓝的覆盖率），否则每像素一个字节。
    lcd: bool,
    coverage: Vec<u8>,
}

/// 一行文字栅格化后的灰度蒙版：每像素一个 0..=255 的覆盖率。
/// `(x, y)` 是蒙版左上角相对“行框左上角”的偏移；字形长出逻辑行框时它是负数。
/// 蒙版总是装下整行的逻辑宽度与行高（连同字形伸出去的部分），调用方按行框摆位置即可。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMask {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub coverage: Vec<u8>,
}

impl TextMask {
    /// 裁掉四边全透明的行与列：九宫格位置按看得见的墨迹算，行框里的空白不占边距。
    /// 全是透明（空文字、字体缺字形）时是 `None`。
    pub fn trimmed(self) -> Option<TextMask> {
        if self.coverage.len() < self.w.saturating_mul(self.h) || self.w == 0 || self.h == 0 {
            return None;
        }
        let row_used = |y: usize| (0..self.w).any(|x| self.coverage[y * self.w + x] != 0);
        let col_used = |x: usize| (0..self.h).any(|y| self.coverage[y * self.w + x] != 0);
        let top = (0..self.h).find(|&y| row_used(y))?;
        let bottom = (top..self.h).rev().find(|&y| row_used(y))?;
        let left = (0..self.w).find(|&x| col_used(x))?;
        let right = (left..self.w).rev().find(|&x| col_used(x))?;
        let (w, h) = (right - left + 1, bottom - top + 1);
        let mut coverage = Vec::with_capacity(w * h);
        for y in top..=bottom {
            let row = y * self.w + left;
            coverage.extend_from_slice(&self.coverage[row..row + w]);
        }
        Some(TextMask {
            x: 0,
            y: 0,
            w,
            h,
            coverage,
        })
    }
}
/// 界面与命令行里的文字输入都写不出真的换行（输入框是单行的，shell 里换行难打）：
/// `\n` 两个字符在所有写文字到图上的入口（标注、水印、批量、命令行）统一是换行的写法，
/// 与 ImageMagick 一类工具的约定一致；文字里真的换行（shell 引用里打得出来的）同样断开。
pub fn unescape_newlines(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains("\\n") {
        std::borrow::Cow::Owned(s.replace("\\n", "\n"))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

pub struct Text {
    family: FontFamily,
    slots: Vec<Slot>,
    glyphs: HashMap<(char, u32), Rc<Glyph>>,
    /// 整形后的字形缓存：（字体槽，字形号，字号）。整形默认走 ab_glyph 栅格化。
    #[cfg(feature = "shaping")]
    shaped: HashMap<(usize, u16, u32), Rc<Glyph>>,
    /// ab_glyph 覆盖率的查找表。默认是恒等表；实验环境变量要求压暗细笔画时才不是。
    coverage: [u8; 256],
    /// Windows：系统的字形栅格化器；`None` 表示不用（环境变量关掉了，或建不出来）。
    #[cfg(windows)]
    gdi: Option<gdi::Gdi>,
    /// Experimental hinted skrifa rasterization on Linux; off unless the hidden opt-in asks for it.
    #[cfg(all(target_os = "linux", feature = "text-hinting"))]
    hinting: Option<skrifa_hint::Hinting>,
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

/// 一行整形排版的结果：视觉顺序的（笔位 x，基线 y 位移，字形）与整行宽度。
type ShapedLine = (Vec<(i32, i32, Rc<Glyph>)>, i32);

/// Selectable font families for rich text annotations (matching Snipaste's font dropdown).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum FontFamily {
    #[default]
    Sans,
    Serif,
    Hei,
    Kai,
    Mono,
    Latin,
}

impl FontFamily {
    pub const ALL: [FontFamily; 6] = [
        FontFamily::Sans,
        FontFamily::Serif,
        FontFamily::Hei,
        FontFamily::Kai,
        FontFamily::Mono,
        FontFamily::Latin,
    ];

    pub fn index(self) -> usize {
        match self {
            FontFamily::Sans => 0,
            FontFamily::Serif => 1,
            FontFamily::Hei => 2,
            FontFamily::Kai => 3,
            FontFamily::Mono => 4,
            FontFamily::Latin => 5,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % Self::ALL.len()]
    }

    /// Native face name shown in the toolbar dropdown and tooltip.
    pub fn display_name(self) -> &'static str {
        #[cfg(windows)]
        {
            match self {
                FontFamily::Sans => "Microsoft YaHei UI",
                FontFamily::Serif => "SimSun",
                FontFamily::Hei => "SimHei",
                FontFamily::Kai => "KaiTi",
                FontFamily::Mono => "Consolas",
                FontFamily::Latin => "Arial",
            }
        }
        #[cfg(target_os = "macos")]
        {
            match self {
                FontFamily::Sans => "PingFang SC",
                FontFamily::Serif => "Songti SC",
                FontFamily::Hei => "Heiti SC",
                FontFamily::Kai => "Kaiti SC",
                FontFamily::Mono => "Menlo",
                FontFamily::Latin => "Helvetica",
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            match self {
                FontFamily::Sans => "Noto Sans CJK",
                FontFamily::Serif => "Noto Serif CJK",
                FontFamily::Hei => "WenQuanYi Micro Hei",
                FontFamily::Kai => "AR PL UKai",
                FontFamily::Mono => "DejaVu Sans Mono",
                FontFamily::Latin => "DejaVu Sans",
            }
        }
    }
}

impl Text {
    /// 只列出候选路径，不做任何文件访问。
    pub fn new() -> Self {
        Self::with_rasterizer(false, FontFamily::Sans)
    }

    /// 用于画进图像的文字：覆盖率必须表示 alpha，不能用依赖背景的 LCD 子像素渲染。
    /// Windows 上仍走同一批系统字体，只是让 GDI 出灰度；其他系统的 ab_glyph 本来就是灰度。
    pub fn new_gray() -> Self {
        Self::with_rasterizer(true, FontFamily::Sans)
    }

    /// Grayscale image text rasterizer prioritizing `family` ahead of the standard fallback stack.
    pub fn new_gray_family(family: FontFamily) -> Self {
        Self::with_rasterizer(true, family)
    }

    fn with_rasterizer(gray: bool, family: FontFamily) -> Self {
        #[cfg(not(windows))]
        let _ = gray;
        let mut slots = candidates_for(family);
        if slots.is_empty() {
            slots = candidates();
        }
        Self {
            family,
            slots: slots
                .into_iter()
                .map(|(path, index)| Slot::Pending(path, index))
                .collect(),
            glyphs: HashMap::new(),
            #[cfg(feature = "shaping")]
            shaped: HashMap::new(),
            coverage: coverage_lut(coverage_gamma(
                std::env::var(TEXT_GAMMA_VAR).ok().as_deref(),
            )),
            #[cfg(windows)]
            gdi: system_rasterizer_with_family(gray, family),
            #[cfg(all(target_os = "linux", feature = "text-hinting"))]
            hinting: skrifa_hint::Hinting::from_env(),
        }
    }

    /// 至少有一个字体可用。
    pub fn available(&mut self) -> bool {
        #[cfg(windows)]
        if self.gdi.as_mut().is_some_and(|g| g.metrics(16).is_some()) {
            return true;
        }
        (0..self.slots.len()).any(|i| self.font(i).is_some())
    }

    fn font(&mut self, i: usize) -> Option<&FontRef<'static>> {
        let pending = match &self.slots[i] {
            Slot::Pending(path, index) => Some((path.clone(), *index)),
            _ => None,
        };
        if let Some((path, index)) = pending {
            self.slots[i] = open(&path, index).map_or(Slot::Unusable, |f| Slot::Ready(Box::new(f)));
        }
        match &self.slots[i] {
            Slot::Ready(f) => Some(&f.font),
            _ => None,
        }
    }

    /// 第一个可用的字体（负责行高与基线）。
    fn primary(&mut self) -> Option<&FontRef<'static>> {
        let i = (0..self.slots.len()).find(|&i| self.font(i).is_some())?;
        self.font(i)
    }

    /// 行高与基线到行顶的距离（像素）；没有字体时按字号估算。
    pub fn metrics(&mut self, em: u32) -> (i32, i32) {
        #[cfg(windows)]
        if let Some(m) = self.gdi.as_mut().and_then(|g| g.metrics(em)) {
            return m;
        }
        match self.primary() {
            Some(font) => {
                let s = font.as_scaled(px_scale(font, em as f32));
                (
                    (s.ascent() - s.descent() + s.line_gap()).ceil() as i32,
                    s.ascent().round() as i32,
                )
            }
            None => (em as i32 * 5 / 4, em as i32),
        }
    }

    pub fn line_height(&mut self, em: u32) -> i32 {
        self.metrics(em).0
    }

    fn glyph(&mut self, c: char, em: u32) -> Option<Rc<Glyph>> {
        if let Some(g) = self.glyphs.get(&(c, em)) {
            return Some(g.clone());
        }
        let g = Rc::new(self.render(c, em)?);
        self.glyphs.insert((c, em), g.clone());
        Some(g)
    }

    fn render(&mut self, c: char, em: u32) -> Option<Glyph> {
        #[cfg(windows)]
        if let Some(g) = self.gdi.as_mut().and_then(|g| g.render(c, em)) {
            return Some(g.into());
        }
        let lut = self.coverage;
        let mut first_usable = None;
        for i in 0..self.slots.len() {
            let Some(font) = self.font(i) else { continue };
            let id = font.glyph_id(c);
            if id.0 != 0 {
                return raster_slot::rasterize_slot(self, i, id, em, &lut);
            }
            first_usable.get_or_insert(i);
        }
        raster_slot::rasterize_slot(self, first_usable?, GlyphId(0), em, &lut)
    }

    /// 字符的水平步进（像素）。
    fn advance(&mut self, c: char, em: u32) -> i32 {
        self.glyph(c, em).map_or(0, |g| g.advance)
    }

    pub fn width(&mut self, s: &str, em: u32) -> i32 {
        self.measure_str(s, em)
    }

    /// 把文字栅格化成灰度蒙版；空串与只有空白/控制字符的串返回 `None`。
    /// `\n` 是换行：逐行布局、行间按字体的行高对齐，行框宽取最宽的一行。
    /// 复杂文种走整形排版（界面文字同一条管线），整形不可用才回退逐字。
    pub fn mask(&mut self, s: &str, em: u32) -> Option<TextMask> {
        if !s.chars().any(|c| !c.is_control() && !c.is_whitespace()) {
            return None;
        }
        let (line_h, ascent) = self.metrics(em);
        // （笔位 x，基线 y 位移，字形）：逐字路径的 y 位移全是行号乘行高；整形路径再加 harfbuzz 的摆位。
        let mut glyphs: Vec<(i32, i32, Rc<Glyph>)> = Vec::new();
        let mut max_pen = 0;
        let mut lines = 0;
        for (li, line) in s.split('\n').enumerate() {
            lines = li + 1;
            // 粘贴来的 Windows 行尾：\r 是控制字符，逐字路径本来会滤掉，整形路径先摘掉
            let line = line.strip_suffix('\r').unwrap_or(line);
            let dy = li as i32 * line_h;
            let mut pen = 0;
            if let Some((laid, width)) = self.shaped_layout(line, em) {
                for (x, ys, g) in laid {
                    glyphs.push((x, ys + dy, g));
                }
                pen = width;
            } else {
                for ch in line.chars().filter(|c| !c.is_control()) {
                    let g = self.glyph(ch, em)?;
                    pen += g.advance;
                    glyphs.push((pen - g.advance, dy, g));
                }
            }
            max_pen = max_pen.max(pen);
        }
        if glyphs.is_empty() || max_pen <= 0 {
            return None;
        }
        // 逻辑行框（最宽行的全部步进、行数倍的行高）总在蒙版里；墨迹伸出去时再往外扩。
        let (mut min_x, mut min_y) = (0, 0);
        let (mut max_x, mut max_y) = (max_pen, line_h * lines as i32);
        for (x, ys, g) in &glyphs {
            if g.w > 0 {
                min_x = min_x.min(x + g.left);
                max_x = max_x.max(x + g.left + g.w as i32);
                min_y = min_y.min(ascent + ys + g.top);
                max_y = max_y.max(ascent + ys + g.top + g.h as i32);
            }
        }
        let (w, h) = (
            (max_x - min_x).max(0) as usize,
            (max_y - min_y).max(0) as usize,
        );
        if w == 0 || h == 0 {
            return None;
        }
        let mut coverage = vec![0u8; w * h];
        for (x, ys, g) in glyphs {
            if g.w == 0 {
                continue;
            }
            let dx = x + g.left - min_x;
            let dy = ascent + ys + g.top - min_y;
            for gy in 0..g.h {
                for gx in 0..g.w {
                    let si = gy * g.w + gx;
                    let cov = if g.lcd {
                        // 画进图像的蒙版理应是灰度；系统偏要回 LCD 时，取三个分量的平均，
                        // 不拿子像素覆盖率冒充 alpha。
                        let i = si * 3;
                        ((u32::from(g.coverage[i])
                            + u32::from(g.coverage[i + 1])
                            + u32::from(g.coverage[i + 2])
                            + 1)
                            / 3) as u8
                    } else {
                        g.coverage[si]
                    };
                    let di = (dy + gy as i32) as usize * w + (dx + gx as i32) as usize;
                    coverage[di] = coverage[di].max(cov);
                }
            }
        }
        Some(TextMask {
            x: min_x,
            y: min_y,
            w,
            h,
            coverage,
        })
    }

    /// 整形后的字形按（槽，字形号，字号）缓存；未缓存时栅格化。
    #[cfg(feature = "shaping")]
    fn shaped_glyph(&mut self, slot: usize, id: u16, em: u32) -> Option<Rc<Glyph>> {
        let key = (slot, id, em);
        if let Some(g) = self.shaped.get(&key) {
            return Some(g.clone());
        }
        let lut = self.coverage;
        let g = raster_slot::rasterize_slot(self, slot, GlyphId(id), em, &lut)?;
        let g = Rc::new(g);
        self.shaped.insert(key, g.clone());
        Some(g)
    }

    /// 槽的 harfrust 字体对象（克隆便宜，内部共享）。
    #[cfg(feature = "shaping")]
    fn hr_font(&mut self, i: usize) -> Option<harfrust::Font> {
        if matches!(self.slots[i], Slot::Pending(..)) {
            self.font(i)?;
        }
        match &mut self.slots[i] {
            Slot::Ready(f) => {
                if f.hr.is_none() {
                    f.hr = harfrust::Font::new(f.bytes, f.index);
                }
                f.hr.clone()
            }
            _ => None,
        }
    }

    /// 第一个收了这个字符的字体槽。
    #[cfg(feature = "shaping")]
    fn cover_slot(&mut self, c: char) -> Option<usize> {
        (0..self.slots.len()).find(|&i| self.font(i).is_some_and(|f| f.glyph_id(c).0 != 0))
    }

    /// 第一个能用的字体槽——所有字体都没有的字符归它（画缺字框，与逐字路径一致）。
    #[cfg(feature = "shaping")]
    fn first_usable(&mut self) -> Option<usize> {
        (0..self.slots.len()).find(|&i| self.font(i).is_some())
    }

    /// 按整形规则摆一行文字：双向算法分段，段内按首覆盖字体细分成同字体子段
    /// （与逐字回退同一套语义：每个字符都去它能去的第一个字体，段界因此与逐字画法
    /// 完全一致；组合符并入前一字符的子段，免得与基字拆开），子段交给 harfrust 整形。
    /// 返回视觉顺序的摆位，单位已换算成像素；失败返回 None 由调用方回退到逐字画法。
    #[cfg(feature = "shaping")]
    fn shape_line(&mut self, s: &str, em: u32) -> Option<Vec<PlacedGlyph>> {
        let bidi = unicode_bidi::BidiInfo::new(s, None);
        let para = bidi.paragraphs.first()?;
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        let mut out = Vec::new();
        for run in runs {
            let text = &s[run.clone()];
            if text.is_empty() {
                continue;
            }
            let dir = if levels[run.start].is_ltr() {
                harfrust::Direction::LeftToRight
            } else {
                harfrust::Direction::RightToLeft
            };
            let mut segs: Vec<(usize, usize, usize)> = Vec::new();
            let mut cur: Option<(usize, usize)> = None; // (slot, seg_start_byte)
            for (bi, ch) in text.char_indices() {
                let slot = match cur {
                    Some((sl, _)) if is_combining(ch) => Some(sl),
                    _ => self.cover_slot(ch).or_else(|| self.first_usable()),
                };
                match (cur, slot) {
                    (Some((cur_slot, _)), Some(sl)) if sl == cur_slot => {}
                    (Some((cur_slot, start)), sl) => {
                        segs.push((start, bi, cur_slot));
                        cur = sl.map(|sl| (sl, bi));
                    }
                    (None, Some(sl)) => cur = Some((sl, bi)),
                    (None, None) => {}
                }
            }
            if let Some((cur_slot, start)) = cur {
                segs.push((start, text.len(), cur_slot));
            }
            // RTL 段的子段要按视觉序（逆逻辑序）拼接：harfbuzz 只反转每个子段内部的
            // 字形，子段之间的次序还是逻辑序——不反转的话混排的标点、数字会落到行尾。
            if dir == harfrust::Direction::RightToLeft {
                segs.reverse();
            }
            for (start, end, slot) in segs {
                let sub = &text[start..end];
                let hr = self.hr_font(slot)?;
                let shaper = harfrust::ShaperFont::new(&hr);
                let mut buf = harfrust::Buffer::new();
                buf.push_str(sub);
                buf.set_direction(dir);
                buf.guess_segment_properties();
                harfrust::shape(&shaper, &mut buf, harfrust::ShapeOptions::new()).ok()?;
                let positions: Vec<_> = buf.glyph_positions().to_vec();
                let infos: Vec<_> = buf.glyph_infos().to_vec();
                let font = self.font(slot)?;
                let upem = font.units_per_em().unwrap_or(1000.0);
                let factor = em as f32 * font.height_unscaled() / (upem * upem);
                for (info, pos) in infos.iter().zip(positions.iter()) {
                    out.push((
                        slot,
                        info.glyph_id as u16,
                        pos.x_offset as f32 * factor,
                        pos.y_offset as f32 * factor,
                        pos.x_advance as f32 * factor,
                    ));
                }
            }
        }
        Some(out)
    }

    /// 整形排版一行文字：视觉顺序的（笔位 x，基线 y 位移，字形）与行宽。
    /// 不需要整形、或整形路上任何一步失败，都是 None——调用方回退逐字画法，行为不会更差。
    #[cfg(feature = "shaping")]
    fn shaped_layout(&mut self, s: &str, em: u32) -> Option<ShapedLine> {
        if !needs_shaping(s) {
            return None;
        }
        let placed = self.shape_line(s, em)?;
        if placed.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(placed.len());
        let mut pen = 0f32;
        for (slot, id, xoff, yoff, adv) in placed {
            let g = self.shaped_glyph(slot, id, em)?;
            out.push(((pen + xoff).round() as i32, -yoff.round() as i32, g));
            pen += adv;
        }
        Some((out, pen.round() as i32))
    }

    /// 没有整形特性时永远排不出来——调用方照常走逐字路径。
    #[cfg(not(feature = "shaping"))]
    fn shaped_layout(&mut self, _: &str, _: u32) -> Option<ShapedLine> {
        None
    }

    /// 一行文字的宽度：需要整形时按整形后的步进求和（只排版不栅格化），否则逐字步进。
    fn measure_str(&mut self, s: &str, em: u32) -> i32 {
        #[cfg(feature = "shaping")]
        if needs_shaping(s) {
            if let Some(placed) = self.shape_line(s, em) {
                return placed.iter().map(|g| g.4).sum::<f32>().round() as i32;
            }
        }
        s.chars()
            .filter(|c| !c.is_control())
            .map(|c| self.advance(c, em))
            .sum()
    }

    /// 在 `(x, y)`（行框左上角）处画一行文字，返回画出的宽度。
    pub fn draw(&mut self, c: &mut Canvas, x: i32, y: i32, s: &str, em: u32, color: u32) -> i32 {
        let baseline = y + self.metrics(em).1;
        if let Some((glyphs, width)) = self.shaped_layout(s, em) {
            for (gx, ys, g) in glyphs {
                if g.w > 0 {
                    let (gx, gy) = (x + gx + g.left, baseline + ys + g.top);
                    if g.lcd {
                        c.blit_lcd_mask(gx, gy, g.w, g.h, &g.coverage, color);
                    } else {
                        c.blit_mask(gx, gy, g.w, g.h, &g.coverage, color);
                    }
                }
            }
            return width;
        }
        let mut pen = x;
        for ch in s.chars().filter(|c| !c.is_control()) {
            let Some(g) = self.glyph(ch, em) else {
                continue;
            };
            if g.w > 0 {
                let (x, y) = (pen + g.left, baseline + g.top);
                if g.lcd {
                    c.blit_lcd_mask(x, y, g.w, g.h, &g.coverage, color);
                } else {
                    c.blit_mask(x, y, g.w, g.h, &g.coverage, color);
                }
            }
            pen += g.advance;
        }
        pen - x
    }

    /// 超宽时把中间换成省略号，保留开头与结尾（文件名的扩展名要留着）。
    pub fn ellipsize(&mut self, s: &str, em: u32, max_w: i32) -> String {
        ellipsize_middle(s, max_w, &mut |s| self.measure_str(s, em))
    }

    /// 按宽度折行：优先在空格处断开，没有空格（如中文）就在字符间断开。
    pub fn wrap(&mut self, s: &str, em: u32, max_w: i32) -> Vec<String> {
        wrap_lines(s, max_w, &mut |s| self.measure_str(s, em))
    }
}

/// 整形摆好的一个字形：（字体槽，字形号，相对笔位的 x 偏移，y 偏移，步进），单位像素。
/// y 偏移向上为正（harfbuzz 的惯例），落笔时从基线往下减。
#[cfg(feature = "shaping")]
type PlacedGlyph = (usize, u16, f32, f32, f32);

/// 需要整形的文字：连写的阿拉伯文、重排的印度各文种、上下叠加的泰文、
/// 从右到左的希伯来文，以及各类组合符。西文与中日韩走逐字快路。
#[cfg(feature = "shaping")]
fn needs_shaping(s: &str) -> bool {
    s.chars().any(|c| {
        is_combining(c)
            || (0x0590..=0x1CFF).contains(&(c as u32))
            || (0xFB50..=0xFEFF).contains(&(c as u32))
    })
}

/// 组合附加符号（元音符号、声调、鼻化符等，要叠在前一个字母上）。
#[cfg(feature = "shaping")]
fn is_combining(c: char) -> bool {
    let u = c as u32;
    (0x0300..=0x036F).contains(&u)
        || (0x1AB0..=0x1AFF).contains(&u)
        || (0x1DC0..=0x1DFF).contains(&u)
        || (0x20D0..=0x20FF).contains(&u)
        || (0xFE20..=0xFE2F).contains(&u)
}

/// 把“em 像素”换算成 ab_glyph 的 `PxScale`（后者按 ascent+descent 的总高度计）。
fn px_scale(font: &FontRef<'static>, em: f32) -> PxScale {
    let upem = font.units_per_em().unwrap_or(1000.0);
    PxScale::from(em * font.height_unscaled() / upem)
}

/// 实验环境变量：ab_glyph 路径的覆盖率伽马，百分数。100 是现状；35–99 让中间覆盖率变大、
/// 细笔画更实。故意不写进用户文档：这是给真机 A/B 截图用的，参数未定之前不是功能。
const TEXT_GAMMA_VAR: &str = "PIKNA_TEXT_GAMMA";

fn coverage_gamma(value: Option<&str>) -> u32 {
    value
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|v| (35..100).contains(v))
        .unwrap_or(100)
}

fn identity_lut() -> [u8; 256] {
    std::array::from_fn(|i| i as u8)
}

fn coverage_lut(percent: u32) -> [u8; 256] {
    if percent == 100 {
        return identity_lut();
    }
    let gamma = f64::from(percent) / 100.0;
    std::array::from_fn(|i| {
        let x = i as f64 / 255.0;
        (255.0 * x.powf(gamma)).round() as u8
    })
}

#[cfg(windows)]
impl From<gdi::Rendered> for Glyph {
    fn from(r: gdi::Rendered) -> Self {
        Self {
            w: r.w,
            h: r.h,
            left: r.left,
            top: r.top,
            advance: r.advance,
            lcd: r.lcd,
            coverage: r.coverage,
        }
    }
}

/// Windows: create the system glyph rasterizer, prepending `family` when non-default.
#[cfg(windows)]
fn system_rasterizer_with_family(gray: bool, family: FontFamily) -> Option<gdi::Gdi> {
    let mode = std::env::var("PIKNA_TEXT")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if mode == "builtin" {
        return None;
    }
    let cjk = [
        "Microsoft YaHei UI",
        "Microsoft YaHei",
        "Yu Gothic UI",
        "Malgun Gothic",
        "Microsoft JhengHei UI",
        "SimSun",
    ];
    let latin = ["Segoe UI", "Arial"];
    let mut faces: Vec<&str> = Vec::new();
    if family != FontFamily::Sans {
        faces.push(family.display_name());
        if family == FontFamily::Mono {
            faces.push("Courier New");
        }
    }
    if cjk_first() {
        faces.extend(cjk);
        faces.extend(latin);
    } else {
        faces.extend(latin);
        faces.extend(cjk);
    }
    faces.extend(["Nirmala UI", "Leelawadee UI"]);
    faces.push("Segoe UI Symbol");
    gdi::Gdi::new(&faces, gray || mode == "gray")
}

/// Candidate font files with `family` prioritized ahead of the standard fallback list.
fn candidates_for(family: FontFamily) -> Vec<(PathBuf, u32)> {
    let mut out: Vec<(PathBuf, u32)> = Vec::new();
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let dir = root.join("Fonts");
        let preferred: &[&str] = match family {
            FontFamily::Sans => &[],
            FontFamily::Serif => &["simsun.ttc", "times.ttf"],
            FontFamily::Hei => &["simhei.ttf"],
            FontFamily::Kai => &["simkai.ttf"],
            FontFamily::Mono => &["consola.ttf", "cour.ttf"],
            FontFamily::Latin => &["arial.ttf", "segoeui.ttf"],
        };
        for name in preferred {
            out.push((dir.join(name), 0));
        }
    }
    #[cfg(not(windows))]
    {
        let preferred: &[&str] = match family {
            FontFamily::Sans => &[],
            FontFamily::Serif => &[
                "/System/Library/Fonts/Supplemental/Songti.ttc",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            ],
            FontFamily::Hei => &[
                "/System/Library/Fonts/STHeiti Medium.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            ],
            FontFamily::Kai => &[
                "/System/Library/Fonts/Supplemental/Kaiti.ttc",
                "/usr/share/fonts/truetype/arphic/ukai.ttc",
            ],
            FontFamily::Mono => &[
                "/System/Library/Fonts/Menlo.ttc",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            ],
            FontFamily::Latin => &[
                "/System/Library/Fonts/Helvetica.ttc",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ],
        };
        for path in preferred {
            out.push((PathBuf::from(path), 0));
        }
    }
    out.extend(candidates());
    out
}

fn open(path: &Path, index: u32) -> Option<Face> {
    let file = File::open(path).ok()?;
    // SAFETY: 只读映射系统字体文件；进程存活期间它不会被改写或截断。
    let map = unsafe { Mmap::map(&file) }.ok()?;
    // 字体整个进程周期都要用，映射有意不释放。
    let map: &'static Mmap = Box::leak(Box::new(map));
    let bytes: &'static [u8] = &map[..];
    let font = FontRef::try_from_slice_and_index(bytes, index).ok()?;
    Some(Face {
        font,
        bytes,
        index,
        #[cfg(feature = "shaping")]
        hr: None,
    })
}

/// 候选字体（文件，字体集合内序号），按优先级排列。
#[cfg(windows)]
fn candidates() -> Vec<(PathBuf, u32)> {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let dir = root.join("Fonts");
    let files = |names: &[&str]| -> Vec<(PathBuf, u32)> {
        names.iter().map(|f| (dir.join(f), 0)).collect()
    };
    // 微软雅黑兼顾拉丁文与简体中文；其后依次补日文、韩文、繁体、宋体。纯西文字体另放
    let mut fonts = ordered(
        files(&[
            "msyh.ttc",
            "YuGothM.ttc",
            "malgun.ttf",
            "msjh.ttc",
            "simsun.ttc",
        ]),
        files(&["segoeui.ttf", "arial.ttf"]),
    );
    // 复杂文种的系统字体（Windows 自带，GDI 路径同理）：印度各文种与泰文/老挝/高棉。
    // 排在末尾：它们也带拉丁字形，只为前面字体都没有的字符兜底。
    fonts.extend(files(&["Nirmala.ttc", "LeelawUI.ttf"]));
    fonts
}

/// 界面语言决定先用哪一类字体。中文界面先用中日韩字体（它们兼顾拉丁文）；其他语言先用西文字体：
/// 中日韩字体里的弯引号与撇号是全角的，英文句子里会出现“image’ s”那样的大空隙。
/// 汉字照旧由后面的字体补，所以文件名里的汉字不受影响。
fn ordered(cjk: Vec<(PathBuf, u32)>, latin: Vec<(PathBuf, u32)>) -> Vec<(PathBuf, u32)> {
    if cjk_first() {
        [cjk, latin].concat()
    } else {
        [latin, cjk].concat()
    }
}

/// 候选字体（文件，字体集合内序号），按优先级排列。
///
/// 非 Windows 的路径来自各发行版的常见位置，尚未在实机上验证；找不到字体时界面只是不显示文字。
#[cfg(not(windows))]
fn candidates() -> Vec<(PathBuf, u32)> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    // Noto CJK 的字体集合里依次是：日、韩、简、繁、港
    let noto = if locale.starts_with("ja") {
        0
    } else if locale.starts_with("ko") {
        1
    } else if locale.starts_with("zh_tw") || locale.starts_with("zh_hk") {
        3
    } else {
        2
    };
    let mut cjk: Vec<(PathBuf, u32)> = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    ]
    .iter()
    .map(|p| (PathBuf::from(p), noto))
    .collect();
    cjk.extend(
        [
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        ]
        .iter()
        .map(|p| (PathBuf::from(p), 0)),
    );
    let latin: Vec<(PathBuf, u32)> = [
        "/System/Library/Fonts/Helvetica.ttc",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    ]
    .iter()
    .map(|p| (PathBuf::from(p), 0))
    .collect();
    let mut fonts = ordered(cjk, latin);
    // 复杂文种：macOS 自带的 Kohinoor（天城文）与 Ayuthaya（泰文）、各发行版的 Noto
    // 文种包（Debian/Fedora/Arch 的路径样式都列上；装没装看发行版，找不到就跳过）。
    // 排在末尾，只为前面字体没有的字符兜底。
    fonts.extend(
        [
            "/System/Library/Fonts/Kohinoor.ttc",
            "/System/Library/Fonts/Ayuthaya.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/opentype/noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
            "/usr/share/fonts/opentype/noto/NotoNaskhArabic-Regular.ttf",
        ]
        .iter()
        .map(|p| (PathBuf::from(p), 0)),
    );
    fonts
}

/// 不能落在行首的字：逗号、句号、右括号、右引号之类（排版里叫“避头”）。
fn not_at_start(c: char) -> bool {
    matches!(
        c,
        '，' | '。'
            | '、'
            | '；'
            | '：'
            | '！'
            | '？'
            | '）'
            | '】'
            | '》'
            | '」'
            | '』'
            | '”'
            | '’'
            | '…'
    )
}

/// 不能留在行尾的字：左括号、左引号之类（“避尾”）。
fn not_at_end(c: char) -> bool {
    matches!(c, '（' | '【' | '《' | '「' | '『' | '“' | '‘')
}

/// 一行里最近一处能断的地方：空格之后，或汉字（含假名、全角标点）之后，返回后面那段的起点（字节位置）。
fn last_break(line: &str) -> Option<usize> {
    line.char_indices()
        .filter(|&(_, c)| c == ' ' || is_cjk(c))
        .map(|(i, c)| i + c.len_utf8())
        .next_back()
}

/// 在 `line` 的 `at` 处断开（后面的字挪到下一行）合不合避头避尾的规矩。
/// `ch` 是溢出的那个字：`at` 在行尾时，它就是下一行的头一个字。
fn good_break(line: &str, at: usize, ch: char) -> bool {
    let next = line[at..].chars().next().unwrap_or(ch);
    let prev = line[..at].chars().next_back();
    !(not_at_start(next) || prev.is_some_and(not_at_end))
}

/// 断点 `at` 不合避头避尾的规矩时，往前找最近的、本来就能断（空格之后、汉字旁边）又合规的断点；
/// 至少给这一行留一个字，找不到就不动（英文词绝不为这个再被拦腰断开）。
/// 这是中文的排版规矩：这一行和溢出的字里都没有汉字的话（英文、俄文……），一律不管，断法和从前一样。
fn settle(line: &str, at: usize, ch: char) -> usize {
    if !(is_cjk(ch) || line.chars().any(is_cjk)) || good_break(line, at, ch) {
        return at;
    }
    line[..at]
        .char_indices()
        .rev()
        .find(|&(i, p)| {
            let prev = line[..i].chars().next_back();
            i > 0
                && (is_cjk(p) || prev.is_some_and(|c| c == ' ' || is_cjk(c)))
                && good_break(line, i, ch)
        })
        .map_or(at, |(i, _)| i)
}

/// 折行的纯逻辑：`adv` 给出字符的像素宽度。
///
/// 能断的地方：空格处（空格本身不留），以及汉字（含假名、全角标点，见 [`is_cjk`]）的前后——汉字之间
/// 本来就不写空格，不必等到空格才断。放不下一个字时：
/// - 它是汉字，或者行尾是汉字、空格：断在它前面；
/// - 否则它落在一个英文词中间：退到最近的断点（空格之后，或汉字之后），整个词挪到下一行；
///   这一行里一处断点也没有，才把词拦腰断开；
/// - 断点要合乎避头避尾（逗号句号不落行首，左括号左引号不留行尾，见 [`settle`]）。
pub fn wrap_lines(s: &str, max_w: i32, measure: &mut impl FnMut(&str) -> i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        // 行内最近一处能断的地方（见 [`last_break`]）
        let mut soft: Option<usize> = None;
        for ch in para.chars().filter(|c| *c != '\r') {
            let mut candidate = line.clone();
            candidate.push(ch);
            // 宽度按量字符串算而不是逐字求和：整形后的文字（连写、重排、字距）宽度不等于
            // 各字孤立宽度之和（#41）；不整形的文字两种量法结果相同，行为不变。
            if measure(&candidate) > max_w && !line.is_empty() {
                if ch == ' ' {
                    out.push(std::mem::take(&mut line).trim_end().to_owned());
                    soft = None;
                    continue;
                }
                let edge = is_cjk(ch)
                    || line
                        .chars()
                        .next_back()
                        .is_some_and(|c| c == ' ' || is_cjk(c));
                match if edge { Some(line.len()) } else { soft } {
                    Some(at) => {
                        let at = settle(&line, at, ch);
                        let rest = line[at..].to_owned();
                        line.truncate(at);
                        out.push(line.trim_end().to_owned());
                        line = rest;
                    }
                    None => {
                        out.push(std::mem::take(&mut line));
                    }
                }
                soft = last_break(&line);
            }
            if ch == ' ' && line.is_empty() && !out.is_empty() {
                // 折行后行首的空格不要
                continue;
            }
            line.push(ch);
            if ch == ' ' || is_cjk(ch) {
                soft = Some(line.len());
            }
        }
        out.push(line);
    }
    out
}

pub fn ellipsize_middle(s: &str, max_w: i32, measure: &mut impl FnMut(&str) -> i32) -> String {
    let chars: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
    let full: String = chars.iter().collect();
    if measure(&full) <= max_w {
        return full;
    }
    // 宽度口径与 `wrap_lines` 同理（量字符串）。头两格、尾一格轮流出价——末尾的扩展名尽量留住。
    const ELLIPSIS: char = '\u{2026}';
    let ell_w = measure("\u{2026}");
    let n = chars.len();
    let head_w = |head: usize, m: &mut dyn FnMut(&str) -> i32| -> i32 {
        m(&chars[..head].iter().collect::<String>())
    };
    let tail_w = |tail: usize, m: &mut dyn FnMut(&str) -> i32| -> i32 {
        m(&chars[n - tail..].iter().collect::<String>())
    };
    let (mut head, mut tail) = (0usize, 0usize);
    let (mut hw, mut tw) = (0, 0);
    loop {
        let mut progressed = false;
        for _ in 0..2 {
            if head + tail < n {
                let w = head_w(head + 1, measure);
                if ell_w + w + tw <= max_w {
                    hw = w;
                    head += 1;
                    progressed = true;
                }
            }
        }
        if head + tail < n {
            let w = tail_w(tail + 1, measure);
            if ell_w + hw + w <= max_w {
                tw = w;
                tail += 1;
                progressed = true;
            }
        }
        if !progressed || head + tail >= n {
            break;
        }
    }
    let mut r: String = chars[..head].iter().collect();
    r.push(ELLIPSIS);
    r.extend(&chars[n - tail..]);
    r
}

impl Text {
    /// Switch to grayscale rasterization with `family` prioritized first.
    pub fn set_gray_family(&mut self, family: FontFamily) {
        if self.family != family {
            *self = Self::new_gray_family(family);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 西文 10 像素、全角字符 20 像素。
    fn mono(c: char) -> i32 {
        if c.is_ascii() || c == '…' {
            10
        } else {
            20
        }
    }

    /// `mono` 的字符串量法：逐字求和（不整形的文字两种量法相同）。
    fn mono_str(s: &str) -> i32 {
        s.chars().map(mono).sum()
    }

    /// 需要整形的文种与不需要的各归各位（#41 的开关启发式）。
    #[cfg(feature = "shaping")]
    #[test]
    fn shaping_is_switched_on_for_complex_scripts_only() {
        assert!(needs_shaping("صورة.png")); // 阿拉伯文
        assert!(needs_shaping("תמונה.png")); // 希伯来文
        assert!(needs_shaping("तस्वीर.png")); // 天城文
        assert!(needs_shaping("รูปภาพ.png")); // 泰文
        assert!(!needs_shaping("plain ascii.png"));
        assert!(!needs_shaping("中文文件名.png"));
        assert!(!needs_shaping("café.jpg")); // 拉丁扩展（预组合字符）不需要整形
    }

    /// 有字体时，阿拉伯文能排出字形、宽度为正且两次量的一致；
    /// 逐字宽度之和与整形宽度脱钩（连写与字距改变了总量）。
    #[cfg(feature = "shaping")]
    #[test]
    fn shaped_arabic_has_a_consistent_width() {
        let mut t = Text::new();
        if !t.available() {
            return;
        }
        let s = "صورة";
        let Some(_) = t.shaped_layout(s, 14) else {
            // 机器上没有阿拉伯字体时排版失败回退逐字——不算错误，跳过断言
            return;
        };
        let w1 = t.measure_str(s, 14);
        let w2 = t.measure_str(s, 14);
        assert!(w1 > 0);
        assert_eq!(w1, w2);
    }

    /// 希伯来文的蒙版有墨：整形路径真的画出了东西，不是空转。
    #[cfg(feature = "shaping")]
    #[test]
    fn shaped_hebrew_mask_has_ink() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        if t.shaped_layout("תמונה", 14).is_none() {
            return; // 没有希伯来字体的机器
        }
        let Some(mask) = t.mask("תמונה", 14) else {
            panic!("shaped text should produce a mask");
        };
        assert!(mask.coverage.iter().any(|&c| c > 0));
    }

    /// RTL 段内混排的子段按视觉序拼接：逻辑序"א.ב"（ aleph 点 bet ）排出来
    /// 视觉序第一个是逻辑上最后的 bet、最后一个是 aleph，点居中。
    /// 回归测试：子段只在内部反转、段间不反转时标点会落到行尾（#41）。
    #[cfg(feature = "shaping")]
    #[test]
    fn rtl_run_segments_come_out_in_visual_order() {
        let mut t = Text::new();
        if !t.available() {
            return;
        }
        let aleph = '\u{05D0}';
        let bet = '\u{05D1}';
        let s = "\u{05D0}.\u{05D1}";
        let Some(placed) = t.shape_line(s, 14) else {
            return; // 没有希伯来字体的机器
        };
        assert!(placed.len() >= 2);
        let expect_bet = t.font(placed[0].0).map(|f| f.glyph_id(bet).0);
        let expect_aleph = t
            .font(placed[placed.len() - 1].0)
            .map(|f| f.glyph_id(aleph).0);
        assert_eq!(Some(placed[0].1), expect_bet.filter(|&id| id != 0));
        assert_eq!(
            Some(placed[placed.len() - 1].1),
            expect_aleph.filter(|&id| id != 0)
        );
    }

    /// 逐字画法在整形失败时兜底的结构保证：拉丁文不走整形、宽度照常。
    #[test]
    fn latin_stays_on_the_fast_path() {
        let mut t = Text::new();
        if !t.available() {
            return;
        }
        assert!(t.shaped_layout("plain", 14).is_none());
        assert!(t.width("plain", 14) > 0);
    }

    #[test]
    fn wrap_breaks_at_spaces() {
        let lines = wrap_lines("hello big world", 100, &mut mono_str);
        assert_eq!(lines, vec!["hello big", "world"]);
    }

    #[test]
    fn wrap_breaks_long_words_and_cjk_anywhere() {
        let lines = wrap_lines("abcdefghijklmno", 100, &mut mono_str);
        assert_eq!(lines, vec!["abcdefghij", "klmno"]);
        let lines = wrap_lines("无法打开这个文件", 80, &mut mono_str);
        assert_eq!(lines, vec!["无法打开", "这个文件"]);
    }

    #[test]
    fn wrap_keeps_blank_lines_and_drops_leading_spaces_after_break() {
        let lines = wrap_lines("a\n\nb", 100, &mut mono_str);
        assert_eq!(lines, vec!["a", "", "b"]);
        let lines = wrap_lines("aaaaaaaaaa bbb", 100, &mut mono_str);
        assert_eq!(lines, vec!["aaaaaaaaaa", "bbb"]);
    }

    #[test]
    fn wrap_never_loses_characters() {
        let src = "The quick brown fox 跳过 the lazy dog, 一二三四五六七八九十 0123456789";
        for max_w in [40, 90, 160, 400] {
            let lines = wrap_lines(src, max_w, &mut mono_str);
            let joined: String = lines.concat();
            let strip = |s: &str| s.chars().filter(|c| *c != ' ').collect::<String>();
            assert_eq!(strip(&joined), strip(src), "max_w = {max_w}");
            for l in &lines {
                let w: i32 = l.chars().map(mono).sum();
                assert!(
                    w <= max_w || l.chars().count() == 1,
                    "{l:?} 宽 {w} > {max_w}"
                );
            }
        }
    }

    #[test]
    fn wrap_does_not_back_up_to_a_space_in_front_of_cjk() {
        // 汉字之间随时能断：英文词后面那个空格不是整串汉字的断点
        // （从前退到那个空格，上一行就只剩一个“EXIF”）
        let lines = wrap_lines("EXIF 是拍摄时间", 100, &mut mono_str);
        assert_eq!(lines, vec!["EXIF 是拍", "摄时间"]);
        // 汉字之后接着英文：英文词放不下，整个挪下去，不拦腰断
        let lines = wrap_lines("中文中文abcdef", 100, &mut mono_str);
        assert_eq!(lines, vec!["中文中文", "abcdef"]);
        // 没有汉字、没有空格的长串（网址之类）照旧只能拦腰断
        let lines = wrap_lines("abcdefghijklmno", 100, &mut mono_str);
        assert_eq!(lines, vec!["abcdefghij", "klmno"]);
    }

    #[test]
    fn wrap_keeps_closing_marks_off_the_start_and_opening_marks_off_the_end() {
        // 逗号不落行首：把前一个字带下去
        let lines = wrap_lines("你好吗，我很好", 60, &mut mono_str);
        assert_eq!(lines, vec!["你好", "吗，我", "很好"]);
        // 左引号不留行尾，右引号不落行首：整个“好”带下去
        let lines = wrap_lines("他说“好”吧", 80, &mut mono_str);
        assert_eq!(lines, vec!["他说", "“好”吧"]);
        // 连着几个收尾标点也一样
        let lines = wrap_lines("他说好。”然后走了", 80, &mut mono_str);
        assert_eq!(lines, vec!["他说", "好。”然", "后走了"]);
        // 收尾标点前面是英文词：整个词带下去，不把它拦腰断开
        let lines = wrap_lines("拍摄 EXIF）好", 100, &mut mono_str);
        assert_eq!(lines, vec!["拍摄", "EXIF）好"]);
        // 左括号后面接英文词，词放不下要挪下去：括号跟着词一起下去
        let lines = wrap_lines("拍摄（EXIFABC信息", 100, &mut mono_str);
        assert_eq!(lines, vec!["拍摄", "（EXIFABC", "信息"]);
        // 一行里再没有别的断点（整行是一个长词）：不为避头把词再断一次
        let lines = wrap_lines("abcdefghij）", 100, &mut mono_str);
        assert_eq!(lines, vec!["abcdefghij", "）"]);
    }

    #[test]
    fn wrap_leaves_text_without_cjk_as_it_was() {
        // 英文里词首的弯撇号（’tis）、孤零零的省略号照旧只按空格断，避头避尾是中文的规矩
        let lines = wrap_lines("bb aaaa ’tis", 90, &mut mono_str);
        assert_eq!(lines, vec!["bb aaaa", "’tis"]);
        let lines = wrap_lines("bb aaaa … ccc", 80, &mut mono_str);
        assert_eq!(lines, vec!["bb aaaa", "… ccc"]);
        // 俄文等别的文字同样只在空格处断
        let lines = wrap_lines("да нет может быть", 120, &mut mono_str);
        assert_eq!(lines, vec!["да нет", "может", "быть"]);
    }

    #[test]
    fn wrap_never_loses_characters_in_chinese_either() {
        let src = "拍摄时间、相机、位置等信息（EXIF）；不勾就都不带，文件更小也更隐私。\
                   他说“好”吧……The quick brown fox 跳过 the lazy dog，一二三四五六七八九十 0123456789";
        for max_w in [40, 60, 90, 160, 400] {
            let lines = wrap_lines(src, max_w, &mut mono_str);
            let strip = |s: &str| s.chars().filter(|c| *c != ' ').collect::<String>();
            assert_eq!(strip(&lines.concat()), strip(src), "max_w = {max_w}");
            for l in &lines {
                let w: i32 = l.chars().map(mono).sum();
                assert!(
                    w <= max_w || l.chars().count() == 1,
                    "{l:?} 宽 {w} > {max_w}（max_w = {max_w}）"
                );
                // 行首不是收尾标点、行尾不是开头标点。太窄的时候一行只放得下“（EXIF）”这么一小串，
                // 前面再没有别的断点，只好认了，所以只在够宽（每行至少八个汉字）时要求
                if max_w >= 160 {
                    assert!(
                        l.chars().next().is_none_or(|c| !not_at_start(c)),
                        "行首是收尾标点：{l:?}，全部 {lines:?}"
                    );
                    assert!(
                        l.chars().next_back().is_none_or(|c| !not_at_end(c)),
                        "行尾是开头标点：{l:?}，全部 {lines:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn ellipsize_keeps_head_and_tail() {
        assert_eq!(
            ellipsize_middle("short.png", 200, &mut mono_str),
            "short.png"
        );
        let r = ellipsize_middle("a-very-long-file-name.jpeg", 120, &mut mono_str);
        assert!(
            r.contains('…') && r.starts_with("a-") && r.ends_with("eg"),
            "{r}"
        );
        let w: i32 = r.chars().map(mono).sum();
        assert!(w <= 120, "{r} 宽 {w}");
        assert_eq!(ellipsize_middle("abcdefgh", 10, &mut mono_str), "…");
        assert_eq!(ellipsize_middle("abcdefgh", 0, &mut mono_str), "…");
    }

    /// 设了它，系统里没有汉字字体就算失败（CI 里装了，不该悄悄跳过全角宽度那一项）；没设就跳过那一项。
    const REQUIRE_CJK_VAR: &str = "PIKNA_REQUIRE_CJK_FONT";

    /// 候选字体里有没有哪一个真有这个字的字形（“缺字框”不算）。
    fn covers(t: &mut Text, c: char) -> bool {
        (0..t.slots.len()).any(|i| t.font(i).is_some_and(|f| f.glyph_id(c).0 != 0))
    }

    #[test]
    fn text_renders_when_a_system_font_exists() {
        let mut t = Text::new();
        if !t.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let w = t.width("Hello", 16);
        assert!(w > 20 && w < 100, "w = {w}");
        // 汉字比字母宽，前提是有字体真有这两个字：没有的话它们都画成同一个“缺字框”，宽度不见得更大
        if covers(&mut t, '无') && covers(&mut t, '法') {
            assert!(t.width("无法", 16) > t.width("ab", 16), "全角字符应更宽");
        } else {
            assert!(
                std::env::var_os(REQUIRE_CJK_VAR).is_none(),
                "要求有汉字字体，系统里一个也没找到"
            );
            eprintln!("系统字体里没有汉字，跳过全角宽度的检查");
        }
        let (lh, asc) = t.metrics(16);
        assert!(lh >= 16 && asc > 8 && asc < lh, "lh={lh} asc={asc}");

        let mut buf = vec![0xFF000000u32; 80 * 30];
        let mut c = Canvas::new(&mut buf, 80, 30);
        let drawn = t.draw(&mut c, 2, 2, "Hi", 16, 0xFFFFFFFF);
        assert_eq!(drawn, t.width("Hi", 16));
        assert!(buf.iter().any(|&p| p & 0xFF > 200), "应画出实心笔画");
        assert!(buf.contains(&0xFF000000), "背景不应被涂满");
        // 画布之外的坐标不应越界
        let mut c = Canvas::new(&mut buf, 80, 30);
        t.draw(&mut c, -50, -10, "clip me", 16, 0xFFFFFFFF);
        t.draw(&mut c, 70, 25, "clip me", 16, 0xFFFFFFFF);
    }

    #[test]
    fn empty_or_whitespace_only_text_has_no_mask() {
        let mut t = Text::new_gray();
        assert!(t.mask("", 16).is_none());
        assert!(t.mask("  \t", 16).is_none());
    }

    /// The Linux hinting experiment must not perturb pikna's layout metrics: it changes only
    /// how the outlines are grid-fitted. If no system font exists, the existing text tests skip
    /// in the same way.
    #[cfg(all(target_os = "linux", feature = "text-hinting"))]
    #[test]
    fn the_linux_hinting_experiment_keeps_width_and_produces_ink() {
        let mut control = Text::new_gray();
        if !control.available() {
            return;
        }
        let control_width = control.width("Hi", 16);
        let mut hinted = Text::new_gray();
        hinted.hinting = Some(skrifa_hint::Hinting::new(skrifa_hint::Experiment::Light));
        assert_eq!(hinted.width("Hi", 16), control_width);
        let mask = hinted
            .mask("Hi", 16)
            .expect("hinted text should produce a mask");
        assert!(mask.coverage.iter().any(|&coverage| coverage > 0));
    }

    /// Shaped text uses the same slot rasterization path as unshaped text. Arabic fonts are not
    /// installed everywhere, so absence of a shaped layout is a skip rather than a failure.
    #[cfg(all(target_os = "linux", feature = "text-hinting", feature = "shaping"))]
    #[test]
    fn the_linux_hinting_experiment_covers_shaped_glyphs() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        t.hinting = Some(skrifa_hint::Hinting::new(skrifa_hint::Experiment::Light));
        if t.shaped_layout("صورة", 14).is_none() {
            return;
        }
        let mask = t
            .mask("صورة", 14)
            .expect("shaped text should produce a mask");
        assert!(mask.coverage.iter().any(|&coverage| coverage > 0));
    }

    #[test]
    fn a_text_mask_is_single_byte_coverage_anchored_to_the_line_box() {
        let mut t = Text::new_gray();
        if !t.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let (line_h, _) = t.metrics(16);
        let width = t.width("Hi", 16);
        let m = t.mask("Hi", 16).expect("有字体就应能画出 Hi");
        assert_eq!(m.coverage.len(), m.w * m.h, "每像素一个字节");
        assert!(m.coverage.iter().any(|&c| c > 200), "要有实心笔画");
        assert!(m.x <= 0 && m.y <= 0, "行框左上角不能落在蒙版外：{m:?}");
        assert!(m.x + m.w as i32 >= width, "逻辑宽度要在蒙版里：{m:?}");
        assert!(m.y + m.h as i32 >= line_h, "逻辑行高要在蒙版里：{m:?}");
    }

    #[test]
    fn spaces_inside_a_text_mask_take_up_their_width() {
        let mut t = Text::new_gray();
        if !t.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let joined = t.mask("AA", 16).unwrap();
        let spaced = t.mask("A A", 16).unwrap();
        assert!(
            spaced.w > joined.w,
            "空格应占宽度：{} 对 {}",
            joined.w,
            spaced.w
        );
    }

    #[test]
    fn the_experimental_coverage_curve_is_identity_unless_asked_for() {
        assert_eq!(coverage_lut(coverage_gamma(None)), identity_lut());
        for value in ["", "nonsense", "34", "100", "101", "300"] {
            assert_eq!(
                coverage_lut(coverage_gamma(Some(value))),
                identity_lut(),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_experimental_coverage_curve_darkens_midtones_without_moving_the_ends() {
        for percent in [99, 75, 60, 50, 35] {
            let lut = coverage_lut(percent);
            assert_eq!(lut[0], 0);
            assert_eq!(lut[255], 255);
            assert!(lut[64] > 64, "{percent}: {}", lut[64]);
            assert!(lut[128] > 128, "{percent}: {}", lut[128]);
            assert!(lut.windows(2).all(|w| w[0] <= w[1]), "{percent}: 不单调");
        }
        assert!(
            coverage_lut(50)[128] > coverage_lut(75)[128],
            "数值越小，笔画越实"
        );
    }

    // ───────────── 多行蒙版（#67 D5b） ─────────────

    /// 同样的内容写两遍：双行蒙版比单行正好多出一个行高，宽度不动。
    #[test]
    fn a_second_line_adds_exactly_one_line_height() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        let one = t.mask("ab", 16).unwrap();
        let two = t.mask("ab\nab", 16).unwrap();
        let line_h = one_metrics(&mut t, 16);
        assert_eq!(two.h - one.h, line_h as usize, "两行正好多一个行高");
        assert_eq!(two.w, one.w, "相同的内容宽度不变");
    }

    /// 短行不撑宽：宽度取最宽的一行。
    #[test]
    fn the_widest_line_sets_the_width() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        let wide = t.mask("abcdef", 16).unwrap();
        let multi = t.mask("abcdef\na", 16).unwrap();
        assert_eq!(multi.w, wide.w, "短行在最宽行的行框里，不另占宽");
    }

    /// 空行也占行距：中间夹一个空行，高度正好多两个行高。
    #[test]
    fn empty_lines_take_up_their_pitch() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        let one = t.mask("a\nb", 16).unwrap();
        let gapped = t.mask("a\n\nb", 16).unwrap();
        let line_h = one_metrics(&mut t, 16);
        assert_eq!(gapped.h - one.h, line_h as usize, "空行占一整行");
    }

    /// 第二行的墨在下半截：不是叠在第一行上。
    #[test]
    fn the_second_line_has_ink_below_the_first() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        let m = t.mask("ab\ncd", 16).unwrap();
        let line_h = one_metrics(&mut t, 16);
        // 缓冲区第 0 行对应逻辑 y = m.y（墨迹上溢时为负）：逻辑上行高之下（第二行的地盘）
        // 从缓冲行 line_h - m.y 开始。那里有墨，证明第二行真的画在了下面。
        let second_line_row = (line_h - m.y) as usize;
        let lower_ink = m.coverage[second_line_row * m.w..].iter().any(|&c| c > 0);
        assert!(lower_ink, "第二行在行高之下有墨");
        // 第一行自己不该把墨洒进第二行地盘的下三分之二（行距够用）
        let deep_row = (2 * line_h - m.y) as usize;
        assert!(deep_row * m.w <= m.coverage.len(), "行框逻辑高度总在蒙版里");
    }

    /// Windows 行尾的 \r 不多画东西：与无 \r 的同样内容尺寸一致。
    #[test]
    fn carriage_returns_before_line_breaks_are_dropped() {
        let mut t = Text::new_gray();
        if !t.available() {
            return;
        }
        let plain = t.mask("ab\ncd", 16).unwrap();
        let crlf = t.mask("ab\r\ncd", 16).unwrap();
        assert_eq!((crlf.w, crlf.h), (plain.w, plain.h));
    }

    /// 测试台上的行高量法：与蒙版同一套字体度量。
    fn one_metrics(t: &mut Text, em: u32) -> i32 {
        t.metrics(em).0
    }
}
