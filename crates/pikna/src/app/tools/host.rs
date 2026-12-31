//! `App` 这一侧管着的面板：打开与关闭、键盘与鼠标怎么交给它、面板发出的事（选文件夹、
//! 开始转换、后台量大小）怎么办，以及后台的进展怎么送回面板。

use std::path::Path;

use super::*;
use crate::codec;
use crate::platform::FileFilter;

impl App {
    /// 对着当前图的工具要用的图。上一步编辑还在后台做、或根本没有图时没有。
    fn picture_for_tool(&mut self) -> Option<Arc<Picture>> {
        let pic = self.pic.clone()?;
        if self.editing() {
            self.flash_busy();
            return None;
        }
        Some(pic)
    }

    /// 打开一个工具面板。已经开着一个工具时不响应；改图的工具在上一步编辑还在后台做时也不响应。
    pub(in super::super) fn open_tool(&mut self, kind: ToolKind) {
        if self.tool.is_some() {
            return;
        }
        let tool = match kind {
            ToolKind::Resize => match self.picture_for_tool() {
                Some(pic) => resize::open(&pic),
                None => return,
            },
            ToolKind::Expand => match self.picture_for_tool() {
                Some(pic) => expand::open(&pic),
                None => return,
            },
            ToolKind::Rotate => match self.picture_for_tool() {
                Some(pic) => rotate::open(&pic),
                None => return,
            },
            ToolKind::Perspective => match self.picture_for_tool() {
                Some(pic) => perspective::open(&pic),
                None => return,
            },
            ToolKind::Crop => match self.picture_for_tool() {
                Some(pic) => crop::open(&pic),
                None => return,
            },
            ToolKind::Annotate => match self.picture_for_tool() {
                Some(pic) => annotate::open(&pic),
                None => return,
            },
            ToolKind::Watermark => match self.picture_for_tool() {
                Some(pic) => watermark::open(&pic),
                None => return,
            },
            ToolKind::Filter(filter) => match self.picture_for_tool() {
                Some(pic) => filter::open(filter, &pic, self.frame),
                None => return,
            },
            // 转换的是磁盘上的文件，不碰当前这张图：不用图在、也不怕上一步编辑还没做完
            ToolKind::Convert => {
                if self.list.len() == 0 {
                    return;
                }
                // 画廊开着：转选区里的（哪怕只有一格，压缩包条目也照转）；看图界面是整份翻页列表
                let (sources, selection) = match self.gallery.as_ref() {
                    Some(_) => {
                        let indices = self.target_indices();
                        (
                            indices
                                .iter()
                                .filter_map(|&i| self.list.sources().get(i))
                                .cloned()
                                .collect::<Vec<_>>(),
                            true,
                        )
                    }
                    None => (self.list.sources().to_vec(), false),
                };
                if sources.is_empty() {
                    return;
                }
                convert::open(
                    sources,
                    self.has_unsaved(),
                    selection,
                    &self.settings.state.convert,
                )
            }
            ToolKind::Export => match self.picture_for_tool() {
                Some(pic) => {
                    let src = self.shown.clone().or_else(|| self.list.current().cloned());
                    let default = save::default_format(
                        src.as_ref().and_then(Source::ext).as_deref(),
                        pic.animated(),
                    );
                    let frame = self.frame.min(pic.frames.len() - 1);
                    let original = src.as_ref().and_then(Source::byte_len);
                    export::open(pic, frame, default, original, &self.settings.state.export)
                }
                None => return,
            },
            // 改的是磁盘上的文件名，不碰图，所以没有图（打不开的文件也想改名）、上一步编辑还没做完都不碍事。
            // 对着“这一张”（画廊开着时是选中的那一格，见 [`App::file_target`]），与删除、属性同一条路
            ToolKind::Rename => {
                // 画廊开着且选区里有好几个真实文件：进批量重命名面板喂它们；
                // 只有一个（含看图界面的“这一张”）：单文件改名面板，和原来一样
                let indices = self.target_indices();
                let (files, _) = crate::app::files::real_files_in(self.list.sources(), &indices);
                match files.len() {
                    0 => return,
                    1 => rename::open(&files[0].1),
                    _ => match self.batch_rename_inputs() {
                        Some((paths, others, undoable)) => batch_rename::open(
                            paths,
                            others,
                            &self.settings.config.rename_rule(),
                            undoable,
                            self.gallery.is_some(),
                        ),
                        None => return,
                    },
                }
            }
            // 同上：改的是当前文件夹里全部图像的文件名，不碰图
            ToolKind::BatchRename => match self.batch_rename_inputs() {
                Some((paths, others, undoable)) => batch_rename::open(
                    paths,
                    others,
                    &self.settings.config.rename_rule(),
                    undoable,
                    self.gallery.is_some(),
                ),
                None => return,
            },
            // 识别的是眼前这张图的这一帧（含还没保存的编辑）：上一步编辑还在后台做时不开
            ToolKind::Ocr => match self.picture_for_tool() {
                Some(pic) => {
                    let frame = self.frame.min(pic.frames.len().saturating_sub(1));
                    ocr::open(&pic, frame, self.settings.config.ocr_prefs())
                }
                None => return,
            },
            // 只是挑一张去看：不碰当前这张图，没有图（打不开的文件）、上一步编辑还没做完都不碍事
            ToolKind::Files => {
                if self.list.len() < 2 {
                    return;
                }
                let names = self.list.sources().iter().map(files::name_of).collect();
                files::open(names, self.list.position())
            }
            // 要在面板打开之前看一眼哪些命令现在能用：面板一开，大多数命令都会因“有面板开着”而灰掉
            ToolKind::Palette => {
                let entries = palette::entries(
                    &self.toolbar_look(),
                    &self.keymap,
                    &self.settings.config.tools,
                );
                let recent = self
                    .settings
                    .state
                    .recent
                    .iter()
                    .filter_map(|name| Action::from_name(name))
                    .collect();
                palette::open(entries, recent)
            }
        };
        // 详细信息面板、操作一览让位：它们与工具面板抢同一片画面；取色也退出（画面成了面板的预览）
        self.sheet = None;
        self.close_help();
        self.pick_off();
        self.tool = Some(tool);
        // 面板装好了再问它要不要载回上次的水印图片（批量转换的记忆）：后台解码，
        // 结果走通常的 image_loaded 回来；面板先装着，状态行说正在载入
        if let Some(path) = self.tool.as_ref().and_then(Tool::watermark_reload) {
            self.load_watermark_image(path);
        }
        // 动画停在当前这一帧：滤镜、裁剪与另存为都是对着一帧在调，关了面板再接着播；
        // 只看一个通道的也回到彩色：面板调的、识别的都是图本身，画面得是它的样子
        // （转换、改名与文件列表、命令面板不管动画，也不碍着看通道）
        if !matches!(
            kind,
            ToolKind::Convert
                | ToolKind::Rename
                | ToolKind::BatchRename
                | ToolKind::Files
                | ToolKind::Palette
        ) {
            self.anim_at = None;
            self.channel_off();
        }
        self.make_room_for_tool();
        self.pump_estimate();
        self.pump_ocr();
        if kind == ToolKind::Annotate && (self.view.zoom - 1.0).abs() > 1e-3 {
            self.toast(crate::app::ToastKind::Zoom);
        }
        self.request_redraw();
    }

    /// 关掉工具面板：窗口的最小尺寸放开；窗口若是为面板撑大的、之后没人动过，就缩回原来的大小；
    /// 钉在编辑视图右边那一列上的面板关了，那一列也还给画面（窗口缩回去）。
    pub(in super::super) fn close_tool(&mut self) {
        // 标注会话进历史的唯一时机:关掉面板才把整段会话铺平成一步编辑
        let op = self.tool.as_mut().and_then(|tool| tool.take_session_edit());
        if let Some(op) = op {
            self.edit(op);
        }
        if self.close_tool_in_place() {
            self.sync_frame();
        }
    }

    /// Reset embedded form tooltip state (on leave, press, or tool close).
    pub(in super::super) fn clear_embedded_tip(&mut self) {
        self.embedded_tip = None;
        self.embedded_tip_at = None;
        self.embedded_tip_shown = false;
    }

    /// Update embedded form tooltip dwell state from the current hovered cell.
    fn sync_embedded_tip(&mut self, next: Option<(form::Rect, String)>) {
        if self.embedded_tip == next {
            return;
        }
        let was_shown = self.embedded_tip_shown;
        self.embedded_tip = next;
        match &self.embedded_tip {
            Some(_) if was_shown => {
                self.embedded_tip_shown = true;
                self.embedded_tip_at = None;
            }
            Some(_) => {
                self.embedded_tip_shown = false;
                self.embedded_tip_at = Some(Instant::now() + Duration::from_millis(280));
            }
            None => {
                self.embedded_tip_shown = false;
                self.embedded_tip_at = None;
            }
        }
    }

    /// 关掉工具面板，但不重排窗口：换了一张图时用——紧接着窗口要按新图重新排一遍（见 [`App::relayout`]），
    /// 先按旧图缩一次窗口只会让它偏离原位。真关了一个面板返回 `true`。
    pub(in super::super) fn close_tool_in_place(&mut self) -> bool {
        self.close_tool_window();
        self.clear_embedded_tip();
        let Some(tool) = self.tool.take() else {
            return false;
        };
        self.preview.clear();
        self.restart_animation();
        // 面板为自己定的最小尺寸放开（编辑视图里换回它自己的下限）
        self.apply_min_size();
        if let Some(win) = &self.window {
            if let (Some(g), false) = (tool.grown, self.fullscreen) {
                // 只撤销自己做过的：窗口被用户改过大小就不管，被挪过位置就不挪回去
                room::shrink_back(win, g);
            }
        }
        self.set_cursor_icon(CursorIcon::Default);
        self.request_redraw();
        true
    }

    /// 换光标；没变就不去打扰窗口系统。
    pub(in super::super) fn set_cursor_icon(&mut self, icon: CursorIcon) {
        if self.cursor_icon == icon {
            return;
        }
        self.cursor_icon = icon;
        if let Some(win) = &self.window {
            win.set_cursor(icon);
        }
    }

    /// 窗口至少要放得下面板，否则面板会被截掉：设最小尺寸，必要时撑大窗口、挪回工作区内；
    /// 要对着图调的工具还要让图（居中）露在面板旁边，不被面板盖住。
    pub(in super::super) fn make_room_for_tool(&mut self) {
        // 钉在编辑视图右边那一列上的面板：窗口按“图 + 留的边”重排（边里含这一列），不用另外腾地方
        if self.docked_tool() {
            self.arrange_tool();
            self.sync_frame();
            return;
        }
        // A picture-adjacent panel in normal viewing mode lives in its own window. Its
        // form never participates in the main-window layout, so opening it must not
        // resize, move or grow the image window.
        if self.tool_in_own_window() {
            return;
        }
        let em = self.em();
        let picture_w = self.pic.as_ref().map_or(0.0, |p| p.w * self.view.zoom);
        // 留着边的时候（编辑视图、缩略图条）窗口还得放得下它们：工具栏的全部按钮、条底下的一块画面
        let framed_min = self.framed().then(|| self.frame_min());
        let (Some(win), Some(tool)) = (self.window.clone(), self.tool.as_mut()) else {
            return;
        };
        let size = win.inner_size();
        tool.form.set_column(None);
        tool.form.layout(size.width as i32, size.height as i32, em);
        if self.fullscreen {
            return;
        }
        let (min_w, min_h) = tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        let min = match framed_min {
            Some((w, h)) => (min.0.max(w.ceil() as u32), min.1.max(h.ceil() as u32)),
            None => min,
        };
        win.set_min_inner_size(Some(PhysicalSize::new(min.0, min.1)));
        let want_w = if tool.needs_picture() {
            (picture_w.ceil() as i64 + 2 * i64::from(tool.form.beside_width())).max(0) as u32
        } else {
            0
        };
        let Ok(at) = win.outer_position() else { return };
        let now = ((size.width, size.height), (at.x, at.y));
        let to = room::room_for(now, min, want_w, platform::work_area(win.current_monitor()));
        if to == now {
            return;
        }
        let _ = win.request_inner_size(PhysicalSize::new(to.0 .0, to.0 .1));
        win.set_outer_position(PhysicalPosition::new(to.1 .0, to.1 .1));
        // 面板中途又变大、窗口再腾一次时，关面板要缩回的还是最初的样子
        let from = tool.grown.map_or(now, |g| g.from);
        tool.grown = Some(room::Grown { from, to });
    }

    /// 键盘交给面板（主窗口里内嵌的面板）。
    pub(in super::super) fn tool_key(&mut self, key: &Key) {
        let mods = self.mods;
        self.tool_key_with_mods(key, mods);
    }

    /// Send a key to the open panel using the modifier state of the window that received
    /// it. Main-window forms and independent tool windows share exactly the same panel
    /// keyboard semantics even though winit reports their modifiers separately.
    pub(in crate::app) fn tool_key_with_mods(
        &mut self,
        key: &Key,
        mods: winit::keyboard::ModifiersState,
    ) {
        // 设置窗口正等着录一个按键：这一下不进表单，而是录下来（连 Esc、Tab 也是，Esc 是放弃）
        if self.tool.as_ref().is_some_and(Tool::capturing) {
            let trigger = Trigger::from_key(key, keymap::Mods::from(mods));
            if let Some(tool) = self.tool.as_mut() {
                tool.capture_key(key, trigger);
            }
            self.request_redraw();
            return;
        }
        // 命令面板开着时再按它的快捷键是收起它（像 VS Code 里那样），不用伸手去按 Esc
        if self.tool.as_ref().is_some_and(Tool::is_palette)
            && Trigger::from_key(key, keymap::Mods::from(mods))
                .and_then(|trigger| self.keymap.get(&trigger))
                == Some(Action::Palette)
        {
            self.close_tool();
            return;
        }
        let Some(k) = form_key(key) else { return };
        let raw_mods = mods;
        let mods = form_mods(
            mods.shift_key(),
            mods.control_key(),
            mods.alt_key(),
            mods.super_key(),
            cfg!(target_os = "macos"),
        );
        // 文字框里的 Ctrl+C / X / V 走系统剪贴板的文字
        let mut clipboard = self.text_clipboard();
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        // 识别文字面板：Ctrl+C 复制、Ctrl+A 全选，当作按了对应的按钮
        if let Some(id) = tool.shortcut(k, mods) {
            self.tool_event(Event::Button(id));
            return;
        }
        // 文件列表面板：焦点在名字框里时，上下键与翻页键挪动下面的列表
        if let Some(ev) = tool.steer(k, mods) {
            self.tool_event(ev);
            return;
        }
        // Pressing `?` while an interactive tool mode is active (and not typing text)
        // toggles the bottom-left mode shortcut hint card (#84).
        if matches!(k, form::Key::Char('?'))
            && !mods.ctrl
            && !mods.alt
            && !tool.annotate_wants_ime()
            && !tool.form.wants_text()
            && tool.mode_hints().is_some()
        {
            self.toggle_mode_hints();
            return;
        }
        // Annotation contextual shortcuts (1-9 tools, Tab/F/L/R/M/C/[/], Ctrl+Z/Y/C/S/B/I/O/H,
        // and canvas text typing): consume directly or forward triggered bar events.
        if let Some(ev) = tool.annotate_canvas_event(k, mods) {
            if ev != Event::None {
                self.tool_event(ev);
            } else {
                self.request_redraw();
            }
            return;
        }
        // Forward viewer zoom/pan shortcuts while annotating (e.g. Ctrl++/-/0/1, deselected +/-).
        if tool.is_annotate() {
            let zoom_action = Trigger::from_key(key, keymap::Mods::from(raw_mods))
                .and_then(|trigger| self.keymap.get(&trigger))
                .filter(|action| {
                    matches!(
                        action,
                        Action::ZoomIn
                            | Action::ZoomOut
                            | Action::Fit
                            | Action::Actual
                            | Action::FitWidth
                            | Action::FitHeight
                            | Action::Fill
                            | Action::PanLeft
                            | Action::PanRight
                            | Action::PanUp
                            | Action::PanDown
                            | Action::PanToLeft
                            | Action::PanToRight
                            | Action::PanToTop
                            | Action::PanToBottom
                            | Action::ZoomTo(_)
                    )
                })
                .or(if mods.ctrl && !mods.alt {
                    match k {
                        form::Key::Char('+' | '=') => Some(Action::ZoomIn),
                        form::Key::Char('-' | '_') => Some(Action::ZoomOut),
                        form::Key::Char('0') => Some(Action::Fit),
                        form::Key::Char('1') => Some(Action::Actual),
                        _ => None,
                    }
                } else {
                    None
                });
            if let Some(action) = zoom_action {
                self.queued_run = Some(action);
                return;
            }
        }
        match tool.form.key_with(k, mods, &mut clipboard) {
            Ok(ev) => self.tool_event(ev),
            Err(why) => self.flash(
                tr_fmt!("无法使用剪贴板：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 输入法交来定稿的文字：画布上的文字录入开着就写进画布，否则写进面板里焦点所在的文字框。
    pub(in super::super) fn tool_text(&mut self, text: &str) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        if tool.annotate_ime_insert(text) {
            self.request_redraw();
            return;
        }
        let ev = tool.form.insert_text(text);
        self.tool_event(ev);
    }

    /// 输入法里正在编辑、还没定稿的文字（空串是编辑结束）：显示在光标处。
    pub(in super::super) fn tool_preedit(&mut self, text: &str) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        if tool.annotate_ime_preedit(text) {
            self.request_redraw();
            return;
        }
        let ev = tool.form.set_preedit(text);
        self.tool_event(ev);
    }

    /// 面板要不要输入法（焦点在文字框上，或画布上正录着标注文字），以及光标在窗口里的位置
    /// ——输入法的候选框贴着它放。
    pub(in super::super) fn tool_text_cursor(&self) -> Option<form::Rect> {
        // 画布上的文字录入：候选框跟画布光标,与面板住在哪无关
        if let Some(rect) = self
            .tool
            .as_ref()
            .and_then(|t| t.annotate_ime_caret(&self.view))
        {
            return Some(rect);
        }
        if self.tool_in_own_window() {
            return None;
        }
        self.tool.as_ref().and_then(|t| t.form.caret_rect())
    }

    /// 面板里有没有文字框拿着键盘（含画布上的标注文字录入）。
    pub(in super::super) fn tool_wants_text(&self) -> bool {
        if self.tool.as_ref().is_some_and(|t| t.annotate_wants_ime()) {
            return true;
        }
        !self.tool_in_own_window() && self.tool.as_ref().is_some_and(|t| t.form.wants_text())
    }

    /// 画布上的右键单击归不归工具：标注用它定稿活动图案、收尾折线（菜单让位）。
    pub(in super::super) fn tool_right_clicked(&mut self) -> bool {
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        if tool.annotate_right_click() {
            self.request_redraw();
            return true;
        }
        false
    }

    /// 指针归面板吗：在面板上、或面板正按着东西（拖滑块、拖标题）。
    /// 正在画面上拖动（裁剪框）时指针划过面板也还是归画面。
    fn tool_wants_pointer(&self) -> bool {
        if self.tool_in_own_window() {
            return false;
        }
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        self.tool.as_ref().is_some_and(|t| {
            !t.canvas_dragging() && (t.form.captures_mouse() || t.form.contains(x, y))
        })
    }

    pub(in super::super) fn space_held(&self) -> bool {
        self.keys_down
            .contains_code(winit::keyboard::KeyCode::Space)
            || self
                .tool_win
                .as_ref()
                .is_some_and(tool_window::ToolWindow::space_held)
    }

    /// 指针移动：在面板上就交给面板；否则更新画面上的拖动与光标。
    /// 返回真表示这次移动已处理完（不再去驱动工具栏与图像平移）。
    pub(in super::super) fn tool_pointer_moved(&mut self) -> bool {
        if self.tool.is_none() {
            return false;
        }
        if self.tool_wants_pointer() {
            self.set_cursor_icon(CursorIcon::Default);
            let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
            let (ev, next_tip) = {
                let Some(tool) = self.tool.as_mut() else {
                    return false;
                };
                let ev = tool.form.mouse_move(x, y);
                (ev, tool.form.hover_tip())
            };
            self.sync_embedded_tip(next_tip);
            self.tool_event(ev);
            return true;
        }
        self.clear_embedded_tip();
        // 指针压在编辑视图的工具栏、状态栏或右边那一列的空白处：不是对着画面，工具不必理会
        // （正在画面上拖着东西时除外：拖出画面一点也还是那一下拖动）
        if self.over_frame(self.cursor) && !self.tool.as_ref().is_some_and(Tool::canvas_dragging) {
            if let Some(tool) = self.tool.as_mut() {
                tool.form.mouse_leave();
            }
            self.set_cursor_icon(CursorIcon::Default);
            return false;
        }
        let eff = self.effective_mods();
        let (p, view, em, shift, ctrl, space) = (
            self.cursor,
            self.view,
            self.em(),
            eff.shift_key(),
            eff.control_key() || eff.super_key(),
            self.space_held(),
        );
        let alt = eff.alt_key();
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        tool.form.mouse_leave();
        tool.annotate_set_mods(alt, shift, space);
        let dragging = tool.canvas_drag_with(
            p,
            &view,
            crate::annotate::GestureMods { shift, ctrl, space },
        );
        let icon = if tool.is_annotate() && space && !dragging && !tool.annotate_wants_ime() {
            CursorIcon::Grab
        } else {
            tool.cursor(p, &view, em)
        };
        self.set_cursor_icon(icon);
        self.request_redraw();
        dragging
    }

    /// 左键按在面板上：交给面板，返回真表示已处理。
    pub(in super::super) fn tool_form_pressed(&mut self) -> bool {
        if !self.tool_wants_pointer() {
            return false;
        }
        self.clear_embedded_tip();
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        // 连着按了几下：文字框里双击选词、三击选整行
        let interval = Duration::from_millis(platform::double_click_ms());
        let clicks = self
            .panel_clicks
            .press(Instant::now(), self.cursor, interval);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        // 点之前先看清压着的是什么：文件列表里双击一行就是转到它
        let confirms = clicks >= 2 && tool.double_click_acts(tool.form.part_at(x, y));
        let ev = tool.form.mouse_down_n(x, y, clicks);
        self.tool_event(ev);
        if confirms {
            self.tool_event(Event::Button("go"));
        }
        true
    }

    /// 文字框里拖着选字、指针停在框外不动：隔一小会儿把选区往外延伸一步（指针不动就没有鼠标事件，
    /// 不靠定时器选区就停住了）。条件不成立了（松手、指针回到框里、那边没有字了）就收起定时器。
    pub(in super::super) fn tick_autoscroll(&mut self, now: Instant) {
        if !self.tool.as_ref().is_some_and(|t| t.form.autoscrolling()) {
            self.autoscroll_at = None;
            return;
        }
        let due = *self.autoscroll_at.get_or_insert(now + AUTOSCROLL_EVERY);
        if now < due {
            return;
        }
        self.autoscroll_at = Some(now + AUTOSCROLL_EVERY);
        if self.tool.as_mut().is_some_and(|t| t.form.autoscroll()) {
            self.request_redraw();
        }
    }

    /// 左键按在面板之外的画面上：在画面上交互的工具（裁剪、识别文字）接手，返回真表示已处理。
    pub(in super::super) fn tool_canvas_pressed(&mut self) -> bool {
        if self.tool.is_none() || self.over_frame(self.cursor) {
            return false;
        }
        let (p, view, em) = (self.cursor, self.view, self.em());
        // 连着按了几下：识别文字时双击选词、三击选整行
        let interval = Duration::from_millis(platform::double_click_ms());
        let clicks = self
            .canvas_clicks
            .press(Instant::now(), self.cursor, interval);
        let eff = self.effective_mods();
        let alt = eff.alt_key();
        let shift = eff.shift_key();
        let ctrl = eff.control_key() || eff.super_key();
        let space = self.space_held();
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let taken = tool.canvas_press_with(
            p,
            &view,
            em,
            clicks,
            alt,
            crate::annotate::GestureMods { shift, ctrl, space },
        );
        if taken {
            self.request_redraw();
        }
        taken
    }

    /// 左键松开：面板正按着东西或画面上正在拖动时由工具处理，返回真表示已处理。
    pub(in super::super) fn tool_released(&mut self) -> bool {
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let in_own_window = self.tool_in_own_window();
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        if !in_own_window && tool.form.captures_mouse() {
            let ev = tool.form.mouse_up(x, y);
            self.tool_event(ev);
            return true;
        }
        let ended = tool.canvas_release();
        if ended {
            self.request_redraw();
        }
        ended
    }

    /// 滚轮：在面板上就调整面板里的控件，返回真表示已处理（不再缩放图像）。
    /// 标注开着时画布上的滚轮走参数梯子（粗细/字号/块度）——标注期间缩放用按键。
    pub(in super::super) fn tool_wheel(&mut self, steps: f64) -> bool {
        // 标注开着时画布上的滚轮走参数梯子（粗细/字号/块度）；Shift+滚轮缩放选中的标注；
        // Ctrl+滚轮缩放视图。
        if !self.tool_wants_pointer() {
            let held = self.held();
            if held.ctrl || held.alt {
                return false;
            }
            let Some(tool) = self.tool.as_mut() else {
                return false;
            };
            if tool.annotate_wheel_with(steps, held.shift) {
                self.request_redraw();
                return true;
            }
            return false;
        }
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let ev = tool.form.wheel(x, y, steps);
        self.tool_event(ev);
        true
    }

    pub(in crate::app) fn tool_event(&mut self, ev: Event) {
        let eff = self.effective_mods();
        let ctrl_held = eff.control_key() || eff.super_key();
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        tool.annotate_set_export_shadow(ctrl_held);
        let size_before = tool.form.min_window();
        match tool.on_event(ev) {
            Outcome::Stay => {}
            Outcome::Close => self.close_tool(),
            Outcome::Discard => {
                if self.close_tool_in_place() {
                    self.sync_frame();
                }
            }
            Outcome::NudgeCursor(dx, dy) => {
                let nx = (self.cursor.0 + f64::from(dx)).max(0.0);
                let ny = (self.cursor.1 + f64::from(dy)).max(0.0);
                self.cursor = (nx, ny);
                if let Some(win) = &self.window {
                    let _ = win.set_cursor_position(PhysicalPosition::new(nx, ny));
                }
                self.tool_pointer_moved();
                self.request_redraw();
            }
            Outcome::Apply(op) => {
                self.close_tool();
                self.edit(op);
            }
            Outcome::PickFolder(start) => self.pick_folder(start),
            Outcome::PickImage(start) => self.pick_watermark_image(start),
            Outcome::StartConvert {
                id,
                job,
                cancel,
                prefs,
            } => {
                // 下次打开面板还是这些选项
                self.settings.state.convert = prefs;
                self.settings.save_state();
                self.start_convert(id, *job, cancel);
            }
            Outcome::Reveal(path) => platform::reveal_in_file_manager(&path),
            Outcome::SaveTo(choice) => {
                // 下次打开面板还是这些选项
                self.settings.state.export = choice.prefs.clone();
                self.settings.save_state();
                self.ask_save_destination(choice);
            }
            Outcome::Abandon => {
                self.after_save = None;
                self.close_tool();
            }
            Outcome::Rename { target, name } => self.rename_file_to(&target, &name),
            Outcome::BatchRename(moves) => self.batch_rename_to(moves),
            Outcome::BatchUndo => self.undo_batch_rename(),
            Outcome::Change(ops) => {
                // 面板自己会按写完的结果刷新；这里用不着这份结果
                let _ = self.change_settings(&ops);
            }
            Outcome::Defaults(job) => self.defaults_job(job),
            Outcome::CopyText { text, amount } => self.copy_text(&text, &amount),
            Outcome::SaveText(text) => self.ask_text_destination(text),
            Outcome::Pin(region) => self.pin_region(Some(region)),
            Outcome::CopyBitmap(bmp) => self.copy_bitmap(*bmp),
            Outcome::PinScene { clean, scene } => self.pin_annotated(*clean, *scene),
            Outcome::SaveAnnotated => {
                let op = self
                    .tool
                    .as_mut()
                    .and_then(|tool| tool.take_session_edit_with_shadow(ctrl_held));
                if self.close_tool_in_place() {
                    self.sync_frame();
                }
                if let Some(op) = op {
                    self.commit_edit_sync(op);
                }
                self.queued_run = Some(Action::Save);
            }
            Outcome::Goto(index) => {
                // 换图要先问有没有未保存的修改（要事件循环），留到这一轮事件处理完再做
                self.close_tool();
                self.queued_goto = Some(index);
            }
            Outcome::Run(action) => {
                // Commit any pending annotation edit synchronously BEFORE running follow-up
                // actions like OCR (`[A]`), otherwise `picture_for_tool()` hits `editing() == true`.
                let sync_op = self.tool.as_mut().and_then(|tool| tool.take_session_edit());
                if let Some(op) = sync_op {
                    if self.close_tool_in_place() {
                        self.sync_frame();
                    }
                    self.commit_edit_sync(op);
                } else {
                    self.close_tool();
                }
                // 记下来供下次排在前面；固定缩放档这类没有命令名可认的不记
                if Action::from_name(action.name()) == Some(action) {
                    self.settings.state.remember_command(action.name());
                    self.settings.save_state();
                }
                self.queued_run = Some(action);
            }
        }
        // 面板的大小变了（设置窗口换页、列表多出一行）：窗口要还放得下它，否则底下的按钮就被截掉了
        if self
            .tool
            .as_ref()
            .is_some_and(|t| t.form.min_window() != size_before)
        {
            self.make_room_for_tool();
        }
        // 选项变了：另存为面板要按新的选项重新量；点了“重新识别”：识别文字面板重新开工
        self.pump_estimate();
        self.pump_ocr();
        self.request_redraw();
    }

    /// 另存为面板有活要去后台量就开工（已经有一次在量就等它回来）。
    fn pump_estimate(&mut self) {
        let Some(request) = self.tool.as_mut().and_then(Tool::next_estimate) else {
            return;
        };
        let ticket = request.ticket;
        let spawned = self
            .jobs
            .spawn("pikna-estimate", move || Finished::Estimate {
                ticket,
                // 编码器出了岔子（panic）也要交回一个结果，否则面板会一直停在“正在计算”
                result: guard::run_fallible(tr("计算保存后的大小"), || request.run()),
            });
        if let Err(e) = spawned {
            // 线程都开不出来：让面板直接报告失败。结果已经记下，不会再去重试同一套选项
            self.on_estimate(ticket, Err(tr_fmt!("无法开始计算：{e}", e = e)));
        }
    }

    /// 后台量完了一次：交给面板，并按它此刻的选项看要不要再量。
    pub(in super::super) fn on_estimate(&mut self, ticket: u64, result: Result<Measured, String>) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        if tool.on_estimate(ticket, result) {
            self.pump_estimate();
            self.request_redraw();
        }
    }

    /// 弹出系统的“选择文件夹”对话框；选择在答案回来后交回面板（见 [`App::on_dialog_done`]）。
    fn pick_folder(&mut self, start: Option<PathBuf>) {
        self.ask(Purpose::Folder, Request::Folder { start });
    }

    /// 水印面板要挑一张图：弹出系统的“打开”对话框（图像文件过滤器，从当前图所在的文件夹开始）。
    fn pick_watermark_image(&mut self, start: Option<PathBuf>) {
        let images: Vec<&str> = codec::image_exts().collect();
        let filters = vec![FileFilter::new(tr("图像文件"), &images)];
        let current = start.or_else(|| {
            self.list
                .current()
                .and_then(Source::container)
                .map(Path::to_path_buf)
        });
        self.ask(Purpose::WatermarkImage, Request::Open { filters, current });
    }

    /// 挑好的水印图片在后台解码（参照载入对比参照的做法；见 [`App::on_watermark_image`]）。
    pub(in super::super) fn load_watermark_image(&mut self, path: PathBuf) {
        self.watermark_image_ticket += 1;
        let ticket = self.watermark_image_ticket;
        let src = Source::file(path.clone());
        let name = src.label();
        let job = {
            let name = name.clone();
            move || {
                // 出了岔子（panic）也要交回结果，否则面板会一直等下去
                let result = guard::run_fallible(tr("载入水印图片"), || {
                    let pic = Picture::load(&src)?;
                    let frame = pic.frames.first().map(|f| f.pyr.base().clone());
                    frame.ok_or_else(|| tr("这张图一帧也没有").to_string())
                })
                .map(|bmp| (path, name, bmp));
                Finished::WatermarkImage { ticket, result }
            }
        };
        // 只读的活：退出时不必等它
        if let Err(e) = self.jobs.spawn_detached("pikna-watermark-image", job) {
            self.on_watermark_image(ticket, Err(tr_fmt!("无法载入水印图片：{e}", e = e)));
        }
    }

    /// 水印图片解码好了：交回面板。编号对不上的（又挑了一张、面板关了）直接丢掉。
    pub(in super::super) fn on_watermark_image(
        &mut self,
        ticket: u64,
        result: Result<(PathBuf, String, Bitmap), String>,
    ) {
        if ticket != self.watermark_image_ticket {
            return;
        }
        if let Some(tool) = self.tool.as_mut() {
            tool.image_loaded(result);
            self.request_redraw();
        }
    }

    /// 在后台线程里转换，进展陆续交回主线程（见 [`App::on_convert`]）。
    fn start_convert(&mut self, id: u64, job: batch::Job, cancel: Arc<AtomicBool>) {
        let spawned = self.jobs.spawn_streaming("pikna-convert", move |out| {
            let ran = guard::run(tr("转换"), || {
                batch::execute(&job, &cancel, &|event| {
                    out.send(Finished::Convert { id, event });
                });
            });
            // 面板在等“做完了”；批量逻辑本身出了岔子（panic）也要让它收到结局
            if let Err(why) = ran {
                let event = batch::Event::Done(Err(why));
                out.send(Finished::Convert { id, event });
            }
        });
        if let Err(e) = spawned {
            // 线程都开不出来：让面板直接报告失败，别让它一直停在“正在准备”
            self.on_convert(
                id,
                batch::Event::Done(Err(tr_fmt!("无法启动转换：{e}", e = e))),
            );
        }
    }

    /// 后台转换交回一条进展。
    pub(in super::super) fn on_convert(&mut self, id: u64, event: batch::Event) {
        // 一批做完了：磁盘上多了新文件，列表重读一遍，新文件马上就能翻到
        if matches!(event, batch::Event::Done(_)) {
            self.refresh_list();
        }
        if let Some(tool) = self.tool.as_mut() {
            tool.on_convert(id, event);
        }
        self.request_redraw();
    }

    /// 后台有一批转换在做。
    pub(in super::super) fn converting(&self) -> bool {
        self.tool.as_ref().is_some_and(Tool::converting)
    }

    /// 叫停后台的转换（程序要退出时用：先叫停再退，免得退出时白等整批做完）。
    pub(in super::super) fn cancel_convert(&mut self) {
        if let Some(tool) = self.tool.as_mut() {
            tool.cancel_convert();
        }
    }
}
