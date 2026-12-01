//! 界面文字：按需加载系统字体，逐字形栅格化并缓存。
//!
//! - 字体文件内存映射、永不卸载：CJK 字体常有近 20 MB，整块读入既慢又占内存；
//!   映射后只有用到的页才会被系统调入（实测解析 < 1 ms，常驻增量不到 1 MB）。
//! - 第一次需要某个字体时才打开它；一直不画文字（多数时候都是）就不会碰字体文件。
//! - 候选字体按优先级排列，缺字的字符依次往后找，所有字体都没有才画第一个字体的“缺字框”。
//!   界面是中文时中日韩字体排在前面，其他语言则先用西文字体（原因见 `ordered`）。
//! - 排版只做最简单的从左到右：字形原点取整，不做字距调整、连字与双向文字。

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ab_glyph::{point, Font, FontRef, GlyphId, PxScale, ScaleFont};
use memmap2::Mmap;

use super::canvas::Canvas;
use crate::i18n::{lang, Lang};

enum Slot {
    Pending(PathBuf, u32),
    /// FontRef 有近 3 KB，装箱避免撑大整个枚举。
    Ready(Box<FontRef<'static>>),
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
    coverage: Vec<u8>,
}

pub struct Text {
    slots: Vec<Slot>,
    glyphs: HashMap<(char, u32), Rc<Glyph>>,
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

impl Text {
    /// 只列出候选路径，不做任何文件访问。
    pub fn new() -> Self {
        Self {
            slots: candidates()
                .into_iter()
                .map(|(path, index)| Slot::Pending(path, index))
                .collect(),
            glyphs: HashMap::new(),
        }
    }

    /// 至少有一个字体可用。
    pub fn available(&mut self) -> bool {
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
            Slot::Ready(f) => Some(&**f),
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
        let mut first_usable = None;
        for i in 0..self.slots.len() {
            let Some(font) = self.font(i) else { continue };
            let id = font.glyph_id(c);
            if id.0 != 0 {
                return Some(rasterize(font, id, em));
            }
            first_usable.get_or_insert(i);
        }
        let font = self.font(first_usable?)?;
        Some(rasterize(font, GlyphId(0), em))
    }

    /// 字符的水平步进（像素）。
    fn advance(&mut self, c: char, em: u32) -> i32 {
        self.glyph(c, em).map_or(0, |g| g.advance)
    }

    pub fn width(&mut self, s: &str, em: u32) -> i32 {
        s.chars()
            .filter(|c| !c.is_control())
            .map(|c| self.advance(c, em))
            .sum()
    }

    /// 在 `(x, y)`（行框左上角）处画一行文字，返回画出的宽度。
    pub fn draw(&mut self, c: &mut Canvas, x: i32, y: i32, s: &str, em: u32, color: u32) -> i32 {
        let baseline = y + self.metrics(em).1;
        let mut pen = x;
        for ch in s.chars().filter(|c| !c.is_control()) {
            let Some(g) = self.glyph(ch, em) else {
                continue;
            };
            if g.w > 0 {
                c.blit_mask(pen + g.left, baseline + g.top, g.w, g.h, &g.coverage, color);
            }
            pen += g.advance;
        }
        pen - x
    }

    /// 超宽时把中间换成省略号，保留开头与结尾（文件名的扩展名要留着）。
    pub fn ellipsize(&mut self, s: &str, em: u32, max_w: i32) -> String {
        ellipsize_middle(s, max_w, &mut |c| self.advance(c, em))
    }

    /// 按宽度折行：优先在空格处断开，没有空格（如中文）就在字符间断开。
    pub fn wrap(&mut self, s: &str, em: u32, max_w: i32) -> Vec<String> {
        wrap_lines(s, max_w, &mut |c| self.advance(c, em))
    }
}

/// 把“em 像素”换算成 ab_glyph 的 `PxScale`（后者按 ascent+descent 的总高度计）。
fn px_scale(font: &FontRef<'static>, em: f32) -> PxScale {
    let upem = font.units_per_em().unwrap_or(1000.0);
    PxScale::from(em * font.height_unscaled() / upem)
}

fn rasterize(font: &FontRef<'static>, id: GlyphId, em: u32) -> Glyph {
    let scale = px_scale(font, em as f32);
    let advance = font.as_scaled(scale).h_advance(id).round() as i32;
    let glyph = id.with_scale_and_position(scale, point(0.0, 0.0));
    match font.outline_glyph(glyph) {
        Some(outline) => {
            let b = outline.px_bounds();
            let (w, h) = (b.width().ceil() as usize, b.height().ceil() as usize);
            let mut coverage = vec![0u8; w * h];
            outline.draw(|x, y, c| {
                let (x, y) = (x as usize, y as usize);
                if x < w && y < h {
                    coverage[y * w + x] = (c * 255.0).round() as u8;
                }
            });
            Glyph {
                w,
                h,
                left: b.min.x.floor() as i32,
                top: b.min.y.floor() as i32,
                advance,
                coverage,
            }
        }
        // 空格等没有轮廓的字符：只占位
        None => Glyph {
            w: 0,
            h: 0,
            left: 0,
            top: 0,
            advance,
            coverage: Vec::new(),
        },
    }
}

fn open(path: &Path, index: u32) -> Option<FontRef<'static>> {
    let file = File::open(path).ok()?;
    // SAFETY: 只读映射系统字体文件；进程存活期间它不会被改写或截断。
    let map = unsafe { Mmap::map(&file) }.ok()?;
    // 字体整个进程周期都要用，映射有意不释放。
    let map: &'static Mmap = Box::leak(Box::new(map));
    FontRef::try_from_slice_and_index(&map[..], index).ok()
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
    ordered(
        files(&[
            "msyh.ttc",
            "YuGothM.ttc",
            "malgun.ttf",
            "msjh.ttc",
            "simsun.ttc",
        ]),
        files(&["segoeui.ttf", "arial.ttf"]),
    )
}

/// 界面语言决定先用哪一类字体。中文界面先用中日韩字体（它们兼顾拉丁文）；其他语言先用西文字体：
/// 中日韩字体里的弯引号与撇号是全角的，英文句子里会出现“image’ s”那样的大空隙。
/// 汉字照旧由后面的字体补，所以文件名里的汉字不受影响。
fn ordered(cjk: Vec<(PathBuf, u32)>, latin: Vec<(PathBuf, u32)>) -> Vec<(PathBuf, u32)> {
    if lang() == Lang::Zh {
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
    ordered(cjk, latin)
}

/// 折行的纯逻辑：`adv` 给出字符的像素宽度。
pub(super) fn wrap_lines(s: &str, max_w: i32, adv: &mut impl FnMut(char) -> i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        let mut line_w = 0;
        // 行内最近一个空格的字节位置
        let mut space_at: Option<usize> = None;
        for ch in para.chars().filter(|c| *c != '\r') {
            let w = adv(ch);
            if line_w + w > max_w && !line.is_empty() {
                if ch == ' ' {
                    out.push(std::mem::take(&mut line).trim_end().to_owned());
                    line_w = 0;
                    space_at = None;
                    continue;
                }
                match space_at.take() {
                    Some(at) => {
                        let rest = line[at + 1..].to_owned();
                        line.truncate(at);
                        out.push(line.trim_end().to_owned());
                        line = rest;
                        line_w = line.chars().map(&mut *adv).sum();
                    }
                    None => {
                        out.push(std::mem::take(&mut line));
                        line_w = 0;
                    }
                }
            }
            if ch == ' ' && line.is_empty() && !out.is_empty() && line_w == 0 {
                // 折行后行首的空格不要
                continue;
            }
            if ch == ' ' {
                space_at = Some(line.len());
            }
            line.push(ch);
            line_w += w;
        }
        out.push(line);
    }
    out
}

/// 省略号的纯逻辑：开头多留、结尾少留（2:1 交替），装不下就只剩省略号。
pub(super) fn ellipsize_middle(s: &str, max_w: i32, adv: &mut impl FnMut(char) -> i32) -> String {
    let chars: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
    let total: i32 = chars.iter().map(|&c| adv(c)).sum();
    if total <= max_w {
        return chars.into_iter().collect();
    }
    const ELLIPSIS: char = '…';
    let n = chars.len();
    let mut used = adv(ELLIPSIS);
    let (mut head, mut tail) = (0usize, 0usize);
    loop {
        let mut progressed = false;
        for _ in 0..2 {
            if head + tail < n {
                let w = adv(chars[head]);
                if used + w <= max_w {
                    used += w;
                    head += 1;
                    progressed = true;
                }
            }
        }
        if head + tail < n {
            let w = adv(chars[n - 1 - tail]);
            if used + w <= max_w {
                used += w;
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

    #[test]
    fn wrap_breaks_at_spaces() {
        let lines = wrap_lines("hello big world", 100, &mut mono);
        assert_eq!(lines, vec!["hello big", "world"]);
    }

    #[test]
    fn wrap_breaks_long_words_and_cjk_anywhere() {
        let lines = wrap_lines("abcdefghijklmno", 100, &mut mono);
        assert_eq!(lines, vec!["abcdefghij", "klmno"]);
        let lines = wrap_lines("无法打开这个文件", 80, &mut mono);
        assert_eq!(lines, vec!["无法打开", "这个文件"]);
    }

    #[test]
    fn wrap_keeps_blank_lines_and_drops_leading_spaces_after_break() {
        let lines = wrap_lines("a\n\nb", 100, &mut mono);
        assert_eq!(lines, vec!["a", "", "b"]);
        let lines = wrap_lines("aaaaaaaaaa bbb", 100, &mut mono);
        assert_eq!(lines, vec!["aaaaaaaaaa", "bbb"]);
    }

    #[test]
    fn wrap_never_loses_characters() {
        let src = "The quick brown fox 跳过 the lazy dog, 一二三四五六七八九十 0123456789";
        for max_w in [40, 90, 160, 400] {
            let lines = wrap_lines(src, max_w, &mut mono);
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
    fn ellipsize_keeps_head_and_tail() {
        assert_eq!(ellipsize_middle("short.png", 200, &mut mono), "short.png");
        let r = ellipsize_middle("a-very-long-file-name.jpeg", 120, &mut mono);
        assert!(
            r.contains('…') && r.starts_with("a-") && r.ends_with("eg"),
            "{r}"
        );
        let w: i32 = r.chars().map(mono).sum();
        assert!(w <= 120, "{r} 宽 {w}");
        assert_eq!(ellipsize_middle("abcdefgh", 10, &mut mono), "…");
        assert_eq!(ellipsize_middle("abcdefgh", 0, &mut mono), "…");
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
}
