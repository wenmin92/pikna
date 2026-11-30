use std::fs;

use super::*;

/// 按 Windows、macOS 的脾气：名字不分大小写，规矩按 Windows 的来。
const WINDOWS: Fs = Fs {
    windows: true,
    insensitive: true,
};
/// 按 Linux 的脾气：区分大小写，只有 `/` 与空字符不行。
const LINUX: Fs = Fs {
    windows: false,
    insensitive: false,
};

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Civil {
    Civil {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }
}

fn entry(path: &str) -> Entry {
    Entry {
        path: PathBuf::from(path),
        modified: Some(civil(2026, 11, 30, 14, 25, 30)),
    }
}

fn entries(names: &[&str]) -> Vec<Entry> {
    names
        .iter()
        .map(|name| entry(&format!("shots/{name}")))
        .collect()
}

fn rule(pattern: &str) -> Rule {
    Rule {
        pattern: pattern.to_string(),
        ..Rule::default()
    }
}

fn names(plan: &Plan) -> Vec<&str> {
    plan.items.iter().map(|item| item.new.as_str()).collect()
}

fn verdicts(plan: &Plan) -> Vec<Verdict> {
    plan.items.iter().map(|item| item.verdict.clone()).collect()
}

fn planned(names: &[&str], rule: &Rule, others: &[&str], fs: Fs) -> Plan {
    let others: Vec<String> = others.iter().map(|s| s.to_string()).collect();
    plan_as(&entries(names), rule, &others, fs).expect("模板没问题")
}

// ---------- 模板 ----------

#[test]
fn a_pattern_is_split_into_text_and_tokens() {
    assert_eq!(
        parse_pattern("trip-{n}_{date}").unwrap(),
        [
            Piece::Text("trip-".into()),
            Piece::Number,
            Piece::Text("_".into()),
            Piece::Date
        ]
    );
    assert_eq!(
        parse_pattern("{name}{time}{folder}").unwrap(),
        [Piece::Name, Piece::Time, Piece::Folder]
    );
    assert!(parse_pattern("").unwrap().is_empty());
}

#[test]
fn tokens_ignore_case_and_doubled_braces_are_the_braces_themselves() {
    assert_eq!(
        parse_pattern("{NAME}-{N}").unwrap(),
        [Piece::Name, Piece::Text("-".into()), Piece::Number]
    );
    assert_eq!(
        parse_pattern("{{n}} {{ }}").unwrap(),
        [Piece::Text("{n} { }".into())]
    );
}

#[test]
fn a_badly_written_pattern_says_what_is_wrong() {
    let unknown = parse_pattern("a{nmae}b").unwrap_err();
    assert!(
        unknown.contains("{nmae}") && unknown.contains("{name}"),
        "{unknown}"
    );
    assert!(parse_pattern("a{n").unwrap_err().contains("没有配对"));
    assert!(parse_pattern("a}b").unwrap_err().contains("多出一个"));
    let long = "x".repeat(MAX_PATTERN_CHARS + 1);
    assert!(parse_pattern(&long).unwrap_err().contains("太长"));
    assert_eq!(check_pattern("{n}"), Ok(()));
    assert!(check_pattern("{").is_err());
}

#[test]
fn the_extension_case_has_three_spellings_that_round_trip() {
    for case in ExtCase::ALL {
        assert_eq!(ExtCase::parse(case.key()), Some(case));
        assert!(!case.label().is_empty());
    }
    assert_eq!(ExtCase::parse(" UPPER "), Some(ExtCase::Upper));
    assert_eq!(ExtCase::parse("title"), None);
    assert_eq!(ExtCase::default(), ExtCase::Keep);
}

// ---------- 算新名字 ----------

#[test]
fn the_default_rule_changes_nothing() {
    let plan = planned(&["a.jpg", "B.PNG", "c"], &Rule::default(), &[], LINUX);
    assert_eq!(names(&plan), ["a.jpg", "B.PNG", "c"]);
    assert_eq!(
        verdicts(&plan),
        [Verdict::Same, Verdict::Same, Verdict::Same]
    );
    assert_eq!(
        (plan.changes(), plan.unchanged(), plan.problems()),
        (0, 3, 0)
    );
    assert!(!plan.is_ready(), "没有要改的，也就没什么可动手的");
    // 模板留空也当作 {name}
    let blank = planned(&["a.jpg"], &rule("  "), &[], LINUX);
    assert_eq!(names(&blank), ["a.jpg"]);
}

#[test]
fn numbers_count_from_the_start_in_the_given_order_and_are_zero_padded() {
    let mut r = rule("trip-{n}");
    r.start = 8;
    r.digits = 3;
    let plan = planned(&["x.jpg", "y.png", "z.gif"], &r, &[], LINUX);
    assert_eq!(
        names(&plan),
        ["trip-008.jpg", "trip-009.png", "trip-010.gif"]
    );
    assert!(plan.is_ready());
    // 号码比位数长就照写，不截断
    r.start = 998;
    r.digits = 3;
    let wide = planned(&["a.jpg", "b.jpg", "c.jpg"], &r, &[], LINUX);
    assert_eq!(
        names(&wide),
        ["trip-998.jpg", "trip-999.jpg", "trip-1000.jpg"]
    );
    // 位数与起点都夹在允许的范围里
    r.digits = 0;
    r.start = 5;
    assert_eq!(names(&planned(&["a.jpg"], &r, &[], LINUX)), ["trip-5.jpg"]);
    r.digits = 99;
    r.start = u64::MAX;
    assert_eq!(
        names(&planned(&["a.jpg"], &r, &[], LINUX)),
        [format!("trip-{:09}.jpg", MAX_START)]
    );
}

#[test]
fn find_and_replace_touch_only_the_part_before_the_extension() {
    let mut r = rule("{name}");
    r.find = "IMG_".into();
    r.replace = "holiday-".into();
    let plan = planned(&["IMG_0001.jpg", "IMG_.IMG_", "photo.jpg"], &r, &[], LINUX);
    assert_eq!(
        names(&plan),
        ["holiday-0001.jpg", "holiday-.IMG_", "photo.jpg"]
    );
    assert_eq!(
        verdicts(&plan),
        [Verdict::Ready, Verdict::Ready, Verdict::Same]
    );
    // 区分大小写
    r.find = "img_".into();
    let case = planned(&["IMG_0001.jpg"], &r, &[], LINUX);
    assert_eq!(names(&case), ["IMG_0001.jpg"]);
    // 查找的字也出现在扩展名里时，扩展名不动
    r.find = "jpg".into();
    r.replace = "x".into();
    let ext = planned(&["jpg-1.jpg"], &r, &[], LINUX);
    assert_eq!(names(&ext), ["x-1.jpg"]);
}

#[test]
fn the_name_token_is_the_name_after_replacing() {
    let mut r = rule("[{name}]-{n}");
    r.find = " copy".into();
    let plan = planned(&["cat copy.jpg"], &r, &[], LINUX);
    assert_eq!(names(&plan), ["[cat]-001.jpg"]);
}

#[test]
fn the_extension_keeps_its_format_and_only_changes_case() {
    let mut r = Rule {
        ext: ExtCase::Lower,
        ..Rule::default()
    };
    let lower = planned(&["a.JPG", "b.Png", "c"], &r, &[], LINUX);
    assert_eq!(names(&lower), ["a.jpg", "b.png", "c"]);
    assert_eq!(
        verdicts(&lower),
        [Verdict::Ready, Verdict::Ready, Verdict::Same]
    );
    r.ext = ExtCase::Upper;
    let upper = planned(&["a.jpg", ".hidden"], &r, &[], LINUX);
    assert_eq!(names(&upper), ["a.JPG", ".hidden"]);
    // 多个点：只有最后一段是扩展名
    let multi = planned(&["a.tar.gz"], &rule("x-{n}"), &[], LINUX);
    assert_eq!(names(&multi), ["x-001.gz"]);
}

#[test]
fn date_and_time_come_from_the_modified_time() {
    let plan = planned(&["a.jpg"], &rule("{date}_{time}"), &[], LINUX);
    assert_eq!(names(&plan), ["20261130_142530.jpg"]);
    let mut gone = entries(&["a.jpg", "b.jpg"]);
    gone[1].modified = None;
    let plan = plan_as(&gone, &rule("{date}-{n}"), &[], LINUX).unwrap();
    assert_eq!(verdicts(&plan), [Verdict::Ready, Verdict::NoTime]);
    assert!(!plan.is_ready());
    assert!(plan.items[1].verdict.explain().contains("修改时间"));
    // 规则里没用到日期，读不出时间也无所谓
    let plan = plan_as(&gone, &rule("{n}"), &[], LINUX).unwrap();
    assert!(plan.is_ready());
}

#[test]
fn the_folder_token_is_the_name_of_the_folder_the_file_is_in() {
    let list = [entry("photos/2026/a.jpg"), entry("root.jpg")];
    let plan = plan_as(&list, &rule("{folder}-{n}"), &[], LINUX).unwrap();
    assert_eq!(names(&plan), ["2026-001.jpg", "-002.jpg"]);
}

#[test]
fn whitespace_around_the_new_name_is_dropped() {
    let plan = planned(&["a.jpg"], &rule("  {n}  "), &[], WINDOWS);
    assert_eq!(names(&plan), ["001.jpg"]);
}

#[test]
fn a_name_that_would_be_only_the_extension_is_refused() {
    let mut r = rule("{name}");
    r.find = "photo".into();
    let plan = planned(&["photo.jpg"], &r, &[], LINUX);
    assert_eq!(verdicts(&plan), [Verdict::Refused(Problem::Empty)]);
    assert_eq!(plan.items[0].new, "");
    assert!(plan.items[0].verdict.is_problem());
}

#[test]
fn names_the_system_would_refuse_are_flagged_by_its_rules() {
    // 冒号：Windows 不让用，Linux 无所谓
    let on_windows = planned(&["a.jpg"], &rule("a:{n}"), &[], WINDOWS);
    assert_eq!(
        verdicts(&on_windows),
        [Verdict::Refused(Problem::BadChar(':'))]
    );
    assert_eq!(on_windows.items[0].new, "a:001.jpg");
    let on_linux = planned(&["a.jpg"], &rule("a:{n}"), &[], LINUX);
    assert_eq!(verdicts(&on_linux), [Verdict::Ready]);
    // 路径分隔符哪儿都不行（会跑到别的文件夹去）
    let slash = planned(&["a.jpg"], &rule("x/{n}"), &[], LINUX);
    assert_eq!(verdicts(&slash), [Verdict::Refused(Problem::BadChar('/'))]);
    // 设备名
    let device = planned(&["a.jpg"], &rule("con"), &[], WINDOWS);
    assert!(matches!(
        &device.items[0].verdict,
        Verdict::Refused(Problem::Reserved(_))
    ));
}

// ---------- 撞名 ----------

#[test]
fn two_files_that_would_get_the_same_name_are_both_flagged() {
    let plan = planned(&["a.jpg", "b.jpg", "c.png"], &rule("same"), &[], LINUX);
    assert_eq!(
        verdicts(&plan),
        [Verdict::Duplicate, Verdict::Duplicate, Verdict::Ready]
    );
    assert_eq!(plan.problems(), 2);
    assert!(!plan.is_ready());
    assert!(Verdict::Duplicate.explain().contains("重"));
}

#[test]
fn names_differing_only_in_case_collide_only_where_names_ignore_case() {
    // A.jpg 不变，a-x.jpg 去掉“-x”之后叫 a.jpg：两个名字只差大小写
    let mut r = rule("{name}");
    r.find = "-x".into();
    r.replace = "".into();
    let names_in = ["A.jpg", "a-x.jpg"];
    let ignoring = planned(&names_in, &r, &[], WINDOWS);
    assert_eq!(
        verdicts(&ignoring),
        [Verdict::Duplicate, Verdict::Duplicate],
        "Windows 与 macOS 上 A.jpg 和 a.jpg 是同一个名字"
    );
    let respecting = planned(&names_in, &r, &[], LINUX);
    assert_eq!(verdicts(&respecting), [Verdict::Same, Verdict::Ready]);
}

#[test]
fn a_name_already_used_by_something_else_in_the_folder_is_taken() {
    let plan = planned(
        &["a.jpg", "b.jpg"],
        &rule("p-{n}"),
        &["P-002.JPG", "notes.txt", "p-001"],
        WINDOWS,
    );
    // p-001.jpg 不撞 p-001（没有扩展名）；p-002.jpg 撞了 P-002.JPG（不分大小写）
    assert_eq!(verdicts(&plan), [Verdict::Ready, Verdict::Taken]);
    assert!(Verdict::Taken.explain().contains("已经有"));
    // 区分大小写的系统上 P-002.JPG 是另一个名字
    let plan = planned(&["a.jpg", "b.jpg"], &rule("p-{n}"), &["P-002.JPG"], LINUX);
    assert_eq!(verdicts(&plan), [Verdict::Ready, Verdict::Ready]);
}

#[test]
fn a_chain_of_renames_is_not_a_collision_because_names_are_compared_after_the_change() {
    // 一批里的 1.jpg、2.jpg、3.jpg 改成 2.jpg、3.jpg、4.jpg：每个新名字都是另一个文件现在的名字，
    // 但那个文件也改走了，所以没有重名
    let mut r = rule("{n}");
    r.start = 2;
    r.digits = 1;
    let plan = planned(&["1.jpg", "2.jpg", "3.jpg"], &r, &[], LINUX);
    assert_eq!(names(&plan), ["2.jpg", "3.jpg", "4.jpg"]);
    assert_eq!(
        verdicts(&plan),
        [Verdict::Ready, Verdict::Ready, Verdict::Ready]
    );
}

#[test]
fn an_unchanged_file_whose_name_another_file_wants_is_a_collision() {
    let mut r = rule("{name}");
    r.find = "x".into();
    r.replace = "".into();
    // a.jpg 不变，ax.jpg 去掉 x 之后也想叫 a.jpg
    let plan = planned(&["a.jpg", "ax.jpg"], &r, &[], LINUX);
    assert_eq!(verdicts(&plan), [Verdict::Duplicate, Verdict::Duplicate]);
}

#[test]
fn the_moves_cover_only_the_files_that_change() {
    let mut r = rule("{n}");
    r.start = 1;
    r.digits = 1;
    let plan = planned(&["1.jpg", "b.jpg"], &r, &[], LINUX);
    assert_eq!(
        plan.moves(),
        [(PathBuf::from("shots/b.jpg"), PathBuf::from("shots/2.jpg"))]
    );
    assert_eq!(
        (plan.changes(), plan.unchanged(), plan.problems()),
        (1, 1, 0)
    );
}

#[test]
fn a_bad_pattern_stops_the_whole_plan() {
    let err = plan_as(&entries(&["a.jpg"]), &rule("{x}"), &[], LINUX).unwrap_err();
    assert!(err.contains("{x}"), "{err}");
}

#[test]
fn only_date_and_time_need_the_modified_time() {
    assert!(needs_time("{date}"));
    assert!(needs_time("a-{TIME}-{n}"));
    assert!(!needs_time("{name}-{n}-{folder}"));
    assert!(!needs_time("plain"));
    assert!(!needs_time(""));
    // 写得不对的模板另有报错，这里当作没用
    assert!(!needs_time("{date"));
    assert!(!needs_time("{x}{date}"));
}

// ---------- 真去改 ----------

/// 一个独占的临时文件夹，用完即删。
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-batch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// 写一个文件，内容就是它的名字（看内容就知道是哪个文件挪到了哪里）。
    fn add(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, name).unwrap();
        path
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn listing(&self) -> Vec<String> {
        let mut found: Vec<String> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        found
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_modified_time_of_a_real_file_is_a_plausible_local_time() {
    let dir = Dir::new("mtime");
    let path = dir.add("a.jpg");
    let when = modified_of(&path).expect("刚写的文件有修改时间");
    assert!((2020..=2200).contains(&when.year), "{when:?}");
    assert!((1..=12).contains(&when.month) && (1..=31).contains(&when.day));
    assert!(modified_of(&dir.at("missing.jpg")).is_none());
}

#[test]
fn the_other_names_in_a_folder_are_everything_not_in_the_batch() {
    let dir = Dir::new("others");
    let a = dir.add("a.jpg");
    let b = dir.add("b.png");
    dir.add("notes.txt");
    dir.add("UPPER.JPG");
    fs::create_dir(dir.at("sub")).unwrap();

    let mut others = others_in(&dir.0, &[a.clone(), b]);
    others.sort();
    assert_eq!(others, ["UPPER.JPG", "notes.txt", "sub"]);
    // 整个文件夹都是这一批：没有别的
    let all: Vec<PathBuf> = ["a.jpg", "b.png", "notes.txt", "UPPER.JPG", "sub"]
        .iter()
        .map(|name| dir.at(name))
        .collect();
    assert!(others_in(&dir.0, &all).is_empty());
    // 读不了的文件夹当作没有别的东西
    assert!(others_in(&dir.at("missing"), &[a]).is_empty());
}

#[test]
fn a_relative_file_name_is_looked_up_in_the_current_folder() {
    // 相对路径的父文件夹是空路径；换成“.”去读，不能因为读不了就算没有别的东西
    let listed = [PathBuf::from("Cargo.toml")];
    let others = others_in(Path::new(""), &listed);
    assert!(!others.is_empty(), "测试在 crate 目录里跑，那里有别的文件");
    assert!(!others.iter().any(|name| name == "Cargo.toml"));
}

#[test]
fn an_undo_belongs_to_the_folder_the_batch_was_done_in() {
    let done = vec![
        (PathBuf::from("pics/a.jpg"), PathBuf::from("pics/b.jpg")),
        (PathBuf::from("pics/b.jpg"), PathBuf::from("pics/a.jpg")),
    ];
    assert!(happened_in(&done, Path::new("pics")));
    assert!(!happened_in(&done, Path::new("other")));
    assert!(!happened_in(&done, Path::new("pics/sub")));
    assert!(!happened_in(&[], Path::new("pics")));
}

#[test]
fn plain_renames_are_done_and_keep_the_contents() {
    let dir = Dir::new("plain");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    execute_as(&[(a, dir.at("one.jpg")), (b, dir.at("two.jpg"))], LINUX).unwrap();
    assert_eq!(dir.listing(), ["one.jpg", "two.jpg"]);
    assert_eq!(dir.read("one.jpg"), "a.jpg");
    assert_eq!(dir.read("two.jpg"), "b.jpg");
}

#[test]
fn two_files_can_swap_names() {
    let dir = Dir::new("swap");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    execute_as(&[(a, dir.at("b.jpg")), (b, dir.at("a.jpg"))], LINUX).unwrap();
    assert_eq!(dir.listing(), ["a.jpg", "b.jpg"]);
    assert_eq!(dir.read("a.jpg"), "b.jpg");
    assert_eq!(dir.read("b.jpg"), "a.jpg");
}

#[test]
fn a_chain_and_a_cycle_are_done_in_one_go() {
    let dir = Dir::new("chain");
    let (p1, p2, p3) = (dir.add("1.jpg"), dir.add("2.jpg"), dir.add("3.jpg"));
    // 1→2、2→3、3→4：首尾相接
    execute_as(
        &[
            (p1, dir.at("2.jpg")),
            (p2, dir.at("3.jpg")),
            (p3, dir.at("4.jpg")),
        ],
        LINUX,
    )
    .unwrap();
    assert_eq!(dir.listing(), ["2.jpg", "3.jpg", "4.jpg"]);
    assert_eq!(
        (dir.read("2.jpg"), dir.read("3.jpg"), dir.read("4.jpg")),
        (
            "1.jpg".to_string(),
            "2.jpg".to_string(),
            "3.jpg".to_string()
        )
    );
    // 2→3、3→4、4→2：转一圈
    execute_as(
        &[
            (dir.at("2.jpg"), dir.at("3.jpg")),
            (dir.at("3.jpg"), dir.at("4.jpg")),
            (dir.at("4.jpg"), dir.at("2.jpg")),
        ],
        LINUX,
    )
    .unwrap();
    assert_eq!(dir.listing(), ["2.jpg", "3.jpg", "4.jpg"]);
    assert_eq!(
        (dir.read("2.jpg"), dir.read("3.jpg"), dir.read("4.jpg")),
        (
            "3.jpg".to_string(),
            "1.jpg".to_string(),
            "2.jpg".to_string()
        )
    );
}

#[test]
fn changing_only_the_case_goes_through_a_temporary_name_where_names_ignore_case() {
    let dir = Dir::new("case");
    let a = dir.add("case.jpg");
    // 按“不分大小写”的算：目标与来源是同一个名字，得绕一下；不论本机的文件系统是哪种，结果都是新写法
    execute_as(&[(a, dir.at("CASE.jpg"))], WINDOWS).unwrap();
    assert_eq!(dir.listing(), ["CASE.jpg"]);
    assert_eq!(dir.read("CASE.jpg"), "case.jpg");
}

#[test]
fn nothing_is_overwritten_and_nothing_changes_if_a_target_is_taken() {
    let dir = Dir::new("taken");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    dir.add("keep.jpg");
    let why = execute_as(&[(a, dir.at("x.jpg")), (b, dir.at("keep.jpg"))], LINUX).unwrap_err();
    assert!(
        why.contains("keep.jpg") && why.contains("一个也没有改"),
        "{why}"
    );
    assert_eq!(dir.listing(), ["a.jpg", "b.jpg", "keep.jpg"]);
    assert_eq!(dir.read("keep.jpg"), "keep.jpg");
}

#[test]
fn two_files_wanting_one_name_and_missing_files_change_nothing() {
    let dir = Dir::new("bad");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    let why = execute_as(&[(a, dir.at("same.jpg")), (b, dir.at("same.jpg"))], LINUX).unwrap_err();
    assert!(
        why.contains("same.jpg") && why.contains("两个文件"),
        "{why}"
    );
    let why = execute_as(&[(dir.at("gone.jpg"), dir.at("x.jpg"))], LINUX).unwrap_err();
    assert!(why.contains("gone.jpg") && why.contains("找不到"), "{why}");
    assert_eq!(dir.listing(), ["a.jpg", "b.jpg"]);
}

#[test]
fn a_failure_halfway_puts_everything_back() {
    let dir = Dir::new("rollback");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    let c = dir.add("c.jpg");
    // 第三个的目标在一个不存在的文件夹里：动手之前看不出来，做到那一步才失败
    let why = execute_as(
        &[
            (a, dir.at("one.jpg")),
            (b, dir.at("two.jpg")),
            (c, dir.at("no-such-folder").join("three.jpg")),
        ],
        LINUX,
    )
    .unwrap_err();
    assert!(why.contains("c.jpg") && why.contains("three.jpg"), "{why}");
    assert!(why.contains("退回"), "{why}");
    assert_eq!(dir.listing(), ["a.jpg", "b.jpg", "c.jpg"]);
    assert_eq!(dir.read("a.jpg"), "a.jpg");
    assert_eq!(dir.read("b.jpg"), "b.jpg");
}

#[test]
fn a_failure_in_the_last_step_of_a_swap_also_puts_everything_back() {
    let dir = Dir::new("rollback-swap");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    let c = dir.add("c.jpg");
    // a、b 对调要绕临时名；c 的目标放不下：先做完对调的第一步，最后的步骤失败时全部退回
    let why = execute_as(
        &[
            (a, dir.at("b.jpg")),
            (b, dir.at("a.jpg")),
            (c, dir.at("missing").join("c2.jpg")),
        ],
        LINUX,
    )
    .unwrap_err();
    assert!(why.contains("c2.jpg"), "{why}");
    assert_eq!(dir.listing(), ["a.jpg", "b.jpg", "c.jpg"]);
    assert_eq!(dir.read("a.jpg"), "a.jpg");
    assert_eq!(dir.read("b.jpg"), "b.jpg");
}

#[test]
fn no_temporary_names_are_left_behind() {
    let dir = Dir::new("temp");
    let a = dir.add("a.jpg");
    let b = dir.add("b.jpg");
    execute_as(&[(a, dir.at("b.jpg")), (b, dir.at("a.jpg"))], LINUX).unwrap();
    assert!(
        dir.listing()
            .iter()
            .all(|name| !name.starts_with(".pikna-rename")),
        "{:?}",
        dir.listing()
    );
}

#[test]
fn moves_that_change_nothing_are_skipped() {
    let dir = Dir::new("noop");
    let a = dir.add("a.jpg");
    execute_as(&[(a.clone(), a)], LINUX).unwrap();
    execute_as(&[], LINUX).unwrap();
    assert_eq!(dir.listing(), ["a.jpg"]);
}

#[test]
fn a_plan_made_for_a_real_folder_can_be_carried_out_and_taken_back() {
    let dir = Dir::new("end-to-end");
    for name in ["IMG_2.JPG", "IMG_10.PNG", "notes.txt", "IMG_1.JPG"] {
        dir.add(name);
    }
    // 参加的是三张图（按自然顺序：1、2、10）；notes.txt 不在这一批里，但它的名字也不能撞
    let list: Vec<Entry> = ["IMG_1.JPG", "IMG_2.JPG", "IMG_10.PNG"]
        .iter()
        .map(|name| Entry {
            path: dir.at(name),
            modified: None,
        })
        .collect();
    let mut r = rule("trip-{n}");
    r.digits = 2;
    r.ext = ExtCase::Lower;
    let plan = plan_as(&list, &r, &["notes.txt".to_string()], LINUX).unwrap();
    assert!(plan.is_ready());
    assert_eq!(names(&plan), ["trip-01.jpg", "trip-02.jpg", "trip-03.png"]);

    let moves = plan.moves();
    execute_as(&moves, LINUX).unwrap();
    assert_eq!(
        dir.listing(),
        ["notes.txt", "trip-01.jpg", "trip-02.jpg", "trip-03.png"]
    );
    assert_eq!(dir.read("trip-01.jpg"), "IMG_1.JPG");
    assert_eq!(dir.read("trip-03.png"), "IMG_10.PNG");

    // 反过来就是撤销
    let back: Vec<Move> = moves.into_iter().map(|(from, to)| (to, from)).collect();
    execute_as(&back, LINUX).unwrap();
    assert_eq!(
        dir.listing(),
        ["IMG_1.JPG", "IMG_10.PNG", "IMG_2.JPG", "notes.txt"]
    );
    assert_eq!(dir.read("IMG_10.PNG"), "IMG_10.PNG");
}
