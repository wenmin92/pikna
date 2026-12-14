//! 设置窗口里的内容：在窗口里改 `config.toml` 里的设置——常规（窗口、查看、浏览、幻灯片……）、快捷键、
//! 外部工具，以及（Windows 上）设成默认看图软件的“默认程序”页（见 [`defaults`]）。
//!
//! 改的和命令行 `pikna config set …`、手改文件是同一份文件，名字、检查和写法也是同一套
//! （见 [`crate::config::setting`]）：窗口只是把“名字 = 值”换成了列表与输入框。
//! 真的去写文件由 `App` 做（[`Outcome::Change`]）：写进去、生效，再把结果交回来
//! （[`State::synced`]）。成了，窗口按文件现在的样子刷新；没成，原因写在窗口里，输入的内容留着。
//!
//! 窗口是铺满的停靠布局（见 [`Form::set_dock`]）：顶栏通栏的搜索框（第 [`SEARCH`] 个字段）、左边的导航树
//! （第 [`NAV`] 个字段：一页一个节点，常规与快捷键两页下面还有按组分的子节点，见 [`Node`]），
//! 其余字段是右边正文，各页不同，位置见 [`general`]、[`keys`]、[`tools`]、[`defaults`]。
//! 搜索框管所有页：搜到的条目才列在常规与快捷键两页的列表里（列表里每一组有个标题行，见 [`Row`]），
//! 导航树上每个节点写着命中几处、没命中的变暗，当前这一节没结果就自动跳到第一个有结果的节。
//! 换页只换正文；列表里换选项、改配置时就地改文字，列表滚到的位置不动。

use winit::keyboard::{Key, NamedKey};

use super::palette::{beyond_name, name_of};
use super::{Outcome, Tool};
use crate::config::setting::{show_value, Kind, Op, Setting};
use crate::config::toml::Value;
use crate::config::{Config, MAX_TOOLS};
use crate::guide;
use crate::i18n::{lang, list_sep, tr, tr_fmt, Lang, Msg};
use crate::keymap::{self, KeyName, Keymap, Mods, Trigger, FIXED, GROUPS};
use crate::platform::assoc;
use crate::ui::form::layout::{listed, text_width, wrapped};
use crate::ui::form::{Button, Event, Field, Form, Item, Role, Slot};
use crate::ui::theme::{Catalog, Theme, ThemeEntry, DARK, LIGHT};
use crate::ui::toolbar::Action;

mod browse;
mod defaults;
mod events;
mod pages;

/// 正文的最小宽度（字号的倍数，紧凑排布之后的字号）：列表里名字与说明要并排放。
const WIDTH_EM: f32 = 40.0;
/// 导航树的宽度（同上）：放得下“快捷键”“外部工具”这样的名字和右边的命中数。
const NAV_EM: f32 = 12.0;

/// 各页共用的两个字段：顶栏的搜索框与左边的导航树；每页自己的内容接在它们后面。
const SEARCH: usize = 0;
const NAV: usize = 1;
/// 共用字段的个数：正文从这一位开始。
const SHARED: usize = 2;
/// 正文最后几个字段（分隔线与按钮）放在窗口底部的按钮条里，页面内容再少，按钮也贴着窗口下缘。
const FOOT: usize = 2;

/// 各列表至少露出几行：窗口再矮也不会比这少（窗口高了，列表多露的行是排布时按窗口算出来的）。
const GENERAL_ROWS: usize = 6;
/// 主题候选列表露出几行（“约六行”，更多仍靠列表自己的滚动条）。
const THEME_ROWS: usize = 6;
const KEYS_ROWS: usize = 6;
const TOOLS_ROWS: usize = 5;
const NAV_ROWS: usize = 8;

/// 选中项的说明处在没有对象可说时的内容：两行空的，窗口里的布局才不会跟着跳。
const BLANK: &str = "\n ";

/// 快捷键页里选中的命令的说明区固定占几行：按键、这条命令做什么、命令名与配置里的写法。
const NOW_LINES: usize = 4;
/// 同上，没有对象可说时的内容。
const NOW_BLANK: &str = "\n \n \n ";
/// 说明区里一行放多宽（字号的倍数）才折行：正文最窄（[`WIDTH_EM`]）时也放得下，宽了只是多留些空，
/// 行数就不会随窗口宽窄变。
const NOW_WRAP_EM: f32 = WIDTH_EM - 4.0;
/// 按键最多占几行：写得再多，剩下的用“…”代替（列表右边也是，全部的按键在这里）。
const NOW_KEY_LINES: usize = 2;
/// 列表右边放按键的宽度（字号的倍数的一百倍，量字宽的单位）：窗口最窄时右边那一栏
/// （占正文宽度的五分之二）也放得下。
const HINT_BUDGET: i32 = 1500;

/// 常规页正文的字段位置（列表之后空一行，第 4 个是选中那项的说明，再隔一条分隔线才是编辑的地方）。
mod general {
    pub(super) const LIST: usize = 2;
    pub(super) const ABOUT: usize = 4;
    pub(super) const EDIT: usize = 6;
    pub(super) const NOTE: usize = 7;
    pub(super) const BUTTONS: usize = 9;
}

/// 快捷键页正文的字段位置（第 5 个是分隔线，第 7 个是用法说明）。
mod keys {
    pub(super) const LIST: usize = 2;
    pub(super) const NOW: usize = 4;
    pub(super) const TRIGGER: usize = 6;
    pub(super) const NOTE: usize = 8;
    #[cfg(test)]
    pub(super) const BUTTONS: usize = 10;
}

/// 外部工具页正文的字段位置（第 7 个是命令行写法的说明）。
mod tools {
    pub(super) const LIST: usize = 2;
    pub(super) const NAME: usize = 4;
    pub(super) const RUN: usize = 5;
    pub(super) const KEY: usize = 6;
    pub(super) const NOTE: usize = 8;
    #[cfg(test)]
    pub(super) const BUTTONS: usize = 10;
}

/// “默认程序”页让 `App` 去办的事（见 [`Outcome::Defaults`]）；办完用 [`State::defaults_done`] 把结果交回来。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum Job {
    /// 把这份格式表达式里的格式设成默认程序（实验性）；系统不收，就退回到“登记并打开系统设置页”。
    Claim(String),
    /// 换回设成默认之前的程序。
    Restore,
    /// 不试实验性的做法：登记并打开系统设置页，由用户点选。
    Guide,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    General,
    Keys,
    Tools,
    /// 设成默认看图软件：只在能一键设默认的系统上（Windows）出现在标签栏里。
    Defaults,
}

impl Page {
    const ALL: [Page; 4] = [Page::General, Page::Keys, Page::Tools, Page::Defaults];

    /// 导航树里出现的页，按顺序（“默认程序”只在能一键设默认的系统上有）。
    fn shown() -> &'static [Page] {
        let shown = if assoc::CAN_CLAIM { 4 } else { 3 };
        &Page::ALL[..shown]
    }

    fn title(self) -> &'static str {
        match self {
            Page::General => tr("常规"),
            Page::Keys => tr("快捷键"),
            Page::Tools => tr("外部工具"),
            Page::Defaults => tr("默认程序"),
        }
    }

    /// 这一页的列表是第几个字段（默认程序页没有列表，焦点落回的位置是第一个勾选框）。
    fn list(self) -> usize {
        match self {
            Page::General => general::LIST,
            Page::Keys => keys::LIST,
            Page::Tools => tools::LIST,
            Page::Defaults => defaults::FIRST,
        }
    }

    /// 这一页的列表是按搜索框里的词筛的（外部工具页的列表一项不少，只把没命中的变暗）。
    fn filtered(self) -> bool {
        matches!(self, Page::General | Page::Keys)
    }
}

/// 导航树里的一个节点：一整页，或常规、快捷键两页里的一组（正文只列这一组）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Node {
    Page(Page),
    Group(Page, Msg),
}

impl Node {
    fn page(self) -> Page {
        match self {
            Node::Page(page) | Node::Group(page, _) => page,
        }
    }

    fn group(self) -> Option<Msg> {
        match self {
            Node::Page(_) => None,
            Node::Group(_, group) => Some(group),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Node::Page(page) => page.title(),
            Node::Group(_, group) => group.tr(),
        }
    }

    /// 树里缩进几层：页是顶层，组是页的子项。
    fn depth(self) -> u8 {
        match self {
            Node::Page(_) => 0,
            Node::Group(..) => 1,
        }
    }
}

/// 导航树里的全部节点，按从上到下的顺序：每页之后跟着它的各组。
/// 常规页的组是设置的分组（[`Setting::group`]），快捷键页的组是命令的分组（[`GROUPS`]）。
fn nodes() -> Vec<Node> {
    let mut nodes = Vec::new();
    for &page in Page::shown() {
        nodes.push(Node::Page(page));
        match page {
            Page::General => {
                for setting in Setting::ALL.iter().filter(|s| s.on_general_page()) {
                    let node = Node::Group(page, setting.group());
                    if !nodes.contains(&node) {
                        nodes.push(node);
                    }
                }
            }
            Page::Keys => nodes.extend(GROUPS.iter().map(|&(title, _)| Node::Group(page, title))),
            Page::Tools | Page::Defaults => {}
        }
    }
    nodes
}

/// 常规页与快捷键页列表里的一行：一组的标题，或者一个条目
/// （常规页是 [`Setting::ALL`] 的下标，快捷键页是 [`FIXED`] 的下标）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Heading(&'static str),
    Entry(usize),
}

pub(super) struct State {
    /// 正文现在是哪一页，以及（常规与快捷键两页）只列哪一组：合起来就是导航树里选中的节点（[`State::node`]）。
    page: Page,
    group: Option<Msg>,
    /// 配置现在的样子（改完文件、或者文件在外面被改过，都要换成新读的）。
    config: Config,
    /// 主题候选项（现在只有内置主题；自定义主题之后随配置进来）。
    catalog: Catalog,
    /// 按这份配置生成的按键表：问“这个按键现在是谁的”要用。
    keymap: Keymap,
    /// 每个命令（顺序同 [`FIXED`]）现在绑着的触发，写成配置里的样子。
    bound: Vec<Vec<String>>,
    /// 同上，写成给人看的样子（“滚轮向上”“Ctrl+S”，见 [`guide::trigger_names`]）：列表与说明里露出来的是它，
    /// 配置里的写法只在“高级”那一行里。
    named: Vec<Vec<String>>,
    /// 三页各自选中的是第几项（常规页是 [`Setting::ALL`] 的下标，快捷键页是 [`FIXED`] 的下标；
    /// 外部工具页最后一项是“新建”）。
    general: usize,
    command: usize,
    tool: usize,
    /// 搜索框里的词（各页共用，换页不清空）。
    query: String,
    /// 正等着录一个按键：下一下按键不进表单，而是填进输入框（见 [`State::capture`]）。
    capturing: bool,
    /// 点过一次“删除”，等着再点一次确认。
    confirm: bool,
    /// 刚才的事件是一次按钮点击，而且要改设置：改完之后按钮可能因为“用完了”（绑好了、保存了）停用，
    /// 表单会把焦点送回最前面的搜索框；这时改送到列表上，接着挑下一项才顺手（见 [`State::settle_focus`]）。
    pressed: bool,
    /// 上一次操作的结果：成功时说改了什么，失败时说为什么没改。
    note: String,
    /// 默认程序页上改过、还没用上（没点“设为默认”）的格式表达式：换到别的页再回来时还在；
    /// 配置里的格式变了（用上了，或文件在外面被改过）就作废。
    draft: Option<String>,
    /// 还记着多少个扩展名的原默认程序（能恢复几个），决定“恢复”按钮能不能点。
    restorable: usize,
}

/// 设置窗口打开时停在哪一页。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Landing {
    /// 常规页（菜单里的“设置…”）。
    General,
    /// “默认程序”页（右键菜单里的“更多 → 设为默认看图软件”）。
    DefaultApps,
}

impl Landing {
    fn page(self) -> Page {
        match self {
            Landing::General => Page::General,
            Landing::DefaultApps => Page::Defaults,
        }
    }
}

/// 做出设置窗口里的内容：铺满整个窗口的表单（停靠布局，见 [`Form::set_dock`]），停在 `landing` 那一页。
pub(super) fn open(config: &Config, landing: Landing) -> Tool {
    let mut state = State::new(config);
    state.page = landing.page();
    let mut form = Form::new(tr("设置"), state.fields());
    dock(&mut form);
    form.set_width(WIDTH_EM);
    // 条目多：字小一点、行挨紧一点，同样大的窗口里能看到更多
    form.set_compact(true);
    form.set_dock(NAV_EM);
    state.show_nav(&mut form);
    state.refresh(&mut form);
    if landing == Landing::DefaultApps {
        // 冲着设默认来的：键盘直接落在第一个勾选框上
        form.focus_on(state.page.list());
    }
    Tool::new(form, super::State::Settings(Box::new(state)))
}

/// 把窗口里的字段分到停靠布局的各块：搜索框在顶栏，导航树在侧栏，正文最后的分隔线与按钮在底部的按钮条里。
fn dock(form: &mut Form) {
    form.set_slot(SEARCH, Slot::Top);
    form.set_slot(NAV, Slot::Side);
    let n = form.field_count();
    for i in n.saturating_sub(FOOT).max(SHARED)..n {
        form.set_slot(i, Slot::Foot);
    }
}

/// 开关显示成“开”“关”，别的照 `show_value`。
fn value_text(value: &Value) -> String {
    match value {
        Value::Bool(true) => tr("开").to_string(),
        Value::Bool(false) => tr("关").to_string(),
        other => show_value(other),
    }
}

/// 主题色板上固定露出来的四个代表色：窗口底、正文、强调、选中。
fn theme_swatch(theme: &Theme) -> [u32; 4] {
    [theme.chrome_bg, theme.text, theme.accent, theme.selection]
}

/// 一套主题在列表里的名字：`dark` 与 `light` 按界面语言翻译，标准配色与自定义主题用原名。
fn theme_entry_label(entry: &ThemeEntry) -> String {
    match entry.id.as_str() {
        "dark" => tr("深色").to_string(),
        "light" => tr("浅色").to_string(),
        _ => entry.label.clone(),
    }
}

/// `ui.theme` 的值在设置窗口里的名字。
fn theme_value_label(catalog: &Catalog, key: &str) -> String {
    if key == "system" {
        return tr("跟随系统").to_string();
    }
    catalog
        .entries()
        .iter()
        .find(|entry| entry.id == key)
        .map(theme_entry_label)
        .unwrap_or_else(|| key.to_string())
}

/// 主题候选列表的项与每一行对应的值（标题行是 `None`）：先是“跟随系统”，再是内置主题，
/// 最后才列配置文件里的自定义主题。
fn theme_rows(catalog: &Catalog) -> (Vec<Item>, Vec<Option<String>>) {
    let dark = catalog
        .entries()
        .iter()
        .find(|entry| entry.id == "dark")
        .map(|entry| theme_swatch(&entry.theme))
        .unwrap_or_else(|| theme_swatch(&DARK));
    let light = catalog
        .entries()
        .iter()
        .find(|entry| entry.id == "light")
        .map(|entry| theme_swatch(&entry.theme))
        .unwrap_or_else(|| theme_swatch(&LIGHT));
    let mut items = vec![Item::new(tr("跟随系统"), "").with_swatch(dark, Some(light))];
    let mut keys = vec![Some("system".to_string())];
    let mut group = |title: &str, custom: bool| {
        let mut entries = catalog
            .entries()
            .iter()
            .filter(|entry| entry.custom == custom)
            .peekable();
        if entries.peek().is_none() {
            return;
        }
        items.push(Item::heading(title));
        keys.push(None);
        for entry in entries {
            items.push(
                Item::new(&theme_entry_label(entry), "")
                    .with_swatch(theme_swatch(&entry.theme), None),
            );
            keys.push(Some(entry.id.clone()));
        }
    };
    group(tr("内置主题"), false);
    group(tr("自定义主题"), true);
    (items, keys)
}

/// 当前值在主题候选列表里的行；找不到（文件里写了已经无效的主题）落回“跟随系统”。
fn theme_row(catalog: &Catalog, current: &Value) -> usize {
    let Value::Str(current) = current else {
        return 0;
    };
    let (_, keys) = theme_rows(catalog);
    keys.iter()
        .position(|key| key.as_deref() == Some(current))
        .unwrap_or(0)
}

/// 选项类设置的值排在选项里第几个（值不在选项里，或不是选项类设置，就是第一个）。
fn choice_at(setting: Setting, value: &Value) -> usize {
    let Value::Str(key) = value else { return 0 };
    setting
        .choices()
        .iter()
        .position(|choice| choice.key == key)
        .unwrap_or(0)
}

/// 列表右边与提示里写的值：选项类写选项的名字（“实际大小”，不是 `actual`），别的同 [`value_text`]。
fn shown_value(catalog: &Catalog, setting: Setting, value: &Value) -> String {
    match (setting.kind(), value) {
        (Kind::Choice, Value::Str(key)) => setting
            .choices()
            .iter()
            .find(|choice| choice.key == key)
            .map_or_else(|| key.clone(), |choice| choice.label.to_string()),
        (Kind::Theme, Value::Str(key)) => theme_value_label(catalog, key),
        _ => value_text(value),
    }
}

/// 每个命令现在绑着的触发（键盘与鼠标，写成配置里的样子）。
fn bound_triggers(keymap: &Keymap) -> Vec<Vec<String>> {
    FIXED
        .iter()
        .map(|action| {
            keymap
                .triggers_of(*action)
                .iter()
                .map(Trigger::spec)
                .collect()
        })
        .collect()
}

/// 每个命令现在绑着的触发，写成给人看的样子（顺序同 [`FIXED`]）。
fn named_triggers(keymap: &Keymap) -> Vec<Vec<String>> {
    FIXED
        .iter()
        .map(|action| guide::trigger_names(&keymap.triggers_of(*action)))
        .collect()
}

/// 列表一行右边放的按键：从头放到放不下为止，剩下的用“…”代替（全部的在下面的说明里）。
fn keys_hint(names: &[String]) -> String {
    let mut out = String::new();
    for name in names {
        let next = if out.is_empty() {
            name.clone()
        } else {
            format!("{out}  {name}")
        };
        if !out.is_empty() && text_width(&next, 100) > HINT_BUDGET {
            out.push_str("  …");
            break;
        }
        out = next;
    }
    out
}

/// 一段话（一句说明，不是一串按键）折成不超过 `lines` 行；还有剩的，最后一行末尾用“…”代替。
fn clipped(text: &str, lines: usize) -> Vec<String> {
    let all: Vec<String> = wrapped(text, NOW_WRAP_EM)
        .lines()
        .map(str::to_string)
        .collect();
    let more = all.len() > lines;
    let mut kept: Vec<String> = all.into_iter().take(lines).collect();
    if more {
        if let Some(last) = kept.last_mut() {
            last.push('…');
        }
    }
    kept
}

/// 命令在 [`FIXED`] 里排第几。
fn command_slot(action: Action) -> Option<usize> {
    FIXED.iter().position(|a| *a == action)
}

/// 只按下了修饰键、锁定键之类：还在凑组合，不算一次完整的按键。
fn is_modifier(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Super
                | NamedKey::Meta
                | NamedKey::Hyper
                | NamedKey::CapsLock
                | NamedKey::NumLock
                | NamedKey::ScrollLock
                | NamedKey::Fn
                | NamedKey::FnLock
                | NamedKey::Symbol
                | NamedKey::SymbolLock
        )
    )
}

/// 一条说明拆成两行：括号之前是它的意思，括号里（范围、默认值）放第二行；开关的括号里只是
/// 写给命令行的“true 或 false”，第二行换成面板上的用法；选项类的括号里是各个选项的写法，
/// 第二行换成选中的那个选项（第 `picked` 个）的说明。永远是两行，面板的高度才不会跟着选中的项跳。
/// 括号各语言写法不同：中文是全角的，英文是前面带空格的半角括号。
fn about_lines(setting: Setting, picked: usize) -> String {
    let about = setting.about();
    let open = match lang() {
        Lang::Zh => '（',
        Lang::En => '(',
    };
    // 英文的括号前有个空格，那个空格不算“意思”的一部分
    let (what, rest) = about
        .split_once(open)
        .map_or((about, ""), |(what, rest)| (what.trim_end(), rest));
    match setting.kind() {
        Kind::Bool => tr_fmt!("{what}\n拨一下开关就生效", what = what),
        Kind::Choice => {
            let line = setting
                .choices()
                .get(picked)
                .map_or(tr("选一个就生效"), |choice| choice.about);
            format!("{what}\n{line}")
        }
        Kind::Theme => format!("{what}\n{}", tr("选一个就生效")),
        Kind::Color | Kind::Seconds | Kind::Whole | Kind::Text => {
            format!("{what}\n{}", rest.trim_end_matches(['）', ')']))
        }
    }
}

impl State {
    fn new(config: &Config) -> State {
        let keymap = Keymap::from_config(config).0;
        State {
            page: Page::General,
            group: None,
            config: config.clone(),
            catalog: config.theme_catalog(),
            bound: bound_triggers(&keymap),
            named: named_triggers(&keymap),
            keymap,
            general: 0,
            command: 0,
            tool: 0,
            query: String::new(),
            capturing: false,
            confirm: false,
            pressed: false,
            note: String::new(),
            draft: None,
            restorable: assoc::backed_up(),
        }
    }

    /// 正等着录一个按键（这时键盘不归表单，见 `App::tool_key`）。
    pub(super) fn capturing(&self) -> bool {
        self.capturing
    }

    /// 换上新读到的配置。
    fn take(&mut self, config: &Config) {
        if config.default_formats != self.config.default_formats {
            self.draft = None;
        }
        self.config = config.clone();
        self.catalog = config.theme_catalog();
        self.keymap = Keymap::from_config(config).0;
        self.bound = bound_triggers(&self.keymap);
        self.named = named_triggers(&self.keymap);
        // 删了工具之后，选中的那一位可能没有了
        self.tool = self.tool.min(self.tool_items().len() - 1);
    }
}

#[cfg(test)]
mod tests;
