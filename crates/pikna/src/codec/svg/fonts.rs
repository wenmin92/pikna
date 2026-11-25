//! SVG 里文字用的系统字体（特性 `svg-text`）。

use std::sync::{Arc, OnceLock};

use resvg::usvg::fontdb::Database;

/// 要不要加载系统字体：有 `<text>`，或者有内嵌的 SVG（base64 里看不出来，宁可多加载）。
pub(super) fn needed(text: &str) -> bool {
    text.contains("<text") || text.contains("svg+xml")
}

/// 系统字体库：第一次要用时才扫描，之后复用（字体文件是内存映射的，不占多少内存）。
pub(super) fn system() -> Arc<Database> {
    static FONTS: OnceLock<Arc<Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = Database::new();
            db.load_system_fonts();
            generic_families(&mut db);
            Arc::new(db)
        })
        .clone()
}

/// `serif`、`sans-serif`、`monospace` 这些通用字体族对应哪一款：库里的默认值是 Windows 上的名字，
/// 别的系统上没有，就从各系统常见的字体里挑装了的第一款。
fn generic_families(db: &mut Database) {
    const SERIF: &[&str] = &[
        "Times New Roman",
        "Noto Serif",
        "DejaVu Serif",
        "Liberation Serif",
        "Songti SC",
        "SimSun",
    ];
    const SANS: &[&str] = &[
        "Arial",
        "Segoe UI",
        "Helvetica Neue",
        "Helvetica",
        "Noto Sans",
        "DejaVu Sans",
        "Liberation Sans",
        "Microsoft YaHei",
        "PingFang SC",
    ];
    const MONO: &[&str] = &[
        "Courier New",
        "Consolas",
        "Menlo",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Noto Sans Mono",
    ];
    fn installed(db: &Database, names: &[&'static str]) -> Option<&'static str> {
        names.iter().copied().find(|name| {
            db.faces().any(|face| {
                face.families
                    .iter()
                    .any(|(family, _)| family.eq_ignore_ascii_case(name))
            })
        })
    }
    if let Some(name) = installed(db, SERIF) {
        db.set_serif_family(name);
    }
    if let Some(name) = installed(db, SANS) {
        db.set_sans_serif_family(name);
    }
    if let Some(name) = installed(db, MONO) {
        db.set_monospace_family(name);
    }
}
