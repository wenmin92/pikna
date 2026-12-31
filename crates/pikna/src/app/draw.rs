//! 绘制：画面、提示文字与各种叠加层。

use std::num::NonZeroU32;
use std::ops::Range;
use std::time::{Duration, Instant};

use pikna_raster::Placement;

use super::edit_view::{self, Sides};
use super::frame;
use super::tools::Effect;
use super::{channel, App, Flash, Toast, ToastKind, INFO_TOAST, LOADING_HINT_DELAY, ZOOM_TOAST};
use crate::compare;
use crate::i18n::{capitalized, tr, tr_fmt};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::gallery::draw as draw_gallery;
use crate::ui::navigator;
use crate::ui::overlay::{self, Tone};
use crate::ui::status;
use crate::ui::strip::draw as draw_strip;
use crate::ui::theme::Theme;
use crate::ui::toolbar::Action;

/// 缓冲里 `rows` 这几行整宽的一块当画布：编辑视图里画面那一块（去掉了上面的工具栏、下面的状态栏），
/// 往上画的叠加层坐标就是相对它的；平时 `rows` 是整个窗口。
fn rows_of<'a>(buf: &'a mut [u32], w: usize, rows: &Range<usize>, theme: &'a Theme) -> Canvas<'a> {
    Canvas::with_theme(
        &mut buf[rows.start * w..rows.end * w],
        w,
        rows.end - rows.start,
        theme,
    )
}

/// 名字按格子的宽度截断（连衬底一起量）：放不下整串的逐字符砍到以省略号收尾能放下；
/// 格子窄得连一个字带省略号都放不下就不写，免得糊住半格。
fn ellipsize_chip(text: &mut crate::ui::text::Text, em: u32, s: &str, max_w: i32) -> String {
    if overlay::chip_size(text, em, s).0 <= max_w {
        return s.into();
    }
    let mut out = String::new();
    for ch in s.chars() {
        let cand = format!("{out}{ch}…");
        if overlay::chip_size(text, em, &cand).0 > max_w {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        return String::new();
    }
    format!("{out}…")
}

impl App {
    pub(super) fn zoom_percent(&self) -> String {
        format!("{}%", (self.view.zoom * 100.0).round())
    }

    /// 提示该停留多久：各处写的基准时长乘上设置里的倍数（`ui.flash_time`）。
    pub(super) fn linger(&self, base: Duration) -> Duration {
        base.mul_f64(self.flash_scale)
    }

    /// 在信息条上留一条消息；`ttl` 为 `None` 时一直留到被下一条替换。
    /// `ttl` 是基准时长，实际停留的时间按 [`App::linger`] 折算。
    pub(super) fn flash(&mut self, text: String, tone: Tone, ttl: Option<Duration>) {
        self.flash = Some(Flash {
            text,
            tone,
            until: ttl.map(|d| Instant::now() + self.linger(d)),
        });
        self.request_redraw();
    }

    /// 当前消息的到期时刻。
    pub(super) fn flash_until(&self) -> Option<Instant> {
        self.flash.as_ref().and_then(|f| f.until)
    }

    /// 左下角信息条的内容与语气：消息优先，其次是平时的文件信息。
    fn bar(&self) -> Option<(String, Tone)> {
        if let Some(f) = &self.flash {
            return Some((f.text.clone(), f.tone));
        }
        self.bar_text().map(|t| (t, Tone::Normal))
    }

    /// Snipaste-style transient top-left zoom HUD text while in annotation mode.
    fn annotate_zoom_hud(&self) -> Option<String> {
        if !self
            .tool
            .as_ref()
            .is_some_and(super::tools::Tool::is_annotate)
            || self.error.is_some()
            || self.pic.is_none()
        {
            return None;
        }
        self.toast
            .is_some_and(|t| t.kind == ToastKind::Zoom)
            .then(|| format!("{}: {}", tr("大小"), self.zoom_percent()))
    }

    /// 左下角信息条平时的内容；没有要显示的就是 `None`。
    fn bar_text(&self) -> Option<String> {
        if self.error.is_some() || self.pic.is_none() {
            return None;
        }
        if let Some(text) = self.loading_text() {
            return Some(text);
        }
        // 取色开着：指针下那一点的颜色顶替平时的文件信息
        if let Some(text) = self.pick_bar() {
            return Some(text);
        }
        let info = self.show_info || self.toast.is_some_and(|t| t.kind == ToastKind::Info);
        if info {
            return self.info_text();
        }
        // While annotating, zoom percentage shows as a top-left HUD badge so the
        // bottom-left shortcut hint card never jumps vertically.
        if self
            .tool
            .as_ref()
            .is_some_and(super::tools::Tool::is_annotate)
        {
            return None;
        }
        self.toast
            .is_some_and(|t| t.kind == ToastKind::Zoom)
            .then(|| self.zoom_percent())
    }

    /// “正在载入……”：等了一会儿还没载完才出现。
    fn loading_text(&self) -> Option<String> {
        let loading = self
            .waiting_since
            .is_some_and(|t| t.elapsed() >= LOADING_HINT_DELAY);
        match (loading, &self.wanted) {
            (true, Some(w)) => Some(tr_fmt!("正在载入 {}…", w.label())),
            _ => None,
        }
    }

    /// 这张图的信息：文件名、第几张、格式与尺寸、缩放比。
    fn info_text(&self) -> Option<String> {
        let src = self.shown.as_ref().or(self.list.current())?;
        let pic = self.pic.as_ref()?;
        Some(format!(
            "{} · {}/{} · {} · {}",
            src.label(),
            self.list.position() + 1,
            self.list.len(),
            pic.info,
            self.zoom_percent()
        ))
    }

    /// 编辑视图状态栏左边的内容与语气：刚发生的事（消息、载入中、取色）优先，其次是这张图的信息。
    /// 状态栏是常驻的，信息条那种“要看才出现”的信息在这里一直都在（缩放比随缩放实时变）。
    pub(super) fn status_left(&self) -> Option<(String, Tone)> {
        if let Some(f) = &self.flash {
            return Some((f.text.clone(), f.tone));
        }
        if self.error.is_some() || self.pic.is_none() {
            return None;
        }
        let text = self
            .loading_text()
            .or_else(|| self.pick_bar())
            .or_else(|| self.info_text())?;
        Some((text, Tone::Normal))
    }

    /// 窗口正中的说明面板：（标题，正文，强调色）。
    pub(super) fn notice_content(&self) -> Option<(String, String, u32)> {
        if let Some((title, why)) = &self.error {
            // 原因本来是接在“打不开某某：”后面的小写片段（英文里是 “not a recognized image”），这里单独成段，要大写
            return Some((title.clone(), capitalized(why), self.theme().accent_error));
        }
        if self.pic.is_some() {
            return None;
        }
        match &self.wanted {
            Some(w) => Some((tr("正在载入").into(), w.label(), self.theme().accent)),
            None => {
                // 有没有“操作一览”的按键各写一整段：别的语言的词序不同，零件拼不出来
                let body = match self.keymap.hint(Action::Help) {
                    Some(key) => tr_fmt!(
                        "把图片拖进窗口，或按 O 打开。\n指针移到窗口顶边呼出工具栏，右键打开菜单。\n{key} 看全部操作，Esc 退出",
                        key = key
                    ),
                    None => tr(
                        "把图片拖进窗口，或按 O 打开。\n指针移到窗口顶边呼出工具栏，右键打开菜单。\nEsc 退出",
                    )
                    .into(),
                };
                Some(("pikna".into(), body, self.theme().accent))
            }
        }
    }

    pub(super) fn toast(&mut self, kind: ToastKind) {
        let dur = match kind {
            ToastKind::Info => INFO_TOAST,
            ToastKind::Zoom => ZOOM_TOAST,
        };
        self.toast = Some(Toast {
            kind,
            until: Instant::now() + self.linger(dur),
        });
    }

    pub(super) fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
        self.redraw_tool_window_later();
    }

    pub(super) fn redraw(&mut self) {
        self.paint();
        // 无障碍树跟着画面走：内容变了才真的推（#35）。放在包装层而不是哪一条分支的
        // 末尾——并排对比与画廊两条分支画完就提前返回，sync 若钉在主路径末尾它们永远够不到
        self.a11y_sync();
    }

    fn paint(&mut self) {
        // 窗口里留的边（编辑视图的工具栏、状态栏、右边的面板）与窗口大小不一致了就先对齐：
        // 字号、面板的开合这些都会改变留边，不能让画面按旧的边画一帧
        self.sync_frame();
        // 缩放、换图之后图可能不再需要导航：先收掉过时的小窗
        self.nav_validate();
        // 翻页、编辑之后详细信息面板要换成新的这张图的
        self.sheet_refresh();
        // 不能再对比了（图撤销回了原样、开了面板）就退回编辑后
        self.edit_view_sync();
        // 先备好要叠加的文字与小窗（只读 self），再去借画布
        let nav = self.nav_paint();
        let band = self.band_look();
        let swatch = self.pick_swatch();
        let bar = self.bar();
        let annotate_hud = self.annotate_zoom_hud();
        let hud_y = if self.chrome.showing() && !self.edit_view {
            self.toolbar_layout().bar_h + 6
        } else {
            6
        };
        let notice = self.notice_content();
        let modal_content = self.modal_content();
        let hints_content = self.mode_hints_content();
        // 空窗口：中间是欢迎卡片（窗口小得画不下时退回上面那段只有文字的说明）
        let card = self
            .welcome_words()
            .map(|words| (words, self.welcome_live()));
        if card.is_none() {
            self.welcome.hide();
        }
        let look = self.toolbar_look();
        let em = self.em();
        let theme = *self.theme();
        // 编辑视图：窗口的几条栏（上面的工具栏、下面的状态栏、右边的参数面板）要画的东西
        let bars = self.bars();
        // 窗口里留的边（含底部的缩略图条）；缩略图条要画的格子（顺便把要的缩略图报给后台）
        let ins = self.insets();
        // 并排对比开着：它盖在整个窗口上面——画廊在它底下开着（选区原样留着），
        // 但看不见也就不画、不替它要缩略图；缩略图条与画面同理
        let sideby_row = self.sideby_paint();
        // 画廊开着：整个窗口都是它，缩略图条与画面一起不画（也就不替它们去要缩略图）
        let gallery_row = if sideby_row.is_some() {
            None
        } else {
            self.gallery_prepare()
        };
        let strip_row = if gallery_row.is_some() || sideby_row.is_some() {
            None
        } else {
            self.strip_prepare()
        };
        // 对比：不是只看这张图时备一份另一幅（定着参照就是参照图，否则是撤销历史里最老的一版），
        // 连同画面上两个标签的字
        let mode = self.compare_mode();
        let before = if mode.is_comparing() {
            self.baseline()
        } else {
            None
        };
        let (other_name, this_name) = if before.is_some() {
            self.compare_labels()
        } else {
            Default::default()
        };
        let (bg, gain) = (self.bg, self.diff_gain);
        // 只看一个通道（对比时让位：那时画面是原图或分屏）
        let shown_plane = self.channel.filter(|_| before.is_none());
        // 面板开着也要让位：改图的面板在用这片画面，图打不开时只有错误说明
        let sheet_shown = self.tool.is_none() && self.error.is_none() && self.pic.is_some();
        // 操作一览与图无关：没有图的欢迎页、打不开的错误页上也能看
        let help_shown = self.tool.is_none();
        // A form living in its own shell must not also be painted into this window.
        let embedded_tool = self.tool.is_some() && !self.tool_in_own_window();
        let cursor_pos = (self.cursor.0 as i32, self.cursor.1 as i32);
        let (Some(win), Some(surf)) = (self.window.as_ref(), self.surface.as_mut()) else {
            return;
        };
        let size = win.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surf.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = surf.buffer_mut() else {
            return;
        };
        let (w, h) = (w.get() as usize, h.get() as usize);
        // 并排对比盖住整个窗口（画廊在它底下）：只有刚发生的事（信息条）、命令面板与右键菜单还盖在它上面
        if let Some(paint) = &sideby_row {
            buf.fill(self.bg);
            // 各格的图：视图是窗口坐标，写进格子行列范围内的部分（缝留着底色）
            for (i, pane) in paint.panes.iter().enumerate() {
                let cell = &paint.cells[i];
                if let Some(pic) = &cell.pic {
                    let frame = &pic.frames[0];
                    let place = Placement {
                        ox: cell.view.ox,
                        oy: cell.view.oy,
                        zoom: cell.view.zoom,
                    };
                    let x0 = (pane.x.round() as usize).min(w);
                    let x1 = ((pane.x + pane.w).round() as usize).clamp(x0, w);
                    let y0 = (pane.y.round() as usize).min(h);
                    let y1 = ((pane.y + pane.h).round() as usize).clamp(y0, h);
                    pikna_raster::draw_clipped(
                        &mut buf,
                        w,
                        h,
                        x0..x1,
                        y0..y1,
                        &frame.pyr,
                        place,
                        self.quality,
                    );
                }
            }
            {
                let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
                for (i, pane) in paint.panes.iter().enumerate() {
                    let cell = &paint.cells[i];
                    // 还没解出来的格子：正中写一句——没解成写原因，还在解写“正在解码…”
                    if cell.pic.is_none() {
                        let msg = cell
                            .failed
                            .clone()
                            .unwrap_or_else(|| super::sideby::loading_text().into());
                        let (tw, th) = overlay::chip_size(&mut self.text, em, &msg);
                        let cx = (pane.x + pane.w / 2.0).round() as i32 - tw / 2;
                        let cy = (pane.y + pane.h / 2.0).round() as i32 - th / 2;
                        overlay::chip(&mut canvas, &mut self.text, em, cx, cy, &msg);
                    }
                    // 每格左下角写名字：图比来比去要知道谁是谁；太长的按格子宽度截断
                    let max_w = pane.w.round() as i32 - 8;
                    let name = ellipsize_chip(&mut self.text, em, &cell.name, max_w);
                    if !name.is_empty() {
                        let (_, th) = overlay::chip_size(&mut self.text, em, &name);
                        let nx = pane.x.round() as i32 + 4;
                        let ny = (pane.y + pane.h).round() as i32 - th - 4;
                        overlay::chip(&mut canvas, &mut self.text, em, nx, ny, &name);
                    }
                }
                // 活跃格一圈强调色：键盘的输入对着它，得看得见是哪格
                if let Some(pane) = paint.panes.get(paint.active) {
                    canvas.stroke_round_rect(
                        pane.x.round() as i32,
                        pane.y.round() as i32,
                        pane.w.round().max(1.0) as usize,
                        pane.h.round().max(1.0) as usize,
                        0,
                        (self.scale.round() as usize).max(1),
                        theme.accent,
                    );
                }
            }
            // 刚发生的事（命令为什么灰着、联动切没切……）压在左下角
            if let (Some((note, tone)), true) = (&bar, self.flash.is_some()) {
                let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
                overlay::info_bar(&mut canvas, &mut self.text, em, note, *tone);
            }
            let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
            if let (true, Some(tool)) = (embedded_tool, self.tool.as_mut()) {
                tool.paint_form(&mut canvas, &mut self.text, em, None);
            }
            if let Some(popup) = &self.popup {
                popup.menu.draw(&mut canvas, &mut self.text, em);
            }
            self.modal_ui
                .paint(&mut canvas, &mut self.text, em, modal_content.as_ref());
            let _ = buf.present();
            self.sync_ime();
            return;
        }
        // 画廊盖住整个窗口：只有刚发生的事（信息条）、命令面板、右键菜单与边框还盖在它上面
        if let Some(paint) = &gallery_row {
            {
                let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
                draw_gallery(
                    &mut canvas,
                    &mut self.text,
                    em,
                    &paint.lay,
                    &paint.cells,
                    &paint.footer,
                );
                // 框选中的框压在格子上面：填充用选中色（半透明的），框线用强调色
                if let Some((x, y, bw, bh)) = paint.band {
                    canvas.fill_rect(x, y, bw, bh, theme.gallery.select_bg);
                    canvas.stroke_round_rect(
                        x,
                        y,
                        bw,
                        bh,
                        0,
                        (self.scale.round() as usize).max(1),
                        theme.accent,
                    );
                }
            }
            // 刚发生的事（命令为什么灰着、换了排序、出了错……）压在底栏上面；
            // 平时的文件信息、缩放比在这里没有意义，不画
            if let (Some((note, tone)), true) = (&bar, self.flash.is_some()) {
                let above = h.saturating_sub(paint.lay.footer.max(0) as usize);
                let mut grid = rows_of(&mut buf, w, &(0..above), &theme);
                overlay::info_bar(&mut grid, &mut self.text, em, note, *tone);
            }
            let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
            if let (true, Some(tool)) = (embedded_tool, self.tool.as_mut()) {
                tool.paint_form(&mut canvas, &mut self.text, em, None);
            }
            if let Some(popup) = &self.popup {
                popup.menu.draw(&mut canvas, &mut self.text, em);
            }
            self.modal_ui
                .paint(&mut canvas, &mut self.text, em, modal_content.as_ref());
            let _ = buf.present();
            // 命令面板里的文字框刚画好：输入法的候选框跟着它走
            self.sync_ime();
            return;
        }
        // 画面那一块：平时是整个窗口，编辑视图里去掉了上面的工具栏、下面的状态栏与右边的面板，
        // 开着缩略图条时再去掉底下那一条。分屏的分界线、各种居中或靠边的叠加层都对着它（`rows` 是它占的行）
        let area = ins.area((w as f64, h as f64));
        let rows = {
            let top = (area.y.round() as usize).min(h);
            top..((area.y + area.h).round() as usize).clamp(top, h)
        };
        let area_w = area.w.round() as i32;
        let split_local = compare::split_x(self.split, area_w);
        // 画进整个窗口缓冲时的分界线横坐标
        let split_x = area.x.round() as i32 + split_local;
        buf.fill(self.bg);
        if let Some(pic) = &self.pic {
            let frame = self.frame.min(pic.frames.len() - 1);
            // 滤镜、旋转或透视校正面板开着且打开了预览：画面上显示它的效果（只算露出的那一块），而不是原图
            let live = self.tool.as_ref().and_then(|t| {
                if let Some(fx) = t.preview_fx() {
                    self.preview.render(pic, frame, self.view, (w, h), fx)
                } else if let Some(warp) = t.preview_warp() {
                    self.preview
                        .render_warp(pic, frame, self.view, (w, h), warp)
                } else {
                    t.preview_rotation().and_then(|turn| {
                        self.preview
                            .render_rotation(pic, frame, self.view, (w, h), turn)
                    })
                }
            });
            match live {
                Some((proxy, place)) => {
                    pikna_raster::draw(&mut buf, w, h, proxy, place, self.quality)
                }
                // 对比：同一个视图里看原图，或左边原图右边编辑后（矢量图的补渲瓦片不参与）
                None if before.is_some() => {
                    if let Some(before) = &before {
                        let after: &Picture = pic;
                        let sides = Sides {
                            after: (after, frame),
                            before: (before, frame),
                            bg,
                            gain,
                        };
                        edit_view::paint_compare(
                            &mut buf,
                            (w, h),
                            &sides,
                            mode,
                            split_x,
                            self.view,
                            self.quality,
                        );
                    }
                }
                None => {
                    // 另存为面板开着且打开了预览：换成压缩之后的样子（尺寸与原图相同，视图照旧）
                    let preview = self.tool.as_ref().and_then(|t| t.preview_picture());
                    let shown: &Picture = preview.unwrap_or(pic);
                    let frame = frame.min(shown.frames.len() - 1);
                    // 只看一个通道：画通道的那一块（只算露出的部分），不画原图；压缩预览优先
                    let tinted = self.channel_tinted;
                    let plane = shown_plane.filter(|_| preview.is_none());
                    let seen = plane.and_then(|plane| {
                        let effect = Effect::Plane { plane, tinted };
                        self.preview.render(pic, frame, self.view, (w, h), effect)
                    });
                    if let Some((proxy, place)) = seen {
                        pikna_raster::draw(&mut buf, w, h, proxy, place, self.quality);
                    } else {
                        let place = Placement {
                            ox: self.view.ox,
                            oy: self.view.oy,
                            zoom: self.view.zoom,
                        };
                        pikna_raster::draw(
                            &mut buf,
                            w,
                            h,
                            &shown.frames[frame].pyr,
                            place,
                            self.quality,
                        );
                        // 矢量图放大之后，按当前倍率补渲的清晰一块盖在放大的位图上；
                        // 编辑面板开着时画面是它的预览，不是这张图
                        if self.tool.is_none() && pic.vector.is_some() {
                            self.tiles.paint(&mut buf, w, h, self.view, pic.serial);
                        }
                    }
                }
            }
        }
        // 对比时画面上的标记：角上的“原图”，分屏的分界线与两边的标签；只看一个通道时角上的
        // “红色通道”之类（都对着画面那一块画）
        let tagged = shown_plane.filter(|_| self.pic.is_some());
        if before.is_some() || tagged.is_some() {
            let field = match &bars {
                Some(_) => edit_view::Field::picture(area_w),
                None => edit_view::Field::window(w as i32, em),
            };
            let mut canvas = rows_of(&mut buf, w, &rows, &theme);
            if before.is_some() {
                let marks = edit_view::Marks {
                    mode,
                    split_x: split_local,
                    field,
                    other: &other_name,
                    this: &this_name,
                    gain,
                };
                edit_view::paint_marks(&mut canvas, &mut self.text, em, &marks);
            }
            if let Some(plane) = tagged {
                let label = channel::chip(plane);
                edit_view::paint_chip(&mut canvas, &mut self.text, em, field, &label);
            }
        }
        // 跟着窗口坐标走的：拖出来的框、取色的色卡
        {
            let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
            if let Some(band) = &band {
                band.paint(&mut canvas);
            }
            // 取色：指针旁的色卡（半透明的颜色另一半是它盖在窗口底色上的样子）
            if let Some(sw) = &swatch {
                let (rgb, alpha) = (sw.pixel.solid(), sw.pixel.a);
                overlay::swatch(&mut canvas, (sw.x, sw.y), sw.side, (rgb, alpha), self.bg);
            }
        }
        // 居中或靠边的说明、面板与信息条：对着画面那一块画，编辑视图里就不会跑到工具栏或状态栏底下去
        {
            let mut canvas = rows_of(&mut buf, w, &rows, &theme);
            let carded = card.as_ref().is_some_and(|(words, live)| {
                self.welcome
                    .paint(&mut canvas, &mut self.text, em, words, *live)
            });
            // 键位预设的一问真的排出来露面了：写下“问过了”，这一次运行问不问由启动时的
            // 快照管着（app 的 preset_question），这里只管以后的运行——答没答都不再问。
            // 写不进去不打扰：下次启动还会再问（和 welcomed 一个待遇）。
            if self.settings.state.preset_prompted == Some(false) && self.welcome.preset_showing() {
                self.settings.state.preset_prompted = Some(true);
                self.settings.save_state();
            }
            if let (false, Some((title, body, accent))) = (carded, notice) {
                overlay::notice(&mut canvas, &mut self.text, em, &title, &body, accent);
            }
            // 详细信息面板在信息条之下：它给信息条留着位置
            if let Some(view) = self.sheet.as_mut() {
                view.paint(&mut canvas, &mut self.text, em, sheet_shown);
            }
            if let Some(view) = self.help.as_mut() {
                view.paint(&mut canvas, &mut self.text, em, help_shown);
            }
            // 编辑视图里信息与消息都在状态栏上（设置里关了状态栏就还是平时的信息条）
            let on_status = bars.as_ref().is_some_and(|b| b.status);
            let bar_shown = bar.is_some() && !on_status;
            if let (Some((bar, tone)), false) = (bar, on_status) {
                overlay::info_bar(&mut canvas, &mut self.text, em, &bar, tone);
            }
            let clearance = if bar_shown {
                overlay::bar_clearance(em, self.text.line_height(em))
            } else {
                0
            };
            self.hints.paint(
                &mut canvas,
                &mut self.text,
                em,
                rows.start as i32,
                clearance,
                hints_content.as_ref(),
            );
            if let Some(hud) = &annotate_hud {
                overlay::hud_badge(&mut canvas, &mut self.text, em, (6, hud_y), &[hud]);
            }
        }
        let mut canvas = Canvas::with_theme(&mut buf, w, h, &theme);
        // 工具在画面上的叠加层（裁剪框、参考线……）跟着画面的坐标走；编辑视图里栏随后盖上来
        if let Some(tool) = self.tool.as_mut() {
            tool.paint_overlay(&mut canvas, em, &self.view, cursor_pos);
        }
        // 编辑视图的几条栏：不透明地盖在画面上；参数面板在右边那一列里
        if let Some(bars) = &bars {
            frame::paint_bands(&mut canvas, bars.insets);
            if bars.status {
                let line = status::Line {
                    left: bars.left.as_ref().map_or("", |(text, _)| text.as_str()),
                    tone: bars.left.as_ref().map_or(Tone::Normal, |&(_, tone)| tone),
                    right: &bars.right,
                };
                let y = h as i32 - status::height(em);
                status::draw(&mut canvas, &mut self.text, em, (y, w as i32), &line);
            }
        }
        // 底部的缩略图条（编辑视图里在状态栏上面）
        if let Some(row) = &strip_row {
            let y = h as i32 - row.below - row.lay.height;
            draw_strip(
                &mut canvas,
                &mut self.text,
                em,
                &row.lay,
                (y, w as i32),
                &row.cells,
            );
        }
        if let (true, Some(tool)) = (embedded_tool, self.tool.as_mut()) {
            let column = bars.as_ref().and_then(|b| b.column);
            tool.paint_form(&mut canvas, &mut self.text, em, column);
            if self.embedded_tip_shown && self.popup.is_none() && self.modal.is_none() {
                if let Some((cell, label)) = &self.embedded_tip {
                    overlay::tooltip(
                        &mut canvas,
                        &mut self.text,
                        em,
                        (cell.x, cell.y, cell.w, cell.h),
                        label,
                    );
                }
            }
        }
        if let Some(nav) = &nav {
            navigator::draw(&mut canvas, &nav.lay, &nav.thumb, nav.vp, em);
        }
        let allow_bar_tip = self.popup.is_none() && self.modal.is_none();
        self.chrome.draw(
            &mut canvas,
            &mut self.text,
            em,
            look,
            &self.keymap,
            allow_bar_tip,
        );
        // 菜单盖在最上面
        if let Some(popup) = &self.popup {
            popup.menu.draw(&mut canvas, &mut self.text, em);
        }
        // Interactive modal dialog paints over everything (scrim + clickable buttons).
        self.modal_ui
            .paint(&mut canvas, &mut self.text, em, modal_content.as_ref());
        let _ = buf.present();
        // 矢量图的视图停下来之后，再去渲清晰的一块
        self.tile_observe();
        // 面板里的文字框刚画好：输入法的开关与候选框的位置跟着它走
        self.sync_ime();
    }
}
