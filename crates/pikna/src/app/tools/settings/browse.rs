//! 设置窗口的搜索与分组：搜索框里的词怎么筛、两页列表里列哪些行、导航树上每个节点写着命中几处。

use super::*;

impl State {
    /// `haystacks` 里是否能找到搜索框里的每个词（空格隔开，不分大小写）。
    pub(super) fn found_in(&self, haystacks: &[&str]) -> bool {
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
            let value = shown_value(&self.catalog, *setting, &current);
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
                let about = action.about();
                let mut haystacks = vec![short.as_str(), about.as_ref(), action.name(), title.tr()];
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
    pub(super) fn rows(&self) -> Vec<Row> {
        match self.page {
            Page::General => self.general_rows(self.group),
            Page::Keys => self.key_rows(self.group),
            Page::Tools | Page::Defaults => Vec::new(),
        }
    }

    /// 外部工具里命中搜索的（序号），没有搜索词就是全部。
    pub(super) fn tool_hits(&self) -> Vec<usize> {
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
    pub(super) fn node(&self) -> Node {
        match self.group {
            Some(group) => Node::Group(self.page, group),
            None => Node::Page(self.page),
        }
    }

    /// 搜索在 `node` 下命中几处。
    pub(super) fn hits(&self, node: Node) -> usize {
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
    pub(super) fn show_nav(&self, form: &mut Form) {
        let at = nodes()
            .iter()
            .position(|n| *n == self.node())
            .unwrap_or_default();
        form.set_items(NAV, self.nav_items());
        form.set_selected(NAV, at);
    }

    /// 当前页选中的条目。
    pub(super) fn entry(&self) -> usize {
        match self.page {
            Page::General => self.general,
            Page::Keys => self.command,
            Page::Tools => self.tool,
            Page::Defaults => 0,
        }
    }

    /// 列表里第几行放着条目 `entry`（被搜索筛掉了就没有）。
    #[cfg(test)]
    pub(super) fn row_of(&self, entry: usize) -> Option<usize> {
        self.rows().iter().position(|r| *r == Row::Entry(entry))
    }

    /// 选中该落在列表的哪一行：选中的条目所在的行；它被筛掉了，就是第一个条目。
    pub(super) fn selected_row(rows: &[Row], entry: usize) -> usize {
        rows.iter()
            .position(|r| *r == Row::Entry(entry))
            .or_else(|| rows.iter().position(|r| matches!(r, Row::Entry(_))))
            .unwrap_or(0)
    }

    /// 把 `rows` 做成列表里的项：标题、名字加上右边的现状（常规页是值，快捷键页是按键：
    /// 命令的叫法同命令面板里的，按键写成人话，放得下几个写几个）。
    /// 一行也没有（搜索什么都没找到）时放一行说明。
    pub(super) fn list_items(&self, rows: &[Row]) -> Vec<Item> {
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
                            &shown_value(&self.catalog, setting, &setting.current(&self.config)),
                        )
                    }
                    // 按键之间隔两个空格（同 `pikna keys`）：用逗号隔会和按键本身的逗号混在一起（`Ctrl+,`）
                    _ => Item::new(&name_of(FIXED[k]), &keys_hint(&self.named[k])),
                },
            })
            .collect()
    }

    /// 搜索有结果吗（没结果时下面的编辑区没有对象，要停用）。
    pub(super) fn has_match(&self) -> bool {
        self.rows().iter().any(|r| matches!(r, Row::Entry(_)))
    }
}
