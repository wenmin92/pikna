//! 转换与另存为两个面板共用的“这一项是做什么的”：指针指着一项、或用 Tab 选中它，
//! 面板底下的说明区就用一两句话讲清楚；灰着的项还会说明为什么灰、怎样才能用。
//!
//! 面板里的叫法（“色度采样”“抖动”……）是行业里的词，没碰过的人看不懂，行首的标签又短得放不下解释。
//! 说明区的高度是固定的（[`lines`]）：指到哪一项都不会让面板跳高低，按钮也就不会从鼠标下面溜走。
//! 说明里提到别的选项（“质量”“最长边”）时，用的是面板上的原话，读的人才对得上号。

use crate::i18n::{lang, tr, Lang};
use crate::ui::form::Form;

/// 有说明的几项。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Topic {
    /// 质量（JPEG 与有损 WebP）。
    Quality,
    /// 大小上限。
    SizeCap,
    /// 色度采样。
    Sampling,
    /// 渐进式。
    Progressive,
    /// 颜色数。
    Colors,
    /// 抖动。
    Dither,
    /// PNG 压缩。
    PngLevel,
    /// 缩小大图，与它下面的“最长边”。
    Shrink,
    /// 保留 EXIF、色彩配置与说明。
    Metadata,
    /// 去掉位置信息。
    Strip,
    /// 无损保存（不重新压缩）。
    Lossless,
    /// 无损 WebP（逐像素不变）。
    WebpLossless,
}

/// 说明区固定占几行：英文的句子比中文长得多，多留一行。写得再长也只是把面板撑高，不会被截掉。
pub(super) fn lines() -> usize {
    match lang() {
        Lang::Zh => 2,
        Lang::En => 3,
    }
}

/// `topic` 这一项的说明。`usable` 是它眼下用不用得上：灰着的，说明换成“为什么灰”。
pub(super) fn describe(topic: Topic, usable: bool) -> &'static str {
    match topic {
        // 存成 JPEG 但不重新压缩时，质量以外的几项都用不上
        Topic::Quality | Topic::SizeCap | Topic::Sampling | Topic::Progressive if !usable => {
            tr("无损保存不重新压缩，这一项用不上")
        }
        Topic::Quality => tr("越高越清晰，文件也越大；一般 85～95 就够用；用于 JPEG 与有损 WebP"),
        Topic::SizeCap => {
            tr("在不超过这个大小的前提下，取尽量高的质量（最高到“质量”）；不限就按“质量”存")
        }
        Topic::Sampling => {
            tr("4:2:0 文件最小，但细小的彩边会发糊；4:4:4 最保真；自动在质量低于 90 时用 4:2:0")
        }
        Topic::Progressive => {
            tr("先出整幅的模糊轮廓，再逐步变清晰，适合网页；文件通常也小几个百分点")
        }
        Topic::Colors => tr("颜色越少文件越小，但画面会变；最右的“全彩”表示不减色"),
        Topic::Dither if !usable => tr("先把“颜色数”调低；全彩不减色，用不上抖动"),
        Topic::Dither => tr("用相间的色点凑出中间色，渐变不会断成色带；文件会更大，边缘带点杂色"),
        Topic::PngLevel => tr("只换速度与文件大小，画面一点不变；“最小”最慢"),
        Topic::Shrink if !usable => tr("先勾选“缩小大图”"),
        Topic::Shrink => tr("比“最长边”更大的图按比例缩小；本来就小的不动，从不放大"),
        Topic::Metadata if !usable => tr("这张图里没有这些信息，或是无损保存（那时一律原样保留）"),
        Topic::Metadata => tr("拍摄时间、相机、位置等信息（EXIF）；不勾就都不带，文件更小也更隐私"),
        Topic::Strip if !usable => tr("先勾选“保留 EXIF、色彩配置与说明”"),
        Topic::Strip => {
            tr("抹掉元数据里的拍摄地点（GPS 坐标、城市名等）；时间、相机等其余信息照常保留")
        }
        Topic::Lossless => {
            tr("只做过旋转、翻转或改注释的图才有这一项：直接改压缩数据，画质一点不掉")
        }
        Topic::WebpLossless => {
            tr("勾上逐像素不变，文件较大；取消则用有损压缩，照片会小很多，画质由“质量”决定")
        }
    }
}

/// 全部说明（可用与灰着两种），只有测试要逐条核对。
#[cfg(test)]
pub(super) fn all() -> Vec<(Topic, bool, &'static str)> {
    const TOPICS: [Topic; 12] = [
        Topic::Quality,
        Topic::SizeCap,
        Topic::Sampling,
        Topic::Progressive,
        Topic::Colors,
        Topic::Dither,
        Topic::PngLevel,
        Topic::Shrink,
        Topic::Metadata,
        Topic::Strip,
        Topic::Lossless,
        Topic::WebpLossless,
    ];
    TOPICS
        .iter()
        .flat_map(|&topic| [true, false].map(|usable| (topic, usable, describe(topic, usable))))
        .collect()
}

/// 刷新说明区（表单里第 `help` 个字段）：指针指着的那一项有说明就讲它，否则讲键盘焦点所在的那一项，
/// 都没有就空着。`topic_of` 说一个字段是哪一项（没有说明的字段是 `None`）。
pub(super) fn show(form: &mut Form, help: usize, topic_of: impl Fn(usize) -> Option<Topic>) {
    let looked_at = [form.pointed(), form.focused()]
        .into_iter()
        .flatten()
        .find_map(|i| topic_of(i).map(|topic| (topic, i)));
    let text = looked_at.map_or("", |(topic, i)| describe(topic, form.field_enabled(i)));
    form.set_text(help, text);
}
