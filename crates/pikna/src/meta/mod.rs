//! 随图像带着的元数据：EXIF、ICC 色彩配置文件、注释、PNG 的别的文字块，以及 XMP 与 IPTC。
//!
//! 解码时从文件里取出，保存或转换时写回装得下它们的格式（EXIF 与 ICC：JPEG、PNG、WebP；
//! 注释：JPEG、PNG、GIF；别的文字块：PNG）。给人看一眼的那份文字清单（[`Metadata::notes`]）
//! 太长的已经截断，只供查看，不写回；要写回的是原文（[`Metadata::comment`]、[`Metadata::texts`]）。
//! XMP 与 IPTC 只供“详细信息”面板查看（[`xmp`]、[`iptc`] 负责读），保存时不写回。

mod descriptive;
pub mod iptc;
pub mod xmp;

pub use descriptive::Descriptive;

/// 写出图像时的颜色模型。ICC 配置文件只能配同一种颜色模型的图像。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    Gray,
    Rgb,
}

/// 一张图像带着的元数据。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    /// EXIF 的 TIFF 数据（不含 `Exif\0\0` 前缀）。像素在解码时已经按方向摆正，
    /// 所以这里的方向标签已改成 1（见 `codec::exif::portable`）。
    pub exif: Option<Vec<u8>>,
    /// ICC 色彩配置文件。
    pub icc: Option<Vec<u8>>,
    /// 文件里夹带的文字（PNG 的文本块、JPEG 的注释）：（名称，内容）。只供查看，保存时不写回
    /// （太长的已经截断，写回去等于改坏了原文）。
    pub notes: Vec<(String, String)>,
    /// 注释原文：JPEG 的 COM 段、PNG 里关键字叫 [`PNG_COMMENT`] 的文字块、GIF 的注释扩展块；
    /// 几段用换行隔开，不截断。保存成这三种格式时随元数据写回，也是另存为面板里“注释”一栏的起点。
    pub comment: Option<String>,
    /// PNG 里别的文字块（作者、标题、描述、版权、AI 绘图的提示词……）的（关键字，原文），不截断：
    /// 存成 PNG 时随元数据写回（见 `Format::keeps_texts`）。关键字叫 [`PNG_COMMENT`] 的归 `comment`；
    /// 机器用的（XMP、“Raw profile type …”）和描述文件而不是画面的（“date:…”，ImageMagick 写的时间）不带。
    /// 累计不超过 [`MAX_CARRIED_BYTES`] 字节、[`MAX_CARRIED`] 条，超出的从那一块起整块不带，不留半截。
    pub texts: Vec<(String, String)>,
    /// 载入时已经换算成 sRGB 的图像，原来的色彩配置文件叫什么（此时 `icc` 为空）。只供查看。
    pub converted_from: Option<String>,
    /// XMP 数据包的原文（JPEG 的 APP1、PNG 的 iTXt、WebP 的 `XMP ` 块里那段 XML）。
    /// 只供查看，保存时不写回；超过 [`MAX_XMP_BYTES`] 的当作没有。
    pub xmp: Option<Vec<u8>>,
    /// IPTC-IIM 数据（JPEG 的 APP13 里 Photoshop 的 0x0404 资源、TIFF 的 IPTC 标签）。
    /// 只供查看，保存时不写回；超过 [`MAX_IPTC_BYTES`] 的当作没有。
    pub iptc: Option<Vec<u8>>,
}

/// XMP 原文最多留多少字节。JPEG 的 APP1 本来就装不下更多（64 KB），PNG、WebP、TIFF 里的
/// 可以更大（Photoshop 会把编辑历史也写进去），1 MiB 足够装下人写的那些字段。
pub const MAX_XMP_BYTES: usize = 1 << 20;
/// IPTC 原文最多留多少字节：字段都是几十字节的短文字，256 KiB 已经是几千条关键词。
pub const MAX_IPTC_BYTES: usize = 256 << 10;

/// PNG 里装注释的文字块的关键字：规范登记的“杂项注释”，GIMP 导出时写的注释也在这里。
pub const PNG_COMMENT: &str = "Comment";

/// 夹带的文字最多留几条、每条最多留多少个字符：一条 ComfyUI 的工作流就有几百 KB，
/// 而这些文字只是给人看一眼的，留多了白占内存。
pub const MAX_NOTES: usize = 32;
pub const MAX_NOTE_CHARS: usize = 4096;

/// 随图带着、保存时原样写回的文字块（[`Metadata::texts`]）：累计字节数与条数的上限。
/// 要留原文，上限就得靠它们定，免得一个恶意文件塞几万个块把内存占光；
/// 4 MiB 装得下现实里最大的（ComfyUI 的工作流也就几百 KB 到一两 MB）。
pub const MAX_CARRIED_BYTES: usize = 4 << 20;
pub const MAX_CARRIED: usize = 256;

/// 夹带的文字：去掉首尾空白，太长的截断并加省略号；空的不要。
pub fn note(name: &str, text: &str) -> Option<(String, String)> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), tidy(text)?))
}

/// 一段给人看的文字：去掉首尾的空白与 NUL，太长的（超过 [`MAX_NOTE_CHARS`] 个字符）截断并加省略号；
/// 空的不要。
pub fn tidy(text: &str) -> Option<String> {
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if text.is_empty() {
        return None;
    }
    let mut chars = text.chars();
    let mut kept: String = chars.by_ref().take(MAX_NOTE_CHARS).collect();
    if chars.next().is_some() {
        kept.push('…');
    }
    Some(kept)
}

/// ICC 配置文件头的长度；头里第 36..40 字节固定是 `acsp`。
const ICC_HEADER: usize = 128;

impl Metadata {
    /// 配得上 `model` 的 ICC 配置文件。配置文件头里的颜色空间（第 16..20 字节）与图像的颜色模型
    /// 对不上（灰度图配 RGB 配置文件、CMYK 配置文件……），或者根本不像个配置文件，就当没有：
    /// 写进去只会让看图软件困惑。
    pub fn icc_for(&self, model: Model) -> Option<&[u8]> {
        let icc = self.icc.as_deref()?;
        if icc.len() < ICC_HEADER || &icc[36..40] != b"acsp" {
            return None;
        }
        let want: &[u8; 4] = match model {
            Model::Gray => b"GRAY",
            Model::Rgb => b"RGB ",
        };
        (&icc[16..20] == want).then_some(icc)
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    /// 一份只有文件头的“配置文件”：颜色空间由 `space` 指定，其余填 `fill`。
    pub fn icc_profile(space: &[u8; 4], len: usize, fill: u8) -> Vec<u8> {
        let mut p = vec![fill; len.max(super::ICC_HEADER)];
        p[16..20].copy_from_slice(space);
        p[36..40].copy_from_slice(b"acsp");
        p
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::icc_profile;
    use super::*;

    fn with_icc(icc: Vec<u8>) -> Metadata {
        Metadata {
            icc: Some(icc),
            ..Metadata::default()
        }
    }

    #[test]
    fn a_profile_must_match_the_color_model_of_the_picture() {
        let rgb = with_icc(icc_profile(b"RGB ", 300, 7));
        assert_eq!(rgb.icc_for(Model::Rgb).map(<[u8]>::len), Some(300));
        assert_eq!(rgb.icc_for(Model::Gray), None);
        let gray = with_icc(icc_profile(b"GRAY", 300, 7));
        assert_eq!(gray.icc_for(Model::Gray).map(<[u8]>::len), Some(300));
        assert_eq!(gray.icc_for(Model::Rgb), None);
        // CMYK 的配置文件对哪一种都不适用
        let cmyk = with_icc(icc_profile(b"CMYK", 300, 7));
        assert_eq!(cmyk.icc_for(Model::Rgb), None);
        assert_eq!(cmyk.icc_for(Model::Gray), None);
    }

    #[test]
    fn things_that_are_not_profiles_are_ignored() {
        assert_eq!(Metadata::default().icc_for(Model::Rgb), None);
        // 太短
        assert_eq!(with_icc(vec![0; 40]).icc_for(Model::Rgb), None);
        // 缺 acsp 标记
        let mut no_magic = icc_profile(b"RGB ", 200, 0);
        no_magic[36] = b'x';
        assert_eq!(with_icc(no_magic).icc_for(Model::Rgb), None);
    }

    #[test]
    fn a_note_is_trimmed_and_empty_ones_are_dropped() {
        assert_eq!(
            note("  Comment ", "\n hello \r\n"),
            Some(("Comment".to_string(), "hello".to_string()))
        );
        assert_eq!(note("", "text"), None);
        assert_eq!(note("   ", "text"), None);
        assert_eq!(note("Comment", ""), None);
        assert_eq!(note("Comment", " \n\t "), None);
    }

    /// 长度按字符数算，不是字节数：中文不会被拦腰截断。
    #[test]
    fn a_long_note_is_cut_with_an_ellipsis() {
        let exact = "字".repeat(MAX_NOTE_CHARS);
        assert_eq!(note("n", &exact).map(|n| n.1), Some(exact.clone()));
        let over = "字".repeat(MAX_NOTE_CHARS + 1);
        let kept = note("n", &over).map(|n| n.1).unwrap();
        assert_eq!(kept.chars().count(), MAX_NOTE_CHARS + 1);
        assert!(kept.ends_with('…'));
        assert!(kept.starts_with("字字"));
    }
}
