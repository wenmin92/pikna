use super::*;

fn input(text: &str) -> Input {
    Input::new("注释", text, 20)
}

/// 文字、光标、选区三样一起看。
fn state(i: &Input) -> (&str, usize, Option<(usize, usize)>) {
    (i.text(), i.caret(), i.selection())
}

#[test]
fn a_new_box_holds_one_clean_line_with_the_caret_at_the_end() {
    let i = input("a\nb\t\u{7}c");
    assert_eq!(state(&i), ("a b c", 5, None));
    // \r\n 只算一个空格
    assert_eq!(input("第一行\r\n第二行").text(), "第一行 第二行");
    // 太长的截断，光标在截断之后的末尾；按字符数，不是字节数
    let i = Input::new("x", "字字字字", 3);
    assert_eq!(state(&i), ("字字字", 3, None));
    assert_eq!(Input::new("x", "", 3).len(), 0);
}

#[test]
fn typing_goes_in_at_the_caret_and_moves_it_on() {
    let mut i = input("海边");
    i.go(Move::Home, false);
    assert!(i.insert("拍于"));
    assert_eq!(state(&i), ("拍于海边", 2, None));
    i.go(Move::End, false);
    assert!(i.insert("😀!"));
    assert_eq!(state(&i), ("拍于海边😀!", 6, None));
    // 空的、全是控制字符的：什么也没写进去
    assert!(!i.insert(""));
    assert!(!i.insert("\u{1}\u{2}"));
    assert_eq!(i.text(), "拍于海边😀!");
}

#[test]
fn a_box_never_holds_more_than_its_capacity() {
    let mut i = Input::new("x", "abc", 5);
    assert!(i.insert("defgh"), "装得下的头两个字符还是写进去");
    assert_eq!(state(&i), ("abcde", 5, None));
    assert!(!i.insert("z"), "满了就一个也写不进");
    // 选区顶替之后腾出了地方，新字符照样装得下
    i.select_all();
    assert!(i.insert("12345678"));
    assert_eq!(i.text(), "12345");
    i.go(Move::Home, false);
    i.go(Move::Right, true);
    assert!(i.insert("a"));
    assert_eq!(i.text(), "a2345");
}

#[test]
fn backspace_and_delete_remove_one_whole_character() {
    let mut i = input("a字😀b");
    i.go(Move::Left, false);
    assert!(i.backspace());
    assert_eq!(state(&i), ("a字b", 2, None));
    assert!(i.delete());
    assert_eq!(state(&i), ("a字", 2, None));
    assert!(!i.delete(), "已经在末尾");
    i.go(Move::Home, false);
    assert!(!i.backspace(), "已经在开头");
    assert!(i.delete());
    assert_eq!(state(&i), ("字", 0, None));
    // 空框里按什么都不出事
    let mut empty = input("");
    assert!(!empty.backspace() && !empty.delete());
}

#[test]
fn the_caret_walks_by_characters_and_stops_at_both_ends() {
    let mut i = input("a字😀");
    i.go(Move::Left, false);
    assert_eq!(i.caret(), 2);
    i.go(Move::Home, false);
    i.go(Move::Left, false);
    assert_eq!(i.caret(), 0);
    i.go(Move::Right, false);
    assert_eq!(i.caret(), 1);
    i.go(Move::End, false);
    i.go(Move::Right, false);
    assert_eq!(i.caret(), 3);
}

#[test]
fn shift_extends_a_selection_and_plain_arrows_fold_it_up() {
    let mut i = input("拍于海边");
    i.go(Move::Home, false);
    i.go(Move::Right, true);
    i.go(Move::Right, true);
    assert_eq!(state(&i), ("拍于海边", 2, Some((0, 2))));
    // 往回扩到起点：选区没有了
    i.go(Move::Left, true);
    i.go(Move::Left, true);
    assert_eq!(state(&i), ("拍于海边", 0, None));
    // 向左扩选
    i.go(Move::End, false);
    i.go(Move::Left, true);
    assert_eq!(i.selection(), Some((3, 4)));
    i.go(Move::Home, true);
    assert_eq!(i.selection(), Some((0, 4)), "选区的一端留在原地");
    // 不按 Shift 的左右键：收起选区，光标落到对应的一端，不再多走一步
    i.go(Move::Right, false);
    assert_eq!(state(&i), ("拍于海边", 4, None));
    i.select_all();
    i.go(Move::Left, false);
    assert_eq!(state(&i), ("拍于海边", 0, None));
    // Home / End 不按 Shift：直接去开头、末尾
    i.select_all();
    i.go(Move::Home, false);
    assert_eq!(state(&i), ("拍于海边", 0, None));
}

#[test]
fn typing_and_deleting_act_on_the_selection_first() {
    let mut i = input("拍于海边");
    i.go(Move::Home, false);
    i.go(Move::Right, false);
    i.go(Move::Right, true);
    assert_eq!(i.selection(), Some((1, 2)));
    assert!(i.insert("在"));
    assert_eq!(state(&i), ("拍在海边", 2, None));
    i.go(Move::Home, true);
    assert!(i.backspace());
    assert_eq!(state(&i), ("海边", 0, None));
    i.select_all();
    assert!(i.delete());
    assert_eq!(state(&i), ("", 0, None));
    // 全选一个空框：没有选区可言
    i.select_all();
    assert_eq!(i.selection(), None);
}

#[test]
fn a_range_can_be_selected_so_that_typing_replaces_it() {
    let mut i = input("photo.jpg");
    i.select(0, 5);
    assert_eq!(state(&i), ("photo.jpg", 5, Some((0, 5))));
    assert_eq!(i.selected_text().as_deref(), Some("photo"));
    assert!(i.insert("海边"));
    assert_eq!(state(&i), ("海边.jpg", 2, None));

    // 越界的按文字长度截断，两头对调也一样；选不出东西就只是放光标
    i.select(3, 99);
    assert_eq!(state(&i), ("海边.jpg", 6, Some((3, 6))));
    i.select(4, 1);
    assert_eq!(i.selection(), Some((1, 4)));
    i.select(2, 2);
    assert_eq!(state(&i), ("海边.jpg", 2, None));
    input("").select(0, 5);
}

#[test]
fn setting_the_text_starts_over() {
    let mut i = input("旧的");
    i.select_all();
    i.set_preedit("jiu");
    i.set("新的\n文字");
    assert_eq!(state(&i), ("新的 文字", 5, None));
    assert_eq!(i.preedit(), "");
}

#[test]
fn what_the_input_method_is_composing_is_kept_apart_from_the_text() {
    let mut i = input("拍于");
    i.set_preedit("haibian\n");
    assert_eq!(i.preedit(), "haibian ");
    assert_eq!(i.text(), "拍于", "没定稿的不算正文");
    i.set_preedit("");
    assert_eq!(i.preedit(), "");
}

/// 每个字符 10 像素宽，从窗口横坐标 100 画起。
fn seen_by_the_painter(i: &Input, first: usize) {
    let bounds = (0..=i.len() as i32).map(|k| k * 10).collect();
    i.remember(bounds, first, 100);
}

#[test]
fn a_click_puts_the_caret_at_the_nearest_gap_between_characters() {
    let mut i = input("拍于海边");
    seen_by_the_painter(&i, 0);
    for (x, want) in [
        (0, 0),
        (100, 0),
        (104, 0),
        (106, 1),
        (113, 1),
        (117, 2),
        (127, 3),
        (136, 4),
        (400, 4),
    ] {
        i.select_all();
        i.click(x);
        assert_eq!(state(&i), ("拍于海边", want, None), "点在 {x}");
    }
}

#[test]
fn a_click_counts_from_the_first_character_that_was_drawn() {
    let mut i = input("拍于海边");
    // 文字滚过：画出来的第一个字是“海”，它的左边缘在 100
    seen_by_the_painter(&i, 2);
    i.click(100);
    assert_eq!(i.caret(), 2);
    i.click(111);
    assert_eq!(i.caret(), 3);
    i.click(60);
    assert_eq!(i.caret(), 0, "点在已经滚出去的区域左边：落在开头");
}

#[test]
fn a_click_that_cannot_be_placed_goes_to_the_end() {
    // 还没画过
    let mut fresh = input("拍于海边");
    fresh.go(Move::Home, false);
    fresh.click(105);
    assert_eq!(fresh.caret(), 4);
    // 画过之后文字变了：位置对不上
    let mut stale = input("拍于");
    seen_by_the_painter(&stale, 0);
    stale.insert("海边");
    stale.go(Move::Home, false);
    stale.click(100);
    assert_eq!(stale.caret(), 4);
    // 输入法正在编辑：画出来的比正文多一段
    let mut composing = input("拍于海边");
    seen_by_the_painter(&composing, 0);
    composing.set_preedit("x");
    composing.click(100);
    assert_eq!(composing.caret(), 4);
}

#[test]
fn dragging_pulls_a_selection_from_where_the_button_went_down() {
    let mut i = input("拍于海边");
    seen_by_the_painter(&i, 0);
    i.click(120);
    assert_eq!(state(&i), ("拍于海边", 2, None));
    i.drag_to(140);
    assert_eq!(state(&i), ("拍于海边", 4, Some((2, 4))));
    // 拖回去、越过按下的地方：选区翻到另一边，按下的地方始终是它的一端
    i.drag_to(110);
    assert_eq!(state(&i), ("拍于海边", 1, Some((1, 2))));
    // 回到按下的地方：没有选区
    i.drag_to(120);
    assert_eq!(state(&i), ("拍于海边", 2, None));
    // 拖到框外（滚出去的字也能选到）：位置照样从画出来的第一个字起算，两头封顶
    i.drag_to(900);
    assert_eq!(i.selection(), Some((2, 4)));
    i.drag_to(-500);
    assert_eq!(i.selection(), Some((0, 2)));
    // 再按一次，旧选区就收起，新的从新的地方拉起
    i.click(130);
    assert_eq!(state(&i), ("拍于海边", 3, None));
    i.drag_to(100);
    assert_eq!(i.selection(), Some((0, 3)));
}

#[test]
fn a_drag_that_cannot_be_placed_changes_nothing() {
    // 还没画过
    let mut fresh = input("拍于海边");
    fresh.drag_to(120);
    assert_eq!(state(&fresh), ("拍于海边", 4, None));
    // 输入法正在编辑：画出来的比正文多一段
    let mut composing = input("拍于海边");
    seen_by_the_painter(&composing, 0);
    composing.set_preedit("x");
    composing.drag_to(120);
    assert_eq!(state(&composing), ("拍于海边", 4, None));
}

#[test]
fn the_selected_text_is_read_by_characters_not_bytes() {
    let mut i = input("拍于😀海边");
    assert_eq!(i.selected_text(), None, "没有选区");
    i.go(Move::Home, false);
    i.go(Move::Right, false);
    i.go(Move::Right, false);
    // 光标走到 2：选中一个 emoji
    i.go(Move::Right, true);
    assert_eq!(i.selected_text().as_deref(), Some("😀"));
    i.go(Move::Right, true);
    assert_eq!(i.selected_text().as_deref(), Some("😀海"));
    // 反方向拉的选区取的也是同一段
    i.go(Move::End, false);
    i.go(Move::Left, true);
    i.go(Move::Left, true);
    assert_eq!(i.selected_text().as_deref(), Some("海边"));
    i.select_all();
    assert_eq!(i.selected_text().as_deref(), Some("拍于😀海边"));
    // 光标与另一端重合，就是没有选区
    i.go(Move::Home, false);
    i.go(Move::Right, true);
    i.go(Move::Left, true);
    assert_eq!(i.selected_text(), None);
    assert!(!i.remove_selection());
    // 取走选中的字（剪切）：光标落在原选区开头
    i.select_all();
    i.go(Move::Left, false);
    i.go(Move::Right, true);
    i.go(Move::Right, true);
    assert_eq!(i.selected_text().as_deref(), Some("拍于"));
    assert!(i.remove_selection());
    assert_eq!(state(&i), ("😀海边", 0, None));
}

#[test]
fn the_cache_of_what_was_drawn_does_not_make_two_boxes_differ() {
    let (a, b) = (input("同样"), input("同样"));
    seen_by_the_painter(&a, 0);
    assert_eq!(a, b);
    assert_eq!(a.clone(), a);
}

fn widths(chars: &[i32]) -> Vec<i32> {
    std::iter::once(0)
        .chain(chars.iter().scan(0, |acc, w| {
            *acc += w;
            Some(*acc)
        }))
        .collect()
}

#[test]
fn text_that_fits_is_drawn_whole_and_the_caret_follows_it() {
    let bounds = widths(&[10, 10, 10, 10]);
    for caret in 0..=4 {
        let w = visible(&bounds, caret, 100, 0);
        assert_eq!(
            w,
            Window {
                first: 0,
                last: 4,
                caret_x: caret as i32 * 10
            }
        );
    }
    // 刚好放满、光标在最后：光标自己要占的一个像素放不下，往左滚一个字符
    let w = visible(&bounds, 4, 40, 0);
    assert_eq!((w.first, w.last, w.caret_x), (1, 4, 30));
    // 光标不在最后，放得下就不滚
    let w = visible(&bounds, 3, 40, 0);
    assert_eq!((w.first, w.last, w.caret_x), (0, 4, 30));
}

#[test]
fn long_text_scrolls_so_that_the_caret_stays_in_view() {
    let bounds = widths(&[10; 30]);
    let w = visible(&bounds, 30, 105, 0);
    // 光标在末尾：从能让它露出来的第一个字符画起
    assert_eq!(w.last, 30);
    assert!(w.caret_x < 105 && w.caret_x >= 95, "{w:?}");
    assert_eq!(bounds[w.last] - bounds[w.first], w.caret_x);
    // 光标回到开头：又从头画
    let w = visible(&bounds, 0, 105, w.first);
    assert_eq!((w.first, w.caret_x), (0, 0));
    assert_eq!(w.last, 10, "框里放得下十个字符");
    // 光标从开头一下跳到中间（原先从头画的）：光标贴着右边缘
    let w = visible(&bounds, 20, 105, 0);
    assert_eq!(bounds[20] - bounds[w.first], w.caret_x);
    assert!(w.caret_x < 105 && w.caret_x >= 95);
    assert!(w.first <= 20 && 20 <= w.last);
}

#[test]
fn the_text_only_scrolls_when_the_caret_would_leave_the_box() {
    // 30 个字符、每个 10 像素宽，框里放得下十个（光标自己再占一个像素）
    let bounds = widths(&[10; 30]);
    let room = 105;
    // 原先画的是第 5 到第 15 个字符：光标在这中间怎么走，画面都不动
    for caret in 5..=15 {
        let w = visible(&bounds, caret, room, 5);
        assert_eq!((w.first, w.last), (5, 15), "光标在 {caret}");
        assert_eq!(w.caret_x, (caret as i32 - 5) * 10);
    }
    // 走出右边缘：只滚到刚好露出光标，光标贴着右边
    let w = visible(&bounds, 16, room, 5);
    assert_eq!((w.first, w.caret_x), (6, 100));
    // 走出左边缘：滚到光标贴着左边
    let w = visible(&bounds, 4, room, 5);
    assert_eq!((w.first, w.caret_x), (4, 0));
    // 一口气跳到很远的地方：同样是刚好露出来
    let w = visible(&bounds, 30, room, 5);
    assert_eq!(w.last, 30);
    assert!(w.caret_x >= 95 && w.caret_x < room);
    let w = visible(&bounds, 0, room, 20);
    assert_eq!((w.first, w.caret_x), (0, 0));
}

#[test]
fn a_shorter_text_does_not_leave_a_gap_on_the_right() {
    // 原先从第 20 个字符画起（共 30 个）；删到只剩 22 个，框里放得下十个：
    // 往回滚，让最后一个字符贴着右边缘，而不是右边空着一大块
    let bounds = widths(&[10; 22]);
    let w = visible(&bounds, 22, 105, 20);
    assert_eq!(w.last, 22);
    assert_eq!(
        w.first, 12,
        "光标在末尾，最后一个字符的右边只留光标那一个像素"
    );
    // 删到框里全放得下：从头画
    let bounds = widths(&[10; 5]);
    let w = visible(&bounds, 5, 105, 20);
    assert_eq!((w.first, w.last), (0, 5));
    // 光标在中间时同理：不会为了贴右边缘而把光标挤出去
    let bounds = widths(&[10; 22]);
    let w = visible(&bounds, 14, 105, 20);
    assert!(w.first <= 14 && 14 <= w.last, "{w:?}");
    assert!(w.first <= 12, "{w:?}");
}

#[test]
fn the_visible_part_always_holds_the_caret_whatever_the_widths() {
    // 宽窄不一的字符、各种框宽、每个光标位置：光标总在画出来的范围里，画出来的总不超出框
    let shapes: [&[i32]; 4] = [
        &[7, 14, 7, 14, 14, 7, 7, 7, 14, 14, 7, 14],
        &[14; 9],
        &[5],
        &[],
    ];
    for chars in shapes {
        let bounds = widths(chars);
        for room in [0, 1, 6, 14, 15, 40, 99, 500] {
            for caret in 0..=chars.len() + 2 {
                // 原先画的第一个字符不论在哪（甚至比文字还长）都一样
                for from in 0..=chars.len() + 2 {
                    let w = visible(&bounds, caret, room, from);
                    let c = caret.min(chars.len());
                    assert!(w.first <= w.last && w.last <= chars.len(), "{w:?}");
                    assert!(bounds[w.last] - bounds[w.first] <= room || w.first == w.last);
                    if room >= 1 {
                        assert!(
                            w.first <= c && c <= w.last,
                            "光标 {c} 在 {chars:?} 里、框宽 {room}、原先从 {from} 画起：{w:?}"
                        );
                        assert!(w.caret_x < room.max(1), "光标露在框外：{w:?}");
                    }
                    assert_eq!(w.caret_x, bounds[c] - bounds[w.first]);
                }
            }
        }
    }
}

#[test]
fn what_is_drawn_does_not_depend_on_where_it_was_drawn_from_when_nothing_has_to_move() {
    // 文字全放得下：不论原先从哪画起，都从头画
    let bounds = widths(&[10, 10, 10]);
    for from in 0..6 {
        for caret in 0..=3 {
            let w = visible(&bounds, caret, 100, from);
            assert_eq!(
                (w.first, w.last),
                (0, 3),
                "原先从 {from} 画起，光标 {caret}"
            );
        }
    }
}

#[test]
fn what_was_drawn_last_is_remembered_without_changing_what_the_box_is() {
    let (a, b) = (input("同样"), input("同样"));
    assert_eq!(a.first_shown(), 0, "没画过从头");
    a.scrolled_to(1);
    assert_eq!(a.first_shown(), 1);
    assert_eq!(a, b, "滚到哪里只是缓存，不算内容");
    assert_eq!(a.clone().first_shown(), 1);
}

/// 双击 `x` 处选中的词。
fn word_at(text: &str, x: i32) -> Option<String> {
    let mut i = input(text);
    seen_by_the_painter(&i, 0);
    i.select_word_at(x);
    i.selected_text()
}

/// 第 `k` 个字符的中间（每个字符 10 像素宽，从 100 画起）。
fn mid(k: i32) -> i32 {
    100 + k * 10 + 5
}

#[test]
fn a_double_click_selects_the_word_under_the_pointer() {
    let say = |x| word_at("hello world", x).unwrap();
    assert_eq!(say(mid(0)), "hello");
    assert_eq!(say(mid(3)), "hello");
    assert_eq!(say(mid(4)), "hello", "词的最后一个字符");
    assert_eq!(say(mid(5)), " ", "压在空格上选中那一串空格");
    assert_eq!(say(mid(6)), "world", "词的第一个字符");
    assert_eq!(say(mid(10)), "world");
    // 偏在两个字符的缝上，算压着的那个（缝左边的字符的右半边、右边的字符的左半边）
    assert_eq!(say(100 + 50), " ", "第 5 个字符的左边缘");
    assert_eq!(say(100 + 49), "hello");
    // 文字之外：取最靠近的那一头的词
    assert_eq!(say(0), "hello");
    assert_eq!(say(900), "world");
    // 选中之后光标落在词尾，可以接着 Shift+方向键扩选
    let mut i = input("hello world");
    seen_by_the_painter(&i, 0);
    i.select_word_at(mid(1));
    assert_eq!(state(&i), ("hello world", 5, Some((0, 5))));
}

#[test]
fn a_word_is_a_run_of_the_same_kind_of_characters() {
    // 字母、数字、下划线连成一个词；空白连在一起；别的标点只有同一个字符重复才连着
    assert_eq!(word_at("foo_bar9 x", mid(2)).unwrap(), "foo_bar9");
    assert_eq!(word_at("a   b", mid(2)).unwrap(), "   ");
    assert_eq!(word_at("a...b", mid(2)).unwrap(), "...");
    assert_eq!(word_at("(x)", mid(0)).unwrap(), "(");
    assert_eq!(word_at("(x)", mid(2)).unwrap(), ")");
    assert_eq!(word_at("a-b", mid(1)).unwrap(), "-");
    // 带重音的字母、希腊字母、西里尔字母、韩文都是字母
    assert_eq!(word_at("café Ωmega привет", mid(2)).unwrap(), "café");
    assert_eq!(word_at("café Ωmega привет", mid(6)).unwrap(), "Ωmega");
    assert_eq!(word_at("café Ωmega привет", mid(13)).unwrap(), "привет");
    assert_eq!(word_at("안녕하세요 world", mid(1)).unwrap(), "안녕하세요");
}

#[test]
fn chinese_and_japanese_split_where_the_kind_of_character_changes() {
    // 汉字连成一段（中文没有空格，只能断在标点、字母这类地方）
    assert_eq!(word_at("拍于海边abc日落，好", mid(1)).unwrap(), "拍于海边");
    assert_eq!(word_at("拍于海边abc日落，好", mid(5)).unwrap(), "abc");
    assert_eq!(word_at("拍于海边abc日落，好", mid(8)).unwrap(), "日落");
    assert_eq!(word_at("拍于海边abc日落，好", mid(9)).unwrap(), "，");
    assert_eq!(word_at("拍于海边abc日落，好", mid(10)).unwrap(), "好");
    // 日文：汉字、平假名、片假名各算一段，长音符跟着片假名，中点是分隔
    assert_eq!(word_at("東京タワーへ行く", mid(0)).unwrap(), "東京");
    assert_eq!(word_at("東京タワーへ行く", mid(4)).unwrap(), "タワー");
    assert_eq!(word_at("東京タワーへ行く", mid(5)).unwrap(), "へ");
    assert_eq!(word_at("東京タワーへ行く", mid(7)).unwrap(), "く");
    assert_eq!(word_at("アイ・ウ", mid(1)).unwrap(), "アイ");
    assert_eq!(word_at("アイ・ウ", mid(2)).unwrap(), "・");
    // 半角片假名、々
    assert_eq!(word_at("ｱｲｳ", mid(1)).unwrap(), "ｱｲｳ");
    assert_eq!(word_at("人々の", mid(1)).unwrap(), "人々");
    // emoji 一个一个选
    assert_eq!(
        word_at("a😀😀b", mid(1)).unwrap(),
        "😀😀",
        "同一个字符重复的算一段"
    );
    assert_eq!(word_at("a😀🙂b", mid(1)).unwrap(), "😀");
}

#[test]
fn a_double_click_that_cannot_be_placed_falls_back_to_a_plain_click() {
    // 框是空的：什么也选不中
    let mut empty = input("");
    seen_by_the_painter(&empty, 0);
    empty.select_word_at(mid(0));
    assert_eq!(state(&empty), ("", 0, None));
    // 还没画过：光标落到末尾，不选
    let mut fresh = input("hello world");
    fresh.go(Move::Home, false);
    fresh.select_word_at(120);
    assert_eq!(state(&fresh), ("hello world", 11, None));
    // 输入法正在编辑
    let mut composing = input("hello world");
    seen_by_the_painter(&composing, 0);
    composing.set_preedit("x");
    composing.select_word_at(mid(1));
    assert_eq!(composing.selection(), None);
}

#[test]
fn a_double_click_counts_from_the_first_character_that_was_drawn() {
    // 文字滚过：画出来的第一个字符是第 6 个（w），它的左边缘在 100
    let mut i = input("hello world");
    seen_by_the_painter(&i, 6);
    i.select_word_at(mid(1));
    assert_eq!(i.selected_text().as_deref(), Some("world"));
    // 点在已经滚出去的区域：照同样的尺子量，落在被滚走的字上
    i.select_word_at(100 - 45);
    assert_eq!(i.selected_text().as_deref(), Some("hello"));
}

#[test]
fn dragging_past_the_edge_moves_the_free_end_by_characters() {
    let mut i = input("拍于海边");
    // 光标在末尾，往左拉：另一端留在原来的地方
    assert!(i.drag_by(-2));
    assert_eq!(state(&i), ("拍于海边", 2, Some((2, 4))));
    assert!(i.drag_by(-1));
    assert_eq!(i.selection(), Some((1, 4)));
    // 拉过头：封顶在开头，再拉没有变化
    assert!(i.drag_by(-9));
    assert_eq!(state(&i), ("拍于海边", 0, Some((0, 4))));
    assert!(!i.drag_by(-1));
    // 反方向：越过原来的地方，选区翻到另一边
    assert!(i.drag_by(5));
    assert_eq!(state(&i), ("拍于海边", 4, None), "回到按下的地方就没有选区");
    assert!(!i.drag_by(1), "已经在末尾");
    assert!(!i.drag_by(0));
    // 从中间起拉：往右也封顶
    i.go(Move::Home, false);
    i.go(Move::Right, false);
    assert!(i.drag_by(100));
    assert_eq!(state(&i), ("拍于海边", 4, Some((1, 4))));
}

#[test]
fn the_kinds_of_characters_are_told_apart() {
    for (c, want) in [
        ('a', Kind::Word),
        ('Z', Kind::Word),
        ('7', Kind::Word),
        ('_', Kind::Word),
        ('é', Kind::Word),
        ('한', Kind::Word),
        (' ', Kind::Space),
        ('\u{3000}', Kind::Space),
        ('汉', Kind::Han),
        ('々', Kind::Han),
        ('\u{20000}', Kind::Han),
        ('ひ', Kind::Hiragana),
        ('ア', Kind::Katakana),
        ('ー', Kind::Katakana),
        ('ｱ', Kind::Katakana),
        ('・', Kind::Mark('・')),
        ('，', Kind::Mark('，')),
        ('!', Kind::Mark('!')),
        ('😀', Kind::Mark('😀')),
    ] {
        assert_eq!(kind(c), want, "{c:?}");
    }
}
