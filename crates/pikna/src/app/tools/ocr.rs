//! 识别文字工具：把眼前这张图交给识别引擎（见 [`crate::ocr`]），在图上框出每一行字，
//! 再选出要的几行，复制或存成文本文件。
//!
//! 识别在后台做（大图要好几秒）：面板先显示“正在识别”，结果回来再换成列表。
//! 引擎与语言一开始取自设置（`ocr.*`）；面板上改的只管这一次，改不了设置本身。
//!
//! 选择的规矩：默认选中全部；点一行（图上或列表里）只选那一行；在图上拖出一个框，选中中心落在框里的行；
//! 点一下图上的空白处回到全选。复制与另存为用的就是选中的行。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::guard;
use crate::ocr::{self, langs, layout, Engine, Line, Prefs, Recognized, Rect};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form::layout::wrapped;
use crate::ui::form::{self, Button, Event, Field, Form, Item, Role};
use crate::view::View;

// 表单里各字段的位置。
const STATUS: usize = 0;
const LIST: usize = 1;
const PICKED: usize = 2;
const SINGLE: usize = 3;
const ENGINE: usize = 4;
const LANGS: usize = 5;
const NOTE: usize = 6;

/// 面板的宽度（紧凑字号的倍数），以及说明文字一行最多多宽（比面板窄一点，留出边距）。
const WIDTH_EM: f32 = 28.0;
const WRAP_EM: f32 = 24.0;
/// 列表露出几行。
const ROWS: usize = 7;
/// 语言框最多容纳的字符数。
const LANG_CHARS: usize = 200;
/// 指针走出这么多像素才算在拖框；否则松开时只算点了一下。
const CLICK_SLOP: f64 = 3.0;
/// 点一行的容差（窗口像素）：字的框很扁，差一两个像素点不中很烦人。
const HIT_SLACK: f64 = 3.0;

/// 面板底下一直放着的提示。
const NOTE_TEXT: &str = "语言写成 zh-Hans, en 这样，先写的优先\n默认的语言与引擎在“设置”里改";

/// 识别的编号：全程序唯一，上一个面板留下的迟到结果不会被下一个面板当成自己的。
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

/// 要交给后台去做的一次识别。
pub(in crate::app) struct Job {
    pub(in crate::app) ticket: u64,
    pic: Arc<Picture>,
    frame: usize,
    prefs: Prefs,
    stop: Arc<AtomicBool>,
}

impl Job {
    /// 识别（在作业线程里调用）。引擎出了岔子（panic）也交回一个失败的结果。
    pub(in crate::app) fn run(&self) -> Result<Recognized, ocr::Error> {
        let last = self.pic.frames.len().saturating_sub(1);
        let Some(frame) = self.pic.frames.get(self.frame.min(last)) else {
            return Err(ocr::Error::Failed("图里没有可识别的画面".to_string()));
        };
        guard::run("识别文字", || {
            ocr::recognize(frame.pyr.base(), &self.prefs, &self.stop)
        })
        .unwrap_or_else(|why| Err(ocr::Error::Failed(why)))
    }
}

/// 识别进行到哪一步。
enum Run {
    /// 刚开面板或点了“重新识别”：等着交给后台去做。
    Queued,
    /// 后台正在做；这是它的编号。
    Running(u64),
    /// 做完了：用的引擎与实际的语言。
    Done {
        engine: &'static str,
        language: String,
    },
    /// 没做成：原因（给人看的）。
    Failed(String),
}

/// 在图上按下左键之后的拖动。
#[derive(Clone, Copy, Debug)]
struct Drag {
    /// 按下的位置：图像坐标，和窗口坐标。
    anchor: (f64, f64),
    from: (f64, f64),
    /// 指针已经走出了几个像素：这是在拖框，不是点一下。
    live: bool,
    /// 按下时点中了一行：不拖就松开，选的就是它；没点中（空白处），不拖就松开是回到全选。
    on_line: bool,
}

pub(super) struct State {
    pic: Arc<Picture>,
    frame: usize,
    /// 这一次用的引擎、语言与 tesseract 的位置；点“重新识别”时才把面板上改的读进来。
    prefs: Prefs,
    /// 面板上“引擎”一项能选哪几个（没有系统自带引擎的系统只剩 tesseract）。
    engines: Vec<Engine>,
    run: Run,
    lines: Vec<Line>,
    /// 与 `lines` 一一对应：这一行选中了没有。
    chosen: Vec<bool>,
    drag: Option<Drag>,
    /// 正拖着的框（两个对角，图像坐标）。
    band: Option<((f64, f64), (f64, f64))>,
    /// 叫停这一次识别：面板关了、或换了一次新的就置位。
    stop: Arc<AtomicBool>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// 打开面板：马上排上一次识别（由 `App` 领去后台做，见 [`Tool::next_ocr`]）。
pub(super) fn open(pic: &Arc<Picture>, frame: usize, prefs: Prefs) -> Tool {
    let (state, form) = build(pic, frame, prefs);
    Tool::new(form, super::State::Ocr(Box::new(state)))
}

fn build(pic: &Arc<Picture>, frame: usize, prefs: Prefs) -> (State, Form) {
    let engines: Vec<Engine> = if ocr::HAS_SYSTEM {
        Engine::ALL.to_vec()
    } else {
        vec![Engine::Tesseract]
    };
    let labels: Vec<&str> = engines.iter().map(|e| e.label()).collect();
    let at = engines.iter().position(|e| *e == prefs.engine).unwrap_or(0);
    let mut form = Form::new(
        "识别文字",
        vec![
            Field::lead(""),
            Field::list_of(Vec::new(), 0, ROWS)
                .with_full_height()
                .with_repeat_clicks(),
            Field::text(""),
            Field::check("并成一段，不保留换行", false),
            Field::choice("引擎", &labels, at),
            Field::input("语言", &prefs.languages.join(", "), LANG_CHARS).with_hint("按系统的语言"),
            Field::text(NOTE_TEXT),
            Field::buttons(vec![
                Button::new("copy", "复制", Role::Primary),
                Button::new("save", "另存为…", Role::Normal),
                Button::new("again", "重新识别", Role::Normal),
                Button::new("cancel", "关闭", Role::Cancel),
            ]),
        ],
    );
    form.set_compact(true);
    form.set_width(WIDTH_EM);
    let state = State {
        pic: pic.clone(),
        frame,
        prefs,
        engines,
        run: Run::Queued,
        lines: Vec::new(),
        chosen: Vec::new(),
        drag: None,
        band: None,
        stop: Arc::new(AtomicBool::new(false)),
    };
    state.refresh(&mut form);
    (state, form)
}

/// 行的框在窗口里的矩形 `(x0, y0, x1, y1)`。
fn screen_rect(rect: Rect, v: &View) -> (f64, f64, f64, f64) {
    (
        v.ox + f64::from(rect.x) * v.zoom,
        v.oy + f64::from(rect.y) * v.zoom,
        v.ox + f64::from(rect.x.saturating_add(rect.w)) * v.zoom,
        v.oy + f64::from(rect.y.saturating_add(rect.h)) * v.zoom,
    )
}

/// 图像坐标 `at` 落在哪一行的框里（框向四周放宽 `slack` 个像素）；几行叠在一起时取面积最小的。
fn line_at(lines: &[Line], at: (f64, f64), slack: f64) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            let r = line.rect;
            at.0 >= f64::from(r.x) - slack
                && at.0 <= f64::from(r.x.saturating_add(r.w)) + slack
                && at.1 >= f64::from(r.y) - slack
                && at.1 <= f64::from(r.y.saturating_add(r.h)) + slack
        })
        .min_by_key(|(_, line)| i64::from(line.rect.w) * i64::from(line.rect.h))
        .map(|(i, _)| i)
}

/// 中心点落在 `a`、`b` 两点围出的矩形里的行。
fn lines_in(lines: &[Line], a: (f64, f64), b: (f64, f64)) -> Vec<bool> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    lines
        .iter()
        .map(|line| {
            let (cx, cy) = line.rect.centre();
            (x0..=x1).contains(&f64::from(cx)) && (y0..=y1).contains(&f64::from(cy))
        })
        .collect()
}

impl State {
    /// 排着一次识别的话领走（并记下它在跑）；没有就是 `None`。
    fn next_job(&mut self) -> Option<Job> {
        if !matches!(self.run, Run::Queued) {
            return None;
        }
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        self.run = Run::Running(ticket);
        Some(Job {
            ticket,
            pic: self.pic.clone(),
            frame: self.frame,
            prefs: self.prefs.clone(),
            stop: self.stop.clone(),
        })
    }

    /// 后台识别完了。不是在等的那一次（点过“重新识别”）就不理，返回 `false`。
    fn on_result(
        &mut self,
        form: &mut Form,
        ticket: u64,
        result: Result<Recognized, ocr::Error>,
    ) -> bool {
        if !matches!(self.run, Run::Running(running) if running == ticket) {
            return false;
        }
        match result {
            Ok(done) => {
                self.chosen = vec![true; done.lines.len()];
                self.lines = done.lines;
                self.run = Run::Done {
                    engine: done.engine,
                    language: done.language,
                };
            }
            Err(why) => self.run = Run::Failed(why.to_string()),
        }
        self.refresh(form);
        true
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None => {}
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("copy") => return self.copy(form),
            Event::Button("save") => return self.save(form),
            Event::Button("again") => self.again(form),
            // Ctrl+A（见 `Tool::shortcut`）
            Event::Button("all") => {
                self.chosen = vec![true; self.lines.len()];
                self.refresh(form);
            }
            Event::Button(_) => {}
            // 列表里点了一行：只选它
            Event::Changed(LIST) => {
                self.choose_only(form.selected(LIST));
                self.refresh(form);
            }
            Event::Changed(_) => self.refresh(form),
        }
        Outcome::Stay
    }

    fn all_chosen(&self) -> bool {
        self.chosen.iter().all(|&on| on)
    }

    fn chosen_count(&self) -> usize {
        self.chosen.iter().filter(|&&on| on).count()
    }

    fn choose_only(&mut self, i: usize) {
        self.chosen = vec![false; self.lines.len()];
        if let Some(slot) = self.chosen.get_mut(i) {
            *slot = true;
        }
    }

    /// 选中的行连成的文字（按“并成一段”的勾选决定要不要保留换行）。
    fn picked_text(&self, form: &Form) -> String {
        let texts: Vec<&str> = self
            .lines
            .iter()
            .zip(&self.chosen)
            .filter(|(_, &on)| on)
            .map(|(line, _)| line.text.as_str())
            .collect();
        layout::join(&texts, form.checked(SINGLE))
    }

    fn copy(&self, form: &Form) -> Outcome {
        let text = self.picked_text(form);
        if text.is_empty() {
            return Outcome::Stay;
        }
        Outcome::CopyText {
            text,
            lines: self.chosen_count(),
        }
    }

    fn save(&self, form: &Form) -> Outcome {
        let text = self.picked_text(form);
        if text.is_empty() {
            return Outcome::Stay;
        }
        Outcome::SaveText(text)
    }

    /// 按面板上现在的引擎与语言重新识别：语言写得不对就在底下提示，不动手。
    fn again(&mut self, form: &mut Form) {
        let languages = match langs::parse_list(form.input(LANGS)) {
            Ok(list) => list,
            Err(why) => {
                form.set_text(NOTE, &wrapped(&why, WRAP_EM));
                form.relayout();
                return;
            }
        };
        let at = form
            .selected(ENGINE)
            .min(self.engines.len().saturating_sub(1));
        if let Some(engine) = self.engines.get(at) {
            self.prefs.engine = *engine;
        }
        self.prefs.languages = languages;
        // 上一次还在跑的话叫停它（跑着的时候按钮是停用的，这是以防万一）
        self.stop.store(true, Ordering::SeqCst);
        self.stop = Arc::new(AtomicBool::new(false));
        self.lines.clear();
        self.chosen.clear();
        self.drag = None;
        self.band = None;
        self.run = Run::Queued;
        self.refresh(form);
    }

    /// 面板最上面的几行：进展、结果、用的引擎与语言，或失败的原因。
    fn status(&self) -> String {
        match &self.run {
            Run::Queued | Run::Running(_) => "正在识别文字…\n稍等，大图要好几秒".to_string(),
            Run::Done { engine, language } => {
                let who = wrapped(&format!("{engine} · {language}"), WRAP_EM);
                if self.lines.is_empty() {
                    format!("没有识别出文字\n{who}\n换一种语言或引擎再试试")
                } else {
                    format!("识别出 {} 行文字\n{who}", self.lines.len())
                }
            }
            Run::Failed(why) => format!("没能识别文字\n{}", wrapped(why, WRAP_EM)),
        }
    }

    /// 选中了几行，以及复制、另存为用的是哪些。
    fn picked_note(&self) -> String {
        let (n, k) = (self.lines.len(), self.chosen_count());
        let text = match (n, k) {
            (0, _) => return String::new(),
            (_, 0) => "没有选中任何一行：点一下图上的空白处回到全选".to_string(),
            _ if k == n => format!("已选全部 {n} 行：复制与另存为用全部"),
            _ => format!("已选 {k} 行（共 {n} 行）：复制与另存为只用所选的"),
        };
        wrapped(&text, WRAP_EM)
    }

    /// 列表的各行：没选全的时候，选中的行右边写“已选”。
    fn items(&self) -> Vec<Item> {
        let partial = !self.all_chosen();
        self.lines
            .iter()
            .zip(&self.chosen)
            .map(|(line, &on)| Item::new(&line.text, if partial && on { "已选" } else { "" }))
            .collect()
    }

    /// 按现在的状态刷新面板上的文字、列表与按钮。
    fn refresh(&self, form: &mut Form) {
        form.set_text(STATUS, &self.status());
        form.set_text(PICKED, &self.picked_note());
        form.set_text(NOTE, NOTE_TEXT);
        let usable = matches!(self.run, Run::Done { .. }) && self.chosen_count() > 0;
        form.set_enabled("copy", usable);
        form.set_enabled("save", usable);
        form.set_enabled("again", !matches!(self.run, Run::Queued | Run::Running(_)));
        form.set_field_enabled(LIST, !self.lines.is_empty());
        // 换列表的内容时顺带重排：上面几段文字的行数变了，各行的高度也跟着变
        form.set_items(LIST, self.items());
    }

    // ───────────── 画面上的鼠标 ─────────────

    /// 在画面上按下左键：点中一行就选它，并开始拖框。没有识别出东西时不接手（图像照常拖动）。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        if self.lines.is_empty() {
            return false;
        }
        let at = view.to_image(p);
        let hit = line_at(&self.lines, at, HIT_SLACK / view.zoom);
        if let Some(i) = hit {
            self.choose_only(i);
            form.set_selected(LIST, i);
            self.refresh(form);
        }
        self.drag = Some(Drag {
            anchor: at,
            from: p,
            live: false,
            on_line: hit.is_some(),
        });
        true
    }

    /// 拖动中：框住的行就是选中的行。返回是否正在拖。
    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        let Some(mut drag) = self.drag else {
            return false;
        };
        if !drag.live && (p.0 - drag.from.0).hypot(p.1 - drag.from.1) > CLICK_SLOP {
            drag.live = true;
            self.drag = Some(drag);
        }
        if drag.live {
            let at = view.to_image(p);
            self.band = Some((drag.anchor, at));
            let chosen = lines_in(&self.lines, drag.anchor, at);
            if chosen != self.chosen {
                self.chosen = chosen;
                if let Some(first) = self.chosen.iter().position(|&on| on) {
                    form.set_selected(LIST, first);
                }
                self.refresh(form);
            }
        }
        true
    }

    /// 松开左键。没拖动、按下时也没点中行（点了一下空白处）就回到全选。返回之前是否真有按着。
    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        self.band = None;
        if !drag.live && !drag.on_line {
            self.chosen = vec![true; self.lines.len()];
            self.refresh(form);
        }
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// 指针在窗口 `p` 处该显示的光标：压着一行是文字的光标，别处是十字。
    pub(super) fn cursor(&self, p: (f64, f64), view: &View) -> CursorIcon {
        if self.lines.is_empty() {
            return CursorIcon::Default;
        }
        let over = line_at(&self.lines, view.to_image(p), HIT_SLACK / view.zoom).is_some();
        if over && !self.drag.is_some_and(|d| d.live) {
            CursorIcon::Text
        } else {
            CursorIcon::Crosshair
        }
    }

    // ───────────── 绘制 ─────────────

    /// 在图上画每一行的框：全选时一样深；挑了几行之后，选中的深、没选的浅。拖着的框另画。
    pub(super) fn paint(&self, c: &mut Canvas, view: &View) {
        const ACCENT: u32 = 0x008A_B4F8;
        let all = self.all_chosen();
        for (line, &on) in self.lines.iter().zip(&self.chosen) {
            let (fill, edge): (u32, u32) = match (all, on) {
                (true, _) => (0x2E, 0xCC),
                (false, true) => (0x66, 0xFF),
                (false, false) => (0x10, 0x66),
            };
            let rect = screen_rect(line.rect, view);
            outlined(c, rect, (fill << 24) | ACCENT, (edge << 24) | ACCENT);
        }
        if let Some((a, b)) = self.band {
            let rect = (
                view.ox + a.0.min(b.0) * view.zoom,
                view.oy + a.1.min(b.1) * view.zoom,
                view.ox + a.0.max(b.0) * view.zoom,
                view.oy + a.1.max(b.1) * view.zoom,
            );
            outlined(c, rect, 0x22FF_FFFF, 0xFFFF_FFFF);
        }
    }
}

/// 画一个框：里面蒙一层 `fill`，边是一圈 `edge`，外面再衬一圈暗边（亮底的图上也看得见）。
fn outlined(c: &mut Canvas, rect: (f64, f64, f64, f64), fill: u32, edge: u32) {
    const SHADOW: u32 = 0x6600_0000;
    let px = |v: f64| v.round() as i32;
    let (l, t) = (px(rect.0), px(rect.1));
    let (r, b) = (
        px(rect.2).max(l.saturating_add(1)),
        px(rect.3).max(t.saturating_add(1)),
    );
    solid(c, l, t, r, b, fill);
    ring(
        c,
        l.saturating_sub(1),
        t.saturating_sub(1),
        r.saturating_add(1),
        b.saturating_add(1),
        SHADOW,
    );
    ring(c, l, t, r, b, edge);
}

fn solid(c: &mut Canvas, l: i32, t: i32, r: i32, b: i32, color: u32) {
    if r > l && b > t {
        let (w, h) = (i64::from(r) - i64::from(l), i64::from(b) - i64::from(t));
        c.fill_rect(l, t, w as usize, h as usize, color);
    }
}

/// 一像素宽的框线：四条边互不重叠，半透明的颜色不会在角上叠深。
fn ring(c: &mut Canvas, l: i32, t: i32, r: i32, b: i32, color: u32) {
    if i64::from(b) - i64::from(t) <= 1 {
        solid(c, l, t, r, b, color);
        return;
    }
    let (t1, b1) = (t.saturating_add(1), b.saturating_sub(1));
    solid(c, l, t, r, t1, color);
    solid(c, l, b1, r, b, color);
    solid(c, l, t1, l.saturating_add(1), b1, color);
    solid(c, r.saturating_sub(1), t1, r, b1, color);
}

impl Tool {
    /// 识别文字面板有排着的识别就领出来（见 [`State::next_job`]）。
    pub(in crate::app) fn next_ocr(&mut self) -> Option<Job> {
        match &mut self.state {
            super::State::Ocr(s) => s.next_job(),
            _ => None,
        }
    }

    /// 后台识别完了；不是这个面板在等的就不理，返回 `false`。
    pub(in crate::app) fn on_ocr(
        &mut self,
        ticket: u64,
        result: Result<Recognized, ocr::Error>,
    ) -> bool {
        match &mut self.state {
            super::State::Ocr(s) => s.on_result(&mut self.form, ticket, result),
            _ => false,
        }
    }

    /// 面板自己的快捷键：识别文字面板里 Ctrl+C 复制所选的文字、Ctrl+A 全选。
    /// 返回要当作按下的按钮的编号。焦点在文字框里时它们归文字框（复制、全选框里的字）。
    pub(super) fn shortcut(&self, key: form::Key, mods: form::Mods) -> Option<&'static str> {
        let on_ocr = matches!(self.state, super::State::Ocr(_));
        if !on_ocr || !mods.ctrl || mods.alt || mods.shift || self.form.wants_text() {
            return None;
        }
        match key {
            form::Key::Char(c) if c.eq_ignore_ascii_case(&'c') => Some("copy"),
            form::Key::Char(c) if c.eq_ignore_ascii_case(&'a') => Some("all"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
