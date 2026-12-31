use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

#[test]
fn same_language_matches_bcp47_prefixes_without_confusing_scripts() {
    assert!(same_language("zh", "zh-Hans-CN"));
    assert!(same_language("zh-Hans", "zh-Hans-CN"));
    assert!(same_language("en-us", "EN-US"));
    assert!(same_language("en-US", "en"));
    assert!(!same_language("zh-Hant", "zh-Hans-CN"));
    assert!(!same_language("en", "es-ES"));
    assert!(!same_language("", "en-US"));
}

#[test]
fn pick_language_indices_respects_priority_dedupes_and_caps_at_max_passes() {
    let avail = vec![
        ("en-US".to_string(), "English".to_string()),
        ("zh-Hans-CN".to_string(), "Chinese".to_string()),
        ("ja".to_string(), "Japanese".to_string()),
        ("ko".to_string(), "Korean".to_string()),
    ];
    let wanted = vec![
        "ko".to_string(),
        "zh".to_string(),
        "zh-Hans".to_string(),
        "en".to_string(),
        "ja".to_string(),
    ];
    assert_eq!(pick_language_indices(&avail, &wanted, &[]), vec![3, 1, 0]);
    let profile = vec!["ja".to_string(), "en-US".to_string()];
    assert_eq!(pick_language_indices(&avail, &[], &profile), vec![2, 0]);
}

#[test]
fn clean_text_and_rect_helpers_handle_control_chars_and_degenerate_boxes() {
    assert_eq!(clean_text("a\t\r\nb\nc"), "a b c");
    assert_eq!(
        box_to_rect(10.4, 20.6, 0.0, 0.0),
        Some(Rect {
            x: 10,
            y: 21,
            w: 1,
            h: 1,
        })
    );
    assert_eq!(box_to_rect(f32::NAN, 0.0, 10.0, 10.0), None);
    assert_eq!(
        words_union_rect(&[(10.0, 20.0, 15.0, 12.0), (28.0, 18.0, 20.0, 16.0)]),
        Some(Rect {
            x: 10,
            y: 18,
            w: 38,
            h: 16,
        })
    );
    assert_eq!(words_union_rect(&[]), None);
}

#[test]
fn a_missing_language_says_what_was_wanted_what_exists_and_what_to_do() {
    let wanted = vec!["ja".to_string(), "ko".to_string()];
    let text = no_language(&wanted, "en-US,zh-Hans-CN");
    assert!(text.contains("ja、ko"), "{text}");
    assert!(text.contains("en-US、zh-Hans-CN"), "{text}");
    assert!(
        text.contains("设置") && text.contains("光学字符识别"),
        "{text}"
    );
    assert!(text.contains("ocr.languages"), "{text}");

    let text = no_language(&[], "");
    assert!(text.contains("一种也没有"), "{text}");
    assert!(text.contains("你的 Windows 语言列表"), "{text}");
}

#[test]
fn a_missing_language_is_explained_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let wanted = vec!["ja".to_string(), "ko".to_string()];
        let how_to_fix = "Go to “Settings → Time & language → Language & region”, add that language and turn on its “Optical character recognition” (OCR) feature; or change the setting ocr.languages to a language that is already available, or install tesseract to do the recognition";
        let text = no_language(&wanted, "en-US,zh-Hans-CN");
        assert_eq!(
            text,
            format!("Windows has no text recognition for “ja, ko” (currently available: en-US, zh-Hans-CN). {how_to_fix}")
        );
        assert!(!has_cjk(&text), "{text}");

        let text = no_language(&[], "");
        assert_eq!(
            text,
            format!("Windows has no text recognition for “the languages in your Windows language list” (none available at the moment). {how_to_fix}")
        );
        assert!(!has_cjk(&text), "{text}");

        assert_eq!(NAME.tr(), "Windows built-in recognition");
    });
    assert_eq!(NAME.tr(), "Windows 自带的识别");
}

#[cfg(windows)]
#[test]
fn the_real_engine_lists_the_installed_languages_or_explains_why_it_cannot() {
    let never = AtomicBool::new(false);
    match languages(&never) {
        Ok(list) => {
            for (tag, name) in &list {
                assert!(!tag.is_empty() && !name.is_empty(), "{list:?}");
            }
        }
        Err(Error::Failed(why) | Error::Unavailable(why)) => assert!(!why.is_empty()),
        Err(Error::Cancelled) => panic!("unexpected cancel"),
    }
}

#[cfg(windows)]
#[test]
fn cancelled_token_aborts_immediately() {
    let stop = AtomicBool::new(true);
    assert_eq!(languages(&stop), Err(Error::Cancelled));
    let bmp = Bitmap::from_argb(16, 16, vec![0xFFFF_FFFF; 16 * 16], true);
    assert_eq!(recognize(&bmp, &[], &stop), Err(Error::Cancelled));
}
