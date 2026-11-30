use super::*;

#[test]
fn without_a_reference_the_two_sides_are_the_original_and_the_edited_picture() {
    let plain = ("原图".to_string(), "编辑后".to_string());
    assert_eq!(labels(None, Some("a.png".into())), plain);
    // 没有参照时，这张图叫什么都不影响标签
    assert_eq!(labels(None, None), plain);
}

#[test]
fn against_a_reference_both_sides_are_named_after_their_pictures() {
    let (other, this) = labels(Some("ref.png"), Some("now.png".into()));
    assert_eq!(other, "参照图：ref.png");
    assert_eq!(this, "now.png");
    // 认不出这张图是谁：不空着，写“这张图”
    assert_eq!(labels(Some("ref.png"), None).1, "这张图");
}

#[test]
fn an_edited_picture_is_marked_as_such_when_it_becomes_the_reference() {
    let name = |label: Option<&str>, edited| reference_name(label.map(String::from), edited);
    assert_eq!(name(Some("a.png"), false), "a.png");
    assert_eq!(name(Some("a.png"), true), "a.png（已编辑）");
    assert_eq!(name(None, false), "这张图");
    assert_eq!(name(None, true), "这张图（已编辑）");
}

#[test]
fn the_flash_after_setting_a_reference_tells_which_key_compares() {
    let said = set_flash("a.png", Some("D"));
    assert!(said.contains("a.png") && said.contains("按 D "), "{said}");
    // 没绑键：指路到命令，不会出现一个空的“按  ”
    let said = set_flash("a.png", None);
    assert!(
        said.contains("“对比”命令") && !said.contains("按 "),
        "{said}"
    );
}
