//! 另存为与批量转换两个面板共用的几行：质量以外的 JPEG 选项（大小上限、色度采样、渐进式）。
//!
//! 它们在表单里是连着的三行，面板只需知道从第几行开始。字段怎么摆、从表单里怎么读回来、
//! 什么时候停用，都在这里，两个面板才不会各写各的、慢慢走样。

use super::explain::Topic;
use crate::config::JpegPrefs;
use crate::encode::Sampling;
use crate::i18n::tr;
use crate::ui::form::{Field, Form};

/// 这组选项占的行数。
pub(super) const ROWS: usize = 3;

// 三行在组里的位置。
const LIMIT: usize = 0;
const SAMPLING: usize = 1;
const PROGRESSIVE: usize = 2;

/// 组里第 `row` 行说的是哪一项（说明区讲它，见 [`super::explain`]）。
pub(super) fn topic(row: usize) -> Option<Topic> {
    match row {
        LIMIT => Some(Topic::SizeCap),
        SAMPLING => Some(Topic::Sampling),
        PROGRESSIVE => Some(Topic::Progressive),
        _ => None,
    }
}

/// 三个字段，按表单里的先后顺序，起点是 `prefs`（上次用的）。
pub(super) fn fields(prefs: &JpegPrefs) -> [Field; ROWS] {
    let names = Sampling::ALL.map(Sampling::label);
    let selected = Sampling::ALL
        .iter()
        .position(|&s| s == prefs.sampling)
        .unwrap_or(0);
    [
        Field::number(
            tr("大小上限"),
            0,
            i64::from(JpegPrefs::MAX_KB),
            i64::from(prefs.max_kb),
            "KB",
        )
        .with_zero(tr("不限")),
        Field::choice(tr("色度采样"), &names, selected),
        Field::check(tr("渐进式（先模糊后清晰）"), prefs.progressive),
    ]
}

/// 表单里从第 `first` 行起的这三行现在的选择。
pub(super) fn read(form: &Form, first: usize) -> JpegPrefs {
    JpegPrefs {
        sampling: Sampling::ALL[form.selected(first + SAMPLING).min(Sampling::ALL.len() - 1)],
        progressive: form.checked(first + PROGRESSIVE),
        max_kb: u32::try_from(
            form.number(first + LIMIT)
                .clamp(0, i64::from(JpegPrefs::MAX_KB)),
        )
        .unwrap_or(0),
    }
}

/// 三行一起启用或停用（存成 JPEG，但不重新压缩——无损保存——时用不上）。
pub(super) fn enable(form: &mut Form, first: usize, on: bool) {
    for row in first..first + ROWS {
        form.set_field_enabled(row, on);
    }
}

/// 三行一起显示或隐藏：输出不是 JPEG 时它们同选的格式无关，不占地方。
pub(super) fn show(form: &mut Form, first: usize, shown: bool) {
    for row in first..first + ROWS {
        form.set_field_hidden(row, !shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form_with(prefs: &JpegPrefs, before: usize) -> Form {
        let mut list: Vec<Field> = (0..before).map(|_| Field::text("前")).collect();
        list.extend(fields(prefs));
        list.push(Field::text("后"));
        Form::new("测试", list)
    }

    #[test]
    fn what_goes_into_the_rows_comes_back_out() {
        for sampling in Sampling::ALL {
            for (progressive, max_kb) in [(false, 0), (true, 200), (false, JpegPrefs::MAX_KB)] {
                let prefs = JpegPrefs {
                    sampling,
                    progressive,
                    max_kb,
                };
                for before in [0, 3] {
                    let form = form_with(&prefs, before);
                    assert_eq!(read(&form, before), prefs, "{prefs:?}，前面 {before} 行");
                }
            }
        }
    }

    #[test]
    fn the_rows_are_a_limit_a_sampling_choice_and_a_progressive_switch() {
        let form = form_with(&JpegPrefs::default(), 0);
        assert!(
            matches!(form.field(LIMIT), Some(Field::Number(n)) if n.zero == "不限" && n.min == 0)
        );
        assert!(
            matches!(form.field(SAMPLING), Some(Field::Choice(c)) if c.options.len() == Sampling::ALL.len())
        );
        assert!(matches!(form.field(PROGRESSIVE), Some(Field::Check(_))));
        // 默认是“自动”、关着、不限
        assert_eq!(read(&form, 0), JpegPrefs::default());
    }

    #[test]
    fn the_rows_are_enabled_and_disabled_together_and_leave_the_neighbours_alone() {
        let mut form = form_with(&JpegPrefs::default(), 2);
        enable(&mut form, 2, false);
        for row in 2..2 + ROWS {
            assert!(!form.field_enabled(row), "第 {row} 行");
        }
        assert!(form.field_enabled(1) && form.field_enabled(2 + ROWS));
        enable(&mut form, 2, true);
        assert!((2..2 + ROWS).all(|row| form.field_enabled(row)));
    }

    #[test]
    fn the_rows_are_shown_and_hidden_together_and_leave_the_neighbours_alone() {
        let mut form = form_with(&JpegPrefs::default(), 2);
        show(&mut form, 2, false);
        for row in 2..2 + ROWS {
            assert!(form.is_hidden(row), "第 {row} 行");
        }
        assert!(!form.is_hidden(1) && !form.is_hidden(2 + ROWS));
        // 藏起来的行里的选择照旧留着
        form.set_selected(2 + SAMPLING, 2);
        assert_eq!(read(&form, 2).sampling, Sampling::Half);
        show(&mut form, 2, true);
        assert!((2..2 + ROWS).all(|row| !form.is_hidden(row)));
    }

    #[test]
    fn a_limit_typed_in_the_form_is_read_back() {
        let mut form = form_with(&JpegPrefs::default(), 0);
        form.set_number(LIMIT, 350);
        form.set_selected(SAMPLING, 3);
        form.set_checked(PROGRESSIVE, true);
        assert_eq!(
            read(&form, 0),
            JpegPrefs {
                sampling: Sampling::Quarter,
                progressive: true,
                max_kb: 350
            }
        );
    }
}
