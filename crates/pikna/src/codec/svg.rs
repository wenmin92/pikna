//! SVG / SVGZ 矢量图：交给 resvg 栅格化成位图再显示。
//!
//! 矢量图没有“原始像素”，所以先定渲染尺寸：长边不到 [`MIN_EDGE`] 的放大到它（图标放大后也清晰，
//! 看图时缩放有余量），超过 [`MAX_EDGE`] 的缩小到它（并说明）。放大到超过这个分辨率之后，
//! 界面按当前的缩放比再渲一次眼前的那一块（见 [`render_tile`]、[`super::tile`]），放多大都清楚。
//!
//! SVG 是别人给的文本，按不可信的数据对待：
//! - 渲染在另一个进程里做（[`super::isolated`]）：几十 KB 的 SVG 就能让渲染库递归到栈溢出、
//!   申请几十 GB 内存、算上几分钟——这些兜不住，只能让出事的是那个进程，有内存上限与时限；
//! - 不读它引用的任何外部文件（本地路径、网址），只认内嵌的 `data:` 图片。resvg 默认会按当前目录读文件，
//!   那样一份 SVG 就能让看图软件去读 `/dev/zero` 之类的东西，也会把别处的图画进来；
//! - 内嵌的位图先量尺寸，超过 [`MAX_EMBEDDED_PIXELS`] 的不交给解码器：resvg 解码内嵌图片不设限，
//!   头里声称几十亿像素的 PNG 会让进程因为内存不够被系统结束；
//! - SVGZ（gzip）自己解压，限制解压后的大小（压缩炸弹）；
//! - 脚本、动画与交互一概不执行。
//!
//! 文字（特性 `svg-text`）用系统里装的字体；系统字体库只在遇到带 `<text>` 的 SVG 时才加载，
//! 加载一次，之后复用（每个渲染进程各加载一次）。

#[cfg(feature = "svg-text")]
mod fonts;
mod sniff;
mod source;
#[cfg(test)]
mod tests;

#[cfg(feature = "svg-text")]
use std::sync::Arc;

use pikna_raster::Bitmap;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::roxmltree;
use resvg::usvg::roxmltree::Error as XmlError;
use resvg::usvg::{
    Error as SvgError, ImageHrefDataResolverFn, ImageHrefResolver, ImageKind, Options, Size, Tree,
};

use super::isolated::{self, Failure, Rendered};
use super::{check_size, Decoded, Error, Tile, Vector};

use crate::i18n::{clause_sep, reason, tr, tr_fmt};
pub use sniff::is_svg;

/// 交给 [`isolated`] 的活的名字。
pub(super) const JOB: &str = "svg";
/// 另一件活：按当前的缩放比只渲一块（瓦片，见 [`super::tile`]）。
pub(super) const TILE_JOB: &str = "svg-tile";
/// 渲染后长边的下限：小图标放大到这么大再显示。
const MIN_EDGE: f32 = 2048.0;
/// 渲染后长边的上限：更大的画布缩小渲染。
const MAX_EDGE: f32 = 4096.0;
/// 内嵌位图的像素数上限（约 6700 万，解码后 256 MiB）。
const MAX_EMBEDDED_PIXELS: u64 = 1 << 26;

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    // 测试与模糊测试在本进程里做：快，出了 panic 当场看得到；隔离本身有专门的测试
    if cfg!(test) {
        decode_here(data)
    } else {
        decode_apart(data)
    }
}

/// 在另一个进程里渲染。
fn decode_apart(data: &[u8]) -> Result<Decoded, Error> {
    match isolated::run(JOB, 0, data) {
        Ok(rendered) => {
            check_size(rendered.width, rendered.height)?;
            Ok(decoded(rendered, data))
        }
        Err(Failure::Failed(why)) => Err(Error::Failed(format!("SVG: {why}"))),
        Err(Failure::NoHelper(why)) => {
            // 起不了另一个进程（极少见）：退回本进程里做，并让用户知道少了一层保护
            let mut fallback = decode_here(data)?;
            let warning = tr_fmt!("没能另起进程渲染（{why}），改在本进程里画的", why = why);
            fallback.note = Some(match fallback.note.take() {
                Some(note) => format!("{note}{}{warning}", clause_sep()),
                None => warning,
            });
            Ok(fallback)
        }
    }
}

/// 在本进程里渲染。测试里直接在本线程做（内存记账、panic 的位置都看得清）；
/// 正式运行时这是起不了另一个进程时的退路，放进栈大的线程，嵌套很深的图才不会把主程序撑爆。
fn decode_here(data: &[u8]) -> Result<Decoded, Error> {
    let rendered = if cfg!(test) {
        render(data)
    } else {
        isolated::on_big_stack(|| render(data))
    };
    rendered
        .map(|rendered| decoded(rendered, data))
        .map_err(|why| Error::Failed(format!("SVG: {why}")))
}

/// 渲染结果变成解码结果，并留下文件内容：放大之后好再渲清晰的一块。
fn decoded(rendered: Rendered, data: &[u8]) -> Decoded {
    let bmp = Bitmap::from_premul_rgba8(rendered.width, rendered.height, &rendered.rgba);
    let mut decoded = Decoded::still("SVG", bmp);
    decoded.note = rendered.note;
    decoded.vector = Vector::keep(TILE_JOB, 0, data);
    decoded
}

/// [`isolated`] 的子进程里做的活：SVG 只有一页，页码不看。
pub(super) fn job(data: &[u8], _page: usize) -> Result<Rendered, String> {
    render(data)
}

/// [`isolated`] 的子进程里做的另一件活：输入是瓦片的说明加文件内容。
pub(super) fn tile_job(input: &[u8], _page: usize) -> Result<Rendered, String> {
    let (tile, data) = Tile::split(input)?;
    render_tile(data, tile)
}

/// 文件解析成树。失败的原因不带格式名，由调用方加。
fn parse(data: &[u8]) -> Result<Tree, String> {
    let text = source::text_of(data)?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    Tree::from_str(text, &options(text)).map_err(|e| failure(&e))
}

/// 打开时渲成多大（像素），以及画布上的一个单位对应几个像素。瓦片以这个倍数为基准。
fn base_of(size: Size) -> Result<(usize, usize, f32, f32), String> {
    let (w, h) = render_size(size);
    let (sx, sy) = (w as f32 / size.width(), h as f32 / size.height());
    if !sx.is_finite() || !sy.is_finite() {
        return Err(tr("画布小得没法放大").into());
    }
    Ok((w, h, sx, sy))
}

/// 渲染。失败的原因不带格式名，由调用方加。
fn render(data: &[u8]) -> Result<Rendered, String> {
    let tree = parse(data)?;
    let size = tree.size();
    let (w, h, sx, sy) = base_of(size)?;
    check_size(w, h).map_err(plain)?;
    let mut pixmap = Pixmap::new(w as u32, h as u32).ok_or(tr("画布尺寸不对"))?;
    resvg::render(&tree, Transform::from_scale(sx, sy), &mut pixmap.as_mut());
    let note = (size.width().max(size.height()) > MAX_EDGE).then(|| {
        tr_fmt!(
            "画布有 {canvas_w}×{canvas_h} 这么大，按 {w}×{h} 渲染",
            canvas_w = size.width().round(),
            canvas_h = size.height().round(),
            w = w,
            h = h
        )
    });
    Ok(Rendered {
        width: w,
        height: h,
        rgba: pixmap.take(),
        note,
        pages: 1,
    })
}

/// 瓦片：按视图当前的缩放比，只渲露出来的那一块。
///
/// 画布到屏幕的映射就是打开时那张位图的映射（见 [`base_of`]）再乘上视图的倍数、挪到瓦片里的位置，
/// 所以叠在那张位图上严丝合缝，只是更清楚。失败的原因不带格式名。
fn render_tile(data: &[u8], tile: Tile) -> Result<Rendered, String> {
    let tree = parse(data)?;
    let (_, _, sx, sy) = base_of(tree.size())?;
    let zoom = tile.zoom as f32;
    let transform = Transform::from_row(
        sx * zoom,
        0.0,
        0.0,
        sy * zoom,
        tile.ox as f32,
        tile.oy as f32,
    );
    let mut pixmap = Pixmap::new(tile.w, tile.h).ok_or(tr("画布尺寸不对"))?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(Rendered {
        width: tile.w as usize,
        height: tile.h as usize,
        rgba: pixmap.take(),
        note: None,
        pages: 1,
    })
}

/// 渲染的像素尺寸：长边夹在 [`MIN_EDGE`]、[`MAX_EDGE`] 之间，比例不变。
fn render_size(size: Size) -> (usize, usize) {
    // f64：小到接近 f32 下限的画布，放大的倍数在 f32 里会溢出
    let (w, h) = (f64::from(size.width()), f64::from(size.height()));
    let long = w.max(h);
    let scale = long.clamp(f64::from(MIN_EDGE), f64::from(MAX_EDGE)) / long;
    (
        ((w * scale).round() as usize).max(1),
        ((h * scale).round() as usize).max(1),
    )
}

fn plain(e: Error) -> String {
    match e {
        Error::Failed(why) => why,
        Error::Unrecognized => tr("不是能识别的图像").into(),
    }
}

fn failure(e: &SvgError) -> String {
    match e {
        SvgError::NotAnUtf8Str => tr("不是 UTF-8 编码").into(),
        SvgError::SvgzFeatureNotEnabled => tr("没有开启 SVGZ 解压").into(),
        SvgError::MalformedGZip => tr("gzip 数据损坏").into(),
        SvgError::ElementsLimitReached
        | SvgError::ParsingFailed(roxmltree::Error::NodesLimitReached) => {
            tr("元素太多或嵌套太深（上限 100 万个元素、1024 层）").into()
        }
        SvgError::InvalidSize => tr("画布的宽或高不是正数").into(),
        SvgError::ParsingFailed(e) => tr_fmt!("解析失败：{e}", e = xml_failure(e)),
    }
}

/// XML 解析失败的原因（行、列都从 1 数）：手写、手改的文件里常见的几种说清楚，其余的原话交给 [`reason::library`]。
fn xml_failure(e: &XmlError) -> String {
    let line = e.pos().row;
    match e {
        XmlError::UnexpectedEndOfStream | XmlError::UnclosedRootNode => {
            reason::TOO_SHORT.tr().to_string()
        }
        XmlError::NoRootNode => tr("里面没有任何元素").into(),
        XmlError::UnknownToken(at) => tr_fmt!(
            "第 {line} 行第 {col} 列有读不懂的内容",
            line = at.row,
            col = at.col
        ),
        XmlError::UnexpectedCloseTag(expected, found, _) => tr_fmt!(
            "第 {line} 行：标签没有对上（该关闭 {expected}，写的却是 {found}）",
            line = line,
            expected = expected,
            found = found
        ),
        XmlError::UnknownNamespace(prefix, _) => tr_fmt!(
            "第 {line} 行用了没有声明的命名空间前缀“{prefix}”",
            line = line,
            prefix = prefix
        ),
        XmlError::UnknownEntityReference(name, _) => tr_fmt!(
            "第 {line} 行引用了没有定义的实体“{name}”",
            line = line,
            name = name
        ),
        XmlError::DuplicatedAttribute(name, _) => tr_fmt!(
            "第 {line} 行的属性“{name}”写了不止一次",
            line = line,
            name = name
        ),
        other => reason::library(&other.to_string()),
    }
}

// ---------- 解析选项 ----------

#[cfg_attr(not(feature = "svg-text"), allow(unused_variables))]
fn options(text: &str) -> Options<'static> {
    Options {
        image_href_resolver: ImageHrefResolver {
            resolve_data: guarded(ImageHrefResolver::default_data_resolver()),
            // 外部文件（本地路径、网址）一律不读
            resolve_string: Box::new(|_, _| None),
        },
        #[cfg(feature = "svg-text")]
        fontdb: if fonts::needed(text) {
            fonts::system()
        } else {
            Arc::default()
        },
        ..Options::default()
    }
}

/// 在默认的 `data:` 图片解析器外面套一层：位图先量尺寸，太大的不要。
fn guarded(inner: ImageHrefDataResolverFn<'static>) -> ImageHrefDataResolverFn<'static> {
    Box::new(move |mime, data, opt| {
        let kind = inner(mime, data.clone(), opt)?;
        // 内嵌的 SVG 不用量：它里面的图片在解析时也走这同一个解析器
        if matches!(kind, ImageKind::SVG(_)) {
            return Some(kind);
        }
        let size = imagesize::blob_size(&data).ok()?;
        (size.width as u64 * size.height as u64 <= MAX_EMBEDDED_PIXELS).then_some(kind)
    })
}
