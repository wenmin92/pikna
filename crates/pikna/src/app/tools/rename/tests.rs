use std::path::{Path, PathBuf};

use super::*;
use crate::ui::form::{Key, Mods};

/// 打开目标在当前文件夹里、就叫这个名字的文件的改名面板。
fn open_named(name: &str) -> Tool {
    open(Path::new(name))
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

/// Ctrl+A：把框里的字全部选中。
fn select_all(tool: &mut Tool) {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let ev = tool.form.key(Key::Char('a'), ctrl);
    tool.on_event(ev);
}

fn name_box(tool: &Tool) -> &str {
    tool.form.input(NAME)
}

fn note(tool: &Tool) -> String {
    match tool.form.field(NOTE) {
        Some(Field::Lead(t)) => t.clone(),
        _ => panic!("提示行丢了"),
    }
}

/// 回车确认：面板交出要改的文件与要改成的名字；交不出（名字不能用）是 `None`。
fn confirmed(tool: &mut Tool) -> Option<(PathBuf, String)> {
    match press(tool, Key::Enter) {
        Outcome::Rename { target, name } => Some((target, name)),
        _ => None,
    }
}

/// 回车确认后只要名字（多数断言不关心目标）。
fn confirmed_name(tool: &mut Tool) -> Option<String> {
    confirmed(tool).map(|(_, name)| name)
}

#[test]
fn opens_with_the_name_filled_in_and_nothing_to_confirm() {
    let mut tool = open_named("photo.jpg");
    assert_eq!(name_box(&tool), "photo.jpg");
    assert_eq!(note(&tool), "");
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(confirmed(&mut tool), None, "没改就没什么可确认的");
}

#[test]
fn typing_replaces_the_part_before_the_extension_and_keeps_the_extension() {
    let mut tool = open_named("photo.jpg");
    type_in(&mut tool, "海边");
    assert_eq!(name_box(&tool), "海边.jpg");
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("海边.jpg"));
}

#[test]
fn a_name_without_an_extension_is_selected_whole() {
    let mut tool = open_named("scan");
    type_in(&mut tool, "page1");
    assert_eq!(name_box(&tool), "page1");
    // 隐藏文件的点不是扩展名的开头
    let mut hidden = open_named(".thumb");
    type_in(&mut hidden, "x.png");
    assert_eq!(name_box(&hidden), "x.png");
}

#[test]
fn a_refused_name_is_explained_and_cannot_be_confirmed() {
    let mut tool = open_named("photo.jpg");
    type_in(&mut tool, "a/b");
    assert_eq!(name_box(&tool), "a/b.jpg");
    assert_eq!(note(&tool), "名字里不能有“/”");
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(confirmed(&mut tool), None);

    // 删到没有：名字是空的
    select_all(&mut tool);
    press(&mut tool, Key::Backspace);
    assert_eq!(note(&tool), "名字不能是空的");
    assert_eq!(confirmed(&mut tool), None);

    // 改成一个能用的，提示就消失、按钮回来
    type_in(&mut tool, "ok.jpg");
    assert_eq!(note(&tool), "");
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("ok.jpg"));
}

#[test]
fn whitespace_around_the_name_is_dropped_before_it_is_handed_over() {
    let mut tool = open_named("photo.jpg");
    select_all(&mut tool);
    type_in(&mut tool, "  new name.jpg \t");
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("new name.jpg"));

    // 只多了两头的空白不算改了名
    let mut same = open_named("photo.jpg");
    select_all(&mut same);
    type_in(&mut same, " photo.jpg ");
    assert_eq!(confirmed_name(&mut same), None);
}

#[test]
fn changing_only_the_case_counts_as_a_new_name() {
    let mut tool = open_named("photo.jpg");
    select_all(&mut tool);
    type_in(&mut tool, "PHOTO.jpg");
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("PHOTO.jpg"));
}

#[test]
fn a_name_that_would_hide_the_file_from_the_list_is_allowed_with_a_warning() {
    let mut tool = open_named("photo.jpg");
    select_all(&mut tool);
    type_in(&mut tool, "photo.txt");
    assert!(note(&tool).contains("看不到"), "{}", note(&tool));
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("photo.txt"));

    // 换成别的图像格式，没什么好提醒的
    select_all(&mut tool);
    type_in(&mut tool, "photo.PNG");
    assert_eq!(note(&tool), "");

    // 本来就不是列表认得的名字：改完还是看不到，提醒也没意义
    let mut odd = open_named("scan");
    type_in(&mut odd, "scan2");
    assert_eq!(note(&odd), "");
    assert_eq!(confirmed_name(&mut odd).as_deref(), Some("scan2"));
}

#[test]
fn escape_and_the_cancel_button_close_the_panel() {
    let mut tool = open_named("photo.jpg");
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
    let mut tool = open_named("photo.jpg");
    assert!(matches!(
        tool.on_event(Event::Button("cancel")),
        Outcome::Close
    ));
}

#[test]
fn a_failure_stays_on_the_panel_until_the_name_is_edited() {
    let mut tool = open_named("photo.jpg");
    type_in(&mut tool, "taken");
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("taken.jpg"));

    show_failure(&mut tool.form, "这个文件夹里已经有叫“taken.jpg”的文件了");
    assert!(note(&tool).contains("已经有"), "{}", note(&tool));
    // 名字还在框里，按钮也还能按：用户可以原样再试一次
    assert_eq!(name_box(&tool), "taken.jpg");
    assert_eq!(confirmed_name(&mut tool).as_deref(), Some("taken.jpg"));

    // 一改字，旧的失败原因就作废，提示按新名字重算
    press(&mut tool, Key::Backspace);
    assert_eq!(name_box(&tool), "take.jpg");
    assert_eq!(note(&tool), "");
}

#[test]
fn the_outcome_carries_the_file_the_panel_was_opened_for() {
    let at = Path::new("photos").join("photo.jpg");
    let mut tool = open(&at);
    // 框里与“原名称”里只有文件的名字，不带路径
    assert_eq!(name_box(&tool), "photo.jpg");
    type_in(&mut tool, "海边");
    let (target, name) = confirmed(&mut tool).expect("能改的名字该交得出去");
    assert_eq!(target, at, "目标是打开面板时那张，不随后面的状态漂移");
    assert_eq!(name, "海边.jpg");
}
