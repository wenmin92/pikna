use super::*;

const VIEW: View = View {
    zoom: 2.5,
    ox: -120.0,
    oy: -40.0,
};

fn kept(file: &str, size: (f64, f64)) -> Option<KeptView> {
    Some((Source::file(file), size, VIEW))
}

#[test]
fn the_view_survives_a_reload_that_gives_the_same_size() {
    let got = reusable(
        kept("a.png", (800.0, 600.0)),
        &Source::file("a.png"),
        (800.0, 600.0),
    );
    assert_eq!(got, Some(VIEW));
}

#[test]
fn a_picture_of_another_size_starts_from_a_fresh_layout() {
    // 别处把图裁小了、改大了：原来的缩放与位置对不上，像刚打开那样重新排布
    for size in [(799.0, 600.0), (800.0, 601.0), (1600.0, 1200.0)] {
        let got = reusable(kept("a.png", (800.0, 600.0)), &Source::file("a.png"), size);
        assert_eq!(got, None, "{size:?}");
    }
}

#[test]
fn a_view_is_never_carried_over_to_another_file() {
    // 重新载入后用户又翻到了别的图（哪怕恰好一样大），记下的视图不能拿去用
    let got = reusable(
        kept("a.png", (800.0, 600.0)),
        &Source::file("b.png"),
        (800.0, 600.0),
    );
    assert_eq!(got, None);
}

#[test]
fn nothing_was_kept_when_there_was_no_picture_to_keep_it_from() {
    assert_eq!(reusable(None, &Source::file("a.png"), (800.0, 600.0)), None);
}

#[test]
fn a_page_of_a_document_keeps_its_view_under_the_document() {
    // 眼前是文档的某一页：记下的是文档本身（`present` 认的也是文档），页大小没变就继续用
    let doc = Source::file("book.pdf");
    let got = reusable(
        Some((doc.clone(), (595.0, 842.0), VIEW)),
        doc.page(3).document(),
        (595.0, 842.0),
    );
    assert_eq!(got, Some(VIEW));
}
