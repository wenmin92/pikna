//! 空窗口里的欢迎卡片接进窗口：写什么字（按现在的键位与界面语言）、指针停在哪、点了做什么。
//! 排布与绘制在 [`crate::ui::welcome`]。

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

use super::{App, Pending, DONE_FLASH, FAILED_FLASH};
use crate::config::DEFAULT_RECENT_FILES;
use crate::i18n::{tr, tr_fmt};
use crate::keymap::{Button, DragRole, Keymap, Mods, Trigger};
use crate::platform::appicon;
use crate::ui::canvas::Canvas;
use crate::ui::overlay::Tone;
use crate::ui::text::Text;
use crate::ui::toolbar::Action;
use crate::ui::welcome::{self as card, Content, Hit, Layout, Look, Recent};

/// 卡片上最多列几个最近打开的文件（状态文件里记得更多，窗口里露这几个）。
const RECENT_SHOWN: usize = 5;

/// 卡片上写的字：拥有所有权的一份，随后借成 [`Content`]。
pub(super) struct Words {
    lead: &'static str,
    open: &'static str,
    /// “打开”现在的快捷键。
    open_key: Option<String>,
    recent_title: &'static str,
    recent_clear: &'static str,
    /// 最近打开的几项，从新到旧：各自显示的名字，与点中它要打开的完整路径（两个一一对应）。
    recent_labels: Vec<String>,
    recent_paths: Vec<String>,
    /// 键位预设的一问（这一轮运行要问才有）：引子与两个按钮各自的字。
    preset: Option<PresetWords>,
    tips: Vec<String>,
}

/// 键位预设那一问的字：全是翻译来的静态字。
pub(super) struct PresetWords {
    caption: &'static str,
    general_name: &'static str,
    general_desc: &'static str,
    vieas_name: &'static str,
    vieas_desc: &'static str,
}

/// 路径的末一段（文件或文件夹的名字）；没有末一段（根目录）就是整个路径。
pub(super) fn short_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// 上一级文件夹的名字加文件名：`海边 › sunset.jpg`；没有上一级（根目录）就只有文件名。
fn with_parent(path: &str) -> String {
    let name = short_name(path);
    match Path::new(path).parent() {
        Some(dir) if !dir.as_os_str().is_empty() => {
            let parent = dir.file_name().map_or_else(
                || dir.display().to_string(),
                |parent| parent.to_string_lossy().into_owned(),
            );
            format!("{parent} › {name}")
        }
        _ => name,
    }
}

/// 最近打开各项显示的名字：就是文件名；同一屏里有重名的，写成“上一级 › 文件名”；这样还有重名，
/// 就写完整路径（路径各不相同，总分得开）。名字太长放不下的由卡片省略中间。
fn recent_labels(paths: &[String]) -> Vec<String> {
    let mut labels: Vec<String> = paths.iter().map(|p| short_name(p)).collect();
    let wider: [fn(&str) -> String; 2] = [with_parent, |path| path.to_owned()];
    for widen in wider {
        let seen = labels.clone();
        for (i, path) in paths.iter().enumerate() {
            if seen.iter().filter(|label| **label == seen[i]).count() > 1 {
                labels[i] = widen(path);
            }
        }
    }
    labels
}

/// “键：作用”，提示里的每一小条都是这个写法。
fn pair(key: &str, what: &str) -> String {
    tr_fmt!("{key}：{what}", key = key, what = what)
}

/// 一个按键拖动时做的事：没有拖动角色（或不是能拖的键）就不写。
fn drag_tip(keymap: &Keymap, button: Button) -> Option<String> {
    let key = match button {
        Button::Left => tr("左键拖动"),
        Button::Right => tr("右键拖动"),
        Button::Middle | Button::Back | Button::Forward => return None,
    };
    let what = match keymap.drag(button) {
        DragRole::MoveWindow => tr("移动窗口"),
        DragRole::Pan => tr("平移图像"),
        DragRole::ZoomRegion => tr("框选放大"),
        DragRole::Nothing => return None,
    };
    Some(pair(key, what))
}

/// Alt+左键拖动总是移窗口（硬编码）：左键拖动本来就是它时不必再写；不是它时
/// （比如 general 预设里左键拖动是平移）写出来，不然新人找不到挪窗口的办法。
fn alt_drag_tip(keymap: &Keymap) -> Option<String> {
    // 左键是平移或框选放大时写；本来就是移窗口不必重复，被特意关掉（none）时不添噪音——
    // 操作一览（F1）里那一行总是列着，那里才是全量的说法
    matches!(
        keymap.drag(Button::Left),
        DragRole::Pan | DragRole::ZoomRegion
    )
    .then(|| pair(tr("Alt+左键拖动"), tr("移动窗口")))
}

/// 弹出菜单：右键点一下，或者（右键没绑它时）它的快捷键；都没有就不写。
fn menu_tip(keymap: &Keymap) -> Option<String> {
    let right_click = Trigger::Click(Button::Right, Mods::NONE);
    let what = tr("菜单");
    if keymap.get(&right_click) == Some(Action::ShowMenu) {
        return Some(pair(tr("右键"), what));
    }
    keymap.hint(Action::ShowMenu).map(|key| pair(&key, what))
}

/// 把写得出来的几小条连成一行（中间一个圆点）；一条也没有就是 `None`。
fn row(parts: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

impl Words {
    /// 按现在的键位写：`toolbar` 是设置里有没有开“碰到顶边弹出工具栏”；`recent` 是记着的
    /// 最近打开的路径（从新到旧，设置里关了就传空的），只列前几个。
    pub(super) fn new(keymap: &Keymap, toolbar: bool, recent: &[String], ask: bool) -> Words {
        let tips = [
            row([
                drag_tip(keymap, Button::Left),
                // 右键与左键角色一样时（general 预设里都是平移）不必重复写
                (keymap.drag(Button::Right) != keymap.drag(Button::Left))
                    .then(|| drag_tip(keymap, Button::Right))
                    .flatten(),
                alt_drag_tip(keymap),
            ]),
            row([
                toolbar.then(|| pair(tr("指针碰到顶边"), tr("工具栏"))),
                menu_tip(keymap),
            ]),
            row([
                keymap
                    .hint(Action::Help)
                    .map(|key| pair(&key, tr("操作一览"))),
                keymap.hint(Action::Close).map(|key| pair(&key, tr("退出"))),
            ]),
        ];
        let recent = &recent[..recent.len().min(RECENT_SHOWN)];
        let preset = ask.then(|| PresetWords {
            caption: tr("第一次用：键位习惯选哪套？以后可在设置里改。"),
            general_name: tr("通用"),
            general_desc: tr("左键拖动平移\n双击全屏"),
            vieas_name: tr("Vieas 式"),
            vieas_desc: tr("左键拖动窗口\n右键拖动平移"),
        });
        Words {
            lead: tr("把图片、文件夹或压缩包拖进窗口，或者"),
            open: tr("打开图片…"),
            open_key: keymap.hint(Action::Open),
            recent_title: tr("最近打开"),
            recent_clear: tr("清除"),
            recent_labels: recent_labels(recent),
            recent_paths: recent.to_vec(),
            preset,
            tips: tips.into_iter().flatten().collect(),
        }
    }

    fn content(&self) -> Content<'_> {
        Content {
            title: "pikna",
            lead: self.lead,
            open: self.open,
            open_key: self.open_key.as_deref(),
            recent: Recent {
                title: self.recent_title,
                clear: self.recent_clear,
                items: &self.recent_labels,
            },
            preset: self.preset.as_ref().map(|p| card::PresetAsk {
                caption: p.caption,
                general_name: p.general_name,
                general_desc: p.general_desc,
                vieas_name: p.vieas_name,
                vieas_desc: p.vieas_desc,
            }),
            tips: &self.tips,
        }
    }
}

/// 卡片在窗口里的状态：指针的悬停与按下、上一次画出来的排布（点击对着它判断）、缩好的图标。
#[derive(Default)]
pub(super) struct State {
    look: Look,
    layout: Option<Layout>,
    /// 画那一遍用的正文字号：无障碍树报各行的真实高度要用它（排布只记了标题与提示两档）。
    em: u32,
    icon: Option<(usize, Vec<u32>)>,
    /// 上一次画出来的“最近打开”各行对应的路径：点哪一行就打开哪个，对着画出来的认，
    /// 不对着此刻记着的名单（两者之间名单若变了，点的就不是眼睛看到的那一行）。
    paths: Vec<String>,
}

impl State {
    /// The painted card as accessibility data, or nothing while no card is on
    /// screen. Everything is copied out of the cached layout — the tree says
    /// exactly what the paint said, line positions included.
    #[cfg_attr(
        not(all(feature = "a11y", any(windows, target_os = "macos"))),
        allow(dead_code)
    )]
    pub(super) fn a11y_snap(&self) -> Option<crate::a11y::WelcomeSnap> {
        use crate::a11y::{WelcomeLine, WelcomePreset, WelcomeRecents, WelcomeSnap};
        let layout = self.layout.as_ref()?;
        let em = self.em as i32;
        let line = |l: &crate::ui::welcome::Line, h: i32| WelcomeLine {
            text: l.s.clone(),
            x: l.x,
            y: l.y,
            h,
        };
        let rect = |r: crate::ui::welcome::Rect| (r.x, r.y, r.w, r.h);
        let body = |l: &crate::ui::welcome::Line| line(l, em);
        let preset = layout.preset.as_ref().map(|p| {
            let btn = |b: &crate::ui::welcome::PresetButton| {
                (
                    rect(b.rect),
                    b.name.s.clone(),
                    b.desc.first().map(|d| d.s.clone()).unwrap_or_default(),
                )
            };
            WelcomePreset {
                caption: p.caption.iter().map(&body).collect(),
                general: btn(&p.general),
                vieas: btn(&p.vieas),
            }
        });
        let recents = layout.recents.as_ref().map(|r| WelcomeRecents {
            title: line(&r.title, layout.tip_em as i32),
            clear: (rect(r.clear_rect), r.clear.s.clone()),
            rows: r
                .rows
                .iter()
                .map(|row| (rect(row.rect), row.label.s.clone()))
                .collect(),
        });
        Some(WelcomeSnap {
            rect: rect(layout.card),
            title: line(&layout.title, layout.title_em as i32),
            lead: layout.lead.iter().map(body).collect(),
            open: (rect(layout.button), layout.button_label.clone()),
            preset,
            recents,
            tips: layout
                .tips
                .iter()
                .map(|l| line(l, layout.tip_em as i32))
                .collect(),
        })
    }
}

impl State {
    /// 画卡片。画下了返回真；窗口太小放不下就返回假，调用方改用只有文字的说明。
    /// `live` 是此刻指针能不能操作它（别的东西盖着窗口时不亮悬停与按下）。
    pub(super) fn paint(
        &mut self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        words: &Words,
        live: bool,
    ) -> bool {
        let content = words.content();
        let win = (c.w as i32, c.h as i32);
        let Some(mut layout) = card::layout(text, em, win, &content, true) else {
            self.layout = None;
            return false;
        };
        if let Some(icon) = layout.icon {
            if self.icon_pixels(icon.w as usize).is_none() {
                // 内嵌的图标解不开（不该发生）：不画图标，按没有图标重排一遍
                match card::layout(text, em, win, &content, false) {
                    Some(plain) => layout = plain,
                    None => {
                        self.layout = None;
                        return false;
                    }
                }
            }
        }
        let look = if live { self.look } else { Look::default() };
        let icon = layout.icon.and_then(|r| self.icon_pixels(r.w as usize));
        card::draw(c, text, em, &layout, &content, look, icon);
        self.em = em;
        self.layout = Some(layout);
        self.paths.clone_from(&words.recent_paths);
        true
    }

    /// 缩成 `side`×`side` 的图标；同一个边长只缩一次。
    fn icon_pixels(&mut self, side: usize) -> Option<&[u32]> {
        if self.icon.as_ref().is_none_or(|(s, _)| *s != side) {
            self.icon = appicon::pixels(side).map(|px| (side, px));
        }
        self.icon.as_ref().map(|(_, px)| px.as_slice())
    }

    /// 上一次画出来的卡片上有没有键位预设那一问（露面即写“问过了”用的，见 app 的绘制）。
    pub(super) fn preset_showing(&self) -> bool {
        self.layout
            .as_ref()
            .is_some_and(|layout| layout.preset.is_some())
    }

    /// 不再有画着的卡片（窗口里有图了、在载入、出了错……）：点击不再对着旧的排布。
    pub(super) fn hide(&mut self) {
        self.layout = None;
        self.paths.clear();
        self.look = Look::default();
    }

    /// 悬停与按下都作废（指针离开了窗口，或菜单、对话框接管了指针）。
    pub(super) fn forget_pointer(&mut self) {
        self.look = Look::default();
    }
}

impl App {
    /// 窗口里没有图、没在载入、没有出错与提问、画廊也没开：空窗口，中间是欢迎卡片。
    pub(super) fn welcome_shown(&self) -> bool {
        self.pic.is_none()
            && self.wanted.is_none()
            && self.error.is_none()
            && self.modal.is_none()
            && self.gallery.is_none()
    }

    /// 卡片上要写的字；窗口不是空的就是 `None`。
    pub(super) fn welcome_words(&self) -> Option<Words> {
        let recent: &[String] = if self.recent_files_on() {
            &self.settings.state.recent_files
        } else {
            &[]
        };
        self.welcome_shown().then(|| {
            Words::new(
                &self.keymap,
                self.chrome.enabled(),
                recent,
                self.preset_question,
            )
        })
    }

    /// 设置里有没有开“记住最近打开的文件”。
    fn recent_files_on(&self) -> bool {
        self.settings
            .config
            .recent_files
            .unwrap_or(DEFAULT_RECENT_FILES)
    }

    /// 打开成功的路径记进“最近打开”：设置里关了不记；路径写不成 UTF-8 的也不记
    /// （状态文件是文本，放不下）。名单变了就存盘。
    pub(super) fn remember_opened(&mut self, path: &Path) {
        if !self.recent_files_on() {
            return;
        }
        let Some(path) = path.to_str() else { return };
        if self.settings.state.remember_file(path) {
            self.settings.save_state();
        }
    }

    /// 卡片此刻能不能用指针操作：菜单、对话框与工具面板开着时窗口不理指针。
    pub(super) fn welcome_live(&self) -> bool {
        self.welcome_shown() && self.dialog.is_none() && self.popup.is_none() && self.tool.is_none()
    }

    /// 指针此刻对准的是卡片上的什么。
    fn welcome_hit(&self) -> Option<Hit> {
        if !self.welcome_live() {
            return None;
        }
        self.welcome.layout.as_ref()?.hit(self.cursor_px())
    }

    /// 指针移动：对准的目标变了就重绘；在按钮上换成手形光标。
    pub(super) fn welcome_moved(&mut self) {
        let hover = self.welcome_hit();
        if hover.is_some() {
            self.set_cursor_icon(CursorIcon::Pointer);
        } else if self.cursor_icon == CursorIcon::Pointer {
            self.set_cursor_icon(CursorIcon::Default);
        }
        if self.welcome.look.hover != hover {
            self.welcome.look.hover = hover;
            self.request_redraw();
        }
    }

    /// 左键按下：按在卡片的按钮上就记下（松开时指针还在上面才算点击）。返回真表示这一下归卡片了。
    pub(super) fn welcome_pressed(&mut self) -> bool {
        let Some(hit) = self.welcome_hit() else {
            return false;
        };
        self.welcome.look.down = Some(hit);
        self.request_redraw();
        true
    }

    /// 左键松开：按着的目标此刻还在指针下就是一次点击。返回真表示这一下归卡片了。
    pub(super) fn welcome_released(&mut self, el: &ActiveEventLoop) -> bool {
        let Some(down) = self.welcome.look.down.take() else {
            return false;
        };
        self.request_redraw();
        if self.welcome_hit() == Some(down) {
            match down {
                // 和按快捷键、点工具栏一样的路：有未保存的修改会先问
                Hit::Open => self.run(el, Action::Open),
                Hit::Recent(row) => self.welcome_open_recent(el, row),
                Hit::Clear => self.welcome_clear_recent(),
                Hit::PresetGeneral => self.welcome_pick_preset(crate::keymap::Preset::General),
                Hit::PresetVieas => self.welcome_pick_preset(crate::keymap::Preset::Vieas),
            }
        }
        true
    }

    /// 点了“最近打开”里的一行：文件（夹）还在就打开它，路和别处打开文件是同一条；已经不在了，
    /// 就从名单里去掉并说一声。是否还在到点的这一下才查，启动与绘制时不去碰磁盘
    /// （名单里可能有断开的网络盘，查一下要等很久）。
    pub(in crate::app) fn welcome_open_recent(&mut self, el: &ActiveEventLoop, row: usize) {
        // 还在不在不到这里查了：探测在后台的打开管线里做（够不着的网络盘要查二十几秒，
        // 界面线程一查就冻结，Issue #63）；真的不存在，结果回来时再从名单里去掉
        if let Some(path) = self.welcome.paths.get(row) {
            self.attempt(el, Pending::Open(PathBuf::from(path)));
        }
    }

    /// 点了“清除”：名单清空并存盘，卡片重画成没有这一节。
    pub(in crate::app) fn welcome_clear_recent(&mut self) {
        if self.settings.state.clear_files() {
            self.settings.save_state();
        }
        self.welcome_recent_changed();
    }

    /// 点了键位预设的一个按钮：写进配置（`preset = "..."`，只动 [keys] 那一节），
    /// 马上生效，卡片上的那一问就此收场。写不进去就说一声，行为不变（还是 vieas）。
    pub(in crate::app) fn welcome_pick_preset(&mut self, preset: crate::keymap::Preset) {
        use crate::config::setting;
        self.preset_question = false;
        // 问过就算问过了：写不写进配置都不再问（写不进配置多半也写不进状态，各行其是）
        if self.settings.state.preset_prompted == Some(false) {
            self.settings.state.preset_prompted = Some(true);
            self.settings.save_state();
        }
        let ops = [setting::Op::set("keys.preset", preset.name())];
        match self.change_settings(&ops) {
            Ok(_) => {
                let name = match preset {
                    crate::keymap::Preset::General => tr("通用"),
                    crate::keymap::Preset::Vieas => tr("Vieas 式"),
                };
                self.flash(
                    tr_fmt!("键位预设：{name}", name = name),
                    Tone::Normal,
                    Some(DONE_FLASH),
                );
            }
            Err(why) => self.flash(why, Tone::Error, Some(FAILED_FLASH)),
        }
        // 卡片重画：那一问没了，拖动提示跟着新预设改写
        self.welcome.layout = None;
        self.welcome.look = Look::default();
        self.request_redraw();
    }

    /// 名单变了：已排好的卡片作废（在重画之前再点不能点到已经不在名单里的行），悬停也重来，重画。
    pub(super) fn welcome_recent_changed(&mut self) {
        self.welcome.layout = None;
        self.welcome.paths.clear();
        self.welcome.look = Look::default();
        // 指针底下的那一行没了：手形光标换回箭头（指针再动时，会按重画出来的排布重新认）
        self.welcome_moved();
        self.request_redraw();
    }
}
