use std::path::PathBuf;

use super::*;
use crate::i18n::{with_lang, Lang};

fn file() -> PathBuf {
    Path::new("pics").join("my cat.png")
}

fn texts(parts: Vec<OsString>) -> Vec<String> {
    parts
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn expanded(run: &str) -> Vec<String> {
    texts(expand(run, &file()).unwrap_or_else(|why| panic!("{run}：{why}")))
}

// ---------- 切参数 ----------

#[test]
fn split_cuts_at_whitespace_and_keeps_quoted_parts_together() {
    assert_eq!(
        split("a  b\t c \"d e\" 'f g' h").unwrap(),
        ["a", "b", "c", "d e", "f g", "h"]
    );
    assert_eq!(
        split("  lead and trail  ").unwrap(),
        ["lead", "and", "trail"]
    );
}

#[test]
fn split_keeps_backslashes_and_the_other_kind_of_quote_inside_quotes() {
    assert_eq!(
        split(r#""C:\Program Files\Foo\foo.exe" %f"#).unwrap(),
        [r"C:\Program Files\Foo\foo.exe", "%f"]
    );
    assert_eq!(
        split(r#""it's" 'say "hi"'"#).unwrap(),
        ["it's", r#"say "hi""#]
    );
}

#[test]
fn split_allows_quotes_in_the_middle_of_an_argument() {
    assert_eq!(
        split(r#"--out="C:\My Dir\x" -v"#).unwrap(),
        [r"--out=C:\My Dir\x", "-v"]
    );
}

#[test]
fn split_keeps_empty_arguments_made_of_empty_quotes() {
    assert_eq!(split(r#"a "" b ''"#).unwrap(), ["a", "", "b", ""]);
    assert!(split("").unwrap().is_empty());
    assert!(split("   ").unwrap().is_empty());
}

#[test]
fn split_rejects_an_unclosed_quote() {
    let why = split("tool \"%f").unwrap_err();
    assert!(why.contains("没有配对") && why.contains('"'), "{why}");
    assert!(split("tool 'x").unwrap_err().contains('\''));
}

// ---------- 占位符 ----------

#[test]
fn placeholders_stand_for_parts_of_the_file_path() {
    let f = file();
    assert_eq!(
        expanded("tool %f"),
        ["tool".to_string(), f.display().to_string()]
    );
    assert_eq!(expanded("tool %d")[1], "pics");
    assert_eq!(expanded("tool %n")[1], "my cat.png");
    assert_eq!(expanded("tool %b")[1], "my cat");
}

#[test]
fn a_path_with_spaces_stays_one_argument_without_any_quoting() {
    let parts = expand("tool --open %f --fast", &file()).unwrap();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[2], file().as_os_str());
}

#[test]
fn placeholders_can_sit_inside_a_longer_argument() {
    let dir = "pics";
    assert_eq!(
        expanded("tool --out=%d/%b.webp"),
        ["tool".to_string(), format!("--out={dir}/my cat.webp")]
    );
    assert_eq!(expanded("tool %b-%b")[1], "my cat-my cat");
}

#[test]
fn a_command_without_placeholders_gets_the_file_appended() {
    let f = file();
    assert_eq!(
        expanded("viewer --fast"),
        [
            "viewer".to_string(),
            "--fast".to_string(),
            f.display().to_string()
        ]
    );
    assert_eq!(expanded("viewer").len(), 2);
}

#[test]
fn any_placeholder_turns_the_automatic_append_off() {
    assert_eq!(expanded("tool %d").len(), 2);
    assert_eq!(expanded("tool %n --x").len(), 3);
}

#[test]
fn double_percent_is_a_literal_percent_and_does_not_count_as_a_placeholder() {
    let parts = expanded("echo 100%%");
    assert_eq!(parts[1], "100%");
    assert_eq!(parts.len(), 3, "只有 %% 的命令行还是要补上文件");
    assert_eq!(
        expanded("echo %%f %f")[1],
        "%f",
        "%%f 是 % 加 f，不是占位符"
    );
}

#[test]
fn unknown_percent_sequences_are_kept_as_they_are() {
    let parts = expanded("tool %x 50% %USERPROFILE%");
    assert_eq!(parts[1], "%x");
    assert_eq!(parts[2], "50%");
    assert_eq!(parts[3], "%USERPROFILE%");
}

#[test]
fn an_empty_command_is_refused() {
    assert!(expand("  ", &file()).unwrap_err().contains("空"));
}

#[test]
fn a_file_without_a_parent_or_extension_still_expands() {
    let parts = texts(expand("tool %d|%n|%b", Path::new("noext")).unwrap());
    assert_eq!(parts[1], "|noext|noext");
}

// ---------- 启动 ----------

#[test]
fn launching_a_missing_program_says_which_one() {
    let why = launch("pikna-no-such-program-xyz %f", &file()).unwrap_err();
    assert!(why.contains("pikna-no-such-program-xyz"), "{why}");
    assert!(why.contains("找不到"), "{why}");
}

#[test]
fn launching_a_real_program_succeeds_and_does_not_wait() {
    let run = if cfg!(windows) { "cmd /c exit" } else { "true" };
    launch(run, &file()).unwrap();
}

#[test]
fn a_launch_error_for_a_bad_command_line_comes_back_unchanged() {
    assert!(launch("tool \"%f", &file())
        .unwrap_err()
        .contains("没有配对"));
}

#[test]
fn the_launch_errors_read_in_english_too() {
    with_lang(Lang::En, || {
        assert_eq!(
            split("tool \"a").unwrap_err(),
            "The quote \" in the command line has no matching one"
        );
        assert_eq!(
            expand("  ", &file()).unwrap_err(),
            "The command line is empty"
        );
        let missing = launch("pikna-no-such-program-xyz %f", &file()).unwrap_err();
        assert_eq!(
            missing,
            "Cannot find the program “pikna-no-such-program-xyz” \
             (check the path in run, or add its folder to PATH)"
        );
        let denied = describe(
            OsStr::new("tool"),
            &io::Error::from(io::ErrorKind::PermissionDenied),
        );
        assert_eq!(denied, "No permission to run “tool”");
        let other = describe(
            OsStr::new("tool"),
            &io::Error::from(io::ErrorKind::InvalidInput),
        );
        assert!(other.starts_with("Cannot start “tool”: "), "{other}");
    });
}
