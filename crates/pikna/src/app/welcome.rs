//! 空窗口里的欢迎卡片接进窗口：写什么字（按现在的键位与界面语言）、指针停在哪、点了做什么。
//! 排布与绘制在 [`crate::ui::welcome`]。

#[cfg(test)]
mod tests;

use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

use super::App;
use crate::i18n::{tr, tr_fmt};
use crate::keymap::{Button, DragRole, Keymap, Mods, Trigger};
use crate::platform::appicon;
use crate::ui::canvas::Canvas;
use crate::ui::text::Text;
use crate::ui::toolbar::Action;
use crate::ui::welcome::{self as card, Content, Hit, Layout, Look};

/// 卡片上写的字：拥有所有权的一份，随后借成 [`Content`]。
pub(super) struct Words {
    lead: &'static str,
    open: &'static str,
    /// “打开”现在的快捷键。
    open_key: Option<String>,
    tips: Vec<String>,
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
    /// 按现在的键位写：`toolbar` 是设置里有没有开“碰到顶边弹出工具栏”。
    pub(super) fn new(keymap: &Keymap, toolbar: bool) -> Words {
        let tips = [
            row([
                drag_tip(keymap, Button::Left),
                drag_tip(keymap, Button::Right),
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
        Words {
            lead: tr("把图片、文件夹或压缩包拖进窗口，或者"),
            open: tr("打开图片…"),
            open_key: keymap.hint(Action::Open),
            tips: tips.into_iter().flatten().collect(),
        }
    }

    fn content(&self) -> Content<'_> {
        Content {
            title: "pikna",
            lead: self.lead,
            open: self.open,
            open_key: self.open_key.as_deref(),
            tips: &self.tips,
        }
    }
}

/// 卡片在窗口里的状态：指针的悬停与按下、上一次画出来的排布（点击对着它判断）、缩好的图标。
#[derive(Default)]
pub(super) struct State {
    look: Look,
    layout: Option<Layout>,
    icon: Option<(usize, Vec<u32>)>,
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
        self.layout = Some(layout);
        true
    }

    /// 缩成 `side`×`side` 的图标；同一个边长只缩一次。
    fn icon_pixels(&mut self, side: usize) -> Option<&[u32]> {
        if self.icon.as_ref().is_none_or(|(s, _)| *s != side) {
            self.icon = appicon::pixels(side).map(|px| (side, px));
        }
        self.icon.as_ref().map(|(_, px)| px.as_slice())
    }

    /// 不再有画着的卡片（窗口里有图了、在载入、出了错……）：点击不再对着旧的排布。
    pub(super) fn hide(&mut self) {
        self.layout = None;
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
        self.welcome_shown()
            .then(|| Words::new(&self.keymap, self.chrome.enabled()))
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
            }
        }
        true
    }
}
