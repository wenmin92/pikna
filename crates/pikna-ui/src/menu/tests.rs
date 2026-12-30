use super::*;

const EM: u32 = 14;

fn item(id: u32, label: &'static str, enabled: bool) -> MenuEntry<'static> {
    MenuEntry::Item {
        id,
        label: label.into(),
        checked: false,
        enabled,
    }
}

/// 根菜单第 0..=4 行：打开 / 另存为（灰） / 分隔线 / 编辑 ▸ / 退出；
/// “编辑”里：向左旋转 / 分隔线 / 效果 ▸ / 撤销（带对勾）；“效果”里：黑白 / 反色。
fn entries() -> Vec<MenuEntry<'static>> {
    vec![
        item(1, "打开…\tO", true),
        item(2, "另存为…\tCtrl+S", false),
        MenuEntry::Separator,
        MenuEntry::Submenu {
            label: "编辑".into(),
            items: vec![
                item(3, "向左旋转\tL", true),
                MenuEntry::Separator,
                MenuEntry::Submenu {
                    label: "效果".into(),
                    items: vec![item(4, "黑白", true), item(5, "反色", true)],
                },
                MenuEntry::Item {
                    id: 6,
                    label: "撤销\tCtrl+Z".into(),
                    checked: true,
                    enabled: true,
                },
            ],
        },
        item(7, "退出\tEsc", true),
    ]
}

fn open(at: (i32, i32), win: (i32, i32)) -> Menu {
    Menu::open(&entries(), at, win, EM)
}

fn hover(menu: &mut Menu, level: usize, row: usize) {
    let (x, y) = menu.center_of(level, row);
    menu.mouse_move(x, y);
}

fn press_keys(menu: &mut Menu, keys: &[Key]) -> Outcome {
    let mut last = Outcome::Stay;
    for &k in keys {
        last = menu.key(k);
    }
    last
}

fn inside(r: Rect, win: (i32, i32)) -> bool {
    r.x >= 0 && r.y >= 0 && r.right() <= win.0 && r.bottom() <= win.1
}

#[test]
fn a_label_splits_at_the_tab_into_text_and_shortcut() {
    let menu = open((0, 0), (800, 600));
    match &menu.root[0] {
        Node::Item {
            label, shortcut, ..
        } => assert_eq!((label.as_str(), shortcut.as_str()), ("打开…", "O")),
        other => panic!("{other:?}"),
    }
    match &menu.root[3] {
        Node::Sub { label, children } => {
            assert_eq!(label, "编辑");
            match &children[3] {
                Node::Item {
                    label,
                    shortcut,
                    checked,
                    ..
                } => assert_eq!(
                    (label.as_str(), shortcut.as_str(), *checked),
                    ("撤销", "Ctrl+Z", true)
                ),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }
    // 没有 \t 的标签：快捷键为空
    match &menu.root[4] {
        Node::Item { shortcut, .. } => assert_eq!(shortcut, "Esc"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_opens_at_the_pointer_and_flips_or_clamps_to_stay_inside_the_window() {
    let win = (800, 600);
    let menu = open((100, 120), win);
    let r = menu.levels[0].rect;
    assert_eq!((r.x, r.y), (100, 120));
    assert!(inside(r, win));

    // 右下角放不下：翻到指针的左边和上边，菜单的角贴着指针
    let menu = open((790, 590), win);
    let r = menu.levels[0].rect;
    assert!(inside(r, win), "{r:?}");
    assert_eq!((r.right(), r.bottom()), (790, 590));

    // 窗口比菜单还窄：菜单收窄到窗口宽度，贴着左边
    let narrow = (r.w - 20, 400);
    let menu = open((100, 100), narrow);
    let squeezed = menu.levels[0].rect;
    assert!(inside(squeezed, narrow), "{squeezed:?}");
    assert_eq!((squeezed.x, squeezed.w), (0, narrow.0));
}

#[test]
fn rows_stack_without_gaps_and_separators_are_thinner() {
    let menu = open((0, 0), (800, 600));
    let l = &menu.levels[0];
    assert_eq!(l.rows.len(), 5);
    for pair in l.rows.windows(2) {
        assert_eq!(pair[0].0 + pair[0].1, pair[1].0, "行与行首尾相接");
    }
    assert!(l.rows[2].1 < l.rows[1].1, "分隔线比普通行矮");
    let (off, h) = *l.rows.last().unwrap();
    assert_eq!(l.content_h, off + h + menu.m.pad_y);
    assert_eq!(l.rect.h, l.content_h, "放得下时不裁剪");
    assert_eq!(l.max_scroll(), 0);
}

#[test]
fn hovering_highlights_selectable_rows_only() {
    let mut menu = open((50, 50), (800, 600));
    hover(&mut menu, 0, 0);
    assert_eq!(menu.hot_label(), Some("打开…"));
    hover(&mut menu, 0, 1);
    assert_eq!(menu.hot_label(), None, "灰色的项不高亮");
    hover(&mut menu, 0, 2);
    assert_eq!(menu.hot_label(), None, "分隔线不高亮");
    hover(&mut menu, 0, 4);
    assert_eq!(menu.hot_label(), Some("退出"));
    // 指到菜单外面：高亮保持不变
    menu.mouse_move(5, 5);
    assert_eq!(menu.hot_label(), Some("退出"));
}

#[test]
fn a_pointer_move_reports_whether_anything_changed() {
    let mut menu = open((50, 50), (900, 600));
    let (x, y) = menu.center_of(0, 0);
    assert!(menu.mouse_move(x, y), "高亮了新的一行");
    assert!(!menu.mouse_move(x + 1, y), "还在同一行：什么也没变");
    assert!(!menu.mouse_move(2, 2), "指到菜单外面：保持原样");
    let (x, y) = menu.center_of(0, 3);
    assert!(menu.mouse_move(x, y), "换行并展开了子菜单");
    assert!(!menu.mouse_move(x, y + 1), "子菜单已经开着");
    // 从有高亮的行移到灰色的行：高亮没了，也算变了
    let (x, y) = menu.center_of(0, 0);
    menu.mouse_move(x, y);
    let (x, y) = menu.center_of(0, 1);
    assert!(menu.mouse_move(x, y));
    assert_eq!(menu.hot_label(), None);
}

#[test]
fn hovering_a_submenu_opens_it_beside_and_leaving_it_closes_it() {
    let win = (900, 600);
    let mut menu = open((50, 50), win);
    assert_eq!(menu.depth(), 1);
    hover(&mut menu, 0, 3);
    assert_eq!(menu.depth(), 2);
    let (parent, child) = (menu.levels[0].rect, menu.levels[1].rect);
    assert_eq!(
        child.x,
        parent.right() - menu.m.overlap,
        "子菜单从父菜单右缘长出来"
    );
    assert_eq!(
        child.y,
        menu.levels[0].row_rect(3).y - menu.m.pad_y,
        "子菜单的第一行与父菜单里那一行对齐"
    );
    assert!(inside(child, win));

    // 进入子菜单、再展开“效果”
    hover(&mut menu, 1, 2);
    assert_eq!(menu.depth(), 3);
    assert_eq!(menu.levels[1].hot, Some(2), "“效果”那一行保持高亮");
    assert_eq!(menu.levels[2].hot, None, "刚展开的子菜单里还没有高亮");
    // 回到子菜单别的行：第三级收起，第二级保留
    hover(&mut menu, 1, 0);
    assert_eq!(menu.depth(), 2);
    assert_eq!(menu.hot_label(), Some("向左旋转"));
    // 父菜单别的行：子菜单收起
    hover(&mut menu, 0, 0);
    assert_eq!(menu.depth(), 1);
    // 再回到“编辑”，重新展开
    hover(&mut menu, 0, 3);
    assert_eq!(menu.depth(), 2);
    // 在“编辑”这一行上继续移动不会把已开的子菜单重开（子菜单里的高亮不丢）
    hover(&mut menu, 1, 3);
    assert_eq!(menu.hot_label(), Some("撤销"));
    let (cx, cy) = menu.center_of(0, 3);
    menu.mouse_move(cx, cy);
    assert_eq!(menu.depth(), 2);
}

#[test]
fn the_submenu_flips_to_the_left_when_the_right_has_no_room() {
    let win = (400, 600);
    let mut menu = open((200, 50), win);
    hover(&mut menu, 0, 3);
    let (parent, child) = (menu.levels[0].rect, menu.levels[1].rect);
    assert!(inside(child, win), "{child:?}");
    assert!(
        child.x < parent.x,
        "右边放不下，翻到左边：{parent:?} {child:?}"
    );
    assert_eq!(child.right(), parent.x + menu.m.overlap);
}

#[test]
fn releasing_on_an_enabled_item_chooses_it() {
    let mut menu = open((50, 50), (800, 600));
    let (x, y) = menu.center_of(0, 0);
    assert_eq!(menu.mouse_up(x, y), Outcome::Chosen(1));
    // 灰色项、分隔线、菜单外：什么也不选
    for row in [1, 2] {
        let (x, y) = menu.center_of(0, row);
        assert_eq!(menu.mouse_up(x, y), Outcome::Stay);
    }
    assert_eq!(menu.mouse_up(2, 2), Outcome::Stay);
    // 子菜单里的项
    hover(&mut menu, 0, 3);
    let (x, y) = menu.center_of(1, 0);
    assert_eq!(menu.mouse_up(x, y), Outcome::Chosen(3));
    // 点在带子菜单的那一项上只是展开
    let (x, y) = menu.center_of(0, 3);
    assert_eq!(menu.mouse_up(x, y), Outcome::Stay);
    assert_eq!(menu.depth(), 2);
}

#[test]
fn pressing_outside_closes_and_pressing_inside_does_not() {
    let mut menu = open((50, 50), (800, 600));
    let (x, y) = menu.center_of(0, 0);
    assert_eq!(menu.mouse_down(x, y), Outcome::Stay);
    assert_eq!(menu.mouse_down(2, 2), Outcome::Close);
    assert_eq!(menu.mouse_down(799, 599), Outcome::Close);
    // 子菜单也算菜单：按在子菜单上不关
    hover(&mut menu, 0, 3);
    let (x, y) = menu.center_of(1, 0);
    assert_eq!(menu.mouse_down(x, y), Outcome::Stay);
}

#[test]
fn the_keyboard_skips_separators_and_greyed_items_and_wraps() {
    let mut menu = open((50, 50), (800, 600));
    menu.key(Key::Down);
    assert_eq!(menu.hot_label(), Some("打开…"));
    menu.key(Key::Down);
    assert_eq!(menu.hot_label(), Some("编辑"), "跳过灰色的“另存为”与分隔线");
    menu.key(Key::Down);
    assert_eq!(menu.hot_label(), Some("退出"));
    menu.key(Key::Down);
    assert_eq!(menu.hot_label(), Some("打开…"), "到底绕回开头");
    menu.key(Key::Up);
    assert_eq!(menu.hot_label(), Some("退出"), "到顶绕回末尾");
    menu.key(Key::Up);
    menu.key(Key::Up);
    assert_eq!(menu.hot_label(), Some("打开…"));

    // 什么都没高亮时按 ↑ 从末尾开始
    let mut menu = open((50, 50), (800, 600));
    menu.key(Key::Up);
    assert_eq!(menu.hot_label(), Some("退出"));
    // Home / End
    menu.key(Key::Home);
    assert_eq!(menu.hot_label(), Some("打开…"));
    menu.key(Key::End);
    assert_eq!(menu.hot_label(), Some("退出"));
}

#[test]
fn right_opens_a_submenu_and_left_and_escape_close_one_level_at_a_time() {
    let mut menu = open((50, 50), (900, 600));
    press_keys(&mut menu, &[Key::Down, Key::Down]);
    assert_eq!(menu.hot_label(), Some("编辑"));
    menu.key(Key::Right);
    assert_eq!(menu.depth(), 2);
    assert_eq!(
        menu.hot_label(),
        Some("向左旋转"),
        "展开后高亮第一个能选的项"
    );
    menu.key(Key::Down);
    assert_eq!(menu.hot_label(), Some("效果"), "跳过分隔线");
    menu.key(Key::Right);
    assert_eq!(menu.depth(), 3);
    assert_eq!(menu.hot_label(), Some("黑白"));
    // → 落在普通项上什么也不做
    menu.key(Key::Right);
    assert_eq!(menu.depth(), 3);

    menu.key(Key::Left);
    assert_eq!(menu.depth(), 2);
    assert_eq!(menu.hot_label(), Some("效果"), "退回上一级，高亮还在原处");
    assert_eq!(menu.key(Key::Escape), Outcome::Stay);
    assert_eq!(menu.depth(), 1);
    assert_eq!(menu.hot_label(), Some("编辑"));
    // 根上按 ← 没有可退的
    assert_eq!(menu.key(Key::Left), Outcome::Stay);
    assert_eq!(menu.depth(), 1);
    assert_eq!(menu.key(Key::Escape), Outcome::Close);
}

#[test]
fn enter_and_space_choose_the_highlighted_item_or_open_its_submenu() {
    let mut menu = open((50, 50), (900, 600));
    // 没有高亮时回车什么也不做
    assert_eq!(menu.key(Key::Enter), Outcome::Stay);
    menu.key(Key::Down);
    assert_eq!(menu.key(Key::Enter), Outcome::Chosen(1));
    assert_eq!(menu.key(Key::Space), Outcome::Chosen(1));

    menu.key(Key::Down);
    assert_eq!(menu.hot_label(), Some("编辑"));
    assert_eq!(menu.key(Key::Enter), Outcome::Stay);
    assert_eq!(menu.depth(), 2);
    assert_eq!(menu.key(Key::Enter), Outcome::Chosen(3), "子菜单里第一项");
}

#[test]
fn a_letter_jumps_to_the_next_row_starting_with_it() {
    let list = vec![
        item(1, "Open…\tO", true),
        item(2, "Save as…\tCtrl+S", false),
        item(3, "Settings…", true),
        MenuEntry::Separator,
        MenuEntry::Submenu {
            label: "Edit".into(),
            items: vec![
                item(4, "Equalize", true),
                item(5, "Emboss", true),
                item(6, "Flip", true),
            ],
        },
        item(7, "Exit\tEsc", true),
    ];
    let mut menu = Menu::open(&list, (50, 50), (900, 600), EM);
    // 什么都没高亮时从头找：灰着的“Save as…”跳过，落在“Settings…”
    menu.key(Key::Char('s'));
    assert_eq!(menu.hot_label(), Some("Settings…"));
    // 唯一的一个：再按一次绕了一圈，还在它身上
    menu.key(Key::Char('s'));
    assert_eq!(menu.hot_label(), Some("Settings…"));
    // 不分大小写，从高亮项的下一行往后找
    menu.key(Key::Char('E'));
    assert_eq!(menu.hot_label(), Some("Edit"));
    menu.key(Key::Char('e'));
    assert_eq!(menu.hot_label(), Some("Exit"));
    menu.key(Key::Char('e'));
    assert_eq!(menu.hot_label(), Some("Edit"), "到底绕回开头");
    // 没有对上的：不动
    menu.key(Key::Char('z'));
    assert_eq!(menu.hot_label(), Some("Edit"));
    // 在子菜单里按，只在那一级里找
    menu.key(Key::Right);
    assert_eq!(menu.hot_label(), Some("Equalize"));
    menu.key(Key::Char('e'));
    assert_eq!(menu.hot_label(), Some("Emboss"));
    menu.key(Key::Char('s'));
    assert_eq!(
        menu.hot_label(),
        Some("Emboss"),
        "子菜单里没有 S 开头的，不会跳到上一级去"
    );
    assert_eq!(menu.key(Key::Enter), Outcome::Chosen(5));

    // 中文标签：字母对不上，不动也不出错；输入法打出的首字对得上
    let mut menu = open((50, 50), (800, 600));
    menu.key(Key::Char('o'));
    assert_eq!(menu.hot_label(), None);
    menu.key(Key::Char('退'));
    assert_eq!(menu.hot_label(), Some("退出"));
}

#[test]
fn a_tall_menu_in_a_short_window_scrolls_and_cut_off_rows_cannot_be_clicked() {
    // 窗口比整个菜单矮半行：最后一行只露出一半
    let m = Metrics::new(EM);
    let win = (
        400,
        open((10, 0), (400, 600)).levels[0].content_h + 2 * m.edge - m.item_h / 2,
    );
    let mut menu = open((10, 0), win);
    let l = &menu.levels[0];
    assert!(inside(l.rect, win), "菜单不超出窗口：{:?}", l.rect);
    assert!(l.max_scroll() > 0, "放不下，需要滚动");
    assert_eq!(l.scroll, 0);

    // 最后一行被裁掉了：露出的那一截也点不到
    let last = l.rows.len() - 1;
    assert!(!l.row_visible(last));
    let cut = l.row_rect(last);
    let y = cut.y + 2;
    assert!(l.rect.contains(cut.x + 5, y), "指针确实在菜单的可见区域里");
    assert_eq!(menu.mouse_up(cut.x + 5, y), Outcome::Stay);

    // 键盘走到最后一项：自动滚到看得见
    menu.key(Key::End);
    assert_eq!(menu.hot_label(), Some("退出"));
    assert!(menu.levels[0].row_visible(last));
    assert!(menu.levels[0].scroll > 0);
    let (x, y) = menu.center_of(0, last);
    assert_eq!(menu.mouse_up(x, y), Outcome::Chosen(7));

    // 滚轮：向上滚回顶，向下滚到底，都不越界
    let (x, y) = menu.center_of(0, 0);
    assert!(menu.wheel(x, y.max(menu.levels[0].rect.y + 3), 5.0));
    assert_eq!(menu.levels[0].scroll, 0);
    assert!(menu.wheel(x, menu.levels[0].rect.y + 3, -50.0));
    assert_eq!(menu.levels[0].scroll, menu.levels[0].max_scroll());
    // 指针不在菜单上：滚轮不归菜单
    assert!(!menu.wheel(399, win.1 - 1, 1.0));
}

#[test]
fn an_empty_or_all_greyed_menu_neither_panics_nor_selects_anything() {
    let mut menu = Menu::open(&[], (10, 10), (200, 100), EM);
    for k in [
        Key::Down,
        Key::Up,
        Key::Home,
        Key::End,
        Key::Right,
        Key::Left,
        Key::Enter,
    ] {
        assert_eq!(menu.key(k), Outcome::Stay);
    }
    assert_eq!(menu.key(Key::Escape), Outcome::Close);
    menu.mouse_move(12, 12);
    assert_eq!(menu.mouse_up(12, 12), Outcome::Stay);

    let greyed = [
        item(1, "甲", false),
        MenuEntry::Separator,
        item(2, "乙", false),
    ];
    let mut menu = Menu::open(&greyed, (10, 10), (200, 200), EM);
    assert_eq!(
        press_keys(&mut menu, &[Key::Down, Key::Down, Key::Enter]),
        Outcome::Stay
    );
    assert_eq!(menu.hot_label(), None);
}

#[test]
fn random_input_never_breaks_the_invariants() {
    // 一个确定的伪随机序列：键盘、鼠标、滚轮乱按，每一步之后检查不变量
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let keys = [
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Home,
        Key::End,
        Key::Enter,
        Key::Space,
        Key::Escape,
        Key::Tab,
        Key::Char('x'),
    ];
    for win in [(900, 600), (260, 120), (60, 40)] {
        let mut menu = open((next(win.0 as u64) as i32, next(win.1 as u64) as i32), win);
        for _ in 0..3000 {
            match next(4) {
                0 => {
                    if menu.key(keys[next(keys.len() as u64) as usize]) == Outcome::Close {
                        menu = open((next(win.0 as u64) as i32, next(win.1 as u64) as i32), win);
                    }
                }
                1 => {
                    menu.mouse_move(next(win.0 as u64) as i32, next(win.1 as u64) as i32);
                }
                2 => {
                    let _ = menu.mouse_up(next(win.0 as u64) as i32, next(win.1 as u64) as i32);
                }
                _ => {
                    let steps = next(7) as f32 - 3.0;
                    menu.wheel(next(win.0 as u64) as i32, next(win.1 as u64) as i32, steps);
                }
            }
            assert!(!menu.levels.is_empty());
            for (i, l) in menu.levels.iter().enumerate() {
                assert!(
                    inside(l.rect, win),
                    "{win:?}: 第 {i} 级跑出了窗口 {:?}",
                    l.rect
                );
                assert!((0..=l.max_scroll()).contains(&l.scroll), "{l:?}");
                assert!(l.hot.is_none_or(|h| h < l.rows.len()));
                assert_eq!(l.rows.len(), menu.level_nodes(i).len());
            }
        }
    }
}

#[test]
fn drawing_stays_inside_the_menus_and_survives_tiny_windows() {
    let mut text = Text::new();
    if !text.available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let (w, h) = (640usize, 420usize);
    let mut menu = open((30, 20), (w as i32, h as i32));
    hover(&mut menu, 0, 3);
    hover(&mut menu, 1, 2);
    hover(&mut menu, 2, 1);
    let mut buf = vec![0xFF000000u32; w * h];
    menu.draw(&mut Canvas::new(&mut buf, w, h), &mut text, EM);
    let lit = buf.iter().filter(|&&p| p != 0xFF000000).count();
    assert!(lit > 5000, "应画出三级菜单，只有 {lit} 个像素有内容");
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let near = menu.levels.iter().any(|l| {
                Rect::new(l.rect.x - 1, l.rect.y - 1, l.rect.w + 2, l.rect.h + 2).contains(x, y)
            });
            if !near {
                assert_eq!(
                    buf[y as usize * w + x as usize],
                    0xFF000000,
                    "({x},{y}) 在菜单外被画了"
                );
            }
        }
    }

    for (w, h, em) in [
        (1usize, 1usize, 14u32),
        (30, 20, 14),
        (200, 120, 10),
        (640, 480, 28),
    ] {
        let mut menu = Menu::open(
            &entries(),
            (w as i32 / 2, h as i32 / 3),
            (w as i32, h as i32),
            em,
        );
        for _ in 0..4 {
            menu.key(Key::Down);
            menu.key(Key::Right);
            let mut buf = vec![0xFF000000u32; w * h];
            menu.draw(&mut Canvas::new(&mut buf, w, h), &mut text, em);
        }
    }
}

#[test]
fn the_highlight_row_is_drawn_with_its_own_colour() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let (w, h) = (500usize, 300usize);
    let mut menu = open((20, 20), (w as i32, h as i32));
    let mut plain = vec![0xFF000000u32; w * h];
    menu.draw(&mut Canvas::new(&mut plain, w, h), &mut text, EM);
    hover(&mut menu, 0, 0);
    let mut lit = vec![0xFF000000u32; w * h];
    menu.draw(&mut Canvas::new(&mut lit, w, h), &mut text, EM);
    // 取行中间、字形上沿之上的一个点
    let sample =
        |buf: &[u32], row: Rect| buf[(row.y + 1) as usize * w + (row.x + row.w / 2) as usize];
    let hot = menu.levels[0].row_rect(0);
    assert_ne!(
        sample(&plain, hot),
        sample(&lit, hot),
        "悬停的行应换成高亮底色"
    );
    let other = menu.levels[0].row_rect(4);
    assert_eq!(sample(&plain, other), sample(&lit, other), "别的行不受影响");
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TestAct {
    Open,
    Save,
    RotateLeft,
    Tool(u8),
    Undo,
    Close,
}

fn actions() -> Vec<TestAct> {
    // Item ids start at 1: 1=open 2=save 3=rotate left 4=grayscale 5=invert 6=undo 7=quit.
    use TestAct as A;
    vec![
        A::Open,
        A::Save,
        A::RotateLeft,
        A::Tool(0),
        A::Tool(1),
        A::Undo,
        A::Close,
    ]
}

#[test]
fn the_snap_mirrors_rows_with_geometry_names_and_state() {
    let menu = open((20, 20), (800, 600));
    let snap = menu.snap(&actions());
    assert_eq!(snap.len(), 1, "nothing expanded: only the root level");
    let root = &snap[0];
    assert_eq!(root.parent_row, None);
    assert_eq!(root.hot, None, "freshly opened: nothing highlighted");
    // 五行里分隔线不进树：打开 / 另存为 / 编辑 / 退出
    assert_eq!(root.rows.len(), 4);
    let indices: Vec<usize> = root.rows.iter().map(|&(i, _)| i).collect();
    assert_eq!(
        indices,
        vec![0, 1, 3, 4],
        "the separator keeps its row skipped"
    );

    let MenuRow::Item {
        action,
        name,
        enabled,
        checked,
        rect,
    } = &root.rows[0].1
    else {
        panic!("row 0 is an item")
    };
    assert_eq!(*action, TestAct::Open);
    assert_eq!(name, "打开… O", "shortcut folds into the name");
    assert!(*enabled);
    assert!(!checked);
    // 几何是窗口坐标：菜单从 (20,20) 弹，第一行在菜单矩形里
    assert!(
        rect.0 >= 20 && rect.1 >= 20,
        "row rect in window coords: {rect:?}"
    );

    let MenuRow::Item { enabled, .. } = &root.rows[1].1 else {
        panic!("row 1 is an item")
    };
    assert!(!enabled, "另存为 is greyed");

    let MenuRow::Sub { expanded, .. } = &root.rows[2].1 else {
        panic!("row 3 is a submenu")
    };
    assert!(!expanded, "nothing hovered: the submenu is collapsed");
}

#[test]
fn an_expanded_submenu_adds_a_linked_level() {
    let mut menu = open((20, 20), (800, 600));
    hover(&mut menu, 0, 3); // 编辑
    let snap = menu.snap(&actions());
    assert_eq!(snap.len(), 2);
    assert_eq!(snap[1].parent_row, Some(3), "level 1 hangs off root row 3");
    let MenuRow::Sub { expanded, .. } = &snap[0].rows[2].1 else {
        panic!("row 3 is a submenu")
    };
    assert!(*expanded, "the hovered submenu reports expanded");

    // 编辑级：向左旋转 / 效果▸ / 撤销（带勾）——分隔线跳过
    let sub = &snap[1];
    assert_eq!(sub.rows.len(), 3);
    let MenuRow::Item { checked, name, .. } = &sub.rows[2].1 else {
        panic!("撤销 is an item")
    };
    assert!(*checked, "撤销 carries its checkmark");
    assert_eq!(name, "撤销 Ctrl+Z");

    // 再展开一级：效果
    hover(&mut menu, 1, 2);
    let snap = menu.snap(&actions());
    assert_eq!(snap.len(), 3);
    assert_eq!(
        snap[2].parent_row,
        Some(2),
        "level 2 hangs off level-1 row 2"
    );
    assert_eq!(snap[2].rows.len(), 2, "黑白 / 反色");
}

#[test]
fn the_hot_row_mirrors_keyboard_travel() {
    let mut menu = open((20, 20), (800, 600));
    press_keys(&mut menu, &[Key::Down]);
    let snap = menu.snap(&actions());
    assert_eq!(snap[0].hot, Some(0), "first selectable row is highlighted");
    press_keys(&mut menu, &[Key::Down]);
    let snap = menu.snap(&actions());
    assert_eq!(
        snap[0].hot,
        Some(3),
        "the step skips the greyed row and the separator, landing on 编辑"
    );
}

#[test]
fn rows_scrolled_out_of_view_are_not_extracted() {
    // 窗口矮到菜单要滚动：用高字体把菜单撑过窗口高
    let mut menu = Menu::open(&entries(), (5, 5), (300, 90), EM);
    press_keys(&mut menu, &[Key::End]); // 跳到末行，把前面的行滚出去
    let snap = menu.snap(&actions());
    let visible: Vec<usize> = snap[0].rows.iter().map(|&(i, _)| i).collect();
    assert!(
        visible.contains(&snap[0].hot.expect("hot row")),
        "the hot row is always visible (set_hot scrolls it into view)"
    );
    assert!(
        visible.len() < 4,
        "a scrolled menu hides rows: {visible:?} of 4 selectable"
    );
}
