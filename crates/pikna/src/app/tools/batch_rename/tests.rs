use std::fs;
use std::path::PathBuf;

use super::*;
use crate::i18n::{with_lang, Lang};
use crate::ui::form::layout::text_width;
use crate::ui::form::{Key, Mods};

const NAMES: [&str; 3] = ["IMG_0001.jpg", "IMG_0002.jpg", "holiday.png"];

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| PathBuf::from("pics").join(name))
        .collect()
}

fn opened(names: &[&str], others: &[&str], rule: &Rule, undoable: Option<usize>) -> Tool {
    let others = others.iter().map(|name| name.to_string()).collect();
    open(paths(names), others, rule, undoable, false)
}

/// 三个文件，规则是默认的（名字原样不动）。
fn fresh() -> Tool {
    opened(&NAMES, &[], &Rule::default(), None)
}

fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods::default());
    tool.on_event(ev)
}

fn type_in(tool: &mut Tool, text: &str) {
    for c in text.chars() {
        press(tool, Key::Char(c));
    }
}

/// 在某个框里键入（先把焦点挪过去，框里原有的字之后接着写）。
fn type_into(tool: &mut Tool, field: usize, text: &str) {
    tool.form.focus_on(field);
    type_in(tool, text);
}

/// 调了数字框或选择框：交给面板处理（真窗口里这一步是表单报出来的）。
fn changed(tool: &mut Tool, field: usize) -> Outcome {
    tool.on_event(Event::Changed(field))
}

fn rows(tool: &Tool) -> Vec<(String, String)> {
    match tool.form.field(LIST) {
        Some(Field::List(l)) => l
            .items
            .iter()
            .map(|item| (item.name.clone(), item.hint.clone()))
            .collect(),
        other => panic!("第 {LIST} 项不是列表：{other:?}"),
    }
}

fn dimmed(tool: &Tool) -> Vec<bool> {
    match tool.form.field(LIST) {
        Some(Field::List(l)) => l.items.iter().map(|item| item.dim).collect(),
        other => panic!("第 {LIST} 项不是列表：{other:?}"),
    }
}

fn selected_row(tool: &Tool) -> usize {
    tool.form.selected(LIST)
}

fn new_names(tool: &Tool) -> Vec<String> {
    rows(tool).into_iter().map(|(name, _)| name).collect()
}

fn status(tool: &Tool) -> String {
    match tool.form.field(STATUS) {
        Some(Field::Text(t)) => t.clone(),
        other => panic!("状态行丢了：{other:?}"),
    }
}

/// 提示区的话（去掉凑行数用的空行）。
fn note(tool: &Tool) -> String {
    match tool.form.field(NOTE) {
        Some(Field::Lead(t)) => t
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        other => panic!("提示行丢了：{other:?}"),
    }
}

fn note_lines(tool: &Tool) -> usize {
    match tool.form.field(NOTE) {
        Some(Field::Lead(t)) => t.lines().count(),
        other => panic!("提示行丢了：{other:?}"),
    }
}

fn can_confirm(tool: &Tool) -> bool {
    tool.form.button_enabled("ok") == Some(true)
}

/// 回车确认：面板交出要做的改名；交不出（有问题、没有要改的）是 `None`。
fn confirmed(tool: &mut Tool) -> Option<Vec<batch::Move>> {
    match press(tool, Key::Enter) {
        Outcome::BatchRename(moves) => Some(moves),
        _ => None,
    }
}

fn times_read(tool: &Tool) -> bool {
    match &tool.state {
        super::super::State::BatchRename(state) => state.times_read,
        _ => panic!("不是批量重命名面板"),
    }
}

/// 一个独占的临时文件夹，用完即删。
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("pikna-batchpanel-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn add(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, name).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn opens_with_the_configured_rule_filled_in() {
    let rule = Rule {
        pattern: "photo-{n}".into(),
        find: "IMG".into(),
        replace: "X".into(),
        start: 5,
        digits: 2,
        ext: ExtCase::Upper,
    };
    let tool = opened(&NAMES, &[], &rule, None);
    assert_eq!(tool.form.input(PATTERN), "photo-{n}");
    assert_eq!(tool.form.input(FIND), "IMG");
    assert_eq!(tool.form.input(REPLACE), "X");
    assert_eq!(tool.form.number(START), 5);
    assert_eq!(tool.form.number(DIGITS), 2);
    assert_eq!(tool.form.selected(EXT), 2);
    // 预览一打开就按这条规则排好了
    assert_eq!(
        new_names(&tool),
        ["photo-05.JPG", "photo-06.JPG", "photo-07.PNG"]
    );
    assert!(can_confirm(&tool));
}

#[test]
fn the_default_rule_changes_nothing_so_there_is_nothing_to_confirm() {
    let mut tool = fresh();
    assert_eq!(new_names(&tool), NAMES);
    assert_eq!(dimmed(&tool), [true, true, true]);
    assert!(rows(&tool).iter().all(|(_, hint)| hint == "不变"));
    assert_eq!(status(&tool), "共 3 个：名字都不用改");
    assert!(!can_confirm(&tool));
    assert_eq!(note(&tool), "");
    assert!(confirmed(&mut tool).is_none(), "没有要改的就没什么可确认的");
}

#[test]
fn the_pattern_is_selected_so_typing_replaces_it() {
    let mut tool = fresh();
    type_in(&mut tool, "trip-{n}");
    assert_eq!(tool.form.input(PATTERN), "trip-{n}");
}

#[test]
fn typing_a_pattern_previews_the_new_names_and_lets_the_rename_go_ahead() {
    let mut tool = fresh();
    type_in(&mut tool, "trip-{n}");
    assert_eq!(
        rows(&tool),
        [
            ("trip-001.jpg".to_string(), "← IMG_0001.jpg".to_string()),
            ("trip-002.jpg".to_string(), "← IMG_0002.jpg".to_string()),
            ("trip-003.png".to_string(), "← holiday.png".to_string()),
        ]
    );
    assert_eq!(dimmed(&tool), [false, false, false]);
    assert_eq!(status(&tool), "共 3 个：改 3 个，不变 0 个");
    assert!(can_confirm(&tool));

    let moves = confirmed(&mut tool).expect("预览没有问题，回车就该交出改名");
    assert_eq!(
        moves,
        [
            (
                PathBuf::from("pics").join("IMG_0001.jpg"),
                PathBuf::from("pics").join("trip-001.jpg")
            ),
            (
                PathBuf::from("pics").join("IMG_0002.jpg"),
                PathBuf::from("pics").join("trip-002.jpg")
            ),
            (
                PathBuf::from("pics").join("holiday.png"),
                PathBuf::from("pics").join("trip-003.png")
            ),
        ]
    );
}

#[test]
fn files_that_keep_their_names_are_left_out_of_the_moves() {
    let mut tool = fresh();
    // 只有 IMG_ 开头的变：holiday.png 的名字不含“IMG_”，原样不动
    type_into(&mut tool, FIND, "IMG_");
    assert_eq!(new_names(&tool), ["0001.jpg", "0002.jpg", "holiday.png"]);
    assert_eq!(dimmed(&tool), [false, false, true]);
    assert_eq!(status(&tool), "共 3 个：改 2 个，不变 1 个");
    assert_eq!(confirmed(&mut tool).map(|moves| moves.len()), Some(2));
}

#[test]
fn find_replace_numbers_and_extension_case_follow_the_boxes() {
    let mut tool = fresh();
    type_in(&mut tool, "{name}-{n}");
    type_into(&mut tool, FIND, "IMG_");
    type_into(&mut tool, REPLACE, "pic");
    assert_eq!(
        new_names(&tool),
        ["pic0001-001.jpg", "pic0002-002.jpg", "holiday-003.png"]
    );

    tool.form.set_number(START, 10);
    changed(&mut tool, START);
    tool.form.set_number(DIGITS, 4);
    changed(&mut tool, DIGITS);
    assert_eq!(
        new_names(&tool),
        ["pic0001-0010.jpg", "pic0002-0011.jpg", "holiday-0012.png"]
    );

    tool.form.set_selected(EXT, 2);
    changed(&mut tool, EXT);
    assert_eq!(
        new_names(&tool),
        ["pic0001-0010.JPG", "pic0002-0011.JPG", "holiday-0012.PNG"]
    );
    tool.form.set_selected(EXT, 1);
    changed(&mut tool, EXT);
    assert_eq!(new_names(&tool)[0], "pic0001-0010.jpg");
}

#[test]
fn a_badly_written_pattern_is_explained_and_cannot_be_confirmed() {
    let mut tool = fresh();
    type_in(&mut tool, "{oops}");
    assert_eq!(status(&tool), "共 3 个：模板写得不对");
    assert!(note(&tool).contains("{oops}"), "{}", note(&tool));
    assert!(!can_confirm(&tool));
    assert!(confirmed(&mut tool).is_none());
    // 预览退回原名，暗着，不留着上一回算出来的新名字
    assert_eq!(new_names(&tool), NAMES);
    assert_eq!(dimmed(&tool), [true, true, true]);

    // 改对了，提示就消失、按钮回来
    select_all(&mut tool);
    type_in(&mut tool, "{n}");
    assert_eq!(note(&tool), "");
    assert!(can_confirm(&tool));
    assert_eq!(new_names(&tool), ["001.jpg", "002.jpg", "003.png"]);
}

/// Ctrl+A：把框里的字全部选中。
fn select_all(tool: &mut Tool) {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let ev = tool.form.key(Key::Char('a'), ctrl);
    tool.on_event(ev);
}

#[test]
fn one_problem_stops_the_whole_batch_and_the_preview_points_at_it() {
    let names = ["a.jpg", "b.jpg", "c.jpg"];
    // 文件夹里另有一个叫 c-1.jpg 的东西（不在这一批里）
    let mut tool = opened(&names, &["c-1.jpg"], &Rule::default(), None);
    type_in(&mut tool, "{name}-1");
    assert_eq!(status(&tool), "共 3 个：1 个有问题，有问题就一个也不改");
    assert!(note(&tool).starts_with("“c.jpg”："), "{}", note(&tool));
    assert!(!can_confirm(&tool));
    assert!(confirmed(&mut tool).is_none(), "有问题就不交出任何改名");
    // 预览停在有问题的那一行
    assert_eq!(selected_row(&tool), 2);
    assert_eq!(new_names(&tool), ["a-1.jpg", "b-1.jpg", "c-1.jpg"]);
}

#[test]
fn two_files_wanting_the_same_name_are_both_flagged() {
    let mut tool = opened(&["a.jpg", "b.jpg"], &[], &Rule::default(), None);
    type_in(&mut tool, "same");
    assert_eq!(status(&tool), "共 2 个：2 个有问题，有问题就一个也不改");
    assert!(!can_confirm(&tool));
    assert_eq!(selected_row(&tool), 0);
}

#[test]
fn the_modified_time_is_only_read_once_the_pattern_uses_it() {
    let dir = Dir::new("times");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    let mut tool = open(vec![a, b], Vec::new(), &Rule::default(), None, false);
    assert!(!times_read(&tool), "默认的模板用不着修改时间，不去读");
    type_in(&mut tool, "{n}");
    assert!(!times_read(&tool));

    select_all(&mut tool);
    type_in(&mut tool, "{date}-{n}");
    assert!(times_read(&tool));
    let names = new_names(&tool);
    assert!(
        names[0].starts_with("20") && names[0].ends_with("-001.jpg") && names[0].len() == 16,
        "{names:?}"
    );
    assert!(names[1].ends_with("-002.jpg"), "{names:?}");
    assert!(can_confirm(&tool));
}

#[test]
fn a_date_that_cannot_be_read_is_a_problem_with_a_reason() {
    // 这些文件根本不存在，读不出修改时间
    let mut tool = fresh();
    type_in(&mut tool, "{date}");
    assert!(times_read(&tool));
    assert_eq!(status(&tool), "共 3 个：3 个有问题，有问题就一个也不改");
    assert!(note(&tool).contains("修改时间"), "{}", note(&tool));
    assert!(!can_confirm(&tool));
    // 不用日期了就没事
    select_all(&mut tool);
    type_in(&mut tool, "{n}");
    assert!(can_confirm(&tool));
}

#[test]
fn the_close_button_and_escape_close_the_panel() {
    let mut tool = fresh();
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
    let mut tool = fresh();
    assert!(matches!(
        tool.on_event(Event::Button("close")),
        Outcome::Close
    ));
}

#[test]
fn the_undo_button_is_there_only_when_there_is_something_to_undo() {
    let mut tool = opened(&NAMES, &[], &Rule::default(), Some(12));
    assert_eq!(tool.form.button_enabled("undo"), Some(true));
    assert!(matches!(
        tool.on_event(Event::Button("undo")),
        Outcome::BatchUndo
    ));

    let without = fresh();
    assert_eq!(without.form.button_enabled("undo"), None);
}

#[test]
fn a_failure_stays_on_the_panel_until_the_rule_is_edited() {
    let mut tool = fresh();
    type_in(&mut tool, "t-{n}");
    assert!(confirmed(&mut tool).is_some());

    show_failure(
        &mut tool.form,
        "“IMG_0002.jpg”改不成“t-002.jpg”：文件正被别的程序占用着。已经改了的都退回了原来的名字",
    );
    assert!(note(&tool).contains("占用着"), "{}", note(&tool));
    // 规则还在框里，按钮也还能按：用户可以原样再试一次
    assert_eq!(tool.form.input(PATTERN), "t-{n}");
    assert!(confirmed(&mut tool).is_some());

    // 一改字，旧的失败原因就作废，提示按新规则重算
    press(&mut tool, Key::Backspace);
    assert_eq!(tool.form.input(PATTERN), "t-{n");
    assert!(!note(&tool).contains("占用着"));
}

#[test]
fn the_note_area_keeps_one_height_whatever_it_says() {
    let mut tool = fresh();
    assert_eq!(note_lines(&tool), NOTE_LINES);
    type_in(&mut tool, "{oops}");
    assert_eq!(note_lines(&tool), NOTE_LINES);
    let long = "很长的一句话".repeat(60);
    show_failure(&mut tool.form, &long);
    assert_eq!(note_lines(&tool), NOTE_LINES);
    assert!(note(&tool).ends_with('…'), "太长的话要用省略号收尾");
    // 短的话也凑足行数
    assert_eq!(padded("").lines().count(), NOTE_LINES);
    assert_eq!(padded("一句").lines().count(), NOTE_LINES);
}

#[test]
fn the_fixed_texts_fit_the_panel() {
    let room = WIDTH_EM - 4.0;
    let em = |s: &str| text_width(s, 100) as f32 / 100.0;
    assert!(em(HELP_TEXT.tr()) <= room, "{}", em(HELP_TEXT.tr()));
    // 数字再大，状态行也放得下
    let worst = "共 99999 个：99999 个有问题，有问题就一个也不改";
    assert!(em(worst) <= room, "{}", em(worst));
    let usual = "共 99999 个：改 99999 个，不变 99999 个";
    assert!(em(usual) <= room, "{}", em(usual));
}

#[test]
fn the_status_line_and_the_undo_button_read_in_english_too() {
    with_lang(Lang::En, || {
        let tool = fresh();
        assert_eq!(status(&tool), "Total 3: no names need changing");
        let mut tool = fresh();
        type_in(&mut tool, "x{n}");
        assert_eq!(status(&tool), "Total 3: 3 to rename, 0 unchanged");
        // 撤销按钮上的数量分单复数
        let one = opened(&NAMES, &[], &Rule::default(), Some(1));
        let many = opened(&NAMES, &[], &Rule::default(), Some(3));
        let label = |tool: &Tool| {
            tool.form
                .dump()
                .lines()
                .find(|line| line.contains("Undo last rename"))
                .map(str::to_string)
                .unwrap_or_default()
        };
        assert!(
            label(&one).contains("Undo last rename (1 file)"),
            "{}",
            label(&one)
        );
        assert!(
            label(&many).contains("Undo last rename (3 files)"),
            "{}",
            label(&many)
        );
    });
}

#[test]
fn a_selection_batch_counts_say_selected() {
    // 画廊里喂进来的选区：状态行的计数照实说“选中的”，不说“共”
    let tool = open(
        vec![PathBuf::from("pics/a.png"), PathBuf::from("pics/b.png")],
        Vec::new(),
        &Rule::default(),
        None,
        true,
    );
    let text = status(&tool);
    assert!(text.contains("选中"), "{text}");
    assert!(text.contains('2'), "{text}");
    assert!(!text.contains('共'), "{text}");
    // 文件夹模式照旧
    let tool = open(
        vec![PathBuf::from("pics/a.png"), PathBuf::from("pics/b.png")],
        Vec::new(),
        &Rule::default(),
        None,
        false,
    );
    let text = status(&tool);
    assert!(text.contains('共'), "{text}");
    assert!(!text.contains("选中"), "{text}");
}
