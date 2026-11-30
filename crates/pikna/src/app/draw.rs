//! 绘制：画面、提示文字与各种叠加层。

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use pikna_raster::Placement;

use super::edit_view::{self, Sides};
use super::{App, Flash, Modal, Toast, ToastKind, INFO_TOAST, LOADING_HINT_DELAY, ZOOM_TOAST};
use crate::compare;
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::navigator;
use crate::ui::overlay::{self, Tone};
use crate::ui::toolbar::Action;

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

    /// 左下角信息条平时的内容；没有要显示的就是 `None`。
    fn bar_text(&self) -> Option<String> {
        if self.error.is_some() || self.pic.is_none() {
            return None;
        }
        let loading = self
            .waiting_since
            .is_some_and(|t| t.elapsed() >= LOADING_HINT_DELAY);
        if let (true, Some(w)) = (loading, &self.wanted) {
            return Some(format!("正在载入 {}…", w.label()));
        }
        // 取色开着：指针下那一点的颜色顶替平时的文件信息
        if let Some(text) = self.pick_bar() {
            return Some(text);
        }
        let info = self.show_info || self.toast.is_some_and(|t| t.kind == ToastKind::Info);
        if info {
            let src = self.shown.as_ref().or(self.list.current())?;
            let pic = self.pic.as_ref()?;
            return Some(format!(
                "{} · {}/{} · {} · {}",
                src.label(),
                self.list.position() + 1,
                self.list.len(),
                pic.info,
                self.zoom_percent()
            ));
        }
        self.toast
            .is_some_and(|t| t.kind == ToastKind::Zoom)
            .then(|| self.zoom_percent())
    }

    /// 窗口正中的说明面板：（标题，正文，强调色）。
    pub(super) fn notice_content(&self) -> Option<(String, String, u32)> {
        if let Some(Modal::Unsaved(_)) = &self.modal {
            return Some((
                "有未保存的修改".into(),
                "这张图已经被编辑，还没有保存。\n\nS 或回车：另存为…\nD：放弃修改\nEsc：取消"
                    .into(),
                overlay::ACCENT_INFO,
            ));
        }
        if let Some((title, why)) = &self.error {
            return Some((title.clone(), why.clone(), overlay::ACCENT_ERROR));
        }
        if self.pic.is_some() {
            return None;
        }
        match &self.wanted {
            Some(w) => Some(("正在载入".into(), w.label(), overlay::ACCENT_INFO)),
            None => Some((
                "pikna".into(),
                format!(
                    "把图片拖进窗口，或按 O 打开。\n指针移到窗口顶边呼出工具栏，右键打开菜单。\n{}Esc 退出",
                    self.keymap
                        .hint(Action::Help)
                        .map_or_else(String::new, |key| format!("{key} 看全部操作，"))
                ),
                overlay::ACCENT_INFO,
            )),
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
    }

    pub(super) fn redraw(&mut self) {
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
        let notice = self.notice_content();
        let look = self.toolbar_look();
        let em = self.em();
        // 对比原图：看原图或分屏时备一份原图（撤销历史里最老的一版）
        let mode = self.compare_mode();
        let before = if mode.is_comparing() {
            self.history.original().cloned()
        } else {
            None
        };
        // 面板开着也要让位：改图的面板在用这片画面，图打不开时只有错误说明
        let sheet_shown = self.tool.is_none() && self.error.is_none() && self.pic.is_some();
        // 操作一览与图无关：没有图的欢迎页、打不开的错误页上也能看
        let help_shown = self.tool.is_none();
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
        let split_x = compare::split_x(self.split, w as i32);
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
                    let shown: &Picture = self
                        .tool
                        .as_ref()
                        .and_then(|t| t.preview_picture())
                        .unwrap_or(pic);
                    let frame = frame.min(shown.frames.len() - 1);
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
        let mut canvas = Canvas::new(&mut buf, w, h);
        // 对比时画面上的标记：角上的“原图”，分屏的分界线与两边的标签
        if before.is_some() {
            edit_view::paint_marks(&mut canvas, &mut self.text, em, mode, split_x);
        }
        // 拖出来的框盖在图上
        if let Some(band) = &band {
            band.paint(&mut canvas);
        }
        // 取色：指针旁的色卡（半透明的颜色另一半是它盖在窗口底色上的样子）
        if let Some(sw) = &swatch {
            let (rgb, alpha) = (sw.pixel.solid(), sw.pixel.a);
            overlay::swatch(&mut canvas, (sw.x, sw.y), sw.side, (rgb, alpha), self.bg);
        }
        if let Some((title, body, accent)) = notice {
            overlay::notice(&mut canvas, &mut self.text, em, &title, &body, accent);
        }
        // 详细信息面板在信息条之下：它给信息条留着位置
        if let Some(view) = self.sheet.as_mut() {
            view.paint(&mut canvas, &mut self.text, em, sheet_shown);
        }
        if let Some(view) = self.help.as_mut() {
            view.paint(&mut canvas, &mut self.text, em, help_shown);
        }
        if let Some((bar, tone)) = bar {
            overlay::info_bar(&mut canvas, &mut self.text, em, &bar, tone);
        }
        if let Some(tool) = self.tool.as_mut() {
            tool.paint(&mut canvas, &mut self.text, em, &self.view);
        }
        if let Some(nav) = &nav {
            navigator::draw(&mut canvas, &nav.lay, &nav.thumb, nav.vp, em);
        }
        self.chrome.draw(&mut canvas, &mut self.text, em, look);
        // 菜单盖在最上面
        if let Some(popup) = &self.popup {
            popup.menu.draw(&mut canvas, &mut self.text, em);
        }
        // 全屏时窗口边缘就是屏幕边缘，不画边框；宽度 0 是用户不要边框
        if self.inside && !self.fullscreen && self.border_width > 0 {
            canvas.border(self.border_width, self.border);
        }
        let _ = buf.present();
        // 矢量图的视图停下来之后，再去渲清晰的一块
        self.tile_observe();
        // 面板里的文字框刚画好：输入法的开关与候选框的位置跟着它走
        self.sync_ime();
    }
}
