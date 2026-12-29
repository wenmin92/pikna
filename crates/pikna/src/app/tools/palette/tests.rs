use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::keymap::FIXED;
use crate::ui::form::{Key, Mods};

/// 有图、有文件、有别的图可翻：几乎所有命令都能用。
fn busy_look() -> Look {
    Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        can_navigate: true,
        can_pin: true,
        ..Look::default()
    }
}

fn tool_spec(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.to_string(),
        run: "gimp %f".to_string(),
        key: None,
        line: 1,
    }
}

fn open_with(look: &Look, tools: &[ToolSpec], recent: Vec<Action>) -> Tool {
    open(entries(look, &Keymap::defaults(), tools), recent)
}

fn sample() -> Tool {
    open_with(&busy_look(), &[], Vec::new())
}

fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods::default());
    tool.on_event(ev)
}

fn type_in(tool: &mut Tool, text: &str) {
    let ev = tool.form.insert_text(text);
    tool.on_event(ev);
}

fn palette(tool: &Tool) -> &State {
    match &tool.state {
        super::super::State::Palette(s) => s,
        _ => panic!("开的不是命令面板"),
    }
}

/// 列表里现在列着的各项（名称、右边的补充文字、是不是标题、是不是灰的）。
fn listed(tool: &Tool) -> Vec<(String, String, bool, bool)> {
    match tool.form.field(LIST) {
        Some(Field::List(l)) => l
            .items
            .iter()
            .map(|i| (i.name.clone(), i.hint.clone(), i.heading, i.dim))
            .collect(),
        other => panic!("第 {LIST} 项不是列表：{other:?}"),
    }
}

/// 列出的命令名称（不含标题行），按列表里的先后。
fn names(tool: &Tool) -> Vec<String> {
    listed(tool)
        .into_iter()
        .filter(|(_, _, heading, _)| !heading)
        .map(|(name, ..)| name)
        .collect()
}

/// 列表里选中的那一行对着的命令。
fn selected_action(tool: &Tool) -> Option<Action> {
    palette(tool)
        .selected_entry(&tool.form)
        .map(|entry| entry.action)
}

fn detail(tool: &Tool) -> String {
    match tool.form.field(DETAIL) {
        Some(Field::Text(t)) => t.clone(),
        other => panic!("说明区丢了：{other:?}"),
    }
}

#[test]
fn every_command_in_the_table_is_listed_exactly_once() {
    let entries = entries(&busy_look(), &Keymap::defaults(), &[]);
    for &action in FIXED {
        let count = entries.iter().filter(|e| e.action == action).count();
        assert_eq!(
            count,
            1,
            "{}（{}）列了 {count} 次",
            action.name(),
            action.about()
        );
    }
    for e in &entries {
        assert!(
            !e.title.trim().is_empty(),
            "{}：名称是空的",
            e.action.name()
        );
        assert!(
            e.title.chars().count() <= 20,
            "{}：名称太长了：{}",
            e.action.name(),
            e.title
        );
    }
}

#[test]
fn the_names_tell_commands_apart() {
    let entries = entries(&busy_look(), &Keymap::defaults(), &[]);
    let mut seen: Vec<(&str, Action)> = Vec::new();
    for e in &entries {
        // 同名的命令在列表里分不开：连名称带组一起看也不能撞
        if let Some((_, other)) = seen.iter().find(|(t, _)| *t == e.title) {
            panic!(
                "“{}”重名了：{} 与 {}",
                e.title,
                other.name(),
                e.action.name()
            );
        }
        seen.push((&e.title, e.action));
    }
}

#[test]
fn titles_are_cut_from_the_description_unless_the_whole_thing_is_short() {
    assert_eq!(title_of("上一张"), "上一张");
    assert_eq!(title_of("翻页顺序：按名称排"), "翻页顺序：按名称排");
    assert_eq!(
        title_of("翻页顺序：随机（每按一次重新洗牌）"),
        "翻页顺序：随机"
    );
    assert_eq!(
        title_of("透视校正（拖四个角，把拍歪的建筑、文档拉正）"),
        "透视校正"
    );
    assert_eq!(
        title_of("导出全部帧：把动画的每一帧各存成一个 PNG，放进所选文件夹"),
        "导出全部帧"
    );
    // 括号里的是补充：短句也要去掉
    assert_eq!(title_of("平移到最上边（长图从头看起）"), "平移到最上边");
    assert_eq!(title_of("降噪（中值滤波）"), "降噪");
    // 没有可切的地方：整句
    assert_eq!(
        title_of("这是一句没有任何标点而且相当长的说明文字"),
        "这是一句没有任何标点而且相当长的说明文字"
    );
}

#[test]
fn a_description_does_not_repeat_the_name_it_starts_with() {
    // “标题：详情”：名称取的是标题，详情才是名称没说到的
    assert_eq!(
        beyond_name(
            "上一个文件夹",
            "上一个文件夹：跳到同级的上一个装着图像的文件夹"
        ),
        "跳到同级的上一个装着图像的文件夹"
    );
    // 整句就是名称：没有可补充的
    assert_eq!(beyond_name("放大", "放大"), "");
    assert_eq!(beyond_name("翻页顺序：按名称排", "翻页顺序：按名称排"), "");
    // 名称是另起的短名，同说明的开头对不上：原样
    assert_eq!(
        beyond_name("适应窗口 / 实际大小", "适应窗口，再按一次回到实际大小"),
        "适应窗口，再按一次回到实际大小"
    );
    // 名称后面跟的不是冒号、逗号、分号（括号、接着的字）：不动
    assert_eq!(beyond_name("降噪", "降噪（中值滤波）"), "降噪（中值滤波）");
    assert_eq!(beyond_name("放大", "放大到固定比例"), "放大到固定比例");
    // 英文：详情单拎出来，首字母大写
    assert_eq!(
        beyond_name(
            "Previous folder",
            "Previous folder: jump to the previous sibling folder"
        ),
        "Jump to the previous sibling folder"
    );
    assert_eq!(
        beyond_name("Sort order: by name", "Sort order: by name"),
        ""
    );
}

#[test]
fn it_opens_with_the_commands_grouped_and_a_command_selected() {
    let tool = sample();
    let rows = listed(&tool);
    // 第一行是组标题，选中的是它下面的第一条命令
    assert!(rows[0].2, "第一行是标题：{rows:?}");
    assert_eq!(rows[0].0, "翻页与排序");
    assert_eq!(selected_action(&tool), Some(Action::Prev));
    assert_eq!(tool.form.title(), "命令面板");
    assert_eq!(tool.form.focused(), Some(QUERY), "打开就能键入");
    // 每个组一个标题，组的先后就是命令表里的先后
    let headings: Vec<&str> = rows.iter().filter(|r| r.2).map(|r| r.0.as_str()).collect();
    let expected: Vec<&str> = GROUPS.iter().map(|(g, _)| g.tr()).collect();
    assert_eq!(headings, expected);
    // 没有最近用过的，就没有那一栏
    assert!(!headings.contains(&"最近用过"));
}

#[test]
fn the_shortcut_is_written_at_the_right_of_each_row() {
    let tool = sample();
    let rows = listed(&tool);
    let hint_of = |name: &str| -> String {
        rows.iter()
            .find(|r| r.0 == name)
            .unwrap_or_else(|| panic!("没有“{name}”：{rows:?}"))
            .1
            .clone()
    };
    assert_eq!(
        hint_of("命令面板"),
        Keymap::defaults().hint(Action::Palette).unwrap()
    );
    // 主修饰键各平台的写法不同（Ctrl 或 Cmd），Shift 与 P 是一样的
    let palette_hint = hint_of("命令面板");
    assert!(
        palette_hint.contains("Shift") && palette_hint.ends_with('P'),
        "{palette_hint}"
    );
    assert_eq!(
        hint_of("裁剪"),
        Keymap::defaults().hint(Action::Crop).unwrap()
    );
    assert_eq!(
        hint_of("导出全部帧"),
        Keymap::defaults().hint(Action::ExportFrames).unwrap()
    );
    // 取消了默认键的命令右边是空的
    let mut problems = Vec::new();
    let unbound = Keymap::configured(
        &[crate::config::Binding {
            trigger: "Mod+Shift+E".to_string(),
            command: String::new(),
            line: 1,
        }],
        &[],
        &mut problems,
        crate::keymap::Preset::Vieas,
    );
    assert!(problems.is_empty());
    let u_entries = entries(&Look::default(), &unbound, &[]);
    let u_tool = open(u_entries, Vec::new());
    let u_rows = listed(&u_tool);
    let u_hint = u_rows
        .iter()
        .find(|r| r.0 == "导出全部帧")
        .unwrap()
        .1
        .as_str();
    assert_eq!(u_hint, "");
}

#[test]
fn a_rebound_shortcut_is_shown_instead_of_the_default() {
    let mut problems = Vec::new();
    let keymap = Keymap::configured(
        &[crate::config::Binding {
            trigger: "Ctrl+Alt+K".to_string(),
            command: "crop".to_string(),
            line: 3,
        }],
        &[],
        &mut problems,
        crate::keymap::Preset::Vieas,
    );
    assert!(problems.is_empty(), "{problems:?}");
    let tool = open(entries(&busy_look(), &keymap, &[]), Vec::new());
    let crop = listed(&tool)
        .into_iter()
        .find(|r| r.0 == "裁剪")
        .expect("有裁剪");
    assert!(crop.1.contains("Alt+K"), "{crop:?}");
}

#[test]
fn recent_commands_come_first_in_their_own_section_and_are_not_listed_twice() {
    let tool = open_with(
        &busy_look(),
        &[],
        vec![Action::Crop, Action::Settings, Action::Print],
    );
    let rows = listed(&tool);
    assert!(rows[0].2 && rows[0].0 == "最近用过", "{:?}", &rows[..5]);
    assert_eq!(
        names(&tool)[..3],
        ["裁剪", "设置", "打印"],
        "最近用过的按先后排"
    );
    assert_eq!(
        selected_action(&tool),
        Some(Action::Crop),
        "回车就是再来一次"
    );
    // 在后面的组里不再出现
    for name in ["裁剪", "设置", "打印"] {
        let count = rows.iter().filter(|r| r.0 == name && !r.2).count();
        assert_eq!(count, 1, "{name} 列了 {count} 次");
    }
}

#[test]
fn only_a_handful_of_recent_commands_are_shown() {
    let many = vec![
        Action::Crop,
        Action::Resize,
        Action::Undo,
        Action::Redo,
        Action::Print,
        Action::Settings,
        Action::Help,
    ];
    let tool = open_with(&busy_look(), &[], many);
    let rows = listed(&tool);
    let head = rows.iter().position(|r| r.2 && r.0 == "最近用过").unwrap();
    let next_heading = rows.iter().skip(head + 1).position(|r| r.2).unwrap();
    assert_eq!(next_heading, RECENT_SHOWN);
}

#[test]
fn typing_filters_by_name_description_command_name_group_and_key() {
    let mut tool = sample();
    // 名称
    type_in(&mut tool, "裁剪");
    assert_eq!(names(&tool)[0], "裁剪");
    assert_eq!(selected_action(&tool), Some(Action::Crop));
    // 命令名（配置文件里的写法）
    let mut by_command = sample();
    type_in(&mut by_command, "rotate-left");
    assert_eq!(selected_action(&by_command), Some(Action::RotateLeft));
    // 组名：“滤镜与调色”这一组的命令都在里面
    let mut by_group = sample();
    type_in(&mut by_group, "滤镜与调色");
    let listed_names = names(&by_group);
    assert!(
        listed_names.contains(&"锐化".to_string()),
        "{listed_names:?}"
    );
    assert!(
        !listed_names.contains(&"裁剪".to_string()),
        "{listed_names:?}"
    );
    // 按键：另存为的键（不分大小写；Windows、Linux 上是 Ctrl+S，macOS 上是 Cmd+S，所以按这个平台上的写法键入）
    let save_key = Keymap::defaults().hint(Action::Save).unwrap();
    let mut by_key = sample();
    type_in(&mut by_key, &save_key.to_uppercase());
    assert!(
        names(&by_key).contains(&"另存为".to_string()),
        "{:?}",
        names(&by_key)
    );
    // 说明里的字：垃圾桶的名字只在删除的说明里（macOS 上叫废纸篓，照平台取）
    let mut by_about = sample();
    type_in(&mut by_about, crate::platform::trash::trash_name());
    assert!(
        names(&by_about).contains(&"删除".to_string()),
        "{:?}",
        names(&by_about)
    );
}

#[test]
fn every_word_has_to_match_and_their_order_does_not_matter() {
    let mut tool = sample();
    type_in(&mut tool, "向左 旋转");
    assert!(names(&tool).contains(&"向左旋转".to_string()));
    let mut again = sample();
    type_in(&mut again, "旋转 向左");
    assert_eq!(names(&tool), names(&again));
    // 多一个对不上的词：什么也不剩
    type_in(&mut tool, " zzzz");
    assert!(names(&tool).is_empty());
    assert_eq!(selected_action(&tool), None);
    assert!(detail(&tool).starts_with("没有对得上的命令"));
    assert_eq!(tool.form.button_enabled("go"), Some(false));
}

#[test]
fn a_name_that_starts_with_the_word_beats_one_that_only_contains_it() {
    let mut tool = sample();
    type_in(&mut tool, "放大");
    let found = names(&tool);
    assert_eq!(found[0], "放大", "名称正好是它的排第一：{found:?}");
    // 说明里才有“放大”的排得靠后（比如“适应窗口”的说明不会写它，但“导航”之类可能有）
    let first_other = found
        .iter()
        .position(|n| n != "放大")
        .unwrap_or(found.len());
    assert!(first_other >= 1);
}

#[test]
fn the_filter_ignores_case_and_surrounding_spaces() {
    let mut tool = sample();
    type_in(&mut tool, "  CROP  ");
    assert_eq!(selected_action(&tool), Some(Action::Crop));
}

#[test]
fn unavailable_commands_are_listed_but_dimmed_and_say_why() {
    // 没有图：改图、缩放都用不了
    let mut tool = open_with(&Look::default(), &[], Vec::new());
    let rows = listed(&tool);
    let crop = rows.iter().find(|r| r.0 == "裁剪").unwrap();
    assert!(crop.3, "裁剪灰着：{crop:?}");
    let open_row = rows.iter().find(|r| r.0 == "打开").unwrap();
    assert!(!open_row.3, "打开随时能用");
    // 选中灰着的命令：说明里写原因，“执行”灰着，回车什么也不做
    type_in(&mut tool, "裁剪");
    assert_eq!(selected_action(&tool), Some(Action::Crop));
    assert!(
        detail(&tool).contains("现在不能用：还没有打开图像"),
        "{}",
        detail(&tool)
    );
    assert_eq!(tool.form.button_enabled("go"), Some(false));
    assert!(matches!(press(&mut tool, Key::Enter), Outcome::Stay));
}

#[test]
fn the_reason_from_the_interface_is_used_when_there_is_one() {
    // 只有一张图：“文件列表”灰着，界面上本来就有这句解释
    let look = Look {
        can_navigate: false,
        ..busy_look()
    };
    let mut tool = open_with(&look, &[], Vec::new());
    type_in(&mut tool, "file-list");
    assert_eq!(selected_action(&tool), Some(Action::FileList));
    assert!(
        detail(&tool).contains("这里只有一张图，没有别的可转到"),
        "{}",
        detail(&tool)
    );
}

#[test]
fn a_command_without_a_message_of_its_own_gets_one_that_fits_its_condition() {
    let look = Look {
        can_navigate: false,
        ..busy_look()
    };
    assert!(why_not(Action::Next, &look).contains("只有一张图"));
    assert!(why_not(Action::Slideshow, &look).contains("只有一张图"));
    assert!(why_not(Action::Undo, &busy_look()).contains("撤销"));
    assert!(why_not(Action::Redo, &busy_look()).contains("重做"));
    assert!(why_not(Action::Pause, &busy_look()).contains("不是动画"));
    let document = Look {
        animated: true,
        paged: true,
        ..busy_look()
    };
    assert!(why_not(Action::Pause, &document).contains("多页文档"));
    let pasted = Look {
        has_file: false,
        loose_file: false,
        ..busy_look()
    };
    assert!(why_not(Action::Convert, &pasted).contains("粘贴来的图"));
    assert!(why_not(Action::Delete, &pasted).contains("独立文件"));
    let fullscreen = Look {
        fullscreen_on: true,
        ..busy_look()
    };
    assert!(why_not(Action::CenterWindow, &fullscreen).contains("全屏"));
}

#[test]
fn no_unavailable_command_is_left_with_only_the_unspecific_reason() {
    // 各种常见的处境：每种处境里灰着的命令，说明里都得是具体的原因
    let busy = Look {
        tool_count: 1,
        ..busy_look()
    };
    let situations = [
        ("没有图", Look::default()),
        ("寻常的一张图", busy),
        (
            "只有一张图",
            Look {
                can_navigate: false,
                ..busy
            },
        ),
        (
            "粘贴来的图",
            Look {
                has_file: false,
                loose_file: false,
                ..busy
            },
        ),
        (
            "压缩包里的页",
            Look {
                loose_file: false,
                ..busy
            },
        ),
        (
            "全屏",
            Look {
                fullscreen_on: true,
                ..busy
            },
        ),
        (
            "不能置顶",
            Look {
                can_pin: false,
                ..busy
            },
        ),
        (
            "多页文档",
            Look {
                animated: true,
                paged: true,
                ..busy
            },
        ),
        (
            "动画",
            Look {
                animated: true,
                is_animation: true,
                ..busy
            },
        ),
        (
            "对比中",
            Look {
                compare_on: true,
                has_original: true,
                ..busy
            },
        ),
    ];
    let tools = [tool_spec("gimp")];
    for (what, look) in situations {
        let mut dimmed = 0;
        for entry in entries(&look, &Keymap::defaults(), &tools) {
            if let Some(why) = &entry.unavailable {
                dimmed += 1;
                assert_ne!(
                    why,
                    UNSPECIFIC_WHY.tr(),
                    "{what}：“{}”灰着，却说不出为什么",
                    entry.title
                );
            }
        }
        // 每种处境都确有灰着的命令：这个测试没有走空
        assert!(dimmed > 0, "{what}：一条灰着的都没有");
    }
}

#[test]
fn enter_runs_the_selected_command_and_nothing_else_does() {
    let mut tool = sample();
    type_in(&mut tool, "crop");
    match press(&mut tool, Key::Enter) {
        Outcome::Run(action) => assert_eq!(action, Action::Crop),
        _ => panic!("回车要执行选中的命令"),
    }
    // 用方向键挪到下一条再回车：执行的是挪到的那一条
    let mut tool = sample();
    type_in(&mut tool, "翻页顺序");
    let first = selected_action(&tool).unwrap();
    let ev = tool.steer(Key::Down, Mods::default()).unwrap();
    tool.on_event(ev);
    let second = selected_action(&tool).unwrap();
    assert_ne!(first, second);
    match press(&mut tool, Key::Enter) {
        Outcome::Run(action) => assert_eq!(action, second),
        _ => panic!("回车要执行挪到的那一条"),
    }
}

#[test]
fn the_go_button_runs_the_selected_command() {
    let mut tool = sample();
    type_in(&mut tool, "重命名");
    assert!(matches!(
        tool.on_event(Event::Button("go")),
        Outcome::Run(Action::Rename)
    ));
}

#[test]
fn batch_rename_is_found_by_name_and_does_not_push_the_plain_rename_down() {
    let mut tool = sample();
    type_in(&mut tool, "批量重命名");
    assert_eq!(selected_action(&tool), Some(Action::BatchRename));
    assert!(matches!(
        tool.on_event(Event::Button("go")),
        Outcome::Run(Action::BatchRename)
    ));
}

#[test]
fn a_dimmed_command_does_not_run_even_if_asked_to() {
    let mut tool = open_with(&Look::default(), &[], Vec::new());
    type_in(&mut tool, "crop");
    assert!(matches!(tool.on_event(Event::Button("go")), Outcome::Stay));
}

#[test]
fn selecting_a_row_updates_the_detail_and_always_keeps_the_same_height() {
    let mut tool = sample();
    type_in(&mut tool, "p");
    let lines = detail(&tool).lines().count();
    assert_eq!(lines, DETAIL_LINES);
    for _ in 0..12 {
        let ev = tool.steer(Key::Down, Mods::default()).unwrap();
        tool.on_event(ev);
        assert_eq!(
            detail(&tool).lines().count(),
            DETAIL_LINES,
            "{:?}",
            detail(&tool)
        );
    }
    // 说明里有来历：组、按键，最后才是命令名
    let mut crop = sample();
    type_in(&mut crop, "crop");
    let text = detail(&crop);
    assert!(text.starts_with("编辑 · C · crop"), "{text}");
}

#[test]
fn the_detail_names_mouse_and_wheel_triggers_in_plain_words_before_the_command_name() {
    let mut zoom = sample();
    type_in(&mut zoom, "放大");
    let text = detail(&zoom);
    let head = text.lines().next().unwrap();
    // 不带修饰键的在前，其中鼠标在键盘前面；按键用了一整行，不是只剩个组名
    assert!(head.starts_with("缩放与视图 · 滚轮向上、+、="), "{head}");
    assert!(
        !head.contains("wheel:") && !head.contains("mouse:"),
        "配置里的写法不露出来：{head}"
    );
    // 命令名排在最后，行放不下时先被截掉；放不下的按键用“…”代替
    assert!(
        !head.contains("zoom-in") || head.ends_with("zoom-in"),
        "{head}"
    );
    assert!(fits(head, WRAP_EM), "头一行只占一行：{head}");
    // 按键少的命令，命令名放得下就放
    let mut crop = sample();
    type_in(&mut crop, "crop");
    assert!(detail(&crop).starts_with("编辑 · C · crop"));
}

#[test]
fn esc_clears_the_words_first_and_only_then_closes() {
    let mut tool = sample();
    type_in(&mut tool, "crop");
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Stay));
    assert_eq!(tool.form.input(QUERY), "");
    assert_eq!(
        selected_action(&tool),
        Some(Action::Prev),
        "清掉词之后回到完整的列表"
    );
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
}

#[test]
fn the_close_button_closes_even_with_words_in_the_box() {
    let mut tool = sample();
    type_in(&mut tool, "crop");
    tool.form.focus_on(3);
    assert!(matches!(
        tool.on_event(Event::Button("close")),
        Outcome::Close
    ));
}

#[test]
fn the_arrow_keys_in_the_box_move_the_list_and_skip_the_group_headings() {
    let mut tool = sample();
    // 翻页与排序一组有 19 条，选中的是第一条；再往下 19 次越过“缩放与视图”的标题，落在它下面的第一条
    for _ in 0..19 {
        let ev = tool.steer(Key::Down, Mods::default()).unwrap();
        tool.on_event(ev);
    }
    assert_eq!(selected_action(&tool), Some(Action::ZoomIn), "标题行被跳过");
    assert_eq!(tool.form.focused(), Some(QUERY), "焦点还在名字框里");
    // 往回走也越过标题
    let ev = tool.steer(Key::Up, Mods::default()).unwrap();
    tool.on_event(ev);
    assert_eq!(selected_action(&tool), Some(Action::SortReverse));
}

#[test]
fn the_strip_command_is_listed_among_the_page_turning_ones_and_can_be_found_by_name() {
    let mut tool = sample();
    let rows = listed(&tool);
    let strip = rows
        .iter()
        .position(|r| !r.2 && r.0 == "缩略图条")
        .expect("命令面板里要有缩略图条");
    let files = rows
        .iter()
        .position(|r| !r.2 && r.0 == "文件列表")
        .expect("文件列表也在");
    assert_eq!(strip, files + 1, "和文件列表挨着，都在翻页那一组");
    type_in(&mut tool, "strip");
    assert_eq!(selected_action(&tool), Some(Action::Strip));
    let mut by_word = sample();
    type_in(&mut by_word, "缩略图");
    assert_eq!(selected_action(&by_word), Some(Action::Strip));
}

#[test]
fn the_gallery_command_follows_the_strip_one_and_can_be_found_by_name() {
    let mut tool = sample();
    let rows = listed(&tool);
    let strip = rows
        .iter()
        .position(|r| !r.2 && r.0 == "缩略图条")
        .expect("命令面板里要有缩略图条");
    let gallery = rows
        .iter()
        .position(|r| !r.2 && r.0 == "画廊")
        .expect("命令面板里要有画廊");
    assert_eq!(gallery, strip + 1, "和缩略图条挨着，都在翻页那一组");
    type_in(&mut tool, "gallery");
    assert_eq!(selected_action(&tool), Some(Action::Gallery));
    let mut by_word = sample();
    type_in(&mut by_word, "画廊");
    assert_eq!(selected_action(&by_word), Some(Action::Gallery));
}

#[test]
fn while_the_gallery_is_open_the_commands_for_this_picture_say_so() {
    let open = Look {
        gallery_on: true,
        ..busy_look()
    };
    // 对着画面的命令都灰着，原因是同一句，不泛泛地说“用不了”
    for action in [Action::Next, Action::Crop, Action::Strip] {
        let why = why_not(action, &open);
        assert!(why.contains("画廊开着"), "{action:?}：{why}");
    }
    for entry in entries(&open, &Keymap::defaults(), &[]) {
        match &entry.unavailable {
            Some(why) => assert_ne!(
                why,
                UNSPECIFIC_WHY.tr(),
                "“{}”灰着却说不出为什么",
                entry.title
            ),
            None => assert!(entry.action.in_gallery(), "“{}”该灰着", entry.title),
        }
    }
    // 开关本身、退出、设置与命令面板、排序这些和“这一张”无关的照常能用；
    // 删除、属性这类文件类命令对着选中的那一格，也能用
    for action in [
        Action::Gallery,
        Action::Escape,
        Action::Settings,
        Action::Palette,
        Action::SortName,
        Action::Delete,
        Action::Reveal,
        Action::Properties,
        Action::Rename,
    ] {
        assert!(open.enabled(action), "{action:?}");
    }
}

#[test]
fn the_gallery_cannot_be_opened_in_the_views_that_have_their_own_screen() {
    let plain = busy_look();
    assert!(plain.enabled(Action::Gallery));
    // 编辑视图、幻灯片、对比、面板开着、粘贴来的图：灰着，除面板外都有具体的原因
    for (what, look) in [
        (
            "编辑视图",
            Look {
                edit_view: true,
                ..plain
            },
        ),
        (
            "幻灯片",
            Look {
                slideshow_on: true,
                ..plain
            },
        ),
        (
            "对比",
            Look {
                compare_on: true,
                has_original: true,
                ..plain
            },
        ),
        (
            "粘贴来的图",
            Look {
                has_file: false,
                loose_file: false,
                ..plain
            },
        ),
    ] {
        assert!(!look.enabled(Action::Gallery), "{what}");
        assert_ne!(
            why_not(Action::Gallery, &look),
            UNSPECIFIC_WHY.tr(),
            "{what}"
        );
    }
}

#[test]
fn a_double_click_on_a_row_acts_and_nothing_else_does() {
    let tool = sample();
    assert!(tool.double_click_acts(Some((LIST, 0))));
    assert!(tool.double_click_acts(Some((LIST, 7))));
    assert!(!tool.double_click_acts(Some((QUERY, 0))));
    assert!(!tool.double_click_acts(Some((3, 0))));
    assert!(!tool.double_click_acts(None));
    assert!(tool.is_palette());
    let rename = super::super::rename::open(std::path::Path::new("photo.jpg"));
    assert!(!rename.is_palette());
}

#[test]
fn external_tools_are_listed_under_their_own_group_with_the_names_the_user_gave() {
    let tools = [tool_spec("用 GIMP 打开"), tool_spec("压缩一下")];
    let mut tool = open_with(&busy_look(), &tools, Vec::new());
    let rows = listed(&tool);
    let group = rows
        .iter()
        .position(|r| r.2 && r.0 == TOOLS_GROUP.tr())
        .unwrap();
    assert_eq!(rows[group + 1].0, "用 GIMP 打开");
    assert_eq!(rows[group + 2].0, "压缩一下");
    type_in(&mut tool, "gimp");
    assert_eq!(selected_action(&tool), Some(Action::Tool(0)));
    // 命令名 tool2 也认
    let mut by_name = open_with(&busy_look(), &tools, Vec::new());
    type_in(&mut by_name, "tool2");
    assert_eq!(selected_action(&by_name), Some(Action::Tool(1)));
    // 没配置外部工具就没有这一组
    let none = sample();
    assert!(!listed(&none).iter().any(|r| r.2 && r.0 == TOOLS_GROUP.tr()));
}

#[test]
fn the_fixed_zoom_steps_are_listed_after_the_zoom_commands() {
    let mut tool = sample();
    type_in(&mut tool, "缩放到 200");
    assert_eq!(selected_action(&tool), Some(Action::ZoomTo(3)));
    // 它们没有命令名可认，也就不会被记成“最近用过”
    assert_eq!(Action::from_name(Action::ZoomTo(3).name()), None);
    let text = detail(&tool);
    assert!(text.starts_with("缩放与视图"), "{text}");
    assert!(!text.contains("zoom-to"), "没有这个命令名：{text}");
}

#[test]
fn every_available_command_in_a_normal_state_can_be_reached_by_typing_its_name() {
    let entries = entries(&busy_look(), &Keymap::defaults(), &[]);
    let titles: Vec<(Action, String)> = entries
        .iter()
        .map(|e| (e.action, e.title.clone()))
        .collect();
    for (action, title) in titles {
        let mut tool = sample();
        type_in(&mut tool, &title);
        let found = names(&tool);
        assert!(
            found.contains(&title),
            "键入“{title}”（{}）却找不到它：{found:?}",
            action.name()
        );
        // 名称就是键入的内容时，它自己排在最前面（同名前缀的不算：比如“缩放”也是“缩放图像”的开头）
        let top = selected_action(&tool).unwrap();
        let top_title = &palette(&tool).selected_entry(&tool.form).unwrap().title;
        assert!(
            top == action || top_title.starts_with(&title) || title.starts_with(top_title.as_str()),
            "键入“{title}”排第一的是“{top_title}”"
        );
    }
}

#[test]
fn a_very_long_query_is_harmless() {
    let mut tool = sample();
    let long = "x".repeat(QUERY_CHARS * 2);
    type_in(&mut tool, &long);
    assert!(names(&tool).is_empty());
    assert!(matches!(press(&mut tool, Key::Enter), Outcome::Stay));
}

#[test]
fn the_palette_does_not_list_itself_as_unavailable_when_it_is_what_you_asked_for() {
    // 命令面板只有在没有别的面板开着时才能开：面板打开之前量的状态里它是能用的
    let tool = sample();
    let row = listed(&tool)
        .into_iter()
        .find(|r| r.0 == "命令面板")
        .unwrap();
    assert!(!row.3);
}

#[test]
fn in_english_every_command_has_a_plain_name_that_fits_the_list() {
    with_lang(Lang::En, || {
        let entries = entries(&busy_look(), &Keymap::defaults(), &[]);
        let mut seen: Vec<(&str, Action)> = Vec::new();
        let mut long: Vec<String> = Vec::new();
        for e in &entries {
            let who = e.action.name();
            assert!(!e.title.trim().is_empty(), "{who}：名称是空的");
            assert!(!has_cjk(&e.title), "{who}：{}", e.title);
            if e.title.chars().count() > 36 {
                long.push(format!("{who}（{}）：{}", e.title.chars().count(), e.title));
            }
            if let Some((_, other)) = seen.iter().find(|(t, _)| *t == e.title) {
                panic!("“{}”重名了：{} 与 {who}", e.title, other.name());
            }
            seen.push((&e.title, e.action));
        }
        assert!(
            long.is_empty(),
            "名称太长了（列表里一行放不下 36 个字符以上）：\n{}",
            long.join("\n")
        );
    });
}

#[test]
fn english_titles_are_cut_at_the_colon_or_the_parenthesis() {
    with_lang(Lang::En, || {
        assert_eq!(title_of("Previous image"), "Previous image");
        assert_eq!(
            title_of("Sort order: by name"),
            "Sort order: by name",
            "排序命令要带上按什么排"
        );
        assert_eq!(
            title_of("Sort order: random (reshuffled each time you press it)"),
            "Sort order: random"
        );
        assert_eq!(
            title_of("Perspective correction (drag the four corners to straighten tilted buildings and documents)"),
            "Perspective correction"
        );
        assert_eq!(
            title_of(
                "Export all frames: save each frame of the animation as a PNG in the chosen folder"
            ),
            "Export all frames"
        );
    });
}
