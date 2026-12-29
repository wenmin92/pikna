//! 命令面板（默认 Ctrl+Shift+P）：把全部命令列成一张表，键入几个字就筛，回车执行。
//!
//! 命令很多，菜单里翻起来慢，快捷键又记不住：这里什么都能搜——名称、说明、配置里的命令名
//! （如 `rotate-left`）、所属的组，以及绑着的键（如 `Ctrl+S`）；空格隔开几个词表示都要有，
//! 名称开头对上的排在前面。不筛的时候先列最近执行过的，再按组列出全部命令；
//! 每一行右边是它现在的快捷键（用户改过的按改过的算）。
//! 现在用不了的命令（没有图、这张图不适用、有面板开着……）也列着，只是灰着，选中它时说明原因，
//! 免得人以为是没有这个功能。
//!
//! 面板只管挑；真的去执行（要事件循环）是 `App` 的事，见 [`Outcome::Run`]。
//!
//! 焦点在名字框里时，上下键与翻页键照样挪动下面的列表（见 [`Tool::steer`]），
//! 和文件列表面板（[`super::files`]）一样；回车、“执行”或双击一行，执行选中的命令。

use super::{Outcome, Tool};
use crate::app::actions::disabled_reason;
use crate::config::{ToolSpec, MAX_TOOLS};
use crate::guide;
use crate::i18n::{lang, list_sep, n_, tr, tr_fmt, Lang, Msg};
use crate::keymap::{Keymap, GROUPS};
use crate::ui::form::layout::{fits, listed, wrapped};
use crate::ui::form::{Button, Event, Field, Form, Item, Role};
use crate::ui::toolbar::{Action, Look};
use crate::view::ZOOM_PRESETS;

// 表单里各字段的位置（与文件列表面板相同：两个面板共用名字框与列表的键盘处理）。
pub(super) const QUERY: usize = 0;
pub(super) const LIST: usize = 1;
const DETAIL: usize = 2;

const _: () = assert!(QUERY == super::files::QUERY && LIST == super::files::LIST);

/// 面板的宽度（紧凑字号的倍数）。
const WIDTH_EM: f32 = 32.0;
/// 说明折行时可用的宽度：面板宽度扣掉两侧留白。
const WRAP_EM: f32 = WIDTH_EM - 3.0;
/// 列表露出几行。
const ROWS: usize = 14;
/// 名字框最多容纳的字符数。
const QUERY_CHARS: usize = 80;
/// 说明区固定几行：选中不同的命令时面板的高度不能跳。
const DETAIL_LINES: usize = 3;
/// 不筛的时候“最近用过”一栏最多列几个。
const RECENT_SHOWN: usize = 5;
/// 命令的名称在这么多个字以内就整句当名称；更长的只取标题那一段（见 [`title_of`]）。
const SHORT_TITLE: usize = 14;
/// 同上，英文界面里的字符数。
const SHORT_TITLE_EN: usize = 36;

/// “外部工具”这一组的名字（命令表里没有，工具是用户配的）。
const TOOLS_GROUP: Msg = n_("外部工具");

/// 一条命令：列表里的一行，以及选中它时说明区里要写的东西。
pub(super) struct Entry {
    pub(super) action: Action,
    /// 列表里的名称。
    title: String,
    /// 所属的组（命令表里的分组名）。
    group: &'static str,
    /// 配置文件里的命令名。
    command: &'static str,
    /// 一句话说明。
    about: String,
    /// 绑着的全部触发，显示用的写法（`Ctrl+S`、滚轮向上）：不带修饰键的在前，其中鼠标与滚轮在键盘前（见 [`guide::trigger_names`]）。
    keys: Vec<String>,
    /// 列表右边显示的那个快捷键（菜单里显示的也是它）。
    hint: String,
    /// 现在用不了的原因；能用是 `None`。
    unavailable: Option<String>,
    /// 筛选用：名称、组、命令名、说明与全部触发的写法，都转成了小写。
    folded: Folded,
}

/// [`Entry`] 里供筛选的各段文字（小写）。
struct Folded {
    title: String,
    group: String,
    command: String,
    about: String,
    keys: String,
}

impl Entry {
    fn new(
        action: Action,
        group: &'static str,
        title: String,
        about: String,
        look: &Look,
        keymap: &Keymap,
    ) -> Entry {
        let triggers = keymap.triggers_of(action);
        let keys = guide::trigger_names(&triggers);
        // 鼠标与滚轮的触发也能按配置文件里的写法搜（`mouse:middle`）
        let searchable: Vec<String> = triggers
            .iter()
            .flat_map(|t| t.label().into_iter().chain([t.spec()]))
            .collect();
        let hint = keymap.hint(action).unwrap_or_default();
        // 固定的缩放档只在菜单与这里有，配置里没有它的命令名
        let command = match action {
            Action::ZoomTo(_) | Action::EditMenu(_) => "",
            _ => action.name(),
        };
        let unavailable = (!look.enabled(action)).then(|| why_not(action, look));
        let folded = Folded {
            title: title.to_lowercase(),
            group: group.to_lowercase(),
            command: command.to_lowercase(),
            about: about.to_lowercase(),
            keys: searchable.join(" ").to_lowercase(),
        };
        Entry {
            action,
            title,
            group,
            command,
            about,
            keys,
            hint,
            unavailable,
            folded,
        }
    }

    /// 现在能用吗。
    pub(super) fn available(&self) -> bool {
        self.unavailable.is_none()
    }

    /// 这条命令对着这些词排第几：越小越靠前；有一个词对不上就是 `None`。
    /// 名称开头对上的最好，其次是名称里、命令名里、组名里、按键里，最后才是说明里。
    fn rank(&self, terms: &[String]) -> Option<u32> {
        let f = &self.folded;
        let mut total = 0;
        for term in terms {
            let term = term.as_str();
            total += if f.title.starts_with(term) {
                0
            } else if f.title.contains(term) {
                1
            } else if f.command.contains(term) {
                2
            } else if f.group.contains(term) {
                3
            } else if f.keys.contains(term) {
                4
            } else if f.about.contains(term) {
                5
            } else {
                return None;
            };
        }
        Some(total)
    }

    /// 说明区的头一行，永远只占一行：组、按键，最后才是命令名。按键用“、”隔开（有的键本身就是“←”“→”，
    /// 用空格隔开会读成“A ← B”），放不下的用“…”代替；命令名是写配置文件的人才用得上的，整个放得下才放。
    fn head(&self) -> String {
        let head = if self.keys.is_empty() {
            self.group.to_string()
        } else {
            let lead = format!("{} · ", self.group);
            listed(&lead, &self.keys, list_sep(), WRAP_EM, 1).remove(0)
        };
        let with_command = format!("{head} · {}", self.command);
        if self.command.is_empty() || head.ends_with('…') || !fits(&with_command, WRAP_EM) {
            head
        } else {
            with_command
        }
    }

    /// 选中这条命令时说明区的内容：来历（组、按键、命令名），再是一句话说明或用不了的原因；
    /// 凑足 [`DETAIL_LINES`] 行。命令名是写配置文件的人才用得上的，排在最后：行放不下时先被截掉。
    fn detail(&self) -> String {
        let mut lines: Vec<String> = vec![self.head()];
        let body = match &self.unavailable {
            Some(why) => tr_fmt!("现在不能用：{why}", why = why),
            None => beyond_name(&self.title, &self.about),
        };
        lines.extend(wrapped(&body, WRAP_EM).lines().map(str::to_string));
        lines.truncate(DETAIL_LINES);
        lines.resize(DETAIL_LINES, " ".to_string());
        lines.join("\n")
    }
}

/// 说不出具体原因时的泛泛一句（各命令的条件见 [`Look::enabled`]，常见的都在 [`why_not`] 里各有说法）。
const UNSPECIFIC_WHY: Msg = n_("这张图现在用不了它（不适用于这个文件）");

/// 命令用不了时该说的原因：先用界面上已有的说法（见 [`disabled_reason`]，画廊开着时也在里面），
/// 没有的就按命令各自的条件说（条件见 [`Look::enabled`]），实在对不上才泛泛地说。
fn why_not(action: Action, look: &Look) -> String {
    if let Some(why) = disabled_reason(action, look) {
        return why.to_string();
    }
    if !look.has_picture {
        return tr("还没有打开图像").to_string();
    }
    let why = match action {
        Action::Prev | Action::Next | Action::First | Action::Last | Action::Slideshow => {
            tr("这里只有一张图，没有别的可转到")
        }
        Action::Undo => tr("还没有可撤销的改动"),
        Action::Redo => tr("没有可重做的改动（撤销之后才有）"),
        Action::Pause if look.paged => tr("多页文档的页只能手动翻，没有播放可暂停"),
        Action::Pause => tr("这张图不是动画"),
        Action::FramePrev | Action::FrameNext => tr("这张图只有一帧：不是动画，也不是多页文档"),
        Action::OnTop => tr("这个窗口系统不让程序自己置顶"),
        Action::CenterWindow => tr("全屏时窗口占满整块屏幕，没有位置可挪"),
        // 要有磁盘上的文件：粘贴来的图没有
        Action::Reveal
        | Action::Properties
        | Action::Convert
        | Action::SortName
        | Action::SortReverse
        | Action::Tool(_) => tr("粘贴来的图没有对应的文件，请先“另存为”"),
        // 要是磁盘上的独立文件：压缩包里的页、粘贴来的图都不是
        Action::CopyFile
        | Action::CutFile
        | Action::Delete
        | Action::Rename
        | Action::BatchRename
        | Action::SortDate
        | Action::SortSize
        | Action::SortExt
        | Action::SortCreated
        | Action::SortTaken
        | Action::SortRandom => tr("压缩包里的页、粘贴来的图不是磁盘上的独立文件"),
        _ => UNSPECIFIC_WHY.tr(),
    };
    why.to_string()
}

/// 排序命令的说明都以这个开头，光取标题分不开它们。
const SORT_PREFIX: Msg = n_("翻页顺序：");

/// 从一句说明里取出命令的名称：括号里的是补充，不算；说明多半写成“标题：详情”，取标题；
/// 本身就短的整句当名称；排序命令要带上“按什么排”（标题都是“翻页顺序”）。
/// 切分用的标点各语言不一样：中文是全角的括号、冒号与逗号；英文是半角的（括号前有空格），
/// 还把分号当作标题的结尾；“够短”的字数英文也放宽些（一个词比一个汉字长）。
fn title_of(about: &str) -> String {
    let (paren, ends, short): (&str, &[char], usize) = match lang() {
        Lang::Zh => ("（", &['：', '，'], SHORT_TITLE), // i18n: keep
        Lang::En => (" (", &[':', ',', ';'], SHORT_TITLE_EN),
    };
    let about = about.split(paren).next().unwrap_or(about).trim();
    if about.chars().count() <= short || about.starts_with(SORT_PREFIX.tr()) {
        return about.to_string();
    }
    let cut = about.find(ends).unwrap_or(about.len());
    about[..cut].trim().to_string()
}
/// 命令在列表里的名称：清单（操作一览）里有短名就用它，否则从说明里取。
/// 设置窗口的“快捷键”页也用它，同一个命令在两处的叫法一样。
pub(super) fn name_of(action: Action) -> String {
    // 清单里它叫“这一页”（指清单本身），在这里要说清是什么
    if action == Action::Help {
        return tr("操作一览").to_string();
    }
    guide::short_name(action).map_or_else(|| title_of(&action.about()), str::to_string)
}

/// 一句话说明里名称没有说到的部分：说明多半写成“标题：详情”，名称取的是标题，名称旁边再念一遍标题只是占地方；
/// 整句就是名称（“放大”）的，没有什么可补充，返回空；别的情况原样返回。
pub(super) fn beyond_name(name: &str, about: &str) -> String {
    let Some(rest) = about.strip_prefix(name) else {
        return about.to_string();
    };
    if rest.is_empty() {
        return String::new();
    }
    // 名称后面紧跟冒号、逗号、分号，才是“标题：详情”；紧跟别的（括号、字）不动
    let Some(detail) = rest.strip_prefix(['：', '，', ':', ',', ';']) else {
        return about.to_string();
    };
    let detail = detail.trim_start();
    // 英文的详情接在冒号后面是小写开头，单拎出来要大写
    let mut chars = detail.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
        }
        _ => detail.to_string(),
    }
}

/// 全部命令，按命令表的分组排好；`look` 是打开面板之前的现状（面板一开，大多数命令都会因“有面板开着”而灰掉）。
pub(super) fn entries(look: &Look, keymap: &Keymap, tools: &[ToolSpec]) -> Vec<Entry> {
    let mut out = Vec::new();
    for &(title, actions) in GROUPS {
        let group = title.tr();
        for &action in actions {
            out.push(Entry::new(
                action,
                group,
                name_of(action),
                action.about().to_string(),
                look,
                keymap,
            ));
        }
        // 固定的几档缩放排在“缩放与视图”的末尾：菜单的“缩放到”里有，但没有命令名可绑键
        if title == n_("缩放与视图") {
            for (n, zoom) in ZOOM_PRESETS.iter().enumerate() {
                let percent = (zoom * 100.0).round() as i64;
                out.push(Entry::new(
                    Action::ZoomTo(n as u8),
                    group,
                    tr_fmt!("缩放到 {percent}%", percent = percent),
                    tr_fmt!("缩放到固定的 {percent}%", percent = percent),
                    look,
                    keymap,
                ));
            }
        }
    }
    // 外部工具：名字是用户起的
    for (n, tool) in tools.iter().take(MAX_TOOLS).enumerate() {
        let action = Action::Tool(n as u8);
        out.push(Entry::new(
            action,
            TOOLS_GROUP.tr(),
            tool.name.clone(),
            tr_fmt!("启动外部工具“{}”", tool.name),
            look,
            keymap,
        ));
    }
    out
}

/// 列表里的一行：分组标题，或第几条命令。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Heading(String),
    Command(usize),
}

pub(super) struct State {
    entries: Vec<Entry>,
    /// 眼下列出的各行，与表单里列表的各项一一对应。
    rows: Vec<Row>,
    /// 最近执行过的命令，最近的在前。
    recent: Vec<Action>,
}

/// 名字框里的词：不分大小写，空格隔开，都要对上。
fn terms_of(typed: &str) -> Vec<String> {
    typed.split_whitespace().map(str::to_lowercase).collect()
}

impl State {
    /// 眼下该列的各行：没有词就是“最近用过”加按组排好的全部；有词就是对得上的，对得最好的在前
    /// （一样好的保持命令表里的先后）。
    fn rows_for(&self, typed: &str) -> Vec<Row> {
        let terms = terms_of(typed);
        if terms.is_empty() {
            return self.grouped();
        }
        let mut ranked: Vec<(u32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.rank(&terms).map(|r| (r, i)))
            .collect();
        ranked.sort_by_key(|&(rank, i)| (rank, i));
        ranked.into_iter().map(|(_, i)| Row::Command(i)).collect()
    }

    /// 不筛的时候：先是“最近用过”，再是各组（最近用过的不再重复出现）。
    fn grouped(&self) -> Vec<Row> {
        let recent: Vec<usize> = self
            .recent
            .iter()
            .filter_map(|a| self.entries.iter().position(|e| e.action == *a))
            .take(RECENT_SHOWN)
            .collect();
        let mut rows = Vec::with_capacity(self.entries.len() + 8);
        if !recent.is_empty() {
            rows.push(Row::Heading(tr("最近用过").to_string()));
            rows.extend(recent.iter().map(|&i| Row::Command(i)));
        }
        let mut group: Option<&str> = None;
        for (i, entry) in self.entries.iter().enumerate() {
            if recent.contains(&i) {
                continue;
            }
            if group != Some(entry.group) {
                group = Some(entry.group);
                rows.push(Row::Heading(entry.group.to_string()));
            }
            rows.push(Row::Command(i));
        }
        rows
    }

    fn items(&self, rows: &[Row]) -> Vec<Item> {
        rows.iter()
            .map(|row| match row {
                Row::Heading(name) => Item::heading(name),
                Row::Command(i) => {
                    let e = &self.entries[*i];
                    if e.available() {
                        Item::new(&e.title, &e.hint)
                    } else {
                        Item::dimmed(&e.title, &e.hint)
                    }
                }
            })
            .collect()
    }

    /// 列表里选中的那一行对着的命令。
    fn selected_entry(&self, form: &Form) -> Option<&Entry> {
        match self.rows.get(form.selected(LIST))? {
            Row::Command(i) => self.entries.get(*i),
            Row::Heading(_) => None,
        }
    }

    /// 选中的命令变了（或列表重列了）：说明区与“执行”按钮跟着变。
    fn show_selected(&self, form: &mut Form) {
        match self.selected_entry(form) {
            Some(entry) => {
                let detail = entry.detail();
                let go = entry.available();
                form.set_text(DETAIL, &detail);
                form.set_enabled("go", go);
            }
            None => {
                let mut lines = vec![" ".to_string(); DETAIL_LINES];
                if self.rows.is_empty() {
                    lines[0] = tr("没有对得上的命令").to_string();
                }
                form.set_text(DETAIL, &lines.join("\n"));
                form.set_enabled("go", false);
            }
        }
    }

    /// 名字框里的词变了：按它重新列，选中第一条命令。
    fn refilter(&mut self, form: &mut Form) {
        let typed = form.input(QUERY).to_string();
        self.rows = self.rows_for(&typed);
        form.set_items(LIST, self.items(&self.rows));
        form.set_selected(LIST, 0);
        self.show_selected(form);
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => {}
            Event::Changed(QUERY) => self.refilter(form),
            Event::Changed(LIST) => self.show_selected(form),
            Event::Changed(_) => {}
            Event::Button("go") => {
                if let Some(entry) = self.selected_entry(form) {
                    if entry.available() {
                        return Outcome::Run(entry.action);
                    }
                }
            }
            // 词还在名字框里时，Esc 先把它清掉，再按一下才关面板（和文件列表、设置窗口的搜索框一样）
            Event::Cancel | Event::Button("close") => {
                if form.focused() == Some(QUERY) && !form.input(QUERY).is_empty() {
                    form.set_text(QUERY, "");
                    self.refilter(form);
                } else {
                    return Outcome::Close;
                }
            }
            Event::Button(_) => {}
        }
        Outcome::Stay
    }
}

/// 打开面板：`entries` 是全部命令（见 [`entries`]），`recent` 是最近执行过的，最近的在前。
pub(super) fn open(entries: Vec<Entry>, recent: Vec<Action>) -> Tool {
    let mut state = State {
        entries,
        rows: Vec::new(),
        recent,
    };
    state.rows = state.grouped();
    let mut form = Form::new(
        tr("命令面板"),
        vec![
            Field::input(tr("命令"), "", QUERY_CHARS)
                .with_hint(tr("名称、命令名或按键，如 旋转、crop")),
            Field::list_of(state.items(&state.rows), 0, ROWS).with_full_height(),
            Field::text(&[" "; DETAIL_LINES].join("\n")),
            Field::buttons(vec![
                Button::new("go", tr("执行"), Role::Primary),
                Button::new("close", tr("关闭"), Role::Cancel),
            ]),
        ],
    );
    form.set_compact(true);
    form.set_width(WIDTH_EM);
    state.show_selected(&mut form);
    Tool::new(form, super::State::Palette(state))
}

impl Tool {
    /// 开着的是命令面板。
    pub(super) fn is_palette(&self) -> bool {
        matches!(self.state, super::State::Palette(_))
    }
}

#[cfg(test)]
mod tests;
