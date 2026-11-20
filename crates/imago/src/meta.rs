//! 随图像带着的元数据：EXIF 与 ICC 色彩配置文件。
//!
//! 解码时从文件里取出，保存或转换时写回装得下它们的格式（JPEG、PNG、WebP）。
//! 其余元数据（XMP、IPTC、PNG 文本块……）目前不保留。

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
            exif: None,
            icc: Some(icc),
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
}
