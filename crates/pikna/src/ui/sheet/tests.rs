use super::*;
use crate::sheet::{Group, Row, Tally};
use crate::ui::text::{ellipsize_middle, wrap_lines};
use pikna_raster::Stats;

/// 西文 10 像素、全角字符 20 像素、行高 20 像素：不依赖系统字体。
struct Mono;

fn adv(c: char) -> i32 {
    if c.is_ascii() || c == '…' {
        10
    } else {
        20
    }
}

impl Measure for Mono {
    fn line_height(&mut self) -> i32 {
        20
    }

    fn width(&mut self, s: &str) -> i32 {
        s.chars().map(adv).sum()
    }

    fn wrap(&mut self, s: &str, max_w: i32) -> Vec<String> {
        wrap_lines(s, max_w, &mut |s: &str| s.chars().map(adv).sum())
    }

    fn ellipsize(&mut self, s: &str, max_w: i32) -> String {
        ellipsize_middle(s, max_w, &mut |s: &str| s.chars().map(adv).sum())
    }
}

const EM: u32 = 14;
/// em = 14 时的各个尺寸（像素）：窗口边距、面板内边距、半行空隙、信息条占的高度。
const MARGIN: i32 = 11;
const PAD: i32 = 13;
const GAP: i32 = 10;
const CLEARANCE: i32 = 40;

fn sheet(groups: &[(&'static str, &[(&str, &str)])]) -> Sheet {
    Sheet {
        groups: groups
            .iter()
            .map(|&(title, rows)| Group {
                title,
                plot: None,
                rows: rows
                    .iter()
                    .map(|&(label, value)| Row {
                        label: label.into(),
                        value: value.into(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn short() -> Sheet {
    sheet(&[
        ("文件", &[("名称", "a.jpg"), ("大小", "1 MB")]),
        ("拍摄", &[("光圈", "f/2")]),
    ])
}

/// 很多行：一定装不进矮窗口。
fn tall(rows: usize) -> Sheet {
    let owned: Vec<(String, String)> = (0..rows)
        .map(|i| (format!("项{i}"), format!("值{i}")))
        .collect();
    Sheet {
        groups: vec![Group {
            title: "很多",
            plot: None,
            rows: owned
                .into_iter()
                .map(|(label, value)| Row { label, value })
                .collect(),
        }],
    }
}

fn arranged(sheet: &Sheet, win: (i32, i32)) -> Layout {
    arrange(&mut Mono, EM, sheet, win).expect("窗口够大")
}

fn kinds(lay: &Layout) -> String {
    lay.lines()
        .iter()
        .map(|l| match l {
            Line::Gap => '_',
            Line::Heading(_) => 'H',
            Line::First { .. } => 'F',
            Line::More(_) => 'm',
            Line::Plot => 'P',
        })
        .collect()
}

/// 带一幅直方图的清单：一组“颜色”，直方图在标题下面、各行上面。
fn with_plot(plot: Plot) -> Sheet {
    let mut s = sheet(&[
        ("文件", &[("名称", "a.jpg")]),
        ("颜色", &[("颜色数", "1,234")]),
    ]);
    s.groups[1].plot = Some(plot);
    s
}

/// 只有一档有像素的直方图：`(通道, 档, 个数)`。
fn bins(counts: &[(usize, usize, u64)]) -> Box<[[u64; 256]; 3]> {
    let mut b = Box::new([[0u64; 256]; 3]);
    for &(channel, at, n) in counts {
        b[channel][at] = n;
    }
    b
}

#[test]
fn a_short_sheet_gets_a_panel_just_tall_enough_in_the_top_left_corner() {
    let lay = arranged(&short(), (800, 600));
    assert_eq!(kinds(&lay), "HFF_HF");
    // 宽 30 em = 420（窗口的六成是 480，放得下）；高 = 五个整行 + 一个半行 + 上下内边距
    assert_eq!(
        lay.panel(),
        Rect {
            x: MARGIN,
            y: MARGIN,
            w: 420,
            h: 5 * 20 + GAP + 2 * PAD
        }
    );
    assert_eq!(lay.max_top(), 0, "装得下就不用滚");
    assert_eq!(lay.visible(0), 0..6);
    assert_eq!(lay.thumb(0), None);
}

#[test]
fn the_panel_does_not_take_over_a_small_window() {
    // 窗口宽 500：六成是 300，面板跟着收窄
    let lay = arranged(&short(), (500, 600));
    assert_eq!(lay.panel().w, 300);
    // 再窄也要留 16 em 放字
    let lay = arranged(&short(), (260, 600));
    assert_eq!(lay.panel().w, 16 * 14);
    // 窗口比 16 em 还窄：只好收到窗口边距之内
    let lay = arranged(&short(), (200, 600));
    assert_eq!(lay.panel().w, 200 - 2 * MARGIN);
}

#[test]
fn labels_take_the_room_they_need_and_the_values_start_after_them() {
    let s = sheet(&[("文件", &[("名称", "a"), ("Description", "b")])]);
    let lay = arranged(&s, (800, 600));
    // 最宽的名称是 “Description”（11 个字符，110 像素），加 0.8 em 的间隙
    assert_eq!(lay.value_dx, 110 + 11);
    let inner_w = lay.inner.w;
    // 太长的名称最多占四成宽，并在中间省略
    let long = "x".repeat(100);
    let s = sheet(&[("文件", &[(long.as_str(), "b")])]);
    let lay = arranged(&s, (800, 600));
    assert_eq!(lay.value_dx, inner_w * 2 / 5 + 11);
    let Line::First { label, .. } = &lay.lines()[1] else {
        panic!("{:?}", lay.lines())
    };
    assert!(
        label.contains('…') && Mono.width(label) <= inner_w * 2 / 5,
        "{label}"
    );
}

#[test]
fn a_long_value_wraps_under_its_own_column() {
    let value = "abcdefghij".repeat(10);
    let s = sheet(&[("文件", &[("名称", value.as_str())])]);
    let lay = arranged(&s, (800, 600));
    // 内容那一栏宽 394 - (40 + 11) = 343：每行 34 个字符
    assert_eq!(kinds(&lay), "HFmm");
    let value_w = lay.inner.w - lay.value_dx;
    let mut joined = String::new();
    for line in &lay.lines()[1..] {
        let piece = match line {
            Line::First { text, .. } | Line::More(text) => text,
            other => panic!("{other:?}"),
        };
        assert!(Mono.width(piece) <= value_w, "{piece}");
        joined.push_str(piece);
    }
    assert_eq!(joined, value);
}

#[test]
fn a_value_with_line_breaks_keeps_them() {
    let s = sheet(&[("文字", &[("parameters", "a cat\n\nNegative: blur")])]);
    let lay = arranged(&s, (800, 600));
    assert_eq!(kinds(&lay), "HFmm");
    assert_eq!(lay.lines()[2], Line::More(String::new()));
}

#[test]
fn one_huge_note_is_cut_after_a_screenful_with_an_ellipsis() {
    let huge = "x".repeat(100_000);
    let s = sheet(&[(
        "文字",
        &[("workflow", huge.as_str()), ("Software", "pikna")],
    )]);
    let lay = arranged(&s, (800, 600));
    // 标题 + 封顶的行数 + 下一条内容
    assert_eq!(lay.lines().len(), 1 + MAX_ROW_LINES + 1);
    let Line::More(last) = &lay.lines()[MAX_ROW_LINES] else {
        panic!("{:?}", lay.lines()[MAX_ROW_LINES])
    };
    assert!(last.ends_with('…'));
    assert!(matches!(lay.lines().last(), Some(Line::First { label, .. }) if label == "Software"));
}

#[test]
fn an_empty_value_still_gets_its_row() {
    let s = sheet(&[("文件", &[("名称", "")])]);
    let lay = arranged(&s, (800, 600));
    assert_eq!(kinds(&lay), "HF");
}

#[test]
fn a_tall_sheet_is_capped_to_the_window_and_leaves_room_for_the_info_bar() {
    let s = tall(80);
    let lay = arranged(&s, (800, 400));
    let panel = lay.panel();
    assert_eq!(panel.h, 400 - MARGIN - CLEARANCE - MARGIN);
    assert!(panel.y + panel.h + CLEARANCE <= 400);
    assert!(lay.max_top() > 0);
    assert!(lay.thumb(0).is_some(), "要滚动就有滚动条");
}

#[test]
fn scrolling_goes_by_whole_lines_and_ends_exactly_when_the_last_line_shows() {
    let s = tall(80);
    let lay = arranged(&s, (800, 400));
    let (max_top, total) = (lay.max_top(), lay.lines().len());
    for top in 0..=max_top {
        let shown = lay.visible(top);
        assert_eq!(shown.start, top);
        let h: i32 = shown.clone().map(|i| lay.height(i)).sum();
        assert!(h <= lay.inner.h, "top {top}：{h} > {}", lay.inner.h);
        // 能放下的都放了：再多一行就超了（或已到末尾）
        if shown.end < total {
            assert!(h + lay.height(shown.end) > lay.inner.h, "top {top}");
        }
    }
    assert_eq!(lay.visible(max_top).end, total, "滚到底，最后一行在里面");
    assert!(
        lay.visible(max_top - 1).end < total,
        "再少滚一行就看不到末尾了"
    );
    // 越界的 top 不 panic，只是什么也没有
    assert!(lay.visible(total + 5).is_empty());
}

#[test]
fn scrolling_stops_at_both_ends() {
    let s = tall(80);
    let lay = arranged(&s, (800, 400));
    let max = lay.max_top();
    assert_eq!(lay.scrolled(0, -3), 0);
    assert_eq!(lay.scrolled(0, 3), 3);
    assert_eq!(lay.scrolled(max, 3), max);
    assert_eq!(lay.scrolled(max - 1, 5), max);
    assert_eq!(lay.scrolled(2, -9), 0);
    assert_eq!(lay.scrolled(5, isize::MIN), 0);
    assert_eq!(lay.scrolled(5, isize::MAX), max);
    // 不用滚的面板哪儿也去不了
    let fits = arranged(&short(), (800, 600));
    assert_eq!(fits.scrolled(0, 3), 0);
}

#[test]
fn the_thumb_stays_on_its_track_and_follows_the_scroll_position() {
    let s = tall(80);
    let lay = arranged(&s, (800, 400));
    let (track_y, track_h) = (lay.inner.y, lay.inner.h);
    let min = scaled(EM, 1.5);
    let mut last_y = i32::MIN;
    for top in 0..=lay.max_top() {
        let (y, h) = lay.thumb(top).expect("要滚动");
        assert!(h >= min && h <= track_h, "高 {h}");
        assert!(
            y >= track_y && y + h <= track_y + track_h,
            "top {top}：{y} + {h}"
        );
        assert!(y >= last_y, "滑块只往下走");
        last_y = y;
    }
    assert_eq!(lay.thumb(0).unwrap().0, track_y, "在顶上");
    let (y, h) = lay.thumb(lay.max_top()).unwrap();
    assert_eq!(y + h, track_y + track_h, "到底");
    // 内容越长滑块越短
    let (_, short_h) = lay.thumb(0).unwrap();
    let longer = arranged(&tall(400), (800, 400));
    assert!(longer.thumb(0).unwrap().1 < short_h);
}

#[test]
fn a_panel_is_either_inside_the_window_or_not_shown_at_all() {
    let note = "一只猫 ".repeat(200);
    let s = sheet(&[
        (
            "文件",
            &[("名称", "IMG_0001.JPG"), ("格式", "JPEG 6000×4000")],
        ),
        ("文字", &[("parameters", note.as_str())]),
    ]);
    let mut shown = 0;
    for w in (1..=900).step_by(7) {
        for h in (1..=700).step_by(9) {
            let Some(lay) = arrange(&mut Mono, EM, &s, (w, h)) else {
                continue;
            };
            shown += 1;
            let (p, i) = (lay.panel(), lay.inner);
            assert!(
                p.x >= 0 && p.y >= 0 && p.x + p.w <= w && p.y + p.h <= h,
                "{w}×{h}：{p:?}"
            );
            assert!(
                i.x >= p.x && i.y >= p.y && i.x + i.w <= p.x + p.w,
                "{w}×{h}"
            );
            assert!(i.y + i.h <= p.y + p.h && i.h > 0, "{w}×{h}");
            for top in [0, lay.max_top()] {
                let used: i32 = lay.visible(top).map(|n| lay.height(n)).sum();
                assert!(used <= i.h, "{w}×{h}");
            }
        }
    }
    assert!(shown > 1000, "太多尺寸都排不出面板：{shown}");
    for tiny in [(1, 1), (50, 50), (200, 60), (60, 300)] {
        assert!(arrange(&mut Mono, EM, &s, tiny).is_none(), "{tiny:?}");
    }
}

#[test]
fn a_sheet_with_nothing_in_it_gets_no_panel() {
    assert!(arrange(&mut Mono, EM, &Sheet::default(), (800, 600)).is_none());
}

#[test]
fn the_panel_hit_test_covers_exactly_its_area() {
    let lay = arranged(&short(), (800, 600));
    let p = lay.panel();
    assert!(p.contains(p.x, p.y));
    assert!(p.contains(p.x + p.w - 1, p.y + p.h - 1));
    assert!(!p.contains(p.x - 1, p.y));
    assert!(!p.contains(p.x, p.y - 1));
    assert!(!p.contains(p.x + p.w, p.y));
    assert!(!p.contains(p.x, p.y + p.h));
}

// ---------- 直方图 ----------

#[test]
fn a_histogram_is_one_tall_line_between_its_heading_and_its_rows() {
    for plot in [Plot::Waiting, Plot::Bins(bins(&[(0, 9, 1)]))] {
        let lay = arranged(&with_plot(plot), (800, 600));
        assert_eq!(kinds(&lay), "HF_HPF");
        // 四行高，下面留四分之一行的空隙
        assert_eq!(lay.height(4), 4 * 20 + 5);
        assert_eq!(
            lay.panel().h,
            20 + 20 + GAP + 20 + (4 * 20 + 5) + 20 + 2 * PAD
        );
    }
    // 没有直方图的清单不多出这一行
    assert!(!kinds(&arranged(&short(), (800, 600))).contains('P'));
}

#[test]
fn the_histogram_shrinks_to_fit_a_short_window_rather_than_being_cut_off() {
    let s = with_plot(Plot::Bins(bins(&[(0, 100, 5)])));
    let mut shrunk = false;
    for h in 120..=700 {
        let Some(lay) = arrange(&mut Mono, EM, &s, (800, h)) else {
            continue;
        };
        for top in 0..=lay.max_top() {
            assert!(
                lay.height(top) <= lay.inner.h && !lay.visible(top).is_empty(),
                "窗口高 {h}：从第 {top} 行起一行也放不下"
            );
        }
        let at = lay.lines().iter().position(|l| *l == Line::Plot).unwrap();
        shrunk |= lay.height(at) < 4 * 20 + 5;
    }
    assert!(shrunk, "矮窗口里直方图要收矮");
}

#[test]
fn bars_are_scaled_to_the_tallest_bin_and_every_occupied_bin_shows() {
    // 红：128 档 100 个、64 档 25 个；绿：128 档 1 个
    let b = bins(&[(0, 128, 100), (0, 64, 25), (1, 128, 1)]);
    let h = bar_heights(&b, 256, 80);
    assert_eq!(h.len(), 256);
    assert_eq!(
        h[128],
        [80, 1, 0],
        "有像素的至少一个像素高，哪怕只占百分之一"
    );
    assert_eq!(h[64], [20, 0, 0]);
    assert_eq!(h[0], [0, 0, 0]);
}

#[test]
fn the_black_and_white_spikes_do_not_flatten_everything_else() {
    // 一大片纯黑与一块死白，中间的起伏只有它们的百分之一
    let b = bins(&[(0, 0, 10_000), (0, 255, 5_000), (0, 100, 50), (1, 100, 25)]);
    let h = bar_heights(&b, 256, 100);
    assert_eq!((h[0][0], h[255][0]), (100, 100), "两头顶格，不能超出");
    assert_eq!(h[100], [100, 50, 0], "比例按其余各档定");
}

#[test]
fn a_picture_of_nothing_but_black_and_white_scales_to_those() {
    let b = bins(&[(0, 0, 300), (0, 255, 100)]);
    let h = bar_heights(&b, 256, 60);
    assert_eq!((h[0][0], h[255][0]), (60, 20));
}

#[test]
fn narrow_plots_merge_bins_and_wide_ones_repeat_them() {
    let b = bins(&[(2, 10, 7), (2, 11, 9), (2, 200, 3)]);
    // 64 列：每列盖四档，取其中最高的；10 与 11 同在第 2 列（档 8..12）
    let h = bar_heights(&b, 64, 90);
    assert_eq!(h.len(), 64);
    assert_eq!((h[2][2], h[50][2], h[3][2]), (90, 30, 0));
    // 1024 列：每档占四列
    let h = bar_heights(&b, 1024, 90);
    assert_eq!(
        [h[40][2], h[43][2], h[44][2], h[47][2], h[48][2]],
        [70, 70, 90, 90, 0]
    );
    // 窄到一列也不 panic：整条曲线挤进一列
    assert_eq!(bar_heights(&b, 1, 90), [[0, 0, 90]]);
    assert!(bar_heights(&b, 0, 90).is_empty());
}

#[test]
fn an_empty_histogram_has_no_bars_and_none_is_ever_taller_than_the_plot() {
    let empty = bins(&[]);
    assert!(bar_heights(&empty, 200, 80).iter().all(|c| *c == [0, 0, 0]));
    let wild = bins(&[
        (0, 0, u64::MAX),
        (1, 255, u64::MAX / 2),
        (2, 7, 1),
        (0, 8, u64::MAX - 1),
    ]);
    for width in [1, 7, 100, 256, 1000] {
        for column in bar_heights(&wild, width, 33) {
            assert!(column.iter().all(|&h| h <= 33), "{column:?}");
        }
    }
}

#[test]
fn the_plot_adds_the_three_channels_up_inside_its_area_only() {
    let (w, h) = (300usize, 100usize);
    let area = Rect {
        x: 20,
        y: 10,
        w: 256,
        h: 80,
    };
    // 128 档红绿蓝一样多（灰）；64 档只有一点红；200 档只有蓝
    let b = bins(&[
        (0, 128, 100),
        (1, 128, 100),
        (2, 128, 100),
        (0, 64, 10),
        (2, 200, 100),
    ]);
    let mut buf = vec![0xFF000000; w * h];
    draw_plot(&mut Canvas::new(&mut buf, w, h), area, &Plot::Bins(b));
    let at = |bin: i32, y: i32| buf[y as usize * w + (area.x + bin) as usize];
    let bottom = area.y + area.h - 1;
    assert_eq!(at(128, bottom), 0xFFD0D0D0, "三条一样高：灰");
    assert_eq!(at(128, area.y), 0xFFD0D0D0, "一直到顶");
    assert_eq!(at(64, bottom), 0xFFD00000);
    assert_eq!(at(64, bottom - 7), 0xFFD00000, "10/100 × 80 = 8 个像素高");
    assert_eq!(at(64, bottom - 8), 0xFF000000);
    assert_eq!(at(200, bottom), 0xFF0000D0);
    assert_eq!(at(0, bottom), 0xFF000000, "没有像素的档不画");
    assert_eq!(stray(&buf, w, area), 0, "区域外一个像素也没碰");
}

#[test]
fn a_histogram_still_being_counted_is_just_a_dark_box() {
    let (w, h) = (100usize, 60usize);
    let area = Rect {
        x: 10,
        y: 10,
        w: 80,
        h: 40,
    };
    let mut buf = vec![0xFF808080; w * h];
    draw_plot(&mut Canvas::new(&mut buf, w, h), area, &Plot::Waiting);
    let inside = buf[20 * w + 20];
    assert!(inside & 0xFF < 0x80, "压暗了：{inside:#x}");
    assert_eq!(buf[0], 0xFF808080);
    assert_eq!(buf[(area.y + area.h) as usize * w + 20], 0xFF808080);
    // 退化的区域不 panic
    for (aw, ah) in [(0, 40), (80, 0), (-5, -5)] {
        let degenerate = Rect {
            x: 10,
            y: 10,
            w: aw,
            h: ah,
        };
        draw_plot(&mut Canvas::new(&mut buf, w, h), degenerate, &Plot::Waiting);
        draw_plot(
            &mut Canvas::new(&mut buf, w, h),
            degenerate,
            &Plot::Bins(bins(&[(0, 5, 5)])),
        );
    }
}

// ---------- 画出来（要系统字体，没有就跳过） ----------

fn painted(sheet: &Sheet, win: (usize, usize), top: usize) -> Option<(Vec<u32>, Layout)> {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return None;
    }
    let lay = layout(&mut text, EM, sheet, (win.0 as i32, win.1 as i32))?;
    let mut buf = vec![0xFF000000u32; win.0 * win.1];
    draw(
        &mut Canvas::new(&mut buf, win.0, win.1),
        &mut text,
        &lay,
        top,
    );
    Some((buf, lay))
}

/// 窗口里不在 `r` 之内、却不是背景的像素数。
fn stray(buf: &[u32], w: usize, r: Rect) -> usize {
    buf.iter()
        .enumerate()
        .filter(|&(i, &p)| p != 0xFF000000 && !r.contains((i % w) as i32, (i / w) as i32))
        .count()
}

#[test]
fn the_panel_paints_only_inside_itself_at_every_scroll_position() {
    let s = tall(80);
    let (w, h) = (480usize, 360usize);
    let Some((_, lay)) = painted(&s, (w, h), 0) else {
        return;
    };
    for top in [0, 1, lay.max_top() / 2, lay.max_top(), lay.max_top() + 50] {
        let (buf, lay) = painted(&s, (w, h), top).unwrap();
        let p = lay.panel();
        assert_eq!(stray(&buf, w, p), 0, "top {top}：面板外有东西");
        let lit = buf.iter().filter(|&&px| px != 0xFF000000).count();
        assert!(
            lit > (p.w * p.h) as usize / 2,
            "top {top}：底色与文字都该画出来"
        );
    }
}

#[test]
fn the_scroll_bar_only_appears_when_there_is_something_to_scroll_to() {
    let (w, h) = (480usize, 360usize);
    let Some((fits, fit_lay)) = painted(&short(), (w, h), 0) else {
        return;
    };
    let (long, long_lay) = painted(&tall(80), (w, h), 0).unwrap();
    // 滚动条在面板右内边距里，离右缘 0.55 em 处起：内容区高度范围内，那一列的像素
    let column = |buf: &[u32], lay: &Layout| {
        let p = lay.panel();
        let x = (p.x + p.w - scaled(EM, 0.55) + 1) as usize;
        (lay.inner.y..lay.inner.y + lay.inner.h)
            .map(|y| buf[y as usize * w + x])
            .collect::<Vec<_>>()
    };
    let bg = column(&fits, &fit_lay);
    assert!(
        bg.windows(2).all(|p| p[0] == p[1]),
        "不用滚的面板，那一列只有底色"
    );
    let bar = column(&long, &long_lay);
    assert!(
        bar.windows(2).any(|p| p[0] != p[1]),
        "要滚动的面板，那一列有轨道与滑块"
    );
}

/// 三条钟形曲线，外加一堆纯黑与一小块死白：像一张略偏暖的照片。
fn demo_bins() -> Box<[[u64; 256]; 3]> {
    let mut b = Box::new([[0u64; 256]; 3]);
    let curves = [(150.0f64, 50.0f64), (125.0, 45.0), (90.0, 40.0)];
    for (bins, (centre, spread)) in b.iter_mut().zip(curves) {
        for (v, n) in bins.iter_mut().enumerate() {
            let d = (v as f64 - centre) / spread;
            *n = (100_000.0 * (-d * d / 2.0).exp()) as u64;
        }
        bins[0] += 400_000;
        bins[255] += 150_000;
    }
    b
}

/// 手动看效果：`cargo test -p pikna sheet_preview -- --ignored`，在临时目录里得到 PNG。
#[test]
#[ignore = "手动看效果用"]
fn sheet_preview() {
    let s = sheet(&[
        (
            "文件",
            &[
                ("名称", "IMG_20240501_123000.jpg"),
                ("格式", "JPEG 6000×4000"),
                ("大小", "5.3 MB"),
                ("色彩配置", "Display P3（已转换为 sRGB）"),
            ],
        ),
        (
            "相机",
            &[
                ("机型", "Apple iPhone 15 Pro"),
                ("镜头", "iPhone 15 Pro back triple camera 6.765mm f/1.78"),
                ("软件", "17.4.1"),
            ],
        ),
        (
            "拍摄",
            &[
                ("拍摄时间", "2024-05-01 12:30:00"),
                ("曝光时间", "1/250 s"),
                ("光圈", "f/1.78"),
                ("ISO", "80"),
                ("焦距", "6.8 mm（等效 24 mm）"),
                ("闪光灯", "未闪光，强制关闭"),
            ],
        ),
        (
            "位置",
            &[
                ("位置", "31°13′49.5″N  121°28′25.3″E"),
                ("坐标", "31.230417, 121.473700"),
                ("海拔", "12.3 m"),
            ],
        ),
        (
            "文字",
            &[(
                "parameters",
                "a cat sitting on a windowsill, golden hour, highly detailed\nNegative prompt: blurry, low quality\nSteps: 20, Sampler: Euler a, CFG scale: 7, Seed: 1234567",
            )],
        ),
    ]);
    let stats = Stats {
        bins: *demo_bins(),
        colors: 1_834_204,
        pixels: 24_000_000,
        frames: 1,
    };
    let s = s.with_colors(&Tally::Ready(Box::new(stats)));
    let (w, h) = (900usize, 560usize);
    let mut text = Text::new();
    assert!(text.available(), "需要系统字体");
    let lay = layout(&mut text, EM, &s, (w as i32, h as i32)).expect("够大");
    for (name, top) in [("top", 0), ("end", lay.max_top())] {
        // 假装画面是一张渐变的照片，面板的半透明才看得出来
        let mut buf: Vec<u32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as u32, (i / w) as u32);
                0xFF000000 | (60 + x * 150 / w as u32) << 16 | (90 + y * 120 / h as u32) << 8 | 160
            })
            .collect();
        overlay::info_bar(
            &mut Canvas::new(&mut buf, w, h),
            &mut text,
            EM,
            "IMG_20240501_123000.jpg · 3/27 · JPEG 6000×4000 · 26%",
            overlay::Tone::Normal,
        );
        draw(&mut Canvas::new(&mut buf, w, h), &mut text, &lay, top);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for p in &buf {
            rgb.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
        }
        let path = std::env::temp_dir().join(format!("pikna-sheet-{name}.png"));
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = ::png::Encoder::new(file, w as u32, h as u32);
        enc.set_color(::png::ColorType::Rgb);
        enc.set_depth(::png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        eprintln!("{}", path.display());
    }
}
