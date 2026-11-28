//! 设置面板：在窗口里改 `config.toml` 里的设置——常规（窗口、查看、浏览、幻灯片）、快捷键、外部工具，
//! 以及（Windows 上）设成默认看图软件的“默认程序”页（见 [`defaults`]）。
//!
//! 改的和命令行 `pikna config set …`、手改文件是同一份文件，名字、检查和写法也是同一套
//! （见 [`crate::config::setting`]）：面板只是把“名字 = 值”换成了列表与输入框。
//! 真的去写文件由 `App` 做（[`Outcome::Change`]）：写进去、生效，再把结果交回来
//! （[`State::synced`]）。成了，面板按文件现在的样子刷新；没成，原因写在面板里，输入的内容留着。
//!
//! 各页共用最上面的“页”选择（第 0 个字段，下面空一行）。常规与快捷键两页接着是搜索框与按组分层的列表
//! （条目多，边打字边筛；列表里每一组有个标题行，见 [`Row`]），外部工具页直接是列表；其余字段各页不同，
//! 位置见 [`general`]、[`keys`]、[`tools`]、[`defaults`]。切页整页重建；列表里换选项、改配置时就地改文字，
//! 列表滚到的位置不动。

use winit::keyboard::{Key, NamedKey};

use super::{Outcome, Tool};
use crate::config::setting::{show_value, Kind, Op, Setting};
use crate::config::toml::Value;
use crate::config::{Config, MAX_TOOLS};
use crate::keymap::{self, KeyName, Keymap, Mods, Trigger, FIXED, GROUPS};
use crate::platform::assoc;
use crate::ui::form::{Button, Event, Field, Form, Item, Role};
use crate::ui::toolbar::Action;

mod defaults;

/// 面板的宽度（字号的倍数，紧凑排布之后的字号）：列表里名字与说明要并排放。
const WIDTH_EM: f32 = 40.0;

/// 页选择在每一页里都是第 0 个字段，空一行（第 1 个）。
const PAGES: usize = 0;
/// 常规与快捷键两页：空行之后第 2 个字段是搜索框，第 3 个是列表。
const SEARCH: usize = 2;

/// 常规与快捷键两页的列表同时露出几行（常规页分组之后有十几行，快捷键页有七十多行）。
const GENERAL_ROWS: usize = 9;
const KEYS_ROWS: usize = 10;

/// 选中项的说明处在没有对象可说时的内容：两行空的，面板的高度才不会跟着跳。
const BLANK: &str = "\n ";

/// 常规页其余字段的位置（列表之后空一行，第 5 个是选中那项的说明，再隔一条分隔线才是编辑的地方）。
mod general {
    pub(super) const LIST: usize = 3;
    pub(super) const ABOUT: usize = 5;
    pub(super) const EDIT: usize = 7;
    pub(super) const NOTE: usize = 8;
    pub(super) const BUTTONS: usize = 10;
}

/// 快捷键页其余字段的位置（第 6 个是分隔线，第 8 个是用法说明）。
mod keys {
    pub(super) const LIST: usize = 3;
    pub(super) const NOW: usize = 5;
    pub(super) const TRIGGER: usize = 7;
    pub(super) const NOTE: usize = 9;
    #[cfg(test)]
    pub(super) const BUTTONS: usize = 11;
}

/// 外部工具页其余字段的位置（第 7 个是命令行写法的说明）。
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

    /// 标签栏里的页，按顺序。
    fn tabs() -> &'static [Page] {
        let shown = if assoc::CAN_CLAIM { 4 } else { 3 };
        &Page::ALL[..shown]
    }

    fn title(self) -> &'static str {
        match self {
            Page::General => "常规",
            Page::Keys => "快捷键",
            Page::Tools => "外部工具",
            Page::Defaults => "默认程序",
        }
    }

    fn index(self) -> usize {
        Page::tabs().iter().position(|p| *p == self).unwrap_or(0)
    }

    fn at(i: usize) -> Page {
        let tabs = Page::tabs();
        tabs[i.min(tabs.len() - 1)]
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

    /// 这一页的列表上面有搜索框吗。
    fn searchable(self) -> bool {
        matches!(self, Page::General | Page::Keys)
    }
}

/// 常规页与快捷键页列表里的一行：一组的标题，或者一个条目
/// （常规页是 [`Setting::ALL`] 的下标，快捷键页是 [`FIXED`] 的下标）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Heading(&'static str),
    Entry(usize),
}

pub(super) struct State {
    page: Page,
    /// 配置现在的样子（改完文件、或者文件在外面被改过，都要换成新读的）。
    config: Config,
    /// 按这份配置生成的按键表：问“这个按键现在是谁的”要用。
    keymap: Keymap,
    /// 每个命令（顺序同 [`FIXED`]）现在绑着的触发，写成配置里的样子。
    bound: Vec<Vec<String>>,
    /// 三页各自选中的是第几项（常规页是 [`Setting::ALL`] 的下标，快捷键页是 [`FIXED`] 的下标；
    /// 外部工具页最后一项是“新建”）。
    general: usize,
    command: usize,
    tool: usize,
    /// 搜索框里的词（常规与快捷键两页用，换页清空）。
    query: String,
    /// 正等着录一个按键：下一下按键不进表单，而是填进输入框（见 [`State::capture`]）。
    capturing: bool,
    /// 点过一次“删除”，等着再点一次确认。
    confirm: bool,
    /// 刚才的事件是一次按钮点击，而且要改设置：改完之后按钮可能因为“用完了”（绑好了、保存了）停用，
    /// 表单会把焦点送回最上面的页选择；这时改送到列表上，接着挑下一项才顺手（见 [`State::settle_focus`]）。
    pressed: bool,
    /// 上一次操作的结果：成功时说改了什么，失败时说为什么没改。
    note: String,
    /// 默认程序页上改过、还没用上（没点“设为默认”）的格式表达式：换到别的页再回来时还在；
    /// 配置里的格式变了（用上了，或文件在外面被改过）就作废。
    draft: Option<String>,
    /// 还记着多少个扩展名的原默认程序（能恢复几个），决定“恢复”按钮能不能点。
    restorable: usize,
}

/// 打开设置面板，停在常规页。
pub(super) fn open(config: &Config) -> Tool {
    open_at(config, Page::General)
}

/// 打开设置面板，直接停在“默认程序”页（右键菜单里的“设为默认看图软件”）。
pub(super) fn open_defaults(config: &Config) -> Tool {
    open_at(config, Page::Defaults)
}

fn open_at(config: &Config, page: Page) -> Tool {
    let mut state = State::new(config);
    state.page = page;
    let mut form = Form::new("设置", state.fields());
    form.set_width(WIDTH_EM);
    // 条目多：字小一点、行挨紧一点，同样大的面板里能看到更多
    form.set_compact(true);
    state.refresh(&mut form);
    Tool::new(form, super::State::Settings(Box::new(state)))
}

/// 开关显示成“开”“关”，别的照 `show_value`。
fn value_text(value: &Value) -> String {
    match value {
        Value::Bool(true) => "开".to_string(),
        Value::Bool(false) => "关".to_string(),
        other => show_value(other),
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
/// 写给命令行的“true 或 false”，第二行换成面板上的用法。永远是两行，面板的高度才不会跟着选中的项跳。
fn about_lines(setting: Setting) -> String {
    let about = setting.about();
    let (what, rest) = about.split_once('（').unwrap_or((about, ""));
    if setting.kind() == Kind::Bool {
        format!("{what}\n拨一下开关就生效")
    } else {
        format!("{what}\n{}", rest.trim_end_matches('）'))
    }
}

impl State {
    fn new(config: &Config) -> State {
        let keymap = Keymap::from_config(config).0;
        State {
            page: Page::General,
            config: config.clone(),
            bound: bound_triggers(&keymap),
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

    /// 常规页现在列出的行：按组分层，搜索筛掉的条目不列，空了的组连标题一起去掉。
    fn general_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut group = "";
        for (k, setting) in Setting::ALL.iter().enumerate() {
            if !setting.on_general_page() {
                continue;
            }
            let value = value_text(&setting.current(&self.config));
            let hit = self.found_in(&[
                setting.label(),
                setting.about(),
                setting.name(),
                setting.group(),
                &value,
            ]);
            if !hit {
                continue;
            }
            if setting.group() != group {
                group = setting.group();
                rows.push(Row::Heading(group));
            }
            rows.push(Row::Entry(k));
        }
        rows
    }

    /// 快捷键页现在列出的行：按 [`GROUPS`] 分层；搜索认命令的说明、名字、所在的组与它现在的按键。
    fn key_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (title, actions) in GROUPS {
            let start = rows.len();
            rows.push(Row::Heading(title));
            for action in *actions {
                let Some(k) = command_slot(*action) else {
                    continue;
                };
                let mut haystacks = vec![action.about(), action.name(), *title];
                haystacks.extend(self.bound[k].iter().map(String::as_str));
                if self.found_in(&haystacks) {
                    rows.push(Row::Entry(k));
                }
            }
            if rows.len() == start + 1 {
                rows.pop();
            }
        }
        rows
    }

    /// 当前这一页列表里的行（外部工具页没有分组，用不着）。
    fn rows(&self) -> Vec<Row> {
        match self.page {
            Page::General => self.general_rows(),
            Page::Keys => self.key_rows(),
            Page::Tools | Page::Defaults => Vec::new(),
        }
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

    /// 把 `rows` 做成列表里的项：标题、名字加上右边的现状（常规页是值，快捷键页是按键）。
    /// 一行也没有（搜索什么都没找到）时放一行说明。
    fn list_items(&self, rows: &[Row]) -> Vec<Item> {
        if rows.is_empty() {
            let what = match self.page {
                Page::General => "没有匹配的设置",
                Page::Keys | Page::Tools | Page::Defaults => "没有匹配的命令",
            };
            return vec![Item::heading(what)];
        }
        rows.iter()
            .map(|row| match *row {
                Row::Heading(title) => Item::heading(title),
                Row::Entry(k) => match self.page {
                    Page::General => {
                        let setting = Setting::ALL[k];
                        Item::new(setting.label(), &value_text(&setting.current(&self.config)))
                    }
                    // 按键之间隔两个空格（同 `pikna keys`）：用逗号隔会和按键本身的逗号混在一起（`Ctrl+,`）
                    _ => Item::new(FIXED[k].about(), &self.bound[k].join("  ")),
                },
            })
            .collect()
    }

    /// 搜索有结果吗（没结果时下面的编辑区没有对象，要停用）。
    fn has_match(&self) -> bool {
        self.rows().iter().any(|r| matches!(r, Row::Entry(_)))
    }

    // ───────────── 内容 ─────────────

    fn fields(&self) -> Vec<Field> {
        let pages: Vec<&str> = Page::tabs().iter().map(|p| p.title()).collect();
        // 页选择与下面的内容之间空一行：标签栏不挤在列表上
        let mut fields = vec![Field::choice("", &pages, self.page.index()), Field::Gap];
        fields.extend(match self.page {
            Page::General => self.general_fields(),
            Page::Keys => self.keys_fields(),
            Page::Tools => self.tools_fields(),
            Page::Defaults => self.defaults_fields(),
        });
        fields
    }

    fn search_field(&self) -> Field {
        Field::input("搜索", &self.query, 60).with_hint("名称、说明或按键，如 缩放、字号、Ctrl")
    }

    /// 选中的那项设置：（说明，编辑它的字段，底下的按钮）。
    fn general_detail(&self) -> (String, Field, Field) {
        let setting = Setting::ALL[self.general];
        let current = setting.current(&self.config);
        let edit = match setting.kind() {
            Kind::Bool => Field::check("开启", current == Value::Bool(true)),
            Kind::Color | Kind::Seconds | Kind::Whole => {
                Field::input("值", &show_value(&current), 16)
            }
            Kind::Text => Field::input("值", &show_value(&current), 200),
        };
        let mut buttons = Vec::new();
        if setting.kind() != Kind::Bool {
            buttons.push(Button::new("apply", "应用", Role::Primary));
        }
        buttons.push(Button::new("default", "恢复默认", Role::Normal));
        buttons.push(Button::new("close", "关闭", Role::Cancel));
        (about_lines(setting), edit, Field::buttons(buttons))
    }

    fn general_fields(&self) -> Vec<Field> {
        let rows = self.general_rows();
        let (about, edit, buttons) = self.general_detail();
        vec![
            self.search_field(),
            Field::list_of(
                self.list_items(&rows),
                Self::selected_row(&rows, self.general),
                GENERAL_ROWS,
            )
            .with_full_height(),
            Field::Gap,
            Field::text(&about),
            Field::Rule,
            edit,
            Field::lead(""),
            Field::Rule,
            buttons,
        ]
    }

    /// 选中的命令的名字与现在的全部按键（列表右边放不下那么多）；永远是两行，面板的高度才不会跟着跳。
    fn command_now(&self) -> String {
        let keys = match self.bound[self.command].as_slice() {
            [] => "（没有按键）".to_string(),
            triggers => triggers.join("  "),
        };
        format!("命令 {}\n按键 {keys}", FIXED[self.command].name())
    }

    fn keys_fields(&self) -> Vec<Field> {
        let rows = self.key_rows();
        vec![
            self.search_field(),
            Field::list_of(
                self.list_items(&rows),
                Self::selected_row(&rows, self.command),
                KEYS_ROWS,
            )
            .with_full_height(),
            Field::Gap,
            Field::text(&self.command_now()),
            Field::Rule,
            Field::input("按键", "", 40).with_hint("如 Ctrl+K、F9、mouse:middle，不分大小写"),
            Field::text(
                "写下按键（或点“录入”再按一下），点“绑定”给这个命令。\n\
                 “解除”清掉框里的按键；框空着就清掉这个命令的全部按键。",
            ),
            Field::lead(""),
            Field::Rule,
            Field::buttons(vec![
                Button::new("capture", "录入", Role::Normal),
                Button::new("bind", "绑定", Role::Primary),
                Button::new("unbind", "解除", Role::Normal),
                Button::new("reset", "恢复默认", Role::Normal),
                Button::new("close", "关闭", Role::Cancel),
            ]),
        ]
    }

    /// 外部工具的列表：已有的几个，没满的话最后加一项“新建”。
    fn tool_items(&self) -> Vec<Item> {
        let mut items: Vec<Item> = self
            .config
            .tools
            .iter()
            .take(MAX_TOOLS)
            .enumerate()
            .map(|(i, tool)| Item::new(&format!("{}. {}", i + 1, tool.name), &tool.run))
            .collect();
        if items.len() < MAX_TOOLS {
            items.push(Item::new("＋ 新建外部工具", ""));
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
            Field::list_of(self.tool_items(), self.tool, 5),
            Field::Gap,
            Field::input("名称", &name, 40).with_hint("菜单里显示的名字，如 画图"),
            Field::input("命令行", &run, 400).with_hint("如 mspaint.exe \"%f\""),
            Field::input("快捷键", &key, 40).with_hint("可以不填，如 Ctrl+E"),
            Field::text(
                "%f 完整路径  %d 所在文件夹  %n 文件名  %b 不含扩展名的文件名\n\
                 没有 % 时，路径加在命令行最后；路径含反斜杠时用单引号括起来。",
            ),
            Field::lead(""),
            Field::Rule,
            Field::buttons(vec![
                Button::new("capture", "录入", Role::Normal),
                Button::new("save", "保存", Role::Primary),
                Button::new("delete", "删除", Role::Normal),
                Button::new("close", "关闭", Role::Cancel),
            ]),
        ]
    }

    /// 整页重建（切页）；`focus` 是重建后键盘焦点放哪个字段，没说就留在原来的字段。
    fn rebuild(&self, form: &mut Form, focus: Option<usize>) {
        let focus = focus.or_else(|| form.focused());
        form.replace("设置", self.fields());
        if let Some(i) = focus {
            form.focus_on(i);
        }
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
        self.refresh(form);
    }

    /// 常规页与快捷键页：列表换成现在该列的行，选中落在选中的条目上；列表滚到的位置尽量不动。
    fn show_rows(&self, form: &mut Form) {
        let rows = self.rows();
        let list = self.page.list();
        form.set_items(list, self.list_items(&rows));
        form.set_selected(list, Self::selected_row(&rows, self.entry()));
    }

    /// 搜索的词变了：按它重新列，选中的条目被筛掉了就改选第一个留下的，说明与编辑区跟着换。
    fn refilter(&mut self, form: &mut Form) {
        let rows = self.rows();
        let kept = rows.contains(&Row::Entry(self.entry()));
        let first = rows.iter().find_map(|r| match r {
            Row::Entry(k) => Some(*k),
            Row::Heading(_) => None,
        });
        if let (false, Some(k)) = (kept, first) {
            match self.page {
                Page::General => {
                    self.general = k;
                    self.show_general(form);
                }
                Page::Keys => {
                    self.command = k;
                    form.set_text(keys::NOW, &self.command_now());
                }
                Page::Tools | Page::Defaults => {}
            }
        }
        self.show_rows(form);
        self.refresh(form);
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
            "请按下要录入的按键（Esc 取消）".to_string()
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
                about_lines(setting)
            } else {
                BLANK.into()
            },
        );
        let problem = match setting.kind() {
            Kind::Bool => None,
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
            return "换个词再搜，或者清掉搜索框".to_string();
        }
        problem.unwrap_or_else(|| {
            if self.note.is_empty() {
                format!("默认值：{}", value_text(&setting.default_value()))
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
                BLANK.into()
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
            return "换个词再搜，或者清掉搜索框".to_string();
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
            Event::Changed(PAGES) => {
                self.page = Page::at(form.selected(PAGES));
                self.note.clear();
                self.query.clear();
                self.capturing = false;
                self.rebuild(form, Some(PAGES));
                Outcome::Stay
            }
            Event::Changed(i) if self.page.searchable() && i == SEARCH => {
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

    /// 搜索框里改了字。
    fn searched(&mut self, form: &mut Form) {
        let query = form.input(SEARCH).to_string();
        if query == self.query {
            return;
        }
        self.query = query;
        self.note.clear();
        self.capturing = false;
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
            // 开关一拨就生效，用不着再点“应用”
            if setting.kind() == Kind::Bool {
                let on = form.checked(general::EDIT);
                self.note = format!("{}已{}", setting.label(), if on { "开启" } else { "关闭" });
                return Outcome::Change(vec![Op::set(setting.name(), on.to_string())]);
            }
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 焦点在有字的搜索框里：这时按 Esc 或“关闭”是清掉搜索，而不是关面板。
    fn clearing_search(&self, form: &Form) -> bool {
        self.page.searchable() && form.focused() == Some(SEARCH) && !form.input(SEARCH).is_empty()
    }

    fn on_button(&mut self, form: &mut Form, id: &'static str, confirming: bool) -> Outcome {
        if id == "close" && self.clearing_search(form) {
            form.set_text(SEARCH, "");
            self.searched(form);
            return Outcome::Stay;
        }
        // 搜索什么都没找到：下面没有对象可改（按钮已经停用，硬点也不理）
        if id != "close" && self.page.searchable() && !self.has_match() {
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
        self.note = format!("{}已改为 {}", setting.label(), value_text(&value));
        Ok(vec![Op::set(setting.name(), typed)])
    }

    fn plan_default(&mut self) -> Result<Vec<Op>, String> {
        let setting = Setting::ALL[self.general];
        self.note = format!("{}已恢复默认", setting.label());
        Ok(vec![Op::unset(setting.name())])
    }

    fn plan_bind(&mut self, form: &Form) -> Result<Vec<Op>, String> {
        let spec = form.input(keys::TRIGGER).trim().to_string();
        if spec.is_empty() {
            return Err("先在“按键”框里写下按键，或者点“录入”再按一下".to_string());
        }
        let action = FIXED[self.command];
        keymap::check_binding(&spec, action.name())?;
        self.note = match Action::from_name(&self.keymap.command_of(&spec)?) {
            Some(owner) if owner != action => {
                format!(
                    "{spec} 原来是“{}”，现在改成“{}”",
                    owner.about(),
                    action.about()
                )
            }
            _ => format!("{spec} 现在是“{}”", action.about()),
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
            return Err(format!("“{}”现在没有按键", action.about()));
        }
        let defaults = Keymap::defaults();
        let mut ops = Vec::new();
        for spec in &specs {
            let owner = self.keymap.command_of(spec)?;
            if owner.is_empty() {
                return Err(format!("{spec} 现在没有绑定任何命令"));
            }
            if matches!(Action::from_name(&owner), Some(Action::Tool(_))) {
                return Err(format!("{spec} 是外部工具的快捷键，到“外部工具”页里改"));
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
            format!("“{}”的按键已全部清掉", action.about())
        } else {
            format!("{typed} 已解除")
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
        self.note = format!("“{}”已恢复默认按键", action.about());
        Ok(ops)
    }

    fn plan_save(&mut self, form: &Form) -> Result<Vec<Op>, String> {
        let name = form.input(tools::NAME).trim().to_string();
        let run = form.input(tools::RUN).trim().to_string();
        let key = form.input(tools::KEY).trim().to_string();
        if name.is_empty() {
            return Err("名称不能是空的".to_string());
        }
        if run.is_empty() {
            return Err("命令行不能是空的".to_string());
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
            return Err("没有改动".to_string());
        }
        self.note = format!("已保存“{name}”");
        Ok(ops)
    }

    fn plan_delete(&mut self, confirming: bool) -> Result<Vec<Op>, String> {
        let Some(tool) = self.config.tools.get(self.tool) else {
            return Err("这一项是“新建”，没有可删的".to_string());
        };
        let name = tool.name.clone();
        if !confirming {
            self.confirm = true;
            return Err(format!("再点一次“删除”，就删掉“{name}”"));
        }
        self.note = format!("已删除“{name}”");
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
                self.note = "已取消录入".to_string();
            }
            Some(trigger) => {
                let spec = trigger.spec();
                match keymap::check_binding(&spec, Action::Tool(0).name()) {
                    Ok(_) => {
                        form.set_text(target, &spec);
                        form.focus_on(target);
                        self.note.clear();
                    }
                    Err(why) => self.note = format!("这个键不能录入：{why}"),
                }
            }
            None => self.note = "认不出这个键，换一个试试".to_string(),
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
                self.note = format!("没有保存：{why}");
                self.refresh(form);
                return self.settle_focus(form);
            }
            Some(Ok(false)) => self.note = "没有变化".to_string(),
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

    /// 点按钮改完设置之后：那个按钮要是因为“用完了”停用了，表单已经把焦点送回了页选择；
    /// 改送到列表上（键盘接着往下挑一项）。焦点本来就在别处的（如输入框、没停用的按钮）不动。
    fn settle_focus(&mut self, form: &mut Form) {
        if std::mem::take(&mut self.pressed) && form.focused() == Some(PAGES) {
            form.focus_on(self.page.list());
        }
    }
}

#[cfg(test)]
mod tests;
