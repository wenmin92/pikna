//! 无损 JPEG 读写器的模糊测试：真实的 JPEG（基线与渐进式、各种采样、重启标记、灰度、CMYK）
//! 被截断、改字节之后，读系数、变换、重新写出、加注释都只能返回错误——不 panic、不跑上很久、
//! 不吃掉不成比例的内存；做得成的，写出来的文件自己也得读得回去，尺寸与说的一样。
//!
//! 变异、分线程跑与报告见 `crate::fuzz`。

use std::path::Path;

use super::{
    comments, needs_normalizing, normalize, read_coefficients, segments, transform, with_comment,
    Orient,
};
use crate::fuzz::{self, Sample};
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

/// 加进去的注释；写出来之后应当原样找得到。
const NOTE: &str = "pikna 的注释";

/// `tests/lossless/` 与 `tests/fixtures/` 里的 JPEG，以及 `PIKNA_FUZZ_CORPUS` 里的。
fn seeds() -> Vec<Sample> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let jpeg = |name: &str| name.ends_with(".jpg") || name.ends_with(".jpeg");
    let mut out = fuzz::files_in(&root.join("lossless"), jpeg);
    out.extend(fuzz::files_in(&root.join("fixtures"), jpeg));
    out.extend(fuzz::corpus(|name| {
        fuzz::extension(name).is_some_and(|ext| matches!(ext.as_str(), "jpg" | "jpeg"))
    }));
    out
}

/// 变换成功的结果要自洽：写出来的文件读得回去，尺寸与 `Output` 里说的一样，切边只会小不会大。
fn verify(out: &super::Output) -> Result<(), String> {
    let back = read_coefficients(&out.data).map_err(|e| format!("写出来的文件读不回去：{e}"))?;
    if (back.width, back.height) != (out.width, out.height) {
        return Err(format!(
            "写出来的文件是 {}×{}，却说是 {}×{}",
            back.width, back.height, out.width, out.height
        ));
    }
    if out.full_width < out.width || out.full_height < out.height {
        return Err(format!(
            "切边之后比切边之前还大：{}×{} → {}×{}",
            out.full_width, out.full_height, out.width, out.height
        ));
    }
    Ok(())
}

fn check(_: &Sample, data: &[u8]) -> Result<(), String> {
    let _ = needs_normalizing(data);
    let _ = comments(data);
    let _ = segments(data, 0xE1);
    for exif in 1..=8 {
        if let Ok(out) = transform(data, Orient::from_exif(exif)) {
            verify(&out).map_err(|why| format!("方向 {exif}：{why}"))?;
        }
    }
    if let Ok(clean) = normalize(data) {
        read_coefficients(&clean).map_err(|e| format!("整理之后读不回去：{e}"))?;
    }
    if let Ok(noted) = with_comment(data, NOTE) {
        if !comments(&noted).contains(&NOTE.as_bytes()) {
            return Err("加上的注释找不到".into());
        }
    }
    Ok(())
}

#[test]
fn lossless_jpeg_survives_mutation() {
    let samples = seeds();
    assert!(samples.len() >= 15, "样本少得不对劲：{}", samples.len());
    fuzz::campaign(&samples, &check);
}

/// 英文界面里，读、变换、整理、加注释出的错，说的话里不许有汉字与中文标点。
fn english_only(_: &Sample, data: &[u8]) -> Result<(), String> {
    with_lang(Lang::En, || {
        let said = |what: &str, result: Result<(), super::Error>| match result {
            Err(e) if has_cjk(&e.to_string()) => Err(format!("{what}：英文界面里出现了汉字：{e}")),
            _ => Ok(()),
        };
        said("读系数", read_coefficients(data).map(drop))?;
        for exif in 1..=8 {
            said(
                &format!("方向 {exif}"),
                transform(data, Orient::from_exif(exif)).map(drop),
            )?;
        }
        said("整理", normalize(data).map(drop))?;
        said("加注释", with_comment(data, NOTE).map(drop))
    })
}

#[test]
fn what_the_jpeg_reader_says_in_english_has_no_chinese_in_it() {
    fuzz::campaign_thinned(&seeds(), 16, &english_only);
}

#[test]
#[ignore = "重现一份存下来的数据：用法见 fuzz.rs"]
fn replay() {
    fuzz::replay(&check);
}

#[test]
fn the_samples_pass_the_check_before_they_are_broken() {
    for sample in seeds() {
        check(&sample, &sample.data).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
    }
}

#[test]
fn the_check_notices_a_lying_output() {
    let data = fuzz::files_in(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lossless"),
        |name| name == "b444-61x45.jpg",
    )
    .pop()
    .expect("样本在")
    .data;
    let mut out = transform(&data, Orient::from_exif(6)).expect("能变换");
    assert_eq!(verify(&out), Ok(()));
    out.width += 1;
    assert!(verify(&out).is_err_and(|why| why.contains("却说是")));
    out.width -= 1;
    out.full_width = out.width - 1;
    assert!(verify(&out).is_err_and(|why| why.contains("切边")));
    out.data.truncate(10);
    assert!(verify(&out).is_err_and(|why| why.contains("读不回去")));
}
