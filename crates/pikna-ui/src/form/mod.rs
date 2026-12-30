//! 窗口内的表单面板：滑块、数字框、文字框、选项、复选框、按钮、进度条。
//!
//! 本模块只管模型、布局、命中测试、键盘与鼠标的处理；面板里的值变了该做什么，由用它的工具
//! （缩放、色彩、转换……）决定：每次输入都会得到一个 [`Event`]，工具据此重算预览或执行。
//!
//! 输入用自己的 [`Key`] 与 [`Mods`]，不依赖窗口系统，所以键盘与鼠标的行为都能单独测试。
//! 文字框还要输入法（打中文）：定稿的文字走 [`Form::insert_text`]，正在编辑的走
//! [`Form::set_preedit`]，输入法的候选框要贴着光标，位置见 [`Form::caret_rect`]。
//! 文字框里的复制、剪切、粘贴（Ctrl+C / X / V，以及老式的 Ctrl+Insert / Shift+Delete / Shift+Insert）
//! 经 [`Form::key_with`] 走调用方接上的 [`Clipboard`]，表单自己不碰系统剪贴板，所以这部分也能脱离窗口系统测试。
//! 文字框里连着按下几次（双击选词、三击选整行）由窗口那边数好交给 [`Form::mouse_down_n`]；
//! 拖着选字时指针停在框外不动，靠窗口那边定时调 [`Form::autoscroll`] 让选区继续走。
//! 尺寸一律从 `em` 换算（见 [`layout::Metrics`]），随 DPI 缩放。

pub mod a11y;
mod access;
mod arrange;
mod draw;
mod input;
pub mod layout;
mod text_input;

use std::cell::Cell;

pub use draw::{
    draw_alpha_swatch, draw_checker_rect, draw_chevron, draw_drop_visual, draw_rainbow_corner,
    StripColors,
};
use layout::Metrics;
pub use layout::Rect;
pub use text_input::Input;

/// 数字框里最多输入这么多位，免得溢出。
const MAX_DIGITS: usize = 9;

/// 按键（与窗口系统无关）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Tab,
    Enter,
    Escape,
    Space,
    Backspace,
    Delete,
    /// 文字框里只有它的老式搭配有用：Ctrl+Insert 复制、Shift+Insert 粘贴（见 [`Form::key_with`]）。
    Insert,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Char(char),
}

/// 按键时按着的修饰键。Ctrl 与 Alt 只在“单独按着”时才算：同时按着是 AltGr
/// （有的键盘靠它打 @、€ 之类的符号），那是在打字，两个都算没按。
/// Windows 键（macOS 的 Command）也记在 `alt` 里：表单只要知道“这是快捷键，不是在打字”。
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    /// 这次按键是快捷键，不是在打字。
    pub fn is_chord(self) -> bool {
        self.ctrl || self.alt
    }
}

/// 表单对一次输入的反应。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// 没有需要工具处理的事（界面可能变了，调用方照常重绘即可）。
    None,
    /// 第 `n` 个字段的值变了。工具重算时应读取整个表单的当前值，不要只信这个编号。
    Changed(usize),
    /// 按了按钮（Enter 触发主按钮，Esc 触发取消按钮）。
    Button(&'static str),
    /// Mouse wheel scrolled over a segment action/custom cell (`delta > 0` is wheel up).
    Wheel {
        field: usize,
        sub: usize,
        delta: i32,
    },
    /// User dragged one palette swatch onto another to reorder/customize the palette.
    PaletteSwap { field: usize, a: usize, b: usize },
    /// 按了 Esc，而表单里没有取消按钮。
    Cancel,
}

/// 文字框用的剪贴板，只管文字。放进去、取出来的实际做法由用表单的一方接上
/// （见 [`Form::key_with`]），表单本身不依赖窗口系统。
pub trait Clipboard {
    /// 把 `text` 放进剪贴板；失败时说明原因。
    fn put(&mut self, text: &str) -> Result<(), String>;
    /// 取剪贴板里的文字；里面没有文字是 `Ok(None)`。
    fn get(&mut self) -> Result<Option<String>, String>;
}

/// 滑块数值的显示方式。
#[derive(Clone, Copy, Eq, Debug)]
pub enum Fmt {
    Int,
    /// 带正负号：`+20`、`0`、`-5`。
    Signed,
    /// 固定小数位。
    Fixed(usize),
    Percent,
    Degrees,
    /// 带一位小数的度：`12.5°`、`-3.0°`、`0.0°`（不会出现 `-0.0°`）。
    Angle,
    /// 色相（度）：数值同 `Degrees`，滑块的轨道画成一条色相带，一眼看得出落在哪种颜色上。
    Hue,
    /// Caller-supplied formatter (keeps this crate i18n-agnostic).
    Custom(fn(f64) -> String),
}

impl PartialEq for Fmt {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Fmt::Int, Fmt::Int)
            | (Fmt::Signed, Fmt::Signed)
            | (Fmt::Percent, Fmt::Percent)
            | (Fmt::Degrees, Fmt::Degrees)
            | (Fmt::Angle, Fmt::Angle)
            | (Fmt::Hue, Fmt::Hue) => true,
            (Fmt::Fixed(a), Fmt::Fixed(b)) => a == b,
            (Fmt::Custom(a), Fmt::Custom(b)) => std::ptr::fn_addr_eq(*a, *b),
            _ => false,
        }
    }
}

impl Fmt {
    pub fn format(self, v: f64) -> String {
        match self {
            Fmt::Int => format!("{}", v.round() as i64),
            Fmt::Signed => match v.round() as i64 {
                0 => "0".into(),
                n => format!("{n:+}"),
            },
            Fmt::Fixed(d) => {
                let s = format!("{v:.d$}");
                // 不要 “-0.00”
                match s.strip_prefix('-') {
                    Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.into(),
                    _ => s,
                }
            }
            Fmt::Percent => format!("{}%", v.round() as i64),
            Fmt::Degrees | Fmt::Hue => format!("{}°", v.round() as i64),
            Fmt::Angle => {
                let text = format!("{v:.1}");
                format!("{}°", if text == "-0.0" { "0.0" } else { &text })
            }
            Fmt::Custom(f) => f(v),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slider {
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub value: f64,
    pub default: f64,
    pub fmt: Fmt,
}

impl Slider {
    /// 对齐到步长并限制在范围内（顺手去掉 0.1+0.2 这类浮点尾巴）。
    fn snap(&self, v: f64) -> f64 {
        let k = ((v - self.min) / self.step).round();
        let snapped = (self.min + k * self.step) * 1e6;
        (snapped.round() / 1e6).clamp(self.min, self.max)
    }

    /// 当前值在范围里的位置，0..=1。
    fn fraction(&self) -> f64 {
        if self.max > self.min {
            ((self.value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// 数字框正在输入的内容。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Edit {
    buf: String,
    /// 开始输入时的值，Esc 时退回去。
    before: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Number {
    pub label: &'static str,
    pub min: i64,
    pub max: i64,
    pub value: i64,
    pub suffix: &'static str,
    /// 值为 0 时框里改写成的字（“不限”这类：0 在这里是“没有限制”）；空串就照常写 0。
    pub zero: &'static str,
    edit: Option<Edit>,
}

impl Number {
    /// 框里显示的文字：输入到一半时是正在输入的内容。
    pub fn shown(&self) -> String {
        match &self.edit {
            Some(e) => e.buf.clone(),
            None if self.shows_zero() => self.zero.to_string(),
            None => self.value.to_string(),
        }
    }

    /// 框里写的是 [`Number::zero`] 那句话，而不是一个数（此时数的单位也就不必写了）。
    pub fn shows_zero(&self) -> bool {
        self.edit.is_none() && self.value == 0 && !self.zero.is_empty()
    }

    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }

    /// 输入的内容是一个范围内的数就采用，值变了返回真。
    fn apply_edit(&mut self) -> bool {
        let Some(e) = &self.edit else { return false };
        match e.buf.parse::<i64>() {
            Ok(v) if (self.min..=self.max).contains(&v) && v != self.value => {
                self.value = v;
                true
            }
            _ => false,
        }
    }
}

/// 分段单选的格子里画什么。（以前有过图标与色板的渲染,紧凑横条 [`Segments`] 把它们顶替了。）
#[derive(Clone, Debug, PartialEq)]
pub enum ChoiceStyle {
    /// 选项文字（默认）。
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: &'static str,
    pub options: Vec<String>,
    pub selected: usize,
    pub style: ChoiceStyle,
}

/// Graphical preview rendered inside a compact strip [`Seg::Dropdown`] combo box
/// and its matching floating dropdown menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropVisual {
    LineStyle(pikna_raster::LineStyle),
    StartCap(pikna_raster::CapStyle),
    EndCap(pikna_raster::CapStyle),
    /// Magnifier connector style (`0` = None, `1` = Line + Dot, `2` = Line + Box).
    MagConnector(u8),
    /// Crisp numeric or short text readout (e.g. font size `"24"`, counter `"1"`).
    Text(String),
}

/// 紧凑横条里的一段（见 [`Segments`]）。
#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    /// Exclusive icon group (tools): clicking an unselected icon selects it; clicking the
    /// currently selected icon deselects it (`None`) so secondary bars can collapse.
    Icons {
        icons: Vec<crate::icons::Icon>,
        /// Accessible names matching each icon.
        names: Vec<String>,
        selected: Option<usize>,
    },
    /// 动作图标格（撤销、关闭……）：点击即触发，不保持选中；灰着的格点不动。
    Actions {
        icons: Vec<crate::icons::Icon>,
        /// 触发时上报的按钮 id（与 [`Event::Button`] 同一套）。
        ids: Vec<&'static str>,
        names: Vec<String>,
        enabled: Vec<bool>,
    },
    /// Toggle icon buttons (e.g. Fill, Bold, Italic, Arrow, Shadow); active state highlights with accent.
    Toggles {
        icons: Vec<crate::icons::Icon>,
        ids: Vec<&'static str>,
        names: Vec<String>,
        active: Vec<bool>,
        enabled: Vec<bool>,
    },
    /// Compact inline value / dropdown pills (clickable & wheel-tunable on hover).
    Pills {
        labels: Vec<String>,
        ids: Vec<&'static str>,
        names: Vec<String>,
        active: Vec<bool>,
    },
    /// Graphical vector dropdown combo box (`[ <preview> ∨ ]`); clicking opens a floating
    /// visual menu, scrolling wheel on hover cycles directly.
    Dropdown {
        visual: DropVisual,
        id: &'static str,
        name: String,
        open: bool,
        width_em: f32,
    },
    /// Compact inline horizontal slider with live value readout (Mosaic strength, Magnifier zoom).
    InlineSlider {
        id: &'static str,
        name: String,
        min: f64,
        max: f64,
        step: f64,
        value: f64,
        shown: String,
        /// `true` renders a rounded-square thumb (Mosaic); `false` renders a circular thumb (Blur / Magnifier).
        square_thumb: bool,
    },
    /// Per-slot wheel-tunable proportional dots (`<20px`) or numeric tiles (`>=20px`),
    /// matching Snipaste's thickness presets. `selected` is `None` when Fill / Rect / Ellipse
    /// area mode supersedes freehand brush width.
    SizeDots {
        values: Vec<usize>,
        max_val: usize,
        selected: Option<usize>,
        names: Vec<String>,
    },
    /// Compact 2-row color palette with a large Current Color button (`"color_picker"`) on the left.
    Palette {
        current: u32,
        current_name: String,
        picker_open: bool,
        colors: Vec<u32>,
        names: Vec<String>,
        selected: Option<usize>,
    },
    /// 分隔竖线（占一点宽，不可交互）。
    Sep,
}

/// 紧凑横条：一排异质小段——图标组、动作、档位点梯、色板与分隔线拼在同一行里，
/// 标注工具条这类要一眼看完、抬手就点的面板用。交互上所有可点的格编成一串平坦的序号
/// （分隔线不占号）：命中、悬停与键盘焦点都按平坦序号走，段内的位置由字段自己换算。
#[derive(Clone, Debug, PartialEq)]
pub struct Segments {
    pub label: &'static str,
    pub segs: Vec<Seg>,
    /// 键盘焦点停在哪一格（平坦序号）：鼠标点过的格就是它。
    pub cursor: usize,
}

impl Segments {
    /// 可交互的格数（分隔线不算）。
    pub fn cell_count(&self) -> usize {
        self.segs.iter().map(seg_len).sum()
    }

    /// 平坦序号 → (第几段, 段内第几格)。
    pub fn locate(&self, flat: usize) -> Option<(usize, usize)> {
        let mut rest = flat;
        for (si, s) in self.segs.iter().enumerate() {
            let n = seg_len(s);
            if rest < n {
                return Some((si, rest));
            }
            rest = rest.saturating_sub(n);
        }
        None
    }

    /// 段的开头在平坦序号里的位置（排布与命中共用同一个换算）。
    fn base_of(&self, seg: usize) -> usize {
        self.segs.iter().take(seg).map(seg_len).sum()
    }

    /// Select a cell inside a segment (`Icons` / `SizeDots` / `Palette`).
    pub fn select(&mut self, seg: usize, cell: usize) {
        if let Some(s) = self.segs.get_mut(seg) {
            match s {
                Seg::Icons { selected, .. } => *selected = Some(cell),
                Seg::SizeDots { selected, .. } => *selected = Some(cell),
                Seg::Palette { selected, .. } if cell > 0 => *selected = Some(cell - 1),
                _ => {}
            }
        }
        self.cursor = self.base_of(seg) + cell;
    }

    /// Toggle an icon cell inside [`Seg::Icons`] (`Some(cell)` <-> `None`).
    pub fn toggle_icon(&mut self, seg: usize, cell: usize) -> bool {
        let mut changed = false;
        if let Some(Seg::Icons { selected, .. }) = self.segs.get_mut(seg) {
            if *selected == Some(cell) {
                *selected = None;
            } else {
                *selected = Some(cell);
            }
            changed = true;
        }
        self.cursor = self.base_of(seg) + cell;
        changed
    }

    /// 某一格现在点不点得动（灰着的动作格点不动，其余都点得动）。
    pub fn cell_enabled(&self, flat: usize) -> bool {
        match self.locate(flat) {
            Some((si, ci)) => match self.segs.get(si) {
                Some(Seg::Actions { enabled, .. } | Seg::Toggles { enabled, .. }) => {
                    enabled.get(ci).copied().unwrap_or(false)
                }
                _ => true,
            },
            None => false,
        }
    }

    /// 动作格触发时的按钮 id；不是动作格就是 None。
    pub fn action_id(&self, flat: usize) -> Option<&'static str> {
        match self.locate(flat) {
            Some((si, ci)) => match self.segs.get(si) {
                Some(
                    Seg::Actions { ids, .. } | Seg::Toggles { ids, .. } | Seg::Pills { ids, .. },
                ) => ids.get(ci).copied(),
                Some(Seg::Dropdown { id, .. } | Seg::InlineSlider { id, .. }) => Some(*id),
                Some(Seg::Palette { .. }) if ci == 0 => Some("color_picker"),
                _ => None,
            },
            None => None,
        }
    }

    /// 一格的无障碍名称。
    pub fn cell_name(&self, flat: usize) -> String {
        match self.locate(flat) {
            Some((si, ci)) => match self.segs.get(si) {
                Some(
                    Seg::Icons { names, .. }
                    | Seg::Actions { names, .. }
                    | Seg::Toggles { names, .. }
                    | Seg::Pills { names, .. }
                    | Seg::SizeDots { names, .. },
                ) => names.get(ci).cloned().unwrap_or_default(),
                Some(Seg::Dropdown { name, .. } | Seg::InlineSlider { name, .. }) => name.clone(),
                Some(Seg::Palette {
                    current_name,
                    names,
                    ..
                }) => {
                    if ci == 0 {
                        current_name.clone()
                    } else {
                        names.get(ci - 1).cloned().unwrap_or_default()
                    }
                }
                _ => String::new(),
            },
            None => String::new(),
        }
    }
}

fn seg_len(s: &Seg) -> usize {
    match s {
        Seg::Icons { icons, .. } | Seg::Actions { icons, .. } | Seg::Toggles { icons, .. } => {
            icons.len()
        }
        Seg::Pills { labels, .. } => labels.len(),
        Seg::Dropdown { .. } | Seg::InlineSlider { .. } => 1,
        Seg::SizeDots { values, .. } => values.len(),
        Seg::Palette { colors, .. } => 1 + colors.len(),
        Seg::Sep => 0,
    }
}

/// 列表一行右边的四格色板。`alternate` 有值时，每格左半是 `colors`、右半是它
/// （“跟随系统”这样同时代表两套颜色的项用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub colors: [u32; 4],
    pub alternate: Option<[u32; 4]>,
}

/// 列表里的一项：名字，以及写在右边的一小段暗色补充（可以是空串）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub hint: String,
    /// 是一组项目的标题，不是项目：占一行、画得不一样，选不中（键盘、鼠标、滚轮都绕开它）。
    pub heading: bool,
    /// 现在用不了的项目：字画得更暗，其余与别的项目一样（照样选得中，选中了再说明为什么用不了）。
    pub dim: bool,
    /// 树形列表里缩进几层：0 是顶层，子项比父项多一层。列表里只要有一项缩进了，
    /// 就当树画（顶层的字亮一点，子项往里缩）。
    pub depth: u8,
    /// 右边的四格色板（主题这类用颜色辨认的项）。
    pub swatch: Option<Swatch>,
}

impl Item {
    pub fn new(name: &str, hint: &str) -> Item {
        Item {
            name: name.into(),
            hint: hint.into(),
            heading: false,
            dim: false,
            depth: 0,
            swatch: None,
        }
    }

    /// 灰着的一项（见 [`Item::dim`]）。
    pub fn dimmed(name: &str, hint: &str) -> Item {
        Item {
            dim: true,
            ..Item::new(name, hint)
        }
    }

    /// 一组项目的标题行。
    pub fn heading(name: &str) -> Item {
        Item {
            heading: true,
            ..Item::new(name, "")
        }
    }

    /// 缩进 `depth` 层（见 [`Item::depth`]）。
    pub fn nested(mut self, depth: u8) -> Item {
        self.depth = depth;
        self
    }

    /// 右边画上四格色板（见 [`Item::swatch`]）。
    pub fn with_swatch(mut self, colors: [u32; 4], alternate: Option<[u32; 4]>) -> Item {
        self.swatch = Some(Swatch { colors, alternate });
        self
    }
}

/// 竖排的列表：一项一行，选中的一行亮着。项目多时只露出 `rows` 行，
/// 用滚轮、方向键或右边的滚动条看别的项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    pub items: Vec<Item>,
    pub selected: usize,
    /// 最多同时露出几行。
    pub rows: usize,
    /// 项目不够也占满 `rows` 行（见 [`Field::with_full_height`]）。
    full: bool,
    /// 点在已经选着的那一项上也报一次变化（见 [`Field::with_repeat_clicks`]）。
    repeat: bool,
    /// 跟着窗口高度伸缩（见 [`Field::with_flex`]）：最少露出这么多行，0 是不伸缩。
    /// 伸缩的列表 `rows` 是排布时按窗口剩下的地方算出来的。
    flex: usize,
    /// 不画凹下去的框与行间的细线（见 [`Field::with_plain`]）。
    plain: bool,
    /// 露出的第一项。
    top: usize,
}

impl List {
    /// 实际露出几行：项目不够就少露，至少一行（空列表也占一行的地方）；
    /// 要求占满的列表一直是 `rows` 行。
    fn shown(&self) -> usize {
        if self.full {
            self.rows
        } else {
            self.rows.min(self.items.len()).max(1)
        }
    }

    /// 项目比露出的行数多，要用滚动条。
    pub fn scrollable(&self) -> bool {
        self.items.len() > self.shown()
    }

    fn max_top(&self) -> usize {
        self.items.len().saturating_sub(self.shown())
    }

    /// 露出的第一项。
    pub fn top(&self) -> usize {
        self.top.min(self.max_top())
    }

    /// 让选中的那一项落在露出的行里（已经在里面就不动）。选中的是一组的第一项时，
    /// 连它头上的标题一起露出来：翻到这一组，总要看得见它叫什么。
    fn reveal(&mut self) {
        let shown = self.shown();
        self.top = self.top();
        let head = self
            .selected
            .checked_sub(1)
            .filter(|&k| self.items.get(k).is_some_and(|item| item.heading))
            .unwrap_or(self.selected);
        if head < self.top {
            self.top = head;
        } else if self.selected >= self.top + shown {
            self.top = self.selected + 1 - shown;
        }
        self.top = self.top.min(self.max_top());
    }

    /// 第 `k` 项选得中吗（标题行选不中）。
    fn selectable(&self, k: usize) -> bool {
        self.items.get(k).is_some_and(|item| !item.heading)
    }

    /// 从第 `from` 项起朝 `dir`（1 往后，-1 往前）找第一个选得中的；找不到是 `None`。
    fn seek(&self, from: isize, dir: isize) -> Option<usize> {
        let mut k = from;
        while (0..self.items.len() as isize).contains(&k) {
            if self.selectable(k as usize) {
                return Some(k as usize);
            }
            k += dir;
        }
        None
    }

    /// 离第 `k` 项最近的选得中的一项：先往后找，后面没有了往前找；一项也选不中就是 `k` 自己。
    fn nearest(&self, k: usize) -> usize {
        let k = k.min(self.items.len().saturating_sub(1));
        self.seek(k as isize, 1)
            .or_else(|| self.seek(k as isize, -1))
            .unwrap_or(k)
    }

    /// 露出的范围往下（正数）或往上（负数）挪 `by` 行；真挪动了返回真。
    fn scroll_by(&mut self, by: isize) -> bool {
        let to = (self.top() as isize + by).clamp(0, self.max_top() as isize) as usize;
        let moved = to != self.top();
        self.top = to;
        moved
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub label: String,
    pub on: bool,
}

/// 按钮的用途：Enter 触发主按钮，Esc 触发取消按钮。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Normal,
    Primary,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub id: &'static str,
    pub label: String,
    pub role: Role,
    pub enabled: bool,
}

impl Button {
    pub fn new(id: &'static str, label: &str, role: Role) -> Self {
        Self {
            id,
            label: label.into(),
            role,
            enabled: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub label: String,
    /// 0..=1。
    pub frac: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    /// 一段说明文字（可以用 `\n` 分行）。
    Text(String),
    /// 面板要告诉人的结果（如保存后的文件大小）：第一行用正文色，醒目；其余是暗一点的补充。
    Lead(String),
    /// 与上一行拉开一点距离。
    Gap,
    /// 一条分隔线（上下各留一点空）：把面板分成几块，每块各管一件事。
    Rule,
    Slider(Slider),
    Number(Number),
    /// 横排分段的单选，选项少而短时用。
    Choice(Choice),
    /// 竖排的列表，项目多时带滚动条（命令清单之类）。
    List(List),
    Check(Check),
    /// 单行文字框（注释……），能用输入法打中文。
    Input(Input),
    /// 靠右排的一行按钮。
    Buttons(Vec<Button>),
    Progress(Progress),
    /// 紧凑横条：异质小段拼成的一行（见 [`Segments`]）。
    Segments(Segments),
}

impl Field {
    pub fn text(s: &str) -> Field {
        Field::Text(s.into())
    }

    pub fn lead(s: &str) -> Field {
        Field::Lead(s.into())
    }

    pub fn slider(
        label: &'static str,
        min: f64,
        max: f64,
        step: f64,
        default: f64,
        fmt: Fmt,
    ) -> Field {
        Field::Slider(Slider {
            label,
            min,
            max,
            step,
            value: default,
            default,
            fmt,
        })
    }

    pub fn number(
        label: &'static str,
        min: i64,
        max: i64,
        value: i64,
        suffix: &'static str,
    ) -> Field {
        Field::Number(Number {
            label,
            min,
            max,
            value: value.clamp(min, max),
            suffix,
            zero: "",
            edit: None,
        })
    }

    /// 数字框的值为 0 时显示 `text`（见 [`Number::zero`]）；别的字段原样返回。
    pub fn with_zero(mut self, text: &'static str) -> Field {
        if let Field::Number(n) = &mut self {
            n.zero = text;
        }
        self
    }

    pub fn choice(label: &'static str, options: &[&str], selected: usize) -> Field {
        Field::Choice(Choice {
            label,
            options: options.iter().map(|s| s.to_string()).collect(),
            selected: selected.min(options.len().saturating_sub(1)),
            style: ChoiceStyle::Text,
        })
    }

    /// 列表：每项一行，没有补充文字，全部露出（只有测试要用）。
    pub fn list(options: &[&str], selected: usize) -> Field {
        let items = options.iter().map(|name| Item::new(name, "")).collect();
        Field::list_of(items, selected, options.len())
    }

    /// 列表：最多同时露出 `rows` 行，项目更多就带滚动条；`selected` 那一项一开始就在露出的行里。
    pub fn list_of(items: Vec<Item>, selected: usize, rows: usize) -> Field {
        let mut list = List {
            selected: selected.min(items.len().saturating_sub(1)),
            items,
            rows: rows.max(1),
            full: false,
            repeat: false,
            flex: 0,
            plain: false,
            top: 0,
        };
        list.selected = list.nearest(list.selected);
        list.reveal();
        Field::List(list)
    }

    /// 列表一直占满它的行数，项目不够就留空行：边搜边筛的列表用它，面板的高度才不会
    /// 随筛出来的条数忽高忽低。别的字段原样返回。
    pub fn with_full_height(mut self) -> Field {
        if let Field::List(l) = &mut self {
            l.full = true;
            l.reveal();
        }
        self
    }

    /// 列表跟着窗口的高度伸缩：它所在的那一栏里，别的字段占完之后剩下的地方都归它，
    /// 至少露出 `min_rows` 行（只在铺满窗口的停靠布局里有用，见 [`Form::set_dock`]）；
    /// 同时占满露出的行，项目不够就留空行。别的字段原样返回。
    pub fn with_flex(mut self, min_rows: usize) -> Field {
        if let Field::List(l) = &mut self {
            l.flex = min_rows.max(1);
            l.rows = l.flex;
            l.full = true;
            l.reveal();
        }
        self
    }

    /// 列表不画凹下去的框与行间的细线：直接坐在窗口的底上，导航树这样的列表用它。
    /// 别的字段原样返回。
    pub fn with_plain(mut self) -> Field {
        if let Field::List(l) = &mut self {
            l.plain = true;
        }
        self
    }

    /// 用鼠标点在已经选着的那一项上，也报一次变化（默认不报：选中的项没变）。
    /// 选中哪一项并不代表列表之外的状态时用：识别文字的列表高亮着一行，
    /// 而真正选了几行是另一回事，点这一行就是要“只选它”。别的字段原样返回。
    pub fn with_repeat_clicks(mut self) -> Field {
        if let Field::List(l) = &mut self {
            l.repeat = true;
        }
        self
    }

    pub fn check(label: &str, on: bool) -> Field {
        Field::Check(Check {
            label: label.into(),
            on,
        })
    }

    /// 文字框：起始内容 `text`（太长就截断），至多容纳 `max_chars` 个字符。
    pub fn input(label: &'static str, text: &str, max_chars: usize) -> Field {
        Field::Input(Input::new(label, text, max_chars))
    }

    /// 文字框是空的时候写在里面的话；别的字段原样返回。
    pub fn with_hint(mut self, hint: &'static str) -> Field {
        if let Field::Input(t) = &mut self {
            t.hint = hint;
        }
        self
    }

    /// 紧凑横条（见 [`Segments`]）。
    pub fn segments(label: &'static str, segs: Vec<Seg>) -> Field {
        Field::Segments(Segments {
            label,
            segs,
            cursor: 0,
        })
    }

    pub fn buttons(list: Vec<Button>) -> Field {
        Field::Buttons(list)
    }

    pub fn progress(label: &str) -> Field {
        Field::Progress(Progress {
            label: label.into(),
            frac: 0.0,
        })
    }
}

/// 键盘焦点所在：哪个字段，以及字段里的第几个部件（按钮行里是第几个按钮，其余恒为 0）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Focus {
    field: usize,
    sub: usize,
}

/// 按住鼠标时正在做的事。
#[derive(Clone, Copy, Debug)]
enum Drag {
    Slider(usize),
    /// Dragging an inline slider inside a compact segment row (`field`, `seg`).
    SegSlider {
        field: usize,
        seg: usize,
        rect: Rect,
    },
    /// Dragging a palette swatch to swap it with another swatch.
    PaletteSwatch {
        field: usize,
        seg: usize,
        from: usize,
    },
    /// 拖着列表的滚动条（第几个字段）。
    Scroll(usize),
    /// 拖动面板：指针相对面板左上角的偏移。
    Panel {
        dx: i32,
        dy: i32,
    },
    /// 按下了按钮，松开时还在上面才算点击。
    Press(Focus),
    /// 在文字框里按着左键拖着选字：文字框是第几个字段，指针最近一次在窗口里的横坐标
    /// （指针停在文字框之外不动时，选区要靠它按时间继续往那一侧走，见 [`Form::autoscroll`]）。
    Text {
        field: usize,
        x: i32,
    },
}

/// 铺满窗口的停靠布局（见 [`Form::set_dock`]）里，一个字段放在窗口的哪一块。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Slot {
    /// 窗口顶上通栏的一条（全局的搜索框）。
    Top,
    /// 顶栏之下、左边的一栏（导航树）。
    Side,
    /// 顶栏之下、侧栏之右的其余地方（页面本身）。没有侧栏字段时它占满整个宽度。
    #[default]
    Body,
    /// 正文那一栏的最底下，贴着窗口下缘（按钮条）：页面内容再少，它也在窗口底部。
    Foot,
}

pub struct Form {
    title: String,
    fields: Vec<Field>,
    focus: Option<Focus>,
    hover: Option<Focus>,
    drag: Option<Drag>,
    /// 用户拖动后面板左上角的位置；没拖过就用默认位置（默认靠窗口右侧、上下居中，
    /// 见 [`Form::set_centered`]）。
    moved: Option<(i32, i32)>,
    /// 面板默认摆在窗口正中，而不是靠右。
    centered: bool,
    /// 面板钉在窗口里的一列上（编辑视图右边那一列，见 [`Form::set_column`]）：贴着这一列的上沿、
    /// 左右各留一份边距，不能拖开；`None` 是平常浮在窗口里、能拖着走的面板。
    column: Option<Rect>,
    /// 用紧凑的尺寸排布（见 [`Form::set_compact`]）。
    compact: bool,
    /// Snipaste-style zero-padding flush toolbar strip chrome (`Form::set_strip`).
    strip: bool,
    /// 面板的宽度，单位是 em（见 [`Form::set_width`]）。
    width_em: f32,
    m: Metrics,
    /// 各字段在窗口里的位置（上一次 [`Form::layout`] 的结果）。
    rows: Vec<Rect>,
    panel: Rect,
    /// 上一次排布时的窗口宽、高与字号：换内容（[`Form::replace`]）后据此马上重排。
    last_layout: (i32, i32, u32),
    /// 被停用的字段（见 [`Form::set_field_enabled`]）。
    off: Vec<usize>,
    /// 被隐藏的字段（见 [`Form::set_field_hidden`]）。
    hidden: Vec<usize>,
    /// 说明文字至少占几行：（第几个字段，行数），见 [`Form::reserve_lines`]。
    reserved: Vec<(usize, usize)>,
    /// 指针压着的字段（不论停用与否、有没有悬停高亮），见 [`Form::pointed`]。
    pointed: Option<usize>,
    /// 焦点所在的文字框里，光标在窗口中的位置（上一次绘制时量的，见 [`Form::caret_rect`]）。
    caret_at: Cell<Option<Rect>>,
    /// 铺满窗口的停靠布局（见 [`Form::set_dock`]）：侧栏的宽度（em）；`None` 是平常浮在窗口里的面板。
    dock: Option<f32>,
    /// 停靠布局里各字段放在窗口的哪一块；没记的字段在 [`Slot::Body`]。
    slots: Vec<Slot>,
    /// 停靠布局里窗口至少要多大：伸缩的列表只留最少的行数时的样子。
    dock_min: (i32, i32),
    /// 停靠布局里侧栏的底：从窗口左缘到分隔线，没有侧栏字段是 `None`（绘制用）。
    side_back: Option<Rect>,
    /// 停靠布局里顶栏之下的那条分隔线（绘制用）：顶栏是空的是 `None`。
    top_rule: Option<i32>,
}

impl Form {
    pub fn new(title: &str, fields: Vec<Field>) -> Self {
        let mut form = Self {
            title: title.into(),
            fields,
            focus: None,
            hover: None,
            drag: None,
            moved: None,
            centered: false,
            column: None,
            compact: false,
            strip: false,
            width_em: layout::PANEL_EM,
            m: Metrics::new(14),
            rows: Vec::new(),
            panel: Rect::default(),
            last_layout: (0, 0, 14),
            off: Vec::new(),
            hidden: Vec::new(),
            reserved: Vec::new(),
            pointed: None,
            caret_at: Cell::new(None),
            dock: None,
            slots: Vec::new(),
            dock_min: (0, 0),
            side_back: None,
            top_rule: None,
        };
        form.focus = form.initial_focus();
        form.layout(0, 0, 14);
        form
    }

    /// 换一套标题与内容（转换面板从“设置”走到“进行中”再到“完成”）：用户拖动过的位置保留，
    /// 键盘焦点按新面板重新落位（见 [`Form::initial_focus`]），悬停与拖动的状态清掉，字段全部恢复启用、
    /// 不再隐藏，也不再预留说明文字的行数。
    pub fn replace(&mut self, title: &str, fields: Vec<Field>) {
        self.title = title.into();
        self.fields = fields;
        self.slots.clear();
        self.off.clear();
        self.hidden.clear();
        self.reserved.clear();
        self.focus = self.initial_focus();
        self.hover = None;
        self.pointed = None;
        self.drag = None;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 只换第 `keep` 个字段之后的内容：前面的字段（停靠布局里的顶栏、侧栏）连同它们的位置、
    /// 停用与隐藏的状态、键盘焦点（焦点在它们上面时）都不动——搜索框里的字、导航树滚到的位置都留着；
    /// 换掉的部分按 [`Form::replace`] 的规矩处理：悬停与拖动的状态清掉，字段全部恢复启用、不再隐藏，
    /// 焦点原本在被换掉的部分里，就重新落位。
    pub fn replace_after(&mut self, keep: usize, fields: Vec<Field>) {
        let keep = keep.min(self.fields.len());
        self.fields.truncate(keep);
        self.fields.extend(fields);
        self.slots.truncate(keep);
        self.off.retain(|&i| i < keep);
        self.hidden.retain(|&i| i < keep);
        self.reserved.retain(|&(i, _)| i < keep);
        if self.focus.is_none_or(|f| f.field >= keep) {
            self.focus = self.initial_focus();
        }
        self.hover = None;
        self.pointed = None;
        self.drag = None;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    // ───────────── 焦点 ─────────────

    /// 键盘焦点能停的地方，按 Tab 顺序。
    fn stops(&self) -> Vec<Focus> {
        let mut v = Vec::new();
        for (i, f) in self.fields.iter().enumerate() {
            if self.off.contains(&i) || self.hidden.contains(&i) {
                continue;
            }
            match f {
                Field::Slider(_)
                | Field::Number(_)
                | Field::Input(_)
                | Field::Choice(_)
                | Field::List(_)
                | Field::Check(_)
                | Field::Segments(_) => v.push(Focus { field: i, sub: 0 }),
                Field::Buttons(bs) => {
                    for (k, _) in bs.iter().enumerate().filter(|(_, b)| b.enabled) {
                        v.push(Focus { field: i, sub: k });
                    }
                }
                Field::Text(_) | Field::Lead(_) | Field::Gap | Field::Rule | Field::Progress(_) => {
                }
            }
        }
        v
    }

    fn move_focus(&mut self, dir: i32) {
        let stops = self.stops();
        if stops.is_empty() {
            self.focus = None;
            return;
        }
        let n = stops.len() as i32;
        let at = self.focus.and_then(|f| stops.iter().position(|s| *s == f));
        let next = match at {
            Some(i) => (i as i32 + dir).rem_euclid(n),
            None if dir >= 0 => 0,
            None => n - 1,
        };
        self.focus = Some(stops[next as usize]);
    }

    /// 把数字框里输入到一半的内容定下来：空的或不是数就退回原值，越界就压到范围里。
    fn commit(&mut self) -> Event {
        let mut ev = Event::None;
        for (i, f) in self.fields.iter_mut().enumerate() {
            let Field::Number(n) = f else { continue };
            let Some(e) = n.edit.take() else { continue };
            if let Ok(v) = e.buf.parse::<i64>() {
                let v = v.clamp(n.min, n.max);
                if v != n.value {
                    n.value = v;
                    ev = Event::Changed(i);
                }
            } else if n.value != e.before {
                // 输入被清空：退回开始输入前的值
                n.value = e.before;
                ev = Event::Changed(i);
            }
        }
        ev
    }
}

#[cfg(test)]
mod column_tests;
#[cfg(test)]
mod dock_tests;
#[cfg(test)]
mod fit_tests;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod tests;
