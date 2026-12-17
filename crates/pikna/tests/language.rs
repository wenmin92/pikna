//! End-to-end language precedence checks for the real executable.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const BASE: &str = env!("CARGO_TARGET_TMPDIR");

fn test_dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(BASE).join(format!(
        "pikna-language-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create the test config directory");
    dir
}

fn help_with(config: &str, env_lang: &str) -> String {
    let dir = test_dir();
    fs::write(dir.join("config.toml"), config).expect("write config.toml");
    let out = Command::new(env!("CARGO_BIN_EXE_pikna"))
        .arg("--help")
        .env("PIKNA_CONFIG_DIR", &dir)
        .env("PIKNA_LANG", env_lang)
        .output()
        .expect("run pikna --help");
    assert!(out.status.success(), "stderr: {:?}", out.stderr);
    String::from_utf8(out.stdout).expect("help output is UTF-8")
}

#[test]
fn a_fixed_language_setting_beats_the_environment_on_the_command_line() {
    let zh = help_with("[ui]\nlanguage = \"zh\"\n", "en");
    assert!(zh.contains("pikna：小巧的看图与转换工具"), "{zh}");

    let en = help_with("[ui]\nlanguage = \"en\"\n", "zh");
    assert!(
        en.contains("pikna: a tiny image viewer and converter"),
        "{en}"
    );
}

#[test]
fn an_automatic_language_setting_still_uses_the_environment() {
    let zh = help_with("[ui]\nlanguage = \"auto\"\n", "zh");
    assert!(zh.contains("pikna：小巧的看图与转换工具"), "{zh}");

    let en = help_with("[ui]\nlanguage = \"auto\"\n", "en_US");
    assert!(
        en.contains("pikna: a tiny image viewer and converter"),
        "{en}"
    );
}
