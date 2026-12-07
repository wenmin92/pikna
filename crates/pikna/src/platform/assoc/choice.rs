//! 要设成默认程序的格式：几组常见的组合，加上用户自己写的任意格式。
//!
//! 一份“格式表达式”是一串用空格、逗号或分号隔开的词，三条路（设置窗口、`pikna set-default`、配置文件里的
//! `default_app.formats`）写的都是这同一种东西。每个词是：
//! - 一组常见的组合的名字（[`PRESETS`]，如 `photos`），或者 `all`（pikna 愿意当默认程序的全部格式）；
//! - 一种格式的名字（[`Family::id`]，如 `jpeg`、`heif`）；
//! - 一个扩展名（`jpg`、`.HEIC`，不分大小写、点可有可无），指它所在的那一整类：写 `jpg` 与写 `jpeg` 一样，
//!   `.jpg`、`.jpeg`、`.jfif` 等都算，因为它们是同一种格式，共用同一个 ProgID。
//!
//! 词前面加 `-` 是去掉：`photos -gif` 是常用图片但不要 GIF。先把没带 `-` 的词都加进来，再把带 `-` 的去掉，
//! 与词写的先后无关。[`OPEN_WITH_ONLY`] 里的类别（PDF、设计软件的工程文件……）不会被设成默认，写了就说明为什么不行。

use super::{enabled_families, Family, FAMILIES, OPEN_WITH_ONLY};
use crate::i18n::{list_sep, n_, tr, tr_fmt, trn, Msg};

/// 一组常见的组合：命令行与配置里写它的名字，设置窗口里是一个勾选框。
pub struct Preset {
    /// 写在表达式里的名字（小写字母）。
    pub id: &'static str,
    pub label: Msg,
    /// 面板上写在名字后面的成员（给人看的写法）。
    pub members: Msg,
    /// 组里的类别（[`Family::id`]）。
    pub families: &'static [&'static str],
}

/// 全部组合。每个愿意当默认的类别恰好属于其中一组（`tests` 里查）；`all` 是另外的保留字，不在这张表里。
pub const PRESETS: &[Preset] = &[
    Preset {
        id: "photos",
        label: n_("常用图片"),
        members: n_("PNG、JPEG、GIF、WebP、BMP、TIFF"),
        families: &["png", "jpeg", "gif", "webp", "bmp", "tiff"],
    },
    Preset {
        id: "modern",
        label: n_("较新的压缩格式"),
        members: n_("HEIC、AVIF、JPEG XL、JPEG XR、JPEG 2000"),
        families: &["heif", "avif", "jxl", "jxr", "jpx"],
    },
    Preset {
        id: "raw",
        label: n_("相机原片"),
        members: n_("CR2、NEF、ARW、DNG 等各家的 RAW"),
        families: &["raw"],
    },
    Preset {
        id: "design",
        label: n_("矢量与设计稿"),
        members: n_("SVG、PSD、EMF/WMF"),
        families: &["svg", "psd", "emf"],
    },
    Preset {
        id: "icons",
        label: n_("图标"),
        members: n_("ICO/CUR、ICNS"),
        families: &["ico", "icns"],
    },
    Preset {
        id: "pro",
        label: n_("高动态范围与影视"),
        members: n_("OpenEXR、HDR、DPX、Cineon"),
        families: &["exr", "hdr", "dpx", "cineon"],
    },
    Preset {
        id: "game",
        label: n_("游戏与 3D 贴图"),
        members: n_("TGA、DDS、KTX、ASTC、PKM、PVR、QOI"),
        families: &["tga", "dds", "ktx", "astc", "pkm", "pvr", "qoi"],
    },
    Preset {
        id: "legacy",
        label: n_("老格式"),
        members: n_("PCX、DCX、PNM、SGI、Sun、XBM、XPM、WBMP、XWD、IFF、PICT"),
        families: &[
            "pcx", "dcx", "pnm", "sgi", "sun", "xbm", "xpm", "wbmp", "xwd", "ilbm", "pict",
        ],
    },
    Preset {
        id: "comic",
        label: n_("漫画压缩包"),
        members: n_("CBZ、CBR、CB7、CBT"),
        families: &["comic"],
    },
];

/// 保留字：pikna 愿意当默认程序的全部格式。
const ALL: &str = "all";

/// 没写过时用的表达式：常用图片。
pub const DEFAULT_FORMATS: &str = "photos";

/// 选出来的格式：类别的 id，按 [`FAMILIES`] 里的顺序排，不重复。
#[derive(Debug, PartialEq, Eq)]
pub struct Selection {
    ids: Vec<&'static str>,
}

impl Selection {
    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(&id)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// 选出来的类别。
    #[cfg(test)]
    pub fn ids(&self) -> &[&'static str] {
        &self.ids
    }

    /// 一句话说选了什么：几种格式、叫什么，以及这个构建里它们一共有几个扩展名。名字太多就只列前几个。
    pub fn describe(&self) -> String {
        let labels: Vec<&str> = self
            .ids
            .iter()
            .filter_map(|id| family_named(id))
            .map(|f| f.label.tr())
            .collect();
        let exts: usize = enabled_families()
            .iter()
            .filter(|(family, _)| self.contains(family.id))
            .map(|(_, exts)| exts.len())
            .sum();
        let shown = if labels.len() > NAMES_SHOWN {
            tr_fmt!("{} 等", labels[..NAMES_SHOWN].join(list_sep()))
        } else {
            labels.join(list_sep())
        };
        // 两个数各分单复数，所以数量各写一句，外面的框架再套一句
        tr_fmt!(
            "{formats}（{exts}）：{shown}",
            formats = trn!(labels.len(), "{count} 种格式", count = labels.len()),
            exts = trn!(exts, "{count} 个扩展名", count = exts),
            shown = shown
        )
    }
}

/// [`Selection::describe`] 里最多列几个格式的名字。
const NAMES_SHOWN: usize = 5;

/// 表达式分成词：空格、逗号、分号（中文的也行）都是分隔。
fn words(expr: &str) -> impl Iterator<Item = &str> {
    expr.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '，' | '；' | '、'))
        .filter(|w| !w.is_empty())
}

/// 愿意当默认程序的类别。
fn offered(family: &Family) -> bool {
    !OPEN_WITH_ONLY.contains(&family.id)
}

fn family_named(id: &str) -> Option<&'static Family> {
    FAMILIES.iter().find(|f| f.id == id)
}

/// 一个词指的类别（可以是一组）。
fn resolve(word: &str) -> Result<Vec<&'static Family>, String> {
    let name = word.trim_start_matches('.').to_lowercase();
    if name == ALL {
        return Ok(FAMILIES.iter().filter(|f| offered(f)).collect());
    }
    if let Some(preset) = PRESETS.iter().find(|p| p.id == name) {
        return Ok(preset
            .families
            .iter()
            .filter_map(|id| family_named(id))
            .collect());
    }
    let family = family_named(&name)
        .or_else(|| FAMILIES.iter().find(|f| f.exts.contains(&name.as_str())))
        .ok_or_else(|| {
            let presets: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
            tr_fmt!("不认识“{word}”：可以写组合名（{presets}、all）、格式名（如 jpeg、heif）或扩展名（如 jpg、heic）", presets = presets.join(list_sep()), word = word)
        })?;
    if offered(family) {
        Ok(vec![family])
    } else {
        Err(tr_fmt!(
            "“{word}”不会被设成默认：{family}另有自己的默认程序，pikna 只把它放进右键“打开方式”",
            family = family.label,
            word = word
        ))
    }
}

/// `pikna set-default --list` 的输出：能写的组合、格式名与写法。
pub fn listing() -> String {
    let mut out = String::from(tr("组合（写它的名字，就是选了这一组）：\n"));
    for preset in PRESETS {
        out.push_str(&tr_fmt!(
            "  {}{}：{}\n",
            format!("{:<8}", preset.id),
            preset.label,
            preset.members
        ));
    }
    out.push_str(&tr_fmt!(
        "  {ALL}以上全部（不含只放进“打开方式”的 PDF、设计软件的工程文件等）\n\n",
        ALL = format!("{:<8}", ALL)
    ));
    out.push_str(
        tr("也可以直接写格式名或扩展名（写 jpg 与写 jpeg 一样，指它所在的整类格式，不分大小写、点可有可无）；\n\
         词前面加 - 是去掉，写的先后不碍事：\n  photos heic -gif\n\n格式名：\n"),
    );
    let mut line = String::from(" ");
    for family in FAMILIES.iter().filter(|f| offered(f)) {
        if line.len() + family.id.len() + 1 > LISTING_WIDTH {
            out.push_str(&line);
            out.push('\n');
            line = String::from(" ");
        }
        line.push(' ');
        line.push_str(family.id);
    }
    out.push_str(&line);
    out.push('\n');
    out
}

/// [`listing`] 里格式名每行排到多宽（字符数）。
const LISTING_WIDTH: usize = 78;

/// 把表达式写成规范的样子：词之间只留一个空格（逗号、分号之类的分隔都换成空格），词本身不动。
pub fn normalize(expr: &str) -> String {
    words(expr).collect::<Vec<_>>().join(" ")
}

/// 读一份表达式。写错了（不认识的词、什么也没选、全被去掉了）就说为什么。
pub fn parse(expr: &str) -> Result<Selection, String> {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for word in words(expr) {
        match word.strip_prefix('-') {
            Some("") => return Err(tr("“-”后面要写要去掉的格式，如 -gif").into()),
            Some(rest) => removed.extend(resolve(rest)?),
            None => added.extend(resolve(word)?),
        }
    }
    if added.is_empty() {
        return Err(if removed.is_empty() {
            tr("还没有选格式：写组合名（如 photos）或格式（如 jpg heic）").into()
        } else {
            tr("只写了要去掉的格式：先写要设成默认的，如 photos -gif").into()
        });
    }
    let ids: Vec<&'static str> = FAMILIES
        .iter()
        .filter(|f| added.iter().any(|a| a.id == f.id) && !removed.iter().any(|r| r.id == f.id))
        .map(|f| f.id)
        .collect();
    if ids.is_empty() {
        return Err(tr("去掉之后一种格式也不剩").into());
    }
    Ok(Selection { ids })
}

/// 把表达式拆成设置窗口上的两部分：勾上的组合（[`PRESETS`] 的下标），与不是组合名的其余的词
/// （格式、扩展名、带 `-` 的，原样用空格连起来）。词重复了只算一次。
pub fn split(expr: &str) -> (Vec<usize>, String) {
    let mut checked = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    for word in words(expr) {
        match PRESETS.iter().position(|p| p.id.eq_ignore_ascii_case(word)) {
            Some(k) => {
                if !checked.contains(&k) {
                    checked.push(k);
                }
            }
            None if rest.contains(&word) => {}
            None => rest.push(word),
        }
    }
    checked.sort_unstable();
    (checked, rest.join(" "))
}

/// [`split`] 的反过来：勾上的组合（按表里的顺序）加上其余的词，合成一份表达式。
pub fn join(checked: &[usize], rest: &str) -> String {
    let mut words: Vec<&str> = PRESETS
        .iter()
        .enumerate()
        .filter(|(k, _)| checked.contains(k))
        .map(|(_, p)| p.id)
        .collect();
    words.extend(self::words(rest));
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    fn ids(expr: &str) -> Vec<&'static str> {
        parse(expr)
            .unwrap_or_else(|e| panic!("{expr:?}：{e}"))
            .ids()
            .to_vec()
    }

    #[test]
    fn every_family_that_can_be_a_default_is_in_exactly_one_preset() {
        let mut seen = HashSet::new();
        for preset in PRESETS {
            assert!(!preset.members.zh().is_empty() && !preset.label.zh().is_empty());
            for id in preset.families {
                let family = family_named(id).unwrap_or_else(|| panic!("{id} 不是个类别"));
                assert!(offered(family), "{id} 不该被设成默认，不能放进组合");
                assert!(seen.insert(*id), "{id} 出现在不止一个组合里");
            }
        }
        for family in FAMILIES.iter().filter(|f| offered(f)) {
            assert!(seen.contains(family.id), "{} 不在任何组合里", family.id);
        }
    }

    #[test]
    fn preset_names_are_plain_and_do_not_shadow_a_format_or_extension() {
        let mut names = HashSet::new();
        for preset in PRESETS {
            assert!(
                preset.id.chars().all(|c| c.is_ascii_lowercase()),
                "{}",
                preset.id
            );
            assert!(names.insert(preset.id), "{} 重名", preset.id);
            assert_ne!(preset.id, ALL);
            // 与格式名或扩展名同名的，只能是恰好指同一批的（raw、comic 那样的单一类别）
            let same_name: Vec<&Family> = FAMILIES
                .iter()
                .filter(|f| f.id == preset.id || f.exts.contains(&preset.id))
                .collect();
            for family in same_name {
                assert_eq!(
                    preset.families,
                    &[family.id],
                    "组合 {} 与格式 {} 同名却不是同一批",
                    preset.id,
                    family.id
                );
            }
        }
    }

    #[test]
    fn a_preset_name_picks_its_members_in_the_order_of_the_table() {
        assert_eq!(ids("photos"), ["png", "jpeg", "gif", "webp", "bmp", "tiff"]);
        assert_eq!(ids("raw"), ["raw"]);
        // 先写哪个都一样：结果按类别表的顺序
        assert_eq!(ids("tiff png"), ids("png tiff"));
        assert_eq!(ids("png tiff"), ["png", "tiff"]);
    }

    #[test]
    fn an_extension_means_its_whole_format() {
        assert_eq!(ids("jpg"), ["jpeg"]);
        assert_eq!(ids(".JPEG"), ["jpeg"]);
        assert_eq!(ids("jfif"), ["jpeg"]);
        assert_eq!(ids("heic"), ["heif"]);
        assert_eq!(ids(".tif"), ["tiff"]);
        assert_eq!(ids("jpeg jpg .jpe"), ["jpeg"]);
        // 格式名也行
        assert_eq!(ids("heif avif"), ["heif", "avif"]);
        // 相机原片里随便一个扩展名都指整个相机原片
        assert_eq!(ids("cr2"), ["raw"]);
        assert_eq!(ids("nef"), ["raw"]);
    }

    #[test]
    fn all_is_every_format_pikna_is_willing_to_be_the_default_for() {
        let all = ids("all");
        let eligible: Vec<&str> = FAMILIES
            .iter()
            .filter(|f| offered(f))
            .map(|f| f.id)
            .collect();
        assert_eq!(all, eligible);
        assert!(!all.contains(&"pdf"));
        assert!(!all.contains(&"xcf"));
        assert!(all.contains(&"png") && all.contains(&"raw") && all.contains(&"comic"));
    }

    #[test]
    fn a_minus_takes_a_format_back_out_whatever_the_order() {
        assert_eq!(ids("photos -gif"), ["png", "jpeg", "webp", "bmp", "tiff"]);
        assert_eq!(ids("-gif photos"), ["png", "jpeg", "webp", "bmp", "tiff"]);
        assert_eq!(ids("photos -jpg -.tif"), ["png", "gif", "webp", "bmp"]);
        // 去掉的是没选过的，不碍事
        assert_eq!(ids("png -heic"), ["png"]);
        // 组合也能整个去掉
        let rest = ids("all -photos -raw -modern");
        assert!(!rest.contains(&"png") && !rest.contains(&"raw") && !rest.contains(&"heif"));
        assert!(rest.contains(&"svg") && rest.contains(&"tga"));
    }

    #[test]
    fn words_may_be_separated_by_spaces_commas_and_semicolons() {
        let want = ["png", "jpeg", "heif"];
        for expr in [
            "png jpeg heif",
            "png,jpeg,heif",
            "png, jpeg; heif",
            "  png\tjpeg\nheif  ",
            "png，jpeg；heif",
            "png、jpeg、heif",
        ] {
            assert_eq!(ids(expr), want, "{expr:?}");
        }
    }

    #[test]
    fn bad_expressions_say_what_is_wrong() {
        let err = |expr: &str| parse(expr).unwrap_err();
        assert!(err("").contains("还没有选格式"));
        assert!(err("  , ; ").contains("还没有选格式"));
        assert!(err("photos xyzzy").contains("不认识“xyzzy”"));
        assert!(err("photos xyzzy").contains("photos"), "要列出能写的组合名");
        assert!(err("-gif").contains("只写了要去掉的"));
        assert!(err("-").contains("“-”后面"));
        assert!(err("gif -gif").contains("一种格式也不剩"));
        assert!(err("photos -photos").contains("一种格式也不剩"));
        // 只进“打开方式”的类别：PDF、设计软件的文件
        for word in ["pdf", "xcf", ".ai", "kra"] {
            let why = err(word);
            assert!(why.contains("不会被设成默认"), "{word}：{why}");
            assert!(why.contains("打开方式"), "{why}");
        }
        // 一个词错了，整份表达式都不收
        assert!(parse("png pdf").is_err());
    }

    #[test]
    fn the_panel_can_take_an_expression_apart_and_put_it_back() {
        let index = |id: &str| PRESETS.iter().position(|p| p.id == id).unwrap();
        let (checked, rest) = split("raw photos heic -gif");
        assert_eq!(checked, [index("photos"), index("raw")]);
        assert_eq!(rest, "heic -gif");
        // 合回去：组合按表里的顺序在前，其余照原样
        assert_eq!(join(&checked, &rest), "photos raw heic -gif");
        assert_eq!(join(&[], ""), "");
        assert_eq!(join(&[index("comic")], "  jpg   png "), "comic jpg png");
        // 大小写不论；重复的只算一次
        assert_eq!(
            split("PHOTOS photos Raw").0,
            [index("photos"), index("raw")]
        );
        assert_eq!(split("jpg jpg png").1, "jpg png");
        // 拆开再合起来，意思不变
        for expr in [
            "photos",
            "photos -gif",
            "heic svg",
            "all -photos",
            "raw jpg",
        ] {
            let (checked, rest) = split(expr);
            assert_eq!(
                parse(&join(&checked, &rest)).unwrap(),
                parse(expr).unwrap(),
                "{expr}"
            );
        }
    }

    #[test]
    fn the_default_expression_is_valid() {
        assert!(parse(DEFAULT_FORMATS).is_ok());
    }

    #[test]
    fn normalizing_leaves_one_space_between_words_and_keeps_the_words() {
        assert_eq!(normalize("  photos,  HEIC;\t-gif\n"), "photos HEIC -gif");
        assert_eq!(normalize("png、jpeg，heif"), "png jpeg heif");
        assert_eq!(normalize(""), "");
        // 规范化之后意思不变，再规范化一次也不再变
        for expr in ["photos -gif", "a b", "png, jpeg"] {
            let once = normalize(expr);
            assert_eq!(normalize(&once), once);
        }
        assert_eq!(
            parse(&normalize("png,  jpeg; -.gif")).unwrap(),
            parse("png jpeg -gif").unwrap()
        );
    }

    #[test]
    fn the_listing_names_every_preset_and_every_format_one_may_write() {
        let text = listing();
        for preset in PRESETS {
            assert!(
                text.contains(preset.id) && text.contains(preset.label.zh()),
                "{}",
                preset.id
            );
        }
        assert!(text.contains(ALL));
        for family in FAMILIES.iter().filter(|f| offered(f)) {
            assert!(
                text.split_whitespace().any(|w| w == family.id),
                "{} 不在清单里",
                family.id
            );
        }
        // 只放进“打开方式”的不列在可写的格式名里
        for id in OPEN_WITH_ONLY {
            assert!(!text.split_whitespace().any(|w| w == *id), "{id}");
        }
        for line in text.lines() {
            assert!(line.chars().count() <= 100, "{line}");
        }
    }

    #[test]
    fn a_selection_describes_itself_briefly() {
        let one = parse("png").unwrap().describe();
        assert!(one.starts_with("1 种格式（"), "{one}");
        assert!(one.ends_with("：PNG 图像"), "{one}");
        // 扩展名数按这个构建打得开的算：至少有 png 本身
        assert!(!one.contains("（0 个扩展名）"), "{one}");
        // 名字太多只列前几个，格式的种数照实说
        let many = parse("all").unwrap();
        let text = many.describe();
        assert!(
            text.starts_with(&format!("{} 种格式", many.len())),
            "{text}"
        );
        assert!(text.ends_with(" 等"), "{text}");
        assert_eq!(text.matches('、').count(), NAMES_SHOWN - 1, "{text}");
    }

    #[test]
    fn in_english_a_selection_describes_itself_with_the_right_plural() {
        with_lang(Lang::En, || {
            let one = parse("png").unwrap().describe();
            assert!(one.starts_with("1 format ("), "{one}");
            assert!(one.ends_with("): PNG image"), "{one}");
            assert!(!one.contains("(0 extensions)"), "{one}");
            let two = parse("png jpg").unwrap().describe();
            assert!(two.starts_with("2 formats ("), "{two}");
            assert!(two.ends_with("): PNG image, JPEG image"), "{two}");
            // 名字太多只列前几个，格式的种数照实说
            let many = parse("all").unwrap();
            let text = many.describe();
            assert!(
                text.starts_with(&format!("{} formats (", many.len())),
                "{text}"
            );
            assert!(text.ends_with(" and more"), "{text}");
            assert_eq!(text.matches(", ").count(), NAMES_SHOWN - 1, "{text}");
            assert!(!has_cjk(&text), "{text}");
        });
    }

    #[test]
    fn in_english_the_mistakes_in_an_expression_are_explained_in_english() {
        with_lang(Lang::En, || {
            let err = |expr: &str| parse(expr).unwrap_err();
            assert!(err("").starts_with("No format chosen yet"));
            assert!(err("-gif").starts_with("You only listed formats to remove"));
            assert!(err("-").contains("“-”"));
            assert!(err("gif -gif").contains("No format is left"));
            let unknown = err("photos xyzzy");
            assert!(unknown.contains("Unknown word “xyzzy”"), "{unknown}");
            assert!(unknown.contains("photos"), "要列出能写的组合名：{unknown}");
            // 只进“打开方式”的类别：说明为什么不行，类别的名字也是英文的
            let pdf = err("pdf");
            assert!(pdf.contains("“pdf” can’t be set as the default"), "{pdf}");
            assert!(pdf.contains("(PDF document)"), "{pdf}");
            assert!(pdf.contains("“Open with”"), "{pdf}");
            for why in [unknown, pdf] {
                assert!(!has_cjk(&why), "{why}");
            }
        });
    }

    #[test]
    fn in_english_the_listing_names_every_preset_and_keeps_to_the_width_of_a_terminal() {
        with_lang(Lang::En, || {
            let text = listing();
            assert!(!has_cjk(&text), "{text}");
            assert!(text.starts_with("Groups ("), "{text}");
            assert!(text.contains("Everything above"), "{text}");
            assert!(text.contains("Format names:"), "{text}");
            for preset in PRESETS {
                assert!(
                    text.contains(preset.id)
                        && text.contains(preset.label.tr())
                        && text.contains(preset.members.tr()),
                    "{}",
                    preset.id
                );
            }
            // 中文一个字占两格，字数不多也不会超；英文一个字母一格，所以按终端的宽度折行
            for line in text.lines() {
                assert!(line.chars().count() <= 80, "{line}");
            }
        });
    }

    #[test]
    fn every_preset_and_family_has_an_english_name_without_chinese_in_it() {
        with_lang(Lang::En, || {
            for preset in PRESETS {
                for text in [preset.label.tr(), preset.members.tr()] {
                    assert!(!text.is_empty() && !has_cjk(text), "{}：{text}", preset.id);
                }
            }
            for family in FAMILIES.iter() {
                let label = family.label.tr();
                assert!(
                    !label.is_empty() && !has_cjk(label),
                    "{}：{label}",
                    family.id
                );
            }
        });
    }
}
