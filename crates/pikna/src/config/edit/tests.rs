use super::*;

fn plain<'a>(table: &'a str, key: &'a str) -> At<'a> {
    At {
        place: Place::Table(table),
        key,
        quote_key: false,
        same: None,
    }
}

fn str_value(s: &str) -> Value {
    Value::Str(s.to_string())
}

/// 设成 `value`，改完的文本必须仍读得通。
fn set_in(text: &str, table: &str, key: &str, value: Value) -> String {
    let out = set(text, &plain(table, key), &value).unwrap();
    assert_eq!(toml::parse(&out).problems, vec![], "改完读不通：\n{out}");
    out
}

/// 一份像模板那样的文件：每个设置都是一行被注释掉的示例。
const TEMPLATE: &str = "\
# 我的配置，改完保存

# 再次启动时交给已经开着的窗口
# single_instance = true

[view]
# background = \"#1b1b1b\"   # 画布底色
# border = \"#4c9aff\"       # 边框色

[slideshow]
# interval = 3     # 每张停留几秒
# loop = true

[keys]
# \"Q\" = \"exit\"
";

#[test]
fn a_live_line_only_has_its_value_replaced_and_keeps_its_comment() {
    let text = "# 说明\nsingle_instance = false   # 行尾说明\n[view]\nbackground = \"#111111\"\n";
    let out = set_in(text, "", "single_instance", Value::Bool(true));
    assert_eq!(
        out,
        "# 说明\nsingle_instance = true   # 行尾说明\n[view]\nbackground = \"#111111\"\n"
    );
    let out = set_in(text, "view", "background", str_value("#202020"));
    assert_eq!(
        out,
        "# 说明\nsingle_instance = false   # 行尾说明\n[view]\nbackground = \"#202020\"\n"
    );
}

#[test]
fn a_key_written_twice_changes_the_one_that_counts() {
    // 原文件本来就有“写了两次”的毛病，改完仍旧有；这里只看改的是不是算数的那一次
    let out = set("a = 1\na = 2\n", &plain("", "a"), &Value::Int(9)).unwrap();
    assert_eq!(out, "a = 1\na = 9\n");
}

#[test]
fn an_example_line_is_uncommented_and_keeps_its_explanation() {
    let out = set_in(TEMPLATE, "view", "background", str_value("#202020"));
    assert_eq!(
        out,
        TEMPLATE.replace(
            "# background = \"#1b1b1b\"   # 画布底色",
            "background = \"#202020\"   # 画布底色"
        )
    );
    // 别的行一个字都没动
    let out = set_in(TEMPLATE, "", "single_instance", Value::Bool(true));
    assert_eq!(
        out,
        TEMPLATE.replace("# single_instance = true", "single_instance = true")
    );
    let out = set_in(TEMPLATE, "slideshow", "interval", Value::Float(2.5));
    assert!(out.contains("interval = 2.5     # 每张停留几秒"), "{out}");
    assert!(out.contains("# loop = true"));
}

#[test]
fn an_indented_example_keeps_its_indentation() {
    let out = set_in("[t]\n  #   x = 1  # 注\n", "t", "x", Value::Int(2));
    assert_eq!(out, "[t]\n  x = 2  # 注\n");
}

#[test]
fn a_comment_that_only_mentions_the_key_is_not_an_example() {
    let text =
        "[view]\n# background 是画布底色\n# 例：background = \"#000\"\n# background = 红色\n";
    let out = set_in(text, "view", "background", str_value("#202020"));
    // 一行也没被当成示例：新写一行，放在表头下面
    assert_eq!(
        out,
        "[view]\nbackground = \"#202020\"\n# background 是画布底色\n# 例：background = \"#000\"\n# background = 红色\n"
    );
}

#[test]
fn an_example_in_another_table_is_left_alone() {
    // [slideshow] 里的 loop 示例不能被 [view] 的同名键认领，反过来也一样
    let text = "[view]\n[slideshow]\n# loop = true\n";
    let out = set_in(text, "view", "loop", Value::Bool(false));
    assert_eq!(out, "[view]\nloop = false\n[slideshow]\n# loop = true\n");
}

#[test]
fn a_new_line_goes_after_the_last_key_of_its_table() {
    let text = "[view]\nbackground = \"#111\"\n\n[slideshow]\nloop = false\n";
    let out = set_in(text, "view", "border", str_value("#222"));
    assert_eq!(
        out,
        "[view]\nbackground = \"#111\"\nborder = \"#222\"\n\n[slideshow]\nloop = false\n"
    );
}

#[test]
fn an_empty_table_gets_the_line_right_under_its_header() {
    let out = set_in(
        "[view]\n# 空的\n[slideshow]\n",
        "view",
        "border",
        str_value("#222"),
    );
    assert_eq!(out, "[view]\nborder = \"#222\"\n# 空的\n[slideshow]\n");
}

#[test]
fn a_missing_table_is_added_at_the_end_after_a_blank_line() {
    let out = set_in(
        "[view]\nborder = \"#222\"\n",
        "slideshow",
        "loop",
        Value::Bool(false),
    );
    assert_eq!(
        out,
        "[view]\nborder = \"#222\"\n\n[slideshow]\nloop = false\n"
    );
    // 末尾没有换行、或者已经有空行，都不会多出或少掉
    let out = set_in(
        "[view]\nborder = \"#222\"",
        "slideshow",
        "loop",
        Value::Bool(false),
    );
    assert_eq!(
        out,
        "[view]\nborder = \"#222\"\n\n[slideshow]\nloop = false\n"
    );
    let out = set_in("a = 1\n\n", "slideshow", "loop", Value::Bool(false));
    assert_eq!(out, "a = 1\n\n[slideshow]\nloop = false\n");
    let out = set_in("", "slideshow", "loop", Value::Bool(false));
    assert_eq!(out, "[slideshow]\nloop = false\n");
}

#[test]
fn a_root_key_goes_before_the_first_table_and_leaves_that_tables_comment_with_it() {
    let text = "# 我的配置\n\n# 外观\n[view]\nbackground = \"#111\"\n";
    let out = set_in(text, "", "single_instance", Value::Bool(true));
    assert_eq!(
        out,
        "# 我的配置\n\nsingle_instance = true\n\n# 外观\n[view]\nbackground = \"#111\"\n"
    );
    // 已经有别的根键：接在它后面
    let out = set_in("a = 1\n[view]\n", "", "b", Value::Int(2));
    assert_eq!(out, "a = 1\nb = 2\n[view]\n");
    // 没有任何表：放在文件末尾
    let out = set_in("# 只有注释\n", "", "single_instance", Value::Bool(true));
    assert_eq!(out, "# 只有注释\nsingle_instance = true\n");
    let out = set_in("", "", "single_instance", Value::Bool(true));
    assert_eq!(out, "single_instance = true\n");
}

#[test]
fn keys_that_need_quoting_are_quoted() {
    let at = At {
        place: Place::Table("keys"),
        key: "Ctrl+S",
        quote_key: true,
        same: None,
    };
    let out = set("", &at, &str_value("save")).unwrap();
    assert_eq!(out, "[keys]\n\"Ctrl+S\" = \"save\"\n");
    // 键名里有空格、冒号之类也一样
    let odd = At {
        key: "my key",
        quote_key: false,
        ..at
    };
    let out = set("", &odd, &Value::Int(1)).unwrap();
    assert_eq!(out, "[keys]\n\"my key\" = 1\n");
}

#[test]
fn a_key_is_matched_by_what_it_means_not_by_how_it_is_spelled() {
    let same = |k: &str| k.eq_ignore_ascii_case("ctrl+s");
    let at = At {
        place: Place::Table("keys"),
        key: "ctrl+s",
        quote_key: true,
        same: Some(&same),
    };
    let text = "[keys]\n\"Ctrl+S\" = \"print\"  # 我改的\n\"Q\" = \"exit\"\n";
    let out = set(text, &at, &str_value("save")).unwrap();
    assert_eq!(
        out,
        "[keys]\n\"Ctrl+S\" = \"save\"  # 我改的\n\"Q\" = \"exit\"\n"
    );
    // 示例行也按意思认
    let text = "[keys]\n# \"CTRL+s\" = \"print\"\n";
    let out = set(text, &at, &str_value("save")).unwrap();
    assert_eq!(out, "[keys]\n\"CTRL+s\" = \"save\"\n");
}

#[test]
fn unsetting_comments_the_line_out_and_setting_brings_it_back() {
    let text = "single_instance = true # 好\n[view]\nbackground = \"#222\"\n";
    let off = unset(text, &plain("", "single_instance")).unwrap();
    assert_eq!(
        off,
        "# single_instance = true # 好\n[view]\nbackground = \"#222\"\n"
    );
    assert_eq!(toml::parse(&off).problems, vec![]);
    assert!(toml::parse(&off).root().get("single_instance").is_none());
    // 再设一次：就是把那行放回来
    let on = set_in(&off, "", "single_instance", Value::Bool(true));
    assert_eq!(on, text);
}

#[test]
fn unsetting_something_that_is_not_there_changes_nothing() {
    for text in ["", "[view]\n", "[view]\nborder = \"#222\"\n", "# a = 1\n"] {
        assert_eq!(unset(text, &plain("view", "background")).unwrap(), text);
    }
    assert_eq!(unset("", &plain("", "x")).unwrap(), "");
}

#[test]
fn unsetting_covers_every_copy_and_keeps_indentation() {
    let text = "[t]\n  a = 1\nb = 2\na = 3 # 后面的\n";
    let out = unset(text, &plain("t", "a")).unwrap();
    assert_eq!(out, "[t]\n  # a = 1\nb = 2\n# a = 3 # 后面的\n");
    assert_eq!(toml::parse(&out).problems, vec![]);
}

#[test]
fn a_value_spread_over_several_lines_is_commented_out_whole() {
    let text = "[t]\na = [\n  1,\n  2,\n]\nb = 1\n";
    let out = unset(text, &plain("t", "a")).unwrap();
    assert_eq!(out, "[t]\n# a = [\n  # 1,\n  # 2,\n# ]\nb = 1\n");
    assert_eq!(toml::parse(&out).problems, vec![]);
    // 改它的值：整个数组换成新值，不会剩下零头
    let out = set_in(text, "t", "a", Value::Int(7));
    assert_eq!(out, "[t]\na = 7\nb = 1\n");
}

#[test]
fn crlf_a_bom_and_a_missing_final_newline_survive() {
    let text = "\u{feff}[view]\r\nbackground = \"#111\"\r\n";
    let out = set_in(text, "view", "border", str_value("#222"));
    assert_eq!(
        out,
        "\u{feff}[view]\r\nbackground = \"#111\"\r\nborder = \"#222\"\r\n"
    );
    let out = set_in(text, "slideshow", "loop", Value::Bool(true));
    assert_eq!(
        out,
        "\u{feff}[view]\r\nbackground = \"#111\"\r\n\r\n[slideshow]\r\nloop = true\r\n"
    );
    // 改已有的值、取消，BOM 与换行也都在
    let out = set_in(text, "view", "background", str_value("#333"));
    assert_eq!(out, "\u{feff}[view]\r\nbackground = \"#333\"\r\n");
    let out = unset(text, &plain("view", "background")).unwrap();
    assert_eq!(out, "\u{feff}[view]\r\n# background = \"#111\"\r\n");
    // 最后一行没有换行
    let out = set_in(
        "[view]\nbackground = \"#111\"",
        "view",
        "border",
        str_value("#222"),
    );
    assert_eq!(out, "[view]\nbackground = \"#111\"\nborder = \"#222\"\n");
    let out = set_in("[view]", "view", "border", str_value("#222"));
    assert_eq!(out, "[view]\nborder = \"#222\"\n");
}

#[test]
fn strings_are_written_the_way_the_template_recommends() {
    let run = |s: &str| str_literal(s);
    // 路径含反斜杠、命令行含双引号：单引号原样写
    assert_eq!(run(r#"mspaint.exe "%f""#), r#"'mspaint.exe "%f"'"#);
    assert_eq!(run(r"C:\Tools\a.exe"), r"'C:\Tools\a.exe'");
    // 单引号本身、控制字符：只能用双引号加转义
    assert_eq!(run(r#"it's "x""#), r#""it's \"x\"""#);
    assert_eq!(run("a\\b\nc"), "\"a\\\\b\\nc\"");
    // 平常的字和空串都用双引号
    assert_eq!(run("画图"), "\"画图\"");
    assert_eq!(run(""), "\"\"");
    // 每一种写出来都能原样读回
    for s in [
        r#"mspaint.exe "%f""#,
        r"C:\Tools\a.exe",
        r#"it's "x""#,
        "a\\b\nc\t",
        "画图 & 'Q'",
        "",
    ] {
        let out = set_in("", "t", "run", str_value(s));
        let doc = toml::parse(&out);
        assert_eq!(
            doc.table("t").unwrap().get("run").unwrap().value,
            str_value(s)
        );
    }
}

const TOOLS: &str = "\
single_instance = true

[[tool]]
name = \"画图\"
run = 'mspaint.exe \"%f\"'

[[tool]]
name = \"GIMP\"
run = \"gimp\"
key = \"Ctrl+E\"

[keys]
\"Q\" = \"exit\"
";

/// 第 n 个 `[[tool]]` 的表头在第几行。
fn tool_line(text: &str, n: usize) -> usize {
    toml::parse(text)
        .tables
        .iter()
        .filter(|t| t.repeated && t.name == "tool")
        .nth(n)
        .map(|t| t.line)
        .unwrap()
}

fn tool_at(line: usize, key: &str) -> At<'_> {
    At {
        place: Place::Tool(line),
        key,
        quote_key: false,
        same: None,
    }
}

#[test]
fn a_tools_keys_are_changed_inside_its_own_block() {
    let (first, second) = (tool_line(TOOLS, 0), tool_line(TOOLS, 1));
    let out = set(TOOLS, &tool_at(first, "name"), &str_value("小画家")).unwrap();
    assert_eq!(out, TOOLS.replacen("\"画图\"", "\"小画家\"", 1));
    // 缺的键写在这个工具自己的最后一行后面，不会跑到别的工具里
    let out = set(TOOLS, &tool_at(first, "key"), &str_value("Ctrl+P")).unwrap();
    assert_eq!(
        out,
        TOOLS.replacen(
            "run = 'mspaint.exe \"%f\"'\n",
            "run = 'mspaint.exe \"%f\"'\nkey = \"Ctrl+P\"\n",
            1
        )
    );
    // 第二个工具的键只在第二个里改
    let out = set(TOOLS, &tool_at(second, "key"), &str_value("F9")).unwrap();
    assert_eq!(out, TOOLS.replace("Ctrl+E", "F9"));
}

#[test]
fn a_tools_key_can_be_taken_away_and_a_missing_tool_is_an_error() {
    let second = tool_line(TOOLS, 1);
    let out = unset(TOOLS, &tool_at(second, "key")).unwrap();
    assert_eq!(out, TOOLS.replace("key = \"Ctrl+E\"", "# key = \"Ctrl+E\""));
    assert_eq!(toml::parse(&out).problems, vec![]);
    // 行号对不上任何 [[tool]]（文件在面板开着时被改过）
    assert!(set(TOOLS, &tool_at(1, "name"), &str_value("x")).is_err());
    assert!(unset(TOOLS, &tool_at(1, "name")).is_err());
    assert!(remove_tool(TOOLS, 1).is_err());
}

#[test]
fn removing_a_tool_takes_its_keys_and_one_blank_line() {
    let out = remove_tool(TOOLS, tool_line(TOOLS, 0)).unwrap();
    assert_eq!(
        out,
        "single_instance = true\n\n[[tool]]\nname = \"GIMP\"\nrun = \"gimp\"\nkey = \"Ctrl+E\"\n\n[keys]\n\"Q\" = \"exit\"\n"
    );
    let out = remove_tool(TOOLS, tool_line(TOOLS, 1)).unwrap();
    assert_eq!(
        out,
        "single_instance = true\n\n[[tool]]\nname = \"画图\"\nrun = 'mspaint.exe \"%f\"'\n\n[keys]\n\"Q\" = \"exit\"\n"
    );
    // 文件里最后的内容：前面隔着的空行也一起去掉
    let text = "a = 1\n\n[[tool]]\nrun = \"x\"\n";
    let out = remove_tool(text, tool_line(text, 0)).unwrap();
    assert_eq!(out, "a = 1\n");
    // 只有表头、没有键的工具
    let text = "[[tool]]\n[[tool]]\nrun = \"y\"\n";
    let out = remove_tool(text, tool_line(text, 0)).unwrap();
    assert_eq!(out, "[[tool]]\nrun = \"y\"\n");
    for text in [TOOLS, text] {
        for n in 0..2 {
            let out = remove_tool(text, tool_line(text, n)).unwrap();
            assert_eq!(toml::parse(&out).problems, vec![]);
        }
    }
}

#[test]
fn removing_a_tool_also_takes_the_keys_that_unsetting_commented_out() {
    // 取消 key 留下的那一行紧跟在最后一个生效的键后面，删工具时一起带走
    let text = "[[tool]]\nrun = \"a\"\n# key = \"F9\"\n\n[[tool]]\nrun = \"b\"\n";
    let out = remove_tool(text, tool_line(text, 0)).unwrap();
    assert_eq!(out, "[[tool]]\nrun = \"b\"\n");
    // 别的注释不动
    let text = "[[tool]]\nrun = \"a\"\n# 我的备忘\n\n[[tool]]\nrun = \"b\"\n";
    let out = remove_tool(text, tool_line(text, 0)).unwrap();
    assert_eq!(out, "# 我的备忘\n\n[[tool]]\nrun = \"b\"\n");
}

#[test]
fn a_new_tool_follows_the_last_one_or_goes_to_the_end() {
    let (name, run) = (str_value("看图"), str_value("viewer \"%f\""));
    let fields = [("name", &name), ("run", &run)];
    let out = append_tool(TOOLS, &fields);
    assert_eq!(
        out,
        TOOLS.replace(
            "key = \"Ctrl+E\"\n\n[keys]",
            "key = \"Ctrl+E\"\n\n[[tool]]\nname = \"看图\"\nrun = 'viewer \"%f\"'\n\n[keys]"
        )
    );
    assert_eq!(toml::parse(&out).problems, vec![]);
    let tools = toml::parse(&out)
        .tables
        .iter()
        .filter(|t| t.repeated && t.name == "tool")
        .count();
    assert_eq!(tools, 3);
    // 一个工具也没有：放在文件末尾，隔一个空行
    let out = append_tool("[keys]\n\"Q\" = \"exit\"\n", &fields);
    assert_eq!(
        out,
        "[keys]\n\"Q\" = \"exit\"\n\n[[tool]]\nname = \"看图\"\nrun = 'viewer \"%f\"'\n"
    );
    assert_eq!(
        append_tool("", &[("run", &run)]),
        "[[tool]]\nrun = 'viewer \"%f\"'\n"
    );
    // 最后一个工具后面没有换行
    let out = append_tool("[[tool]]\nrun = \"a\"", &[("run", &run)]);
    assert_eq!(
        out,
        "[[tool]]\nrun = \"a\"\n\n[[tool]]\nrun = 'viewer \"%f\"'\n"
    );
}

#[test]
fn editing_never_panics_on_garbage_and_always_returns_something_readable() {
    let garbage = [
        "",
        "[",
        "[[",
        "\"",
        "=",
        "a =",
        "a = [",
        "[view",
        "\u{feff}",
        "\u{feff}[[tool]]",
        "x = \"未结束\n[view]\n",
        "[[tool]]\nrun =\n",
        "\r\n\r\n",
        "# a = 1",
        "  # a = \"x\" # y",
    ];
    for text in garbage {
        let before = toml::parse(text).problems.len();
        for table in ["", "view"] {
            let out = set(text, &plain(table, "a"), &Value::Int(1)).unwrap();
            // 原来有问题的行还在，没有因为改动多出新的问题
            assert!(
                toml::parse(&out).problems.len() <= before,
                "{text:?} -> {out:?}"
            );
            let _ = unset(text, &plain(table, "a")).unwrap();
        }
        let _ = append_tool(text, &[("run", &str_value("x"))]);
        let _ = remove_tool(text, 1);
    }
}
