//! Aseprite（`.ase`、`.aseprite`）：像素画软件的原生格式，自己把图层叠出来。
//!
//! 文件里存的是各图层在各帧里的像素（图元），没有合成好的整幅画，所以要看到画面就得照 Aseprite 的
//! 规矩叠：十九种混合模式（8 位整数的算法，与 Aseprite 逐位一致）、图层与图元的不透明度、索引色的
//! 透明序号、图层组（可以带着混合模式与不透明度）、链接的图元、图块图层（含翻转）、图元的 z 序。
//! 多帧的文件就是动画，每帧一个时长。
//!
//! 与 Aseprite 导出的 PNG 逐像素对照过：Aseprite 的混合模式、索引色、灰度、图块图层样本取自
//! asefile 项目的测试数据（MIT 许可，见 `tests/fixtures/aseprite/`）。
//!
//! 画不出来的：参考图层（本来也不进导出的画面）；索引色文件里半透明的图层，Aseprite 会去调色板里
//! 找最接近的颜色，这里按真彩色合成。文件读不全时能画多少画多少。

mod blend;
mod file;
#[cfg(test)]
mod oracle;
mod render;
#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;

use pikna_raster::Bitmap;

use super::anim::{check_canvas, Sink};
use super::{Decoded, Error};
use crate::i18n::{clause_sep, tr, trn};
use file::{bad, Sprite};
use render::{Renderer, Stop};

/// ICC 配置文件只在是 RGB 的时候才套得上（灰度配置文件套不到彩色的输出上）。
const RGB_PROFILE: &[u8] = b"RGB ";

/// 是 Aseprite 文件吗：看文件头里的魔数。
pub(super) fn is_aseprite(data: &[u8]) -> bool {
    file::is_aseprite(data)
}

pub(super) fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let sprite = file::parse(data)?;
    check_canvas(sprite.w, sprite.h)?;
    let mut renderer = Renderer::new(&sprite);
    let mut sink = Sink::new();
    let mut shown = 0;
    let mut out_of_work = false;
    for (index, frame) in sprite.frames.iter().enumerate() {
        let pixels = match renderer.frame(index) {
            Ok(pixels) => pixels,
            // 第一帧就画不出来是错误；后面的帧画不出来，前面画好的照常给
            Err(Stop::Memory(why)) if shown == 0 => return Err(Error::Failed(why)),
            Err(Stop::Work) if shown == 0 => {
                return Err(bad(tr("图层太多、画布太大，合成不过来")));
            }
            Err(stop) => {
                out_of_work = matches!(stop, Stop::Work);
                break;
            }
        };
        let bmp = Bitmap::from_rgba8(sprite.w, sprite.h, pixels.as_flattened());
        if !sink.push(bmp, frame.ms) {
            break;
        }
        shown += 1;
    }
    let mut decoded = sink
        .finish("Aseprite")
        .ok_or_else(|| bad(tr("不含任何帧")))?;
    decoded.meta.icc = sprite
        .icc
        .clone()
        .filter(|profile| profile.get(16..20) == Some(RGB_PROFILE));
    decoded.note = notes(&sprite, shown, out_of_work, decoded.note.take());
    Ok(decoded)
}

/// 没能画出来的，告诉用户。`earlier` 是动画内存预算那边已经给出的话。
fn notes(
    sprite: &Sprite,
    shown: usize,
    out_of_work: bool,
    earlier: Option<String>,
) -> Option<String> {
    let report = &sprite.report;
    let mut notes: Vec<String> = earlier.into_iter().collect();
    if report.cut {
        notes.push(tr("文件被截断了，能画多少画多少").to_string());
    }
    if report.broken > 0 {
        notes.push(trn!(
            report.broken,
            "{count} 块图层数据已损坏，没有画出来",
            count = report.broken
        ));
    }
    if report.unknown_mode {
        notes.push(
            tr("有图层用了 Pikna 不认识的混合模式（多半来自更新的 Aseprite），按“普通”画")
                .to_string(),
        );
    }
    if report.external_tileset {
        notes.push(tr("有图块集存放在别的文件里，没有读，用到它的图块图层是空的").to_string());
    }
    if report.over_budget {
        notes.push(trn!(
            sprite.frames.len(),
            "图层的像素太多，只读了前 {count} 帧",
            count = sprite.frames.len()
        ));
    }
    if out_of_work {
        notes.push(trn!(
            shown,
            "合成量太大，只载入前 {shown} 帧",
            shown = shown
        ));
    }
    (!notes.is_empty()).then(|| notes.join(clause_sep()))
}
