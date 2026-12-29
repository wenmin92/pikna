//! 设置窗口的事件：表单里发生的事（选中、编辑、点按钮）怎么变成对配置的改动，录入按键，
//! 以及配置写完（或在外面被改过）之后面板怎么跟着刷新。

use super::*;

impl State {
    pub(in super::super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        // 鼠标挪动、滚轮、没成字的按键这类“什么也没发生”的事件也会送到这里，不能算作别的操作：
        // 否则点过一次“删除”之后，鼠标稍微动一下，等着的确认就作废了
        if ev == Event::None {
            return Outcome::Stay;
        }
        let confirming = std::mem::take(&mut self.confirm);
        self.pressed = false;
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => Outcome::Stay,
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
    pub(in super::super) fn land(&mut self, form: &mut Form, landing: Landing) {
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
            if setting.kind() == Kind::Theme {
                let row = form.selected(general::EDIT);
                let (_, keys) = theme_rows(&self.catalog);
                let Some(Some(key)) = keys.get(row) else {
                    return Outcome::Stay;
                };
                self.note = tr_fmt!(
                    "{}已改为 {}",
                    setting.label(),
                    theme_value_label(&self.catalog, key)
                );
                return Outcome::Change(vec![Op::set(setting.name(), key.clone())]);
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
        // “默认”按当前预设的底表算：general 里没有 vieas 的默认行，反之亦然
        let defaults = Keymap::defaults_for(self.keymap.preset());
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
        let defaults: Vec<String> = Keymap::defaults_for(self.keymap.preset())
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
    pub(in super::super) fn capture(
        &mut self,
        form: &mut Form,
        key: &Key,
        trigger: Option<Trigger>,
    ) {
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
    pub(in super::super) fn synced(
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
