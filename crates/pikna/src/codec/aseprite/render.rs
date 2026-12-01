//! 把一帧的图层叠成一幅画：从最底下的图层往上，每一层的图元按它的混合模式与不透明度盖上去。
//!
//! 约定与 Aseprite 一致：
//! - 隐藏的图层与参考图层不画；隐藏的图层组连同里面的一起不画；
//! - 图元的不透明度乘上图层的；索引色里等于“透明序号”的像素是透明的，背景层除外；
//! - 图层组的混合模式或不透明度不是默认值时，先把组里的图层叠在一块透明画布上，再整个盖上去；
//!   是默认值的话，组里的图层直接叠在下面的内容上；
//! - 图元的 z 序把它在同级图层里的先后挪动几层（规范里的 NOTE.5）；
//! - 图块图层按图块编号从图块集里取像素，支持沿对角线、水平、垂直的翻转。

use super::blend::{composite, scale, Mode, Rgba};
use super::file::{Cel, Content, Depth, Layer, LayerKind, Sprite, Tilemap, Tileset};
use crate::i18n::tr;
use crate::memory;

/// 合成量的上限，单位是“像素 × 代价”（普通模式 1，别的混合模式 8）：大约是几秒钟的活。
const MAX_WORK: u64 = 1_600_000_000;

#[derive(Debug)]
pub(super) enum Stop {
    /// 合成量到了上限。
    Work,
    /// 内存不够。
    Memory(String),
}

pub(super) struct Renderer<'a> {
    sprite: &'a Sprite,
    work_left: u64,
    frame: usize,
}

impl<'a> Renderer<'a> {
    pub fn new(sprite: &'a Sprite) -> Self {
        Self::with_limit(sprite, MAX_WORK)
    }

    /// 合成量的上限由调用方定（测试用小的上限，不必真去算几十亿个像素）。
    pub fn with_limit(sprite: &'a Sprite, work: u64) -> Self {
        Self {
            sprite,
            work_left: work,
            frame: 0,
        }
    }

    /// 第 `index` 帧的画面：不预乘的 RGBA，一行接一行，自上而下。
    pub fn frame(&mut self, index: usize) -> Result<Vec<Rgba>, Stop> {
        self.frame = index;
        let sprite = self.sprite;
        let mut canvas = self.blank()?;
        self.draw_all(&mut canvas, &sprite.roots)?;
        Ok(canvas)
    }

    fn blank(&self) -> Result<Vec<Rgba>, Stop> {
        let pixels = self.sprite.w * self.sprite.h;
        memory::ensure(pixels as u64 * 4, tr("合成这个文件的画面")).map_err(Stop::Memory)?;
        Ok(vec![[0; 4]; pixels])
    }

    fn charge(&mut self, pixels: u64, mode: Mode) -> Result<(), Stop> {
        let cost = pixels * if mode == Mode::Normal { 1 } else { 8 };
        if cost > self.work_left {
            return Err(Stop::Work);
        }
        self.work_left -= cost;
        Ok(())
    }

    /// 同一级的图层，从下往上画。
    fn draw_all(&mut self, canvas: &mut [Rgba], siblings: &[usize]) -> Result<(), Stop> {
        let sprite = self.sprite;
        // 先后次序：图层序号加上这一帧里图元的挪动，平手时挪得少的在下（规范的 NOTE.5）
        let mut order: Vec<(i64, i32, usize)> = siblings
            .iter()
            .map(|&i| {
                let shift = match sprite.layers[i].kind {
                    LayerKind::Group => 0,
                    _ => sprite.cel(self.frame, i).map_or(0, |(z, _)| z),
                };
                (i as i64 + i64::from(shift), shift, i)
            })
            .collect();
        order.sort_unstable();
        for (_, _, i) in order {
            let layer = &sprite.layers[i];
            if !layer.visible() || layer.reference() {
                continue;
            }
            if layer.kind == LayerKind::Group {
                self.draw_group(canvas, layer, i)?;
            } else if let Some((_, cel)) = sprite.cel(self.frame, i) {
                self.draw_cel(canvas, layer, cel)?;
            }
        }
        Ok(())
    }

    fn draw_group(&mut self, canvas: &mut [Rgba], group: &Layer, index: usize) -> Result<(), Stop> {
        let sprite = self.sprite;
        let (mode, opacity) = (sprite.layer_mode(group), sprite.layer_opacity(group));
        let children = &sprite.children[index][..];
        if opacity == 255 && mode == Mode::Normal {
            return self.draw_all(canvas, children);
        }
        if opacity == 0 {
            return Ok(());
        }
        let mut inner = self.blank()?;
        self.draw_all(&mut inner, children)?;
        self.charge(inner.len() as u64, mode)?;
        for (below, &above) in canvas.iter_mut().zip(&inner) {
            if above[3] != 0 {
                *below = composite(mode, *below, above, opacity);
            }
        }
        Ok(())
    }

    fn draw_cel(&mut self, canvas: &mut [Rgba], layer: &Layer, cel: &Cel) -> Result<(), Stop> {
        let sprite = self.sprite;
        let opacity = scale(sprite.layer_opacity(layer), cel.opacity);
        let tileset = match layer.kind {
            LayerKind::Tilemap(id) => sprite.tileset(id),
            _ => None,
        };
        // 图元盖住的范围（图元的左上角可以在画布外面）
        let (width, height) = match (&cel.content, tileset) {
            (Content::Image(image), _) => (image.w, image.h),
            (Content::Tilemap(map), Some(set)) => (map.w * set.tile_w, map.h * set.tile_h),
            _ => return Ok(()),
        };
        let (cx, cy) = (i64::from(cel.x), i64::from(cel.y));
        let left = cx.max(0);
        let right = (cx + width as i64).min(sprite.w as i64);
        let top = cy.max(0);
        let bottom = (cy + height as i64).min(sprite.h as i64);
        if opacity == 0 || left >= right || top >= bottom {
            return Ok(());
        }
        self.charge(((right - left) * (bottom - top)) as u64, layer.mode)?;
        let mut row = vec![[0u8; 4]; (right - left) as usize];
        for y in top..bottom {
            let (sx, sy) = ((left - cx) as usize, (y - cy) as usize);
            match (&cel.content, tileset) {
                (Content::Image(image), _) => {
                    let start = sy * image.w + sx;
                    for (k, out) in row.iter_mut().enumerate() {
                        *out = self.pixel(&image.data, start + k, layer);
                    }
                }
                (Content::Tilemap(map), Some(set)) => {
                    for (k, out) in row.iter_mut().enumerate() {
                        *out = self.tile_pixel(map, set, sx + k, sy, layer);
                    }
                }
                _ => {}
            }
            let at = y as usize * sprite.w + left as usize;
            for (below, &above) in canvas[at..at + row.len()].iter_mut().zip(&row) {
                if above[3] != 0 {
                    *below = composite(layer.mode, *below, above, opacity);
                }
            }
        }
        Ok(())
    }

    /// 一个像素换成 RGBA。数据不够的地方当透明，免得坏文件让它越界。
    fn pixel(&self, data: &[u8], index: usize, layer: &Layer) -> Rgba {
        let sprite = self.sprite;
        match sprite.depth {
            Depth::Rgba => match data.get(index * 4..index * 4 + 4) {
                Some(&[r, g, b, a]) => [r, g, b, a],
                _ => [0; 4],
            },
            Depth::Gray => match data.get(index * 2..index * 2 + 2) {
                Some(&[v, a]) => [v, v, v, a],
                _ => [0; 4],
            },
            Depth::Indexed => match data.get(index) {
                Some(&i) if i == sprite.transparent && !layer.background() => [0; 4],
                Some(&i) => sprite
                    .palette
                    .get(usize::from(i))
                    .copied()
                    .unwrap_or([0; 4]),
                None => [0; 4],
            },
        }
    }

    /// 图块图层里 `(x, y)` 处的像素（相对图元的左上角）。
    fn tile_pixel(&self, map: &Tilemap, set: &Tileset, x: usize, y: usize, layer: &Layer) -> Rgba {
        let (tile_w, tile_h) = (set.tile_w, set.tile_h);
        let at = (y / tile_h) * map.w + x / tile_w;
        let raw = map.tiles.get(at).copied().unwrap_or(0);
        let id = (raw & map.id_mask) as usize;
        let empty = if set.zero_is_empty {
            id == 0
        } else {
            raw == u32::MAX
        };
        if empty || id >= set.count {
            return [0; 4];
        }
        let (mut px, mut py) = (x % tile_w, y % tile_h);
        // 图块先沿对角线翻（行列互换），再水平翻，最后垂直翻；这里从结果倒着找回图块里的位置。
        // 行列互换只对正方形的图块有意义
        if raw & map.flip_x != 0 {
            px = tile_w - 1 - px;
        }
        if raw & map.flip_y != 0 {
            py = tile_h - 1 - py;
        }
        if raw & map.flip_d != 0 && tile_w == tile_h {
            std::mem::swap(&mut px, &mut py);
        }
        self.pixel(&set.pixels, (id * tile_h + py) * tile_w + px, layer)
    }
}
