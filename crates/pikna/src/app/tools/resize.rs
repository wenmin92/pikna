//! 缩放工具：输入新的宽高（可保持宽高比）、选重采样算法，按“缩放”才真正动手。

use pikna_raster::Filter;

use super::{filter_label, Outcome, Tool};
use crate::edit::{EditOp, MAX_PIXELS, MAX_SIDE};
use crate::i18n::{tr, tr_fmt};
use crate::picture::Picture;
use crate::ui::form::{Button, Event, Field, Form, Role};

// 表单里各字段的位置（第 0 行是“原图尺寸”说明，第 4 行是预设比例按钮）。
const WIDTH: usize = 1;
const HEIGHT: usize = 2;
const KEEP: usize = 3;
const FILTER: usize = 5;
const RESULT: usize = 6;

/// 预设比例按钮：（按钮编号，文字，百分比）。
const PRESETS: [(&str, &str, usize); 4] = [
    ("p25", "25%", 25),
    ("p50", "50%", 50),
    ("p75", "75%", 75),
    ("p200", "200%", 200),
];

pub(super) struct State {
    /// 原图尺寸。
    w0: usize,
    h0: usize,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let (w0, h0) = (pic.w as usize, pic.h as usize);
    let presets = PRESETS
        .iter()
        .map(|&(id, label, _)| Button::new(id, label, Role::Normal))
        .collect();
    let labels: Vec<&str> = Filter::ALL.iter().map(|f| filter_label(*f)).collect();
    let default_filter = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Lanczos)
        .unwrap_or(0);
    let mut form = Form::new(
        tr("缩放"),
        vec![
            Field::text(&tr_fmt!("原图  {w0} × {h0} 像素", w0 = w0, h0 = h0)),
            Field::number(tr("宽度"), 1, MAX_SIDE as i64, w0 as i64, "px"),
            Field::number(tr("高度"), 1, MAX_SIDE as i64, h0 as i64, "px"),
            Field::check(tr("保持宽高比"), true),
            Field::buttons(presets),
            Field::choice(tr("算法"), &labels, default_filter),
            Field::text(""),
            Field::buttons(vec![
                Button::new("ok", tr("缩放"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    let state = State { w0, h0 };
    state.refresh(&mut form);
    Tool::new(form, super::State::Resize(state))
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => return Outcome::Stay,
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                return match self.op(form) {
                    Some(op) => Outcome::Apply(op),
                    None => Outcome::Stay,
                };
            }
            Event::Button(id) => {
                if let Some(&(_, _, pct)) = PRESETS.iter().find(|&&(p, _, _)| p == id) {
                    let scaled = |v: usize| ((v * pct + 50) / 100).max(1) as i64;
                    form.set_number(WIDTH, scaled(self.w0));
                    form.set_number(HEIGHT, scaled(self.h0));
                }
            }
            Event::Changed(i) => self.follow(form, i),
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 保持宽高比时，一边变了另一边跟着变。
    fn follow(&self, form: &mut Form, changed: usize) {
        if !form.checked(KEEP) {
            return;
        }
        let scale = |v: i64, num: usize, den: usize| {
            ((v as f64) * num as f64 / den as f64).round().max(1.0) as i64
        };
        match changed {
            WIDTH | KEEP => form.set_number(HEIGHT, scale(form.number(WIDTH), self.h0, self.w0)),
            HEIGHT => form.set_number(WIDTH, scale(form.number(HEIGHT), self.w0, self.h0)),
            _ => {}
        }
    }

    /// 目前表单里的目标尺寸。
    fn target(&self, form: &Form) -> (usize, usize) {
        (form.number(WIDTH) as usize, form.number(HEIGHT) as usize)
    }

    /// 能执行的编辑：尺寸合理且与原图不同。
    fn op(&self, form: &Form) -> Option<EditOp> {
        let (w, h) = self.target(form);
        let allowed = w * h <= MAX_PIXELS && (w, h) != (self.w0, self.h0);
        allowed.then(|| EditOp::Resize {
            w,
            h,
            filter: Filter::ALL[form.selected(FILTER).min(Filter::ALL.len() - 1)],
        })
    }

    /// 刷新“结果”一行，并按能否执行启用或停用“缩放”按钮。
    fn refresh(&self, form: &mut Form) {
        let (w, h) = self.target(form);
        let (note, ok) = if w * h > MAX_PIXELS {
            (
                tr_fmt!("太大了：不能超过 {} 百万像素", MAX_PIXELS / 1_000_000),
                false,
            )
        } else if (w, h) == (self.w0, self.h0) {
            (tr("与原图尺寸相同").to_string(), false)
        } else {
            let rw = w as f64 * 100.0 / self.w0 as f64;
            let rh = h as f64 * 100.0 / self.h0 as f64;
            let pct = if (rw - rh).abs() < 0.5 {
                format!("{rw:.0}%")
            } else {
                tr_fmt!(
                    "宽 {rw}% · 高 {rh}%",
                    rw = format!("{:.0}", rw),
                    rh = format!("{:.0}", rh)
                )
            };
            (
                tr_fmt!("结果  {w} × {h} 像素（{pct}）", w = w, h = h, pct = pct),
                true,
            )
        };
        form.set_text(RESULT, &note);
        form.set_enabled("ok", ok);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture;
    use crate::ui::form::{Key, Mods};

    fn open_for(w: usize, h: usize) -> Tool {
        open(&picture::blank(w, h))
    }

    /// 按一个键，并把表单给出的事件交给工具。
    fn press(tool: &mut Tool, key: Key, shift: bool) -> Outcome {
        let ev = tool.form.key(
            key,
            Mods {
                shift,
                ..Mods::default()
            },
        );
        tool.on_event(ev)
    }

    fn type_in(tool: &mut Tool, text: &str) {
        for c in text.chars() {
            press(tool, Key::Char(c), false);
        }
    }

    fn click(tool: &mut Tool, id: &'static str) -> Outcome {
        tool.on_event(Event::Button(id))
    }

    fn result_text(tool: &Tool) -> String {
        match tool.form.field(RESULT) {
            Some(Field::Text(t)) => t.clone(),
            _ => panic!("结果行丢了"),
        }
    }

    #[test]
    fn opens_with_the_original_size_ready_to_type() {
        let tool = open_for(600, 400);
        assert_eq!(
            (tool.form.number(WIDTH), tool.form.number(HEIGHT)),
            (600, 400)
        );
        assert!(tool.form.checked(KEEP));
        assert_eq!(Filter::ALL[tool.form.selected(FILTER)], Filter::Lanczos);
        assert!(result_text(&tool).contains("相同"));
    }

    #[test]
    fn typing_a_width_updates_the_height_to_keep_the_ratio() {
        let mut tool = open_for(600, 400);
        type_in(&mut tool, "300");
        assert_eq!(
            (tool.form.number(WIDTH), tool.form.number(HEIGHT)),
            (300, 200)
        );
        // 取整：宽 301 → 高 200.67 ≈ 201
        let mut tool = open_for(600, 400);
        type_in(&mut tool, "301");
        assert_eq!(tool.form.number(HEIGHT), 201);
    }

    #[test]
    fn typing_a_height_updates_the_width_to_keep_the_ratio() {
        let mut tool = open_for(600, 400);
        press(&mut tool, Key::Tab, false);
        type_in(&mut tool, "100");
        assert_eq!(
            (tool.form.number(WIDTH), tool.form.number(HEIGHT)),
            (150, 100)
        );
    }

    #[test]
    fn without_keep_ratio_the_two_sides_are_independent() {
        let mut tool = open_for(600, 400);
        press(&mut tool, Key::Tab, false);
        press(&mut tool, Key::Tab, false);
        // 焦点在“保持宽高比”上：空格关掉它
        press(&mut tool, Key::Space, false);
        assert!(!tool.form.checked(KEEP));
        // 回到宽度改值，高度不跟
        press(&mut tool, Key::Tab, true);
        press(&mut tool, Key::Tab, true);
        type_in(&mut tool, "100");
        assert_eq!(
            (tool.form.number(WIDTH), tool.form.number(HEIGHT)),
            (100, 400)
        );
        // 重新勾上：高度立刻按当前宽度算
        press(&mut tool, Key::Tab, false);
        press(&mut tool, Key::Tab, false);
        press(&mut tool, Key::Space, false);
        assert!(tool.form.checked(KEEP));
        assert_eq!(tool.form.number(HEIGHT), 67);
    }

    #[test]
    fn presets_scale_both_sides_and_round_to_whole_pixels() {
        let mut tool = open_for(333, 111);
        click(&mut tool, "p50");
        assert_eq!(
            (tool.form.number(WIDTH), tool.form.number(HEIGHT)),
            (167, 56)
        );
        click(&mut tool, "p200");
        assert_eq!(
            (tool.form.number(WIDTH), tool.form.number(HEIGHT)),
            (666, 222)
        );
        // 很小的图缩到 25% 也不会变成 0
        let mut tiny = open_for(2, 1);
        click(&mut tiny, "p25");
        assert_eq!((tiny.form.number(WIDTH), tiny.form.number(HEIGHT)), (1, 1));
    }

    #[test]
    fn apply_produces_a_resize_with_the_chosen_filter() {
        let mut tool = open_for(600, 400);
        // 与原图同尺寸：没有可执行的编辑
        assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
        click(&mut tool, "p50");
        tool.form.set_selected(FILTER, 1);
        match click(&mut tool, "ok") {
            Outcome::Apply(EditOp::Resize { w, h, filter }) => {
                assert_eq!((w, h, filter), (300, 200, Filter::Bilinear));
            }
            _ => panic!("应当执行缩放"),
        }
    }

    #[test]
    fn enter_applies_when_possible_and_does_nothing_otherwise() {
        let mut tool = open_for(600, 400);
        assert!(matches!(press(&mut tool, Key::Enter, false), Outcome::Stay));
        type_in(&mut tool, "300");
        assert!(matches!(
            press(&mut tool, Key::Enter, false),
            Outcome::Apply(EditOp::Resize { w: 300, h: 200, .. })
        ));
    }

    #[test]
    fn cancel_and_escape_close_the_panel() {
        let mut tool = open_for(60, 40);
        assert!(matches!(click(&mut tool, "cancel"), Outcome::Close));
        assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
        assert!(matches!(
            press(&mut tool, Key::Escape, false),
            Outcome::Close
        ));
    }

    #[test]
    fn oversized_targets_are_refused() {
        let mut tool = open_for(10_000, 10_000);
        click(&mut tool, "p200");
        assert_eq!(tool.form.number(WIDTH), 20_000);
        assert!(result_text(&tool).contains("太大"));
        assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
        // 缩小之后恢复可用
        click(&mut tool, "p50");
        assert!(matches!(click(&mut tool, "ok"), Outcome::Apply(_)));
    }

    #[test]
    fn the_result_line_reports_size_and_percentage() {
        let mut tool = open_for(600, 400);
        click(&mut tool, "p25");
        let t = result_text(&tool);
        assert!(t.contains("150 × 100") && t.contains("25%"), "{t}");
        // 不等比例时分别给出宽高百分比
        tool.form.set_checked(KEEP, false);
        tool.form.set_number(HEIGHT, 200);
        tool.on_event(Event::Changed(HEIGHT));
        let t = result_text(&tool);
        assert!(t.contains("宽 25%") && t.contains("高 50%"), "{t}");
    }
}
