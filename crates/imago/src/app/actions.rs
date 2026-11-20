//! 用户意图的执行：工具栏按钮、右键菜单与快捷键最终都落到 `run`。

use imago_raster::Fx;
use winit::event_loop::ActiveEventLoop;
use winit::window::Fullscreen;

use super::tools::{FilterKind, ToolKind};
use super::{App, Drag, Modal, Pending};
use crate::archive;
use crate::codec;
use crate::edit::EditOp;
use crate::platform::{self, FileFilter, MenuEntry};
use crate::ui::toolbar::{Action, Look};

/// 右键菜单的一项。
enum Item {
    /// 一个动作；标签里 `\t` 后面是右对齐的快捷键提示。
    Act(Action, &'static str),
    /// 展开子菜单的一项。
    Sub(&'static str, &'static [Item]),
    Sep,
}

/// “编辑”子菜单：变换、撤销与带参数的编辑工具。
const EDIT_MENU: &[Item] = &[
    Item::Act(Action::RotateLeft, "向左旋转\tL"),
    Item::Act(Action::RotateRight, "向右旋转\tR"),
    Item::Act(Action::FlipH, "水平翻转\tH"),
    Item::Act(Action::FlipV, "垂直翻转\tV"),
    Item::Sep,
    Item::Act(Action::Crop, "裁剪…\tC"),
    Item::Act(Action::Resize, "缩放…\tCtrl+R"),
    Item::Sep,
    Item::Act(Action::Adjust, "色彩校正…\tA"),
    Item::Act(Action::Blur, "模糊…\tB"),
    Item::Act(Action::Sharpen, "锐化…\tS"),
    Item::Sub("效果", EFFECT_MENU),
    Item::Sep,
    Item::Act(Action::Undo, "撤销\tCtrl+Z"),
    Item::Act(Action::Redo, "重做\tCtrl+Y"),
];

/// “效果”子菜单：没有参数的一点即用，带参数的（…）打开面板。
const EFFECT_MENU: &[Item] = &[
    Item::Act(Action::Grayscale, "黑白"),
    Item::Act(Action::Sepia, "棕褐色"),
    Item::Act(Action::Invert, "反色"),
    Item::Sep,
    Item::Act(Action::Emboss, "浮雕"),
    Item::Act(Action::Edges, "提取边缘"),
    Item::Sep,
    Item::Act(Action::Mosaic, "马赛克…"),
    Item::Act(Action::Posterize, "色调分离…"),
];

const MENU: &[Item] = &[
    Item::Act(Action::Open, "打开…\tO"),
    Item::Act(Action::Save, "另存为…\tCtrl+S"),
    Item::Act(Action::Convert, "批量转换…\tT"),
    Item::Sep,
    Item::Sub("编辑", EDIT_MENU),
    Item::Sep,
    Item::Act(Action::Prev, "上一张\t←"),
    Item::Act(Action::Next, "下一张\t→"),
    Item::Sep,
    Item::Act(Action::ZoomIn, "放大\t+"),
    Item::Act(Action::ZoomOut, "缩小\t-"),
    Item::Act(Action::Fit, "适应屏幕\tF"),
    Item::Act(Action::Actual, "实际大小 (100%)\t1"),
    Item::Sep,
    Item::Act(Action::Fullscreen, "全屏\tEnter"),
    Item::Act(Action::Info, "显示信息\tI"),
    Item::Sep,
    Item::Act(Action::Reveal, "在文件管理器中显示"),
    Item::Sep,
    Item::Act(Action::Close, "退出\tEsc"),
];

/// 把菜单定义变成平台菜单项；菜单项的编号从 1 起，依次对应 `actions` 里的动作。
fn build_menu<'a>(items: &'a [Item], look: &Look, actions: &mut Vec<Action>) -> Vec<MenuEntry<'a>> {
    items
        .iter()
        .map(|item| match item {
            Item::Sep => MenuEntry::Separator,
            Item::Act(action, label) => {
                actions.push(*action);
                MenuEntry::Item {
                    id: actions.len() as u32,
                    label,
                    checked: look.active(*action),
                    enabled: look.enabled(*action),
                }
            }
            Item::Sub(label, sub) => MenuEntry::Submenu {
                label,
                items: build_menu(sub, look, actions),
            },
        })
        .collect()
}

impl App {
    /// 各动作当前是否可用、哪些处于开启状态（悬停与按下由工具栏自己补上）。
    pub(super) fn toolbar_look(&self) -> Look {
        Look {
            info_on: self.show_info,
            fullscreen_on: self.fullscreen,
            can_navigate: self.list.len() > 1,
            has_picture: self.pic.is_some(),
            has_file: self.list.current().is_some(),
            can_undo: self.history.can_undo() && !self.editing(),
            can_redo: self.history.can_redo() && !self.editing(),
            tool_open: self.tool.is_some(),
            ..Look::default()
        }
    }

    pub(super) fn run(&mut self, el: &ActiveEventLoop, action: Action) {
        // 提问开着时只认提问自己的按键；窗口的关闭按钮例外（等于再提一次退出）
        if matches!(self.modal, Some(Modal::Unsaved(_))) && action != Action::Close {
            return;
        }
        if !self.toolbar_look().enabled(action) {
            return;
        }
        let center = self.window_center();
        match action {
            Action::Prev => self.step_file(el, -1),
            Action::Next => self.step_file(el, 1),
            Action::ZoomOut => self.zoom_steps(-1.0, center),
            Action::ZoomIn => self.zoom_steps(1.0, center),
            Action::Fit => self.toggle_fit(center),
            Action::Actual => self.zoom_to(1.0, center),
            Action::Open => self.open_dialog(el),
            Action::Save => {
                self.save_as();
            }
            Action::Convert => self.open_tool(ToolKind::Convert),
            Action::RotateLeft => self.edit(EditOp::RotateLeft),
            Action::RotateRight => self.edit(EditOp::RotateRight),
            Action::FlipH => self.edit(EditOp::FlipH),
            Action::FlipV => self.edit(EditOp::FlipV),
            Action::Crop => self.open_tool(ToolKind::Crop),
            Action::Resize => self.open_tool(ToolKind::Resize),
            Action::Adjust => self.open_tool(ToolKind::Filter(FilterKind::Adjust)),
            Action::Blur => self.open_tool(ToolKind::Filter(FilterKind::Blur)),
            Action::Sharpen => self.open_tool(ToolKind::Filter(FilterKind::Sharpen)),
            Action::Mosaic => self.open_tool(ToolKind::Filter(FilterKind::Mosaic)),
            Action::Posterize => self.open_tool(ToolKind::Filter(FilterKind::Posterize)),
            Action::Grayscale => self.edit(EditOp::Effect(Fx::Grayscale)),
            Action::Sepia => self.edit(EditOp::Effect(Fx::Sepia)),
            Action::Invert => self.edit(EditOp::Effect(Fx::Invert)),
            Action::Emboss => self.edit(EditOp::Effect(Fx::Emboss)),
            Action::Edges => self.edit(EditOp::Effect(Fx::Edges)),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Info => {
                self.show_info = !self.show_info;
                self.request_redraw();
            }
            Action::Fullscreen => self.toggle_fullscreen(),
            Action::Reveal => {
                if let Some(src) = self.list.current() {
                    platform::reveal_in_file_manager(src.container());
                }
            }
            Action::Close => self.attempt(el, Pending::Exit),
        }
    }

    /// 弹出系统“打开文件”对话框，选中后打开该图像（及其同目录的图像）或压缩包。
    fn open_dialog(&mut self, el: &ActiveEventLoop) {
        let Some(win) = self.window.clone() else {
            return;
        };
        let images: Vec<&str> = codec::image_exts().collect();
        let archives: Vec<&str> = archive::archive_exts().collect();
        let both: Vec<&str> = images.iter().chain(&archives).copied().collect();
        let filters = [
            FileFilter {
                label: "图像与压缩包",
                exts: &both,
            },
            FileFilter {
                label: "图像文件",
                exts: &images,
            },
            FileFilter {
                label: "压缩包",
                exts: &archives,
            },
        ];
        // 从当前图像（或压缩包）所在的文件夹开始浏览
        let start = self.list.current().and_then(|s| s.container().parent());
        if let Some(path) = platform::open_file_dialog(&win, &filters, start) {
            self.attempt(el, Pending::Open(path));
        }
    }

    /// 在光标处弹出右键菜单，并执行选中的项。
    pub(super) fn show_menu(&mut self, el: &ActiveEventLoop) {
        let Some(win) = self.window.clone() else {
            return;
        };
        let origin = win.inner_position().unwrap_or_default();
        let at = (
            origin.x + self.cursor.0 as i32,
            origin.y + self.cursor.1 as i32,
        );
        let look = self.toolbar_look();
        let mut actions = Vec::new();
        let entries = build_menu(MENU, &look, &mut actions);
        let chosen = platform::popup_menu(&win, at, &entries);
        // 菜单开着的时候鼠标事件都被它吃掉了，别留下过期的悬停与按下状态
        self.drag = Drag::Idle;
        self.chrome.release();
        if let Some(id) = chosen {
            if let Some(&action) = actions.get((id as usize).wrapping_sub(1)) {
                self.run(el, action);
            }
        }
        self.request_redraw();
    }

    /// 进出全屏。进入时窗口铺满当前显示器并重新适应；退出时按图像重新排布窗口。
    pub(super) fn toggle_fullscreen(&mut self) {
        let Some(win) = self.window.clone() else {
            return;
        };
        self.fullscreen = !self.fullscreen;
        if self.fullscreen {
            // 窗口变成整块显示器后会收到 Resized，到时按新尺寸重新居中
            self.view_pristine = true;
            win.set_fullscreen(Some(Fullscreen::Borderless(None)));
        } else {
            win.set_fullscreen(None);
            self.relayout();
        }
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::toolbar;

    /// 菜单（含子菜单）里所有动作，按出现的顺序。
    fn menu_actions() -> Vec<Action> {
        fn walk(items: &[Item], out: &mut Vec<Action>) {
            for item in items {
                match item {
                    Item::Act(a, _) => out.push(*a),
                    Item::Sub(_, sub) => walk(sub, out),
                    Item::Sep => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(MENU, &mut out);
        out
    }

    #[test]
    fn menu_lists_each_action_once_and_ends_with_exit() {
        let actions = menu_actions();
        for (i, a) in actions.iter().enumerate() {
            assert!(!actions[..i].contains(a), "{a:?} 在菜单里重复了");
        }
        assert_eq!(actions.last(), Some(&Action::Close));
    }

    #[test]
    fn menu_separators_are_never_leading_trailing_or_doubled() {
        fn check(items: &[Item]) {
            assert!(matches!(items.first(), Some(i) if !matches!(i, Item::Sep)));
            assert!(matches!(items.last(), Some(i) if !matches!(i, Item::Sep)));
            assert!(items
                .windows(2)
                .all(|w| !(matches!(w[0], Item::Sep) && matches!(w[1], Item::Sep))));
            for item in items {
                if let Item::Sub(_, sub) = item {
                    check(sub);
                }
            }
        }
        check(MENU);
    }

    #[test]
    fn built_menu_numbers_items_in_order_and_nests_submenus() {
        let look = Look {
            has_picture: true,
            ..Look::default()
        };
        let mut actions = Vec::new();
        let entries = build_menu(MENU, &look, &mut actions);
        assert_eq!(actions, menu_actions(), "编号与动作一一对应");
        fn ids(entries: &[MenuEntry], out: &mut Vec<u32>) {
            for e in entries {
                match e {
                    MenuEntry::Item { id, .. } => out.push(*id),
                    MenuEntry::Submenu { items, .. } => ids(items, out),
                    MenuEntry::Separator => {}
                }
            }
        }
        let mut got = Vec::new();
        ids(&entries, &mut got);
        assert_eq!(got, (1..=actions.len() as u32).collect::<Vec<_>>());
        assert!(entries.iter().any(|e| matches!(
            e,
            MenuEntry::Submenu {
                label: "编辑", ..
            }
        )));
    }

    #[test]
    fn every_toolbar_button_has_a_menu_entry() {
        let actions = menu_actions();
        for cell in toolbar::layout(4000, 14).cells {
            assert!(
                actions.contains(&cell.action),
                "{:?} 只有按钮没有菜单项",
                cell.action
            );
        }
    }
}
