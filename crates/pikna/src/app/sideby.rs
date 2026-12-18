//! 并排对比：画廊里选中 2～4 格，整张图摆在一起看（见 [`crate::sideby`] 的纯计算部分）。
//!
//! 这里管不碰窗口的那层之外的事：进出对比态、把要解的图报给后台、解码结果落到格子、
//! 指针与键盘的输入、绘制。覆盖关系与画廊相同：对比态开着时盖住下面的一切
//! （画廊并不关——退出对比时选区原样还在，挑图的人接着挑）。
//!
//! 解码走平常的管线：要解的图经 `preload` 排进后台线程（一个接一个，不和界面抢 CPU），
//! 结果进图像缓存——对比态存续期间这几张是钉住的，不被淘汰。内存够不够由解码器
//! 每次解码前的检查把着（已落定的图占着内存，后来的检查自然收紧），哪张解不出来
//! 哪一格写原因，别的不耽误。

use std::sync::Arc;

use super::{App, DONE_FLASH};
use crate::i18n::tr;
use crate::loader::Done;
use crate::picture::Picture;
use crate::sideby::{panes, Sideby};
use crate::source::Source;
use crate::ui::overlay::Tone;
use crate::view::Side;
use crate::view::{Rect, View};

/// 格与格之间分界线的宽（物理像素）。
pub(super) const SEAM: f64 = 1.0;

/// 一排并放着的图：纯计算的格子状态加上每格是谁、叫什么、载没载成。
pub(super) struct SidebyApp {
    pub sideby: Sideby,
    /// 每一格的图（画廊里的顺序）；`sideby.cells` 与它是同一个顺序、同一个长度。
    pub srcs: Vec<Source>,
    /// 每一格底下写的名字（文件名，压缩包条目带条目名）。
    pub names: Vec<String>,
    /// 解码没成的格子与原因（内存不足也在内：对比态里别的图钉着内存，放了也腾不出来，
    /// 所以不像翻页那样留着重试——退出重进对比才是它的“再试一次”）。
    pub failed: Vec<Option<String>>,
    /// 上次排出来的格子（窗口坐标）：输入命中与重新钳制都用它。
    pub panes: Vec<Rect>,
}

impl App {
    /// 画廊里选中 2～4 格后进对比态；格数不对就在信息条里说一声（不该发生：菜单里灰着）。
    pub(super) fn sideby_enter(&mut self) {
        let Some(gallery) = self.gallery.as_ref() else {
            return;
        };
        let picks: Vec<usize> = gallery.marks();
        if !(2..=crate::sideby::MAX).contains(&picks.len()) {
            return;
        }
        let srcs: Vec<Source> = picks
            .iter()
            .filter_map(|&i| self.list.sources().get(i).cloned())
            .collect();
        if srcs.len() != picks.len() {
            return;
        }
        let names = srcs.iter().map(Source::label).collect::<Vec<_>>();
        let count = srcs.len();
        self.sideby = Some(SidebyApp {
            sideby: Sideby::new(count),
            srcs,
            names,
            failed: vec![None; count],
            panes: Vec::new(),
        });
        // 把要解的报给后台（`preload` 认得对比态）；第一帧 prepare 时排格子、落缓存里已有的
        self.preload();
        // 键位在界面上看不见，进来时教一遍
        self.flash(
            tr("并排对比：缩放平移联动，L 解锁，Tab 换活跃格，Esc 退出").into(),
            Tone::Normal,
            Some(DONE_FLASH),
        );
        self.request_redraw();
    }

    /// Esc 层序用：对比态开着就退出并返回真（这一下 Esc 的全部），没开是假。
    pub(super) fn sideby_exit_check(&mut self) -> bool {
        let on = self.sideby.is_some();
        if on {
            self.sideby_exit();
        }
        on
    }

    /// 适应：图整体放回格子里（锁定时所有格）。
    pub(super) fn sideby_fit(&mut self) {
        if let Some(state) = self.sideby.as_mut() {
            let panes = state.panes.clone();
            state.sideby.fit(&panes);
            self.request_redraw();
        }
    }

    /// 实际大小：锁定时所有格一起到 100%（挑锐利度就是这个用法）；解锁只有活跃格。
    pub(super) fn sideby_actual(&mut self) {
        if let Some(state) = self.sideby.as_mut() {
            let panes = state.panes.clone();
            let origin = state.sideby.active;
            state.sideby.zoom_absolute(1.0, origin, (0.5, 0.5), &panes);
            self.request_redraw();
        }
    }

    /// 退出对比态：回到画廊（它一直开着，选区原样还在）。
    pub(super) fn sideby_exit(&mut self) {
        if self.sideby.take().is_some() {
            // 预读回到平常的口径（对比的那几张不再占着队列）
            self.preload();
            self.request_redraw();
        }
    }

    /// 解码一个结果回来了：是对比态在等的图就落格（尺寸与初始视图），没成的记下原因。
    /// 在 `on_done` 把结果写进缓存之后调用。
    pub(super) fn sideby_feed(&mut self, done: &Done) {
        let Some(state) = self.sideby.as_mut() else {
            return;
        };
        let Some(i) = state.srcs.iter().position(|s| s == &done.src) else {
            return;
        };
        match &done.result {
            Ok(_) => {
                // 成功的不在这里拆图： redraw 前的 prepare 从缓存取出来（只有一份 Arc）
            }
            Err(why) => {
                state.failed[i] = Some(why.clone());
            }
        }
    }

    /// 重绘前：按窗口排出格子，把缓存里新到的图落进格子的视图。
    pub(super) fn sideby_prepare(&mut self, area: Rect) {
        let Some(state) = self.sideby.as_mut() else {
            return;
        };
        let panes = panes(area, state.srcs.len(), SEAM);
        if state.panes != panes {
            state.panes.clone_from(&panes);
            state.sideby.reclamp(&panes);
        }
        let mut redraws = false;
        for i in 0..state.srcs.len() {
            if state.sideby.cells[i].img.is_some() {
                continue;
            }
            let src = state.srcs[i].clone();
            // Unvalidated read: this runs before every redraw, and a validating read would
            // stat every cell's file every frame — one SMB timeout each with the network
            // down (#73). Freshness arrives through validations spawned by navigation.
            if let Some((slot, _)) = self.cache.unvalidated(&src) {
                match slot {
                    crate::cache::Slot::Ready(pic) => {
                        let img = pic.size();
                        let pane = state.panes[i];
                        state.sideby.arrive(i, img, pane);
                        redraws = true;
                    }
                    // 缓存里存着的失败（坏掉的、不认识的文件——内存不足不进缓存，见 `on_done`）：
                    // 不捡的话这一格永远写着“正在解码”，其实解码根本不会发生
                    crate::cache::Slot::Failed(why) => {
                        if state.failed[i].is_none() {
                            state.failed[i] = Some(why.clone());
                        }
                    }
                }
            }
        }
        let _ = redraws;
    }

    /// 对比态钉在缓存里的图（克隆：`on_done` 写缓存要 mutable 借缓存，引用的得是能活得下的）。
    pub(super) fn sideby_pinned(&self) -> Vec<Source> {
        match self.sideby.as_ref() {
            Some(state) => state.srcs.clone(),
            None => Vec::new(),
        }
    }

    /// 对比态在等的预读名单：还没解出来也没失败的格子。开着时预读就是它（不翻页，
    /// 没有“相邻的图”可预读）；没开是 `None`，预读回到平常的口径。
    pub(super) fn sideby_preload(&self) -> Option<Vec<Source>> {
        let state = self.sideby.as_ref()?;
        let missing: Vec<Source> = state
            .srcs
            .iter()
            .enumerate()
            .filter(|(i, _)| state.sideby.cells[*i].img.is_none() && state.failed[*i].is_none())
            .map(|(_, s)| s.clone())
            .collect();
        Some(missing)
    }

    /// 指针挪动：哪格在指针下哪格活跃（返回值：活跃格换了没有）。
    pub(super) fn sideby_hover(&mut self, p: (f64, f64)) -> bool {
        let Some(state) = self.sideby.as_mut() else {
            return false;
        };
        state.sideby.activate_at(p, &state.panes.clone())
    }

    /// 拖着画面平移：锁定时所有格一起动。
    pub(super) fn sideby_pan(&mut self, dx: f64, dy: f64) {
        if let Some(state) = self.sideby.as_mut() {
            let panes = state.panes.clone();
            state.sideby.pan_by(dx, dy, &panes);
            self.request_redraw();
        }
    }

    /// 滚轮或按键缩放：`steps` 正负各一档；`at` 是发起的位置（滚轮是指针处，键盘是活跃格中心）。
    pub(super) fn sideby_zoom(&mut self, steps: f64, at: Option<(f64, f64)>) {
        let Some(state) = self.sideby.as_mut() else {
            return;
        };
        let panes = state.panes.clone();
        // 发起格：指针在哪格是哪格；键盘是对着活跃格
        let origin = at
            .and_then(|p| panes.iter().position(|pane| pane.contains(p)))
            .unwrap_or(state.sideby.active);
        // 锚点折算成格内相对位置：指针在格里的相对位置；键盘是格子正中
        let rel = at.map_or((0.5, 0.5), |p| {
            let pane = panes[origin];
            (
                ((p.0 - pane.x) / pane.w).clamp(0.0, 1.0),
                ((p.1 - pane.y) / pane.h).clamp(0.0, 1.0),
            )
        });
        let factor = self.zoom_factor;
        state.sideby.zoom_steps(steps, factor, origin, rel, &panes);
        self.request_redraw();
    }

    /// 键盘平移（Alt+方向）与一口气到边（Mod+Alt+方向）。
    pub(super) fn sideby_pan_side(&mut self, side: Side, to_edge: bool) {
        if let Some(state) = self.sideby.as_mut() {
            let panes = state.panes.clone();
            if to_edge {
                state.sideby.pan_to_edge(side, &panes);
            } else {
                state.sideby.pan_toward(side, 0.5, &panes);
            }
            self.request_redraw();
        }
    }

    /// 锁定/解锁切换；重新锁定时对齐其余格到活跃格。信息条说一句现在的状态。
    pub(super) fn sideby_toggle_lock(&mut self) {
        if let Some(state) = self.sideby.as_mut() {
            let panes = state.panes.clone();
            state.sideby.toggle_lock(&panes);
            let locked = state.sideby.locked;
            // 锁没锁在格子上看不出静态的分别（动起来才知道），说一声
            let note = if locked {
                tr("联动中：缩放平移各格一起动")
            } else {
                tr("各格独立：只有活跃格动，再按 L 以它为准对齐")
            };
            self.flash(note.into(), Tone::Normal, Some(DONE_FLASH));
            self.request_redraw();
        }
    }

    /// Tab 换活跃格。
    pub(super) fn sideby_cycle(&mut self, dir: isize) {
        if let Some(state) = self.sideby.as_mut() {
            state.sideby.cycle_active(dir);
            self.request_redraw();
        }
    }

    /// 对比态的语境键：Tab 换活跃格（Shift+Tab 倒着走），L 切锁定同步。
    /// 只认不带主修饰键、不带 Alt 的——带了的（Ctrl+L、Alt+Tab 之类）让位给
    /// 快捷键表与系统。返回真表示这个键被吃掉了。
    pub(super) fn sideby_key(&mut self, key: &winit::keyboard::Key) -> bool {
        use winit::keyboard::{Key, NamedKey};
        if self.sideby.is_none() || self.mods.alt_key() {
            return false;
        }
        let (primary, shift) = self.selection_mods();
        let other_meta = if cfg!(target_os = "macos") {
            self.mods.control_key()
        } else {
            self.mods.super_key()
        };
        if primary || other_meta {
            return false;
        }
        if matches!(key, Key::Named(NamedKey::Tab)) {
            self.sideby_cycle(if shift { -1 } else { 1 });
            return true;
        }
        if let Key::Character(s) = key {
            if s.eq_ignore_ascii_case("l") {
                self.sideby_toggle_lock();
                return true;
            }
        }
        false
    }

    /// 重绘前：按整个窗口排格子、把缓存里已有的落进格，收齐这一帧要画的东西（自有的，不借 self）。
    /// 对比态没开是 `None`。
    pub(super) fn sideby_paint(&mut self) -> Option<SidebyPaint> {
        self.sideby.as_ref()?;
        let size = self.window.as_ref()?.inner_size();
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: size.width as f64,
            h: size.height as f64,
        };
        self.sideby_prepare(area);
        let pics = self.sideby_pictures();
        let state = self.sideby.as_ref()?;
        let cells = (0..state.srcs.len())
            .map(|i| SidebyCellPaint {
                pic: pics.get(i).and_then(|(_, p)| p.clone()),
                view: state.sideby.cells[i].view,
                name: state.names[i].clone(),
                failed: state.failed[i].clone(),
            })
            .collect();
        Some(SidebyPaint {
            panes: state.panes.clone(),
            cells,
            active: state.sideby.active,
        })
    }

    /// 每一格要画什么：图（缓存里有的）、名字、失败原因、视图——绘制在 `draw` 里做。
    /// 返回按格子顺序的（源，缓存里那张图）。
    pub(super) fn sideby_pictures(
        &mut self,
    ) -> Vec<(Source, Option<Arc<crate::picture::Picture>>)> {
        let Some(state) = self.sideby.as_mut() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for src in state.srcs.clone() {
            // Unvalidated read — painting happens per frame (see `sideby_prepare`, #73)
            let pic = self
                .cache
                .unvalidated(&src)
                .and_then(|(slot, _)| match slot {
                    crate::cache::Slot::Ready(pic) => Some(pic),
                    crate::cache::Slot::Failed(_) => None,
                });
            out.push((src, pic));
        }
        out
    }
}

/// 一帧要画的东西（自有数据，借画布时不沾 self）。
pub(super) struct SidebyPaint {
    pub panes: Vec<Rect>,
    pub cells: Vec<SidebyCellPaint>,
    pub active: usize,
}

/// 一格要画的东西。
pub(super) struct SidebyCellPaint {
    /// 缓存里那张图（还没解出来或没解成是 `None`）。
    pub pic: Option<Arc<Picture>>,
    pub view: View,
    pub name: String,
    pub failed: Option<String>,
}

/// 格子正在解码时写的那句话。
pub(super) fn loading_text() -> &'static str {
    crate::i18n::tr("正在解码…")
}
