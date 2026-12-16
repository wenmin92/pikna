use super::*;
use crate::ui::theme::DARK;

const ZH_LEAD: &str = "把图片、文件夹或压缩包拖进窗口，或者";
const EN_LEAD: &str = "Drag an image, folder or archive into this window, or";

fn zh_tips() -> Vec<String> {
    vec![
        "左键拖动：移动窗口 · 右键拖动：平移图像".into(),
        "右键点一下：菜单 · F1：全部操作 · Esc：退出".into(),
    ]
}

fn en_tips() -> Vec<String> {
    vec![
        "Left-drag: move the window · Right-drag: pan the image".into(),
        "Right-click: menu · F1: all controls · Esc: quit".into(),
    ]
}

fn zh(tips: &[String]) -> Content<'_> {
    Content {
        title: "pikna",
        lead: ZH_LEAD,
        open: "打开图片…",
        open_key: Some("O"),
        recent: Recent::default(),
        preset: None,
        tips,
    }
}

fn en(tips: &[String]) -> Content<'_> {
    Content {
        title: "pikna",
        lead: EN_LEAD,
        open: "Open an image…",
        open_key: Some("O"),
        recent: Recent::default(),
        preset: None,
        tips,
    }
}

/// 五个名字：长短不一，有中文也有西文，有扩展名也有文件夹。
fn names() -> Vec<String> {
    [
        "IMG_0001.jpg",
        "夏天旅行",
        "屏幕截图 2024-06-01 101502.png",
        "photo.webp",
        "海边 › sunset.jpg",
    ]
    .map(String::from)
    .to_vec()
}

/// 带上“最近打开”这一节的卡片（`english` 决定标题与“清除”写成什么）。
fn with_recent<'a>(content: Content<'a>, items: &'a [String], english: bool) -> Content<'a> {
    let (title, clear) = if english {
        ("Recent", "Clear")
    } else {
        ("最近打开", "清除")
    };
    Content {
        recent: Recent {
            title,
            clear,
            items,
        },
        ..content
    }
}

/// 有系统字体才能量字；没有就跳过（CI 的最小环境里可能没有）。
fn fonts() -> Option<Text> {
    let mut text = Text::new();
    if text.available() {
        Some(text)
    } else {
        eprintln!("没有找到系统字体，跳过");
        None
    }
}

fn line_rect(text: &mut Text, l: &Line, em: u32) -> Rect {
    Rect {
        x: l.x,
        y: l.y,
        w: text.width(&l.s, em),
        h: text.line_height(em),
    }
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.w <= outer.x + outer.w
        && inner.y + inner.h <= outer.y + outer.h
}

/// 卡片上每一块（图标、名字、引导语、按钮、提示）的矩形，从上到下。
fn parts(text: &mut Text, em: u32, l: &Layout) -> Vec<Rect> {
    let mut v = Vec::new();
    if let Some(icon) = l.icon {
        v.push(icon);
    }
    v.push(line_rect(text, &l.title, l.title_em));
    v.extend(l.lead.iter().map(|x| line_rect(text, x, em)));
    if let Some(p) = &l.preset {
        v.extend(p.caption.iter().map(|x| line_rect(text, x, l.tip_em)));
        v.push(p.general.rect);
        v.push(p.vieas.rect);
    }
    v.push(l.button);
    if let Some(r) = &l.recents {
        v.push(line_rect(text, &r.title, l.tip_em));
        v.push(r.clear_rect);
        v.extend(r.rows.iter().map(|row| row.rect));
    }
    v.extend(l.tips.iter().map(|x| line_rect(text, x, l.tip_em)));
    v
}

#[test]
fn the_card_fits_the_default_window_and_every_part_stays_inside_it() {
    let Some(mut text) = fonts() else { return };
    // 默认的 640×480，以及 2 倍与 1.5 倍缩放的屏幕上同样“大”的窗口
    for (win, em) in [((640, 480), 14), ((1280, 960), 28), ((960, 720), 21)] {
        for (name, english) in [("中文", false), ("英文", true)] {
            let tips = if english { en_tips() } else { zh_tips() };
            let content = if english { en(&tips) } else { zh(&tips) };
            let l = layout(&mut text, em, win, &content, true)
                .unwrap_or_else(|| panic!("{name}：{win:?} 里应当排得下卡片"));
            assert!(l.icon.is_some(), "{name}：默认的窗口里图标与提示都在");
            assert!(!l.tips.is_empty(), "{name}：提示在");
            let margin = scaled(em, MARGIN);
            let w = Rect {
                x: 0,
                y: 0,
                w: win.0,
                h: win.1,
            };
            assert!(inside(w, l.card), "{name}：卡片在窗口里 {:?}", l.card);
            assert!(
                l.card.x >= margin && l.card.y >= margin,
                "{name}：离边有空隙"
            );
            assert!(
                (l.card.x - (win.0 - l.card.x - l.card.w)).abs() <= 1,
                "{name}：左右居中"
            );
            assert!(
                (l.card.y - (win.1 - l.card.y - l.card.h)).abs() <= 1,
                "{name}：上下居中"
            );
            let pad = scaled(em, PAD);
            let inner = Rect {
                x: l.card.x + pad,
                y: l.card.y + pad,
                w: l.card.w - 2 * pad,
                h: l.card.h - 2 * pad,
            };
            for (i, part) in parts(&mut text, em, &l).into_iter().enumerate() {
                assert!(
                    inside(inner, part),
                    "{name}：第 {i} 块 {part:?} 超出了卡片的内边距 {inner:?}"
                );
            }
        }
    }
}

#[test]
fn the_parts_are_stacked_from_top_to_bottom_without_touching() {
    let Some(mut text) = fonts() else { return };
    let (win, em) = ((640, 480), 14);
    for english in [false, true] {
        let tips = if english { en_tips() } else { zh_tips() };
        let content = if english { en(&tips) } else { zh(&tips) };
        let l = layout(&mut text, em, win, &content, true).expect("排得下");
        // 图标在名字的左边，两者不相叠
        let icon = l.icon.expect("有图标");
        let title = line_rect(&mut text, &l.title, l.title_em);
        assert!(icon.x + icon.w <= title.x, "名字在图标右边");
        // 其余各块从上到下一块接一块，中间有空隙
        let head_bottom = (icon.y + icon.h).max(title.y + title.h);
        let mut rest: Vec<Rect> = l.lead.iter().map(|x| line_rect(&mut text, x, em)).collect();
        rest.push(l.button);
        rest.extend(l.tips.iter().map(|x| line_rect(&mut text, x, l.tip_em)));
        let mut bottom = head_bottom;
        for r in rest {
            assert!(r.y >= bottom, "{r:?} 压在上一块（底边 {bottom}）上");
            bottom = r.y + r.h;
        }
        assert!(
            bottom < l.card.y + l.card.h,
            "最后一块在卡片里面，下面留着内边距"
        );
    }
}

#[test]
fn english_wraps_inside_a_card_exactly_as_wide_as_the_chinese_one() {
    let Some(mut text) = fonts() else { return };
    let (win, em) = ((640, 480), 14);
    let (zt, et) = (zh_tips(), en_tips());
    let z = layout(&mut text, em, win, &zh(&zt), true).expect("中文排得下");
    let e = layout(&mut text, em, win, &en(&et), true).expect("英文排得下");
    assert_eq!(z.card.w, e.card.w, "卡片宽度只看窗口与字号，不随文字变");
    assert!(
        e.lead.len() > z.lead.len(),
        "英文的引导语更长，折成更多行（中文 {}，英文 {}）",
        z.lead.len(),
        e.lead.len()
    );
    assert!(e.card.h > z.card.h, "多出来的行让卡片变高");
}

#[test]
fn a_short_window_gives_up_the_tips_then_the_icon_then_the_card() {
    let Some(mut text) = fonts() else { return };
    let (win_w, em) = (640, 14);
    let margin = scaled(em, MARGIN);
    let tips = zh_tips();
    let content = zh(&tips);
    let full = layout(&mut text, em, (win_w, 480), &content, true).expect("排得下");
    assert!(full.icon.is_some() && !full.tips.is_empty());
    // 比完整的卡片只矮一个像素：提示先让位，图标还在
    let no_tips = layout(
        &mut text,
        em,
        (win_w, full.card.h + 2 * margin - 1),
        &content,
        true,
    )
    .expect("去掉提示就排得下");
    assert!(no_tips.tips.is_empty(), "提示先让位");
    assert!(no_tips.icon.is_some(), "图标还在");
    // 再矮一个像素：图标也让位，名字、引导语与按钮还在
    let bare = layout(
        &mut text,
        em,
        (win_w, no_tips.card.h + 2 * margin - 1),
        &content,
        true,
    )
    .expect("只剩名字、引导语与按钮就排得下");
    assert!(bare.icon.is_none(), "图标让位");
    assert!(bare.tips.is_empty());
    assert!(!bare.lead.is_empty());
    // 再矮就一点也排不下：调用方改用只有文字的说明
    assert!(layout(
        &mut text,
        em,
        (win_w, bare.card.h + 2 * margin - 1),
        &content,
        true
    )
    .is_none());
    assert!(layout(&mut text, em, (win_w, 30), &content, true).is_none());
    // 调用方没有图标可画：一开始就按没有图标排
    let no_icon = layout(&mut text, em, (win_w, 480), &content, false).expect("排得下");
    assert!(no_icon.icon.is_none());
}

#[test]
fn a_narrow_window_gets_a_card_that_fits_or_none_at_all() {
    let Some(mut text) = fonts() else { return };
    let em = 14;
    let tips = en_tips();
    let content = en(&tips);
    let mut seen_card = false;
    for win_w in (20..700).step_by(7) {
        let win = (win_w, 480);
        let Some(l) = layout(&mut text, em, win, &content, true) else {
            continue;
        };
        seen_card = true;
        let w = Rect {
            x: 0,
            y: 0,
            w: win.0,
            h: win.1,
        };
        assert!(
            inside(w, l.card),
            "宽 {win_w}：卡片 {:?} 伸出了窗口",
            l.card
        );
        for (i, part) in parts(&mut text, em, &l).into_iter().enumerate() {
            assert!(
                inside(l.card, part),
                "宽 {win_w}：第 {i} 块 {part:?} 伸出了卡片"
            );
        }
    }
    assert!(seen_card, "宽一点的窗口总该排得下");
    // 窄到里面放不下十个 em，就不排
    assert!(layout(&mut text, em, (140, 480), &content, true).is_none());
}

#[test]
fn only_the_button_is_clickable() {
    let Some(mut text) = fonts() else { return };
    let tips = zh_tips();
    let l = layout(&mut text, 14, (640, 480), &zh(&tips), true).expect("排得下");
    let b = l.button;
    assert_eq!(l.hit((b.x + b.w / 2, b.y + b.h / 2)), Some(Hit::Open));
    assert_eq!(l.hit((b.x, b.y)), Some(Hit::Open), "左上角的像素在里面");
    assert_eq!(l.hit((b.x + b.w, b.y)), None, "右边界在外面");
    assert_eq!(l.hit((b.x, b.y + b.h)), None, "下边界在外面");
    assert_eq!(l.hit((b.x - 1, b.y + b.h / 2)), None);
    assert_eq!(
        l.hit((l.card.x + 1, l.card.y + 1)),
        None,
        "卡片的其余部分不是目标"
    );
    assert_eq!(l.hit((3, 3)), None, "卡片外面更不是");
    let title = l.title.clone();
    assert_eq!(l.hit((title.x + 2, title.y + 2)), None, "名字不是按钮");
}

#[test]
fn the_key_hint_is_optional_and_the_label_gets_the_room_without_it() {
    let Some(mut text) = fonts() else { return };
    let tips = zh_tips();
    let with = layout(&mut text, 14, (640, 480), &zh(&tips), true).expect("排得下");
    let none = Content {
        open_key: None,
        ..zh(&tips)
    };
    let without = layout(&mut text, 14, (640, 480), &none, true).expect("排得下");
    assert!(without.button.w <= with.button.w);
    assert_eq!(with.button_label, "打开图片…");
    assert_eq!(without.button_label, "打开图片…");
    // 窄得放不下整句时，字被省略，快捷键仍留着位置
    let name = format!("一个{}长的按钮名字", "非常".repeat(10));
    let long = Content {
        open: &name,
        ..zh(&tips)
    };
    let squeezed = layout(&mut text, 14, (640, 480), &long, true).expect("排得下");
    assert!(
        squeezed.button_label.contains('…'),
        "{}",
        squeezed.button_label
    );
    assert!(squeezed.button_label.chars().count() < name.chars().count());
    let inner_right = squeezed.card.x + squeezed.card.w - scaled(14, PAD);
    assert!(squeezed.button.x + squeezed.button.w <= inner_right);
}

/// 把卡片画在 `win` 大的深色窗口里。
fn paint(
    text: &mut Text,
    l: &Layout,
    content: &Content,
    look: Look,
    icon: Option<&[u32]>,
    win: (usize, usize),
) -> Vec<u32> {
    let mut buf = vec![0xFF10_1010u32; win.0 * win.1];
    draw(
        &mut Canvas::new(&mut buf, win.0, win.1),
        text,
        14,
        l,
        content,
        look,
        icon,
    );
    buf
}

#[test]
fn the_button_changes_colour_when_the_pointer_is_over_it_and_when_it_is_pressed() {
    let Some(mut text) = fonts() else { return };
    let tips = zh_tips();
    let content = zh(&tips);
    let l = layout(&mut text, 14, (640, 480), &content, true).expect("排得下");
    // 按钮上沿里面一点：那里没有字
    let b = l.button;
    let at = ((b.y + 3) * 640 + b.x + b.w / 2) as usize;
    let mut pixel = |look: Look| paint(&mut text, &l, &content, look, None, (640, 480))[at];
    assert_eq!(pixel(Look::default()), DARK.primary_bg);
    let hover = Look {
        hover: Some(Hit::Open),
        down: None,
    };
    assert_eq!(pixel(hover), DARK.primary_hover);
    let down = Look {
        hover: Some(Hit::Open),
        down: Some(Hit::Open),
    };
    assert_eq!(pixel(down), DARK.welcome.primary_down, "按着时比悬停更深");
    let card = ((l.card.y + 1) * 640 + l.card.x + l.card.w / 2) as usize;
    let drawn = paint(&mut text, &l, &content, Look::default(), None, (640, 480));
    assert_ne!(drawn[card], 0xFF10_1010, "卡片的底色盖在窗口上");
    assert_eq!(drawn[3 * 640 + 3], 0xFF10_1010, "卡片外面不动");
}

#[test]
fn the_icon_is_drawn_where_the_layout_put_it_and_a_short_slice_is_skipped() {
    let Some(mut text) = fonts() else { return };
    let tips = zh_tips();
    let content = zh(&tips);
    let l = layout(&mut text, 14, (640, 480), &content, true).expect("排得下");
    let icon = l.icon.expect("有图标");
    let red = vec![0xFFFF_0000u32; (icon.w * icon.h) as usize];
    let centre = ((icon.y + icon.h / 2) * 640 + icon.x + icon.w / 2) as usize;
    let with = paint(
        &mut text,
        &l,
        &content,
        Look::default(),
        Some(&red),
        (640, 480),
    );
    assert_eq!(with[centre], 0xFFFF_0000);
    let without = paint(&mut text, &l, &content, Look::default(), None, (640, 480));
    assert_ne!(without[centre], 0xFFFF_0000, "没有图标就不画");
    // 像素给少了（尺寸对不上）：宁可不画，也不能越界
    let short = [0xFFFF_0000u32; 4];
    let skipped = paint(
        &mut text,
        &l,
        &content,
        Look::default(),
        Some(&short),
        (640, 480),
    );
    assert_ne!(skipped[centre], 0xFFFF_0000);
}

/// 一张排好的卡片是哪一档：最近打开放了几项、有没有提示、有没有图标。
fn shape(l: &Layout) -> Parts {
    Parts {
        recent: l.recents.as_ref().map_or(0, |r| r.rows.len()),
        tips: !l.tips.is_empty(),
        icon: l.icon.is_some(),
    }
}

#[test]
fn the_steps_run_from_the_fullest_card_to_the_barest_without_repeats() {
    let p = |recent, tips, icon| Parts { recent, tips, icon };
    assert_eq!(
        steps(5, true),
        [
            p(5, true, true),
            p(5, false, true),
            p(4, false, true),
            p(3, false, true),
            p(2, false, true),
            p(1, false, true),
            p(1, false, false),
            p(0, false, true),
            p(0, false, false),
        ]
    );
    assert_eq!(
        steps(1, true),
        [
            p(1, true, true),
            p(1, false, true),
            p(1, false, false),
            p(0, false, true),
            p(0, false, false),
        ]
    );
    // 没有最近打开：就是原来的三档
    assert_eq!(
        steps(0, true),
        [p(0, true, true), p(0, false, true), p(0, false, false)]
    );
    // 没有图标可画：没有“去掉图标”这一档，其余照旧
    assert_eq!(steps(0, false), [p(0, true, false), p(0, false, false)]);
    assert_eq!(
        steps(3, false),
        [
            p(3, true, false),
            p(3, false, false),
            p(2, false, false),
            p(1, false, false),
            p(0, false, false),
        ]
    );
}

#[test]
fn the_recent_section_sits_between_the_button_and_the_tips_and_stays_inside_the_card() {
    let Some(mut text) = fonts() else { return };
    let items = names();
    // 默认的 640×480 放不下提示（五行最近打开占地方，见下一个测试）；窗口够高时一样不缺
    for (win, em) in [((640, 800), 14), ((1280, 1600), 28), ((960, 1200), 21)] {
        for (name, english) in [("中文", false), ("英文", true)] {
            let tips = if english { en_tips() } else { zh_tips() };
            let base = if english { en(&tips) } else { zh(&tips) };
            let content = with_recent(base, &items, english);
            let l = layout(&mut text, em, win, &content, true)
                .unwrap_or_else(|| panic!("{name}：{win:?} 里应当排得下卡片"));
            let r = l.recents.as_ref().expect("有最近打开");
            assert_eq!(r.rows.len(), items.len(), "{name}：每一项一行");
            assert!(
                l.icon.is_some() && !l.tips.is_empty(),
                "{name}：窗口够高，图标与提示都在"
            );
            let (pad, rpx) = (scaled(em, PAD), scaled(em, ROW_PAD_X));
            let button_bottom = l.button.y + l.button.h;
            // 标题行：标题在左，“清除”在右，都在按钮下面，两者不相叠
            let title = line_rect(&mut text, &r.title, l.tip_em);
            assert!(title.y >= button_bottom, "{name}：标题在按钮下面");
            assert!(r.clear_rect.y >= button_bottom, "{name}：“清除”在按钮下面");
            assert!(
                title.x + title.w <= r.clear_rect.x,
                "{name}：标题 {title:?} 与“清除” {:?} 相叠",
                r.clear_rect
            );
            assert_eq!(
                title.x,
                l.card.x + pad + rpx,
                "{name}：标题与各行的字左对齐"
            );
            let clear = line_rect(&mut text, &r.clear, l.tip_em);
            assert_eq!(
                clear.x + clear.w,
                l.card.x + l.card.w - pad - rpx,
                "{name}：“清除”的字右缘与各行的字右缘对齐"
            );
            assert!(inside(r.clear_rect, clear), "{name}：能点的那一块盖住了字");
            // 各行一行紧接一行，左右撑满卡片的内边距，字在行里
            let mut bottom = r.clear_rect.y + r.clear_rect.h;
            for (i, row) in r.rows.iter().enumerate() {
                assert_eq!(row.rect.y, bottom, "{name}：第 {i} 行紧接上一块");
                assert_eq!(row.rect.x, l.card.x + pad, "{name}：第 {i} 行左边");
                assert_eq!(row.rect.w, l.card.w - 2 * pad, "{name}：第 {i} 行宽度");
                let label = line_rect(&mut text, &row.label, em);
                assert!(inside(row.rect, label), "{name}：第 {i} 行的字出了行框");
                assert_eq!(
                    label.x,
                    row.rect.x + rpx,
                    "{name}：第 {i} 行的字离左边一个空隙"
                );
                bottom = row.rect.y + row.rect.h;
            }
            // 提示在最近打开的下面，隔着空隙
            let first_tip = line_rect(&mut text, &l.tips[0], l.tip_em);
            assert!(first_tip.y > bottom, "{name}：提示在最近打开下面");
            // 每一块都在卡片的内边距里
            let inner = Rect {
                x: l.card.x + pad,
                y: l.card.y + pad,
                w: l.card.w - 2 * pad,
                h: l.card.h - 2 * pad,
            };
            for (i, part) in parts(&mut text, em, &l).into_iter().enumerate() {
                assert!(
                    inside(inner, part),
                    "{name}：第 {i} 块 {part:?} 超出了卡片的内边距 {inner:?}"
                );
            }
        }
    }
}

#[test]
fn without_recent_files_the_card_is_what_it_was() {
    let Some(mut text) = fonts() else { return };
    let tips = zh_tips();
    let plain = layout(&mut text, 14, (640, 480), &zh(&tips), true).expect("排得下");
    assert!(plain.recents.is_none());
    // 标题写了、一项也没有：照样没有这一节，排出来和没写一样
    let empty = with_recent(zh(&tips), &[], false);
    let same = layout(&mut text, 14, (640, 480), &empty, true).expect("排得下");
    assert_eq!(plain, same);
}

#[test]
fn every_recent_row_and_the_clear_link_is_a_target_and_the_rest_of_the_section_is_not() {
    let Some(mut text) = fonts() else { return };
    let (items, tips) = (names(), zh_tips());
    let content = with_recent(zh(&tips), &items, false);
    let l = layout(&mut text, 14, (640, 800), &content, true).expect("排得下");
    let r = l.recents.clone().expect("有最近打开");
    let mid = |x: Rect| (x.x + x.w / 2, x.y + x.h / 2);
    for (i, row) in r.rows.iter().enumerate() {
        let q = row.rect;
        assert_eq!(l.hit(mid(q)), Some(Hit::Recent(i)), "第 {i} 行");
        // 整行都能点，不只是字所在的地方
        assert_eq!(l.hit((q.x, q.y)), Some(Hit::Recent(i)), "第 {i} 行左上角");
        assert_eq!(
            l.hit((q.x + q.w - 1, q.y + q.h - 1)),
            Some(Hit::Recent(i)),
            "第 {i} 行右下角"
        );
        assert_eq!(l.hit((q.x + q.w, q.y)), None, "第 {i} 行右边界在外面");
        assert_eq!(l.hit((q.x - 1, q.y)), None, "第 {i} 行左边界在外面");
    }
    // 相邻两行的分界：上一行的最后一个像素还是上一行，再下一个像素就是下一行
    for (i, pair) in r.rows.windows(2).enumerate() {
        let x = pair[0].rect.x + 3;
        let seam = pair[0].rect.y + pair[0].rect.h;
        assert_eq!(l.hit((x, seam - 1)), Some(Hit::Recent(i)));
        assert_eq!(l.hit((x, seam)), Some(Hit::Recent(i + 1)));
    }
    // “清除”：它那一块是目标，左右两边的空处不是
    let c = r.clear_rect;
    assert_eq!(l.hit(mid(c)), Some(Hit::Clear));
    assert_eq!(l.hit((c.x, c.y)), Some(Hit::Clear));
    assert_eq!(l.hit((c.x - 1, c.y + c.h / 2)), None);
    assert_eq!(l.hit((c.x + c.w, c.y + c.h / 2)), None);
    // 标题不是目标；最后一行之下、第一行之上的空隙也不是
    assert_eq!(l.hit((r.title.x + 2, r.title.y + 2)), None);
    let last = r.rows.last().expect("有行").rect;
    assert_eq!(l.hit((last.x + 5, last.y + last.h)), None);
    // 按钮还是按钮
    assert_eq!(l.hit(mid(l.button)), Some(Hit::Open));
}

#[test]
fn a_hovered_row_is_lit_over_its_whole_width_and_a_pressed_one_more_so() {
    let Some(mut text) = fonts() else { return };
    let (items, tips) = (names(), zh_tips());
    let content = with_recent(zh(&tips), &items, false);
    let win = (640usize, 800usize);
    let l = layout(&mut text, 14, (640, 800), &content, true).expect("排得下");
    let r = l.recents.clone().expect("有最近打开");
    let rest = paint(&mut text, &l, &content, Look::default(), None, win);
    // 行框最左边、竖直居中的一点：圆角之外、字的左边，没有字
    let at = |row: &Row| (row.rect.y + row.rect.h / 2) as usize * win.0 + row.rect.x as usize + 2;
    let bright = |px: u32| (px >> 16 & 0xFF) + (px >> 8 & 0xFF) + (px & 0xFF);
    for (i, row) in r.rows.iter().enumerate() {
        let hover = Look {
            hover: Some(Hit::Recent(i)),
            down: None,
        };
        let lit = paint(&mut text, &l, &content, hover, None, win);
        let down = Look {
            hover: Some(Hit::Recent(i)),
            down: Some(Hit::Recent(i)),
        };
        let pressed = paint(&mut text, &l, &content, down, None, win);
        assert!(
            bright(lit[at(row)]) > bright(rest[at(row)]),
            "第 {i} 行指着时亮起来"
        );
        assert!(
            bright(pressed[at(row)]) > bright(lit[at(row)]),
            "第 {i} 行按着时比指着更亮"
        );
        // 变的只有这一行的框，别的行与卡片的其余部分都没动
        for (name, after) in [("指着", &lit), ("按着", &pressed)] {
            let mut changed = 0;
            for (p, (a, b)) in after.iter().zip(&rest).enumerate() {
                if a != b {
                    changed += 1;
                    let at = ((p % win.0) as i32, (p / win.0) as i32);
                    assert!(
                        row.rect.contains(at),
                        "第 {i} 行{name}：{at:?} 在行框外也变了"
                    );
                }
            }
            assert!(changed > 0, "第 {i} 行{name}：画面没有变化");
        }
    }
}

#[test]
fn the_clear_link_changes_colour_under_the_pointer_and_only_there() {
    let Some(mut text) = fonts() else { return };
    let (items, tips) = (names(), zh_tips());
    let content = with_recent(zh(&tips), &items, false);
    let win = (640usize, 800usize);
    let l = layout(&mut text, 14, (640, 800), &content, true).expect("排得下");
    let r = l.recents.clone().expect("有最近打开");
    let rest = paint(&mut text, &l, &content, Look::default(), None, win);
    for (name, look) in [
        (
            "指着",
            Look {
                hover: Some(Hit::Clear),
                down: None,
            },
        ),
        (
            "按着",
            Look {
                hover: Some(Hit::Clear),
                down: Some(Hit::Clear),
            },
        ),
    ] {
        let after = paint(&mut text, &l, &content, look, None, win);
        let mut changed = 0;
        for (p, (a, b)) in after.iter().zip(&rest).enumerate() {
            if a != b {
                changed += 1;
                let at = ((p % win.0) as i32, (p / win.0) as i32);
                assert!(
                    r.clear_rect.contains(at),
                    "{name}：{at:?} 在“清除”外面也变了"
                );
            }
        }
        assert!(changed > 0, "{name}：“清除”的字没有变色");
    }
}

#[test]
fn a_long_name_is_cut_in_the_middle_so_the_extension_stays_visible() {
    let Some(mut text) = fonts() else { return };
    let long = format!("{}.jpg", "一张名字非常非常长的照片".repeat(6));
    let items = vec![long, "short.png".to_string()];
    let tips = zh_tips();
    let content = with_recent(zh(&tips), &items, false);
    let l = layout(&mut text, 14, (640, 800), &content, true).expect("排得下");
    let r = l.recents.as_ref().expect("有最近打开");
    let cut = &r.rows[0].label.s;
    assert!(cut.contains('…'), "{cut}");
    assert!(cut.starts_with("一张名字"), "开头留着：{cut}");
    assert!(cut.ends_with(".jpg"), "扩展名留着：{cut}");
    let room = r.rows[0].rect.w - 2 * scaled(14, ROW_PAD_X);
    assert!(text.width(cut, 14) <= room, "省略之后放得进行里：{cut}");
    assert_eq!(r.rows[1].label.s, "short.png", "短的不动");
}

#[test]
fn a_short_window_gives_up_the_tips_then_recent_rows_one_by_one_then_the_icon_then_the_section() {
    let Some(mut text) = fonts() else { return };
    let (win_w, em) = (640, 14);
    let margin = scaled(em, MARGIN);
    let (items, tips) = (names(), zh_tips());
    let content = with_recent(zh(&tips), &items, false);
    let full = layout(&mut text, em, (win_w, 900), &content, true).expect("排得下");
    assert_eq!(
        shape(&full),
        Parts {
            recent: 5,
            tips: true,
            icon: true
        }
    );
    // 窗口一个像素一个像素地矮下去：每一档都该出现一次，次序就是 `steps` 里的次序，只退不进
    let mut seen: Vec<Parts> = Vec::new();
    for h in (0..=full.card.h + 2 * margin).rev() {
        let Some(l) = layout(&mut text, em, (win_w, h), &content, true) else {
            break;
        };
        let now = shape(&l);
        if seen.last() != Some(&now) {
            assert!(!seen.contains(&now), "高 {h}：{now:?} 退下去之后又回来了");
            seen.push(now);
        }
    }
    assert_eq!(seen, steps(items.len(), true));
    // 用完所有档之后就没有卡片了，调用方改用只有文字的说明
    assert!(layout(&mut text, em, (win_w, 30), &content, true).is_none());
}

#[test]
fn a_narrow_window_with_recent_files_gets_a_card_that_fits_or_none_at_all() {
    let Some(mut text) = fonts() else { return };
    let em = 14;
    let (items, tips) = (names(), en_tips());
    let content = with_recent(en(&tips), &items, true);
    let mut seen = false;
    for win_w in (20..700).step_by(7) {
        let win = (win_w, 900);
        let Some(l) = layout(&mut text, em, win, &content, true) else {
            continue;
        };
        seen = true;
        for (i, part) in parts(&mut text, em, &l).into_iter().enumerate() {
            assert!(
                inside(l.card, part),
                "宽 {win_w}：第 {i} 块 {part:?} 伸出了卡片"
            );
        }
        let r = l.recents.as_ref().expect("高度够，最近打开在");
        let title = line_rect(&mut text, &r.title, l.tip_em);
        assert!(
            title.x + title.w <= r.clear_rect.x,
            "宽 {win_w}：标题 {title:?} 压住了“清除” {:?}",
            r.clear_rect
        );
        for (i, row) in r.rows.iter().enumerate() {
            let label = line_rect(&mut text, &row.label, em);
            assert!(inside(row.rect, label), "宽 {win_w}：第 {i} 行的字出了行框");
        }
    }
    assert!(seen, "宽一点的窗口总该排得下");
}

/// 中英文的预设一问，字照界面上的写。
fn preset_ask(english: bool) -> PresetAsk<'static> {
    if english {
        PresetAsk {
            caption: "First time here: pick a key style. You can change it later in Settings.",
            general_name: "General",
            general_desc: "Left-drag pans; double-click: fullscreen",
            vieas_name: "Vieas style",
            vieas_desc: "Left-drag moves the window; right-drag pans",
        }
    } else {
        PresetAsk {
            caption: "第一次用：键位习惯选哪套？以后可在设置里改。",
            general_name: "通用",
            general_desc: "左键拖动平移，双击全屏",
            vieas_name: "Vieas 式",
            vieas_desc: "左键拖动窗口，右键平移",
        }
    }
}

fn preset_content(tips: &[String], english: bool) -> Content<'_> {
    let mut content = if english { en(tips) } else { zh(tips) };
    content.preset = Some(preset_ask(english));
    content
}

#[test]
fn the_preset_question_lays_out_two_matching_buttons_in_order() {
    let Some(mut text) = fonts() else { return };
    let em = 14;
    let tips = zh_tips();
    let content = preset_content(&tips, false);
    let l = layout(&mut text, em, (640, 480), &content, true).expect("排得下");
    let p = l.preset.as_ref().expect("预设一问在卡片上");
    // 两个按钮并排：一样宽一样高，中间有空隙，在引子下面、打开按钮上面
    let (g, v) = (&p.general.rect, &p.vieas.rect);
    assert_eq!(g.w, v.w, "一样宽");
    assert_eq!(g.h, v.h, "一样高");
    assert_eq!(g.y, v.y, "同一行");
    assert!(g.x + g.w < v.x, "通用在左、Vieas 式在右，中间有空隙");
    let caption_bottom = p.caption.last().expect("引子有字").y + text.line_height(l.tip_em);
    assert!(g.y >= caption_bottom, "按钮在引子下面");
    assert!(g.y + g.h <= l.button.y, "按钮在打开按钮上面");
    // 名字与说明的每一行都在自己的按钮里
    for button in [&p.general, &p.vieas] {
        let name = line_rect(&mut text, &button.name, em);
        assert!(inside(button.rect, name), "名字在按钮里 {name:?}");
        for line in &button.desc {
            let r = line_rect(&mut text, line, l.tip_em);
            assert!(inside(button.rect, r), "说明在按钮里 {r:?}");
        }
    }
}

#[test]
fn the_preset_buttons_are_hit_targets_and_the_question_never_degrades() {
    let Some(mut text) = fonts() else { return };
    let tips = zh_tips();
    let content = preset_content(&tips, false);
    let l = layout(&mut text, 14, (640, 480), &content, true).expect("排得下");
    let p = l.preset.as_ref().expect("预设一问在");
    let at = |r: Rect| (r.x + r.w / 2, r.y + r.h / 2);
    assert_eq!(l.hit(at(p.general.rect)), Some(Hit::PresetGeneral));
    assert_eq!(l.hit(at(p.vieas.rect)), Some(Hit::PresetVieas));
    assert_eq!(l.hit(at(l.button)), Some(Hit::Open), "打开按钮不被盖住");

    // 窗口矮了：提示先让位，预设的一问跟打开按钮一样一直在
    for h in [400, 330, 260] {
        let Some(l) = layout(&mut text, 14, (640, h), &content, true) else {
            continue;
        };
        assert!(l.preset.is_some(), "高 {h}：预设一问不让位");
    }
}

#[test]
fn the_card_still_fits_with_the_preset_question_in_both_languages() {
    let Some(mut text) = fonts() else { return };
    let em = 14;
    for english in [false, true] {
        let tips = if english { en_tips() } else { zh_tips() };
        let content = preset_content(&tips, english);
        let l = layout(&mut text, em, (640, 480), &content, true)
            .unwrap_or_else(|| panic!("{}：排得下", if english { "英文" } else { "中文" }));
        assert!(l.preset.is_some());
        let pad = scaled(em, PAD);
        let inner = Rect {
            x: l.card.x + pad,
            y: l.card.y + pad,
            w: l.card.w - 2 * pad,
            h: l.card.h - 2 * pad,
        };
        for part in parts(&mut text, em, &l) {
            assert!(inside(inner, part), "{english}：{part:?} 在卡片里头");
        }
    }
}
