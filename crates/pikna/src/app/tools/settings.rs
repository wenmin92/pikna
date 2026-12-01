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
use crate::ui::toolbar::Action;

mod defaults;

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
fn shown_value(setting: Setting, value: &Value) -> String {
    match (setting.kind(), value) {
        (Kind::Choice, Value::Str(key)) => setting
            .choices()
            .iter()
            .find(|choice| choice.key == key)
            .map_or_else(|| key.clone(), |choice| choice.label.to_string()),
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
        self.keymap = Keymap::from_config(config).0;
        self.bound = bound_triggers(&self.keymap);
        self.named = named_triggers(&self.keymap);
        // 删了工具之后，选中的那一位可能没有了
        self.tool = self.tool.min(self.tool_items().len() - 1);
    }

    // ───────────── 搜索与分组 ─────────────

    /// `haystacks` 里是否能找到搜索框里的每个词（空格隔开，不分大小写）。
    fn found_in(&self, haystacks: &[&str]) -> bool {
        let query = self.query.to_lowercase();
        let hay: Vec<String> = haystacks.iter().map(|h| h.to_lowercase()).collect();
        query
            .split_whitespace()
            .all(|term| hay.iter().any(|h| h.contains(term)))
    }

    /// 常规页列出的行：按组分层，搜索筛掉的条目不列，空了的组连标题一起去掉；
    /// 只看某一组（`only`）时那一组的标题也不列（导航树里已经选着它了）。
    fn general_rows(&self, only: Option<Msg>) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut group: Option<Msg> = None;
        for (k, setting) in Setting::ALL.iter().enumerate() {
            if !setting.on_general_page() || only.is_some_and(|g| g != setting.group()) {
                continue;
            }
            let current = setting.current(&self.config);
            let value = shown_value(*setting, &current);
            // 选项类写的是名字（“实际大小”），文件里写的是 `actual`：两种都要搜得到
            let written = show_value(&current);
            let hit = self.found_in(&[
                setting.label(),
                setting.about(),
                setting.name(),
                setting.group().tr(),
                &value,
                &written,
            ]);
            if !hit {
                continue;
            }
            if only.is_none() && group != Some(setting.group()) {
                group = Some(setting.group());
                rows.push(Row::Heading(setting.group().tr()));
            }
            rows.push(Row::Entry(k));
        }
        rows
    }

    /// 快捷键页列出的行：按 [`GROUPS`] 分层；搜索认命令的叫法、说明、命令名、所在的组与它现在的按键
    /// （给人看的叫法与配置里的写法都认）；
    /// 只看某一组（`only`）时那一组的标题也不列。
    fn key_rows(&self, only: Option<Msg>) -> Vec<Row> {
        let mut rows = Vec::new();
        for &(title, actions) in GROUPS {
            if only.is_some_and(|g| g != title) {
                continue;
            }
            let start = rows.len();
            if only.is_none() {
                rows.push(Row::Heading(title.tr()));
            }
            for action in actions {
                let Some(k) = command_slot(*action) else {
                    continue;
                };
                let short = name_of(*action);
                let mut haystacks = vec![short.as_str(), action.about(), action.name(), title.tr()];
                haystacks.extend(self.bound[k].iter().map(String::as_str));
                haystacks.extend(self.named[k].iter().map(String::as_str));
                if self.found_in(&haystacks) {
                    rows.push(Row::Entry(k));
                }
            }
            if only.is_none() && rows.len() == start + 1 {
                rows.pop();
            }
        }
        rows
    }

    /// 当前这一页列表里的行（外部工具页没有分组，用不着）。
    fn rows(&self) -> Vec<Row> {
        match self.page {
            Page::General => self.general_rows(self.group),
            Page::Keys => self.key_rows(self.group),
            Page::Tools | Page::Defaults => Vec::new(),
        }
    }

    /// 外部工具里命中搜索的（序号），没有搜索词就是全部。
    fn tool_hits(&self) -> Vec<usize> {
        self.config
            .tools
            .iter()
            .take(MAX_TOOLS)
            .enumerate()
            .filter(|(_, tool)| {
                self.found_in(&[&tool.name, &tool.run, tool.key.as_deref().unwrap_or("")])
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// 导航树里选中的节点。
    fn node(&self) -> Node {
        match self.group {
            Some(group) => Node::Group(self.page, group),
            None => Node::Page(self.page),
        }
    }

    /// 搜索在 `node` 下命中几处。
    fn hits(&self, node: Node) -> usize {
        let entries = |rows: Vec<Row>| rows.iter().filter(|r| matches!(r, Row::Entry(_))).count();
        match (node.page(), node.group()) {
            (Page::General, group) => entries(self.general_rows(group)),
            (Page::Keys, group) => entries(self.key_rows(group)),
            (Page::Tools, _) => self.tool_hits().len(),
            (Page::Defaults, _) => usize::from(self.defaults_hit()),
        }
    }

    /// 导航树里的各项：缩进成树；搜索框里有词时，右边写命中几处，没命中的节点变暗。
    fn nav_items(&self) -> Vec<Item> {
        let searching = !self.query.trim().is_empty();
        nodes()
            .into_iter()
            .map(|node| {
                let hits = if searching { self.hits(node) } else { 1 };
                let item = match hits {
                    0 => Item::dimmed(node.title(), ""),
                    n if searching => Item::new(node.title(), &n.to_string()),
                    _ => Item::new(node.title(), ""),
                };
                item.nested(node.depth())
            })
            .collect()
    }

    /// 导航树换成现在的样子（命中数、选中的节点）。
    fn show_nav(&self, form: &mut Form) {
        let at = nodes()
            .iter()
            .position(|n| *n == self.node())
            .unwrap_or_default();
        form.set_items(NAV, self.nav_items());
        form.set_selected(NAV, at);
    }

    /// 当前页选中的条目。
    fn entry(&self) -> usize {
        match self.page {
            Page::General => self.general,
            Page::Keys => self.command,
            Page::Tools => self.tool,
            Page::Defaults => 0,
        }
    }

    /// 列表里第几行放着条目 `entry`（被搜索筛掉了就没有）。
    #[cfg(test)]
    fn row_of(&self, entry: usize) -> Option<usize> {
        self.rows().iter().position(|r| *r == Row::Entry(entry))
    }

    /// 选中该落在列表的哪一行：选中的条目所在的行；它被筛掉了，就是第一个条目。
    fn selected_row(rows: &[Row], entry: usize) -> usize {
        rows.iter()
            .position(|r| *r == Row::Entry(entry))
            .or_else(|| rows.iter().position(|r| matches!(r, Row::Entry(_))))
            .unwrap_or(0)
    }

    /// 把 `rows` 做成列表里的项：标题、名字加上右边的现状（常规页是值，快捷键页是按键：
    /// 命令的叫法同命令面板里的，按键写成人话，放得下几个写几个）。
    /// 一行也没有（搜索什么都没找到）时放一行说明。
    fn list_items(&self, rows: &[Row]) -> Vec<Item> {
        if rows.is_empty() {
            let what = match self.page {
                Page::General => tr("没有匹配的设置"),
                Page::Keys | Page::Tools | Page::Defaults => tr("没有匹配的命令"),
            };
            return vec![Item::heading(what)];
        }
        rows.iter()
            .map(|row| match *row {
                Row::Heading(title) => Item::heading(title),
                Row::Entry(k) => match self.page {
                    Page::General => {
                        let setting = Setting::ALL[k];
                        Item::new(
                            setting.label(),
                            &shown_value(setting, &setting.current(&self.config)),
                        )
                    }
                    // 按键之间隔两个空格（同 `pikna keys`）：用逗号隔会和按键本身的逗号混在一起（`Ctrl+,`）
                    _ => Item::new(&name_of(FIXED[k]), &keys_hint(&self.named[k])),
                },
            })
            .collect()
    }

    /// 搜索有结果吗（没结果时下面的编辑区没有对象，要停用）。
    fn has_match(&self) -> bool {
        self.rows().iter().any(|r| matches!(r, Row::Entry(_)))
    }

    // ───────────── 内容 ─────────────

    /// 窗口里的全部字段：顶栏的搜索框、左边的导航树（里面的内容由 [`State::show_nav`] 填），再是正文。
    fn fields(&self) -> Vec<Field> {
        let mut fields = vec![
            self.search_field(),
            Field::list_of(Vec::new(), 0, NAV_ROWS)
                .with_flex(NAV_ROWS)
                .with_plain(),
        ];
        debug_assert_eq!(fields.len(), SHARED);
        fields.extend(self.body_fields());
        fields
    }

    /// 正文的字段（每页不同，位置见各页的常量模块）。
    fn body_fields(&self) -> Vec<Field> {
        match self.page {
            Page::General => self.general_fields(),
            Page::Keys => self.keys_fields(),
            Page::Tools => self.tools_fields(),
            Page::Defaults => self.defaults_fields(),
        }
    }

    fn search_field(&self) -> Field {
        Field::input(tr("搜索"), &self.query, 60)
            .with_hint(tr("在所有设置、快捷键、外部工具里找，如 缩放、字号、Ctrl"))
    }

    /// 选中的那项设置：（说明，编辑它的字段，底下的按钮）。
    fn general_detail(&self) -> (String, Field, Field) {
        let setting = Setting::ALL[self.general];
        let current = setting.current(&self.config);
        let picked = choice_at(setting, &current);
        let edit = match setting.kind() {
            Kind::Bool => Field::check(tr("开启"), current == Value::Bool(true)),
            Kind::Color | Kind::Seconds | Kind::Whole => {
                Field::input(tr("值"), &show_value(&current), 16)
            }
            Kind::Text => Field::input(tr("值"), &show_value(&current), 200),
            Kind::Choice => {
                let choices = setting.choices();
                let names: Vec<&str> = choices.iter().map(|choice| choice.label).collect();
                Field::choice(tr("值"), &names, picked)
            }
        };
        let mut buttons = Vec::new();
        // 开关与选项一拨、一选就生效，用不着“应用”
        if !matches!(setting.kind(), Kind::Bool | Kind::Choice) {
            buttons.push(Button::new("apply", tr("应用"), Role::Primary));
        }
        buttons.push(Button::new("default", tr("恢复默认"), Role::Normal));
        buttons.push(Button::new("close", tr("关闭"), Role::Cancel));
        (about_lines(setting, picked), edit, Field::buttons(buttons))
    }

    fn general_fields(&self) -> Vec<Field> {
        let rows = self.rows();
        let (about, edit, buttons) = self.general_detail();
        vec![
            Field::list_of(
                self.list_items(&rows),
                Self::selected_row(&rows, self.general),
                GENERAL_ROWS,
            )
            .with_flex(GENERAL_ROWS),
            Field::Gap,
            Field::text(&about),
            Field::Rule,
            edit,
            Field::lead(""),
            Field::Rule,
            buttons,
        ]
    }

    /// 选中的命令的说明区：现在的全部按键（列表右边放不下那么多）、这条命令做什么，
    /// 最后一行才是写配置文件的人用得上的命令名与按键的写法（“高级”）。
    /// 永远是 [`NOW_LINES`] 行，窗口的布局才不会跟着选中的命令跳。
    fn command_now(&self) -> String {
        let action = FIXED[self.command];
        let names = &self.named[self.command];
        let mut lines = if names.is_empty() {
            vec![tr("这个命令还没有按键").to_string()]
        } else {
            // 行首的“按键：”照语言的写法（英文冒号后有个空格）取出来，条目一个个排，不让一串按键被拆坏
            let lead = tr_fmt!("按键：{keys}", keys = "");
            listed(&lead, names, list_sep(), NOW_WRAP_EM, NOW_KEY_LINES)
        };
        // 配置里的写法，排得与上面的按键一样（第几个对第几个），一行放不下，丢的是后面的
        let specs: Vec<String> = guide::ordered(&self.keymap.triggers_of(action))
            .iter()
            .map(Trigger::spec)
            .collect();
        let advanced = if specs.is_empty() {
            tr_fmt!("高级：命令名 {command}", command = action.name())
        } else {
            tr_fmt!(
                "高级：命令名 {command}；配置文件里写作 {specs}",
                command = action.name(),
                specs = specs.join("  ")
            )
        };
        // 说明里与名称重复的开头（“上一个文件夹：”）不再念一遍；整句就是名称（“放大”）就没有说明
        let what = beyond_name(&name_of(action), action.about());
        lines.extend(clipped(&what, NOW_LINES - 1 - lines.len()));
        // 空行补在说明与“高级”之间：“高级”永远是最后一行，找起来有个固定的位置，也和上面隔开
        lines.resize(NOW_LINES - 1, " ".to_string());
        lines.extend(clipped(&advanced, 1));
        lines.join("\n")
    }

    fn keys_fields(&self) -> Vec<Field> {
        let rows = self.rows();
        vec![
            Field::list_of(
                self.list_items(&rows),
                Self::selected_row(&rows, self.command),
                KEYS_ROWS,
            )
            .with_flex(KEYS_ROWS),
            Field::Gap,
            Field::lead(&self.command_now()),
            Field::Rule,
            Field::input(tr("按键"), "", 40)
                .with_hint(tr("如 Ctrl+K、F9、mouse:middle，不分大小写")),
            Field::text(tr("写下按键（或点“录入”再按一下），点“绑定”给这个命令。\n\
                 “解除”清掉框里的按键；框空着就清掉这个命令的全部按键。")),
            Field::lead(""),
            Field::Rule,
            Field::buttons(vec![
                Button::new("capture", tr("录入"), Role::Normal),
                Button::new("bind", tr("绑定"), Role::Primary),
                Button::new("unbind", tr("解除"), Role::Normal),
                Button::new("reset", tr("恢复默认"), Role::Normal),
                Button::new("close", tr("关闭"), Role::Cancel),
            ]),
        ]
    }

    /// 外部工具的列表：已有的几个，没满的话最后加一项“新建”。
    fn tool_items(&self) -> Vec<Item> {
        let hits = self.tool_hits();
        let mut items: Vec<Item> = self
            .config
            .tools
            .iter()
            .take(MAX_TOOLS)
            .enumerate()
            .map(|(i, tool)| {
                let name = format!("{}. {}", i + 1, tool.name);
                // 搜索着的时候没命中的变暗（一项不少地列着：序号就是配置里的序号）
                if hits.contains(&i) {
                    Item::new(&name, &tool.run)
                } else {
                    Item::dimmed(&name, &tool.run)
                }
            })
            .collect();
        if items.len() < MAX_TOOLS {
            items.push(Item::new(tr("＋ 新建外部工具"), ""));
        }
        items
    }

    /// 选中的外部工具的名称、命令行与快捷键；选的是“新建”就都是空的。
    fn tool_texts(&self) -> (String, String, String) {
        match self
            .config
            .tools
            .get(self.tool)
            .filter(|_| self.tool < MAX_TOOLS)
        {
            Some(tool) => (
                tool.name.clone(),
                tool.run.clone(),
                tool.key.clone().unwrap_or_default(),
            ),
            None => Default::default(),
        }
    }

    fn tools_fields(&self) -> Vec<Field> {
        let (name, run, key) = self.tool_texts();
        vec![
            Field::list_of(self.tool_items(), self.tool, TOOLS_ROWS).with_flex(TOOLS_ROWS),
            Field::Gap,
            Field::input(tr("名称"), &name, 40).with_hint(tr("菜单里显示的名字，如 画图")),
            Field::input(tr("命令行"), &run, 400).with_hint(tr("如 mspaint.exe \"%f\"")),
            Field::input(tr("快捷键"), &key, 40).with_hint(tr("可以不填，如 Ctrl+E")),
            Field::text(tr(
                "%f 完整路径  %d 所在文件夹  %n 文件名  %b 不含扩展名的文件名\n\
                 没有 % 时，路径加在命令行最后；路径含反斜杠时用单引号括起来。",
            )),
            Field::lead(""),
            Field::Rule,
            Field::buttons(vec![
                Button::new("capture", tr("录入"), Role::Normal),
                Button::new("save", tr("保存"), Role::Primary),
                Button::new("delete", tr("删除"), Role::Normal),
                Button::new("close", tr("关闭"), Role::Cancel),
            ]),
        ]
    }

    /// 正文整个重建（换页）：搜索框与导航树不动（框里的字、树滚到的位置都留着），
    /// `focus` 是重建后键盘焦点放哪个字段，没说就留在原来的字段。
    fn rebuild(&self, form: &mut Form, focus: Option<usize>) {
        let focus = focus.or_else(|| form.focused());
        form.replace_after(SHARED, self.body_fields());
        dock(form);
        if let Some(i) = focus {
            form.focus_on(i);
        }
        self.show_nav(form);
        self.refresh(form);
    }

    /// 把常规页下半部分（说明、编辑区、按钮）换成选中的那项设置的。
    fn show_general(&self, form: &mut Form) {
        let (about, edit, buttons) = self.general_detail();
        form.set_text(general::ABOUT, &about);
        form.set_field(general::EDIT, edit);
        form.set_field(general::BUTTONS, buttons);
    }

    /// 把外部工具页的三个输入框换成选中的那个工具的内容。
    fn fill_tool(&self, form: &mut Form) {
        let (name, run, key) = self.tool_texts();
        form.set_text(tools::NAME, &name);
        form.set_text(tools::RUN, &run);
        form.set_text(tools::KEY, &key);
    }

    /// 配置变了之后让面板跟上：列表里的说明、选中项的文字。
    fn sync(&self, form: &mut Form) {
        match self.page {
            Page::General => {
                // 编辑区里是文件现在的值（填的是 3.0，存下来就是 3）
                let setting = Setting::ALL[self.general];
                let current = setting.current(&self.config);
                match setting.kind() {
                    Kind::Bool => form.set_checked(general::EDIT, current == Value::Bool(true)),
                    Kind::Choice => {
                        form.set_selected(general::EDIT, choice_at(setting, &current));
                    }
                    Kind::Color | Kind::Seconds | Kind::Whole | Kind::Text => {
                        form.set_text(general::EDIT, &show_value(&current));
                    }
                }
                self.show_rows(form);
            }
            Page::Keys => {
                form.set_text(keys::NOW, &self.command_now());
                self.show_rows(form);
            }
            Page::Tools => {
                form.set_items(tools::LIST, self.tool_items());
                form.set_selected(tools::LIST, self.tool);
                self.fill_tool(form);
            }
            Page::Defaults => self.show_defaults(form),
        }
        // 值变了，搜索命中的条目也可能跟着变
        self.show_nav(form);
        self.refresh(form);
    }

    /// 常规页与快捷键页：列表换成现在该列的行，选中落在选中的条目上；列表滚到的位置尽量不动。
    fn show_rows(&self, form: &mut Form) {
        let rows = self.rows();
        let list = self.page.list();
        form.set_items(list, self.list_items(&rows));
        form.set_selected(list, Self::selected_row(&rows, self.entry()));
    }

    /// 选中的条目不在现在列出的行里（被搜索、被所在的组筛掉了）：改选第一个留下的；返回选中的有没有换。
    /// 外部工具页的列表一项不少：搜索着，选中的没命中而别的命中了，就改选第一个命中的。
    fn settle_entry(&mut self) -> bool {
        match self.page {
            Page::General | Page::Keys => {
                let rows = self.rows();
                if rows.contains(&Row::Entry(self.entry())) {
                    return false;
                }
                let first = rows.iter().find_map(|r| match r {
                    Row::Entry(k) => Some(*k),
                    Row::Heading(_) => None,
                });
                let Some(k) = first else { return false };
                if self.page == Page::General {
                    self.general = k;
                } else {
                    self.command = k;
                }
                true
            }
            Page::Tools => {
                let hits = self.tool_hits();
                if self.query.trim().is_empty() || hits.contains(&self.tool) {
                    return false;
                }
                let Some(&first) = hits.first() else {
                    return false;
                };
                self.tool = first;
                true
            }
            Page::Defaults => false,
        }
    }

    /// 搜索的词变了、或换了一组：按它重新列，选中的条目被筛掉了就改选第一个留下的，
    /// 说明与编辑区跟着换；导航树上的命中数也跟着换。
    fn refilter(&mut self, form: &mut Form) {
        if self.settle_entry() {
            match self.page {
                Page::General => self.show_general(form),
                Page::Keys => form.set_text(keys::NOW, &self.command_now()),
                Page::Tools => self.fill_tool(form),
                Page::Defaults => {}
            }
        }
        match self.page {
            Page::General | Page::Keys => self.show_rows(form),
            Page::Tools => {
                form.set_items(tools::LIST, self.tool_items());
                form.set_selected(tools::LIST, self.tool);
            }
            Page::Defaults => {}
        }
        self.show_nav(form);
        self.refresh(form);
    }

    /// 导航树里选了 `node`，或者搜索把窗口带到了它：换到那一页、那一组。同一页里换组只重列列表，
    /// 换了页正文整个重建；`focus` 是换页之后键盘焦点放哪个字段。
    fn go(&mut self, form: &mut Form, node: Node, focus: usize) {
        let new_page = node.page() != self.page;
        self.page = node.page();
        self.group = node.group();
        self.note.clear();
        self.capturing = false;
        if new_page {
            self.settle_entry();
            self.rebuild(form, Some(focus));
        } else {
            self.refilter(form);
        }
    }

    // ───────────── 提示与按钮的可用状态 ─────────────

    /// 按输入框里现在的内容刷新底下的提示，并启用或停用按钮。
    fn refresh(&self, form: &mut Form) {
        let (note, at) = match self.page {
            Page::General => (self.refresh_general(form), general::NOTE),
            Page::Keys => (self.refresh_keys(form), keys::NOTE),
            Page::Tools => (self.refresh_tools(form), tools::NOTE),
            Page::Defaults => (self.refresh_defaults(form), defaults::NOTE),
        };
        let note = if self.capturing {
            tr("请按下要录入的按键（Esc 取消）").to_string()
        } else {
            note
        };
        form.set_text(at, &note);
    }

    fn refresh_general(&self, form: &mut Form) -> String {
        // 搜索什么都没找到：下面没有对象可改，说明也清空（仍占两行，面板不跳）
        let any = self.has_match();
        form.set_field_enabled(general::EDIT, any);
        let setting = Setting::ALL[self.general];
        form.set_text(
            general::ABOUT,
            &if any {
                // 选项类的第二行是选中的那个选项的说明，跟着编辑区里选着的走
                about_lines(setting, form.selected(general::EDIT))
            } else {
                BLANK.into()
            },
        );
        let problem = match setting.kind() {
            Kind::Bool | Kind::Choice => None,
            Kind::Color | Kind::Seconds | Kind::Whole | Kind::Text => {
                setting.parse(form.input(general::EDIT)).err()
            }
        };
        form.set_enabled("apply", any && problem.is_none());
        form.set_enabled(
            "default",
            any && setting.current(&self.config) != setting.default_value(),
        );
        if !any {
            return tr("换个词再搜，或者清掉搜索框").to_string();
        }
        problem.unwrap_or_else(|| {
            if self.note.is_empty() {
                tr_fmt!("默认值：{}", shown_value(setting, &setting.default_value()))
            } else {
                self.note.clone()
            }
        })
    }

    fn refresh_keys(&self, form: &mut Form) -> String {
        let any = self.has_match();
        form.set_text(
            keys::NOW,
            &if any {
                self.command_now()
            } else {
                NOW_BLANK.into()
            },
        );
        form.set_field_enabled(keys::TRIGGER, any);
        form.set_enabled("capture", any);
        form.set_enabled("reset", any);
        let typed = form.input(keys::TRIGGER).trim().to_string();
        let name = FIXED[self.command].name();
        // 写的不是按键（读不懂），或者是按键却不能绑给命令（如拖动只能配 pan 之类）
        let why_unread = keymap::check_binding(&typed, "").err();
        let why_unbindable = keymap::check_binding(&typed, name).err();
        let typed_any = !typed.is_empty();
        form.set_enabled("bind", any && typed_any && why_unbindable.is_none());
        form.set_enabled(
            "unbind",
            any && if typed_any {
                why_unread.is_none()
            } else {
                !self.bound[self.command].is_empty()
            },
        );
        if !any {
            return tr("换个词再搜，或者清掉搜索框").to_string();
        }
        match why_unread.or(why_unbindable) {
            Some(why) if typed_any => why,
            _ => self.note.clone(),
        }
    }

    fn refresh_tools(&self, form: &mut Form) -> String {
        let name = form.input(tools::NAME).trim().to_string();
        let run = form.input(tools::RUN).trim().to_string();
        let key = form.input(tools::KEY).trim().to_string();
        let why_key = if key.is_empty() {
            None
        } else {
            keymap::check_binding(&key, Action::Tool(0).name()).err()
        };
        let changed = match self.config.tools.get(self.tool) {
            Some(tool) => {
                name != tool.name || run != tool.run || key != tool.key.clone().unwrap_or_default()
            }
            None => true,
        };
        let complete = !name.is_empty() && !run.is_empty() && why_key.is_none();
        form.set_enabled("save", complete && changed);
        form.set_enabled("delete", self.tool < self.config.tools.len());
        why_key.unwrap_or_else(|| self.note.clone())
    }

    // ───────────── 表单事件 ─────────────

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        // 鼠标挪动、滚轮、没成字的按键这类“什么也没发生”的事件也会送到这里，不能算作别的操作：
        // 否则点过一次“删除”之后，鼠标稍微动一下，等着的确认就作废了
        if ev == Event::None {
            return Outcome::Stay;
        }
        let confirming = std::mem::take(&mut self.confirm);
        self.pressed = false;
        match ev {
            Event::None => Outcome::Stay,
            Event::Cancel => Outcome::Close,
            Event::Button(id) => self.on_button(form, id, confirming),
            Event::Changed(NAV) => {
                if let Some(node) = nodes().get(form.selected(NAV)).copied() {
                    self.go(form, node, NAV);
                }
                Outcome::Stay
            }
            Event::Changed(SEARCH) => {
                self.searched(form);
                Outcome::Stay
            }
            Event::Changed(_) if self.page == Page::Defaults => self.defaults_edited(form),
            Event::Changed(i) if i == self.page.list() => {
                self.select(form, form.selected(i));
                Outcome::Stay
            }
            Event::Changed(_) => self.edited(form),
        }
    }

    /// 窗口已经开着，又要求停在 `landing` 那一页（右键菜单里的“更多 → 设为默认看图软件”）：换过去；
    /// 本来就在那一页就不动。
    pub(super) fn land(&mut self, form: &mut Form, landing: Landing) {
        let page = landing.page();
        if self.page == page {
            return;
        }
        self.go(form, Node::Page(page), page.list());
    }

    /// 搜索框里改了字。这一节没有结果而别的节有，就跳到树里第一个有结果的节：打字的人不用先猜结果在哪一页。
    fn searched(&mut self, form: &mut Form) {
        let query = form.input(SEARCH).to_string();
        if query == self.query {
            return;
        }
        self.query = query;
        self.note.clear();
        self.capturing = false;
        if !self.query.trim().is_empty() && self.hits(self.node()) == 0 {
            if let Some(node) = nodes().into_iter().find(|n| self.hits(*n) > 0) {
                return self.go(form, node, SEARCH);
            }
        }
        self.refilter(form);
    }

    /// 列表里选了另一行。
    fn select(&mut self, form: &mut Form, row: usize) {
        self.note.clear();
        self.capturing = false;
        match self.page {
            Page::General | Page::Keys => {
                // 标题行选不中；万一落在上面，什么也不换
                let Some(Row::Entry(k)) = self.rows().get(row).copied() else {
                    return;
                };
                if self.page == Page::General {
                    self.general = k;
                    self.show_general(form);
                } else {
                    self.command = k;
                    form.set_text(keys::NOW, &self.command_now());
                }
            }
            Page::Tools => {
                self.tool = row;
                self.fill_tool(form);
            }
            Page::Defaults => {}
        }
        self.refresh(form);
    }

    /// 输入框里改了字、或者开关拨了一下。
    fn edited(&mut self, form: &mut Form) -> Outcome {
        self.note.clear();
        if self.page == Page::General {
            let setting = Setting::ALL[self.general];
            // 开关一拨、选项一选就生效，用不着再点“应用”
            if setting.kind() == Kind::Bool {
                let on = form.checked(general::EDIT);
                self.note = if on {
                    tr_fmt!("{}已开启", setting.label())
                } else {
                    tr_fmt!("{}已关闭", setting.label())
                };
                return Outcome::Change(vec![Op::set(setting.name(), on.to_string())]);
            }
            if setting.kind() == Kind::Choice {
                let Some(picked) = setting.choices().get(form.selected(general::EDIT)).copied()
                else {
                    return Outcome::Stay;
                };
                self.note = tr_fmt!("{}已改为 {}", setting.label(), picked.label);
                return Outcome::Change(vec![Op::set(setting.name(), picked.key)]);
            }
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 焦点在有字的搜索框里：这时按 Esc 或“关闭”是清掉搜索，而不是关窗口。
    fn clearing_search(&self, form: &Form) -> bool {
        form.focused() == Some(SEARCH) && !form.input(SEARCH).is_empty()
    }

    fn on_button(&mut self, form: &mut Form, id: &'static str, confirming: bool) -> Outcome {
        if id == "close" && self.clearing_search(form) {
            form.set_text(SEARCH, "");
            self.searched(form);
            return Outcome::Stay;
        }
        // 搜索什么都没找到：下面没有对象可改（按钮已经停用，硬点也不理）
        if id != "close" && self.page.filtered() && !self.has_match() {
            return Outcome::Stay;
        }
        if self.page == Page::Defaults {
            return self.defaults_button(form, id);
        }
        let planned = match (self.page, id) {
            (_, "close") => return Outcome::Close,
            (_, "capture") => {
                self.capturing = true;
                self.note.clear();
                self.refresh(form);
                return Outcome::Stay;
            }
            (Page::General, "apply") => self.plan_apply(form),
            (Page::General, "default") => self.plan_default(),
            (Page::Keys, "bind") => self.plan_bind(form),
            (Page::Keys, "unbind") => self.plan_unbind(form),
            (Page::Keys, "reset") => self.plan_reset(),
            (Page::Tools, "save") => self.plan_save(form),
            (Page::Tools, "delete") => self.plan_delete(confirming),
            _ => Err(String::new()),
        };
        match planned {
            Ok(ops) => {
                self.pressed = true;
                return Outcome::Change(ops);
            }
            Err(why) => self.note = why,
        }
        self.refresh(form);
        Outcome::Stay
    }

    // 下面每个 `plan_*` 把一次按钮点击变成要改的几项设置；点了没法办就说为什么（`Err`）。
    // 办得成的，顺手把成功之后要说的话记进 `note`（真没改成时 [`State::synced`] 会换掉它）。

    fn plan_apply(&mut self, form: &Form) -> Result<Vec<Op>, String> {
        let setting = Setting::ALL[self.general];
        let typed = form.input(general::EDIT).trim().to_string();
        let value = setting.parse(&typed)?;
        self.note = tr_fmt!("{}已改为 {}", setting.label(), value_text(&value));
        Ok(vec![Op::set(setting.name(), typed)])
    }

    fn plan_default(&mut self) -> Result<Vec<Op>, String> {
        let setting = Setting::ALL[self.general];
        self.note = tr_fmt!("{}已恢复默认", setting.label());
        Ok(vec![Op::unset(setting.name())])
    }

    fn plan_bind(&mut self, form: &Form) -> Result<Vec<Op>, String> {
        let spec = form.input(keys::TRIGGER).trim().to_string();
        if spec.is_empty() {
            return Err(tr("先在“按键”框里写下按键，或者点“录入”再按一下").to_string());
        }
        let action = FIXED[self.command];
        keymap::check_binding(&spec, action.name())?;
        self.note = match Action::from_name(&self.keymap.command_of(&spec)?) {
            Some(owner) if owner != action => {
                tr_fmt!(
                    "{spec} 原来是“{owner}”，现在改成“{action}”",
                    owner = name_of(owner),
                    action = name_of(action),
                    spec = spec
                )
            }
            _ => tr_fmt!(
                "{spec} 现在是“{action}”",
                action = name_of(action),
                spec = spec
            ),
        };
        Ok(vec![Op::set(format!("keys.{spec}"), action.name())])
    }

    fn plan_unbind(&mut self, form: &Form) -> Result<Vec<Op>, String> {
        let typed = form.input(keys::TRIGGER).trim().to_string();
        let action = FIXED[self.command];
        let specs = if typed.is_empty() {
            self.bound[self.command].clone()
        } else {
            keymap::check_binding(&typed, "")?;
            vec![typed.clone()]
        };
        if specs.is_empty() {
            return Err(tr_fmt!("“{}”现在没有按键", name_of(action)));
        }
        let defaults = Keymap::defaults();
        let mut ops = Vec::new();
        for spec in &specs {
            let owner = self.keymap.command_of(spec)?;
            if owner.is_empty() {
                return Err(tr_fmt!("{spec} 现在没有绑定任何命令", spec = spec));
            }
            if matches!(Action::from_name(&owner), Some(Action::Tool(_))) {
                return Err(tr_fmt!(
                    "{spec} 是外部工具的快捷键，到“外部工具”页里改",
                    spec = spec
                ));
            }
            let key = format!("keys.{spec}");
            // 默认里就有的绑定，要写一条“取消”才解得掉；用户自己加的，去掉那一行就行
            ops.push(if defaults.command_of(spec)?.is_empty() {
                Op::unset(key)
            } else {
                Op::set(key, "")
            });
        }
        self.note = if typed.is_empty() {
            tr_fmt!("“{}”的按键已全部清掉", name_of(action))
        } else {
            tr_fmt!("{typed} 已解除", typed = typed)
        };
        Ok(ops)
    }

    fn plan_reset(&mut self) -> Result<Vec<Op>, String> {
        let action = FIXED[self.command];
        let defaults: Vec<String> = Keymap::defaults()
            .triggers_of(action)
            .iter()
            .map(Trigger::spec)
            .collect();
        // 自己加上的（默认里它没有的）去掉；默认里它有的，用户若改绑到别处或取消了，也都撤销
        let added = self.bound[self.command]
            .iter()
            .filter(|spec| !defaults.iter().any(|d| keymap::same_trigger(d, spec)));
        let ops = added
            .chain(&defaults)
            .map(|spec| Op::unset(format!("keys.{spec}")))
            .collect();
        self.note = tr_fmt!("“{}”已恢复默认按键", name_of(action));
        Ok(ops)
    }

    fn plan_save(&mut self, form: &Form) -> Result<Vec<Op>, String> {
        let name = form.input(tools::NAME).trim().to_string();
        let run = form.input(tools::RUN).trim().to_string();
        let key = form.input(tools::KEY).trim().to_string();
        if name.is_empty() {
            return Err(tr("名称不能是空的").to_string());
        }
        if run.is_empty() {
            return Err(tr("命令行不能是空的").to_string());
        }
        let field = |what: &str| format!("tool.{}.{what}", self.tool + 1);
        let mut ops = Vec::new();
        match self.config.tools.get(self.tool) {
            Some(old) => {
                if name != old.name {
                    ops.push(Op::set(field("name"), &name));
                }
                if run != old.run {
                    ops.push(Op::set(field("run"), &run));
                }
                if key != old.key.clone().unwrap_or_default() {
                    ops.push(Op::set(field("key"), &key));
                }
            }
            None => {
                // 新建：先写 run（工具靠它建出来），再补名称与快捷键
                ops.push(Op::set(field("run"), &run));
                ops.push(Op::set(field("name"), &name));
                if !key.is_empty() {
                    ops.push(Op::set(field("key"), &key));
                }
            }
        }
        if ops.is_empty() {
            return Err(tr("没有改动").to_string());
        }
        self.note = tr_fmt!("已保存“{name}”", name = name);
        Ok(ops)
    }

    fn plan_delete(&mut self, confirming: bool) -> Result<Vec<Op>, String> {
        let Some(tool) = self.config.tools.get(self.tool) else {
            return Err(tr("这一项是“新建”，没有可删的").to_string());
        };
        let name = tool.name.clone();
        if !confirming {
            self.confirm = true;
            return Err(tr_fmt!("再点一次“删除”，就删掉“{name}”", name = name));
        }
        self.note = tr_fmt!("已删除“{name}”", name = name);
        Ok(vec![Op::unset(format!("tool.{}", self.tool + 1))])
    }

    // ───────────── 录入按键 ─────────────

    /// 正在录按键时，下一下按键交到这里（见 [`State::capturing`]）：只按着修饰键还接着等；
    /// Esc 是放弃；认得、能写进配置的，就把它写成配置里的样子填进输入框。
    pub(super) fn capture(&mut self, form: &mut Form, key: &Key, trigger: Option<Trigger>) {
        if !self.capturing || is_modifier(key) {
            return;
        }
        self.capturing = false;
        let target = match self.page {
            Page::Keys => keys::TRIGGER,
            Page::Tools => tools::KEY,
            Page::General | Page::Defaults => return,
        };
        match trigger {
            Some(Trigger::Key(KeyName::Named(NamedKey::Escape), mods)) if mods == Mods::NONE => {
                self.note = tr("已取消录入").to_string();
            }
            Some(trigger) => {
                let spec = trigger.spec();
                match keymap::check_binding(&spec, Action::Tool(0).name()) {
                    Ok(_) => {
                        form.set_text(target, &spec);
                        form.focus_on(target);
                        self.note.clear();
                    }
                    Err(why) => self.note = tr_fmt!("这个键不能录入：{why}", why = why),
                }
            }
            None => self.note = tr("认不出这个键，换一个试试").to_string(),
        }
        self.refresh(form);
    }

    // ───────────── 写完文件之后 ─────────────

    /// 面板要改的设置写完了（`result`：文件是不是真的变了，或者没写成的原因），或者配置文件在外面被改过
    /// 重读了（`result` 是 `None`）：`config` 是文件现在的样子，面板照它刷新。
    pub(super) fn synced(
        &mut self,
        form: &mut Form,
        config: &Config,
        result: Option<Result<bool, String>>,
    ) {
        match &result {
            Some(Err(why)) => {
                self.note = tr_fmt!("没有保存：{why}", why = why);
                self.refresh(form);
                return self.settle_focus(form);
            }
            Some(Ok(false)) => self.note = tr("没有变化").to_string(),
            Some(Ok(true)) => {}
            None => self.note.clear(),
        }
        self.take(config);
        // 绑好了、解除了：框里的按键用完了
        if self.page == Page::Keys && result == Some(Ok(true)) {
            form.set_text(keys::TRIGGER, "");
        }
        self.sync(form);
        self.settle_focus(form);
    }

    /// 点按钮改完设置之后：那个按钮要是因为“用完了”停用了，表单已经把焦点送回了最前面的搜索框；
    /// 改送到列表上（键盘接着往下挑一项）。焦点本来就在别处的（如输入框、没停用的按钮）不动。
    fn settle_focus(&mut self, form: &mut Form) {
        if std::mem::take(&mut self.pressed) && form.focused() == Some(SEARCH) {
            form.focus_on(self.page.list());
        }
    }
}

#[cfg(test)]
mod tests;
