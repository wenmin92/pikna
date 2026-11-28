use super::*;

#[test]
fn a_name_typed_without_an_extension_gets_txt() {
    assert_eq!(
        with_extension(PathBuf::from("C:/x/notes")),
        PathBuf::from("C:/x/notes.txt")
    );
    // 以点开头的名字没有扩展名（整个都是名字）：照样在后面补，不吞掉原来的名字
    assert_eq!(
        with_extension(PathBuf::from("C:/x/.hidden")),
        PathBuf::from("C:/x/.hidden.txt")
    );
}

#[test]
fn a_typed_extension_is_respected_even_when_it_is_not_txt() {
    for name in [
        "C:/x/notes.txt",
        "C:/x/notes.md",
        "C:/x/a.b.csv",
        "C:/x/NOTES.TXT",
    ] {
        assert_eq!(with_extension(PathBuf::from(name)), PathBuf::from(name));
    }
}
