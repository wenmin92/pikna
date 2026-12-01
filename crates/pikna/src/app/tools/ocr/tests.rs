use super::*;
use crate::i18n::{with_lang, Lang};
use crate::ocr::testing::{FakeTesseract, SAMPLE_TSV};
use crate::picture::blank;
use crate::ui::form::{Key, Mods};

/// 假 tesseract 的样本输出是对着 640×480 的页写的：三行字，中心分别在 (70,28)、(55,56)、(42,210)。
fn pic() -> Arc<Picture> {
    Arc::new(blank(640, 480))
}

/// 图像放大 2 倍，左上角在窗口 (10, 20)。
fn view() -> View {
    View {
        zoom: 2.0,
        ox: 10.0,
        oy: 20.0,
    }
}

/// 图像坐标 → 窗口坐标。
fn at(x: f64, y: f64) -> (f64, f64) {
    (10.0 + x * 2.0, 20.0 + y * 2.0)
}

fn fake() -> FakeTesseract {
    FakeTesseract::new("tool", &["eng", "chi_sim"], SAMPLE_TSV)
}

/// 只认 tesseract（也就是假的那个）的偏好。
fn prefs(fake: &FakeTesseract) -> Prefs {
    Prefs {
        engine: Engine::Tesseract,
        languages: vec!["en".to_string()],
        tesseract: Some(fake.exe.clone()),
    }
}

fn setup(fake: &FakeTesseract) -> (State, Form) {
    build(&pic(), 0, prefs(fake))
}

/// 把排着的那一次识别做完，结果交给面板。
fn finish(st: &mut State, form: &mut Form) {
    let job = st.next_job().expect("该有一次排着的识别");
    let result = job.run();
    assert!(st.on_result(form, job.ticket, result));
}

/// 开着面板、识别已经做完。
fn ready(fake: &FakeTesseract) -> (State, Form) {
    let (mut st, mut form) = setup(fake);
    finish(&mut st, &mut form);
    (st, form)
}

fn text_of(form: &Form, i: usize) -> String {
    match form.field(i) {
        Some(Field::Text(t) | Field::Lead(t)) => t.clone(),
        other => panic!("第 {i} 个字段不是说明文字：{other:?}"),
    }
}

/// 列表里的各行：（名字，右边的补充文字）。
fn items(form: &Form) -> Vec<(String, String)> {
    match form.field(LIST) {
        Some(Field::List(l)) => l
            .items
            .iter()
            .map(|item| (item.name.clone(), item.hint.clone()))
            .collect(),
        other => panic!("列表丢了：{other:?}"),
    }
}

/// 复制要交出的文字，和信息条里说的“复制了多少”。
fn copied(outcome: Outcome) -> (String, String) {
    match outcome {
        Outcome::CopyText { text, amount } => (text, amount),
        _ => panic!("应当要复制文字"),
    }
}

/// 各行是不是整行选中了。
fn chosen(st: &State) -> Vec<bool> {
    (0..st.lines.len()).map(|i| st.pick.is_whole(i)).collect()
}

/// 各行选中的那一段字 `[起, 止)`。
fn ranges(st: &State) -> Vec<Option<(usize, usize)>> {
    (0..st.lines.len()).map(|i| st.pick.range(i)).collect()
}

/// 按下、拖到、松开：一次完整的拖选（图像坐标）。
fn drag(st: &mut State, form: &mut Form, from: (f64, f64), to: (f64, f64), frame: bool) {
    let v = view();
    assert!(st.press(at(from.0, from.1), &v, form, 1, frame));
    assert!(st.drag_to(at(to.0, to.1), &v, form));
    assert!(st.release(form));
}

/// 在图像坐标 `p` 处按一下（`clicks` 是连着的第几下）再松开。
fn tap(st: &mut State, form: &mut Form, p: (f64, f64), clicks: u8) {
    assert!(st.press(at(p.0, p.1), &view(), form, clicks, false));
    assert!(st.release(form));
}

fn saved(outcome: Outcome) -> String {
    match outcome {
        Outcome::SaveText(text) => text,
        _ => panic!("应当要存成文本文件"),
    }
}

fn click(st: &mut State, form: &mut Form, id: &'static str) -> Outcome {
    st.on_event(form, Event::Button(id))
}

// ───────────── 开面板、出结果 ─────────────

#[test]
fn opens_waiting_for_a_recognition_with_nothing_to_copy() {
    let fake = fake();
    let (mut st, mut form) = setup(&fake);
    assert!(text_of(&form, STATUS).starts_with("正在识别文字"));
    for id in ["copy", "save", "again"] {
        assert_eq!(form.button_enabled(id), Some(false), "{id}");
    }
    assert_eq!(form.button_enabled("cancel"), Some(true));
    assert!(!form.field_enabled(LIST));
    // 排着的识别领走一次就没有了
    assert!(st.next_job().is_some());
    assert!(st.next_job().is_none());
    // 还没有结果：复制、另存为什么也不做，画面上的鼠标也不接手
    assert!(matches!(click(&mut st, &mut form, "copy"), Outcome::Stay));
    assert!(matches!(click(&mut st, &mut form, "save"), Outcome::Stay));
    assert!(!st.press(at(55.0, 56.0), &view(), &mut form, 1, false));
    assert!(!st.dragging());
}

#[test]
fn a_finished_recognition_lists_every_line_with_all_of_them_chosen() {
    let fake = fake();
    let (st, form) = ready(&fake);
    assert_eq!(st.lines.len(), 3);
    assert_eq!(chosen(&st), [true; 3]);
    let list = items(&form);
    let names: Vec<&str> = list.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Hello world", "Second", "你好"]);
    assert!(
        list.iter().all(|(_, hint)| hint.is_empty()),
        "全选时不标“已选”"
    );
    let status = text_of(&form, STATUS);
    assert!(status.starts_with("识别出 3 行文字"), "{status}");
    assert!(text_of(&form, PICKED).contains("已选全部 3 行"));
    for id in ["copy", "save", "again"] {
        assert_eq!(form.button_enabled(id), Some(true), "{id}");
    }
    assert!(form.field_enabled(LIST));
}

#[test]
fn the_engine_choice_starts_on_the_configured_engine() {
    let fake = fake();
    let (st, form) = setup(&fake);
    assert_eq!(st.engines[form.selected(ENGINE)], Engine::Tesseract);
    assert_eq!(form.input(LANGS), "en");
}

#[test]
fn finding_no_text_says_so_and_leaves_nothing_to_copy() {
    let header = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n";
    let fake = FakeTesseract::new("tool-empty", &["eng"], header);
    let (mut st, mut form) = ready(&fake);
    assert!(st.lines.is_empty());
    assert!(text_of(&form, STATUS).starts_with("没有识别出文字"));
    assert_eq!(text_of(&form, PICKED), "");
    assert_eq!(form.button_enabled("copy"), Some(false));
    assert_eq!(form.button_enabled("again"), Some(true), "可以换个引擎再试");
    assert!(matches!(click(&mut st, &mut form, "copy"), Outcome::Stay));
    // 没有可选的东西，画面上的鼠标也就不接手
    assert!(!st.press(at(55.0, 56.0), &view(), &mut form, 1, false));
}

/// 说明文字按宽度折了行（折在空格处或汉字之间）：把空白全去掉再比。
fn flat(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn a_failed_recognition_says_why_and_can_be_tried_again() {
    let fake = FakeTesseract::failing("tool-fail", &["eng"], "Segmentation fault");
    let (st, form) = ready(&fake);
    assert!(st.lines.is_empty());
    let status = flat(&text_of(&form, STATUS));
    assert!(status.starts_with("没能识别文字"), "{status}");
    assert!(status.contains("Segmentationfault"), "{status}");
    assert_eq!(form.button_enabled("copy"), Some(false));
    assert_eq!(form.button_enabled("save"), Some(false));
    assert_eq!(form.button_enabled("again"), Some(true));
}

#[test]
fn missing_language_data_says_what_is_missing_and_what_to_do() {
    // 语言列表里有、真读的时候却打不开：引擎层把它当作“这个引擎用不了”
    let fake = FakeTesseract::failing("tool-nodata", &["eng"], "Error opening data file");
    let (st, form) = ready(&fake);
    assert!(st.lines.is_empty());
    let status = flat(&text_of(&form, STATUS));
    assert!(status.starts_with("没能识别文字"), "{status}");
    assert!(
        status.contains("tesseract没有装“eng”的语言数据"),
        "{status}"
    );
    assert!(status.contains("ocr.languages"), "{status}");
    assert_eq!(
        form.button_enabled("again"),
        Some(true),
        "换个引擎或语言再试"
    );
}

// ───────────── 选择、复制、另存为 ─────────────

#[test]
fn copy_gives_all_the_lines_by_default_and_only_the_chosen_ones_after_a_pick() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!(
        (text.as_str(), amount.as_str()),
        ("Hello world\nSecond\n你好", "3 行文字")
    );

    // 在列表里点第二行：只选它
    form.set_selected(LIST, 1);
    assert!(matches!(
        st.on_event(&mut form, Event::Changed(LIST)),
        Outcome::Stay
    ));
    assert_eq!(chosen(&st), [false, true, false]);
    let hints: Vec<String> = items(&form).into_iter().map(|(_, hint)| hint).collect();
    assert_eq!(hints, ["", "已选", ""]);
    assert!(text_of(&form, PICKED).contains("已选 1 行（共 3 行）"));
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), amount.as_str()), ("Second", "1 行文字"));

    // Ctrl+A：回到全选
    click(&mut st, &mut form, "all");
    assert_eq!(chosen(&st), [true; 3]);
    assert!(text_of(&form, PICKED).contains("已选全部 3 行"));
}

#[test]
fn save_hands_the_text_over_and_single_paragraph_joins_the_lines() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    assert_eq!(
        saved(click(&mut st, &mut form, "save")),
        "Hello world\nSecond\n你好"
    );
    // 并成一段：英文的行之间隔一个空格，碰上中文的就直接连上
    form.set_checked(SINGLE, true);
    st.on_event(&mut form, Event::Changed(SINGLE));
    assert_eq!(
        saved(click(&mut st, &mut form, "save")),
        "Hello world Second你好"
    );
    let (text, _) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!(text, "Hello world Second你好");
}

#[test]
fn closing_and_escape_both_close_the_panel() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    assert!(matches!(
        click(&mut st, &mut form, "cancel"),
        Outcome::Close
    ));
    assert!(matches!(
        st.on_event(&mut form, Event::Cancel),
        Outcome::Close
    ));
    // 不认识的按钮：什么也不发生
    assert!(matches!(click(&mut st, &mut form, "nope"), Outcome::Stay));
}

// ───────────── 画面上的鼠标 ─────────────

#[test]
fn clicking_a_line_picks_it_and_clicking_blank_space_picks_everything_again() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // 第二行（Second）的中心在图像坐标 (55, 56)
    assert!(st.press(at(55.0, 56.0), &view(), &mut form, 1, false));
    assert_eq!(chosen(&st), [false, true, false]);
    assert_eq!(form.selected(LIST), 1, "列表里的高亮跟着走");
    assert!(st.release(&mut form));
    assert_eq!(chosen(&st), [false, true, false], "点在行上，松开不改");

    // 点在空白处：松开时回到全选
    assert!(st.press(at(300.0, 300.0), &view(), &mut form, 1, false));
    assert_eq!(chosen(&st), [false, true, false], "按下时先不动");
    assert!(st.release(&mut form));
    assert_eq!(chosen(&st), [true; 3]);
    // 没有按着的时候松开：没有事
    assert!(!st.release(&mut form));
}

#[test]
fn a_wiggle_under_the_slop_is_still_a_click() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    st.press(at(55.0, 56.0), &view(), &mut form, 1, false);
    st.release(&mut form);
    assert_eq!(chosen(&st), [false, true, false]);

    let start = at(300.0, 300.0);
    assert!(st.press(start, &view(), &mut form, 1, false));
    assert!(st.drag_to((start.0 + 2.0, start.1 + 1.0), &view(), &mut form));
    assert!(st.band.is_none(), "没走出几个像素不算拖");
    assert!(st.release(&mut form));
    assert_eq!(chosen(&st), [true; 3]);
}

#[test]
fn dragging_along_a_line_picks_the_characters_between_the_press_and_the_pointer() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let v = view();
    // 第三行“你好”：你在 x 10–40，好在 x 45–75。在你的左半边按下，拖到两个字之间：只选了“你”
    assert!(st.press(at(12.0, 210.0), &v, &mut form, 1, false));
    assert!(st.drag_to(at(42.0, 210.0), &v, &mut form));
    assert!(st.dragging());
    assert!(st.band.is_none(), "逐字选不画框");
    assert_eq!(ranges(&st), [None, None, Some((0, 1))]);
    assert_eq!(form.selected(LIST), 2, "高亮落在选了字的那一行上");
    assert!(flat(&text_of(&form, PICKED)).contains("已选1个字（1行，共3行）"));
    let hints: Vec<String> = items(&form).into_iter().map(|(_, hint)| hint).collect();
    assert_eq!(hints, ["", "", "部分"]);

    // 再拖过好的右半边：两个字都选了，也就是整行
    assert!(st.drag_to(at(100.0, 210.0), &v, &mut form));
    assert_eq!(ranges(&st), [None, None, Some((0, 2))]);
    assert!(text_of(&form, PICKED).contains("已选 1 行（共 3 行）"));
    let hints: Vec<String> = items(&form).into_iter().map(|(_, hint)| hint).collect();
    assert_eq!(hints, ["", "", "已选"]);

    // 拖回按下的地方：什么也没选，复制与另存为停用
    assert!(st.drag_to(at(12.0, 210.0), &v, &mut form));
    assert_eq!(ranges(&st), [None; 3]);
    assert!(text_of(&form, PICKED).contains("没有选中任何文字"));
    assert_eq!(form.button_enabled("copy"), Some(false));
    assert!(matches!(click(&mut st, &mut form, "copy"), Outcome::Stay));

    // 拖到“你”的右边松手：留下了“你”
    assert!(st.drag_to(at(42.0, 210.0), &v, &mut form));
    assert!(st.release(&mut form));
    assert!(!st.dragging());
    assert_eq!(
        ranges(&st),
        [None, None, Some((0, 1))],
        "拖出来的选择松手后留着"
    );
    assert_eq!(form.button_enabled("copy"), Some(true));
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), amount.as_str()), ("你", "1 个字"));
    assert_eq!(saved(click(&mut st, &mut form, "save")), "你");
}

#[test]
fn dragging_in_a_latin_line_cuts_in_the_middle_of_a_word() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // “Hello world”：world 在 x 70–130，w、o、r、l、d 按字宽分。拖到 o 与 r 之间（x=100）：选了“Hello wo”
    drag(&mut st, &mut form, (12.0, 28.0), (100.0, 28.0), false);
    assert_eq!(ranges(&st), [Some((0, 8)), None, None]);
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), amount.as_str()), ("Hello wo", "7 个字"));
}

#[test]
fn dragging_into_the_next_line_picks_the_rest_of_the_first_and_the_start_of_the_second() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // 从 Hello 的 H 与 e 之间，拖到 Second 的 S 与 e 之间
    drag(&mut st, &mut form, (26.0, 28.0), (30.0, 56.0), false);
    assert_eq!(ranges(&st), [Some((1, 11)), Some((0, 1)), None]);
    let (text, _) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!(text, "ello world\nS");
    assert!(flat(&text_of(&form, PICKED)).contains("已选10个字（2行，共3行）"));

    // 反着拖，选的一样
    drag(&mut st, &mut form, (30.0, 56.0), (26.0, 28.0), false);
    assert_eq!(ranges(&st), [Some((1, 11)), Some((0, 1)), None]);

    // 从图下面的空白处拖到第一行开头：从最后一个字到第一个字，全选
    drag(&mut st, &mut form, (300.0, 300.0), (12.0, 28.0), false);
    assert!(st.pick.is_all());
    assert!(text_of(&form, PICKED).contains("已选全部 3 行"));
}

#[test]
fn dragging_from_blank_space_beside_a_line_starts_at_its_nearest_end() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // 从“Second”左边的空白处（x=0）按下，拖到它中间：选的是行首到那里
    drag(&mut st, &mut form, (0.0, 56.0), (40.0, 56.0), false);
    assert_eq!(ranges(&st), [None, Some((0, 2)), None]);
    // 拖了一下、没选到字就松手也是拖过，不会回到全选
    drag(&mut st, &mut form, (300.0, 300.0), (300.0, 310.0), false);
    assert_eq!(ranges(&st), [None; 3]);
}

#[test]
fn double_click_picks_a_word_and_triple_click_the_line() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // 双击 Hello 的 e（x=30）：选这个词，不连着空格
    tap(&mut st, &mut form, (30.0, 28.0), 1);
    tap(&mut st, &mut form, (30.0, 28.0), 2);
    assert_eq!(ranges(&st), [Some((0, 5)), None, None]);
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), amount.as_str()), ("Hello", "5 个字"));
    // 双击 world 里（x=100）：选后一个词
    tap(&mut st, &mut form, (100.0, 28.0), 2);
    assert_eq!(ranges(&st), [Some((6, 11)), None, None]);
    // 三击：整行
    tap(&mut st, &mut form, (100.0, 28.0), 3);
    assert_eq!(ranges(&st), [Some((0, 11)), None, None]);
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!(
        (text.as_str(), amount.as_str()),
        ("Hello world", "1 行文字")
    );

    // 双击中文：汉字连成的一段，也就是“你好”
    tap(&mut st, &mut form, (60.0, 210.0), 2);
    assert_eq!(ranges(&st), [None, None, Some((0, 2))]);

    // 双击之后按着拖：选区不再变
    let v = view();
    assert!(st.press(at(30.0, 28.0), &v, &mut form, 2, false));
    assert!(st.drag_to(at(100.0, 56.0), &v, &mut form));
    assert_eq!(ranges(&st), [Some((0, 5)), None, None]);
    assert!(st.release(&mut form));

    // 双击空白处和单击一样：回到全选
    tap(&mut st, &mut form, (300.0, 300.0), 2);
    assert!(st.pick.is_all());
}

#[test]
fn an_alt_frame_over_whole_lines_picks_them_and_an_empty_frame_picks_nothing() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let v = view();
    // 按着 Alt 从图像 (0,0) 拖到 (140,60)：盖住第一、二行所有字的中心，够不着第三行
    assert!(st.press(at(0.0, 0.0), &v, &mut form, 1, true));
    assert!(st.drag_to(at(140.0, 60.0), &v, &mut form));
    assert!(st.dragging());
    assert!(st.band.is_some());
    assert_eq!(chosen(&st), [true, true, false]);
    assert_eq!(form.selected(LIST), 0, "高亮落在第一个选中的行上");
    assert!(text_of(&form, PICKED).contains("已选 2 行（共 3 行）"));
    assert!(st.release(&mut form));
    assert!(!st.dragging());
    assert!(st.band.is_none());
    assert_eq!(chosen(&st), [true, true, false], "拖出来的选择松手后留着");
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!(
        (text.as_str(), amount.as_str()),
        ("Hello world\nSecond", "2 行文字")
    );

    // 反方向拖也一样；框里一个字也没有就什么也没选，复制与另存为停用
    drag(&mut st, &mut form, (500.0, 150.0), (400.0, 100.0), true);
    assert_eq!(ranges(&st), [None; 3]);
    assert!(text_of(&form, PICKED).contains("没有选中任何文字"));
    assert_eq!(form.button_enabled("copy"), Some(false));
    assert_eq!(form.button_enabled("save"), Some(false));
    assert!(matches!(click(&mut st, &mut form, "copy"), Outcome::Stay));
    assert!(matches!(click(&mut st, &mut form, "save"), Outcome::Stay));

    // 点一下空白处回到全选，按钮也回来
    tap(&mut st, &mut form, (300.0, 300.0), 1);
    assert_eq!(chosen(&st), [true; 3]);
    assert_eq!(form.button_enabled("copy"), Some(true));
}

#[test]
fn an_alt_frame_can_pick_part_of_a_line() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // 按着 Alt 从 (0,195) 拖到 (42,225)：框住了第三行“你”的中心 (25,210)，“好”的中心 (60,210) 在框外
    drag(&mut st, &mut form, (0.0, 195.0), (42.0, 225.0), true);
    assert_eq!(ranges(&st), [None, None, Some((0, 1))]);
    let (text, amount) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), amount.as_str()), ("你", "1 个字"));
}

#[test]
fn dragging_without_pressing_does_nothing() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    assert!(!st.drag_to(at(100.0, 100.0), &view(), &mut form));
    assert_eq!(chosen(&st), [true; 3]);
}

#[test]
fn the_cursor_is_text_over_a_line_and_a_cross_elsewhere() {
    let fake = fake();
    let (mut st, mut form) = setup(&fake);
    assert_eq!(st.cursor(at(55.0, 56.0), &view()), CursorIcon::Default);
    finish(&mut st, &mut form);
    assert_eq!(st.cursor(at(55.0, 56.0), &view()), CursorIcon::Text);
    assert_eq!(st.cursor(at(300.0, 300.0), &view()), CursorIcon::Crosshair);
    // 逐字拖选的时候一直是文字的光标，哪怕指针已经拖到了空白处
    st.press(at(12.0, 28.0), &view(), &mut form, 1, false);
    st.drag_to(at(100.0, 28.0), &view(), &mut form);
    assert_eq!(st.cursor(at(300.0, 300.0), &view()), CursorIcon::Text);
    st.release(&mut form);
    // 框选的时候一直是十字，哪怕指针正压着一行
    st.press(at(0.0, 0.0), &view(), &mut form, 1, true);
    st.drag_to(at(140.0, 60.0), &view(), &mut form);
    assert_eq!(st.cursor(at(55.0, 56.0), &view()), CursorIcon::Crosshair);
}
// ───────────── 重新识别 ─────────────

#[test]
fn recognizing_again_reads_the_boxes_and_drops_the_old_result() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    form.set_text(LANGS, "zh-Hans, en");
    click(&mut st, &mut form, "again");
    assert!(st.lines.is_empty() && st.pick.pieces().is_empty());
    assert!(items(&form).is_empty());
    assert!(text_of(&form, STATUS).starts_with("正在识别文字"));
    assert_eq!(
        form.button_enabled("again"),
        Some(false),
        "识别着的时候不能再点"
    );
    assert_eq!(form.button_enabled("copy"), Some(false));

    let job = st.next_job().expect("重新排上了一次");
    assert_eq!(job.prefs.languages, ["zh-Hans", "en"]);
    assert_eq!(job.prefs.engine, Engine::Tesseract);
    assert_eq!(
        job.prefs.tesseract,
        Some(fake.exe.clone()),
        "tesseract 的位置照旧"
    );
    let result = job.run();
    assert!(st.on_result(&mut form, job.ticket, result));
    assert_eq!(st.lines.len(), 3);
    assert_eq!(form.button_enabled("again"), Some(true));
}

#[test]
fn a_late_result_from_before_recognizing_again_is_ignored() {
    let fake = fake();
    let (mut st, mut form) = setup(&fake);
    let first = st.next_job().unwrap();
    // 按钮在识别时是停用的；这里直接发事件，看看以防万一的那条路
    click(&mut st, &mut form, "again");
    assert!(first.stop.load(Ordering::SeqCst), "旧的那一次被叫停");
    let second = st.next_job().unwrap();
    assert_ne!(first.ticket, second.ticket);
    assert!(
        !st.on_result(&mut form, first.ticket, first.run()),
        "编号对不上，不理"
    );
    assert!(st.lines.is_empty());
    assert!(st.on_result(&mut form, second.ticket, second.run()));
    assert_eq!(st.lines.len(), 3);
    // 同一个编号的结果再来一次：已经收过了
    assert!(!st.on_result(&mut form, second.ticket, second.run()));
}

#[test]
fn a_language_that_cannot_be_read_is_reported_and_nothing_restarts() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    form.set_text(LANGS, "!!");
    click(&mut st, &mut form, "again");
    assert!(matches!(st.run, Run::Done { .. }), "结果原样留着");
    assert_eq!(st.lines.len(), 3);
    assert_ne!(text_of(&form, NOTE), NOTE_TEXT.tr(), "底下的提示换成了原因");
    // 改回去、随便动一下别的：提示回到平常的
    form.set_text(LANGS, "en");
    st.on_event(&mut form, Event::Changed(LANGS));
    assert_eq!(text_of(&form, NOTE), NOTE_TEXT.tr());
}

#[test]
fn closing_the_panel_stops_a_recognition_in_progress() {
    let fake = fake();
    let (mut st, _form) = setup(&fake);
    let job = st.next_job().unwrap();
    assert!(!job.stop.load(Ordering::SeqCst));
    drop(st);
    assert!(job.stop.load(Ordering::SeqCst));
    // 叫停的识别一个进程也不会再起
    assert_eq!(job.run(), Err(ocr::Error::Cancelled));
    assert!(fake.calls().is_empty());
}

#[test]
fn a_frame_number_past_the_end_falls_back_to_the_last_frame() {
    let fake = fake();
    let (mut st, _form) = setup(&fake);
    st.frame = 99;
    // 帧号超出（比如面板开着时动画换了图）：取最后一帧，不越界
    let job = st.next_job().unwrap();
    assert!(job.run().is_ok());
}

// ───────────── 面板（Tool）这一层 ─────────────

#[test]
fn the_panel_works_beside_the_picture_and_never_edits_it() {
    let fake = fake();
    let mut tool = open(&pic(), 0, prefs(&fake));
    assert!(tool.needs_picture());
    assert!(!tool.edits_picture());
    assert_eq!(tool.form.title(), "识别文字");
    tool.form.layout(1200, 900, 14);
    let r = tool.form.rect();
    assert!(r.x > (1200 - r.w) / 2, "该靠右，图露在旁边 {r:?}");
}

#[test]
fn the_tool_hands_out_one_job_and_takes_the_result_back() {
    let fake = fake();
    let mut tool = open(&pic(), 0, prefs(&fake));
    let job = tool.next_ocr().expect("开面板就排上了一次识别");
    assert!(tool.next_ocr().is_none());
    let ticket = job.ticket;
    assert!(!tool.on_ocr(ticket + 1, job.run()), "不是在等的那一次");
    assert!(tool.on_ocr(ticket, job.run()));
    assert!(text_of_tool(&tool, STATUS).starts_with("识别出 3 行文字"));
    // 别的面板不领这份活
    let mut other = super::super::resize::open(&pic());
    assert!(other.next_ocr().is_none());
    assert!(!other.on_ocr(ticket, Err(ocr::Error::Cancelled)));
}

fn text_of_tool(tool: &Tool, i: usize) -> String {
    text_of(&tool.form, i)
}

#[test]
fn the_tool_passes_the_click_count_and_alt_on_to_the_selection() {
    let fake = fake();
    let mut tool = open(&pic(), 0, prefs(&fake));
    let job = tool.next_ocr().expect("开面板就排上了一次识别");
    assert!(tool.on_ocr(job.ticket, job.run()));
    let v = view();
    // 双击 Hello：选了这个词
    assert!(tool.canvas_press(at(30.0, 28.0), &v, 14, 2, false));
    assert!(tool.canvas_release());
    let (text, amount) = copied(tool.on_event(Event::Button("copy")));
    assert_eq!((text.as_str(), amount.as_str()), ("Hello", "5 个字"));
    // 按着 Alt 拖：框选，只框住“你”
    assert!(tool.canvas_press(at(0.0, 195.0), &v, 14, 1, true));
    assert!(tool.canvas_drag(at(42.0, 225.0), &v));
    assert!(tool.canvas_release());
    let (text, _) = copied(tool.on_event(Event::Button("copy")));
    assert_eq!(text, "你");
    // 单击、没按 Alt：点中一行就是选整行
    assert!(tool.canvas_press(at(55.0, 56.0), &v, 14, 1, false));
    assert!(tool.canvas_release());
    let (text, amount) = copied(tool.on_event(Event::Button("copy")));
    assert_eq!((text.as_str(), amount.as_str()), ("Second", "1 行文字"));
}

#[test]
fn ctrl_c_and_ctrl_a_are_the_panels_own_shortcuts_unless_a_text_box_has_the_keyboard() {
    let fake = fake();
    let mut tool = open(&pic(), 0, prefs(&fake));
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    assert_eq!(tool.shortcut(Key::Char('c'), ctrl), Some("copy"));
    assert_eq!(tool.shortcut(Key::Char('C'), ctrl), Some("copy"));
    assert_eq!(tool.shortcut(Key::Char('a'), ctrl), Some("all"));
    // 别的键、没按 Ctrl、多按了 Shift 或 Alt：不是
    assert_eq!(tool.shortcut(Key::Char('x'), ctrl), None);
    assert_eq!(tool.shortcut(Key::Enter, ctrl), None);
    assert_eq!(tool.shortcut(Key::Char('c'), Mods::default()), None);
    for extra in [
        Mods {
            shift: true,
            ..ctrl
        },
        Mods { alt: true, ..ctrl },
    ] {
        assert_eq!(tool.shortcut(Key::Char('c'), extra), None);
    }
    // 焦点在语言框里：Ctrl+C、Ctrl+A 归文字框
    tool.form.focus_on(LANGS);
    assert!(tool.form.wants_text());
    assert_eq!(tool.shortcut(Key::Char('c'), ctrl), None);
    assert_eq!(tool.shortcut(Key::Char('a'), ctrl), None);
    // 别的面板没有这两个快捷键
    let other = super::super::resize::open(&pic());
    assert_eq!(other.shortcut(Key::Char('c'), ctrl), None);
}

// ───────────── 画面上的框 ─────────────

fn paint(st: &State, v: &View) -> Vec<u32> {
    let (cw, ch) = (800usize, 600usize);
    let mut buf = vec![BASE; cw * ch];
    let mut canvas = Canvas::new(&mut buf, cw, ch);
    st.paint(&mut canvas, v);
    buf
}

const BASE: u32 = 0xFF80_8080;
const CW: usize = 800;

/// 像素离底色多远（各分量差的总和）。
fn away(px: u32) -> i32 {
    [0, 8, 16]
        .iter()
        .map(|s| (((px >> s) & 0xFF) as i32 - ((BASE >> s) & 0xFF) as i32).abs())
        .sum()
}

#[test]
fn every_line_gets_a_box_on_the_picture_and_the_chosen_ones_are_deeper() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let v = view();
    // 第二行（x 10–100，y 50–62）在窗口里是 (30,120)–(210,144)；第一行（x 10–130，y 20–36）是 (30,60)–(270,92)
    let all = paint(&st, &v);
    assert_ne!(all[132 * CW + 100], BASE, "框里蒙了一层");
    assert_ne!(all[76 * CW + 100], BASE);
    assert_eq!(all[300 * CW + 100], BASE, "框外不动");
    assert_eq!(
        away(all[132 * CW + 100]),
        away(all[76 * CW + 100]),
        "全选时一样深"
    );

    // 只选第二行：它比没选的深
    st.press(at(55.0, 56.0), &v, &mut form, 1, false);
    st.release(&mut form);
    let one = paint(&st, &v);
    assert!(away(one[132 * CW + 100]) > away(one[76 * CW + 100]) * 3);
    assert_ne!(one[76 * CW + 100], BASE, "没选的也还看得见");
}

#[test]
fn a_half_picked_line_lights_up_only_the_picked_characters() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let v = view();
    // 只选第三行的“你”：窗口里“你”在 x 30–90，“好”在 x 100–160，y 420–460
    drag(&mut st, &mut form, (12.0, 210.0), (42.0, 210.0), false);
    assert_eq!(ranges(&st), [None, None, Some((0, 1))]);
    let buf = paint(&st, &v);
    let (picked, other) = (buf[440 * CW + 60], buf[440 * CW + 130]);
    assert!(away(picked) > away(other) * 3, "选中的字比同一行里没选的深");
    assert_ne!(other, BASE, "没选的字所在的行也还看得见");
    // 整行选中时，高亮盖满整行
    tap(&mut st, &mut form, (60.0, 210.0), 3);
    let buf = paint(&st, &v);
    assert_eq!(buf[440 * CW + 60], buf[440 * CW + 130]);
}

#[test]
fn the_alt_frame_being_dragged_is_drawn_and_painting_never_panics_off_screen() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let v = view();
    st.press(at(0.0, 0.0), &v, &mut form, 1, true);
    st.drag_to(at(140.0, 60.0), &v, &mut form);
    let buf = paint(&st, &v);
    // 框的边线是白的：在 (10,20)–(290,140) 的上边
    assert_eq!(buf[20 * CW + 150], 0xFFFF_FFFF);
    // 图拖到窗口之外、缩得很小、放得很大：都不出错
    for (zoom, ox, oy) in [
        (0.01, -50.0, -50.0),
        (40.0, -3000.0, -2000.0),
        (1.0, 900.0, 700.0),
    ] {
        let v = View { zoom, ox, oy };
        paint(&st, &v);
    }
    // 没有识别出东西时什么也不画
    let (empty, _) = setup(&fake);
    assert!(paint(&empty, &v).iter().all(|&px| px == BASE));
}

#[test]
fn the_status_and_the_amounts_agree_with_the_numbers_in_english() {
    let fake = fake();
    with_lang(Lang::En, || {
        let (mut st, mut form) = setup(&fake);
        assert!(text_of(&form, STATUS).starts_with("Recognizing text"));
        finish(&mut st, &mut form);
        assert!(text_of(&form, STATUS).starts_with("Recognized 3 lines of text"));
        let (_, amount) = copied(click(&mut st, &mut form, "copy"));
        assert_eq!(amount, "3 lines of text");
        assert!(text_of(&form, PICKED).starts_with("All 3 lines selected"));

        // 只选第二行
        form.set_selected(LIST, 1);
        st.on_event(&mut form, Event::Changed(LIST));
        let (_, amount) = copied(click(&mut st, &mut form, "copy"));
        assert_eq!(amount, "1 line of text");
        assert_eq!(items(&form)[1].1, "Selected");
        assert!(text_of(&form, PICKED).starts_with("1 of 3 lines selected"));

        // 在一行里选一段字
        drag(&mut st, &mut form, (12.0, 28.0), (100.0, 28.0), false);
        let (_, amount) = copied(click(&mut st, &mut form, "copy"));
        assert_eq!(amount, "7 characters");
        assert!(text_of(&form, PICKED).starts_with("7 characters selected (1 of 3 lines)"));
        assert_eq!(items(&form)[0].1, "Partial");
    });
}
