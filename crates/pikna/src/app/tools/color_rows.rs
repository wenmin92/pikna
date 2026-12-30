//! 另存为与批量转换两个面板共用的几行：PNG、GIF、BMP 的颜色选项（颜色数、抖动、PNG 压缩力度）。
//!
//! 同 [`super::jpeg_rows`]：它们在表单里是连着的三行，面板只需知道从第几行开始；
//! 字段怎么摆、从表单里怎么读回来、什么格式下哪一行有用，都在这里。
//!
//! 颜色数是个滑块：2、4、8……256 各占一档，最右一档是“全彩”（不限，也就是不减色）。

use super::explain::Topic;
use crate::config::ColorPrefs;
use crate::encode::{Format, PngLevel};
use crate::i18n::{tr, tr_fmt};
use crate::ui::form::{Field, Fmt, Form};

/// 这组选项占的行数。
pub(super) const ROWS: usize = 3;

// 三行在组里的位置。
const COLORS: usize = 0;
const DITHER: usize = 1;
const LEVEL: usize = 2;

/// 组里第 `row` 行说的是哪一项（说明区讲它，见 [`super::explain`]）。
pub(super) fn topic(row: usize) -> Option<Topic> {
    match row {
        COLORS => Some(Topic::Colors),
        DITHER => Some(Topic::Dither),
        LEVEL => Some(Topic::PngLevel),
        _ => None,
    }
}

/// Format color-step slider ticks (`2..=256` powers of two, `9+` = full color).
pub(crate) fn format_color_steps(v: f64) -> String {
    match v.round() as i64 {
        n @ 1..=8 => tr_fmt!("{count} 色", count = 1u32 << n),
        _ => tr("全彩").into(),
    }
}

/// 颜色数滑块的最右一档：全彩。`1..=8` 档依次是 2 的 1 到 8 次方色（见 [`format_color_steps`]）。
const FULL: u16 = 9;

/// 颜色数对应的滑块档位：不限在最右，其余取不小于它的 2 的幂那一档。
fn step_of(colors: u16) -> u16 {
    if colors < 2 {
        return FULL;
    }
    ((u32::from(colors) - 1).ilog2() as u16 + 1).clamp(1, FULL - 1)
}

/// 滑块档位对应的颜色数：最右一档是 0（不限）。
fn colors_at(step: u16) -> u16 {
    if step >= FULL {
        0
    } else {
        1 << step.max(1)
    }
}

/// 这个格式存出来一定是索引色（GIF），不管颜色数怎么选都要减色。
fn always_indexed(format: Format) -> bool {
    #[cfg(feature = "gif")]
    {
        format == Format::Gif
    }
    #[cfg(not(feature = "gif"))]
    {
        let _ = format;
        false
    }
}

/// 三个字段，按表单里的先后顺序，起点是 `prefs`（上次用的）。
pub(super) fn fields(prefs: &ColorPrefs) -> [Field; ROWS] {
    let levels = PngLevel::ALL.map(PngLevel::label);
    let level = PngLevel::ALL
        .iter()
        .position(|&l| l == prefs.png_level)
        .unwrap_or(0);
    [
        Field::slider(
            tr("颜色数"),
            1.0,
            f64::from(FULL),
            1.0,
            f64::from(step_of(prefs.colors)),
            Fmt::Custom(format_color_steps),
        ),
        Field::check(tr("抖动（让渐变更平滑）"), prefs.dither),
        Field::choice(tr("PNG 压缩"), &levels, level),
    ]
}

/// 表单里从第 `first` 行起的这三行现在的选择。
pub(super) fn read(form: &Form, first: usize) -> ColorPrefs {
    ColorPrefs {
        colors: colors_at(form.slider(first + COLORS).round() as u16),
        dither: form.checked(first + DITHER),
        png_level: PngLevel::ALL[form.selected(first + LEVEL).min(PngLevel::ALL.len() - 1)],
    }
}

/// 存成 `format` 时真正用得上的那几项；这种格式没有颜色选项就是 `None`。
/// 用不上的项归成默认值（不减色时抖动不起作用，非 PNG 没有压缩力度），
/// 于是两份选项只在用得上的地方不同才算不同——面板据此判断量出来的大小还能不能沿用。
pub(super) fn used(prefs: ColorPrefs, format: Format) -> Option<ColorPrefs> {
    format.indexed().then(|| ColorPrefs {
        dither: prefs.dither && (prefs.colors != 0 || always_indexed(format)),
        png_level: if format == Format::Png {
            prefs.png_level
        } else {
            PngLevel::default()
        },
        ..prefs
    })
}

/// 这几行没有要改的意思：颜色数不限、PNG 压缩力度也是默认的（不减色时抖动不起作用，不看它）。
/// 隐藏着的行不算：它们同要输出的格式无关，用户看不见，也就谈不上“改过”。
pub(super) fn untouched(form: &Form, first: usize) -> bool {
    let prefs = read(form, first);
    (form.is_hidden(first + COLORS) || prefs.colors == 0)
        && (form.is_hidden(first + LEVEL) || prefs.png_level == PngLevel::default())
}

/// 按可能输出的格式安排各行：同这些格式都无关的行隐藏，别占着地方。
/// 颜色数与抖动管 PNG、GIF、BMP；压缩力度只管 PNG。
/// 抖动还要看颜色数：全彩（不减色）时它不起作用，灰着（GIF 总要减色，不在此列）。
///
/// `formats` 是可能输出的格式：另存为是选定的那一种；批量转换选了“原格式”时，是这批文件各自的格式。
pub(super) fn arrange(form: &mut Form, first: usize, formats: &[Format]) {
    let reduced = read(form, first).colors != 0;
    let indexed = formats.iter().any(|f| f.indexed());
    let forced = formats.iter().copied().any(always_indexed);
    form.set_field_hidden(first + COLORS, !indexed);
    form.set_field_hidden(first + DITHER, !indexed);
    form.set_field_enabled(first + DITHER, reduced || forced);
    form.set_field_hidden(first + LEVEL, !formats.contains(&Format::Png));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form_with(prefs: &ColorPrefs, before: usize) -> Form {
        let mut list: Vec<Field> = (0..before).map(|_| Field::text("前")).collect();
        list.extend(fields(prefs));
        list.push(Field::text("后"));
        Form::new("测试", list)
    }

    /// 这一行在不在（没隐藏）。
    fn shown(first: usize, row: usize, form: &Form) -> bool {
        !form.is_hidden(first + row)
    }

    /// 这一行在、而且没灰。
    fn usable(first: usize, row: usize, form: &Form) -> bool {
        shown(first, row, form) && form.field_enabled(first + row)
    }

    #[test]
    fn the_slider_steps_are_powers_of_two_with_full_colour_on_the_right() {
        let steps: Vec<u16> = [0, 1, 2, 3, 4, 5, 16, 17, 64, 128, 255, 256, 5000]
            .iter()
            .map(|&c| step_of(c))
            .collect();
        assert_eq!(steps, vec![9, 9, 1, 2, 2, 3, 4, 5, 6, 7, 8, 8, 8]);
        let colors: Vec<u16> = (1..=9).map(colors_at).collect();
        assert_eq!(colors, vec![2, 4, 8, 16, 32, 64, 128, 256, 0]);
        // 档位与颜色数来回换，是 2 的幂的就原样回来
        for step in 1..=9 {
            assert_eq!(step_of(colors_at(step)), step);
        }
    }

    #[test]
    fn what_goes_into_the_rows_comes_back_out() {
        for colors in [0u16, 2, 4, 16, 64, 256] {
            for dither in [false, true] {
                for png_level in PngLevel::ALL {
                    let prefs = ColorPrefs {
                        colors,
                        dither,
                        png_level,
                    };
                    for before in [0, 4] {
                        let form = form_with(&prefs, before);
                        assert_eq!(read(&form, before), prefs, "{prefs:?}，前面 {before} 行");
                    }
                }
            }
        }
    }

    #[test]
    fn a_hand_written_colour_count_lands_on_the_nearest_step_above() {
        let form = form_with(
            &ColorPrefs {
                colors: 48,
                ..ColorPrefs::default()
            },
            0,
        );
        assert_eq!(read(&form, 0).colors, 64);
    }

    #[test]
    fn the_rows_are_a_colour_slider_a_dither_switch_and_a_png_choice() {
        let form = form_with(&ColorPrefs::default(), 0);
        assert!(matches!(
            form.field(COLORS),
            Some(Field::Slider(s)) if s.min == 1.0 && s.max == f64::from(FULL) && s.value == s.max
        ));
        assert!(matches!(form.field(DITHER), Some(Field::Check(c)) if !c.on));
        assert!(
            matches!(form.field(LEVEL), Some(Field::Choice(c)) if c.options.len() == PngLevel::ALL.len())
        );
        // 默认：全彩、不抖动、标准压缩
        assert_eq!(read(&form, 0), ColorPrefs::default());
    }

    #[test]
    fn the_slider_shows_the_full_colour_end_in_words() {
        let form = form_with(&ColorPrefs::default(), 0);
        let Some(Field::Slider(s)) = form.field(COLORS) else {
            panic!("不是滑块");
        };
        assert_eq!(s.fmt.format(s.value), "全彩");
        let form = form_with(
            &ColorPrefs {
                colors: 16,
                ..ColorPrefs::default()
            },
            0,
        );
        let Some(Field::Slider(s)) = form.field(COLORS) else {
            panic!("不是滑块");
        };
        assert_eq!(s.fmt.format(s.value), "16 色");
    }

    #[test]
    fn each_format_shows_only_the_rows_that_matter_to_it() {
        let mut reduced = form_with(
            &ColorPrefs {
                colors: 16,
                ..ColorPrefs::default()
            },
            2,
        );
        let mut full = form_with(&ColorPrefs::default(), 2);
        // PNG：三行都在；减了色时三行都能用，全彩时抖动不起作用（灰着）
        arrange(&mut reduced, 2, &[Format::Png]);
        assert!(
            usable(2, COLORS, &reduced)
                && usable(2, DITHER, &reduced)
                && usable(2, LEVEL, &reduced)
        );
        arrange(&mut full, 2, &[Format::Png]);
        assert!(usable(2, COLORS, &full) && usable(2, LEVEL, &full));
        assert!(shown(2, DITHER, &full) && !full.field_enabled(2 + DITHER));
        // BMP：没有压缩力度，那一行不在了
        arrange(&mut reduced, 2, &[Format::Bmp]);
        assert!(
            usable(2, COLORS, &reduced)
                && usable(2, DITHER, &reduced)
                && !shown(2, LEVEL, &reduced)
        );
        arrange(&mut full, 2, &[Format::Bmp]);
        assert!(shown(2, DITHER, &full) && !full.field_enabled(2 + DITHER));
        // JPEG：三行都同它无关，都不在
        arrange(&mut reduced, 2, &[Format::Jpeg]);
        assert!((0..ROWS).all(|row| !shown(2, row, &reduced)));
        // 旁边的行不受影响
        assert!(!reduced.is_hidden(1) && !reduced.is_hidden(2 + ROWS));
        assert!(reduced.field_enabled(1) && reduced.field_enabled(2 + ROWS));
        // 回到 PNG，三行又都在，选择没丢
        arrange(&mut reduced, 2, &[Format::Png]);
        assert!((0..ROWS).all(|row| usable(2, row, &reduced)));
        assert_eq!(read(&reduced, 2).colors, 16);
    }

    #[cfg(feature = "gif")]
    #[test]
    fn gif_always_reduces_so_dithering_matters_even_at_full_colour() {
        let mut form = form_with(&ColorPrefs::default(), 0);
        arrange(&mut form, 0, &[Format::Gif]);
        assert!(usable(0, COLORS, &form) && usable(0, DITHER, &form) && !shown(0, LEVEL, &form));
    }

    #[test]
    fn several_possible_formats_show_what_any_of_them_needs() {
        // 一批文件各自按原格式存：有 PNG 就要压缩力度，有 JPEG 不添行
        let mut full = form_with(&ColorPrefs::default(), 0);
        arrange(&mut full, 0, &[Format::Jpeg, Format::Png]);
        assert!(usable(0, COLORS, &full) && usable(0, LEVEL, &full));
        assert!(shown(0, DITHER, &full) && !full.field_enabled(DITHER));
        arrange(&mut full, 0, &[Format::Jpeg, Format::Bmp]);
        assert!(shown(0, COLORS, &full) && !shown(0, LEVEL, &full));
        // 全是 JPEG：这三行都不在
        arrange(&mut full, 0, &[Format::Jpeg]);
        assert!((0..ROWS).all(|row| !shown(0, row, &full)));
        // 什么格式都有可能时，三行都在；减了色抖动就能用
        let mut reduced = form_with(
            &ColorPrefs {
                colors: 8,
                ..ColorPrefs::default()
            },
            0,
        );
        arrange(&mut reduced, 0, Format::ALL);
        assert!((0..ROWS).all(|row| usable(0, row, &reduced)));
    }

    #[test]
    fn rows_that_are_out_of_sight_do_not_count_as_touched() {
        let touched = ColorPrefs {
            colors: 16,
            dither: true,
            png_level: PngLevel::Best,
        };
        let mut form = form_with(&touched, 0);
        arrange(&mut form, 0, &[Format::Png]);
        assert!(!untouched(&form, 0));
        // 只有 BMP 了：压缩力度那行不在，剩下的颜色数还是动过的
        arrange(&mut form, 0, &[Format::Bmp]);
        assert!(!untouched(&form, 0));
        // 只剩 JPEG：三行都不在，谈不上改过
        arrange(&mut form, 0, &[Format::Jpeg]);
        assert!(untouched(&form, 0));
        // 颜色数没动、只改了压缩力度：只有 PNG 在时才算
        let mut level_only = form_with(
            &ColorPrefs {
                png_level: PngLevel::Best,
                ..ColorPrefs::default()
            },
            0,
        );
        arrange(&mut level_only, 0, &[Format::Bmp]);
        assert!(untouched(&level_only, 0));
        arrange(&mut level_only, 0, &[Format::Png]);
        assert!(!untouched(&level_only, 0));
    }

    #[test]
    fn only_the_options_a_format_uses_count_when_comparing_two_choices() {
        let loud = ColorPrefs {
            colors: 0,
            dither: true,
            png_level: PngLevel::Best,
        };
        // JPEG 没有颜色选项
        assert_eq!(used(loud, Format::Jpeg), None);
        // PNG：全彩时抖动不起作用，压缩力度照算
        let png = used(loud, Format::Png).unwrap();
        assert!(!png.dither);
        assert_eq!(png.png_level, PngLevel::Best);
        // BMP：没有压缩力度，归成默认
        let bmp = used(loud, Format::Bmp).unwrap();
        assert_eq!(bmp.png_level, PngLevel::default());
        // 一减色，抖动就算数
        let reduced = ColorPrefs { colors: 32, ..loud };
        assert!(used(reduced, Format::Png).unwrap().dither);
        assert!(used(reduced, Format::Bmp).unwrap().dither);
        // 只改压缩力度，对 BMP 来说还是同一份
        let other_level = ColorPrefs {
            png_level: PngLevel::Fast,
            ..reduced
        };
        assert_eq!(used(reduced, Format::Bmp), used(other_level, Format::Bmp));
        assert_ne!(used(reduced, Format::Png), used(other_level, Format::Png));
    }

    #[test]
    fn colour_steps_read_as_powers_of_two_with_everything_above_as_full_colour() {
        let said: Vec<String> = (1..=9).map(|v| format_color_steps(f64::from(v))).collect();
        assert_eq!(
            said,
            [
                "2 色", "4 色", "8 色", "16 色", "32 色", "64 色", "128 色", "256 色", "全彩"
            ]
        );
        assert_eq!(format_color_steps(0.0), "全彩");
        assert_eq!(format_color_steps(40.0), "全彩");
    }

    #[test]
    fn colour_steps_read_in_english_as_bare_numbers_because_the_label_says_colors() {
        use crate::i18n::{with_lang, Lang};
        with_lang(Lang::En, || {
            let said: Vec<String> = (1..=9).map(|v| format_color_steps(f64::from(v))).collect();
            assert_eq!(
                said,
                ["2", "4", "8", "16", "32", "64", "128", "256", "Full"]
            );
            assert_eq!(format_color_steps(40.0), "Full");
        });
    }

    #[cfg(feature = "gif")]
    #[test]
    fn gif_counts_dithering_even_without_a_colour_limit() {
        let loud = ColorPrefs {
            dither: true,
            ..ColorPrefs::default()
        };
        assert!(used(loud, Format::Gif).unwrap().dither);
        assert_eq!(
            used(loud, Format::Gif).unwrap().png_level,
            PngLevel::default()
        );
    }
}
