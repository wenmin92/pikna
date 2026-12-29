use std::time::Duration;

use super::*;
use crate::config::setting;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::platform::assoc::choice::PRESETS;
use crate::rename::batch::ExtCase;
use crate::ui::form::layout::wrapped;
use crate::ui::form::{Key as FormKey, List, Mods as FormMods};
use crate::ui::theme::{DARK, LIGHT};
use crate::view::OpenZoom;

/// 面板，加上它改的那份配置文本：模拟 `App` 夹在中间做的事（写文件、重读、把结果交回面板）。
struct Rig {
    tool: Tool,
    text: String,
    closed: bool,
    /// “默认程序”页交给 `App` 去办的事。
    jobs: Vec<Job>,
}

impl Rig {
    fn new(text: &str) -> Rig {
        Rig {
            tool: open(&Config::parse(text), Landing::General),
            text: text.to_string(),
            closed: false,
            jobs: Vec::new(),
        }
    }

    /// 直接停在“默认程序”页的面板；还记着几个扩展名的原默认程序定成 0
    /// （真机上读的是注册表，测试不能看机器的脸色）。
    fn defaults(text: &str) -> Rig {
        let mut rig = Rig {
            tool: open(&Config::parse(text), Landing::DefaultApps),
            text: text.to_string(),
            closed: false,
            jobs: Vec::new(),
        };
        rig.remember(0);
        rig
    }

    /// 定下还记着几个扩展名的原默认程序，按钮的可用状态跟着变。
    fn remember(&mut self, n: usize) {
        let (state, form) = self.tool.as_settings().expect("这是设置窗口");
        state.restorable = n;
        state.refresh(form);
    }

    fn config(&self) -> Config {
        Config::parse(&self.text)
    }

    /// 配置文件现在的按键表。
    fn keymap(&self) -> Keymap {
        Keymap::from_config(&self.config()).0
    }

    /// 配置文件里某个触发现在绑着哪个命令（没绑是空串）。
    fn command_of(&self, spec: &str) -> String {
        self.keymap().command_of(spec).expect("写法读得懂")
    }

    /// 交一个事件给面板；它要改配置就照做，再把结果交回去。
    fn send(&mut self, ev: Event) {
        match self.tool.on_event(ev) {
            Outcome::Stay => {}
            Outcome::Close => self.closed = true,
            Outcome::Change(ops) => self.write(&ops),
            Outcome::Defaults(job) => self.jobs.push(job),
            _ => panic!("设置窗口不该交出别的结局"),
        }
    }

    fn write(&mut self, ops: &[Op]) {
        let result = setting::apply(&self.text, ops).map(|next| {
            let changed = next != self.text;
            self.text = next;
            changed
        });
        let config = self.config();
        self.tool.settings_synced(&config, Some(result));
    }

    /// 在导航树里点一个页。
    fn page(&mut self, page: Page) {
        self.node(Node::Page(page));
    }

    /// 在导航树里点一个节点（一页，或常规、快捷键页里的一组）。
    fn node(&mut self, node: Node) {
        let at = nodes()
            .iter()
            .position(|n| *n == node)
            .expect("树里有这个节点");
        self.tool.form.set_selected(NAV, at);
        self.send(Event::Changed(NAV));
    }

    /// 导航树里现在的各行：（名字，右边的命中数，是不是变暗了，缩进几层）。
    fn nav(&self) -> Vec<(String, String, bool, u8)> {
        match self.tool.form.field(NAV) {
            Some(Field::List(list)) => list
                .items
                .iter()
                .map(|i| (i.name.clone(), i.hint.clone(), i.dim, i.depth))
                .collect(),
            other => panic!("导航树丢了：{other:?}"),
        }
    }

    /// 面板自己的状态。
    fn state(&self) -> &State {
        match &self.tool.state {
            super::super::State::Settings(state) => state,
            _ => panic!("这不是设置窗口"),
        }
    }

    /// 现在这一页的列表是第几个字段。
    fn list_index(&self) -> usize {
        self.state().page.list()
    }

    /// 选中第 `k` 个条目（常规页是第几个设置，快捷键页是第几个命令，外部工具页是第几行）；
    /// 它得列在列表里，没被搜索筛掉。
    fn select(&mut self, k: usize) {
        let row = match self.state().page {
            Page::Tools => k,
            _ => self.state().row_of(k).expect("这一项现在列在列表里"),
        };
        let list = self.list_index();
        self.tool.form.set_selected(list, row);
        self.send(Event::Changed(list));
    }

    /// 在搜索框里写成这些字（像用户打字那样，每次都交给面板）。
    fn search(&mut self, text: &str) {
        self.type_in(SEARCH, text);
    }

    /// 列表里现在列着的每一行：（是不是标题，名字）。
    fn rows(&self) -> Vec<(bool, String)> {
        self.list()
            .items
            .iter()
            .map(|i| (i.heading, i.name.clone()))
            .collect()
    }

    /// 列表里现在列着的标题。
    fn headings(&self) -> Vec<String> {
        self.rows()
            .into_iter()
            .filter(|(heading, _)| *heading)
            .map(|(_, name)| name)
            .collect()
    }

    /// 在输入框里写成这些字。
    fn type_in(&mut self, field: usize, text: &str) {
        self.tool.form.set_text(field, text);
        self.send(Event::Changed(field));
    }

    fn press(&mut self, id: &'static str) {
        self.send(Event::Button(id));
    }

    fn toggle(&mut self, field: usize, on: bool) {
        self.tool.form.set_checked(field, on);
        self.send(Event::Changed(field));
    }

    /// 在一排选项里选第 `k` 个（像用户点了它那样，交给面板）。
    fn pick(&mut self, field: usize, k: usize) {
        self.tool.form.set_selected(field, k);
        self.send(Event::Changed(field));
    }

    fn enabled(&self, id: &str) -> bool {
        self.tool.form.button_enabled(id).expect("面板上有这个按钮")
    }

    /// 底下那行提示。
    fn note(&self, field: usize) -> String {
        match self.tool.form.field(field) {
            Some(Field::Lead(text)) => text.clone(),
            other => panic!("提示行丢了：{other:?}"),
        }
    }

    /// 一段说明文字现在写的是什么。
    fn text_of(&self, field: usize) -> String {
        match self.tool.form.field(field) {
            Some(Field::Text(text) | Field::Lead(text)) => text.clone(),
            other => panic!("说明丢了：{other:?}"),
        }
    }

    fn list(&self) -> &List {
        match self.tool.form.field(self.list_index()) {
            Some(Field::List(list)) => list,
            other => panic!("列表丢了：{other:?}"),
        }
    }

    /// 每一项的（名字，右边的补充）：常规页与快捷键页按条目的序号排（第几个设置、第几个命令，
    /// 与分组的排法无关；被搜索筛掉的是两个空串），外部工具页就是列表的行。
    fn items(&self) -> Vec<(String, String)> {
        let list = self.list();
        let pair = |i: &Item| (i.name.clone(), i.hint.clone());
        let state = self.state();
        let total = match state.page {
            Page::Tools => return list.items.iter().map(pair).collect(),
            Page::General => Setting::ALL.len(),
            Page::Keys => FIXED.len(),
            Page::Defaults => panic!("默认程序页没有列表"),
        };
        let mut out = vec![(String::new(), String::new()); total];
        for (item, row) in list.items.iter().zip(state.rows()) {
            if let Row::Entry(k) = row {
                out[k] = pair(item);
            }
        }
        out
    }

    /// 选中的是第几项：常规页与快捷键页是条目的序号，外部工具页是列表的行。
    fn selected(&self) -> usize {
        let row = self.tool.form.selected(self.list_index());
        match self.state().rows().get(row) {
            Some(Row::Entry(k)) => *k,
            _ => row,
        }
    }

    /// 按一下键盘上的键（“录入”时用）：就像 `App::tool_key` 那样换成触发再交给面板。
    fn capture(&mut self, key: Key, mods: Mods) {
        let trigger = Trigger::from_key(&key, mods);
        self.tool.capture_key(&key, trigger);
    }
}

fn character(c: &str) -> Key {
    Key::Character(c.into())
}

const CTRL: Mods = Mods {
    ctrl: true,
    ..Mods::NONE
};

fn command_index(action: Action) -> usize {
    FIXED
        .iter()
        .position(|a| *a == action)
        .expect("是固定的命令")
}

fn setting_index(setting: Setting) -> usize {
    Setting::ALL
        .iter()
        .position(|s| *s == setting)
        .expect("是普通设置")
}

// ───────────── 常规 ─────────────

#[test]
fn the_general_page_lists_every_setting_with_its_current_value() {
    let rig = Rig::new("single_instance = true\n[view]\nbackground = \"#102030\"\n");
    let items = rig.items();
    assert_eq!(items.len(), Setting::ALL.len());
    // 默认程序有自己的一页，常规页不列它
    for (item, setting) in items
        .iter()
        .zip(Setting::ALL)
        .filter(|(_, setting)| setting.on_general_page())
    {
        assert_eq!(item.0, setting.label());
    }
    assert_eq!(items[setting_index(Setting::SingleInstance)].1, "开");
    assert_eq!(items[setting_index(Setting::Background)].1, "#102030");
    // 文件里没写的，显示默认值
    let interval = Setting::SlideshowInterval;
    assert_eq!(
        items[setting_index(interval)].1,
        show_value(&interval.default_value())
    );
}

#[test]
fn a_switch_takes_effect_as_soon_as_it_is_toggled() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::SlideshowLoop));
    // 开关页没有“应用”：拨一下就生效
    assert!(rig.tool.form.button_enabled("apply").is_none());
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().slideshow_loop, Some(false));
    assert_eq!(rig.items()[setting_index(Setting::SlideshowLoop)].1, "关");
    assert_eq!(rig.note(general::NOTE), "幻灯片循环播放已关闭");
    rig.toggle(general::EDIT, true);
    assert_eq!(rig.config().slideshow_loop, Some(true));
    assert_eq!(rig.note(general::NOTE), "幻灯片循环播放已开启");
}

#[test]
fn a_write_that_changes_nothing_says_so() {
    let mut rig = Rig::new("[slideshow]\nloop = false\n");
    rig.select(setting_index(Setting::SlideshowLoop));
    assert!(!rig.tool.form.checked(general::EDIT));
    // 拨到“关”：文件里本来就是关
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.note(general::NOTE), "没有变化");
}

#[test]
fn a_typed_value_is_checked_as_it_is_typed_and_applied_with_the_button() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Background));
    rig.type_in(general::EDIT, "红色");
    assert!(!rig.enabled("apply"));
    assert!(rig.note(general::NOTE).contains("不是颜色"));
    rig.type_in(general::EDIT, "#ff8800");
    assert!(rig.enabled("apply"));
    assert!(!rig.note(general::NOTE).contains("不是颜色"));
    rig.press("apply");
    assert_eq!(rig.config().background, Some(0xFFFF_8800));
    assert_eq!(rig.items()[setting_index(Setting::Background)].1, "#ff8800");
    assert_eq!(rig.note(general::NOTE), "画布底色已改为 #ff8800");
    // 刷新之后输入框里也是文件里的值
    assert_eq!(rig.tool.form.input(general::EDIT), "#ff8800");
}

#[test]
fn a_value_out_of_range_is_refused_before_anything_is_written() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::SlideshowInterval));
    rig.type_in(general::EDIT, "0.1");
    assert!(!rig.enabled("apply"));
    assert!(rig.note(general::NOTE).contains("不合适"));
    // 就算按钮被硬点了，也不会写
    rig.press("apply");
    assert_eq!(rig.text, "");
    rig.type_in(general::EDIT, "2.5");
    assert!(rig.enabled("apply"));
    rig.press("apply");
    assert_eq!(
        rig.config().slideshow_interval,
        Some(Duration::from_millis(2500))
    );
}

#[test]
fn the_tuning_settings_are_edited_in_the_window_like_the_older_ones() {
    let mut rig = Rig::new("");
    // 数字：不合适的不让应用，合适的写进文件（连表也一并建出来）
    rig.select(setting_index(Setting::UndoSteps));
    assert_eq!(rig.tool.form.input(general::EDIT), "32");
    rig.type_in(general::EDIT, "500");
    assert!(!rig.enabled("apply"));
    assert!(rig.note(general::NOTE).contains("1～200"));
    rig.type_in(general::EDIT, "64");
    rig.press("apply");
    assert_eq!(rig.config().undo_steps, Some(64));
    assert!(rig.text.contains("[edit]"), "{}", rig.text);
    assert_eq!(rig.items()[setting_index(Setting::UndoSteps)].1, "64");
    // 零也是合法的值（工具栏一离开就收）
    rig.select(setting_index(Setting::ToolbarDelay));
    rig.type_in(general::EDIT, "0");
    rig.press("apply");
    assert_eq!(rig.config().toolbar_delay, Some(0));
    // 开关：默认开着的拨掉
    rig.select(setting_index(Setting::SlideshowFullscreen));
    assert!(rig.tool.form.checked(general::EDIT), "默认是开着的");
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().slideshow_fullscreen, Some(false));
    assert!(!rig.config().slideshow_goes_fullscreen());
    // 恢复默认：这一行从文件里去掉
    rig.press("default");
    assert_eq!(rig.config().slideshow_fullscreen, None);
    assert!(rig.config().slideshow_goes_fullscreen());
}

#[test]
fn the_edit_group_and_the_new_numbers_are_found_by_searching() {
    let mut rig = Rig::new("");
    rig.search("撤销");
    let got: Vec<String> = rig.rows().into_iter().map(|(_, name)| name).collect();
    let want: Vec<String> = [Setting::UndoSteps, Setting::UndoMemory]
        .iter()
        .map(|s| s.label().to_string())
        .collect();
    assert!(
        want.iter().all(|w| got.contains(w)),
        "搜“撤销”应找到撤销的两项设置：{got:?}"
    );
    // 用设置的名字搜：英文名也认
    rig.search("corner_reach");
    let got: Vec<String> = rig.rows().into_iter().map(|(_, name)| name).collect();
    assert!(
        got.contains(&Setting::CornerReach.label().to_string()),
        "{got:?}"
    );
}

#[test]
fn the_edit_view_switches_start_on_are_found_by_searching_and_toggle_like_any_bool() {
    let mut rig = Rig::new("");
    for (setting, word) in [(Setting::EditDock, "钉在"), (Setting::EditStatus, "状态栏")] {
        rig.search(word);
        let got: Vec<String> = rig.rows().into_iter().map(|(_, name)| name).collect();
        assert!(
            got.contains(&setting.label().to_string()),
            "搜“{word}”应找到“{}”：{got:?}",
            setting.label()
        );
    }
    rig.search("");
    // 两个开关默认都开着；拨掉就写进 [edit]，恢复默认就从文件里去掉
    rig.select(setting_index(Setting::EditDock));
    assert!(rig.tool.form.checked(general::EDIT), "默认是开着的");
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().edit_dock, Some(false));
    assert!(rig.text.contains("dock_panels = false"), "{}", rig.text);
    rig.select(setting_index(Setting::EditStatus));
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().edit_status, Some(false));
    assert!(
        rig.config().problems.is_empty(),
        "{:?}",
        rig.config().problems
    );
    rig.press("default");
    assert_eq!(rig.config().edit_status, None);
    assert_eq!(rig.config().edit_dock, Some(false), "另一项不受影响");
}

#[test]
fn the_paste_path_switch_is_in_its_own_group_and_toggles_like_any_bool() {
    let mut rig = Rig::new("");
    assert_eq!(Setting::PastePath.group().zh(), "文件");
    rig.search("粘贴");
    let got: Vec<String> = rig.rows().into_iter().map(|(_, name)| name).collect();
    assert!(
        got.contains(&Setting::PastePath.label().to_string()),
        "搜“粘贴”应找到“{}”：{got:?}",
        Setting::PastePath.label()
    );
    rig.search("");
    // 默认开着；拨掉就写进 [files]，恢复默认就从文件里去掉
    rig.select(setting_index(Setting::PastePath));
    assert!(rig.tool.form.checked(general::EDIT), "默认是开着的");
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().paste_path, Some(false));
    assert!(rig.text.contains("[files]") && rig.text.contains("paste_path = false"));
    assert!(
        rig.config().problems.is_empty(),
        "{:?}",
        rig.config().problems
    );
    rig.press("default");
    assert_eq!(rig.config().paste_path, None);
}

#[test]
fn restoring_the_default_drops_the_setting_and_is_unavailable_when_already_default() {
    let mut rig = Rig::new("[view]\nbackground = \"#123456\"\n");
    rig.select(setting_index(Setting::Background));
    assert!(rig.enabled("default"));
    rig.press("default");
    assert_eq!(rig.config().background, None);
    assert!(!rig.enabled("default"), "已经是默认了");
    assert_eq!(rig.note(general::NOTE), "画布底色已恢复默认");
}

#[test]
fn changing_a_setting_keeps_the_comments_the_user_wrote() {
    let template = keymap::template();
    let mut rig = Rig::new(&template);
    assert!(!rig.config().single_instance);
    rig.select(setting_index(Setting::SingleInstance));
    rig.toggle(general::EDIT, true);
    assert!(rig.config().single_instance);
    let lost: Vec<&str> = template
        .lines()
        .filter(|l| l.starts_with("# ") && !l.contains("single_instance"))
        .filter(|l| !rig.text.contains(*l))
        .collect();
    assert!(lost.is_empty(), "说明与示例行都还在，可是丢了 {lost:?}");
}

#[test]
fn the_default_is_shown_until_there_is_something_else_to_say() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Background));
    let default = value_text(&Setting::Background.default_value());
    assert_eq!(rig.note(general::NOTE), format!("默认值：{default}"));
}

// ───────────── 快捷键 ─────────────

#[test]
fn the_keys_page_lists_each_command_with_its_keys() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    let items = rig.items();
    assert_eq!(items.len(), FIXED.len());
    let next = &items[command_index(Action::Next)];
    assert_eq!(next.0, name_of(Action::Next));
    // 右边放得下的几个（全部的在下面的说明里）
    for key in ["→", "PgDn"] {
        assert!(next.1.contains(key), "{key} 在 {:?} 里", next.1);
    }
    assert_eq!(rig.selected(), 0, "一进来选的是第一个命令");
    assert!(rig.note(keys::NOTE).is_empty());
}

#[test]
fn a_commands_keys_are_told_apart_by_two_spaces_so_a_comma_key_stays_readable() {
    // 设置窗口默认绑在 Mod+, 上；再给它加一个 F9：逗号这个键和分隔符不能混在一起
    let mut rig = Rig::new("[keys]\n\"F9\" = \"settings\"\n");
    rig.page(Page::Keys);
    let hint = rig.items()[command_index(Action::Settings)].1.clone();
    let parts: Vec<&str> = hint.split("  ").collect();
    assert_eq!(parts.len(), 2, "{hint:?}");
    assert!(parts.contains(&"F9"), "{hint:?}");
    assert!(
        parts.iter().any(|p| p.len() > 1 && p.ends_with(',')),
        "{hint:?}"
    );
}

#[test]
fn the_keys_page_names_a_command_the_short_way_and_writes_its_keys_in_plain_words() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    let items = rig.items();
    // 一整句说明收成了名字，同命令面板里的叫法
    let folder = &items[command_index(Action::PrevFolder)];
    assert_eq!(folder.0, name_of(Action::PrevFolder));
    assert!(folder.0.chars().count() <= 14, "{}", folder.0);
    // 鼠标与滚轮在前，写成人话
    let zoom = &items[command_index(Action::ZoomIn)];
    assert!(zoom.1.starts_with("滚轮向上"), "{}", zoom.1);
    assert!(
        items[command_index(Action::Fit)].1.contains("中键"),
        "{}",
        items[command_index(Action::Fit)].1
    );
    // 配置里的写法一处也不露出来
    for (name, hint) in &items {
        assert!(
            !hint.contains("wheel:") && !hint.contains("mouse:"),
            "{name}：{hint}"
        );
    }
}

#[test]
fn the_hint_beside_a_command_keeps_what_fits_and_ends_with_an_ellipsis() {
    let few: Vec<String> = ["滚轮向上", "+"].map(String::from).to_vec();
    assert_eq!(keys_hint(&few), "滚轮向上  +");
    assert_eq!(keys_hint(&[]), "");
    let many: Vec<String> = (1..=12).map(|n| format!("Alt+{n}")).collect();
    let hint = keys_hint(&many);
    assert!(hint.starts_with("Alt+1  Alt+2  Alt+3"), "{hint}");
    assert!(hint.ends_with("  …"), "{hint}");
    assert!(!hint.contains("Alt+12"), "{hint}");
    assert!(text_width(&hint, 100) <= HINT_BUDGET + 300, "{hint}");
    // 第一个再长也留着，不能一个都不剩
    let long = vec!["Ctrl+Alt+Shift+Win+PageDown".repeat(3)];
    assert_eq!(keys_hint(&long), long[0]);
}

#[test]
fn the_detail_of_a_command_lists_every_key_then_what_it_does_then_the_config_words() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.select(command_index(Action::ZoomIn));
    let now = rig.text_of(keys::NOW);
    let lines: Vec<&str> = now.lines().collect();
    assert_eq!(lines.len(), NOW_LINES, "{now:?}");
    // 全部的按键：不带修饰键的在前，其中鼠标在前；Mod 的变体（Ctrl，macOS 上是 Cmd）排在后面
    let mod_key = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    assert!(lines[0].starts_with("按键：滚轮向上、+、=、"), "{now}");
    assert!(
        lines[0].contains(&format!("、{mod_key}+滚轮向上、")),
        "{now}"
    );
    // 命令名与配置里的写法只在最后一行（高级）
    let last = lines[NOW_LINES - 1];
    assert!(
        last.starts_with("高级：命令名 zoom-in；配置文件里写作 "),
        "{last}"
    );
    assert!(last.contains("wheel:"), "{last}");
    assert!(
        !lines[..NOW_LINES - 1]
            .iter()
            .any(|l| l.contains("wheel:") || l.contains("zoom-in")),
        "{now}"
    );
    // “放大”本身就是它的说明，不重复；有话可说的命令，说明写在按键与高级之间
    assert_eq!(lines[1].trim(), "", "{now:?}");
    rig.select(command_index(Action::PrevFolder));
    let now = rig.text_of(keys::NOW);
    let lines: Vec<&str> = now.lines().collect();
    assert_eq!(lines.len(), NOW_LINES, "{now:?}");
    // 开头与名称重复的“上一个文件夹：”不再念一遍
    assert!(lines[1].starts_with("跳到同级"), "{now}");
    assert!(lines[NOW_LINES - 1].starts_with("高级：命令名 prev-folder"));
    // 列表右边放不下的，说明里全有（“下一个”有四个按键，“Space”是最后一个）
    rig.select(command_index(Action::Next));
    let now = rig.text_of(keys::NOW);
    assert!(
        now.starts_with("按键：") && now.lines().next().unwrap().contains("Space"),
        "{now}"
    );
}

#[test]
fn a_command_without_keys_says_so_and_its_advanced_line_has_no_config_words() {
    let mut rig = Rig::new("[keys]\n\"M\" = \"\"\n");
    rig.page(Page::Keys);
    rig.select(command_index(Action::Mosaic));
    let now = rig.text_of(keys::NOW);
    let lines: Vec<&str> = now.lines().collect();
    assert_eq!(lines.len(), NOW_LINES, "{now:?}");
    assert_eq!(lines[0], "这个命令还没有按键");
    assert_eq!(lines[NOW_LINES - 1], "高级：命令名 mosaic");
    // 绑上一个就变了
    rig.type_in(keys::TRIGGER, "mouse:middle");
    rig.press("bind");
    let now = rig.text_of(keys::NOW);
    assert!(now.starts_with("按键：中键"), "{now}");
    assert!(
        now.lines()
            .last()
            .unwrap()
            .ends_with("配置文件里写作 mouse:middle"),
        "{now}"
    );
}

#[test]
fn a_command_with_a_great_many_keys_is_cut_to_two_lines_with_an_ellipsis() {
    let spec: String = (1..=12)
        .map(|n| format!("\"Ctrl+Shift+F{n}\" = \"blur\"\n"))
        .collect();
    let mut rig = Rig::new(&format!("[keys]\n{spec}"));
    rig.page(Page::Keys);
    rig.select(command_index(Action::Blur));
    let now = rig.text_of(keys::NOW);
    let lines: Vec<&str> = now.lines().collect();
    assert_eq!(lines.len(), NOW_LINES, "{now:?}");
    assert!(lines[0].starts_with("按键：B、Ctrl+Shift+F1、"), "{now}");
    assert!(lines[1].ends_with('…'), "{now}");
    assert!(
        lines[NOW_LINES - 1].starts_with("高级：命令名 blur"),
        "{now}"
    );
}

#[test]
fn the_keys_page_finds_a_command_by_what_its_keys_are_called_in_plain_words() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.search("滚轮");
    let found: Vec<String> = rig
        .rows()
        .into_iter()
        .filter(|(heading, _)| !heading)
        .map(|(_, name)| name)
        .collect();
    for action in [Action::ZoomIn, Action::ZoomOut] {
        assert!(found.contains(&name_of(action)), "{found:?}");
    }
    // 命令的短名也认（“上一个文件夹”是短名，说明里没有这几个字连着）
    rig.search("上一个文件夹");
    assert!(rig
        .rows()
        .iter()
        .any(|(heading, name)| !heading && *name == name_of(Action::PrevFolder)));
}

#[test]
fn the_keys_detail_reads_in_english() {
    with_lang(Lang::En, || {
        let mut rig = Rig::new("[keys]\n\"M\" = \"\"\n");
        rig.page(Page::Keys);
        rig.select(command_index(Action::ZoomIn));
        let now = rig.text_of(keys::NOW);
        assert!(now.starts_with("Keys: Wheel up, +, =, "), "{now}");
        assert!(
            now.lines()
                .last()
                .unwrap()
                .starts_with("Advanced: command name zoom-in; config file: wheel:up  +  = "),
            "{now}"
        );
        assert!(!has_cjk(&now), "{now}");
        rig.select(command_index(Action::Mosaic));
        let now = rig.text_of(keys::NOW);
        assert!(now.starts_with("This command has no keys yet"), "{now}");
        assert!(!has_cjk(&now), "{now}");
        // 列表里也是：叫法、按键都是英文
        for (name, hint) in rig.items() {
            assert!(!has_cjk(&name) && !has_cjk(&hint), "{name}：{hint}");
        }
    });
}

#[test]
fn binding_a_key_writes_it_and_says_who_had_it() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.select(command_index(Action::Blur));
    rig.type_in(keys::TRIGGER, "Right");
    assert!(rig.enabled("bind"));
    rig.press("bind");
    assert_eq!(rig.command_of("Right"), "blur");
    assert_eq!(
        rig.note(keys::NOTE),
        format!(
            "Right 原来是“{}”，现在改成“{}”",
            name_of(Action::Next),
            name_of(Action::Blur)
        )
    );
    // 用完了：框清空，列表里这个命令多了一个键，原来的命令少了一个
    assert_eq!(rig.tool.form.input(keys::TRIGGER), "");
    assert!(rig.items()[command_index(Action::Blur)].1.contains("→"));
    assert!(!rig.items()[command_index(Action::Next)].1.contains("→"));
}

#[test]
fn binding_a_key_nobody_had_just_says_so() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.select(command_index(Action::Blur));
    rig.type_in(keys::TRIGGER, "Ctrl+K");
    rig.press("bind");
    assert_eq!(rig.command_of("Ctrl+K"), "blur");
    assert_eq!(
        rig.note(keys::NOTE),
        format!("Ctrl+K 现在是“{}”", name_of(Action::Blur))
    );
}

#[test]
fn a_trigger_that_cannot_be_read_explains_itself_and_cannot_be_bound() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.type_in(keys::TRIGGER, "Ctrl+Banana");
    assert!(!rig.enabled("bind"));
    assert!(!rig.enabled("unbind"));
    assert!(rig.note(keys::NOTE).contains("Banana"));
    // 拖动只能配 move-window、pan、zoom-region 或 none，配不了普通命令；但可以解除
    rig.type_in(keys::TRIGGER, "mouse:left-drag");
    assert!(!rig.enabled("bind"));
    assert!(rig.enabled("unbind"));
    // 空着：没有东西可绑
    rig.type_in(keys::TRIGGER, "");
    assert!(!rig.enabled("bind"));
    assert_eq!(rig.text, "", "什么都没写");
}

#[test]
fn unbinding_a_default_key_writes_a_cancel_and_a_users_own_key_is_just_removed() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    // 默认里就有的：写一条取消
    rig.select(command_index(Action::Next));
    rig.type_in(keys::TRIGGER, "Right");
    rig.press("unbind");
    assert_eq!(rig.command_of("Right"), "");
    assert_eq!(rig.command_of("PageDown"), "next", "别的键不受影响");
    assert_eq!(rig.note(keys::NOTE), "Right 已解除");
    // 自己加的：去掉那一行就行，不留一条多余的“取消”
    rig.select(command_index(Action::Blur));
    rig.type_in(keys::TRIGGER, "Ctrl+K");
    rig.press("bind");
    assert_eq!(rig.command_of("Ctrl+K"), "blur");
    rig.type_in(keys::TRIGGER, "Ctrl+K");
    rig.press("unbind");
    assert_eq!(rig.command_of("Ctrl+K"), "");
    let left = rig
        .config()
        .keys
        .iter()
        .filter(|b| b.trigger.eq_ignore_ascii_case("ctrl+k"))
        .count();
    assert_eq!(left, 0, "文件是 {:?}", rig.text);
}

#[test]
fn unbinding_with_an_empty_box_clears_every_key_of_the_command() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.select(command_index(Action::Prev));
    assert!(rig.enabled("unbind"));
    rig.press("unbind");
    for spec in ["Left", "PageUp", "Backspace", "mouse:back"] {
        assert_eq!(rig.command_of(spec), "", "{spec} 解除了");
    }
    // 没有键可解除了
    assert!(!rig.enabled("unbind"));
    assert_eq!(rig.items()[command_index(Action::Prev)].1, "");
    assert_eq!(
        rig.note(keys::NOTE),
        format!("“{}”的按键已全部清掉", name_of(Action::Prev))
    );
    assert!(rig.text_of(keys::NOW).contains("没有按键"));
}

#[test]
fn resetting_a_command_brings_back_its_defaults_and_drops_what_was_added() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.select(command_index(Action::Prev));
    rig.press("unbind");
    rig.type_in(keys::TRIGGER, "Ctrl+K");
    rig.press("bind");
    assert_eq!(rig.command_of("Left"), "");
    assert_eq!(rig.command_of("Ctrl+K"), "prev");
    rig.press("reset");
    assert_eq!(rig.command_of("Left"), "prev");
    assert_eq!(rig.command_of("mouse:back"), "prev");
    assert_eq!(rig.command_of("Ctrl+K"), "");
    assert_eq!(
        rig.keymap().triggers_of(Action::Prev),
        Keymap::defaults().triggers_of(Action::Prev)
    );
}

#[test]
fn resetting_a_command_also_gives_back_a_key_another_command_took() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.select(command_index(Action::Blur));
    rig.type_in(keys::TRIGGER, "Right");
    rig.press("bind");
    assert_eq!(rig.command_of("Right"), "blur");
    // 恢复“下一张”的默认：Right 还给它
    rig.select(command_index(Action::Next));
    rig.press("reset");
    assert_eq!(rig.command_of("Right"), "next");
}

#[test]
fn a_tools_own_key_is_changed_on_the_tools_page_not_here() {
    let mut rig = Rig::new("[[tool]]\nname = \"画图\"\nrun = \"mspaint\"\nkey = \"Ctrl+E\"\n");
    rig.page(Page::Keys);
    rig.type_in(keys::TRIGGER, "Ctrl+E");
    rig.press("unbind");
    assert!(rig.note(keys::NOTE).contains("外部工具"));
    assert_eq!(rig.command_of("Ctrl+E"), "tool1");
}

#[test]
fn unbinding_a_key_nothing_uses_says_so() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.type_in(keys::TRIGGER, "Ctrl+Shift+F9");
    rig.press("unbind");
    assert!(rig.note(keys::NOTE).contains("没有绑定任何命令"));
}

// ───────────── 录入按键 ─────────────

#[test]
fn capturing_fills_the_trigger_box_with_the_pressed_key() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.press("capture");
    assert!(rig.tool.capturing());
    assert!(rig.note(keys::NOTE).contains("请按下"));
    // 只按着修饰键：接着等
    rig.capture(Key::Named(NamedKey::Control), Mods::NONE);
    assert!(rig.tool.capturing());
    rig.capture(character("k"), CTRL);
    assert!(!rig.tool.capturing());
    assert_eq!(rig.tool.form.input(keys::TRIGGER), "Ctrl+k");
    assert!(rig.enabled("bind"), "录进来的按键可以直接绑定");
    assert!(!rig.note(keys::NOTE).contains("请按下"));
    // 录进来的写法绑得上
    rig.press("bind");
    assert_eq!(rig.command_of("Ctrl+K"), FIXED[0].name());
}

#[test]
fn escape_gives_up_capturing_and_an_unwritable_key_is_refused() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.press("capture");
    rig.capture(Key::Named(NamedKey::Escape), Mods::NONE);
    assert!(!rig.tool.capturing());
    assert_eq!(rig.tool.form.input(keys::TRIGGER), "");
    assert_eq!(rig.note(keys::NOTE), "已取消录入");
    // 配置里写不出来的键（比如音量键）不收
    rig.press("capture");
    rig.capture(Key::Named(NamedKey::AudioVolumeUp), Mods::NONE);
    assert!(!rig.tool.capturing());
    assert_eq!(rig.tool.form.input(keys::TRIGGER), "");
    assert!(rig.note(keys::NOTE).contains("不能录入"));
    // 输入法的死键之类认不出来
    rig.press("capture");
    rig.capture(Key::Dead(Some('^')), Mods::NONE);
    assert!(!rig.tool.capturing());
    assert!(rig.note(keys::NOTE).contains("认不出"));
}

#[test]
fn capturing_works_for_a_tools_key_too() {
    let mut rig = Rig::new("");
    rig.page(Page::Tools);
    rig.press("capture");
    rig.capture(Key::Named(NamedKey::F9), Mods::NONE);
    assert_eq!(rig.tool.form.input(tools::KEY), "F9");
}

#[test]
fn a_key_press_is_left_alone_when_nothing_is_being_captured() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.capture(character("k"), CTRL);
    assert_eq!(rig.tool.form.input(keys::TRIGGER), "");
}

#[test]
fn changing_the_page_or_the_selection_gives_up_capturing() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.press("capture");
    rig.select(3);
    assert!(!rig.tool.capturing());
    rig.press("capture");
    rig.page(Page::Tools);
    assert!(!rig.tool.capturing());
}

// ───────────── 外部工具 ─────────────

const ONE_TOOL: &str = "[[tool]]\nname = \"画图\"\nrun = 'mspaint.exe \"%f\"'\n";

#[test]
fn the_tools_page_lists_the_tools_and_a_new_slot() {
    let mut rig = Rig::new(ONE_TOOL);
    rig.page(Page::Tools);
    let items = rig.items();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0],
        ("1. 画图".to_string(), "mspaint.exe \"%f\"".to_string())
    );
    assert_eq!(items[1].0, "＋ 新建外部工具");
    // 选中第一个：三个框里是它的内容
    assert_eq!(rig.tool.form.input(tools::NAME), "画图");
    assert_eq!(rig.tool.form.input(tools::RUN), "mspaint.exe \"%f\"");
    assert_eq!(rig.tool.form.input(tools::KEY), "");
    assert!(!rig.enabled("save"), "没改就没什么可存的");
    assert!(rig.enabled("delete"));
}

#[test]
fn choosing_another_tool_fills_the_boxes_with_it() {
    let text = format!("{ONE_TOOL}\n[[tool]]\nname = \"算\"\nrun = \"calc\"\nkey = \"F9\"\n");
    let mut rig = Rig::new(&text);
    rig.page(Page::Tools);
    rig.select(1);
    assert_eq!(rig.tool.form.input(tools::NAME), "算");
    assert_eq!(rig.tool.form.input(tools::RUN), "calc");
    assert_eq!(rig.tool.form.input(tools::KEY), "F9");
    // 选到最后的“新建”：框都是空的，也没有可删的
    rig.select(2);
    assert_eq!(rig.tool.form.input(tools::NAME), "");
    assert_eq!(rig.tool.form.input(tools::RUN), "");
    assert_eq!(rig.tool.form.input(tools::KEY), "");
    assert!(!rig.enabled("delete"));
    assert!(!rig.enabled("save"));
}

#[test]
fn a_new_tool_needs_a_name_and_a_command_line() {
    let mut rig = Rig::new("");
    rig.page(Page::Tools);
    assert_eq!(rig.items().len(), 1, "只有“新建”");
    assert!(!rig.enabled("save"));
    assert!(!rig.enabled("delete"), "新建那一项没有可删的");
    rig.type_in(tools::NAME, "记事本");
    assert!(!rig.enabled("save"), "还缺命令行");
    rig.type_in(tools::RUN, "notepad.exe");
    assert!(rig.enabled("save"));
    rig.press("save");
    let config = rig.config();
    assert_eq!(config.tools.len(), 1);
    assert_eq!(config.tools[0].name, "记事本");
    assert_eq!(config.tools[0].run, "notepad.exe");
    assert_eq!(config.tools[0].key, None);
    // 列表里多了它，面板还选在它身上，后面又有一个“新建”
    let items = rig.items();
    assert_eq!(items[0].0, "1. 记事本");
    assert_eq!(items[1].0, "＋ 新建外部工具");
    assert_eq!(rig.selected(), 0);
    assert_eq!(rig.note(tools::NOTE), "已保存“记事本”");
    assert!(!rig.enabled("save"), "存完了，没有未存的改动");
}

#[test]
fn a_new_tool_can_take_a_key_right_away() {
    let mut rig = Rig::new("");
    rig.page(Page::Tools);
    rig.type_in(tools::NAME, "记事本");
    rig.type_in(tools::RUN, "notepad.exe");
    rig.type_in(tools::KEY, "Ctrl+E");
    rig.press("save");
    assert_eq!(rig.config().tools[0].key.as_deref(), Some("Ctrl+E"));
    assert_eq!(rig.command_of("Ctrl+E"), "tool1");
}

#[test]
fn editing_a_tool_writes_only_the_fields_that_changed() {
    let mut rig = Rig::new(&format!("# 我的说明\n{ONE_TOOL}"));
    rig.page(Page::Tools);
    rig.type_in(tools::KEY, "Ctrl+Alt+E");
    assert!(rig.enabled("save"));
    rig.press("save");
    let config = rig.config();
    assert_eq!(config.tools[0].key.as_deref(), Some("Ctrl+Alt+E"));
    assert_eq!(config.tools[0].name, "画图");
    assert_eq!(config.tools[0].run, "mspaint.exe \"%f\"");
    assert!(rig.text.starts_with("# 我的说明\n"), "注释还在");
    assert_eq!(rig.command_of("Ctrl+Alt+E"), "tool1");
    // 清空快捷键：去掉它
    rig.type_in(tools::KEY, "");
    rig.press("save");
    assert_eq!(rig.config().tools[0].key, None);
    assert_eq!(rig.command_of("Ctrl+Alt+E"), "");
}

#[test]
fn a_bad_tool_key_is_pointed_out_while_typing() {
    let mut rig = Rig::new(ONE_TOOL);
    rig.page(Page::Tools);
    rig.type_in(tools::KEY, "Ctrl+Banana");
    assert!(!rig.enabled("save"));
    assert!(rig.note(tools::NOTE).contains("Banana"));
}

#[test]
fn deleting_a_tool_takes_two_clicks() {
    let text = format!("{ONE_TOOL}\n[[tool]]\nname = \"算\"\nrun = \"calc\"\n");
    let mut rig = Rig::new(&text);
    rig.page(Page::Tools);
    rig.press("delete");
    assert_eq!(rig.config().tools.len(), 2, "第一下只是问");
    assert!(rig.note(tools::NOTE).contains("再点一次"));
    // 中间动了别的：确认作废，要重新问
    rig.type_in(tools::NAME, "画图2");
    rig.press("delete");
    assert_eq!(rig.config().tools.len(), 2);
    assert!(rig.note(tools::NOTE).contains("再点一次"));
    // 鼠标挪一挪、滚轮滚一滚、没成字的按键：表单交来的都是“什么也没发生”，不算动了别的，确认还在
    for _ in 0..3 {
        rig.send(Event::None);
    }
    assert!(rig.note(tools::NOTE).contains("再点一次"));
    rig.press("delete");
    let config = rig.config();
    assert_eq!(config.tools.len(), 1, "第二下才删");
    assert_eq!(config.tools[0].name, "算");
    assert_eq!(rig.items()[0].0, "1. 算");
    assert_eq!(rig.tool.form.input(tools::NAME), "算");
}

#[test]
fn the_new_slot_is_gone_when_all_the_slots_are_taken() {
    let mut text = String::new();
    for i in 1..=MAX_TOOLS {
        text.push_str(&format!("[[tool]]\nname = \"t{i}\"\nrun = \"r{i}\"\n"));
    }
    let mut rig = Rig::new(&text);
    rig.page(Page::Tools);
    assert_eq!(rig.items().len(), MAX_TOOLS);
    assert!(rig.items().iter().all(|i| !i.0.contains("新建")));
}

// ───────────── 页、焦点、出错与外部改动 ─────────────

#[test]
fn switching_pages_rebuilds_the_body_and_keeps_the_focus_on_the_tree() {
    let mut rig = Rig::new("");
    assert_eq!(rig.state().node(), Node::Page(Page::General));
    assert_eq!(rig.tool.form.selected(NAV), 0);
    rig.page(Page::Keys);
    assert_eq!(rig.tool.form.focused(), Some(NAV));
    assert_eq!(rig.items().len(), FIXED.len());
    rig.page(Page::Tools);
    assert_eq!(rig.tool.form.focused(), Some(NAV));
    rig.page(Page::General);
    assert_eq!(rig.tool.form.focused(), Some(NAV));
    assert_eq!(rig.items().len(), Setting::ALL.len());
}

/// 键盘焦点落到某页按钮条里编号为 `id` 的按钮上（从条里第一个能停的按钮起，按 Tab 一路找过去）。
fn focus_button(rig: &mut Rig, row: usize, id: &'static str) {
    rig.tool.form.focus_on(row);
    for _ in 0..8 {
        if rig.tool.form.focused_button() == Some(id) {
            return;
        }
        let ev = rig.tool.form.key(FormKey::Tab, FormMods::default());
        rig.send(ev);
    }
    panic!(
        "焦点够不到按钮“{id}”：停在 {:?}",
        rig.tool.form.focused_button()
    );
}

#[test]
fn a_button_that_used_itself_up_hands_the_focus_to_the_list_not_the_search_box() {
    // 快捷键页：键盘落在“绑定”上，绑好之后框清空了，“绑定”停用；表单会把焦点送回最前面的搜索框，
    // 面板把它改送到列表上
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.type_in(keys::TRIGGER, "F10");
    focus_button(&mut rig, keys::BUTTONS, "bind");
    rig.press("bind");
    assert_eq!(rig.command_of("F10"), FIXED[0].name());
    assert!(!rig.enabled("bind"), "框空了，没东西可绑");
    assert_eq!(rig.tool.form.focused(), Some(keys::LIST));
}

#[test]
fn saving_or_deleting_a_tool_hands_the_focus_to_the_list_too() {
    let mut rig = Rig::new("");
    rig.page(Page::Tools);
    rig.type_in(tools::NAME, "画图");
    rig.type_in(tools::RUN, "mspaint.exe %f");
    focus_button(&mut rig, tools::BUTTONS, "save");
    rig.press("save");
    assert_eq!(rig.config().tools.len(), 1);
    assert!(!rig.enabled("save"), "存好了，没有改动可存");
    assert_eq!(rig.tool.form.focused(), Some(tools::LIST));

    // 删除要点两下；删掉之后选中的是“新建”，“删除”停用
    rig.select(0);
    focus_button(&mut rig, tools::BUTTONS, "delete");
    rig.press("delete");
    assert_eq!(
        rig.tool.form.focused_button(),
        Some("delete"),
        "只是问一句，按钮还在"
    );
    rig.press("delete");
    assert!(rig.config().tools.is_empty());
    assert!(!rig.enabled("delete"));
    assert_eq!(rig.tool.form.focused(), Some(tools::LIST));
}

#[test]
fn the_focus_stays_where_it_was_when_nothing_got_disabled() {
    // 常规页：焦点在输入框里按“应用”，输入框不会停用，焦点不动
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Background));
    rig.type_in(general::EDIT, "#123456");
    rig.tool.form.focus_on(general::EDIT);
    rig.press("apply");
    assert_eq!(rig.config().background, Some(0xFF12_3456));
    assert_eq!(rig.tool.form.focused(), Some(general::EDIT));

    // 快捷键页：焦点在“恢复默认”上，它一直可用，按完还在原处
    rig.page(Page::Keys);
    focus_button(&mut rig, keys::BUTTONS, "reset");
    rig.press("reset");
    assert_eq!(rig.tool.form.focused_button(), Some("reset"));
}

#[test]
fn the_tree_keeps_the_focus_when_the_file_changes_underneath_it() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    assert_eq!(rig.tool.form.focused(), Some(NAV));
    rig.text = "[keys]\n\"F10\" = \"prev\"\n".to_string();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    assert_eq!(rig.tool.form.focused(), Some(NAV), "不是按钮点出来的，不动");
}

#[test]
fn each_page_remembers_what_was_selected_in_it() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Background));
    rig.page(Page::Keys);
    rig.select(command_index(Action::Blur));
    rig.page(Page::General);
    assert_eq!(rig.selected(), setting_index(Setting::Background));
    rig.page(Page::Keys);
    assert_eq!(rig.selected(), command_index(Action::Blur));
}

#[test]
fn choosing_another_command_leaves_the_scrolled_list_where_it_is() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    let far = FIXED.len() - 1;
    rig.select(far);
    let top = rig.list().top();
    assert!(top > 0, "选了最后一个，列表滚下去了");
    // 换选中的项不重建列表（那样它会从头再露出来，滚动位置就变了）
    rig.select(far - 1);
    assert_eq!(rig.list().top(), top);
    assert_eq!(rig.selected(), far - 1);
    let now = rig.text_of(keys::NOW);
    assert!(now.contains(FIXED[far - 1].name()), "{now}");
}

#[test]
fn a_failed_write_says_why_and_keeps_what_was_typed() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Background));
    rig.type_in(general::EDIT, "#ff8800");
    let config = rig.config();
    rig.tool.settings_synced(
        &config,
        Some(Err("写不了 config.toml：拒绝访问".to_string())),
    );
    assert!(rig.note(general::NOTE).starts_with("没有保存：写不了"));
    assert_eq!(rig.tool.form.input(general::EDIT), "#ff8800");
}

#[test]
fn a_change_made_to_the_file_from_outside_refreshes_the_panel() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Background));
    rig.text = "[view]\nbackground = \"#abcdef\"\n".to_string();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    assert_eq!(rig.items()[setting_index(Setting::Background)].1, "#abcdef");
    assert_eq!(rig.tool.form.input(general::EDIT), "#abcdef");
    assert_eq!(
        rig.selected(),
        setting_index(Setting::Background),
        "选中的还是它"
    );
}

#[test]
fn an_outside_change_refreshes_the_keys_page_too() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.text = "[keys]\n\"Ctrl+K\" = \"blur\"\n".to_string();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    // 列表里写的是给人看的写法（字母键大写，同菜单里的），不是配置里的 `Ctrl+k`
    assert!(rig.items()[command_index(Action::Blur)]
        .1
        .contains("Ctrl+K"));
}

#[test]
fn an_outside_change_refreshes_the_tools_page_too() {
    let mut rig = Rig::new(ONE_TOOL);
    rig.page(Page::Tools);
    rig.text = "[[tool]]\nname = \"改了\"\nrun = \"x\"\n".to_string();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    assert_eq!(rig.items()[0].0, "1. 改了");
    assert_eq!(rig.tool.form.input(tools::NAME), "改了");
}

#[test]
fn the_tool_selection_stays_inside_the_list_when_tools_disappear_from_the_file() {
    let text = format!("{ONE_TOOL}\n[[tool]]\nname = \"算\"\nrun = \"calc\"\n");
    let mut rig = Rig::new(&text);
    rig.page(Page::Tools);
    rig.select(1);
    assert_eq!(rig.tool.form.input(tools::NAME), "算");
    // 文件在外面被清空：只剩“新建”这一项
    rig.text = String::new();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    assert_eq!(rig.items().len(), 1);
    assert_eq!(rig.selected(), 0);
    assert_eq!(rig.tool.form.input(tools::NAME), "");
}

#[test]
fn close_and_escape_close_the_panel() {
    let mut rig = Rig::new("");
    rig.press("close");
    assert!(rig.closed);
    let mut rig = Rig::new("");
    let ev = rig.tool.form.key(FormKey::Escape, FormMods::default());
    rig.send(ev);
    assert!(rig.closed, "Esc 触发取消按钮，也就是“关闭”");
}

#[test]
fn the_window_cannot_be_narrower_than_an_ordinary_panel() {
    let mut wide = open(&Config::default(), Landing::General).form;
    wide.layout(1200, 900, 14);
    let mut plain = Form::new("普通", vec![Field::text("")]);
    plain.layout(1200, 900, 14);
    // 名字与右边的值要并排放得下：最小宽度比普通面板宽
    assert!(wide.min_window().0 > plain.min_window().0);
}

#[test]
fn every_page_keeps_its_groups_apart_with_rules_and_ends_with_the_buttons() {
    for page in [Page::General, Page::Keys, Page::Tools] {
        let mut rig = Rig::new("");
        rig.page(page);
        let form = &rig.tool.form;
        let fields: Vec<&Field> = (0..).map_while(|i| form.field(i)).collect();
        assert!(
            matches!(fields[SEARCH], Field::Input(_)) && form.slot_of(SEARCH) == Slot::Top,
            "{page:?}：最上面通栏的是搜索框"
        );
        assert!(
            matches!(fields[NAV], Field::List(_)) && form.slot_of(NAV) == Slot::Side,
            "{page:?}：左边是导航树"
        );
        assert!(
            matches!(fields[page.list()], Field::List(_))
                && form.slot_of(page.list()) == Slot::Body,
            "{page:?}：正文里的列表在 {} 号字段",
            page.list()
        );
        assert!(
            matches!(fields.last(), Some(Field::Buttons(_))),
            "{page:?}：最后一行是按钮"
        );
        assert!(
            matches!(fields[fields.len() - 2], Field::Rule),
            "{page:?}：按钮上面要有一条分隔线"
        );
        let n = fields.len();
        assert!(
            form.slot_of(n - 1) == Slot::Foot && form.slot_of(n - 2) == Slot::Foot,
            "{page:?}：分隔线与按钮在窗口底部的按钮条里"
        );
        assert_eq!(
            form.slot_of(n - 3),
            Slot::Body,
            "{page:?}：别的字段在正文里"
        );
        // 列表带着说明（挑一项）、编辑区（改这一项）、按钮：三块之间隔着两条线；
        // 外部工具页的列表下面直接是输入框，没有说明可隔，列表自己的框就是边界，只剩按钮上面那一条
        let rules = fields.iter().filter(|f| matches!(f, Field::Rule)).count();
        let want = if page == Page::Tools { 1 } else { 2 };
        assert_eq!(rules, want, "{page:?}：分隔线的数量");
        // 分隔线不抢焦点：整页 Tab 一圈，停靠点上没有一个落在分隔线上
        let inert: Vec<bool> = fields
            .iter()
            .map(|f| matches!(f, Field::Rule | Field::Gap))
            .collect();
        for _ in 0..inert.len() * 2 {
            rig.tool.form.key(FormKey::Tab, FormMods::default());
            let at = rig.tool.form.focused().expect("Tab 之后总有焦点");
            assert!(!inert[at], "{page:?}：焦点落在了第 {at} 行的分隔线或空隙上");
        }
    }
}

// ───────────── 分组 ─────────────

/// 按 `Setting::ALL` 的排法，常规页该有的组名（相邻同组的合成一个）。
fn group_titles() -> Vec<&'static str> {
    let mut titles: Vec<&'static str> = Vec::new();
    for setting in Setting::ALL.iter().filter(|s| s.on_general_page()) {
        let title = setting.group().tr();
        if titles.last() != Some(&title) {
            titles.push(title);
        }
    }
    titles
}

#[test]
fn the_general_page_groups_the_settings_under_headings() {
    let rig = Rig::new("");
    assert_eq!(rig.headings(), group_titles());
    let mut group = String::new();
    let mut listed = 0;
    for (heading, name) in rig.rows() {
        if heading {
            group = name;
            continue;
        }
        let setting = Setting::ALL
            .iter()
            .find(|s| s.label() == name)
            .unwrap_or_else(|| panic!("{name} 不是任何一项设置"));
        assert_eq!(setting.group().tr(), group, "{name} 列在了别的组下面");
        listed += 1;
    }
    assert_eq!(
        listed,
        Setting::ALL.iter().filter(|s| s.on_general_page()).count()
    );
    // 同一组的设置在 `Setting::ALL` 里是连着的，否则同一个标题会出现两次
    let mut titles = group_titles();
    titles.sort_unstable();
    titles.dedup();
    assert_eq!(titles.len(), group_titles().len());
}

#[test]
fn the_keys_page_is_layered_by_use_and_lists_every_command_once() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    let mut want: Vec<(bool, String)> = Vec::new();
    for (title, actions) in GROUPS {
        want.push((true, (*title).to_string()));
        want.extend(actions.iter().map(|a| (false, name_of(*a))));
    }
    assert_eq!(rig.rows(), want);
    let entries = rig.rows().iter().filter(|(heading, _)| !heading).count();
    assert_eq!(entries, FIXED.len());
}

#[test]
fn the_keyboard_skips_the_headings_in_the_list() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.tool.form.focus_on(keys::LIST);
    // 一路按下去：每次都落在命令上，把每个命令都走一遍；到底了不再动
    let mut seen = vec![rig.selected()];
    for _ in 0..FIXED.len() + 5 {
        let ev = rig.tool.form.key(FormKey::Down, FormMods::default());
        rig.send(ev);
        let row = rig.tool.form.selected(keys::LIST);
        assert!(
            !rig.list().items[row].heading,
            "第 {row} 行是标题，不该选中"
        );
        if seen.last() != Some(&rig.selected()) {
            seen.push(rig.selected());
        }
    }
    assert_eq!(seen.len(), FIXED.len(), "每个命令都走到了");
    // 面板里的顺序是分组的顺序，不是 FIXED 的顺序
    let want: Vec<usize> = GROUPS
        .iter()
        .flat_map(|(_, actions)| actions.iter().map(|a| command_index(*a)))
        .collect();
    assert_eq!(seen, want);
    // Home 回到第一个命令（不是第一行的标题）
    let ev = rig.tool.form.key(FormKey::Home, FormMods::default());
    rig.send(ev);
    assert_eq!(rig.selected(), want[0]);
    assert!(!rig.list().items[rig.tool.form.selected(keys::LIST)].heading);
}

// ───────────── 搜索 ─────────────

#[test]
fn searching_the_keys_page_keeps_only_the_matches_and_drops_the_empty_groups() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.search("zoom");
    assert_eq!(
        rig.rows(),
        vec![
            (true, "缩放与视图".to_string()),
            (false, name_of(Action::ZoomIn)),
            (false, name_of(Action::ZoomOut)),
        ]
    );
    // 不分大小写，前后的空格不算
    rig.search("  ZOOM ");
    assert_eq!(rig.rows().len(), 3);
    // 清掉搜索，整张表回来
    rig.search("");
    assert_eq!(rig.headings().len(), GROUPS.len());
}

#[test]
fn a_search_looks_in_the_description_the_command_name_the_group_and_the_keys() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    let names = |rig: &Rig| -> Vec<String> {
        rig.rows()
            .into_iter()
            .filter(|(heading, _)| !heading)
            .map(|(_, name)| name)
            .collect()
    };
    // 说明里的字
    rig.search("模糊");
    assert!(names(&rig).contains(&name_of(Action::Blur)));
    // 命令的名字
    rig.search("frame-next");
    assert_eq!(names(&rig), [name_of(Action::FrameNext)]);
    // 组名：整组都在
    rig.search("滤镜与调色");
    let group = GROUPS
        .iter()
        .find(|(t, _)| t.tr() == "滤镜与调色")
        .unwrap()
        .1;
    assert_eq!(names(&rig).len(), group.len());
    // 现在绑的按键
    rig.search("PageDown");
    assert!(names(&rig).contains(&name_of(Action::Next)));
    assert!(!names(&rig).contains(&name_of(Action::Prev)));
    // 新绑上的按键立刻能搜到
    rig.search("");
    rig.select(command_index(Action::Blur));
    rig.type_in(keys::TRIGGER, "Ctrl+F9");
    rig.press("bind");
    rig.search("ctrl+f9");
    assert_eq!(names(&rig), [name_of(Action::Blur)]);
}

#[test]
fn every_word_of_a_search_has_to_match() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.search("缩放 放大");
    let names: Vec<String> = rig
        .rows()
        .into_iter()
        .filter(|(heading, _)| !heading)
        .map(|(_, name)| name)
        .collect();
    assert_eq!(names, [name_of(Action::ZoomIn)]);
}

#[test]
fn the_selection_follows_the_search_when_the_selected_command_is_filtered_out() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    assert_eq!(rig.selected(), 0);
    rig.search("blur");
    assert_eq!(rig.selected(), command_index(Action::Blur));
    assert!(rig.text_of(keys::NOW).contains("blur"));
    // 清掉搜索：选中的仍是它，不跳回去
    rig.search("");
    assert_eq!(rig.selected(), command_index(Action::Blur));
    // 选中的还在结果里，就不换
    rig.search("模糊");
    assert_eq!(rig.selected(), command_index(Action::Blur));
}

#[test]
fn a_search_that_finds_nothing_says_so_and_switches_off_what_would_edit() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.type_in(keys::TRIGGER, "Ctrl+K");
    assert!(rig.enabled("bind"));
    rig.search("zzz不存在");
    assert_eq!(rig.rows(), [(true, "没有匹配的命令".to_string())]);
    for id in ["bind", "unbind", "capture", "reset"] {
        assert!(!rig.enabled(id), "没有命令可改，“{id}”该停用");
    }
    assert!(!rig.tool.form.field_enabled(keys::TRIGGER));
    assert!(rig.enabled("close"));
    assert!(rig.note(keys::NOTE).contains("换个词再搜"));
    // 选中项的说明清空了，但还占着四行
    let now = rig.text_of(keys::NOW);
    assert!(
        now.trim().is_empty() && now.lines().count() == NOW_LINES,
        "{now:?}"
    );
    // 硬点也不会写
    rig.press("bind");
    assert_eq!(rig.text, "");
    // 清掉搜索，一切恢复
    rig.search("");
    assert!(rig.enabled("bind"), "框里的按键还在");
    assert!(rig.enabled("capture") && rig.enabled("reset"));
    assert!(rig.tool.form.field_enabled(keys::TRIGGER));
    assert!(rig.text_of(keys::NOW).contains("命令"), "说明回来了");

    // 常规页一样（挑一项带“应用”按钮的）
    rig.page(Page::General);
    rig.select(setting_index(Setting::ZoomStep));
    rig.search("zzz不存在");
    assert_eq!(rig.rows(), [(true, "没有匹配的设置".to_string())]);
    assert!(!rig.enabled("default") && !rig.enabled("apply"));
    assert!(!rig.tool.form.field_enabled(general::EDIT));
    assert!(rig.note(general::NOTE).contains("换个词再搜"));
    let about = rig.text_of(general::ABOUT);
    assert!(
        about.trim().is_empty() && about.lines().count() == 2,
        "{about:?}"
    );
    rig.search("");
    assert!(rig.tool.form.field_enabled(general::EDIT));
    assert!(rig.text_of(general::ABOUT).contains("滚轮"), "说明回来了");
}

#[test]
fn searching_the_general_page_moves_the_editor_to_the_first_match() {
    let mut rig = Rig::new("");
    rig.search("字号");
    assert_eq!(
        rig.rows(),
        vec![
            (true, Setting::FontSize.group().to_string()),
            (false, Setting::FontSize.label().to_string()),
        ]
    );
    assert_eq!(rig.selected(), setting_index(Setting::FontSize));
    assert_eq!(rig.tool.form.input(general::EDIT), "14");
    assert!(rig.text_of(general::ABOUT).contains("字号"));
    // 在筛出来的这一项上改：写进文件，列表仍是筛过的样子
    rig.type_in(general::EDIT, "16");
    rig.press("apply");
    assert_eq!(rig.config().font_size, Some(16));
    assert_eq!(rig.rows().len(), 2);
    assert_eq!(rig.items()[setting_index(Setting::FontSize)].1, "16");
    assert_eq!(rig.tool.form.input(SEARCH), "字号", "搜索框里的字不动");
}

#[test]
fn a_search_also_finds_a_setting_by_its_current_value_and_its_config_name() {
    let mut rig = Rig::new("[view]\nbackground = \"#123456\"\n");
    rig.search("#123456");
    let labels: Vec<String> = rig
        .rows()
        .into_iter()
        .filter(|(heading, _)| !heading)
        .map(|(_, name)| name)
        .collect();
    assert_eq!(labels, [Setting::Background.label()]);
    rig.search("zoom_step");
    assert_eq!(rig.selected(), setting_index(Setting::ZoomStep));
    assert_eq!(rig.rows().len(), 2);
}

#[test]
fn the_search_box_belongs_to_every_page_and_changing_pages_keeps_what_was_typed() {
    let mut rig = Rig::new("");
    rig.search("zoom");
    rig.page(Page::Keys);
    assert_eq!(rig.tool.form.input(SEARCH), "zoom");
    // 快捷键页的列表按它筛着
    let kept = rig.rows().iter().filter(|(heading, _)| !heading).count();
    assert!(kept > 0 && kept < FIXED.len(), "筛出来 {kept} 个");
    rig.page(Page::General);
    assert_eq!(rig.tool.form.input(SEARCH), "zoom");
    rig.search("");
    rig.page(Page::Keys);
    assert_eq!(rig.headings().len(), GROUPS.len(), "清掉搜索，整张表回来");
}

#[test]
fn escape_in_a_filled_search_box_clears_it_before_the_panel_closes() {
    let mut rig = Rig::new("");
    rig.search("字号");
    rig.tool.form.focus_on(SEARCH);
    let ev = rig.tool.form.key(FormKey::Escape, FormMods::default());
    rig.send(ev);
    assert!(!rig.closed, "先清搜索");
    assert_eq!(rig.tool.form.input(SEARCH), "");
    assert_eq!(rig.headings(), group_titles());
    // 空了再按，才关
    let ev = rig.tool.form.key(FormKey::Escape, FormMods::default());
    rig.send(ev);
    assert!(rig.closed);
    // 焦点不在搜索框里，Esc 照旧是关闭
    let mut rig = Rig::new("");
    rig.search("字号");
    rig.tool.form.focus_on(general::LIST);
    let ev = rig.tool.form.key(FormKey::Escape, FormMods::default());
    rig.send(ev);
    assert!(rig.closed);
}

#[test]
fn a_list_that_is_filtered_keeps_its_height_so_the_window_does_not_jump() {
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    let rows = |rig: &mut Rig| {
        rig.tool.form.layout(1200, 900, 14);
        (rig.list().rows, rig.tool.form.min_window())
    };
    let all = rows(&mut rig);
    rig.search("zoom");
    assert_eq!(rows(&mut rig), all);
    rig.search("zzz不存在");
    assert_eq!(rows(&mut rig), all);
}

// ───────────── 导航树 ─────────────

/// 导航树里的（名字，缩进）。
fn nav_names(rig: &Rig) -> Vec<(String, u8)> {
    rig.nav()
        .into_iter()
        .map(|(name, _, _, depth)| (name, depth))
        .collect()
}

/// 列表里现在列着多少个条目（不算标题）。
fn listed(rig: &Rig) -> usize {
    rig.rows().iter().filter(|(heading, _)| !heading).count()
}

#[test]
fn the_tree_has_each_page_with_its_groups_one_level_below() {
    let rig = Rig::new("");
    let mut want: Vec<(String, u8)> = vec![("常规".to_string(), 0)];
    want.extend(group_titles().into_iter().map(|g| (g.to_string(), 1)));
    want.push(("快捷键".to_string(), 0));
    want.extend(GROUPS.iter().map(|(title, _)| ((*title).to_string(), 1)));
    want.push(("外部工具".to_string(), 0));
    if assoc::CAN_CLAIM {
        want.push(("默认程序".to_string(), 0));
    }
    assert_eq!(nav_names(&rig), want);
    // 没搜索的时候没有命中数，也没有变暗的
    assert!(rig
        .nav()
        .iter()
        .all(|(_, hint, dim, _)| hint.is_empty() && !dim));
    assert_eq!(rig.tool.form.selected(NAV), 0, "打开时停在常规页");
    assert_eq!(rig.state().node(), Node::Page(Page::General));
}

#[test]
fn choosing_a_group_lists_only_that_group_without_its_heading() {
    let mut rig = Rig::new("");
    let group = Setting::FontSize.group();
    rig.node(Node::Group(Page::General, group));
    assert!(
        rig.headings().is_empty(),
        "树里已经选着这一组，不再重复标题"
    );
    let want: Vec<String> = Setting::ALL
        .iter()
        .filter(|s| s.on_general_page() && s.group() == group)
        .map(|s| s.label().to_string())
        .collect();
    let got: Vec<String> = rig.rows().into_iter().map(|(_, name)| name).collect();
    assert_eq!(got, want);
    assert_eq!(
        rig.tool.form.selected(NAV),
        nodes()
            .iter()
            .position(|n| *n == rig.state().node())
            .unwrap()
    );
    // 选中的设置在这一组里，说明与编辑区跟着是它的
    let setting = Setting::ALL[rig.selected()];
    assert_eq!(setting.group(), group);
    assert!(rig
        .text_of(general::ABOUT)
        .starts_with(about_lines(setting, 0).lines().next().unwrap()));
    // 点回整页：标题回来，每一组都在
    rig.page(Page::General);
    assert_eq!(rig.headings(), group_titles());

    // 快捷键页一样
    let (title, actions) = GROUPS[1];
    rig.node(Node::Group(Page::Keys, title));
    assert!(rig.headings().is_empty());
    let got: Vec<String> = rig.rows().into_iter().map(|(_, name)| name).collect();
    let want: Vec<String> = actions.iter().map(|a| name_of(*a)).collect();
    assert_eq!(got, want);
    assert!(actions.contains(&FIXED[rig.selected()]));
    rig.page(Page::Keys);
    assert_eq!(rig.headings().len(), GROUPS.len());
}

#[test]
fn the_selected_entry_stays_when_it_belongs_to_the_chosen_group() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::ZoomStep));
    rig.node(Node::Group(Page::General, Setting::ZoomStep.group()));
    assert_eq!(rig.selected(), setting_index(Setting::ZoomStep));
    // 换到别的组：选中的跟着去那一组的第一项
    rig.node(Node::Group(Page::General, Setting::FontSize.group()));
    assert_eq!(
        Setting::ALL[rig.selected()].group(),
        Setting::FontSize.group()
    );
    assert_ne!(rig.selected(), setting_index(Setting::ZoomStep));
}

#[test]
fn a_group_and_a_search_narrow_the_list_together() {
    let mut rig = Rig::new("");
    rig.node(Node::Group(Page::General, Setting::ZoomStep.group()));
    let in_group = listed(&rig);
    rig.search("zoom_step");
    assert_eq!(listed(&rig), 1);
    assert_eq!(rig.selected(), setting_index(Setting::ZoomStep));
    assert_eq!(
        rig.state().node(),
        Node::Group(Page::General, Setting::ZoomStep.group()),
        "这一组里有结果，不跳走"
    );
    rig.search("");
    assert_eq!(listed(&rig), in_group);
}

#[test]
fn a_search_writes_the_hits_beside_each_node_and_dims_the_nodes_without_any() {
    let mut rig = Rig::new("");
    rig.search("zoom_step");
    let nav = rig.nav();
    for (name, hint, dim, _) in &nav {
        assert_eq!(hint.is_empty(), *dim, "{name}：没命中才变暗，命中了才写数");
    }
    let hint_of = |name: &str, depth: u8| {
        nav.iter()
            .find(|(n, _, _, d)| n == name && *d == depth)
            .map(|(_, hint, _, _)| hint.clone())
            .unwrap_or_else(|| panic!("树里没有 {name}"))
    };
    // 只有设置的配置名里有 zoom_step：常规页与它所在的那一组各命中 1 处
    assert_eq!(hint_of("常规", 0), "1");
    assert_eq!(hint_of(Setting::ZoomStep.group().tr(), 1), "1");
    assert_eq!(hint_of(Setting::FontSize.group().tr(), 1), "");
    assert_eq!(hint_of("快捷键", 0), "");
    assert_eq!(hint_of("外部工具", 0), "");
    // 页的命中数是它各组命中数的和
    for (title, _) in GROUPS {
        assert_eq!(hint_of(title.tr(), 1), "");
    }
    // 清掉搜索，命中数与变暗都没了，选中的节点不动
    let node = rig.state().node();
    rig.search("");
    assert!(rig
        .nav()
        .iter()
        .all(|(_, hint, dim, _)| hint.is_empty() && !dim));
    assert_eq!(rig.state().node(), node);
}

#[test]
fn a_page_counts_the_hits_of_all_its_groups() {
    let mut rig = Rig::new("");
    rig.search("缩放");
    let nav = rig.nav();
    let count = |hint: &str| hint.parse::<usize>().unwrap_or(0);
    for page in ["常规", "快捷键"] {
        let at = nav.iter().position(|n| n.0 == page && n.3 == 0).unwrap();
        let sum: usize = nav[at + 1..]
            .iter()
            .take_while(|n| n.3 == 1)
            .map(|n| count(&n.1))
            .sum();
        assert_eq!(count(&nav[at].1), sum, "{page}");
        assert!(sum > 0, "{page}里该有“缩放”");
    }
    // 点进去，列出来的正是写着的那个数
    rig.page(Page::General);
    let shown = count(&rig.nav()[0].1);
    assert_eq!(listed(&rig), shown);
}

#[test]
fn a_search_with_nothing_here_jumps_to_the_first_node_that_has_something() {
    // 外部工具页里没有 zoom_step：跳到常规页
    let mut rig = Rig::new("");
    rig.page(Page::Tools);
    rig.search("zoom_step");
    assert_eq!(rig.state().node(), Node::Page(Page::General));
    assert_eq!(rig.tool.form.selected(NAV), 0);
    assert_eq!(rig.selected(), setting_index(Setting::ZoomStep));
    assert_eq!(rig.tool.form.focused(), Some(SEARCH), "打字的人接着打字");
    assert_eq!(rig.tool.form.input(SEARCH), "zoom_step", "框里的字不动");

    // 快捷键页某一组里没有：树里排在前面的节点优先，整页比其中一组更靠前
    let mut rig = Rig::new("");
    rig.node(Node::Group(Page::Keys, GROUPS[0].0));
    rig.search("blur");
    assert_eq!(rig.state().node(), Node::Page(Page::Keys));
    assert_eq!(rig.selected(), command_index(Action::Blur));

    // 这一节里有，就不动，哪怕前面的节点也有
    let mut rig = Rig::new("");
    rig.page(Page::Keys);
    rig.search("zoom");
    assert_eq!(rig.state().node(), Node::Page(Page::Keys));

    // 哪儿都没有：留在原处，列表说没有匹配的
    let mut rig = Rig::new("");
    rig.node(Node::Group(Page::Keys, GROUPS[0].0));
    rig.search("zzz不存在");
    assert_eq!(rig.state().node(), Node::Group(Page::Keys, GROUPS[0].0));
    assert_eq!(rig.rows(), [(true, "没有匹配的命令".to_string())]);
    assert!(rig.nav().iter().all(|(_, _, dim, _)| *dim));
}

#[test]
fn the_tools_page_dims_the_tools_that_do_not_match_and_picks_the_first_match() {
    let text = format!(
        "{ONE_TOOL}\n[[tool]]\nname = \"算\"\nrun = \"calc\"\n\n[[tool]]\nname = \"记事本\"\nrun = \"notepad\"\n"
    );
    let mut rig = Rig::new(&text);
    rig.search("calc");
    assert_eq!(
        rig.state().node(),
        Node::Page(Page::Tools),
        "只有外部工具里有 calc"
    );
    let items = rig.list().items.clone();
    let dims: Vec<bool> = items.iter().map(|i| i.dim).collect();
    assert_eq!(
        dims,
        [true, false, true, false],
        "新建那一项不变暗：{items:?}"
    );
    assert_eq!(rig.selected(), 1, "选中第一个命中的");
    assert_eq!(rig.tool.form.input(tools::NAME), "算");
    let hint = rig.nav().into_iter().find(|n| n.0 == "外部工具").unwrap().1;
    assert_eq!(hint, "1");
    // 名字、命令行、快捷键都认
    rig.search("画图");
    assert_eq!(rig.selected(), 0);
    rig.search("");
    assert!(rig.list().items.iter().all(|i| !i.dim));
}

#[test]
fn the_defaults_page_is_found_by_its_words() {
    let rig = Rig::new("");
    let state = rig.state();
    let mut state = State::new(&state.config);
    for query in ["默认程序", "扩展名", "实验性"] {
        state.query = query.to_string();
        assert!(state.defaults_hit(), "{query}");
        assert_eq!(state.hits(Node::Page(Page::Defaults)), 1);
    }
    state.query = PRESETS[0].label.to_string();
    assert!(state.defaults_hit(), "组合的名字也算");
    state.query = "zzz不存在".to_string();
    assert!(!state.defaults_hit());
    assert_eq!(state.hits(Node::Page(Page::Defaults)), 0);
}

#[test]
fn changing_pages_keeps_the_search_text_and_the_focus_in_the_search_box() {
    let mut rig = Rig::new("");
    rig.search("zoom");
    rig.tool.form.focus_on(SEARCH);
    rig.page(Page::Keys);
    assert_eq!(rig.tool.form.input(SEARCH), "zoom");
    // 点树的时候焦点在树上；回到搜索框接着打，框里的字还在
    rig.tool.form.focus_on(SEARCH);
    rig.search("zoom i");
    assert_eq!(rig.tool.form.input(SEARCH), "zoom i");
    assert_eq!(rig.tool.form.focused(), Some(SEARCH));
    assert_eq!(rig.state().node(), Node::Page(Page::Keys));
}

#[test]
fn landing_on_the_defaults_page_puts_the_keyboard_on_its_first_tick() {
    let rig = Rig::defaults("");
    assert_eq!(rig.tool.form.focused(), Some(defaults::FIRST));
    // 窗口已经开着，又要求落在默认程序页：换过去，键盘同样落在勾选框上
    let mut rig = Rig::new("");
    let (state, form) = rig.tool.as_settings().expect("这是设置窗口");
    state.land(form, Landing::DefaultApps);
    assert_eq!(rig.state().page, Page::Defaults);
    assert_eq!(rig.tool.form.focused(), Some(defaults::FIRST));
    // 已经在那一页，不动
    let (state, form) = rig.tool.as_settings().expect("这是设置窗口");
    form.focus_on(defaults::FIRST + 1);
    state.land(form, Landing::DefaultApps);
    assert_eq!(rig.tool.form.focused(), Some(defaults::FIRST + 1));
}

// ───────────── 说明与新设置 ─────────────

/// 一段文字大概占几个字宽（汉字算一个，西文字母窄些）。
fn em_width(text: &str) -> f32 {
    text.chars()
        .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
        .sum()
}

#[test]
fn every_settings_description_is_two_short_lines() {
    // 两种语言都要：英文的括号是半角的，拆成两行的办法也得认得
    for lang in Lang::ALL {
        with_lang(lang, || {
            for setting in Setting::ALL {
                // 选项类的第二行随选中的选项换，每个选项的说明都得放得下
                for picked in 0..setting.choices().len().max(1) {
                    let text = about_lines(setting, picked);
                    let (code, name) = (lang.code(), setting.name());
                    assert_eq!(text.lines().count(), 2, "[{code}] {name}：{text:?}");
                    for line in text.lines() {
                        assert!(!line.trim().is_empty(), "[{code}] {name}：有空行 {text:?}");
                        match lang {
                            // 中文每行都放得下一行
                            Lang::Zh => assert!(
                                em_width(line) < WIDTH_EM - 4.0,
                                "[{code}] {name}：“{line}”放不进一行"
                            ),
                            // 英文比中文长得多：每行最多折成三行（量字宽的办法偏宽，实际更省；
                            // 面板里的列表会让出高度，窗口的最小高度也跟着内容走），且不带汉字
                            Lang::En => {
                                let folded = wrapped(line, WIDTH_EM - 4.0);
                                assert!(
                                    folded.lines().count() <= 3,
                                    "[{code}] {name}：“{line}”折成了 {} 行",
                                    folded.lines().count()
                                );
                                assert!(
                                    !has_cjk(&line.replace("中文", "")),
                                    "[{code}] {name}：英文里有汉字：{line}"
                                );
                            }
                        }
                    }
                }
            }
        });
    }
}

#[test]
fn a_whole_number_setting_is_edited_like_a_value_and_range_checked() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::ZoomStep));
    assert_eq!(rig.tool.form.input(general::EDIT), "10");
    assert_eq!(
        rig.items()[setting_index(Setting::ZoomStep)].1,
        "10",
        "列表右边写着现在的值"
    );
    for bad in ["1", "51", "1.5", "多"] {
        rig.type_in(general::EDIT, bad);
        assert!(!rig.enabled("apply"), "{bad:?} 不该能应用");
        assert!(!rig.note(general::NOTE).is_empty(), "{bad:?} 要说为什么");
    }
    rig.type_in(general::EDIT, "25");
    assert!(rig.enabled("apply"));
    rig.press("apply");
    assert_eq!(rig.config().zoom_step, Some(25));
    assert_eq!(rig.note(general::NOTE), "滚轮每格缩放（%）已改为 25");
    assert!(rig.text.contains("[view]") && rig.text.contains("zoom_step = 25"));
    rig.press("default");
    assert_eq!(rig.config().zoom_step, None);
}

/// 选项类设置在编辑区里现在的一排选项：（各个名字，选中的是第几个）。
fn row_of_options(rig: &Rig) -> (Vec<String>, usize) {
    match rig.tool.form.field(general::EDIT) {
        Some(Field::Choice(choice)) => (choice.options.clone(), choice.selected),
        other => panic!("编辑区里该是一排选项：{other:?}"),
    }
}

#[test]
fn a_setting_with_a_few_fixed_spellings_is_picked_from_a_row_and_takes_effect_at_once() {
    let mut rig = Rig::new("");
    let at = setting_index(Setting::OpenZoom);
    rig.select(at);
    // 一排选项，选中的是默认的“自动”；没有“应用”：选一下就生效
    let (names, selected) = row_of_options(&rig);
    assert_eq!(names.len(), OpenZoom::ALL.len());
    assert_eq!(names[selected], OpenZoom::Auto.label());
    assert!(rig.tool.form.button_enabled("apply").is_none());
    // 列表右边写的是名字，不是文件里的 `auto`
    assert_eq!(rig.items()[at].1, OpenZoom::Auto.label());
    assert_eq!(
        rig.note(general::NOTE),
        format!("默认值：{}", OpenZoom::Auto.label())
    );
    let fit_width = OpenZoom::ALL
        .iter()
        .position(|mode| *mode == OpenZoom::FitWidth)
        .unwrap();
    rig.pick(general::EDIT, fit_width);
    assert_eq!(rig.config().open_zoom, Some(OpenZoom::FitWidth));
    assert!(
        rig.text.contains("open_zoom = \"fit-width\""),
        "文件里存的是配置里的写法：{}",
        rig.text
    );
    assert_eq!(rig.items()[at].1, OpenZoom::FitWidth.label());
    assert_eq!(
        rig.note(general::NOTE),
        format!(
            "{}已改为 {}",
            Setting::OpenZoom.label(),
            OpenZoom::FitWidth.label()
        )
    );
    // 恢复默认：选中的跳回默认的那个
    assert!(rig.enabled("default"));
    rig.press("default");
    assert_eq!(rig.config().open_zoom, None);
    assert_eq!(row_of_options(&rig).1, 0);
    assert_eq!(rig.items()[at].1, OpenZoom::Auto.label());
}

#[test]
fn picking_a_key_preset_writes_it_at_once_and_the_keymap_follows() {
    let mut rig = Rig::new("");
    let at = setting_index(Setting::KeysPreset);
    rig.select(at);
    // 一排选项，选中的是默认的 Vieas 式；选一下就生效，没有“应用”
    let (names, selected) = row_of_options(&rig);
    assert_eq!(names.len(), crate::keymap::Preset::ALL.len());
    assert_eq!(names[selected], crate::keymap::Preset::Vieas.label());
    assert!(rig.tool.form.button_enabled("apply").is_none());
    assert_eq!(rig.items()[at].1, crate::keymap::Preset::Vieas.label());
    // 默认键表：左键拖动移窗口、双击是 escape
    assert_eq!(rig.command_of("mouse:left-drag"), "move-window");
    assert_eq!(rig.command_of("mouse:left-double"), "escape");

    // 选“通用”：写进文件的是配置里的写法，键表跟着换成 general 的鼠标语义
    rig.pick(general::EDIT, 1);
    assert_eq!(rig.config().keys_preset.as_deref(), Some("general"));
    assert!(
        rig.text.contains("preset = \"general\""),
        "文件里存的是配置里的写法：{}",
        rig.text
    );
    assert_eq!(rig.command_of("mouse:left-drag"), "pan");
    assert_eq!(rig.command_of("mouse:left-double"), "fullscreen");
    assert_eq!(
        rig.note(general::NOTE),
        format!(
            "{}已改为 {}",
            Setting::KeysPreset.label(),
            crate::keymap::Preset::General.label()
        )
    );

    // 恢复默认：preset 行退回注释，键表回到 vieas 的语义
    rig.press("default");
    assert_eq!(rig.config().keys_preset, None);
    assert_eq!(rig.command_of("mouse:left-drag"), "move-window");
    assert_eq!(row_of_options(&rig).1, 0);
}

#[test]
fn a_preset_written_in_the_config_is_the_row_the_form_opens_with() {
    // 配置里写着 general：打开面板，选中的就是“通用”，键表也是 general 的
    let rig = Rig::new("[keys]\npreset = \"general\"\n");
    let at = setting_index(Setting::KeysPreset);
    assert_eq!(rig.items()[at].1, crate::keymap::Preset::General.label());
    assert_eq!(rig.command_of("mouse:left-drag"), "pan");
}

#[test]
fn the_theme_setting_is_a_list_with_system_first_then_builtins_and_swatches() {
    let mut rig = Rig::new("");
    let at = setting_index(Setting::Theme);
    rig.select(at);
    let list = match rig.tool.form.field(general::EDIT) {
        Some(Field::List(list)) => list,
        other => panic!("主题编辑区该是列表：{other:?}"),
    };
    assert_eq!(list.rows, 6);
    let rows: Vec<(bool, &str)> = list
        .items
        .iter()
        .map(|item| (item.heading, item.name.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (false, "跟随系统"),
            (true, "内置主题"),
            (false, "深色"),
            (false, "浅色"),
            (false, "Nord"),
            (false, "Dracula"),
            (false, "Solarized Dark"),
            (false, "Solarized Light"),
            (false, "One Dark"),
            (false, "One Light"),
            (false, "Gruvbox Dark"),
            (false, "Gruvbox Light"),
            (false, "GitHub Dark"),
            (false, "GitHub Light")
        ]
    );
    assert_eq!(list.selected, 0);
    assert_eq!(rig.items()[at].1, "跟随系统");
    assert!(
        rig.tool.form.button_enabled("apply").is_none(),
        "选中就生效，不该有“应用”"
    );

    let system = list.items[0].swatch.expect("跟随系统有色板");
    assert_eq!(
        system.colors,
        [DARK.chrome_bg, DARK.text, DARK.accent, DARK.selection]
    );
    assert_eq!(
        system.alternate,
        Some([LIGHT.chrome_bg, LIGHT.text, LIGHT.accent, LIGHT.selection])
    );
    for (row, item) in list.items.iter().enumerate().take(14).skip(2) {
        assert!(item.swatch.is_some(), "第 {row} 行没有色板");
    }
    assert!(list.items[1].swatch.is_none(), "标题行没有色板");
}

#[test]
fn custom_themes_are_listed_in_file_order_after_the_builtins_and_can_be_picked() {
    let text = "[[theme]]\nname = \"mine\"\nbase = \"light\"\naccent = \"#123456\"\n\
                [[theme]]\nname = \"夜蓝\"\nbase = \"github-dark\"\n";
    let mut rig = Rig::new(text);
    let at = setting_index(Setting::Theme);
    rig.select(at);
    let list = match rig.tool.form.field(general::EDIT) {
        Some(Field::List(list)) => list,
        other => panic!("主题编辑区该是列表：{other:?}"),
    };
    let rows: Vec<(bool, &str)> = list
        .items
        .iter()
        .map(|item| (item.heading, item.name.as_str()))
        .collect();
    assert_eq!(rows.len(), 17, "{rows:?}");
    assert_eq!(rows[14], (true, "自定义主题"));
    assert_eq!(rows[15], (false, "mine"));
    assert_eq!(rows[16], (false, "夜蓝"));

    // 色板条显示继承与覆盖之后的最终颜色，不是配置里写的那一行原文
    let swatch = list.items[15].swatch.expect("自定义主题有色板");
    assert_eq!(
        swatch.colors,
        [LIGHT.chrome_bg, LIGHT.text, 0xFF12_3456, LIGHT.selection]
    );

    rig.pick(general::EDIT, 15);
    assert_eq!(rig.config().theme.as_deref(), Some("mine"));
    assert_eq!(rig.items()[at].1, "mine");
    rig.pick(general::EDIT, 16);
    assert_eq!(rig.config().theme.as_deref(), Some("夜蓝"));
    assert_eq!(rig.items()[at].1, "夜蓝");
}

#[test]
fn the_theme_list_follows_custom_themes_added_changed_or_removed_in_the_file() {
    let mut rig = Rig::new("");
    let at = setting_index(Setting::Theme);
    rig.select(at);
    let edit_rows = |rig: &Rig| match rig.tool.form.field(general::EDIT) {
        Some(Field::List(list)) => list
            .items
            .iter()
            .map(|item| (item.heading, item.name.clone()))
            .collect::<Vec<_>>(),
        other => panic!("主题编辑区该是列表：{other:?}"),
    };
    assert_eq!(edit_rows(&rig).len(), 14, "一开始只有内置主题");

    // 在外面添了一套自定义主题，窗口重读配置后立刻列出来
    rig.text = "[[theme]]\nname = \"mine\"\nbase = \"light\"\naccent = \"#123456\"\n".to_string();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    let rows = edit_rows(&rig);
    assert_eq!(rows.len(), 16, "{rows:?}");
    assert_eq!(rows[14], (true, "自定义主题".to_string()));
    assert_eq!(rows[15], (false, "mine".to_string()));
    let list = match rig.tool.form.field(general::EDIT) {
        Some(Field::List(list)) => list,
        other => panic!("主题编辑区该是列表：{other:?}"),
    };
    let swatch = list.items[15].swatch.expect("自定义主题有色板");
    assert_eq!(swatch.colors[2], 0xFF12_3456);

    // 在外面改了同一个主题的颜色：列表里的色板跟着换
    rig.text = rig.text.replace("#123456", "#654321");
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    let list = match rig.tool.form.field(general::EDIT) {
        Some(Field::List(list)) => list,
        other => panic!("主题编辑区该是列表：{other:?}"),
    };
    let swatch = list.items[15].swatch.expect("自定义主题有色板");
    assert_eq!(swatch.colors[2], 0xFF65_4321);

    // 在外面把它删掉：分组消失，主题值落回“跟随系统”
    rig.text.clear();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    assert_eq!(edit_rows(&rig).len(), 14, "{:?}", edit_rows(&rig));
    assert_eq!(rig.tool.form.selected(general::EDIT), 0);
    assert_eq!(rig.items()[at].1, "跟随系统");
}

#[test]
fn the_theme_editor_leaves_the_footer_visible_in_the_initial_settings_window() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::Theme));
    // 100% 缩放、默认字号时设置窗口大约是 884×598，字按 13px 排（见 room::settings_size）
    rig.tool.form.layout(884, 598, 13);
    let foot = rig.tool.form.row_rect(general::BUTTONS);
    assert!(
        foot.bottom() <= 598,
        "按钮条跑出窗口：{foot:?}，编辑区 {:?}",
        rig.tool.form.row_rect(general::EDIT)
    );
    assert!(
        rig.tool.form.row_rect(general::EDIT).bottom() <= rig.tool.form.row_rect(general::NOTE).y,
        "编辑区压到了下面的说明"
    );
}

#[test]
fn picking_a_theme_writes_it_at_once_and_default_returns_to_system() {
    let mut rig = Rig::new("");
    let at = setting_index(Setting::Theme);
    rig.select(at);
    // 列表行：0 跟随系统，1 标题，2 深色，3 浅色，4 Nord
    rig.pick(general::EDIT, 4);
    assert_eq!(rig.config().theme.as_deref(), Some("nord"));
    assert!(rig.text.contains("theme = \"nord\""), "{}", rig.text);
    assert_eq!(rig.tool.form.selected(general::EDIT), 4);
    assert_eq!(rig.items()[at].1, "Nord");
    assert_eq!(rig.note(general::NOTE), "界面主题已改为 Nord");

    rig.pick(general::EDIT, 6);
    assert_eq!(rig.config().theme.as_deref(), Some("solarized-dark"));
    assert_eq!(rig.items()[at].1, "Solarized Dark");

    rig.pick(general::EDIT, 2);
    assert_eq!(rig.config().theme.as_deref(), Some("dark"));
    assert_eq!(rig.items()[at].1, "深色");

    assert!(rig.enabled("default"));
    rig.press("default");
    assert_eq!(rig.config().theme, None);
    assert_eq!(rig.tool.form.selected(general::EDIT), 0);
    assert_eq!(rig.items()[at].1, "跟随系统");
}

#[test]
fn every_setting_with_fixed_spellings_offers_exactly_its_choices() {
    for setting in Setting::ALL {
        if setting.kind() != Kind::Choice {
            continue;
        }
        let mut rig = Rig::new("");
        rig.select(setting_index(setting));
        let choices = setting.choices();
        let (names, _) = row_of_options(&rig);
        let labels: Vec<&str> = choices.iter().map(|choice| choice.label).collect();
        assert_eq!(names, labels, "{}", setting.name());
        assert!(
            rig.tool.form.button_enabled("apply").is_none(),
            "{} 选一下就生效，不该有“应用”",
            setting.name()
        );
        // 逐个选一遍：文件里存的就是这个选项的写法，窗口里选中的也跟着
        for (k, choice) in choices.iter().enumerate() {
            rig.pick(general::EDIT, k);
            assert_eq!(
                show_value(&setting.current(&rig.config())),
                choice.key,
                "{}",
                setting.name()
            );
            assert_eq!(row_of_options(&rig).1, k, "{}", setting.name());
            assert_eq!(
                rig.items()[setting_index(setting)].1,
                choice.label,
                "{}",
                setting.name()
            );
        }
    }
}

#[test]
fn the_second_line_of_the_description_is_about_the_selected_option() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::OpenZoom));
    let second = |rig: &Rig| {
        rig.text_of(general::ABOUT)
            .lines()
            .nth(1)
            .unwrap()
            .to_string()
    };
    assert_eq!(second(&rig), OpenZoom::Auto.about());
    rig.pick(general::EDIT, 1);
    assert_eq!(second(&rig), OpenZoom::ALL[1].about());
    rig.pick(general::EDIT, OpenZoom::ALL.len() - 1);
    assert_eq!(second(&rig), OpenZoom::Keep.about());
    // 第一行是整个设置的意思，选项怎么换都不变
    assert!(rig
        .text_of(general::ABOUT)
        .starts_with(Setting::OpenZoom.about().split('（').next().unwrap()));
}

#[test]
fn an_option_is_found_by_its_name_and_by_its_spelling_in_the_file() {
    let mut rig = Rig::new("[view]\nopen_zoom = \"fit-height\"\n");
    let at = setting_index(Setting::OpenZoom);
    rig.search(OpenZoom::FitHeight.label());
    assert!(rig.state().rows().contains(&Row::Entry(at)), "按名字搜");
    rig.search("fit-height");
    assert!(
        rig.state().rows().contains(&Row::Entry(at)),
        "按文件里的写法搜"
    );
    assert_eq!(rig.state().page, Page::General);
}

#[test]
fn an_option_that_could_not_be_saved_says_so_and_keeps_the_pick() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::PickFormat));
    rig.tool.form.set_selected(general::EDIT, 2);
    let config = rig.config();
    // 面板交出了改动，但写文件失败了
    let ev = Event::Changed(general::EDIT);
    assert!(matches!(rig.tool.on_event(ev), Outcome::Change(_)));
    rig.tool.settings_synced(
        &config,
        Some(Err("写不了 config.toml：拒绝访问".to_string())),
    );
    assert!(rig.note(general::NOTE).starts_with("没有保存：写不了"));
    assert_eq!(row_of_options(&rig).1, 2, "选的留着，不悄悄跳回去");
    assert_eq!(rig.config().pick_format, None, "文件没动");
}

#[test]
fn a_change_made_outside_moves_the_pick_in_the_row() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::RenameExt));
    assert_eq!(row_of_options(&rig).1, 0);
    rig.text = "[files]\nrename_ext = \"upper\"\n".to_string();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    let upper = ExtCase::ALL
        .iter()
        .position(|case| *case == ExtCase::Upper)
        .unwrap();
    assert_eq!(row_of_options(&rig).1, upper);
}

#[test]
fn the_new_switches_take_effect_at_once_and_land_in_their_own_tables() {
    let mut rig = Rig::new("");
    rig.select(setting_index(Setting::OnTop));
    assert!(!rig.tool.form.checked(general::EDIT));
    rig.toggle(general::EDIT, true);
    assert_eq!(rig.config().on_top, Some(true));
    assert!(rig.text.contains("[window]"), "{}", rig.text);
    rig.select(setting_index(Setting::Wrap));
    assert!(rig.tool.form.checked(general::EDIT), "默认是开");
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().wrap, Some(false));
    rig.select(setting_index(Setting::Preload));
    rig.toggle(general::EDIT, false);
    assert_eq!(rig.config().preload, Some(false));
    assert!(rig.text.contains("[browse]"), "{}", rig.text);
}

#[test]
fn the_settings_fill_their_own_window_and_are_compact() {
    let mut tool = open(&Config::default(), Landing::General);
    tool.form.layout(1000, 700, 14);
    assert_eq!(
        tool.form.rect(),
        crate::ui::form::Rect::new(0, 0, 1000, 700),
        "整个窗口就是表单，没有浮在窗口里的面板，也没有标题栏"
    );
    // 行挨得紧：同样大的窗口里，紧凑的比不紧凑的多露几行
    let rows = |tool: &Tool| {
        let list = tool.form.field(general::LIST).expect("有列表");
        match list {
            Field::List(l) => l.rows,
            other => panic!("不是列表：{other:?}"),
        }
    };
    let compact_rows = rows(&tool);
    let mut plain = open(&Config::default(), Landing::General);
    plain.form.set_compact(false);
    plain.form.layout(1000, 700, 14);
    assert!(
        compact_rows > rows(&plain),
        "{compact_rows} 行对 {}",
        rows(&plain)
    );
}

#[test]
fn the_lists_grow_with_the_window_and_keep_a_minimum() {
    let mut tool = open(&Config::default(), Landing::General);
    let rows = |tool: &Tool| match tool.form.field(general::LIST) {
        Some(Field::List(l)) => l.rows,
        other => panic!("不是列表：{other:?}"),
    };
    tool.form.layout(1000, 900, 14);
    let tall = rows(&tool);
    tool.form.layout(1000, 600, 14);
    let short = rows(&tool);
    assert!(tall > short, "窗口高了列表多露行：{short} → {tall}");
    tool.form.layout(1000, 100, 14);
    assert_eq!(rows(&tool), GENERAL_ROWS, "再矮也不少于最少的行数");
    // 最小尺寸正好放得下最少的行数
    let (w, h) = tool.form.min_window();
    tool.form.layout(w, h, 14);
    assert_eq!(rows(&tool), GENERAL_ROWS);
}

// ───────────── 默认程序 ─────────────

/// 默认程序页上第 `k` 组的勾选框是不是勾着。
fn preset_on(rig: &Rig, id: &str) -> bool {
    let k = PRESETS
        .iter()
        .position(|p| p.id == id)
        .unwrap_or_else(|| panic!("没有叫 {id} 的组合"));
    rig.tool.form.checked(defaults::FIRST + k)
}

fn tick(rig: &mut Rig, id: &str, on: bool) {
    let k = PRESETS.iter().position(|p| p.id == id).expect("有这个组合");
    rig.toggle(defaults::FIRST + k, on);
}

/// 默认程序页的框与按钮之外，底下那段两行的提示。
fn defaults_note(rig: &Rig) -> String {
    rig.text_of(defaults::NOTE)
}

#[test]
fn the_defaults_page_is_in_the_tree_only_where_it_can_work() {
    assert_eq!(Page::shown().contains(&Page::Defaults), assoc::CAN_CLAIM);
    assert_eq!(Page::shown()[..3], [Page::General, Page::Keys, Page::Tools]);
    assert_eq!(
        nodes().contains(&Node::Page(Page::Defaults)),
        assoc::CAN_CLAIM
    );
    // 不管树里有没有，直接打开它的入口都能建出这一页
    let rig = Rig::defaults("");
    assert_eq!(rig.state().page, Page::Defaults);
}

#[test]
fn the_defaults_page_shows_the_saved_formats_as_ticks_and_a_box() {
    let rig = Rig::defaults("");
    assert!(preset_on(&rig, "photos"), "没写过：默认是常用图片");
    for other in PRESETS.iter().filter(|p| p.id != "photos") {
        assert!(!preset_on(&rig, other.id), "{}", other.id);
    }
    assert_eq!(rig.tool.form.input(defaults::FIRST + PRESETS.len()), "");

    let rig = Rig::defaults("[default_app]\nformats = \"photos raw svg -gif\"\n");
    assert!(preset_on(&rig, "photos") && preset_on(&rig, "raw"));
    assert!(!preset_on(&rig, "modern"));
    assert_eq!(
        rig.tool.form.input(defaults::FIRST + PRESETS.len()),
        "svg -gif",
        "不是组合名的词原样放进框里"
    );
}

#[test]
fn every_preset_has_its_own_tick_with_its_members_in_the_label() {
    let rig = Rig::defaults("");
    for (k, preset) in PRESETS.iter().enumerate() {
        match rig.tool.form.field(defaults::FIRST + k) {
            Some(Field::Check(check)) => {
                assert!(
                    check.label.starts_with(preset.label.zh()),
                    "{}",
                    check.label
                );
                assert!(check.label.contains(preset.members.zh()), "{}", check.label);
            }
            other => panic!("{} 的勾选框丢了：{other:?}", preset.id),
        }
    }
}

#[test]
fn ticking_updates_the_preview_but_leaves_the_file_alone_until_a_button_is_pressed() {
    let mut rig = Rig::defaults("");
    let before = defaults_note(&rig);
    assert!(before.starts_with("将设成 6 种格式"), "{before}");
    assert_eq!(before.lines().count(), 2, "永远是两行：{before:?}");
    tick(&mut rig, "raw", true);
    let after = defaults_note(&rig);
    assert!(after.starts_with("将设成 7 种格式"), "{after}");
    assert_eq!(after.lines().count(), 2, "{after:?}");
    assert!(rig.text.is_empty(), "勾一下不写文件：{}", rig.text);
    assert!(rig.jobs.is_empty(), "勾一下也不动系统");
    tick(&mut rig, "photos", false);
    tick(&mut rig, "raw", false);
    assert!(
        defaults_note(&rig).starts_with("还没有选格式"),
        "{}",
        defaults_note(&rig)
    );
    assert!(!rig.enabled("claim"), "什么也没选，不能设");
}

#[test]
fn the_box_takes_any_format_or_extension_and_says_what_is_wrong() {
    let mut rig = Rig::defaults("");
    let extra = defaults::FIRST + PRESETS.len();
    rig.type_in(extra, "heic svg");
    assert!(rig.enabled("claim"));
    assert!(
        defaults_note(&rig).starts_with("将设成 8 种格式"),
        "{}",
        defaults_note(&rig)
    );
    rig.type_in(extra, "xyzzy");
    assert!(!rig.enabled("claim"), "不认识的词不能设");
    let note = defaults_note(&rig);
    assert!(note.contains("不认识“xyzzy”"), "{note}");
    assert_eq!(note.lines().count(), 2, "{note:?}");
    // PDF 之类只进“打开方式”，不会被设成默认
    rig.type_in(extra, "pdf");
    assert!(!rig.enabled("claim"));
    assert!(defaults_note(&rig).contains("不会被设成默认"));
    // 去掉某个格式
    rig.type_in(extra, "-gif -jpg");
    assert!(rig.enabled("claim"));
    assert!(
        defaults_note(&rig).starts_with("将设成 4 种格式"),
        "{}",
        defaults_note(&rig)
    );
}

#[test]
fn claiming_hands_the_normalized_expression_to_the_app() {
    let mut rig = Rig::defaults("");
    rig.press("claim");
    assert_eq!(rig.jobs, [Job::Claim("photos".into())]);
    // 勾上别的组合、框里再写几个：组合名在前（照表里的顺序），其余照原样，分隔统一成空格
    tick(&mut rig, "raw", true);
    tick(&mut rig, "modern", true);
    rig.type_in(defaults::FIRST + PRESETS.len(), "svg,  -gif");
    rig.press("claim");
    assert_eq!(
        rig.jobs.last(),
        Some(&Job::Claim("photos modern raw svg -gif".into()))
    );
    assert!(!rig.closed, "面板继续开着，等结果");
    // 面板自己不写文件：记住选择是 App 办的
    assert!(rig.text.is_empty(), "{}", rig.text);
}

#[test]
fn claiming_an_unreadable_selection_is_refused_by_the_panel_itself() {
    let mut rig = Rig::defaults("");
    rig.type_in(defaults::FIRST + PRESETS.len(), "xyzzy");
    rig.press("claim");
    assert!(rig.jobs.is_empty(), "读不懂的选择不交给 App");
    assert!(defaults_note(&rig).contains("不认识"));
}

#[test]
fn the_other_buttons_ask_the_app_to_restore_or_to_guide() {
    let mut rig = Rig::defaults("");
    assert!(
        !rig.enabled("restore"),
        "没有记着的原默认程序，没东西可恢复"
    );
    assert!(rig.enabled("guide"));
    rig.remember(4);
    assert!(rig.enabled("restore"));
    rig.press("restore");
    rig.press("guide");
    assert_eq!(rig.jobs, [Job::Restore, Job::Guide]);
}

#[test]
fn the_claim_button_is_never_the_default_so_enter_cannot_change_the_system() {
    let rig = Rig::defaults("");
    let Some(Field::Buttons(buttons)) = rig.tool.form.field(defaults::BUTTONS) else {
        panic!("最后一行该是按钮");
    };
    assert!(
        buttons.iter().all(|b| b.role != Role::Primary),
        "回车不该顺手就去改系统的默认程序"
    );
    assert_eq!(buttons.last().map(|b| b.role), Some(Role::Cancel));
    let ids: Vec<&str> = buttons.iter().map(|b| b.id).collect();
    assert_eq!(ids, ["claim", "restore", "guide", "close"]);
}

#[test]
fn the_result_is_shown_in_two_lines_until_the_next_change() {
    let mut rig = Rig::defaults("");
    let (state, form) = rig.tool.as_settings().expect("这是设置窗口");
    state.defaults_done(
        form,
        "已把 pikna 设成 13 个扩展名的默认程序；另有 2 个本来就是".into(),
        6,
    );
    let note = defaults_note(&rig);
    assert_eq!(
        note,
        "已把 pikna 设成 13 个扩展名的默认程序\n另有 2 个本来就是"
    );
    assert!(rig.enabled("restore"), "办完记下了 6 个，可以恢复");
    // 没有分隔的也是两行
    let (state, form) = rig.tool.as_settings().expect("这是设置窗口");
    state.defaults_done(form, "没有记着要换回的默认程序".into(), 0);
    assert_eq!(defaults_note(&rig).lines().count(), 2);
    assert!(!rig.enabled("restore"));
    // 再动选择，提示回到预览
    tick(&mut rig, "raw", true);
    assert!(
        defaults_note(&rig).starts_with("将设成"),
        "{}",
        defaults_note(&rig)
    );
}

#[test]
fn the_selection_survives_other_changes_but_follows_the_file_when_the_formats_change() {
    let mut rig = Rig::defaults("");
    tick(&mut rig, "raw", true);
    // 配置里别的设置变了：这一页没点“设为默认”的选择还在
    rig.write(&[Op::set("slideshow.loop", "false")]);
    assert!(preset_on(&rig, "raw") && preset_on(&rig, "photos"));
    // 格式本身在文件里变了（命令行或手改）：以文件为准
    rig.write(&[Op::set("default_app.formats", "design")]);
    assert!(preset_on(&rig, "design"));
    assert!(!preset_on(&rig, "raw") && !preset_on(&rig, "photos"));
    assert_eq!(rig.config().default_formats.as_deref(), Some("design"));
}

#[test]
fn the_file_changing_outside_refreshes_the_page() {
    let mut rig = Rig::defaults("");
    rig.text = "[default_app]\nformats = \"icons comic\"\n".into();
    let config = rig.config();
    rig.tool.settings_synced(&config, None);
    assert!(preset_on(&rig, "icons") && preset_on(&rig, "comic"));
    assert!(!preset_on(&rig, "photos"));
}

#[test]
fn escape_and_close_leave_the_defaults_page() {
    let mut rig = Rig::defaults("");
    rig.press("close");
    assert!(rig.closed);
    let mut rig = Rig::defaults("");
    let ev = rig.tool.form.key(FormKey::Escape, FormMods::default());
    rig.send(ev);
    assert!(rig.closed);
}

#[test]
fn the_general_page_leaves_the_default_formats_to_their_own_page() {
    let rig = Rig::new("");
    let items = rig.items();
    let at = setting_index(Setting::DefaultFormats);
    assert_eq!(items[at], (String::new(), String::new()), "常规页不列它");
    assert!(!rig.headings().contains(&"默认程序".to_string()));
    assert!(!Setting::DefaultFormats.on_general_page());
    for setting in Setting::ALL
        .iter()
        .filter(|s| **s != Setting::DefaultFormats)
    {
        assert!(setting.on_general_page(), "{}", setting.name());
    }
    // 但搜它的名字也搜不到：它不在这一页
    let mut rig = Rig::new("");
    rig.search("default_app");
    assert!(!rig.state().has_match());
}

#[test]
fn the_chosen_group_is_still_chosen_when_the_language_changes() {
    let mut rig = Rig::new("");
    let node = Node::Group(Page::General, Setting::ZoomStep.group());
    rig.node(node);
    let before = rig.rows();
    assert!(!before.is_empty());
    let config = rig.config();
    with_lang(Lang::En, || {
        rig.tool.settings_synced(&config, None);
        assert_eq!(rig.state().node(), node, "认的是原文，不随翻译变");
        assert_eq!(rig.rows().len(), before.len(), "{:?}", rig.rows());
        assert!(rig.nav().iter().any(|(name, ..)| name == node.title()));
        for (_, name) in rig.rows() {
            assert!(!has_cjk(&name), "{name}");
        }
        for (name, ..) in rig.nav() {
            assert!(!has_cjk(&name), "{name}");
        }
    });
    // 换回中文也一样
    rig.tool.settings_synced(&config, None);
    assert_eq!(rig.state().node(), node);
    assert_eq!(rig.rows(), before);
}

/// 面板上还有汉字的那几行（截短了好看）。“中文”两个字不算：语言自己的名字用它自己的语言写，
/// 英文界面里也是（见 `Pref::label`）；“画图”是用户自己起的外部工具名。
fn lines_with_chinese(rig: &Rig) -> Vec<String> {
    rig.tool
        .form
        .dump()
        .replace("中文", "")
        .replace("画图", "")
        .lines()
        .filter(|line| has_cjk(line))
        .map(|line| line.chars().take(160).collect())
        .collect()
}

#[test]
fn the_general_keys_and_tools_pages_read_in_english_without_chinese_left_over() {
    with_lang(Lang::En, || {
        let mut rig = Rig::new(ONE_TOOL);
        for page in [Page::General, Page::Keys, Page::Tools] {
            rig.page(page);
            let left = lines_with_chinese(&rig);
            assert!(left.is_empty(), "{page:?}：{left:#?}");
        }
        // 每一组也一样（“默认程序”页在 Windows 的导航树里，也在这里查）
        for node in nodes() {
            rig.node(node);
            let left = lines_with_chinese(&rig);
            assert!(left.is_empty(), "{node:?}：{left:#?}");
        }
        // 这一页在哪个系统上都建得出来，不只在有它的系统上查
        for text in ["", "[default_app]\nformats = \"photos raw svg -gif\"\n"] {
            let rig = Rig::defaults(text);
            let left = lines_with_chinese(&rig);
            assert!(left.is_empty(), "默认程序页 {text:?}：{left:#?}");
        }
    });
}

#[test]
fn the_defaults_page_reads_in_english_with_each_group_and_what_is_in_it() {
    with_lang(Lang::En, || {
        let rig = Rig::defaults("");
        for (k, preset) in PRESETS.iter().enumerate() {
            match rig.tool.form.field(defaults::FIRST + k) {
                Some(Field::Check(check)) => {
                    assert_eq!(
                        check.label,
                        format!("{} ({})", preset.label.tr(), preset.members.tr())
                    );
                    assert!(!has_cjk(&check.label), "{}", check.label);
                }
                other => panic!("{} 的勾选框丢了：{other:?}", preset.id),
            }
        }
        // 底下的提示：按这一回勾了几种说，永远两行
        let note = defaults_note(&rig);
        assert!(note.starts_with("Will be set to 6 formats ("), "{note}");
        assert_eq!(note.lines().count(), 2, "{note:?}");
    });
}

#[test]
fn the_notes_after_an_edit_read_in_english() {
    with_lang(Lang::En, || {
        let mut rig = Rig::new("");
        let label = Setting::PastePath.label();
        rig.select(setting_index(Setting::PastePath));
        rig.toggle(general::EDIT, false);
        assert_eq!(rig.note(general::NOTE), format!("{label} turned off"));
        rig.toggle(general::EDIT, true);
        assert_eq!(rig.note(general::NOTE), format!("{label} turned on"));
        rig.toggle(general::EDIT, false);
        rig.press("default");
        assert_eq!(
            rig.note(general::NOTE),
            format!("{label} restored to default")
        );
    });
}
