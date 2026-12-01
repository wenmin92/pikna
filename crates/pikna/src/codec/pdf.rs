//! PDF，以及 PDF 兼容的 Adobe Illustrator 文件（`.ai`，保存时勾了“创建 PDF 兼容文件”的那种）：
//! 交给 hayro 栅格化成位图，一次一页：打开时是第一页，翻页就是再来要另一页（见 [`super::load_page`]）。
//!
//! PDF 页面是矢量的，没有“原始像素”，所以先定渲染尺寸：长边不到 [`MIN_EDGE`] 的放大到它，
//! 超过 [`MAX_EDGE`] 的缩小到它（并说明）；A4 纸大约是 175 dpi，缩放着看、读小字都有余量。
//! 放大到超过这个分辨率之后，界面按当前的缩放比再渲一次眼前的那一块（见 [`render_tile`]、[`super::tile`]），
//! 放多大都清楚。底色是纸白，不透明——和所有 PDF 阅读器一样，否则黑字在深色背景上就看不见了。
//!
//! PDF 是别人给的“程序”，和 SVG 一样按不可信的数据对待：
//! - 渲染在另一个进程里做（[`super::isolated`]）：嵌套很深的表单、没完没了的透明度分组、压缩炸弹
//!   能让渲染库栈溢出、吃光内存、算上几分钟，这些兜不住，只能让出事的是那个进程，有内存上限与时限；
//! - 不执行脚本、不跟任何链接，不读它引用的外部文件；
//! - 加了打开密码的 PDF 不去猜，也没处输入密码，直接说明白。没有打开密码、只限制了打印与复制的，照常打开。
//!
//! 字体：文件里嵌入的字体照用；没嵌入的，PDF 规定必须有的 14 种标准字体由 hayro 自带的替代品顶上，
//! 其余的按字形风格挑最接近的一种。这些替代品没有汉字，所以没嵌入字体的中日韩文字会画不出来，
//! 画不出来的会在说明里提到。

#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use hayro::hayro_interpret::font::FontQuery;
use hayro::hayro_interpret::TransformExt;
use hayro::hayro_interpret::{InterpreterSettings, InterpreterWarning};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use pikna_raster::Bitmap;

use super::isolated::{self, Failure, Rendered};
use super::{check_size, Decoded, DocPage, Error, Tile, Vector};
use crate::i18n::{clause_sep, tr, tr_fmt, trn};

/// 交给 [`isolated`] 的活的名字。
pub(super) const JOB: &str = "pdf";
/// 另一件活：按当前的缩放比只渲一块（瓦片，见 [`super::tile`]）。
pub(super) const TILE_JOB: &str = "pdf-tile";
/// 另一件活：只数页数（批量转换要先知道有几页，才知道该转哪几页）。
pub(super) const COUNT_JOB: &str = "pdf-pages";
/// 渲染后长边的下限：尺寸很小的页面放大到这么大再显示。
const MIN_EDGE: f64 = 2048.0;
/// 渲染后长边的上限：更大的页面缩小渲染。
const MAX_EDGE: f64 = 4096.0;
/// 文件头（`%PDF-`）最多出现在多靠后的位置：规范允许前面有一点杂物，但只允许到 1024 字节。
const HEADER_WITHIN: usize = 1024;

/// 数据像不像 PDF：`%PDF-` 在开头 1024 字节之内。
pub fn is_pdf(data: &[u8]) -> bool {
    data[..data.len().min(HEADER_WITHIN + 5)]
        .windows(5)
        .any(|w| w == b"%PDF-")
}

/// 解出第 `page` 页（从 0 数起）。`ext` 只用来决定叫“PDF”还是“AI”。
pub fn decode(data: &[u8], ext: Option<&str>, page: usize) -> Result<Decoded, Error> {
    let format = if ext == Some("ai") { "AI" } else { "PDF" };
    // 测试与模糊测试在本进程里做：快，出了 panic 当场看得到；隔离本身有专门的测试
    if cfg!(test) {
        decode_here(data, format, page)
    } else {
        decode_apart(data, format, page)
    }
}

/// 在另一个进程里渲染。
fn decode_apart(data: &[u8], format: &'static str, page: usize) -> Result<Decoded, Error> {
    match isolated::run(JOB, page, data) {
        Ok(rendered) => {
            check_size(rendered.width, rendered.height)?;
            Ok(decoded(rendered, format, page, data))
        }
        Err(Failure::Failed(why)) => Err(Error::Failed(format!("{format}: {why}"))),
        Err(Failure::NoHelper(why)) => {
            // 起不了另一个进程（极少见）：退回本进程里做，并让用户知道少了一层保护
            let mut fallback = decode_here(data, format, page)?;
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
/// 正式运行时这是起不了另一个进程时的退路，放进栈大的线程，嵌套很深的页面才不会把主程序撑爆。
fn decode_here(data: &[u8], format: &'static str, page: usize) -> Result<Decoded, Error> {
    let rendered = if cfg!(test) {
        render(data, page)
    } else {
        isolated::on_big_stack(|| render(data, page))
    };
    rendered
        .map(|rendered| decoded(rendered, format, page, data))
        .map_err(|why| Error::Failed(format!("{format}: {why}")))
}

/// 渲染结果变成解码结果。不止一页的文档记下共几页、眼前是第几页（界面据此显示“第 N / M 页”并能翻页），
/// 免得人以为整份文件就这一页。文件内容留一份：放大之后好再渲清晰的一块。
fn decoded(rendered: Rendered, format: &'static str, page: usize, data: &[u8]) -> Decoded {
    let bmp = Bitmap::from_premul_rgba8(rendered.width, rendered.height, &rendered.rgba);
    let mut decoded = Decoded::still(format, bmp);
    decoded.note = rendered.note;
    decoded.vector = Vector::keep(TILE_JOB, page, data);
    if rendered.pages > 1 {
        decoded.paged = true;
        decoded.doc = Some(DocPage {
            index: page,
            count: rendered.pages,
        });
    }
    decoded
}

/// [`isolated`] 的子进程里做的活。
pub(super) fn job(data: &[u8], page: usize) -> Result<Rendered, String> {
    render(data, page)
}

/// 文件一共几页。只读页面目录、不渲染，但解析 PDF 同样是在处理别人给的“程序”，所以也放进另一个进程。
/// 失败的原因不带格式名（数不出来的话，转换时渲染那一步会把原因再说一遍）。
pub fn page_count(data: &[u8]) -> Result<usize, String> {
    // 测试在本进程里数（隔离本身有专门的测试）
    if cfg!(test) {
        return pages_of(data);
    }
    match isolated::run(COUNT_JOB, 0, data) {
        Ok(counted) => Ok(counted.pages),
        Err(Failure::Failed(why)) => Err(why),
        // 起不了另一个进程（极少见）：退回本进程里数，放进栈大的线程
        Err(Failure::NoHelper(_)) => isolated::on_big_stack(|| pages_of(data)),
    }
}

/// [`isolated`] 的子进程里数页数的活：回复里要有一张图，就放一个占位的 1×1，页数在 `pages` 里。
pub(super) fn count_job(data: &[u8], _page: usize) -> Result<Rendered, String> {
    Ok(Rendered {
        width: 1,
        height: 1,
        rgba: vec![0; 4],
        note: None,
        pages: pages_of(data)?,
    })
}

fn pages_of(data: &[u8]) -> Result<usize, String> {
    let pdf = Pdf::new(data.to_vec()).map_err(failure)?;
    match pdf.pages().len() {
        0 => Err(tr("文件里没有可显示的页面").into()),
        count => Ok(count),
    }
}

/// 页面（单位是点）打开时渲成多大的位图：长边夹在 [`MIN_EDGE`]、[`MAX_EDGE`] 之间，比例不变。
/// 瓦片以这个倍数为基准，所以叠在那张位图上严丝合缝。
struct Base {
    /// 页面的宽高（点）。
    w: f64,
    h: f64,
    /// 位图的宽高（像素）。
    out_w: usize,
    out_h: usize,
}

impl Base {
    fn of(page: &Page<'_>) -> Result<Base, String> {
        let (width, height) = page.render_dimensions();
        let (w, h) = (f64::from(width), f64::from(height));
        let long = w.max(h);
        if !long.is_finite() || long <= 0.0 {
            return Err(tr("页面的尺寸不对").into());
        }
        let scale = long.clamp(MIN_EDGE, MAX_EDGE) / long;
        Ok(Base {
            w,
            h,
            out_w: ((w * scale).round() as usize).max(1),
            out_h: ((h * scale).round() as usize).max(1),
        })
    }

    /// 一个点渲成多少像素（横、纵）。渲染库按“页宽 × 倍数”向下取整定画布；
    /// 多给 0.01 个像素，免得 2048.0 算成 2047.9999 而少一像素。
    fn scales(&self) -> (f32, f32) {
        (
            ((self.out_w as f64 + 0.01) / self.w) as f32,
            ((self.out_h as f64 + 0.01) / self.h) as f32,
        )
    }
}

/// 渲染第 `page` 页。失败的原因不带格式名，由调用方加。
fn render(data: &[u8], page: usize) -> Result<Rendered, String> {
    let pdf = Pdf::new(data.to_vec()).map_err(failure)?;
    let pages = pdf.pages();
    let count = pages.len();
    if count == 0 {
        return Err(tr("文件里没有可显示的页面").into());
    }
    let Some(target) = pages.get(page) else {
        return Err(trn!(
            count,
            "只有 {count} 页，没有第 {page} 页",
            page = page + 1,
            count = count
        ));
    };
    let base = Base::of(target)?;
    check_size(base.out_w, base.out_h).map_err(plain)?;

    let trouble = Trouble::default();
    let settings = trouble.settings();
    let (x_scale, y_scale) = base.scales();
    let pixmap = hayro::render(
        target,
        &RenderCache::new(),
        &settings,
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale,
            y_scale,
            bg_color: WHITE,
        },
    );
    let (done_w, done_h) = (usize::from(pixmap.width()), usize::from(pixmap.height()));
    if done_w == 0 || done_h == 0 {
        return Err(tr("页面渲染出来是空的").into());
    }

    let mut notes = Vec::new();
    if base.w.max(base.h) > MAX_EDGE {
        notes.push(tr_fmt!(
            "页面有 {page_w}×{page_h} 点这么大，按 {done_w}×{done_h} 渲染",
            page_w = base.w.round(),
            page_h = base.h.round(),
            done_w = done_w,
            done_h = done_h
        ));
    }
    notes.extend(trouble.report().into_iter().map(String::from));
    Ok(Rendered {
        width: done_w,
        height: done_h,
        rgba: pixmap.data_as_u8_slice().to_vec(),
        note: (!notes.is_empty()).then(|| notes.join(clause_sep())),
        pages: count,
    })
}

/// [`isolated`] 的子进程里做的另一件活：输入是瓦片的说明加文件内容，渲的是第 `page` 页。
pub(super) fn tile_job(input: &[u8], page: usize) -> Result<Rendered, String> {
    let (tile, data) = Tile::split(input)?;
    render_tile(data, page, tile)
}

/// 瓦片：按视图当前的缩放比，只渲第 `page` 页露出来的那一块。失败的原因不带格式名。
///
/// 页面到屏幕的映射就是打开时那张位图的映射（见 [`Base::scales`]）再乘上视图的倍数、挪到瓦片里的位置。
/// 渲染库的 `render` 只会从页面的左上角起按一个倍数渲整页；这里改用能指定任意变换的 `render_into`，
/// 画布只有瓦片那么大，页面的其余部分渲染库自己裁掉，所以放大多少倍花的像素都一样。
fn render_tile(data: &[u8], page: usize, tile: Tile) -> Result<Rendered, String> {
    let pdf = Pdf::new(data.to_vec()).map_err(failure)?;
    let pages = pdf.pages();
    let Some(target) = pages.get(page) else {
        return Err(trn!(
            pages.len(),
            "只有 {count} 页，没有第 {page} 页",
            count = pages.len(),
            page = page + 1
        ));
    };
    let (x_scale, y_scale) = Base::of(target)?.scales();
    let transform = Affine::translate((tile.ox, tile.oy))
        * Affine::scale_non_uniform(
            f64::from(x_scale) * tile.zoom,
            f64::from(y_scale) * tile.zoom,
        )
        * target.initial_transform(true).to_kurbo();
    // 瓦片的边长不超过 16384（见 `Tile::check`），装得进画布的 16 位
    let mut ctx = RenderContext::new(tile.w as u16, tile.h as u16);
    hayro::render_into(
        target,
        &RenderCache::new(),
        &Trouble::default().settings(),
        &RenderSettings::default(),
        &mut ctx,
        transform,
    );
    ctx.flush();
    let mut pixmap = Pixmap::new(ctx.width(), ctx.height());
    ctx.render_with(
        &mut pixmap,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..Default::default()
        },
    );
    Ok(Rendered {
        width: usize::from(pixmap.width()),
        height: usize::from(pixmap.height()),
        rgba: pixmap.data_as_u8_slice().to_vec(),
        note: None,
        pages: pages.len(),
    })
}

fn plain(e: Error) -> String {
    match e {
        Error::Failed(why) => why,
        Error::Unrecognized => tr("不是能识别的图像").into(),
    }
}

fn failure(e: LoadPdfError) -> String {
    match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => {
            tr("文件设了打开密码，没法打开").into()
        }
        LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => {
            tr("文件用了不支持的加密方式").into()
        }
        LoadPdfError::Decryption(_) => tr("文件的加密信息有问题").into(),
        LoadPdfError::Invalid => tr("文件损坏，或者没有可显示的页面").into(),
    }
}

/// 渲染中遇到的、让画面与原稿有出入的情况：渲染库只通知“出过这种事”，不说在哪。
#[derive(Default)]
struct Trouble {
    /// 有的字体没法加载。
    font: Arc<AtomicBool>,
    /// 有的字体没嵌入文件，只能用自带的替代字体（只有没嵌入的中日韩等 CID 字体会问到替代字体；
    /// 没嵌入的西文字体由渲染库自己挑标准字体，不经过这里）。
    substituted: Arc<AtomicBool>,
    image: Arc<AtomicBool>,
    annotation: Arc<AtomicBool>,
}

impl Trouble {
    /// 渲染库的设置：字体、图像、批注出的状况记在这里。
    fn settings(&self) -> InterpreterSettings {
        let defaults = InterpreterSettings::default();
        let resolve = defaults.font_resolver.clone();
        let substituted = self.substituted.clone();
        let (font, image, annotation) = (
            self.font.clone(),
            self.image.clone(),
            self.annotation.clone(),
        );
        InterpreterSettings {
            // 默认的办法照用（自带的替代字体），只是记下“用了替代字体”这件事
            font_resolver: Arc::new(move |query| {
                if matches!(query, FontQuery::Fallback(_)) {
                    substituted.store(true, Ordering::Relaxed);
                }
                resolve(query)
            }),
            warning_sink: Arc::new(move |warning| {
                let seen = match warning {
                    InterpreterWarning::UnsupportedFont => &font,
                    InterpreterWarning::ImageDecodeFailure => &image,
                    InterpreterWarning::UnresolvedAnnotationAppearance => &annotation,
                    // 以后渲染库再加的种类：不知道怎么说，不提
                    _ => return,
                };
                seen.store(true, Ordering::Relaxed);
            }),
            ..defaults
        }
    }

    /// 要告诉用户的话，每种情况一句。
    fn report(&self) -> Vec<&'static str> {
        [
            (&self.font, tr("有的字体没能加载，那些文字没画出来")),
            (
                &self.substituted,
                tr("有的字体没嵌入文件，只能用自带的替代字体，里面没有的字（如汉字）画不出来"),
            ),
            (&self.image, tr("有的图像没能解码，没画出来")),
            (&self.annotation, tr("有的批注没能画出来")),
        ]
        .into_iter()
        .filter(|(seen, _)| seen.load(Ordering::Relaxed))
        .map(|(_, what)| what)
        .collect()
    }
}
