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

mod draw;
mod input;
pub mod layout;
mod text_input;

use std::cell::Cell;

use crate::i18n::{tr, tr_fmt};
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    /// 颜色数的档位：`1..=8` 档是 2 的几次方（`2 色`、`4 色`……`256 色`），再往上是“全彩”。
    Colors,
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
            Fmt::Colors => match v.round() as i64 {
                n @ 1..=8 => tr_fmt!("{count} 色", count = 1u32 << n),
                _ => tr("全彩").into(),
            },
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: &'static str,
    pub options: Vec<String>,
    pub selected: usize,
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
}

impl Item {
    pub fn new(name: &str, hint: &str) -> Item {
        Item {
            name: name.into(),
            hint: hint.into(),
            heading: false,
            dim: false,
            depth: 0,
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
        })
    }

    /// 列表：每项一行，没有补充文字，全部露出（只有测试要用）。
    #[cfg(test)]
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

    // ───────────── 取值与改值（给工具用） ─────────────

    pub fn slider(&self, i: usize) -> f64 {
        match self.fields.get(i) {
            Some(Field::Slider(s)) => s.value,
            _ => 0.0,
        }
    }

    pub fn number(&self, i: usize) -> i64 {
        match self.fields.get(i) {
            Some(Field::Number(n)) => n.value,
            _ => 0,
        }
    }

    pub fn selected(&self, i: usize) -> usize {
        match self.fields.get(i) {
            Some(Field::Choice(c)) => c.selected,
            Some(Field::List(l)) => l.selected,
            _ => 0,
        }
    }

    pub fn checked(&self, i: usize) -> bool {
        matches!(self.fields.get(i), Some(Field::Check(c)) if c.on)
    }

    /// 文字框里现在的文字。
    pub fn input(&self, i: usize) -> &str {
        match self.fields.get(i) {
            Some(Field::Input(t)) => t.text(),
            _ => "",
        }
    }

    pub fn set_slider(&mut self, i: usize, v: f64) {
        if let Some(Field::Slider(s)) = self.fields.get_mut(i) {
            s.value = s.snap(v);
        }
    }

    pub fn set_number(&mut self, i: usize, v: i64) {
        if let Some(Field::Number(n)) = self.fields.get_mut(i) {
            n.value = v.clamp(n.min, n.max);
            n.edit = None;
        }
    }

    pub fn set_selected(&mut self, i: usize, k: usize) {
        match self.fields.get_mut(i) {
            Some(Field::Choice(c)) => c.selected = k.min(c.options.len().saturating_sub(1)),
            Some(Field::List(l)) => {
                l.selected = l.nearest(k);
                l.reveal();
            }
            _ => {}
        }
    }

    /// 换掉列表的内容（比如某一项右边的补充文字变了）：选中项与露出的位置尽量不动
    /// （选中项落在标题行上，就挪到最近的一项）。
    pub fn set_items(&mut self, i: usize, items: Vec<Item>) {
        let Some(Field::List(l)) = self.fields.get_mut(i) else {
            return;
        };
        l.selected = l.selected.min(items.len().saturating_sub(1));
        l.items = items;
        l.selected = l.nearest(l.selected);
        l.reveal();
        // 项目数变了，列表占的行数可能跟着变，面板的高度也就变了
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 面板宽 `em_units` 个字号（默认见 [`layout::PANEL_EM`]）：内容多的面板要放宽些。
    pub fn set_width(&mut self, em_units: f32) {
        self.width_em = em_units;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 紧凑排布：字小一成，行距与留白收紧（见 [`Metrics::compact`]）。内容多的面板用它。
    /// 宽度（[`Form::set_width`]）按紧凑之后的字号算。
    pub fn set_compact(&mut self, on: bool) {
        self.compact = on;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 没拖动过的面板默认摆在窗口正中（`true`），还是靠右、上下居中（`false`，
    /// 要对着图调的面板这样摆，图才露在旁边）。
    pub fn set_centered(&mut self, on: bool) {
        self.centered = on;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 把面板钉在窗口里 `column` 那一列上（`None` 是放开，回到浮在窗口里的样子）：面板贴着这一列的
    /// 上沿、左右各留一份边距，标题栏不再是拖动的把手。编辑视图里对着图改的面板这样排在窗口右边，
    /// 不盖在图上。列宽按 [`Form::column_width`] 留，窗口不够高时由调用方撑大窗口
    /// （最矮多少见 [`Form::min_window`]）。
    pub fn set_column(&mut self, column: Option<Rect>) {
        if self.column == column {
            return;
        }
        self.column = column;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 面板钉在一列上时，这一列要多宽：面板的宽度加两边的边距。字号 `em` 下的值，
    /// 不用先排布过——窗口留多宽的边要在排布之前就知道。
    pub fn column_width(&self, em: u32) -> i32 {
        let m = self.sized(em);
        m.panel_w + 2 * m.margin
    }

    /// 字号 `em` 下排布这个面板用的各项尺寸。标签列与面板的宽度随内容撑开：英文的标签与选项比中文
    /// 长得多，固定的宽度放不下；原来放得下的（中文）宽度一点不变。
    fn sized(&self, em: u32) -> Metrics {
        let mut m = if self.compact {
            Metrics::compact(em)
        } else {
            Metrics::new(em)
        };
        let widest = self
            .fields
            .iter()
            .map(|f| label_width(f, m.em))
            .max()
            .unwrap_or(0);
        m.fit_labels(widest);
        m.panel_w = self.min_width(&m).max(self.needed_width(&m) + 2 * m.pad);
        m
    }

    /// 面板的最小宽度（[`Form::set_width`]）。
    fn min_width(&self, m: &Metrics) -> i32 {
        (m.em as f32 * self.width_em).round() as i32
    }

    /// 字段里标签与控件、选项与按钮挤在一行的那几种，一行至少要多宽才放得下；
    /// 不超过 [`layout::PANEL_MAX_EM`]。
    fn needed_width(&self, m: &Metrics) -> i32 {
        let widest = self
            .fields
            .iter()
            .map(|f| match f {
                Field::Choice(c) => layout::choice_need(!c.label.is_empty(), &c.options, m),
                Field::Buttons(bs) => {
                    let labels: Vec<&str> = bs.iter().map(|b| b.label.as_str()).collect();
                    layout::buttons_need(&labels, m)
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        let cap = (m.em as f32 * layout::PANEL_MAX_EM).round() as i32 - 2 * m.pad;
        widest.min(cap)
    }

    /// 说明文字换了、行数跟着变之后，按上一次的窗口与字号重排（文字的行数决定那一行有多高；
    /// [`Form::set_text`] 只换字，不重排）。
    pub fn relayout(&mut self) {
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 键盘焦点所在的字段。
    pub fn focused(&self) -> Option<usize> {
        self.focus.map(|f| f.field)
    }

    /// 键盘焦点正落在哪个按钮上（按钮的编号）；不在按钮上是 `None`。
    #[cfg(test)]
    pub fn focused_button(&self) -> Option<&'static str> {
        let f = self.focus?;
        match self.fields.get(f.field)? {
            Field::Buttons(bs) => bs.get(f.sub).map(|b| b.id),
            _ => None,
        }
    }

    /// 把键盘焦点放到第 `i` 个字段上（换了一套内容之后接着在原来的地方操作）；
    /// 它不是个能停的地方（说明文字、停用的字段）就不动。
    pub fn focus_on(&mut self, i: usize) {
        if let Some(stop) = self.stops().into_iter().find(|f| f.field == i) {
            self.focus = Some(stop);
        }
    }

    pub fn set_checked(&mut self, i: usize, on: bool) {
        if let Some(Field::Check(c)) = self.fields.get_mut(i) {
            c.on = on;
        }
    }

    /// 把第 `i` 个字段整个换成 `field`（换了一项设置，编辑区从开关变成输入框）；
    /// 别的字段、列表滚动的位置都不动。
    pub fn set_field(&mut self, i: usize, field: Field) {
        let Some(slot) = self.fields.get_mut(i) else {
            return;
        };
        *slot = field;
        // 悬停在被换掉的字段上：旧的部件编号对新字段未必有意义
        if self.hover.is_some_and(|h| h.field == i) {
            self.hover = None;
        }
        self.fix_focus();
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    pub fn set_text(&mut self, i: usize, s: &str) {
        match self.fields.get_mut(i) {
            Some(Field::Text(t) | Field::Lead(t)) => *t = s.into(),
            Some(Field::Check(c)) => c.label = s.into(),
            Some(Field::Progress(p)) => p.label = s.into(),
            Some(Field::Input(t)) => t.set(s),
            _ => {}
        }
    }

    /// 选中文字框里第 `lo` 到第 `hi` 个字符（含头不含尾）：接着键入就是换掉它们。
    pub fn select_range(&mut self, i: usize, lo: usize, hi: usize) {
        if let Some(Field::Input(t)) = self.fields.get_mut(i) {
            t.select(lo, hi);
        }
    }

    pub fn set_progress(&mut self, i: usize, frac: f32) {
        if let Some(Field::Progress(p)) = self.fields.get_mut(i) {
            p.frac = frac.clamp(0.0, 1.0);
        }
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        for f in &mut self.fields {
            if let Field::Buttons(bs) = f {
                for b in bs.iter_mut().filter(|b| b.id == id) {
                    b.enabled = enabled;
                }
            }
        }
        self.fix_focus();
    }

    /// 停用或启用整个第 `i` 个字段（滑块、数字框、选项、复选框……）：停用的字段画得发灰，
    /// 点它、滚轮、键盘都不起作用，Tab 也跳过它。按钮用 [`Form::set_enabled`] 按编号来。
    pub fn set_field_enabled(&mut self, i: usize, enabled: bool) {
        self.off.retain(|&k| k != i);
        if !enabled && i < self.fields.len() {
            self.off.push(i);
        }
        self.fix_focus();
    }

    /// 第 `i` 个字段是不是隐藏着（见 [`Form::set_field_hidden`]）。
    pub fn is_hidden(&self, i: usize) -> bool {
        self.hidden.contains(&i)
    }

    /// 隐藏或显示整个第 `i` 个字段：隐藏的字段不占地方、不画、点不到，Tab 也跳过它；
    /// 它的值照旧留着，取值与改值都照常。面板随之变高变矮。
    ///
    /// 同 [`Form::set_field_enabled`] 分工：选项这会儿用不上、但让人看得出它在（过会儿选了别的就有用）的，停用；
    /// 选项同眼下的选择压根无关的（选了存成 PNG，“JPG 质量”就与它无关），隐藏，别占着地方、也别让人纳闷为什么灰着。
    ///
    /// 面板变高变矮时左上角留在原处，不按窗口重新居中：点着的那一行（比如选格式的那一排）才不会随之跳走。
    /// 刚建好、还没按窗口排过版时没有“原处”可言，照常排。
    pub fn set_field_hidden(&mut self, i: usize, hidden: bool) {
        if i >= self.fields.len() || self.hidden.contains(&i) == hidden {
            return;
        }
        if self.moved.is_none()
            && self.column.is_none()
            && self.dock.is_none()
            && self.last_layout.0 > 0
        {
            self.moved = Some((self.panel.x, self.panel.y));
        }
        if hidden {
            self.hidden.push(i);
        } else {
            self.hidden.retain(|&k| k != i);
        }
        self.fix_focus();
        self.relayout();
    }

    /// 键盘焦点落在刚被停用的东西上：按刚出现时的规矩（[`Form::initial_focus`]）重新落位。
    fn fix_focus(&mut self) {
        if self.focus.is_some_and(|f| !self.stops().contains(&f)) {
            self.focus = self.initial_focus();
        }
    }

    /// 面板刚出现时键盘焦点的落点：第一个能编辑的控件；整个面板只剩按钮时落在主按钮上；
    /// 连主按钮都没有就先不落——免得一下 Enter 就按中“取消转换”之类的按钮。
    fn initial_focus(&self) -> Option<Focus> {
        let stops = self.stops();
        let is_button = |f: &Focus| matches!(self.fields[f.field], Field::Buttons(_));
        let is_primary = |f: &Focus| matches!(&self.fields[f.field], Field::Buttons(bs) if bs[f.sub].role == Role::Primary);
        stops
            .iter()
            .copied()
            .find(|f| !is_button(f))
            .or_else(|| stops.iter().copied().find(is_primary))
    }

    /// 读某个字段（只有测试要核对面板里的内容）。
    #[cfg(test)]
    pub fn field(&self, i: usize) -> Option<&Field> {
        self.fields.get(i)
    }

    /// 面板的标题（只有测试要核对）。
    #[cfg(test)]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// 面板上所有的文字（标题与各字段）连成一个串（只有测试要核对：英文界面里有没有漏网的汉字）。
    #[cfg(test)]
    pub fn dump(&self) -> String {
        let mut out = format!("{}\n", self.title);
        for field in &self.fields {
            out.push_str(&format!("{field:?}\n"));
        }
        out
    }

    /// 行首标签那一列里放文字的宽度，像素（只有测试要核对：标签有没有被省略）。
    #[cfg(test)]
    pub fn label_room(&self) -> i32 {
        self.m.label_room()
    }

    /// 排布实际用的字号，像素。紧凑排布的比传给 [`Form::layout`] 的小一点（只有测试要核对）。
    #[cfg(test)]
    pub fn em(&self) -> i32 {
        self.m.em
    }

    /// 第 `i` 个字段是不是启用着（没停用；隐藏与否另算，见 [`Form::is_hidden`]）。
    pub fn field_enabled(&self, i: usize) -> bool {
        !self.off.contains(&i)
    }

    /// 指针眼下压着第几个字段：只看位置，停用的、没有悬停高亮的（说明文字、空隙）也算；
    /// 隐藏的字段高是 0，压不着。指针不在面板里是 `None`。工具据此在说明区里讲指针指着的那一项
    /// ——灰着的选项最需要讲一讲为什么灰。
    pub fn pointed(&self) -> Option<usize> {
        self.pointed
    }

    /// 第 `i` 个字段（说明文字）至少占 `lines` 行高：文字再短也留够，面板的高度才不会随文字的长短跳；
    /// 写长了超出的话照常撑高，不会截掉。给“指到哪一项就在这里说明哪一项”的说明区用。
    pub fn reserve_lines(&mut self, i: usize, lines: usize) {
        if i >= self.fields.len() {
            return;
        }
        match self.reserved.iter_mut().find(|(k, _)| *k == i) {
            Some(slot) => slot.1 = lines,
            None => self.reserved.push((i, lines)),
        }
        self.relayout();
    }

    /// 按钮 `id` 是不是启用着（只有测试要核对）；没有这个按钮为 `None`。
    #[cfg(test)]
    pub fn button_enabled(&self, id: &str) -> Option<bool> {
        self.fields.iter().find_map(|f| match f {
            Field::Buttons(bs) => bs.iter().find(|b| b.id == id).map(|b| b.enabled),
            _ => None,
        })
    }

    // ───────────── 布局 ─────────────

    /// 第 `i` 个字段排布时占多高：隐藏的不占，预留了行数的（[`Form::reserve_lines`]）至少占那么高。
    fn height_of(&self, i: usize, field: &Field, m: &Metrics, width: i32) -> i32 {
        if self.hidden.contains(&i) {
            return 0;
        }
        let natural = row_height(field, m, width);
        match self.reserved.iter().find(|(k, _)| *k == i) {
            Some(&(_, lines)) => natural.max(m.line * lines as i32),
            None => natural,
        }
    }

    /// 按窗口大小与字号重新排布。窗口比面板小就贴着左上角，由调用方决定要不要撑大窗口。
    pub fn layout(&mut self, win_w: i32, win_h: i32, em: u32) {
        self.last_layout = (win_w, win_h, em);
        self.m = self.sized(em);
        if let Some(side_em) = self.dock {
            self.layout_docked(win_w, win_h, side_em);
            return;
        }
        let m = self.m;
        let heights: Vec<i32> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| self.height_of(i, f, &m, m.content_w()))
            .collect();
        let h = m.title_h + heights.iter().sum::<i32>() + m.pad;
        let w = m.panel_w;
        let home_x = if self.centered {
            (win_w - w) / 2
        } else {
            win_w - w - m.margin
        };
        let (x, y) = match self.column {
            Some(col) => (col.x + m.margin, col.y + m.margin),
            None => self.moved.unwrap_or((home_x, (win_h - h) / 2)),
        };
        let x = x.clamp(0, (win_w - w).max(0));
        let y = y.clamp(0, (win_h - h).max(0));
        self.panel = Rect::new(x, y, w, h);
        let mut at = y + m.title_h;
        self.rows = heights
            .iter()
            .map(|&rh| {
                let r = Rect::new(x + m.pad, at, m.content_w(), rh);
                at += rh;
                r
            })
            .collect();
    }

    /// 铺满窗口的停靠布局：面板就是整个窗口，没有标题栏、不能拖动；字段按 [`Slot`] 分在顶栏、侧栏、
    /// 正文与正文底部的按钮条四块（见 [`Form::set_slot`]），顶栏通栏，侧栏宽 `side_em` 个字号，
    /// 正文与按钮条占其余的宽度；跟着窗口伸缩的列表（[`Field::with_flex`]）把各栏剩下的高度占满。
    /// [`Form::set_width`] 在这里指的是正文至少要多宽。窗口至少多大见 [`Form::min_window`]。
    pub fn set_dock(&mut self, side_em: f32) {
        self.dock = Some(side_em);
        self.relayout();
    }

    /// 停靠布局里把第 `i` 个字段放到 `slot` 那一块。
    pub fn set_slot(&mut self, i: usize, slot: Slot) {
        if self.slots.len() <= i {
            self.slots.resize(i + 1, Slot::Body);
        }
        self.slots[i] = slot;
        self.relayout();
    }

    /// 第 `i` 个字段放在停靠布局的哪一块（没记的在正文）。
    pub fn slot_of(&self, i: usize) -> Slot {
        self.slots.get(i).copied().unwrap_or_default()
    }

    /// 现在有多少个字段。
    pub fn field_count(&self) -> usize {
        self.fields.len()
    }

    /// 停靠布局的排布：算出各栏的位置，并把伸缩的列表撑到刚好占满各栏。
    fn layout_docked(&mut self, win_w: i32, win_h: i32, side_em: f32) {
        self.m.panel_w = win_w;
        // 没有标题栏：也就没有可拖动的把手
        self.m.title_h = 0;
        let m = self.m;
        let n = self.fields.len();
        let slots: Vec<Slot> = (0..n).map(|i| self.slot_of(i)).collect();
        let column = |slot: Slot| -> Vec<usize> { (0..n).filter(|&i| slots[i] == slot).collect() };
        let (top, side, body, foot) = (
            column(Slot::Top),
            column(Slot::Side),
            column(Slot::Body),
            column(Slot::Foot),
        );
        // 伸缩的列表先按最少的行数算，各栏最矮要多高由此而来
        for f in &mut self.fields {
            if let Field::List(l) = f {
                if l.flex > 0 {
                    l.rows = l.flex;
                }
            }
        }
        let side_w = if side.is_empty() {
            0
        } else {
            (side_em * m.em as f32).round() as i32
        };
        let body_x = if side.is_empty() {
            m.pad
        } else {
            m.pad + side_w + m.pad
        };
        let body_w = (win_w - body_x - m.pad).max(0);
        // 说明文字按所在那一栏的宽度折行，各栏宽度不同，行高也就要分栏算
        let width_of = |i: usize| match slots[i] {
            Slot::Top => (win_w - 2 * m.pad).max(0),
            Slot::Side => side_w,
            Slot::Body | Slot::Foot => body_w,
        };
        let mut heights: Vec<i32> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| self.height_of(i, f, &m, width_of(i)))
            .collect();
        let total =
            |idx: &[usize], heights: &[i32]| -> i32 { idx.iter().map(|&i| heights[i]).sum() };

        let top_h = total(&top, &heights);
        let below_top = m.pad + top_h + if top.is_empty() { 0 } else { m.gap };
        let spare = (win_h - m.pad - below_top).max(0);
        // 底部的按钮条占的高度从正文能伸缩的高度里扣掉
        let foot_h = total(&foot, &heights);
        let body_spare = spare.saturating_sub(foot_h);
        let body_min_w = self.min_width(&m).max(self.needed_width(&m));
        let side_min = total(&side, &heights);
        let body_min = total(&body, &heights) + foot_h;
        self.dock_min = (
            body_x + body_min_w + m.pad,
            below_top + side_min.max(body_min) + m.pad,
        );
        stretch(&mut self.fields, &mut heights, &side, spare, &m);
        stretch(&mut self.fields, &mut heights, &body, body_spare, &m);
        // 按钮条贴着窗口下缘；窗口矮得不够放时顺着正文往下排，不压在它上面
        let body_end = below_top + total(&body, &heights);
        let foot_y = (win_h - m.pad - foot_h).max(body_end);

        self.rows = vec![Rect::default(); n];
        let mut stack = |idx: &[usize], x: i32, y: i32, w: i32| {
            let mut at = y;
            for &i in idx {
                self.rows[i] = Rect::new(x, at, w, heights[i]);
                at += heights[i];
            }
        };
        stack(&top, m.pad, m.pad, (win_w - 2 * m.pad).max(0));
        stack(&side, m.pad, below_top, side_w);
        stack(&body, body_x, below_top, body_w);
        stack(&foot, body_x, foot_y, body_w);
        self.panel = Rect::new(0, 0, win_w, win_h);
        // 侧栏的底一直铺到窗口下缘，右边留出一半的空隙放分隔线
        self.side_back = (!side.is_empty())
            .then(|| Rect::new(0, below_top - m.pad / 2, m.pad + side_w + m.pad / 2, win_h));
        self.top_rule = (!top.is_empty()).then_some(m.pad + top_h + m.gap / 2);
    }

    /// 面板占的位置（只有测试要核对）。
    #[cfg(test)]
    pub fn rect(&self) -> Rect {
        self.panel
    }

    /// 第 `i` 个字段那一行占的位置（只有测试要核对）；没有这个字段是空的。
    #[cfg(test)]
    pub fn field_rect(&self, i: usize) -> Rect {
        self.rows.get(i).copied().unwrap_or_default()
    }

    /// 窗口至少要这么大才放得下面板（含四周的空隙）。
    /// 停靠布局里是伸缩的列表只留最少行数时，各栏放得下的最小窗口。
    pub fn min_window(&self) -> (i32, i32) {
        if self.dock.is_some() {
            return self.dock_min;
        }
        (
            self.panel.w + 2 * self.m.margin,
            self.panel.h + 2 * self.m.margin,
        )
    }

    /// 面板贴着窗口一侧时占的宽度（面板加一边的留白）：窗口比图宽出两倍这么多，居中的图就不会被面板盖住。
    pub fn beside_width(&self) -> i32 {
        self.panel.w + self.m.margin
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.panel.contains(x, y)
    }

    /// 鼠标正按着东西（滑块、按钮、拖动面板、在文字框里选字）：此时指针移出面板也该继续交给表单。
    pub fn captures_mouse(&self) -> bool {
        self.drag.is_some()
    }

    fn title_rect(&self) -> Rect {
        Rect::new(self.panel.x, self.panel.y, self.panel.w, self.m.title_h)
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
                | Field::Check(_) => v.push(Focus { field: i, sub: 0 }),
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

/// 停靠布局里，在 `idx` 这一栏中把伸缩的列表撑到占满栏高 `spare`：别的字段占完之后剩下的地方
/// 平分给伸缩的列表，每个至少露出它最少的行数；不满一行的零头留在栏底。
fn stretch(fields: &mut [Field], heights: &mut [i32], idx: &[usize], spare: i32, m: &Metrics) {
    let flexible: Vec<usize> = idx
        .iter()
        .copied()
        .filter(|&i| matches!(&fields[i], Field::List(l) if l.flex > 0))
        .collect();
    if flexible.is_empty() {
        return;
    }
    let fixed: i32 = idx
        .iter()
        .filter(|i| !flexible.contains(i))
        .map(|&i| heights[i])
        .sum();
    let each = (spare - fixed).max(0) / flexible.len() as i32;
    for i in flexible {
        let Field::List(l) = &mut fields[i] else {
            continue;
        };
        l.rows = ((each / m.item.max(1)) as usize).max(l.flex);
        l.reveal();
        heights[i] = m.item * l.rows as i32;
    }
}

/// 字段行首标签的宽度（估算，没有标签的字段是 0）。进度条的标签不算：它只在转换时才有，
/// 算进去标签列会在转换开始与结束时跳一下。
fn label_width(f: &Field, em: i32) -> i32 {
    let label = match f {
        Field::Slider(s) => s.label,
        Field::Number(n) => n.label,
        Field::Input(t) => t.label,
        Field::Choice(c) => c.label,
        _ => return 0,
    };
    layout::text_width(label, em)
}

/// 一个字段占多高。`width` 是它所在那一栏放字的宽度：说明文字太长要折行，行数由它定。
fn row_height(f: &Field, m: &Metrics, width: i32) -> i32 {
    match f {
        Field::Text(s) | Field::Lead(s) => {
            m.line * layout::text_lines(s, width, m.em).len().max(1) as i32
        }
        Field::Gap => m.gap,
        Field::Rule => m.gap * 2,
        Field::Slider(_)
        | Field::Number(_)
        | Field::Input(_)
        | Field::Choice(_)
        | Field::Check(_)
        | Field::Progress(_) => m.row,
        Field::List(l) => m.item * l.shown() as i32,
        Field::Buttons(_) => m.button_h + m.gap / 2 + m.gap,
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
