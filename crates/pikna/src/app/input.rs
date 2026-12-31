//! 鼠标与键盘输入。
//!
//! 对话框、窗口内的菜单、提问和工具面板开着时，输入先归它们；其余的按键、鼠标键、双击与滚轮
//! 都先翻成一个 [`Trigger`]，到按键表（见 `crate::keymap`）里查该执行哪个命令，
//! 所以样样都能在配置里重新映射。拖动是例外：它另有“拖动角色”（移动窗口、滚动图像或不做事）。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey, PhysicalKey};

use super::{dist, gallery, App, Drag, DRAG_THRESHOLD};
use crate::app::tools::Tool;
use crate::keymap::{Button, DragRole, Keymap, Mods, Trigger, Wheel};
use crate::platform;
use crate::ui::toolbar::{self, Action, Layout};

/// 一次滚轮事件最多连续触发几次动作（飞快地转滚轮也不至于一下翻过几十张）。
const MAX_NOTCHES_PER_EVENT: usize = 8;

/// 判定“单按一下 Alt”：按下之后到松开之前没有任何别的输入，松开时才算。
#[derive(Default)]
pub(super) struct AltTap(bool);

impl AltTap {
    /// Alt 按下。按住不放时系统会不断重复“按下”：重复的不算，也不打断；
    /// 窗口系统补发的（切回窗口时为按着的键合成的）不算；
    /// 已经按着 Ctrl、Shift、Win 的话是在按组合键，也不算。
    fn pressed(&mut self, repeat: bool, synthetic: bool, others_held: bool) {
        if !repeat {
            self.0 = !synthetic && !others_held;
        }
    }

    /// 按着 Alt 期间碰了别的键、鼠标键或滚轮，或者窗口失去了焦点：这次不算“单按”。
    pub(super) fn interrupted(&mut self) {
        self.0 = false;
    }

    /// Alt 松开：真是单按一下返回真。补发的松开（失去焦点时合成的）不算。
    fn released(&mut self, synthetic: bool) -> bool {
        std::mem::take(&mut self.0) && !synthetic
    }
}

/// 哪些键是在本窗口里按下、还没松开的。
///
/// 窗口拿到焦点的那一刻，键盘上可能早有键按着：在截图软件里按 Enter 收尾，它关掉自己的画面，
/// 焦点回到这里时回车还没松手；按 Esc 取消截图，却让这里把程序退了，更糟。资源管理器里按 Enter 打开文件、
/// 文件对话框里按 Enter 确定，也是一样。这些键是在别处按下的，不是对本窗口的操作。
/// winit 会把此刻按着的键补发成“按下”（`is_synthetic`），长按时系统接着发的重复按下却没有这个标记，
/// 所以另外记下哪些键是在这里按下的：补发的、没见过它按下的重复，都不当作操作。
#[derive(Default)]
pub(super) struct KeysDown(HashSet<PhysicalKey>);

impl KeysDown {
    /// 一次“按下”该不该当作用户在本窗口里的操作。
    pub(super) fn pressed(&mut self, key: PhysicalKey, repeat: bool, synthetic: bool) -> bool {
        if synthetic {
            return false;
        }
        if repeat {
            return self.0.contains(&key);
        }
        self.0.insert(key);
        true
    }

    pub(super) fn released(&mut self, key: PhysicalKey) {
        self.0.remove(&key);
    }

    /// 得到或失去焦点：之前记的不再作数（松开的消息多半收不到了）。
    pub(super) fn reset(&mut self) {
        self.0.clear();
    }

    pub(in crate::app) fn contains_code(&self, code: winit::keyboard::KeyCode) -> bool {
        self.0.contains(&PhysicalKey::Code(code))
    }
}

/// 按着的键拖出阈值之后要做的事。
#[derive(Debug, PartialEq, Eq)]
enum DragStart {
    /// 滚动图像。
    Pan,
    /// 交给系统移动窗口（只有左键能这样，之后的事系统管）。
    SystemMove,
    /// 自己让窗口跟着指针走。
    ManualMove,
    /// 拖出一个框，松开后放大到框里的区域。
    ZoomRegion,
    Nothing,
}

/// 拖动角色落到具体做法上。全屏时窗口动不了，“移动窗口”改成滚动图像；
/// 系统的窗口拖动只认鼠标的左键（手指拖它不会动，实测过），别的键与手指只能自己挪。
/// 单张图的画布上，拖一下鼠标做什么：按住主修饰键拖左键总是拖框放大（`region` 已含
/// “现在框得出东西”），按住 Alt 拖左键总是移窗口——两个都是硬编码，不进配置
/// （Alt+拖动移窗口是 Linux 桌面自己的习惯，窗口管理器常常直接代劳了；#29）；
/// 其余听配置里这一键的角色。
fn canvas_drag_role(keymap: &Keymap, button: Button, region: bool, alt: bool) -> DragRole {
    if button == Button::Left && region {
        DragRole::ZoomRegion
    } else if button == Button::Left && alt {
        DragRole::MoveWindow
    } else {
        keymap.drag(button)
    }
}

/// 拖动画布时的角色。`on_bar`：拖动从已经露出的工具栏的条身上开始——那里是拖动把手，
/// 不管哪套预设、按着什么修饰键都挪窗口（主修饰键的拖框放大是对着画面里的图说的，
/// 条上没有图可框；把手的判定在 `begin_drag` 里，按拖动开始时的位置算）。
fn canvas_or_bar_drag_role(
    keymap: &Keymap,
    button: Button,
    region: bool,
    alt: bool,
    on_bar: bool,
) -> DragRole {
    if on_bar {
        DragRole::MoveWindow
    } else {
        canvas_drag_role(keymap, button, region, alt)
    }
}

fn drag_start(role: DragRole, button: Button, fullscreen: bool, by_finger: bool) -> DragStart {
    match (role, fullscreen) {
        (DragRole::Pan, _) | (DragRole::MoveWindow, true) => DragStart::Pan,
        (DragRole::MoveWindow, false) if button == Button::Left && !by_finger => {
            DragStart::SystemMove
        }
        (DragRole::MoveWindow, false) => DragStart::ManualMove,
        (DragRole::ZoomRegion, _) => DragStart::ZoomRegion,
        (DragRole::Nothing, _) => DragStart::Nothing,
    }
}

impl App {
    pub(super) fn cursor_px(&self) -> (i32, i32) {
        (self.cursor.0 as i32, self.cursor.1 as i32)
    }

    /// 工具栏现在（看图的，或编辑视图的那一套）的排布。
    pub(super) fn toolbar_layout(&self) -> Layout {
        let width = self.window.as_ref().map_or(0, |w| w.inner_size().width);
        toolbar::layout_for(self.toolbar_bar(), width as i32, self.em())
    }

    /// Combined modifier state across the main window and any focused floating tool shell,
    /// so `Ctrl+Wheel` / `Shift+Wheel` on the canvas stay accurate when the toolbar owns focus.
    pub(in crate::app) fn effective_mods(&self) -> winit::keyboard::ModifiersState {
        self.mods
            | self
                .tool_win
                .as_ref()
                .map_or(winit::keyboard::ModifiersState::empty(), |w| w.mods())
    }

    /// 此刻按着的修饰键。
    pub(super) fn held(&self) -> Mods {
        Mods::from(self.effective_mods())
    }

    pub(super) fn on_cursor_moved(&mut self, pos: (f64, f64)) {
        self.cursor = pos;
        // 对话框开着：窗口是“模态”的，指针不驱动任何东西（位置照记，关掉后接着用）
        if self.dialog_open() {
            return;
        }
        // 窗口内的菜单开着：指针归菜单
        if self.popup_moved() {
            return;
        }
        // An open modal dialog captures pointer movement and blocks everything beneath.
        if self.modal_cursor_moved() {
            return;
        }
        // Bottom-left mode shortcut hint card toggle gets pointer hover priority over canvas.
        if self.hints_moved() {
            return;
        }
        // 指针在工具面板上（或正拖着面板里的东西）：不再驱动工具栏与图像拖动
        if self.tool_pointer_moved() {
            return;
        }
        // 导航小窗：指针碰到右上角就弹出；正拖着小窗时图像跟着滚动或缩放
        if self.nav_moved() {
            return;
        }
        // 对比分屏的分界线：正拖着它就跟着指针走；指针在线上换成左右拖的光标
        if self.divider_moved() {
            return;
        }
        if self.sideby.is_some() {
            // 并排对比盖着整个窗口：工具栏、缩略图条都不在，只管指针下面哪一格转活跃
            if self.sideby_hover(pos) {
                self.request_redraw();
            }
        } else if self.gallery.is_some() {
            // 画廊盖着整个窗口：工具栏、窗口的角、取色与缩略图条都不在，只管哪一格亮着
            self.gallery_moved();
        } else {
            // 拖动图像、拖框时指针扫过顶边不该弹出工具栏；奔着窗口的角去的时候也不该
            let panning = matches!(self.drag, Drag::Panning { .. } | Drag::Zooming { .. });
            let at_corner = self.corner_under_cursor().is_some();
            let (lay, hot) = (self.toolbar_layout(), toolbar::hot_zone(self.em()));
            if self.chrome.on_move(
                self.cursor_px(),
                &lay,
                hot,
                !panning && !at_corner,
                Instant::now(),
            ) {
                self.request_redraw();
            }
            self.corner_hover();
            self.pick_hover();
            self.strip_moved();
            self.welcome_moved();
        }
        match self.drag {
            Drag::Idle => {}
            Drag::Pending { button, start } => {
                if dist(start, pos) > DRAG_THRESHOLD {
                    self.begin_drag(button, start, pos);
                }
            }
            Drag::Panning { button, last } => {
                self.drag = Drag::Panning { button, last: pos };
                // 并排对比里拖动平移的是各格的视图（锁定时联动），不是单图视图
                if self.sideby.is_some() {
                    self.sideby_pan(pos.0 - last.0, pos.1 - last.1);
                } else {
                    self.pan_by(pos.0 - last.0, pos.1 - last.1);
                }
            }
            Drag::Moving { grab, .. } => self.move_window(pos, grab),
            Drag::Zooming { .. } => self.band_moved(pos),
            Drag::Banding { .. } => self.gallery_band_moved(pos),
        }
        // 标注的笔刷圈跟着指针走：指针每动一下都要重画（只有笔刷类工具开着才要）
        if self
            .tool
            .as_ref()
            .is_some_and(Tool::annotate_ring_tracks_cursor)
        {
            self.request_redraw();
        }
    }

    /// 按着的键拖出了阈值：按它的拖动角色开始拖。
    fn begin_drag(&mut self, button: Button, start: (f64, f64), pos: (f64, f64)) {
        // 拖动不是双击的第一下（窗口跟着指针走，松手后指针在窗口里还在老地方）
        self.last_click = None;
        // 并排对比开着：左键拖就是平移各格（锁定时联动），不听配置里的拖动角色——
        // 框选、拖框放大都是对着单张图的说法，好几张摆在一起时说不清是对谁
        if self.sideby.is_some() {
            if button == Button::Left {
                self.drag = Drag::Panning {
                    button,
                    last: start,
                };
                self.on_cursor_moved(pos);
            } else {
                self.drag = Drag::Idle;
            }
            return;
        }
        // 画廊开着：墙上左键拖是框选；底栏是拖窗口的把手（右键拖着它也能挪），
        // 墙上右键拖着不干什么。拖起来了就不是点击。
        // 否则按住主修饰键拖左键，总是拖框放大，不用配置（框不出东西时让位给配置里的角色）
        if self.gallery.is_some() {
            self.gallery_dragged();
            // 底栏在窗口化时是拖窗口的把手；全屏时窗口挪不动，底栏回落成墙，左键拖是框选
            if button == Button::Left && (self.fullscreen || !self.gallery_in_footer(start)) {
                self.gallery_band_begin(start, pos);
                return;
            }
        }
        // 按在已经露出的工具栏的空白处（按钮在按下时就拦走了，到不了这里）：条身是
        // 拖动把手——不管配置里的拖动角色是哪套，拖着它都挪窗口（全屏时照旧回落成平移）。
        // 没露出时顶边就是画面，角色照画布的来。把手的判定用拖动开始时的位置：
        // 指针在条上时收起倒计时不会走，拖到半截条也不会没，按开始时的样子算不错账。
        let on_bar = {
            let lay = self.toolbar_layout();
            self.chrome.covers((start.0 as i32, start.1 as i32), &lay)
        };
        let role = if self.gallery.is_some() {
            match (button, self.gallery_in_footer(start)) {
                (_, true) => gallery::drag_role(self.fullscreen),
                (_, false) => DragRole::Nothing,
            }
        } else {
            canvas_or_bar_drag_role(
                &self.keymap,
                button,
                self.region_key_held() && self.can_zoom_region(),
                self.mods.alt_key(),
                on_bar,
            )
        };
        // 手指拖要自己挪窗口，只在 Windows 上实测过系统的拖动不跟手指；别的系统照旧交给系统
        let by_finger = cfg!(windows) && self.touch.is_down();
        match drag_start(role, button, self.fullscreen, by_finger) {
            DragStart::Pan => {
                self.drag = Drag::Panning {
                    button,
                    last: start,
                };
                self.on_cursor_moved(pos);
            }
            DragStart::SystemMove => {
                self.drag = Drag::Idle;
                if let Some(w) = &self.window {
                    // 交给系统移动窗口：平滑，且在 X11/Wayland 上也可用
                    let _ = w.drag_window();
                }
            }
            DragStart::ManualMove => {
                self.drag = Drag::Moving {
                    button,
                    grab: start,
                };
                self.on_cursor_moved(pos);
            }
            DragStart::ZoomRegion if self.can_zoom_region() => self.begin_band(button, start, pos),
            // 面板开着或没有图：框不出东西
            DragStart::ZoomRegion | DragStart::Nothing => self.drag = Drag::Idle,
        }
    }

    /// 让窗口跟着指针走：按下时窗口里的 `grab` 点要始终在指针下面。
    fn move_window(&mut self, pos: (f64, f64), grab: (f64, f64)) {
        let Some(win) = &self.window else {
            return;
        };
        let Ok(at) = win.outer_position() else {
            return;
        };
        let (dx, dy) = (
            (pos.0 - grab.0).round() as i32,
            (pos.1 - grab.1).round() as i32,
        );
        win.set_outer_position(PhysicalPosition::new(at.x + dx, at.y + dy));
    }

    pub(super) fn on_mouse(
        &mut self,
        el: &ActiveEventLoop,
        state: ElementState,
        button: MouseButton,
    ) {
        // Alt 按着时点了鼠标：这次 Alt 是配合鼠标用的，不是“单按一下”
        if state == ElementState::Pressed {
            self.alt_tap.interrupted();
        }
        // 对话框开着：窗口是“模态”的，鼠标键不理
        if self.dialog_open() {
            return;
        }
        // 窗口内的菜单开着：鼠标键归菜单（按在菜单外面只是把它关掉）
        if self.popup_mouse(el, state, button) {
            return;
        }
        // An open modal dialog captures all mouse clicks (#83).
        if self.modal_mouse(el, state, button) {
            return;
        }
        let Some(button) = Button::from_winit(button) else {
            return;
        };
        match (button, state) {
            (Button::Left, ElementState::Pressed) => self.left_pressed(el),
            (Button::Left, ElementState::Released) => self.left_released(el),
            // 右键既能点（弹菜单）也能拖（滚动图像）：按下先等着，松开时才分得出
            // （按在导航小窗上例外：那里右键上下拖是缩放，直接归小窗）
            (Button::Right, ElementState::Pressed) => {
                if !self.nav_pressed(button) {
                    self.drag = Drag::Pending {
                        button,
                        start: self.cursor,
                    }
                }
            }
            (Button::Right, ElementState::Released) => {
                if !self.nav_released(button) {
                    self.drag_button_released(el, button)
                }
            }
            // 其余的键不能拖，按下就触发
            (Button::Middle | Button::Back | Button::Forward, ElementState::Pressed) => {
                if button == Button::Middle
                    && self.tool.as_ref().is_some_and(|t| t.annotate_wants_ime())
                {
                    if let Ok(Some(txt)) = platform::clipboard::get_text(0) {
                        if let Some(tool) = self.tool.as_mut() {
                            tool.annotate_paste_clipboard_text(&txt);
                            self.request_redraw();
                        }
                    }
                    return;
                }
                self.fire(el, Trigger::Click(button, self.held()));
            }
            (Button::Middle | Button::Back | Button::Forward, ElementState::Released) => {}
        }
    }

    fn left_pressed(&mut self, el: &ActiveEventLoop) {
        // 按在工具面板上：由面板处理，不参与拖动与双击判定
        if self.tool_form_pressed() {
            return;
        }
        // 并排对比盖着整个窗口（画廊在它底下）：按下不作选择、不参与双击判定，
        // 只登记成可能的拖动起点——拖起来是平移各格（见 `begin_drag`），松开什么也没发生
        if self.sideby.is_some() {
            self.drag = Drag::Pending {
                button: Button::Left,
                start: self.cursor,
            };
            return;
        }
        // 画廊盖着整个窗口：工具栏、小窗、画面都不在。按在哪一格上就选中它（松开时还在才打开），
        // 按着拖出去是挪窗口
        if self.gallery.is_some() {
            self.gallery_pressed();
            return;
        }
        // 按在工具栏按钮上：同样不参与拖动与双击判定
        let lay = self.toolbar_layout();
        if let Some(action) = self.chrome.hit(self.cursor_px(), &lay) {
            if self.toolbar_look().enabled(action) {
                self.chrome.press(action);
                self.request_redraw();
            }
            return;
        }
        // 按在对比分屏的分界线上：拖动归它，不参与图像拖动与双击判定
        if self.divider_pressed() {
            return;
        }
        // 按在导航小窗上：拖动归小窗，不参与图像拖动与双击判定
        if self.nav_pressed(Button::Left) {
            return;
        }
        // 按在详细信息面板、操作一览上：吃掉，也不参与图像拖动与双击判定
        if self.sheet_pressed() || self.help_pressed() {
            return;
        }
        // 按在空窗口欢迎卡片的按钮上：同样不参与拖动与双击判定，松开时指针还在上面才算点击
        if self.welcome_pressed() {
            return;
        }
        // Clicks on the mode shortcut hint card never start a canvas stroke or drag.
        if self.hints_pressed() {
            return;
        }
        // Hold Space while annotating to pan the canvas with left-drag without drawing.
        if self.tool.as_ref().is_some_and(Tool::is_annotate)
            && self.space_held()
            && !self.tool_wants_text()
            && !self.over_frame(self.cursor)
        {
            self.drag = Drag::Panning {
                button: Button::Left,
                last: self.cursor,
            };
            self.set_cursor_icon(winit::window::CursorIcon::Grabbing);
            return;
        }
        // 画面上的编辑交互（裁剪框）
        if self.tool_canvas_pressed() {
            return;
        }
        // 按在窗口的角上：交给系统拖，图跟着缩放
        if self.corner_pressed() {
            return;
        }
        // 按在缩略图条上：点中哪一格就转到哪一张；不参与图像拖动与双击判定
        if self.strip_pressed(el) {
            return;
        }
        let now = Instant::now();
        let interval = Duration::from_millis(platform::double_click_ms());
        let is_double = self
            .last_click
            .take()
            .is_some_and(|(t, p)| now.duration_since(t) <= interval && dist(p, self.cursor) <= 4.0);
        // 双击没绑命令就当作又一次普通的按下
        // 取色开着：双击也只是取色（两下各取一次），不触发双击绑的命令
        if is_double && !self.picker && self.fire(el, Trigger::DoubleClick(self.held())) {
            return;
        }
        self.last_click = Some((now, self.cursor));
        self.drag = Drag::Pending {
            button: Button::Left,
            start: self.cursor,
        };
    }

    fn left_released(&mut self, el: &ActiveEventLoop) {
        // 拖角的系统循环结束时，Windows 会补发这一下松开：拖完了
        if self.resizing.is_some() {
            self.finish_corner_resize();
            return;
        }
        if matches!(
            self.drag,
            Drag::Panning {
                button: Button::Left,
                ..
            }
        ) {
            self.drag_button_released(el, Button::Left);
            if self.tool.as_ref().is_some_and(Tool::is_annotate) {
                let icon = if self.space_held() && !self.tool_wants_text() {
                    winit::window::CursorIcon::Grab
                } else {
                    winit::window::CursorIcon::Default
                };
                self.set_cursor_icon(icon);
            }
            return;
        }
        if self.tool_released() || self.divider_released() || self.nav_released(Button::Left) {
            return;
        }
        if self.welcome_released(el) {
            return;
        }
        if self.hints_released() {
            return;
        }
        if let Some(action) = self.chrome.release() {
            self.request_redraw();
            // 松手时指针还在原来的按钮上才算点击
            let lay = self.toolbar_layout();
            if self.chrome.hit(self.cursor_px(), &lay) == Some(action) {
                self.run(el, action);
            }
            return;
        }
        self.drag_button_released(el, Button::Left);
    }

    /// 左键或右键松开：没拖起来就是一次点击，拖着的就到此为止。
    fn drag_button_released(&mut self, el: &ActiveEventLoop, button: Button) {
        match self.drag {
            Drag::Pending { button: b, .. } if b == button => {
                self.drag = Drag::Idle;
                // 画廊开着：左键点一下是打开按下的那一格，不是画面上的点击命令
                if button == Button::Left && self.gallery.is_some() {
                    self.gallery_clicked(el);
                    return;
                }
                // 画廊开着、右键点在某一格上：先选中它，菜单里对着“这一张”的命令才对着它
                if button == Button::Right && self.gallery.is_some() {
                    self.gallery_right_clicked();
                }
                // 取色开着：左键点一下就是取色，不再触发绑定的点击命令
                if button == Button::Left && self.pick_click() {
                    return;
                }
                // 标注开着：右键单击定稿活动图案、收尾折线，右键菜单让位
                if button == Button::Right && self.tool_right_clicked() {
                    return;
                }
                self.fire(el, Trigger::Click(button, self.held()));
            }
            Drag::Panning { button: b, .. } | Drag::Moving { button: b, .. } if b == button => {
                self.drag = Drag::Idle;
            }
            Drag::Banding { button: b } if b == button => {
                self.drag = Drag::Idle;
                self.gallery_band_end();
            }
            Drag::Zooming {
                button: b,
                start,
                now,
            } if b == button => {
                self.drag = Drag::Idle;
                self.zoom_to_region(start, now);
            }
            Drag::Idle
            | Drag::Pending { .. }
            | Drag::Panning { .. }
            | Drag::Moving { .. }
            | Drag::Zooming { .. }
            | Drag::Banding { .. } => {}
        }
    }

    /// 执行 `trigger` 绑定的命令，没绑就什么也不做并返回假。缩放以指针所在处为不动点。
    fn fire(&mut self, el: &ActiveEventLoop, trigger: Trigger) -> bool {
        let Some(action) = self.keymap.get(&trigger) else {
            return false;
        };
        self.run_at(el, action, self.cursor);
        true
    }

    pub(super) fn on_wheel(&mut self, el: &ActiveEventLoop, delta: MouseScrollDelta) {
        self.alt_tap.interrupted();
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, y) => y as f64,
            MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
        };
        if steps == 0.0
            || self.dialog_open()
            || self.popup_wheel(steps)
            || self.modal_wheel()
            || self.tool_wheel(steps)
            // 画廊开着：滚轮是滚整面墙（画面看不见，不缩放也不翻页）。
            // 并排对比盖着它时不问（滚轮在那里是缩放各格）；缩略图条同理
            || (self.sideby.is_none() && self.gallery_wheel(steps))
            || self.sheet_wheel(steps)
            || self.help_wheel(steps)
            // 滚在缩略图条上：翻页（不是缩放）
            || (self.sideby.is_none() && self.strip_wheel(el, steps))
            // 压在编辑视图的工具栏、状态栏或右边那一列上：不是对着画面，不缩放也不翻页
            || self.over_frame(self.cursor)
        {
            return;
        }
        let dir = if steps > 0.0 { Wheel::Up } else { Wheel::Down };
        let Some(action) = self.keymap.get(&Trigger::Wheel(dir, self.held())) else {
            return;
        };
        match action {
            // 并排对比开着：缩放对着指针下面那一格的各格联动（平滑滚动同单图的口径）
            Action::ZoomIn if self.sideby.is_some() => {
                self.sideby_zoom(steps.abs(), Some(self.cursor))
            }
            Action::ZoomOut if self.sideby.is_some() => {
                self.sideby_zoom(-steps.abs(), Some(self.cursor))
            }
            // 缩放跟着滚动量走，触摸板的小幅滚动也是平滑的
            Action::ZoomIn => self.zoom_steps(steps.abs(), self.cursor),
            Action::ZoomOut => self.zoom_steps(-steps.abs(), self.cursor),
            // 别的命令一格触发一次；零碎的滚动先攒够一格
            other => self.wheel_notches(el, other, steps),
        }
    }

    pub(super) fn wheel_notches(&mut self, el: &ActiveEventLoop, action: Action, steps: f64) {
        // 换了方向就重新攒
        if self.wheel_acc * steps < 0.0 {
            self.wheel_acc = 0.0;
        }
        self.wheel_acc += steps;
        let whole = self.wheel_acc.abs().floor();
        if whole < 1.0 {
            return;
        }
        self.wheel_acc -= whole * self.wheel_acc.signum();
        for _ in 0..(whole as usize).min(MAX_NOTCHES_PER_EVENT) {
            self.run_at(el, action, self.cursor);
        }
    }

    /// 键盘事件。按下的键交给 [`App::on_key`]；Alt 例外：它自己按下时什么也不做，
    /// 要等松开时看——从按下到松开之间没有碰过别的键、鼠标键与滚轮，才算“单按一下 Alt”，
    /// 这时触发 `Alt` 这个触发（默认没绑，写 `"Alt" = "menu"` 就和 Windows 程序里“按一下 Alt 进菜单”一样）。
    /// 默认不绑是因为这个判定骗得过：别的程序的全局快捷键（Alt+A 之类）吞掉了字母键，
    /// 这里只会看到 Alt 按下又松开，分不出那是组合键。
    /// 窗口系统补发的（切换焦点时为按着的键合成的）按下与松开不算，
    /// 否则 Alt+Tab 切回来、松开 Alt 就会弹出菜单；别的键同理（见 [`KeysDown`]）。
    pub(super) fn on_key_event(&mut self, el: &ActiveEventLoop, event: &KeyEvent, synthetic: bool) {
        let is_alt = matches!(event.logical_key, Key::Named(NamedKey::Alt));
        match (event.state, is_alt) {
            (ElementState::Pressed, true) => {
                let others =
                    self.mods.control_key() || self.mods.shift_key() || self.mods.super_key();
                self.alt_tap.pressed(event.repeat, synthetic, others);
            }
            (ElementState::Pressed, false) => {
                // 补发的，以及没见过它按下的重复：不是对本窗口的操作（见 `KeysDown`）
                if !self
                    .keys_down
                    .pressed(event.physical_key, event.repeat, synthetic)
                {
                    return;
                }
                self.alt_tap.interrupted();
                self.on_key(el, &event.logical_key);
            }
            (ElementState::Released, true) => {
                if self.alt_tap.released(synthetic) {
                    self.on_bare_alt(el);
                }
            }
            (ElementState::Released, false) => self.keys_down.released(event.physical_key),
        }
    }

    /// 单按了一下 Alt：窗口内的菜单开着就收起它（和 Windows 的菜单一样，再按一下 Alt 退出菜单），
    /// 否则执行 `Alt` 绑的命令。对话框、提问和工具面板开着时不理，规矩同 [`App::on_key`]。
    fn on_bare_alt(&mut self, el: &ActiveEventLoop) {
        if self.dialog_open() {
            return;
        }
        if self.popup.is_some() {
            self.close_popup();
            return;
        }
        if self.modal.is_some() || self.tool.is_some() {
            return;
        }
        if let Some(action) = self.keymap.get(&Trigger::bare_alt()) {
            self.run(el, action);
        }
    }

    pub(super) fn on_key(&mut self, el: &ActiveEventLoop, key: &Key) {
        // 对话框开着：窗口是“模态”的，键盘不理（对话框拿着焦点，这里多半收不到）
        if self.dialog_open() {
            return;
        }
        // 窗口内的菜单开着时键盘归菜单
        if self.popup_key(el, key) {
            return;
        }
        // 提问开着时只认提问自己的按键
        if self.modal.is_some() {
            self.on_modal_key(el, key);
            return;
        }
        // An open panel owns the keyboard while it is embedded. With an independent shell,
        // the main window is still the canvas: pressing the edit-view trigger there switches
        // workspaces rather than operating the form. The form's own Tab navigation happens
        // when the shell is focused; embedded panels keep their original keyboard capture.
        if self.tool.is_some() {
            if self.tool_in_own_window()
                && !self
                    .tool
                    .as_ref()
                    .is_some_and(super::tools::Tool::wants_frameless)
            {
                let edit_view = Trigger::from_key(key, self.held())
                    .and_then(|trigger| self.keymap.get(&trigger))
                    == Some(Action::EditView);
                if edit_view {
                    self.run(el, Action::EditView);
                    return;
                }
            }
            self.tool_key(key);
            return;
        }
        // 并排对比开着：Tab 换活跃格、L 切锁定是语境键，在快捷键表之前截住
        //（Tab 本来绑着编辑视图，对比态里让位给它自己的用法）
        if self.sideby_key(key) {
            return;
        }
        // 画廊开着：方向键、翻页键、Home、End 挪游标，回车打开；别的键照常走快捷键。
        // 对比态盖着画廊时游标挪动看不见，不问画廊
        if self.sideby.is_none() && self.gallery_key(el, key) {
            return;
        }
        let Some(trigger) = Trigger::from_key(key, self.held()) else {
            return;
        };
        if let Some(action) = self.keymap.get(&trigger) {
            self.run(el, action);
        }
    }
}

#[cfg(test)]
mod tests {
    use winit::keyboard::KeyCode;

    use super::*;

    #[test]
    fn move_window_goes_to_the_system_for_the_left_button_and_is_done_by_hand_for_others() {
        assert_eq!(
            drag_start(DragRole::MoveWindow, Button::Left, false, false),
            DragStart::SystemMove
        );
        assert_eq!(
            drag_start(DragRole::MoveWindow, Button::Right, false, false),
            DragStart::ManualMove
        );
        // 手指拖：系统的窗口拖动不跟手指，也要自己挪（全屏时仍是滚动图像）
        assert_eq!(
            drag_start(DragRole::MoveWindow, Button::Left, false, true),
            DragStart::ManualMove
        );
        assert_eq!(
            drag_start(DragRole::MoveWindow, Button::Left, true, true),
            DragStart::Pan
        );
    }

    #[test]
    fn alt_left_drag_moves_the_window_in_both_presets() {
        for preset in [crate::keymap::Preset::Vieas, crate::keymap::Preset::General] {
            let keymap = Keymap::defaults_for(preset);
            assert_eq!(
                canvas_drag_role(&keymap, Button::Left, false, true),
                DragRole::MoveWindow,
                "{preset:?}"
            );
        }
        // Alt 只认左键：右键拖着 Alt 仍听配置的
        let keymap = Keymap::defaults();
        assert_eq!(
            canvas_drag_role(&keymap, Button::Right, true, true),
            DragRole::Pan
        );
    }

    #[test]
    fn primary_modifier_zoom_region_wins_over_alt() {
        // region 为真（按着主修饰键且框得出东西）时先拖框放大，Alt 移窗口排在其后
        let keymap = Keymap::defaults();
        assert_eq!(
            canvas_drag_role(&keymap, Button::Left, true, true),
            DragRole::ZoomRegion
        );
        assert_eq!(
            canvas_drag_role(&keymap, Button::Left, true, false),
            DragRole::ZoomRegion
        );
        // 都不按：听配置的（vieas 的左键拖动是移窗口）
        assert_eq!(
            canvas_drag_role(&keymap, Button::Left, false, false),
            DragRole::MoveWindow
        );
        let general = Keymap::defaults_for(crate::keymap::Preset::General);
        assert_eq!(
            canvas_drag_role(&general, Button::Left, false, false),
            DragRole::Pan
        );
    }

    #[test]
    fn the_toolbar_body_is_a_drag_handle_in_both_presets_and_beats_the_region_modifier() {
        for preset in [crate::keymap::Preset::Vieas, crate::keymap::Preset::General] {
            let keymap = Keymap::defaults_for(preset);
            // 条身上：左键右键都挪窗口，与预设无关
            for button in [Button::Left, Button::Right] {
                assert_eq!(
                    canvas_or_bar_drag_role(&keymap, button, false, false, true),
                    DragRole::MoveWindow,
                    "{preset:?} {button:?}"
                );
            }
            // 条身之外：照画布——vieas 移窗口，general 平移
            assert_eq!(
                canvas_or_bar_drag_role(&keymap, Button::Left, false, false, false),
                match preset {
                    crate::keymap::Preset::Vieas => DragRole::MoveWindow,
                    crate::keymap::Preset::General => DragRole::Pan,
                },
                "{preset:?} 画布"
            );
        }
        // 按着主修饰键也从条身上开始拖：不拖框放大（条上没有图可框），照样挪窗口
        let keymap = Keymap::defaults();
        assert_eq!(
            canvas_or_bar_drag_role(&keymap, Button::Left, true, false, true),
            DragRole::MoveWindow
        );
    }

    #[test]
    fn a_lone_alt_press_and_release_counts_as_a_tap() {
        let mut alt = AltTap::default();
        alt.pressed(false, false, false);
        assert!(alt.released(false));
        // 松开之后状态清掉了：没有新的按下，再来一个松开不算
        assert!(!alt.released(false));
    }

    #[test]
    fn any_other_input_while_alt_is_down_cancels_the_tap() {
        let mut alt = AltTap::default();
        alt.pressed(false, false, false);
        alt.interrupted(); // Alt+别的键、Alt+点击、Alt+滚轮、失去焦点
        assert!(!alt.released(false));
    }

    #[test]
    fn holding_alt_repeats_the_press_without_cancelling_the_tap() {
        let mut alt = AltTap::default();
        alt.pressed(false, false, false);
        alt.pressed(true, false, false);
        alt.pressed(true, false, false);
        assert!(alt.released(false));
        // 没有真正的第一下按下，只有重复的：不算
        alt.pressed(true, false, false);
        assert!(!alt.released(false));
    }

    #[test]
    fn synthetic_events_and_chords_are_not_taps() {
        // 切回窗口时为按着的 Alt 合成的按下；之后用户松开 Alt
        let mut alt = AltTap::default();
        alt.pressed(false, true, false);
        assert!(!alt.released(false));
        // 失去焦点时合成的松开
        alt.pressed(false, false, false);
        assert!(!alt.released(true));
        // Ctrl 已经按着：这是组合键
        alt.pressed(false, false, true);
        assert!(!alt.released(false));
    }

    #[test]
    fn a_new_press_starts_over_after_an_interruption() {
        let mut alt = AltTap::default();
        alt.pressed(false, false, false);
        alt.interrupted();
        assert!(!alt.released(false));
        alt.pressed(false, false, false);
        assert!(alt.released(false));
    }

    const ENTER: PhysicalKey = PhysicalKey::Code(KeyCode::Enter);
    const RIGHT: PhysicalKey = PhysicalKey::Code(KeyCode::ArrowRight);

    #[test]
    fn a_key_pressed_here_counts_and_so_do_its_repeats() {
        let mut keys = KeysDown::default();
        assert!(keys.pressed(RIGHT, false, false));
        // 按住翻页：重复的按下照样算
        assert!(keys.pressed(RIGHT, true, false));
        assert!(keys.pressed(RIGHT, true, false));
        keys.released(RIGHT);
        // 松开之后再按是新的一次
        assert!(keys.pressed(RIGHT, false, false));
    }

    #[test]
    fn a_key_already_down_when_the_window_got_focus_does_not_count() {
        // 截图软件里的 Enter 刚关掉它的画面：焦点回到这里时回车还按着
        let mut keys = KeysDown::default();
        // 窗口系统在得到焦点时补发的“按下”
        assert!(!keys.pressed(ENTER, false, true));
        // 长按时系统接着发的重复按下没有补发的标记，但没见过它在这里按下，同样不算
        assert!(!keys.pressed(ENTER, true, false));
        assert!(!keys.pressed(ENTER, true, false));
        // 松开（真的或补发的）之后再按，才是用户在这里的操作
        keys.released(ENTER);
        assert!(keys.pressed(ENTER, false, false));
        assert!(keys.pressed(ENTER, true, false));
    }

    #[test]
    fn keys_are_told_apart() {
        let mut keys = KeysDown::default();
        assert!(keys.pressed(RIGHT, false, false));
        // 按着方向键，不会让别处按下的回车变得算数
        assert!(!keys.pressed(ENTER, true, false));
        keys.released(ENTER);
        assert!(keys.pressed(RIGHT, true, false));
    }

    #[test]
    fn a_key_known_only_through_a_synthetic_press_is_not_remembered() {
        let mut keys = KeysDown::default();
        assert!(!keys.pressed(ENTER, false, true));
        // 补发的按下没有记进去：之后的重复仍然不算
        assert!(!keys.pressed(ENTER, true, false));
    }

    #[test]
    fn gaining_or_losing_focus_forgets_what_was_down() {
        let mut keys = KeysDown::default();
        assert!(keys.pressed(RIGHT, false, false));
        keys.reset();
        // 失去焦点时松开的消息收不到：回来后它按没按着不得而知，重复的按下不算
        assert!(!keys.pressed(RIGHT, true, false));
        assert!(keys.pressed(RIGHT, false, false));
    }

    #[test]
    fn a_fullscreen_window_cannot_move_so_that_drag_pans_the_picture() {
        for button in [Button::Left, Button::Right] {
            assert_eq!(
                drag_start(DragRole::MoveWindow, button, true, false),
                DragStart::Pan
            );
        }
    }

    #[test]
    fn pan_and_nothing_do_not_depend_on_the_button_the_screen_mode_or_a_finger() {
        for button in [Button::Left, Button::Right] {
            for fullscreen in [false, true] {
                for by_finger in [false, true] {
                    assert_eq!(
                        drag_start(DragRole::Pan, button, fullscreen, by_finger),
                        DragStart::Pan
                    );
                    assert_eq!(
                        drag_start(DragRole::Nothing, button, fullscreen, by_finger),
                        DragStart::Nothing
                    );
                }
            }
        }
    }

    #[test]
    fn dragging_a_region_does_not_depend_on_the_button_the_screen_mode_or_a_finger() {
        for button in [Button::Left, Button::Right] {
            for fullscreen in [false, true] {
                for by_finger in [false, true] {
                    assert_eq!(
                        drag_start(DragRole::ZoomRegion, button, fullscreen, by_finger),
                        DragStart::ZoomRegion
                    );
                }
            }
        }
    }
}
