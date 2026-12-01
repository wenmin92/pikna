use super::*;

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
        tips,
    }
}

fn en(tips: &[String]) -> Content<'_> {
    Content {
        title: "pikna",
        lead: EN_LEAD,
        open: "Open an image…",
        open_key: Some("O"),
        tips,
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
    v.push(l.button);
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
    assert_eq!(pixel(Look::default()), BUTTON);
    let hover = Look {
        hover: Some(Hit::Open),
        down: None,
    };
    assert_eq!(pixel(hover), BUTTON_HOVER);
    let down = Look {
        hover: Some(Hit::Open),
        down: Some(Hit::Open),
    };
    assert_eq!(pixel(down), BUTTON_DOWN, "按着时比悬停更深");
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
