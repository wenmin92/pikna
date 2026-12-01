//! GIMP 的 XCF（含 gzip 压缩的 .xcfgz）：自己把图层合成出来。
//!
//! XCF 不存合成后的图（不像 PSD 带一份合并图、ORA 带 mergedimage.png），要看到画面就得把图层
//! 按各自的模式、不透明度、蒙版与图层组叠起来。这里照 GIMP 的约定合成：
//! - 老模式（GIMP 2.8 及以前）与新模式（2.10 起）各按各的公式，在各自的色彩空间里混合与合成
//!   （默认线性光，部分模式在感知空间或 Lab 里混）；
//! - 最底下一层强制当普通模式；图层组先在自己的缓冲区里合成再盖上去，“穿透”组直接叠在下面的内容上；
//! - 8、16、32 位整数与 16、32、64 位浮点的图像，灰度与索引色，RLE、zlib 与不压缩的图块都读。
//!
//! 画不出来的：GIMP 3 的非破坏性图层滤镜；GIMP 3.2 以后才有的新图层模式（照 GIMP 3.2 对不认识的
//! 编号的做法，按老式“普通”模式画）；溶解模式的随机点阵与 GIMP 的不一样。文件读不全时能画多少画多少。
//! 与 GIMP 3.2.8 逐像素对照过（样本与做法见测试里的 `oracle` 模块与 `tests/fixtures/xcf/`）。
//!
//! 合成按条带做、多线程并行，图块按需要解，见 [`compose`]。XCF 是别人给的数据，按不可信的对待：
//! 所有大小与地址都对着文件长度查，图层数、嵌套深度、图块表、合成量都有上限（见 [`doc`]、[`compose`]）。

mod blend;
mod color;
mod compose;
mod doc;
mod modes;
#[cfg(test)]
mod oracle;
mod pixels;
mod read;
#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;

use pikna_raster::Bitmap;

use super::gzip;
use super::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, tr, trn};

/// 压缩的 .xcfgz 解开后的上限：真实的最多几百 MiB（图层很多的大画布）。
const MAX_PLAIN: u64 = 1 << 30;
/// ICC 配置文件最多留多大。
const MAX_ICC_BYTES: usize = 8 << 20;

/// 是 XCF 吗：文件头认；压缩的 `.xcfgz` 外面是 gzip，只能靠扩展名。
pub(super) fn is_xcf(data: &[u8], ext: Option<&str>) -> bool {
    doc::is_xcf(data) || (data.starts_with(gzip::MAGIC) && ext == Some("xcfgz"))
}

pub(super) fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let unpacked;
    let plain = if data.starts_with(gzip::MAGIC) {
        unpacked = gzip::gunzip(data, MAX_PLAIN).map_err(Error::Failed)?;
        &unpacked[..]
    } else {
        data
    };
    let doc = doc::parse(plain)?;
    check_size(doc.w, doc.h)?;
    let (px, opaque, broken_tiles) = compose::render(&doc)?;
    let bmp = Bitmap::from_argb(doc.w, doc.h, px, opaque);
    let mut decoded = Decoded::still("XCF", bmp);
    decoded.meta.comment = doc.comment.clone().filter(|text| !text.is_empty());
    // 存的是按配置文件编码的值（非线性精度）才该带着配置文件；线性精度的像素已经按线性光换成 sRGB。
    // 灰度配置文件套不到彩色的输出上。
    decoded.meta.icc = doc.icc.clone().filter(|p| {
        !doc.linear
            && doc.base == doc::Base::Rgb
            && p.len() <= MAX_ICC_BYTES
            && p.get(16..20) == Some(b"RGB ")
    });
    decoded.note = notes(&doc.report, broken_tiles);
    Ok(decoded)
}

/// 没能画出来的，告诉用户。
fn notes(report: &doc::Report, broken_tiles: bool) -> Option<String> {
    let mut notes = Vec::new();
    if report.broken_layers > 0 {
        notes.push(trn!(
            report.broken_layers,
            "{count} 个图层的结构已损坏，没有画出来",
            count = report.broken_layers
        ));
    }
    if broken_tiles || report.broken_tiles {
        notes.push(tr("部分图块的数据已损坏或被截断，这些位置留作透明").to_string());
    }
    if report.unknown_modes {
        notes.push(tr("有图层用了 Pikna 不认识的图层模式（多半来自更新的 GIMP），按老式“普通”模式画，GIMP 3.2 也是这么处理的").to_string());
    }
    if report.effects {
        notes.push(tr("有图层带着 GIMP 3 的滤镜效果，没有画出来").to_string());
    }
    if report.dissolve {
        notes.push(tr("“溶解”模式的随机点阵与 GIMP 的不完全一样").to_string());
    }
    (!notes.is_empty()).then(|| notes.join(clause_sep()))
}
