//! 设置窗口各页的内容：每一页有哪些字段、换页时怎么重建，以及输入之后底下的提示与按钮的可用状态。

use super::*;

impl State {
    /// 窗口里的全部字段：顶栏的搜索框、左边的导航树（里面的内容由 [`State::show_nav`] 填），再是正文。
    pub(super) fn fields(&self) -> Vec<Field> {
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
            Kind::Theme => {
                let (items, _) = theme_rows(&self.catalog);
                Field::list_of(items, theme_row(&self.catalog, &current), THEME_ROWS)
                    .with_full_height()
            }
            Kind::Choice => {
                let choices = setting.choices();
                let names: Vec<&str> = choices.iter().map(|choice| choice.label).collect();
                Field::choice(tr("值"), &names, picked)
            }
        };
        let mut buttons = Vec::new();
        // 开关与选项一拨、一选就生效，用不着“应用”
        if !matches!(setting.kind(), Kind::Bool | Kind::Choice | Kind::Theme) {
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
    pub(super) fn command_now(&self) -> String {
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
        let what = beyond_name(&name_of(action), &action.about());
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
    pub(super) fn tool_items(&self) -> Vec<Item> {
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
    pub(super) fn show_general(&self, form: &mut Form) {
        let (about, edit, buttons) = self.general_detail();
        form.set_text(general::ABOUT, &about);
        form.set_field(general::EDIT, edit);
        form.set_field(general::BUTTONS, buttons);
    }

    /// 把外部工具页的三个输入框换成选中的那个工具的内容。
    pub(super) fn fill_tool(&self, form: &mut Form) {
        let (name, run, key) = self.tool_texts();
        form.set_text(tools::NAME, &name);
        form.set_text(tools::RUN, &run);
        form.set_text(tools::KEY, &key);
    }

    /// 配置变了之后让面板跟上：列表里的说明、选中项的文字。
    pub(super) fn sync(&self, form: &mut Form) {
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
                    Kind::Theme => {
                        let (items, _) = theme_rows(&self.catalog);
                        form.set_items(general::EDIT, items);
                        form.set_selected(general::EDIT, theme_row(&self.catalog, &current));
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
    pub(super) fn refilter(&mut self, form: &mut Form) {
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
    pub(super) fn go(&mut self, form: &mut Form, node: Node, focus: usize) {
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
    pub(super) fn refresh(&self, form: &mut Form) {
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
            Kind::Bool | Kind::Choice | Kind::Theme => None,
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
                tr_fmt!(
                    "默认值：{}",
                    shown_value(&self.catalog, setting, &setting.default_value())
                )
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
}
