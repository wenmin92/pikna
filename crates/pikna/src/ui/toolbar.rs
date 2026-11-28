//! 自动隐藏的工具栏：指针碰到窗口顶边才从上方露出来（沿用 Vieas 的习惯：平时整个窗口都留给画面）。
//!
//! 本模块只管布局、命中测试与绘制；显示/隐藏的时机与按钮的动作由 `app` 决定。

use std::collections::HashMap;
use std::rc::Rc;

use super::canvas::Canvas;
use super::icons::{self, Icon};
use super::text::Text;
use crate::folder::{Order, SortKey};

/// 用户能触发的一件事：工具栏按钮、右键菜单项与快捷键最终都落到某个动作上。
/// 动作在配置文件里的名字见 `app::keymap`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Prev,
    Next,
    /// 跳到第一张、最后一张。没有工具栏按钮。
    First,
    Last,
    ZoomOut,
    ZoomIn,
    Fit,
    Actual,
    Open,
    /// 从剪贴板打开：里面是文件（文件管理器里复制的）就打开它，是图像（截图、网页上“复制图片”）
    /// 就当作一张没有文件的图来看。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Paste,
    /// 另存为：转换格式、保存编辑结果。
    Save,
    /// 批量转换：把当前文件夹（或压缩包）里的全部图像转成别的格式。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Convert,
    /// 旋转、翻转：没有工具栏按钮，只出现在右键菜单与快捷键里。
    RotateLeft,
    RotateRight,
    FlipH,
    FlipV,
    /// 任意角度旋转：打开面板调角度、画布与空白处的填法，画面上实时预览。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    RotateAny,
    /// 裁剪、缩放与扩展画布：打开面板调参数。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Crop,
    Resize,
    Expand,
    /// 色彩校正、模糊、锐化、马赛克、色调分离，以及降噪、柔焦、扩散、油画、颜色滤镜、替换颜色：
    /// 打开面板调参数，画面上实时预览。同样没有工具栏按钮。
    Adjust,
    Blur,
    Sharpen,
    Mosaic,
    Posterize,
    Denoise,
    SoftFocus,
    Diffuse,
    OilPaint,
    ColorFilter,
    ReplaceColor,
    /// 没有参数的效果：菜单里一点就生效。
    Grayscale,
    Sepia,
    Invert,
    Emboss,
    Edges,
    Equalize,
    Undo,
    Redo,
    Info,
    /// 详细信息面板：EXIF（相机、拍摄参数、GPS）、色彩配置，以及文件里夹带的文字。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Exif,
    Fullscreen,
    /// 幻灯片：隔几秒自动翻页，开始时进入全屏。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Slideshow,
    /// 动画（GIF、WebP……）暂停与继续播放，以及一帧一帧地看（看帧就是停下来看，会暂停）。
    /// 没有工具栏按钮，暂停出现在右键菜单里，逐帧只有快捷键。
    Pause,
    FramePrev,
    FrameNext,
    /// 窗口置顶（总在别的窗口前面）。同样没有工具栏按钮。
    OnTop,
    /// 把当前图像（含还没保存的修改）放进剪贴板。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Copy,
    /// 把当前文件放进剪贴板，像在文件管理器里复制一样。同样没有工具栏按钮。
    CopyFile,
    /// 在文件管理器里显示当前文件。没有工具栏按钮，只出现在右键菜单里。
    Reveal,
    /// 把当前图像设为桌面壁纸。没有工具栏按钮，只出现在右键菜单里。
    Wallpaper,
    /// 打印当前图像（含还没保存的修改）：Windows 打开系统的“打印图片”向导，
    /// 其他系统送到默认打印机。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Print,
    /// 翻页的顺序：按名称、修改时间、大小排，以及倒序。没有工具栏按钮，只出现在右键菜单的
    /// “排序”子菜单里。
    SortName,
    SortDate,
    SortSize,
    SortReverse,
    /// 删除当前文件（放进回收站）。没有工具栏按钮：删东西的按钮不该离鼠标那么近。
    Delete,
    /// 给当前文件改名：打开一个面板，在文件夹里直接改。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Rename,
    Close,
    /// “后退一步”：全屏时退出全屏，不在全屏时退出程序（Esc 与双击的默认动作）。
    Escape,
    /// 在光标处弹出右键菜单（鼠标右键、菜单键的默认动作）。
    ShowMenu,
    /// 设置面板：在窗口里改配置文件里的设置、快捷键与外部工具（和命令行 `pikna config` 改的是同一份文件）。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Settings,
    /// 操作一览：把现在生效的快捷键与鼠标操作列成一页，给新用户看（第一次启动时自己弹出一次）。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Help,
    /// 用系统的文本编辑器打开配置文件（没有就先建一份带说明的）。
    EditConfig,
    /// 登记为默认看图软件。没有工具栏按钮，只出现在右键菜单里（macOS 上没有这一项）。
    SetDefault,
    /// 启动第 n 个外部工具（从 0 数起）。
    Tool(u8),
}

#[derive(Clone, Copy)]
enum Face {
    Icon(Icon),
    Label(&'static str),
}

/// 从左到右的按钮；关闭按钮单独靠右。
const BUTTONS: &[(Action, Face)] = &[
    (Action::Prev, Face::Icon(Icon::Prev)),
    (Action::Next, Face::Icon(Icon::Next)),
    (Action::ZoomOut, Face::Icon(Icon::ZoomOut)),
    (Action::ZoomIn, Face::Icon(Icon::ZoomIn)),
    (Action::Fit, Face::Icon(Icon::Fit)),
    (Action::Actual, Face::Label("1:1")),
    (Action::Open, Face::Icon(Icon::Open)),
    (Action::Save, Face::Icon(Icon::Save)),
    (Action::Info, Face::Icon(Icon::Info)),
    (Action::Fullscreen, Face::Icon(Icon::Fullscreen)),
];
const CLOSE: (Action, Face) = (Action::Close, Face::Icon(Icon::Close));

const BAR_BG: u32 = 0xEB1E1E1E;
const HOVER_BG: u32 = 0xFF3E3E3E;
const PRESSED_BG: u32 = 0xFF565656;
const CLOSE_HOVER_BG: u32 = 0xFFC42B1C;
const ICON: u32 = 0xFFEDEDED;
const ICON_DISABLED: u32 = 0xFF6E6E6E;
const ICON_ACTIVE: u32 = 0xFF8AB4F8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub action: Action,
    pub x: i32,
    pub w: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bar_h: i32,
    pub cells: Vec<Cell>,
}

impl Layout {
    /// 条内某点命中的按钮。
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        if y < 0 || y >= self.bar_h {
            return None;
        }
        self.cells
            .iter()
            .find(|c| x >= c.x && x < c.x + c.w)
            .map(|c| c.action)
    }

    /// 点在工具栏条内（含没有按钮的空白处）。
    pub fn contains(&self, y: i32) -> bool {
        (0..self.bar_h).contains(&y)
    }
}

/// 工具栏的高度（也是按钮的边长）。
pub fn bar_height(em: u32) -> i32 {
    (em as f32 * 2.6).round() as i32
}

/// 指针离顶边多近才弹出工具栏。
pub fn hot_zone(em: u32) -> i32 {
    (em as f32 * 0.7).round().max(4.0) as i32
}

/// 窗口宽 `width` 时的排布：放不下的按钮从右往左丢弃，关闭按钮始终保留（窗口够宽时）。
pub fn layout(width: i32, em: u32) -> Layout {
    let cell = bar_height(em);
    let mut cells = Vec::new();
    if width < cell {
        return Layout { bar_h: cell, cells };
    }
    let close_x = width - cell;
    let mut x = 0;
    for (action, _) in BUTTONS {
        if x + cell > close_x {
            break;
        }
        cells.push(Cell {
            action: *action,
            x,
            w: cell,
        });
        x += cell;
    }
    cells.push(Cell {
        action: CLOSE.0,
        x: close_x,
        w: cell,
    });
    Layout { bar_h: cell, cells }
}

/// 绘制时需要的状态；也决定哪些动作当前可用（工具栏与右键菜单共用）。
#[derive(Clone, Copy, Default)]
pub struct Look {
    pub hover: Option<Action>,
    pub pressed: Option<Action>,
    /// 信息条常驻中（“信息”按钮高亮）。
    pub info_on: bool,
    /// 详细信息面板开着。
    pub exif_on: bool,
    /// 操作一览开着。
    pub help_on: bool,
    /// 全屏中（“全屏”按钮高亮）。
    pub fullscreen_on: bool,
    /// 幻灯片播放中。
    pub slideshow_on: bool,
    /// 眼前不止一帧：多帧的动画或多页的文档（`paged`）；以及用户把动画停住了。
    pub animated: bool,
    pub paged: bool,
    pub paused: bool,
    /// 窗口置顶中，以及这个窗口系统能不能置顶（Wayland 不让程序自己置顶）。
    pub on_top_on: bool,
    pub can_pin: bool,
    /// 有多于一张图可翻页。
    pub can_navigate: bool,
    /// 有图像可缩放。
    pub has_picture: bool,
    /// 当前列表项对应磁盘上的一个文件。
    pub has_file: bool,
    /// 当前列表项是磁盘上的一个独立文件（压缩包里的页不能单独删，也不能当文件复制）。
    pub loose_file: bool,
    /// 撤销栈、重做栈里还有东西。
    pub can_undo: bool,
    pub can_redo: bool,
    /// 编辑工具的面板开着：改动图像的动作先让位给面板。
    pub tool_open: bool,
    /// 配置了几个外部工具。
    pub tool_count: usize,
    /// 列表现在的排序方式。
    pub sort: Order,
}

impl Look {
    pub fn enabled(&self, a: Action) -> bool {
        match a {
            Action::Prev | Action::Next | Action::First | Action::Last => self.can_navigate,
            Action::ZoomOut | Action::ZoomIn | Action::Fit | Action::Actual | Action::Save => {
                self.has_picture
            }
            Action::RotateLeft
            | Action::RotateRight
            | Action::FlipH
            | Action::FlipV
            | Action::RotateAny
            | Action::Crop
            | Action::Resize
            | Action::Expand
            | Action::Adjust
            | Action::Blur
            | Action::Sharpen
            | Action::Mosaic
            | Action::Posterize
            | Action::Denoise
            | Action::SoftFocus
            | Action::Diffuse
            | Action::OilPaint
            | Action::ColorFilter
            | Action::ReplaceColor
            | Action::Grayscale
            | Action::Sepia
            | Action::Invert
            | Action::Emboss
            | Action::Edges
            | Action::Equalize => self.has_picture && !self.tool_open,
            Action::Undo => self.can_undo && !self.tool_open,
            Action::Redo => self.can_redo && !self.tool_open,
            // 没有图也能粘贴（欢迎页上直接 Ctrl+V）；面板开着时让位，免得顺手一按丢了调了一半的参数
            Action::Paste => !self.tool_open,
            Action::Reveal => self.has_file,
            Action::Delete | Action::Rename => self.loose_file && !self.tool_open,
            // 换顺序要有列表，而且不能正在改图或批量转换（面板是对着这份列表开的）；
            // 压缩包里的图只有名字可排，改不了依据，倒序照样可以
            Action::SortName | Action::SortReverse => self.has_file && !self.tool_open,
            Action::SortDate | Action::SortSize => self.loose_file && !self.tool_open,
            Action::Copy | Action::Wallpaper | Action::Print => self.has_picture,
            Action::CopyFile => self.loose_file,
            Action::Convert => self.has_file && !self.tool_open,
            // 播放中永远能停；要开始得有的翻，而且不能正在改图
            Action::Slideshow => self.slideshow_on || (self.can_navigate && !self.tool_open),
            // 动画才有得停、有帧可看，文档的页只有得翻；面板开着时动画本来就停在当前这一帧，帧号不能再动
            Action::Pause => self.animated && !self.paged && !self.tool_open,
            Action::FramePrev | Action::FrameNext => self.animated && !self.tool_open,
            // 开着的永远能关；要打开得有图，而且不能正在改图（面板与工具面板抢地方）
            Action::Exif => self.exif_on || (self.has_picture && !self.tool_open),
            Action::OnTop => self.can_pin,
            // 面板开着时让位（设置面板自己占着窗口，也不与别的面板同时开）
            Action::Settings => !self.tool_open,
            // 开着的永远能关；要打开不能正在改图（面板与工具面板抢地方）
            Action::Help => self.help_on || !self.tool_open,
            Action::Open
            | Action::Info
            | Action::Fullscreen
            | Action::Close
            | Action::Escape
            | Action::ShowMenu
            | Action::EditConfig
            | Action::SetDefault => true,
            Action::Tool(n) => self.has_file && usize::from(n) < self.tool_count,
        }
    }

    /// 开关类动作当前是否处于开启状态。
    pub fn active(&self, a: Action) -> bool {
        match a {
            Action::Info => self.info_on,
            Action::Exif => self.exif_on,
            Action::Help => self.help_on,
            Action::Fullscreen => self.fullscreen_on,
            Action::Slideshow => self.slideshow_on,
            Action::Pause => self.paused,
            Action::SortName => self.sort.key == SortKey::Name,
            Action::SortDate => self.sort.key == SortKey::Modified,
            Action::SortSize => self.sort.key == SortKey::Size,
            Action::SortReverse => self.sort.reverse,
            Action::OnTop => self.on_top_on,
            _ => false,
        }
    }
}

/// 图标蒙版缓存：同一图标同一尺寸只渲染一次。
#[derive(Default)]
pub struct Toolbar {
    masks: HashMap<(Icon, usize), Rc<Vec<u8>>>,
}

impl Toolbar {
    fn mask(&mut self, icon: Icon, size: usize) -> Rc<Vec<u8>> {
        self.masks
            .entry((icon, size))
            .or_insert_with(|| Rc::new(icons::render(icon, size)))
            .clone()
    }

    pub fn draw(&mut self, c: &mut Canvas, text: &mut Text, em: u32, lay: &Layout, look: &Look) {
        c.fill_rect(0, 0, c.w, lay.bar_h as usize, BAR_BG);
        let icon_size = (em as f32 * 1.35).round() as usize;
        let all = BUTTONS.iter().chain(std::iter::once(&CLOSE));
        for (action, face) in all {
            let Some(cell) = lay.cells.iter().find(|c| c.action == *action) else {
                continue;
            };
            let enabled = look.enabled(*action);
            let hovered = enabled && look.hover == Some(*action);
            if hovered {
                let bg = if look.pressed == Some(*action) {
                    PRESSED_BG
                } else if *action == Action::Close {
                    CLOSE_HOVER_BG
                } else {
                    HOVER_BG
                };
                c.fill_rect(cell.x, 0, cell.w as usize, lay.bar_h as usize, bg);
            }
            let color = if !enabled {
                ICON_DISABLED
            } else if look.active(*action) {
                ICON_ACTIVE
            } else {
                ICON
            };
            match face {
                Face::Icon(icon) => {
                    let mask = self.mask(*icon, icon_size);
                    let x = cell.x + (cell.w - icon_size as i32) / 2;
                    let y = (lay.bar_h - icon_size as i32) / 2;
                    c.blit_mask(x, y, icon_size, icon_size, &mask, color);
                }
                Face::Label(s) => {
                    let w = text.width(s, em);
                    let x = cell.x + (cell.w - w) / 2;
                    let y = (lay.bar_h - text.line_height(em)) / 2;
                    text.draw(c, x, y, s, em, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_places_buttons_left_to_right_and_close_at_the_right_edge() {
        let l = layout(800, 14);
        let h = bar_height(14);
        assert_eq!(l.bar_h, h);
        assert_eq!(l.cells.len(), BUTTONS.len() + 1);
        assert_eq!(l.cells[0].action, Action::Prev);
        assert_eq!(l.cells[0].x, 0);
        assert_eq!(l.cells[1].x, h);
        let last = l.cells.last().unwrap();
        assert_eq!(last.action, Action::Close);
        assert_eq!(last.x + last.w, 800);
        // 互不重叠
        for w in l.cells.windows(2) {
            assert!(w[0].x + w[0].w <= w[1].x);
        }
    }

    #[test]
    fn narrow_windows_drop_buttons_from_the_right_but_keep_close() {
        let h = bar_height(14);
        let l = layout(h * 4, 14);
        let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
        assert_eq!(
            names,
            vec![Action::Prev, Action::Next, Action::ZoomOut, Action::Close]
        );
        // 比一个按钮还窄：什么也放不下
        assert!(layout(h - 1, 14).cells.is_empty());
        // 刚好一个按钮宽：只剩关闭
        let l = layout(h, 14);
        assert_eq!(l.cells.len(), 1);
        assert_eq!(l.cells[0].action, Action::Close);
    }

    #[test]
    fn hit_testing_uses_cells_and_bar_height() {
        let l = layout(800, 14);
        let h = l.bar_h;
        assert_eq!(l.hit(1, 1), Some(Action::Prev));
        assert_eq!(l.hit(h + 1, h - 1), Some(Action::Next));
        assert_eq!(l.hit(799, 0), Some(Action::Close));
        assert_eq!(l.hit(1, h), None, "条的下沿之外");
        assert_eq!(l.hit(1, -1), None);
        // 按钮之间没有空隙，按钮区与关闭键之间的空白不触发任何动作
        let gap_x = l.cells[l.cells.len() - 2].x + h + 5;
        assert_eq!(l.hit(gap_x, 5), None);
        assert!(l.contains(5) && !l.contains(h));
    }

    #[test]
    fn delete_needs_a_loose_file_and_yields_to_an_open_panel() {
        let none = Look::default();
        assert!(!none.enabled(Action::Delete));
        let file = Look {
            loose_file: true,
            has_file: true,
            ..none
        };
        assert!(file.enabled(Action::Delete));
        // 压缩包里的一页：能“在文件夹中显示”，但不能单独删
        let page = Look {
            loose_file: false,
            has_file: true,
            ..none
        };
        assert!(page.enabled(Action::Reveal) && !page.enabled(Action::Delete));
        // 编辑面板开着：先让位
        let busy = Look {
            tool_open: true,
            ..file
        };
        assert!(!busy.enabled(Action::Delete));
    }

    #[test]
    fn rename_follows_delete_a_loose_file_not_busy_with_a_panel() {
        let none = Look::default();
        assert!(!none.enabled(Action::Rename));
        let file = Look {
            loose_file: true,
            has_file: true,
            ..none
        };
        assert!(file.enabled(Action::Rename));
        // 压缩包里的一页没有自己的文件名可改
        let page = Look {
            loose_file: false,
            has_file: true,
            ..none
        };
        assert!(!page.enabled(Action::Rename));
        // 打不开的文件（没有图）也能改名；面板开着时让位
        assert!(!file.has_picture && file.enabled(Action::Rename));
        let busy = Look {
            tool_open: true,
            ..file
        };
        assert!(!busy.enabled(Action::Rename));
    }

    #[test]
    fn paste_works_with_nothing_on_show_and_yields_to_an_open_panel() {
        // 没开任何图、没有文件夹，正是最需要“从剪贴板打开”的时候
        let none = Look::default();
        assert!(!none.has_picture && !none.has_file && none.enabled(Action::Paste));
        // 不管眼前是文件、压缩包里的一页，还是上一次贴进来的图
        for look in [
            Look {
                has_picture: true,
                has_file: true,
                loose_file: true,
                ..none
            },
            Look {
                has_picture: true,
                has_file: true,
                ..none
            },
            Look {
                has_picture: true,
                ..none
            },
        ] {
            assert!(look.enabled(Action::Paste));
        }
        // 面板开着：先让位，免得改到一半图被换掉
        let busy = Look {
            tool_open: true,
            has_picture: true,
            ..none
        };
        assert!(!busy.enabled(Action::Paste));
    }

    #[test]
    fn a_slideshow_needs_something_to_turn_to_but_can_always_be_stopped() {
        let none = Look::default();
        assert!(!none.enabled(Action::Slideshow), "只有一张图没什么好放");
        let many = Look {
            can_navigate: true,
            ..none
        };
        assert!(many.enabled(Action::Slideshow) && !many.active(Action::Slideshow));
        // 面板开着、正在改图：不能开始
        let editing = Look {
            tool_open: true,
            ..many
        };
        assert!(!editing.enabled(Action::Slideshow));
        // 播放中：不论怎样都能停
        let playing = Look {
            slideshow_on: true,
            ..editing
        };
        assert!(playing.enabled(Action::Slideshow) && playing.active(Action::Slideshow));
    }

    #[test]
    fn pausing_and_frame_stepping_only_apply_to_a_moving_picture_with_no_panel_open() {
        const ALL: [Action; 3] = [Action::Pause, Action::FramePrev, Action::FrameNext];
        let still = Look {
            has_picture: true,
            ..Look::default()
        };
        for a in ALL {
            assert!(!still.enabled(a), "静态图像没有可停的");
        }
        let moving = Look {
            animated: true,
            ..still
        };
        for a in ALL {
            assert!(moving.enabled(a));
        }
        // 多页文档：能翻页，但它不会自己播放，没有可停的
        let pages = Look {
            paged: true,
            ..moving
        };
        assert!(!pages.enabled(Action::Pause));
        assert!(pages.enabled(Action::FramePrev) && pages.enabled(Action::FrameNext));
        // 面板开着：动画本来就停在当前这一帧，帧号不能再动
        let editing = Look {
            tool_open: true,
            ..moving
        };
        for a in ALL {
            assert!(!editing.enabled(a));
        }
        // 只有“暂停”是开关；停住时它亮着，逐帧不是开关
        let stopped = Look {
            paused: true,
            ..moving
        };
        assert!(stopped.active(Action::Pause) && !moving.active(Action::Pause));
        assert!(!stopped.active(Action::FramePrev) && !stopped.active(Action::FrameNext));
    }

    #[test]
    fn the_browsing_order_needs_a_list_and_archives_only_sort_by_name() {
        const ALL: [Action; 4] = [
            Action::SortName,
            Action::SortDate,
            Action::SortSize,
            Action::SortReverse,
        ];
        for a in ALL {
            assert!(!Look::default().enabled(a), "没有列表就没什么好排");
        }
        // 压缩包里的页：有列表，但不是磁盘上的独立文件，没有修改时间和大小可排
        let archive = Look {
            has_file: true,
            ..Look::default()
        };
        assert!(archive.enabled(Action::SortName) && archive.enabled(Action::SortReverse));
        assert!(!archive.enabled(Action::SortDate) && !archive.enabled(Action::SortSize));
        let folder = Look {
            loose_file: true,
            ..archive
        };
        for a in ALL {
            assert!(folder.enabled(a));
        }
        // 面板开着：列表正被用着，先别动
        let editing = Look {
            tool_open: true,
            ..folder
        };
        for a in ALL {
            assert!(!editing.enabled(a));
        }
    }

    #[test]
    fn the_sort_items_show_which_order_is_in_force() {
        let plain = Look::default();
        assert!(plain.active(Action::SortName), "默认按名称排");
        assert!(!plain.active(Action::SortDate) && !plain.active(Action::SortSize));
        assert!(!plain.active(Action::SortReverse));
        let newest_first = Look {
            sort: Order {
                key: SortKey::Modified,
                reverse: true,
            },
            ..plain
        };
        assert!(!newest_first.active(Action::SortName) && !newest_first.active(Action::SortSize));
        assert!(newest_first.active(Action::SortDate) && newest_first.active(Action::SortReverse));
        let biggest_first = Look {
            sort: Order {
                key: SortKey::Size,
                reverse: false,
            },
            ..plain
        };
        assert!(biggest_first.active(Action::SortSize) && !biggest_first.active(Action::SortDate));
    }

    #[test]
    fn copying_needs_a_picture_and_copying_the_file_needs_a_loose_file() {
        let none = Look::default();
        assert!(!none.enabled(Action::Copy) && !none.enabled(Action::CopyFile));
        let picture = Look {
            has_picture: true,
            has_file: true,
            ..none
        };
        assert!(picture.enabled(Action::Copy));
        assert!(
            !picture.enabled(Action::CopyFile),
            "压缩包里的一页没有自己的文件"
        );
        let loose = Look {
            loose_file: true,
            ..picture
        };
        assert!(loose.enabled(Action::CopyFile));
        // 打不开的图（没有画面）仍是个文件，文件还是能复制的
        let broken = Look {
            has_picture: false,
            ..loose
        };
        assert!(!broken.enabled(Action::Copy) && broken.enabled(Action::CopyFile));
        // 面板开着也能复制：复制的是已经在画面上的那张
        let panel = Look {
            tool_open: true,
            ..loose
        };
        assert!(panel.enabled(Action::Copy) && panel.enabled(Action::CopyFile));
    }

    #[test]
    fn a_wallpaper_or_a_print_needs_only_a_picture_on_screen() {
        for action in [Action::Wallpaper, Action::Print] {
            let none = Look::default();
            assert!(!none.enabled(action), "{action:?}");
            // 压缩包里的一页没有自己的文件，画面照样能当壁纸、能打印
            let page = Look {
                has_picture: true,
                has_file: true,
                ..none
            };
            assert!(page.enabled(action), "{action:?}");
            // 面板开着也行：交出去的是已经在画面上的那张
            let panel = Look {
                tool_open: true,
                ..page
            };
            assert!(panel.enabled(action), "{action:?}");
            // 打不开的图没有画面
            let broken = Look {
                has_picture: false,
                ..page
            };
            assert!(!broken.enabled(action), "{action:?}");
        }
    }

    #[test]
    fn the_details_panel_needs_a_picture_and_can_always_be_closed() {
        let none = Look::default();
        assert!(!none.enabled(Action::Exif), "没有图，没有可看的");
        let picture = Look {
            has_picture: true,
            ..none
        };
        assert!(picture.enabled(Action::Exif) && !picture.active(Action::Exif));
        // 改图的面板开着：不让再开（两块面板抢地方）
        let editing = Look {
            tool_open: true,
            ..picture
        };
        assert!(!editing.enabled(Action::Exif));
        // 已经开着的：图没了（打不开的文件）或开了工具面板，也要能关
        let open = Look {
            exif_on: true,
            ..editing
        };
        assert!(open.enabled(Action::Exif) && open.active(Action::Exif));
        let broken = Look {
            has_picture: false,
            exif_on: true,
            ..none
        };
        assert!(broken.enabled(Action::Exif));
    }

    #[test]
    fn the_help_is_there_without_a_picture_and_can_always_be_closed() {
        let none = Look::default();
        assert!(
            none.enabled(Action::Help) && !none.active(Action::Help),
            "欢迎页上也要能看"
        );
        // 改图的面板开着：不让再开（两块面板抢地方）
        let editing = Look {
            tool_open: true,
            ..none
        };
        assert!(!editing.enabled(Action::Help));
        // 已经开着的，随时能关
        let open = Look {
            help_on: true,
            ..editing
        };
        assert!(open.enabled(Action::Help) && open.active(Action::Help));
    }

    #[test]
    fn pinning_the_window_depends_on_the_window_system() {
        let none = Look::default();
        assert!(!none.enabled(Action::OnTop), "窗口系统不让就灰掉");
        let can = Look {
            can_pin: true,
            ..none
        };
        assert!(can.enabled(Action::OnTop) && !can.active(Action::OnTop));
        let pinned = Look {
            on_top_on: true,
            ..can
        };
        assert!(pinned.active(Action::OnTop));
    }

    #[test]
    fn hot_zone_is_thin_but_never_zero() {
        assert!(hot_zone(14) >= 4 && hot_zone(14) < bar_height(14));
        assert!(hot_zone(1) >= 4);
    }

    #[test]
    fn drawing_marks_hover_and_disabled_states() {
        let mut text = Text::new();
        let mut tb = Toolbar::default();
        let em = 14;
        let l = layout(400, em);
        let (w, h) = (400usize, 60usize);
        let paint = |tb: &mut Toolbar, text: &mut Text, look: Look| {
            let mut buf = vec![0xFF000000u32; w * h];
            tb.draw(&mut Canvas::new(&mut buf, w, h), text, em, &l, &look);
            buf
        };
        let base = Look {
            can_navigate: true,
            has_picture: true,
            ..Look::default()
        };
        let plain = paint(&mut tb, &mut text, base);
        // 条外保持原样，条内被涂
        assert_eq!(plain[(l.bar_h as usize + 2) * w + 5], 0xFF000000);
        assert_ne!(plain[2 * w + 2], 0xFF000000);
        // 悬停的按钮底色更亮
        let hovered = paint(
            &mut tb,
            &mut text,
            Look {
                hover: Some(Action::Next),
                ..base
            },
        );
        let corner = (l.cells[1].x + 1) as usize;
        assert_ne!(plain[w + corner], hovered[w + corner]);
        // 不可用的按钮不响应悬停
        let disabled = Look {
            can_navigate: false,
            hover: Some(Action::Next),
            ..base
        };
        let d = paint(&mut tb, &mut text, disabled);
        let none = paint(
            &mut tb,
            &mut text,
            Look {
                can_navigate: false,
                ..base
            },
        );
        assert_eq!(d[w + corner], none[w + corner]);
    }
}
