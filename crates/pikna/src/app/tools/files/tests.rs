use std::path::PathBuf;

use super::*;
use crate::i18n::{with_lang, Lang};
use crate::ui::form::{Key, Mods};

const SAMPLE: [&str; 6] = [
    "Cat-01.jpg",
    "cat-02.png",
    "Dog-01.jpg",
    "holiday cat.webp",
    "IMG_0001.heic",
    "Notes.txt.png",
];

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

/// 正看着第三张（`Dog-01.jpg`）时打开面板。
fn sample() -> Tool {
    open(names(&SAMPLE), 2)
}

fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods::default());
    tool.on_event(ev)
}

/// 往名字框里键入（和输入法交来定稿的字一样的路）。
fn type_in(tool: &mut Tool, text: &str) {
    let ev = tool.form.insert_text(text);
    tool.on_event(ev);
}

fn files(tool: &Tool) -> &State {
    match &tool.state {
        super::super::State::Files(s) => s,
        _ => panic!("开的不是文件列表"),
    }
}

/// 列表里现在列着的各行的名字。
fn listed(tool: &Tool) -> Vec<String> {
    match tool.form.field(LIST) {
        Some(Field::List(l)) => l.items.iter().map(|i| i.name.clone()).collect(),
        other => panic!("第 {LIST} 项不是列表：{other:?}"),
    }
}

fn hints(tool: &Tool) -> Vec<String> {
    match tool.form.field(LIST) {
        Some(Field::List(l)) => l.items.iter().map(|i| i.hint.clone()).collect(),
        other => panic!("第 {LIST} 项不是列表：{other:?}"),
    }
}

fn status_line(tool: &Tool) -> String {
    match tool.form.field(STATUS) {
        Some(Field::Text(t)) => t.clone(),
        other => panic!("状态行丢了：{other:?}"),
    }
}

/// 回车：面板决定转到第几项；没有决定转（没有可选的）是 `None`。
fn confirmed(tool: &mut Tool) -> Option<usize> {
    match press(tool, Key::Enter) {
        Outcome::Goto(index) => Some(index),
        _ => None,
    }
}

#[test]
fn the_box_is_read_as_everything_a_position_or_a_few_words() {
    assert_eq!(parse(""), Query::All);
    assert_eq!(parse("   "), Query::All);
    // 只写了 # 还没写数字：不筛
    assert_eq!(parse("#"), Query::All);
    assert_eq!(parse(" # "), Query::All);
    assert_eq!(parse("#12"), Query::Position(12));
    assert_eq!(parse("# 12 "), Query::Position(12));
    assert_eq!(parse("#007"), Query::Position(7));
    // 数得放不下：什么也对不上，而不是 panic 或绕回去
    assert_eq!(parse("#99999999999999999999999999"), Query::Position(0));
    // # 后面不全是数字：就是名字里的字
    assert_eq!(parse("#abc"), Query::Terms(vec!["#abc".to_string()]));
    assert_eq!(parse("#12a"), Query::Terms(vec!["#12a".to_string()]));
    // 空格隔开、不分大小写
    assert_eq!(
        parse("  Cat   JPG "),
        Query::Terms(vec!["cat".to_string(), "jpg".to_string()])
    );
}

fn folded() -> Vec<String> {
    SAMPLE.iter().map(|n| n.to_lowercase()).collect()
}

#[test]
fn matching_keeps_the_order_ignores_case_and_wants_every_word() {
    let folded = folded();
    assert_eq!(matching(&folded, &Query::All), vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(matching(&folded, &parse("CAT")), vec![0, 1, 3]);
    assert_eq!(matching(&folded, &parse("cat 02")), vec![1]);
    assert_eq!(matching(&folded, &parse("02 cat")), vec![1], "词的先后不论");
    assert_eq!(matching(&folded, &parse("jpg")), vec![0, 2]);
    assert_eq!(matching(&folded, &parse("png")), vec![1, 5]);
    assert_eq!(matching(&folded, &parse("cat dog")), Vec::<usize>::new());
    // 名字中间也行，不只是开头
    assert_eq!(matching(&folded, &parse("liday")), vec![3]);
    // 位置：从 1 数起，数到头为止
    assert_eq!(matching(&folded, &parse("#1")), vec![0]);
    assert_eq!(matching(&folded, &parse("#6")), vec![5]);
    assert_eq!(matching(&folded, &parse("#7")), Vec::<usize>::new());
    assert_eq!(matching(&folded, &parse("#0")), Vec::<usize>::new());
    assert_eq!(matching(&[], &Query::All), Vec::<usize>::new());
}

#[test]
fn matching_folds_case_for_every_script_not_just_ascii() {
    let folded = vec!["Ärger.PNG".to_lowercase(), "Привет.jpg".to_lowercase()];
    assert_eq!(matching(&folded, &parse("ÄRGER")), vec![0]);
    assert_eq!(matching(&folded, &parse("привет")), vec![1]);
    assert_eq!(matching(&folded, &parse("ПРИВЕТ")), vec![1]);
}

#[test]
fn the_status_line_says_how_many_are_left_and_never_grows_past_one_line() {
    assert_eq!(status(&Query::All, "", 6, 6), "共 6 张");
    assert_eq!(status(&parse("cat"), "cat", 3, 6), "筛出 3 张（共 6 张）");
    assert_eq!(status(&parse("#3"), "#3", 1, 6), "第 3 张（共 6 张）");
    assert_eq!(status(&parse("#9"), "#9", 0, 6), "没有第 9 张（共 6 张）");
    assert_eq!(
        status(&parse("zzz"), "zzz", 0, 6),
        "没有名字里带“zzz”的（共 6 张）"
    );
    // 很长的词只引用前面一段，状态行才不会折成两行
    let long = "abcdefghijklmnopqrstuvwxyz";
    let line = status(&parse(long), long, 0, 6);
    assert!(line.contains("abcdefghij…"), "{line}");
    assert!(!line.contains("abcdefghijk"), "{line}");
}

#[test]
fn it_opens_listing_everything_with_the_current_picture_selected() {
    let tool = sample();
    assert_eq!(listed(&tool), SAMPLE.to_vec());
    assert_eq!(hints(&tool), ["1", "2", "3", "4", "5", "6"]);
    assert_eq!(tool.form.selected(LIST), 2);
    assert_eq!(status_line(&tool), "共 6 张");
    assert_eq!(tool.form.title(), "文件列表");
    // 键盘一开始就在名字框里：打开就能键入
    assert_eq!(tool.form.focused(), Some(QUERY));
    assert_eq!(tool.form.button_enabled("go"), Some(true));
    assert_eq!(files(&tool).current, 2);
}

#[test]
fn enter_straight_away_goes_to_the_picture_that_is_already_shown() {
    let mut tool = sample();
    assert_eq!(confirmed(&mut tool), Some(2));
}

#[test]
fn typing_filters_the_list_and_selects_the_first_match() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    assert_eq!(
        listed(&tool),
        ["Cat-01.jpg", "cat-02.png", "holiday cat.webp"]
    );
    // 右边的序号还是它们在整个列表里的序号
    assert_eq!(hints(&tool), ["1", "2", "4"]);
    assert_eq!(tool.form.selected(LIST), 0);
    assert_eq!(status_line(&tool), "筛出 3 张（共 6 张）");
    // 回车去的是最靠前的那一张，认的是它在整个列表里的位置
    assert_eq!(confirmed(&mut tool), Some(0));
    // 再多写几个字，只剩一张
    type_in(&mut tool, " 02");
    assert_eq!(listed(&tool), ["cat-02.png"]);
    assert_eq!(confirmed(&mut tool), Some(1));
    // 筛到后面的：第四张
    let mut other = sample();
    type_in(&mut other, "holiday");
    assert_eq!(confirmed(&mut other), Some(3));
}

#[test]
fn going_to_a_row_picked_by_the_arrow_keys_uses_its_place_in_the_whole_list() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    // 名字框里的上下键挪动列表（见 `steer`）：选到第三行，也就是整个列表里的第四张
    for _ in 0..2 {
        let ev = tool.steer(Key::Down, Mods::default()).unwrap();
        tool.on_event(ev);
    }
    assert_eq!(tool.form.selected(LIST), 2);
    assert_eq!(confirmed(&mut tool), Some(3));
}

#[test]
fn a_hash_and_a_number_pick_that_position_directly() {
    let mut tool = sample();
    type_in(&mut tool, "#5");
    assert_eq!(listed(&tool), ["IMG_0001.heic"]);
    assert_eq!(status_line(&tool), "第 5 张（共 6 张）");
    assert_eq!(confirmed(&mut tool), Some(4));
    // 超出范围：没有可转的，回车什么也不做，“转到”灰着
    type_in(&mut tool, "9");
    assert_eq!(listed(&tool), Vec::<String>::new());
    assert_eq!(status_line(&tool), "没有第 59 张（共 6 张）");
    assert_eq!(tool.form.button_enabled("go"), Some(false));
    assert_eq!(confirmed(&mut tool), None);
}

#[test]
fn nothing_matching_leaves_nothing_to_go_to_and_deleting_brings_the_list_back() {
    let mut tool = sample();
    type_in(&mut tool, "zzz");
    assert_eq!(listed(&tool), Vec::<String>::new());
    assert_eq!(status_line(&tool), "没有名字里带“zzz”的（共 6 张）");
    assert_eq!(tool.form.button_enabled("go"), Some(false));
    assert_eq!(confirmed(&mut tool), None);
    // 退格删光：列表回来，“转到”也回来
    for _ in 0..3 {
        press(&mut tool, Key::Backspace);
    }
    assert_eq!(listed(&tool), SAMPLE.to_vec());
    assert_eq!(tool.form.button_enabled("go"), Some(true));
    assert_eq!(status_line(&tool), "共 6 张");
}

#[test]
fn clearing_the_box_selects_the_picture_being_viewed_again() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    assert_eq!(tool.form.selected(LIST), 0);
    for _ in 0..3 {
        press(&mut tool, Key::Backspace);
    }
    assert_eq!(tool.form.selected(LIST), 2);
    assert_eq!(confirmed(&mut tool), Some(2));
}

#[test]
fn esc_clears_the_words_first_and_only_then_closes() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Stay));
    assert_eq!(tool.form.input(QUERY), "");
    assert_eq!(listed(&tool), SAMPLE.to_vec());
    assert_eq!(tool.form.selected(LIST), 2, "清掉词之后回到正看着的那一张");
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
}

#[test]
fn esc_closes_at_once_when_the_focus_is_not_in_the_box() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    // Tab 把焦点带到列表上：这时 Esc 就是关面板，不是清词
    press(&mut tool, Key::Tab);
    assert_eq!(tool.form.focused(), Some(LIST));
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
}

#[test]
fn the_close_button_closes_even_with_words_in_the_box() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    // 点按钮时焦点已经在按钮上
    tool.form.focus_on(3);
    assert!(matches!(
        tool.on_event(Event::Button("close")),
        Outcome::Close
    ));
}

#[test]
fn the_go_button_goes_to_the_selected_row() {
    let mut tool = sample();
    type_in(&mut tool, "png");
    press(&mut tool, Key::Tab);
    press(&mut tool, Key::Down);
    assert_eq!(tool.form.selected(LIST), 1);
    assert!(matches!(
        tool.on_event(Event::Button("go")),
        Outcome::Goto(5)
    ));
}

#[test]
fn a_very_long_list_is_filtered_without_trouble() {
    let many: Vec<String> = (0..20_000).map(|i| format!("IMG_{i:05}.jpg")).collect();
    let mut tool = open(many, 15_000);
    assert_eq!(tool.form.selected(LIST), 15_000);
    type_in(&mut tool, "img_0123");
    assert_eq!(listed(&tool).len(), 10);
    assert_eq!(confirmed(&mut tool), Some(1230));
    let mut other = open((0..20_000).map(|i| format!("IMG_{i:05}.jpg")).collect(), 0);
    type_in(&mut other, "#20000");
    assert_eq!(confirmed(&mut other), Some(19_999));
}

#[test]
fn an_empty_list_opens_harmlessly() {
    let mut tool = open(Vec::new(), 0);
    assert_eq!(listed(&tool), Vec::<String>::new());
    assert_eq!(confirmed(&mut tool), None);
    type_in(&mut tool, "x");
    assert_eq!(confirmed(&mut tool), None);
}

#[test]
fn the_arrow_keys_in_the_box_move_the_list_and_leave_the_focus_in_the_box() {
    let mut tool = sample();
    assert_eq!(tool.form.selected(LIST), 2);
    let down = tool.steer(Key::Down, Mods::default());
    assert_eq!(down, Some(Event::Changed(LIST)));
    assert_eq!(tool.form.selected(LIST), 3);
    assert_eq!(tool.form.focused(), Some(QUERY), "焦点还在名字框里");
    let up = tool.steer(Key::Up, Mods::default());
    assert_eq!(up, Some(Event::Changed(LIST)));
    assert_eq!(tool.form.selected(LIST), 2);
    // 页键、到头不动
    assert_eq!(
        tool.steer(Key::PageDown, Mods::default()),
        Some(Event::Changed(LIST))
    );
    assert_eq!(tool.form.selected(LIST), 5);
    assert_eq!(tool.steer(Key::Down, Mods::default()), Some(Event::None));
    assert_eq!(tool.form.selected(LIST), 5);
    assert_eq!(
        tool.steer(Key::PageUp, Mods::default()),
        Some(Event::Changed(LIST))
    );
    assert_eq!(tool.form.selected(LIST), 0);
    // 接着键入，进的还是名字框
    type_in(&mut tool, "dog");
    assert_eq!(tool.form.input(QUERY), "dog");
    assert_eq!(listed(&tool), ["Dog-01.jpg"]);
}

#[test]
fn steering_leaves_alone_everything_that_is_not_an_arrow_key_in_the_box() {
    let mut tool = sample();
    for key in [Key::Left, Key::Right, Key::Home, Key::End, Key::Char('a')] {
        assert_eq!(tool.steer(key, Mods::default()), None, "{key:?}");
    }
    // 带着 Ctrl 或 Alt 的是快捷键，不归它
    for mods in [
        Mods {
            ctrl: true,
            ..Mods::default()
        },
        Mods {
            alt: true,
            ..Mods::default()
        },
    ] {
        assert_eq!(tool.steer(Key::Down, mods), None, "{mods:?}");
    }
    assert_eq!(tool.form.selected(LIST), 2, "什么都没挪");
    // 焦点在列表上：列表自己就认上下键，用不着借
    press(&mut tool, Key::Tab);
    assert_eq!(tool.form.focused(), Some(LIST));
    assert_eq!(tool.steer(Key::Down, Mods::default()), None);
    // 别的面板不受影响
    let mut rename = super::super::rename::open(std::path::Path::new("photo.jpg"));
    assert_eq!(rename.steer(Key::Down, Mods::default()), None);
}

#[test]
fn a_double_click_on_a_row_goes_there_and_nothing_else_does() {
    let tool = sample();
    assert!(tool.double_click_acts(Some((LIST, 0))));
    assert!(tool.double_click_acts(Some((LIST, 5))));
    // 名字框、按钮、滚动条或标题（压着的不是部件）：不转
    assert!(!tool.double_click_acts(Some((QUERY, 0))));
    assert!(!tool.double_click_acts(Some((3, 0))));
    assert!(!tool.double_click_acts(None));
    // 别的面板里双击不触发
    let rename = super::super::rename::open(std::path::Path::new("photo.jpg"));
    assert!(!rename.double_click_acts(Some((LIST, 0))));
}

#[test]
fn clicking_a_row_selects_it_and_a_double_click_would_confirm_that_one() {
    let mut tool = sample();
    type_in(&mut tool, "cat");
    tool.form.layout(900, 700, 14);
    let at = |tool: &Tool, k: usize| -> (i32, i32) {
        let rect = tool.form.rect();
        // 列表在名字框之下，一行一行往下排：用部件查询找到第 k 行
        for y in rect.y..rect.bottom() {
            for x in (rect.x..rect.right()).step_by(7) {
                if tool.form.part_at(x, y) == Some((LIST, k)) {
                    return (x, y);
                }
            }
        }
        panic!("找不到第 {k} 行");
    };
    let (x, y) = at(&tool, 1);
    let part = tool.form.part_at(x, y);
    assert!(tool.double_click_acts(part));
    let ev = tool.form.mouse_down_n(x, y, 1);
    tool.on_event(ev);
    tool.form.mouse_up(x, y);
    assert_eq!(tool.form.selected(LIST), 1);
    // 第二下按在同一处：什么都没再变，由 `App` 补上“转到”
    let part = tool.form.part_at(x, y);
    assert!(tool.double_click_acts(part));
    let ev = tool.form.mouse_down_n(x, y, 2);
    tool.on_event(ev);
    assert!(matches!(
        tool.on_event(Event::Button("go")),
        Outcome::Goto(1)
    ));
}

#[test]
fn the_names_are_the_file_names_and_the_paths_inside_an_archive() {
    let file = Source::File(PathBuf::from("photos").join("2024").join("beach.jpg"));
    assert_eq!(name_of(&file), "beach.jpg");
    let entry = Source::Entry {
        archive: PathBuf::from("album.zip"),
        name: "day1/beach.jpg".to_string(),
    };
    assert_eq!(name_of(&entry), "day1/beach.jpg");
}

#[test]
fn the_status_line_reads_in_english_too() {
    with_lang(Lang::En, || {
        assert_eq!(status(&Query::All, "", 6, 6), "Total: 6");
        assert_eq!(status(&parse("cat"), "cat", 3, 6), "Showing 3 of 6");
        assert_eq!(status(&parse("#3"), "#3", 1, 6), "Image 3 of 6");
        assert_eq!(status(&parse("#9"), "#9", 0, 6), "No image #9 (total: 6)");
        assert_eq!(
            status(&parse("zzz"), "zzz", 0, 6),
            "No name contains “zzz” (total: 6)"
        );
    });
}
