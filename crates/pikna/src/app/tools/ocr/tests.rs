use super::*;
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

fn copied(outcome: Outcome) -> (String, usize) {
    match outcome {
        Outcome::CopyText { text, lines } => (text, lines),
        _ => panic!("应当要复制文字"),
    }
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

fn line(x: i32, y: i32, w: i32, h: i32) -> Line {
    Line {
        text: String::new(),
        rect: Rect { x, y, w, h },
    }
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
    assert!(!st.press(at(55.0, 56.0), &view(), &mut form));
    assert!(!st.dragging());
}

#[test]
fn a_finished_recognition_lists_every_line_with_all_of_them_chosen() {
    let fake = fake();
    let (st, form) = ready(&fake);
    assert_eq!(st.lines.len(), 3);
    assert_eq!(st.chosen, [true; 3]);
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
    assert!(!st.press(at(55.0, 56.0), &view(), &mut form));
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
    let (text, lines) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), lines), ("Hello world\nSecond\n你好", 3));

    // 在列表里点第二行：只选它
    form.set_selected(LIST, 1);
    assert!(matches!(
        st.on_event(&mut form, Event::Changed(LIST)),
        Outcome::Stay
    ));
    assert_eq!(st.chosen, [false, true, false]);
    let hints: Vec<String> = items(&form).into_iter().map(|(_, hint)| hint).collect();
    assert_eq!(hints, ["", "已选", ""]);
    assert!(text_of(&form, PICKED).contains("已选 1 行（共 3 行）"));
    let (text, lines) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), lines), ("Second", 1));

    // Ctrl+A：回到全选
    click(&mut st, &mut form, "all");
    assert_eq!(st.chosen, [true; 3]);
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
    assert!(st.press(at(55.0, 56.0), &view(), &mut form));
    assert_eq!(st.chosen, [false, true, false]);
    assert_eq!(form.selected(LIST), 1, "列表里的高亮跟着走");
    assert!(st.release(&mut form));
    assert_eq!(st.chosen, [false, true, false], "点在行上，松开不改");

    // 点在空白处：松开时回到全选
    assert!(st.press(at(300.0, 300.0), &view(), &mut form));
    assert_eq!(st.chosen, [false, true, false], "按下时先不动");
    assert!(st.release(&mut form));
    assert_eq!(st.chosen, [true; 3]);
    // 没有按着的时候松开：没有事
    assert!(!st.release(&mut form));
}

#[test]
fn a_wiggle_under_the_slop_is_still_a_click() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    st.press(at(55.0, 56.0), &view(), &mut form);
    st.release(&mut form);
    assert_eq!(st.chosen, [false, true, false]);

    let start = at(300.0, 300.0);
    assert!(st.press(start, &view(), &mut form));
    assert!(st.drag_to((start.0 + 2.0, start.1 + 1.0), &view(), &mut form));
    assert!(st.band.is_none(), "没走出几个像素不算拖框");
    assert!(st.release(&mut form));
    assert_eq!(st.chosen, [true; 3]);
}

#[test]
fn dragging_a_frame_picks_the_lines_whose_centre_it_covers() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    // 从图像 (0,0) 拖到 (140,60)：盖住第一、二行的中心 (70,28)、(55,56)，够不着第三行 (42,210)
    assert!(st.press(at(0.0, 0.0), &view(), &mut form));
    assert!(st.drag_to(at(140.0, 60.0), &view(), &mut form));
    assert!(st.dragging());
    assert!(st.band.is_some());
    assert_eq!(st.chosen, [true, true, false]);
    assert_eq!(form.selected(LIST), 0, "高亮落在第一个选中的行上");
    assert!(text_of(&form, PICKED).contains("已选 2 行（共 3 行）"));
    assert!(st.release(&mut form));
    assert!(!st.dragging());
    assert!(st.band.is_none());
    assert_eq!(st.chosen, [true, true, false], "拖出来的选择松手后留着");
    let (text, lines) = copied(click(&mut st, &mut form, "copy"));
    assert_eq!((text.as_str(), lines), ("Hello world\nSecond", 2));

    // 反方向拖也一样；框里一行也没有就什么也没选，复制与另存为停用
    assert!(st.press(at(500.0, 150.0), &view(), &mut form));
    assert!(st.drag_to(at(400.0, 100.0), &view(), &mut form));
    assert!(st.release(&mut form));
    assert_eq!(st.chosen, [false; 3]);
    assert!(text_of(&form, PICKED).contains("没有选中任何一行"));
    assert_eq!(form.button_enabled("copy"), Some(false));
    assert_eq!(form.button_enabled("save"), Some(false));
    assert!(matches!(click(&mut st, &mut form, "copy"), Outcome::Stay));
    assert!(matches!(click(&mut st, &mut form, "save"), Outcome::Stay));

    // 点一下空白处回到全选，按钮也回来
    st.press(at(300.0, 300.0), &view(), &mut form);
    st.release(&mut form);
    assert_eq!(st.chosen, [true; 3]);
    assert_eq!(form.button_enabled("copy"), Some(true));
}

#[test]
fn dragging_without_pressing_does_nothing() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    assert!(!st.drag_to(at(100.0, 100.0), &view(), &mut form));
    assert_eq!(st.chosen, [true; 3]);
}

#[test]
fn the_cursor_is_text_over_a_line_and_a_cross_elsewhere() {
    let fake = fake();
    let (mut st, mut form) = setup(&fake);
    assert_eq!(st.cursor(at(55.0, 56.0), &view()), CursorIcon::Default);
    finish(&mut st, &mut form);
    assert_eq!(st.cursor(at(55.0, 56.0), &view()), CursorIcon::Text);
    assert_eq!(st.cursor(at(300.0, 300.0), &view()), CursorIcon::Crosshair);
    // 拖框的时候一直是十字，哪怕指针正压着一行
    st.press(at(0.0, 0.0), &view(), &mut form);
    st.drag_to(at(140.0, 60.0), &view(), &mut form);
    assert_eq!(st.cursor(at(55.0, 56.0), &view()), CursorIcon::Crosshair);
}

#[test]
fn overlapping_boxes_pick_the_smallest_and_the_slack_widens_every_edge() {
    let lines = [line(0, 0, 100, 100), line(10, 10, 20, 20)];
    assert_eq!(line_at(&lines, (15.0, 15.0), 0.0), Some(1), "叠着的取小的");
    assert_eq!(line_at(&lines, (60.0, 60.0), 0.0), Some(0));
    assert_eq!(line_at(&lines, (101.0, 50.0), 0.0), None);
    assert_eq!(line_at(&lines, (101.0, 50.0), 1.5), Some(0));
    assert_eq!(line_at(&lines, (50.0, -1.0), 1.5), Some(0));
    assert_eq!(line_at(&[], (0.0, 0.0), 5.0), None);
}

#[test]
fn a_frame_catches_the_lines_whose_centre_is_inside_it_whichever_way_it_was_dragged() {
    let lines = [line(0, 0, 10, 10), line(100, 0, 10, 10)];
    assert_eq!(lines_in(&lines, (0.0, 0.0), (50.0, 50.0)), [true, false]);
    assert_eq!(lines_in(&lines, (50.0, 50.0), (0.0, 0.0)), [true, false]);
    assert_eq!(lines_in(&lines, (0.0, 50.0), (200.0, 0.0)), [true, true]);
    // 框缩成中心点也算盖住
    assert_eq!(lines_in(&lines, (5.0, 5.0), (5.0, 5.0)), [true, false]);
    assert_eq!(lines_in(&[], (0.0, 0.0), (1.0, 1.0)), Vec::<bool>::new());
}

// ───────────── 重新识别 ─────────────

#[test]
fn recognizing_again_reads_the_boxes_and_drops_the_old_result() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    form.set_text(LANGS, "zh-Hans, en");
    click(&mut st, &mut form, "again");
    assert!(st.lines.is_empty() && st.chosen.is_empty());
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
    assert_ne!(text_of(&form, NOTE), NOTE_TEXT, "底下的提示换成了原因");
    // 改回去、随便动一下别的：提示回到平常的
    form.set_text(LANGS, "en");
    st.on_event(&mut form, Event::Changed(LANGS));
    assert_eq!(text_of(&form, NOTE), NOTE_TEXT);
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
    st.press(at(55.0, 56.0), &v, &mut form);
    st.release(&mut form);
    let one = paint(&st, &v);
    assert!(away(one[132 * CW + 100]) > away(one[76 * CW + 100]) * 3);
    assert_ne!(one[76 * CW + 100], BASE, "没选的也还看得见");
}

#[test]
fn the_frame_being_dragged_is_drawn_and_painting_never_panics_off_screen() {
    let fake = fake();
    let (mut st, mut form) = ready(&fake);
    let v = view();
    st.press(at(0.0, 0.0), &v, &mut form);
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
