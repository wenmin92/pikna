//! 贴图在看图窗口这一侧的事：把眼前的图（裁剪时框出的一块、剪贴板里的图）交给贴图进程，
//! 在信息条里说结果。贴图本身（窗口、鼠标与按键）见 [`crate::pin`]。
//!
//! 贴出来的图就在它此刻在窗口里的位置、一样大小，像是从窗口里“揭”出来的一层；之后可以拖到别处、缩放、调透明度。
//! 拉起贴图进程、等它的窗口出来要花一会儿（冷启动的慢机器上要好几秒），所以整件事放在后台做。

use std::process::Child;
use std::thread;

use super::tools::Tool;
use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, trn, Msg};
use crate::jobs::Finished;
use crate::pin::{self, Loaded, Pin};
use crate::platform;
use crate::ui::overlay::Tone;
use crate::view::View;

/// 图里的一块：左边、上边、宽与高（图像像素）。
pub(super) type Region = (usize, usize, usize, usize);

const PINNING: Msg = n_("正在贴图…");

impl App {
    /// 贴图：把眼前的图（动画取正在显示的这一帧）钉在屏幕最上层，位置与大小就是它此刻在窗口里的样子。
    /// 裁剪面板开着时贴它框出的这一块。
    pub(super) fn pin_picture(&mut self) {
        let region = self.tool.as_ref().and_then(Tool::crop_selection);
        self.pin_region(region);
    }

    /// 贴图里的一块；`None` 是整张。
    pub(super) fn pin_region(&mut self, region: Option<Region>) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        // 上一步编辑还在后台做：现在的画面马上要变，等它做完再贴才是用户要的
        if self.editing() {
            self.flash_busy();
            return;
        }
        if self.busy_pinning() {
            return;
        }
        let frame = self.frame.min(pic.frames.len().saturating_sub(1));
        let base = pic.frames[frame].pyr.base();
        let region = region_in(region, (base.w, base.h));
        let placed = self.placed_over(region);
        let title = self.shown_page().map(|s| s.label()).unwrap_or_default();
        let options = self.settings.config.pin_options();
        self.start_pin(options, move || {
            let base = pic.frames[frame].pyr.base();
            let (x, y, w, h) = region;
            if region == (0, 0, base.w, base.h) {
                let (bitmap, scene) = match &pic.annotation {
                    Some(anchored) if pic.frames.len() == 1 => (
                        anchored.clean_pic.frames[0].pyr.base().clone(),
                        Some(anchored.scene.clone()),
                    ),
                    _ => (base.clone(), None),
                };
                let mut one = Pin::new(bitmap, title);
                one.scene = scene;
                if let Some(placed) = placed {
                    one.zoom = Some(placed.zoom);
                    one.at = Some(placed.at);
                }
                return Ok(Loaded {
                    pins: vec![one],
                    problems: Vec::new(),
                });
            }
            let bitmap = base
                .cropped(x, y, w, h)
                .ok_or_else(|| tr("框出的范围不在图里").to_string())?;
            let mut one = Pin::new(bitmap, title);
            if let Some(placed) = placed {
                one.zoom = Some(placed.zoom);
                one.at = Some(placed.at);
            }
            Ok(Loaded {
                pins: vec![one],
                problems: Vec::new(),
            })
        });
    }

    /// Pin a clean bitmap together with its live non-destructive annotation scene.
    pub(super) fn pin_annotated(
        &mut self,
        bitmap: pikna_raster::Bitmap,
        scene: crate::annotate::AnnotationScene,
    ) {
        self.pinned_bitmap(bitmap, (!scene.is_empty()).then_some(scene));
    }

    /// Toggle hide/show of all live pins (falls back to restoring the last closed pin).
    pub(super) fn pin_toggle(&mut self) {
        if let Err(why) = pin::toggle_hide() {
            self.flash(
                tr_fmt!("无法贴图：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            );
        }
    }

    /// Restore the most recently closed pin with all its live annotations intact.
    pub(super) fn pin_restore(&mut self) {
        match pin::restore_closed() {
            Ok(true) => {}
            Ok(false) => self.flash(
                tr("没有已关闭的贴图可恢复").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            ),
            Err(why) => self.flash(
                tr_fmt!("无法恢复贴图：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    fn pinned_bitmap(
        &mut self,
        bitmap: pikna_raster::Bitmap,
        scene: Option<crate::annotate::AnnotationScene>,
    ) {
        if self.busy_pinning() {
            return;
        }
        let placed = self.placed_over((0, 0, bitmap.w, bitmap.h));
        let title = self.shown_page().map(|s| s.label()).unwrap_or_default();
        let options = self.settings.config.pin_options();
        self.start_pin(options, move || {
            let mut one = Pin::new(bitmap, title);
            one.scene = scene;
            if let Some(placed) = placed {
                one.zoom = Some(placed.zoom);
                one.at = Some(placed.at);
            }
            Ok(Loaded {
                pins: vec![one],
                problems: Vec::new(),
            })
        });
    }

    /// 贴剪贴板里的图：截图、网页上“复制图片”，或文件管理器里复制的图像文件。
    pub(super) fn pin_clipboard(&mut self) {
        if self.busy_pinning() {
            return;
        }
        let options = self.settings.config.pin_options();
        self.start_pin(options, || pin::from_clipboard(None));
    }

    /// 上一次贴图还没完就不再开新的（在信息条里说一声），返回是不是这样。
    fn busy_pinning(&mut self) -> bool {
        if self.pinning {
            self.flash(
                tr("上一次贴图还没完，请稍候").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
        }
        self.pinning
    }

    /// 在后台读好要贴的图（`load`），交给贴图进程。出了岔子（panic）也要交回结果，
    /// 否则界面会一直停在“正在贴图”。
    fn start_pin(
        &mut self,
        options: pin::Options,
        load: impl FnOnce() -> Result<Loaded, String> + Send + 'static,
    ) {
        let spawned = self.jobs.spawn("pikna-pin", move || {
            Finished::Pinned(guard::run_fallible(tr("贴图"), move || {
                launch(load()?, options)
            }))
        });
        match spawned {
            Ok(()) => {
                self.pinning = true;
                self.flash(PINNING.tr().into(), Tone::Normal, None);
            }
            Err(e) => self.flash(
                tr_fmt!("无法开始贴图：{e}", e = e),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 后台贴完了。
    pub(super) fn on_pinned(&mut self, result: Result<String, String>) {
        self.pinning = false;
        match result {
            Ok(text) => self.flash(text, Tone::Normal, Some(DONE_FLASH)),
            Err(why) => self.flash(
                tr_fmt!("无法贴图：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 图里的这一块此刻盖在屏幕的哪里、多大，换成贴图该用的位置与倍率。
    /// 窗口说不出自己在屏幕上的位置（Wayland）时是 `None`，由贴图进程放在屏幕中间。
    fn placed_over(&self, region: Region) -> Option<pin::Placed> {
        let window = self.window.as_deref()?;
        let client = window.inner_position().ok()?;
        let area = platform::work_area(window.current_monitor());
        let shown_at = screen_origin((client.x, client.y), &self.view, region);
        Some(pin::place_over(
            (region.2, region.3),
            self.view.zoom,
            shown_at,
            area,
        ))
    }
}

/// 要贴的这一块得落在 `size` 大的图里、而且不是空的；否则（没框、框到图外）取整张。
fn region_in(region: Option<Region>, size: (usize, usize)) -> Region {
    match region {
        Some((x, y, w, h))
            if w > 0 && h > 0 && x.saturating_add(w) <= size.0 && y.saturating_add(h) <= size.1 =>
        {
            (x, y, w, h)
        }
        _ => (0, 0, size.0, size.1),
    }
}

/// 图里的这一块在屏幕上（物理像素）的左上角：窗口客户区的左上角，加上图在窗口里的偏移，
/// 再加上这一块在图里的偏移（按显示的倍率算）。
fn screen_origin(client: (i32, i32), view: &View, region: Region) -> (f64, f64) {
    (
        f64::from(client.0) + view.ox + region.0 as f64 * view.zoom,
        f64::from(client.1) + view.oy + region.1 as f64 * view.zoom,
    )
}

/// 把读好的图交给贴图进程，返回给用户看的一句话。
fn launch(loaded: Loaded, options: pin::Options) -> Result<String, String> {
    if loaded.pins.is_empty() {
        return Err(loaded
            .problems
            .first()
            .cloned()
            .unwrap_or_else(|| tr("没有可贴的图").to_string()));
    }
    if let Some(child) = pin::start(&loaded.pins, options)? {
        reap(child);
    }
    Ok(summary(&loaded))
}

/// 贴图进程要比这一次贴图活得久：在后台等它结束、收尸（不然在 Unix 上它退出后会留一个僵尸进程，
/// 直到本程序退出）。线程开不出来就算了，进程照样在。
fn reap(mut child: Child) {
    let _ = thread::Builder::new()
        .name("pikna-pin-wait".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

/// 信息条里的话：贴了几张；有读不出来的再带上头一个原因。
fn summary(loaded: &Loaded) -> String {
    let said = match loaded.pins.as_slice() {
        [one] => tr_fmt!("已贴图（{}×{}）", one.bitmap.w, one.bitmap.h),
        many => trn!(many.len(), "已贴出 {count} 张", count = many.len()),
    };
    match loaded.problems.first() {
        Some(first) => tr_fmt!(
            "{said}；{loaded} 个没能贴：{first}",
            loaded = loaded.problems.len(),
            said = said,
            first = first
        ),
        None => said,
    }
}

#[cfg(test)]
mod tests;
