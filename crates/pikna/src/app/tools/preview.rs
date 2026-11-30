//! 滤镜的实时预览：只算画面上露出的那一块，并且按屏幕上看到的分辨率算，拖滑块才跟得上手。
//!
//! 整幅 24 MP 的图做一次高斯模糊要好几百毫秒，而窗口里只看得见其中一小块，缩小了看的时候
//! 更是只用得上金字塔里一层小得多的图。所以预览取“画面上露出的那一块”——缩小显示时取分辨率
//! 刚好够用的那一级——在它上面施加滤镜，结果再按原来的位置摆回画面。
//!
//! 以像素计的参数（模糊半径、马赛克方块）按取用那一级的比例换算，看上去与“应用”之后是同一回事；
//! 放大看（≥100%）时取的就是原图，块里的每个像素都与整幅图上算出来的一致（块的四周带着滤镜
//! 需要的余量，见 [`Fx::margin`]）。块太大跟不上手时才退到更小的一级，画面会略软一点。
//!
//! 颜色通道查看（只看红、绿、蓝或透明度）也走这条路：算的不是滤镜而是 [`Effect::Plane`]，
//! 同样只算露出的那一块，放大到再大的图也不会为它多占一整份内存。

mod perspective;
mod rotation;

use std::sync::Arc;

use pikna_raster::{Bitmap, Fx, Placement, Plane, Pyramid};

use self::perspective::Warped;
use self::rotation::Turned;
use crate::picture::Picture;
use crate::view::View;

/// 预览一次最多处理这么多像素：拖滑块时每动一下都要重算，再大就跟不上手了。
const MAX_PIXELS: usize = 3_000_000;

/// 看通道时一次最多处理这么多像素：它只在平移、缩放时才重算，每个像素又只取一个分量，
/// 放宽到 4K 甚至 5K 的整屏也跟得上；这样放大到 100% 看时不会退到更小的一级而发软。
const MAX_PLANE_PIXELS: usize = 16_000_000;

/// 预览块上算的是什么。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Effect {
    /// 滤镜面板里调着的滤镜。
    Fx(Fx),
    /// 只看 `plane` 通道；`tinted` 是红、绿、蓝用各自的颜色画而不是灰度（见 [`Bitmap::plane`]）。
    Plane { plane: Plane, tinted: bool },
}

impl From<Fx> for Effect {
    fn from(fx: Fx) -> Effect {
        Effect::Fx(fx)
    }
}

impl Effect {
    /// 取块四周要多带的像素数（见 [`Fx::margin`]）；通道是逐像素的，用不着。
    fn margin(self, scale: f64) -> usize {
        match self {
            Effect::Fx(fx) => fx.margin(scale),
            Effect::Plane { .. } => 0,
        }
    }

    /// 取块要对齐的格子边长（见 [`Fx::grid`]）；通道没有格子。
    fn grid(self, scale: f64) -> usize {
        match self {
            Effect::Fx(fx) => fx.grid(scale),
            Effect::Plane { .. } => 1,
        }
    }

    /// 一次最多处理多少像素，超了就退到更小的一级。
    fn cap(self) -> usize {
        match self {
            Effect::Fx(_) => MAX_PIXELS,
            Effect::Plane { .. } => MAX_PLANE_PIXELS,
        }
    }

    /// 在 `bmp`（相对原图的缩放比是 `scale`）上算出结果。
    fn apply(self, bmp: &Bitmap, scale: f64) -> Bitmap {
        match self {
            Effect::Fx(fx) => fx.apply(bmp, scale),
            Effect::Plane { plane, tinted } => bmp.plane(plane, tinted),
        }
    }
}

/// 取哪一块来算。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Plan {
    /// 金字塔的级别：0 是原图，每高一级边长减半。
    level: usize,
    /// 取框在这一级位图上的左上角与尺寸：已带上滤镜需要的余量、对齐到马赛克的格子。
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// 这一级相对原图的比例。
fn level_scale(level: usize) -> f64 {
    1.0 / (1u64 << level) as f64
}

/// 窗口 `win`（像素）里要显示这张图时，该取哪一块来算 `effect`。
fn plan(pyr: &Pyramid, view: View, win: (usize, usize), effect: Effect) -> Plan {
    plan_within(pyr, view, win, effect, effect.cap())
}

fn plan_within(
    pyr: &Pyramid,
    view: View,
    win: (usize, usize),
    effect: impl Into<Effect>,
    cap: usize,
) -> Plan {
    let effect = effect.into();
    let base = pyr.base();
    // 窗口里露出的那一块，用图像坐标表示，限制在图内
    let shown = |origin: f64, win: usize, len: usize| {
        let at = |screen: f64| ((screen - origin) / view.zoom).clamp(0.0, len as f64);
        (at(0.0), at(win as f64))
    };
    let x = shown(view.ox, win.0, base.w);
    let y = shown(view.oy, win.1, base.h);
    // 缩小显示时 `draw` 取的那一级：预览至少要有这一级的分辨率
    let drawn = if view.zoom < 1.0 {
        (-view.zoom.log2()).floor() as usize
    } else {
        0
    };
    let first = drawn.min(pyr.levels() - 1);
    let mut plan = at_level(pyr, first, x, y, effect);
    for level in first + 1..pyr.levels() {
        if plan.w * plan.h <= cap {
            break;
        }
        plan = at_level(pyr, level, x, y, effect);
    }
    plan
}

/// 在第 `level` 级上取框：`x`、`y` 是露出部分在原图上的范围。
fn at_level(pyr: &Pyramid, level: usize, x: (f64, f64), y: (f64, f64), effect: Effect) -> Plan {
    let bmp = pyr.level(level);
    let scale = level_scale(level);
    let (margin, grid) = (effect.margin(scale), effect.grid(scale));
    // 一条轴上：露出的部分向外取整、再向外带上余量，起点往前、终点往后对齐到格子（到图边为止）
    let axis = |(a, b): (f64, f64), len: usize| {
        let lo = ((a * scale).floor() as usize).saturating_sub(margin) / grid * grid;
        let lo = lo.min(len - 1);
        let hi = (((b * scale).ceil() as usize + margin).div_ceil(grid) * grid).clamp(lo + 1, len);
        (lo, hi - lo)
    };
    let ((x, w), (y, h)) = (axis(x, bmp.w), axis(y, bmp.h));
    Plan { level, x, y, w, h }
}

/// 算好的预览块：记着是为哪张图、哪一帧、哪个取框与哪个滤镜（或通道）算的，条件没变就不重算。
struct Cached {
    pic: Arc<Picture>,
    frame: usize,
    plan: Plan,
    effect: Effect,
    proxy: Pyramid,
}

#[derive(Default)]
pub(in crate::app) struct Preview {
    cached: Option<Cached>,
    /// 旋转面板的预览块（见 [`rotation`]）。
    turned: Option<Turned>,
    /// 透视校正面板的预览块（见 [`perspective`]）。
    warped: Option<Warped>,
}

impl Preview {
    /// 把滤镜（或通道，见 [`Effect`]）施加在窗口 `win` 里露出的那一块上。返回算好的块，
    /// 以及把它画回画面所用的摆放。条件与上一次相同就直接用上一次的结果
    /// （鼠标划过面板这类只需要重绘的时候）。
    pub(in crate::app) fn render(
        &mut self,
        pic: &Arc<Picture>,
        frame: usize,
        view: View,
        win: (usize, usize),
        effect: impl Into<Effect>,
    ) -> Option<(&Pyramid, Placement)> {
        let effect = effect.into();
        let frame = frame.min(pic.frames.len().checked_sub(1)?);
        let pyr = &pic.frames[frame].pyr;
        let plan = plan(pyr, view, win, effect);
        let fresh = self.cached.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.pic, pic) && c.frame == frame && c.plan == plan && c.effect == effect
        });
        if !fresh {
            let tile = pyr
                .level(plan.level)
                .cropped(plan.x, plan.y, plan.w, plan.h)?;
            let proxy = Pyramid::flat(effect.apply(&tile, level_scale(plan.level)));
            self.cached = Some(Cached {
                pic: pic.clone(),
                frame,
                plan,
                effect,
                proxy,
            });
        }
        let cached = self.cached.as_ref()?;
        // 块上一个像素对应原图的 2^level 个像素
        let k = (1u64 << plan.level) as f64;
        let place = Placement {
            ox: view.ox + view.zoom * k * plan.x as f64,
            oy: view.oy + view.zoom * k * plan.y as f64,
            zoom: view.zoom * k,
        };
        Some((&cached.proxy, place))
    }

    /// 丢掉算好的块（关掉面板、换了图）。
    pub(in crate::app) fn clear(&mut self) {
        self.cached = None;
        self.turned = None;
        self.warped = None;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pikna_raster::{draw, Adjust, Bitmap, Quality};

    use super::*;
    use crate::codec::{Decoded, Frame};

    fn view(zoom: f64, ox: f64, oy: f64) -> View {
        View { zoom, ox, oy }
    }

    /// 带花纹的不透明图，每个像素都不一样。
    fn pattern(w: usize, h: usize) -> Bitmap {
        let px = (0..w * h)
            .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(2_654_435_761) >> 8)
            .collect();
        Bitmap::from_argb(w, h, px, true)
    }

    fn picture_of(frames: Vec<Bitmap>) -> Arc<Picture> {
        let frames = frames
            .into_iter()
            .map(|bmp| Frame {
                bmp,
                delay: Duration::from_millis(40),
            })
            .collect();
        Arc::new(Picture::from_decoded(Decoded::of(frames, "TEST", None)))
    }

    fn invert() -> Fx {
        Fx::Invert
    }

    fn blur(radius: u32) -> Fx {
        Fx::Blur { radius }
    }

    // ---------- 取框 ----------

    #[test]
    fn at_100_percent_the_plan_is_the_part_of_the_original_that_shows() {
        let pyr = Pyramid::new(pattern(1000, 800));
        let p = plan_within(
            &pyr,
            view(1.0, -100.0, -50.0),
            (400, 300),
            invert(),
            MAX_PIXELS,
        );
        assert_eq!(
            p,
            Plan {
                level: 0,
                x: 100,
                y: 50,
                w: 400,
                h: 300
            }
        );
        // 放大：露出来的更少
        let p = plan_within(
            &pyr,
            view(4.0, -400.0, -200.0),
            (400, 300),
            invert(),
            MAX_PIXELS,
        );
        assert_eq!((p.level, p.x, p.y, p.w, p.h), (0, 100, 50, 100, 75));
    }

    #[test]
    fn the_margin_is_added_but_never_past_the_picture() {
        let pyr = Pyramid::new(pattern(1000, 800));
        let m = blur(20).margin(1.0);
        assert!(m > 0);
        let p = plan_within(
            &pyr,
            view(1.0, -100.0, -50.0),
            (400, 300),
            blur(20),
            MAX_PIXELS,
        );
        assert_eq!(
            (p.x, p.y, p.w, p.h),
            (100 - m, 50 - m, 400 + 2 * m, 300 + 2 * m)
        );
        // 贴着图边：那一侧没有可带的了
        let p = plan_within(&pyr, view(1.0, 0.0, 0.0), (400, 300), blur(20), MAX_PIXELS);
        assert_eq!((p.x, p.y, p.w, p.h), (0, 0, 400 + m, 300 + m));
        let p = plan_within(
            &pyr,
            view(1.0, -600.0, -500.0),
            (400, 300),
            blur(20),
            MAX_PIXELS,
        );
        assert_eq!((p.x + p.w, p.y + p.h), (1000, 800));
    }

    #[test]
    fn a_picture_smaller_than_the_window_is_taken_whole() {
        let pyr = Pyramid::new(pattern(100, 80));
        let p = plan_within(
            &pyr,
            view(1.0, 150.0, 110.0),
            (400, 300),
            invert(),
            MAX_PIXELS,
        );
        assert_eq!((p.level, p.x, p.y, p.w, p.h), (0, 0, 0, 100, 80));
    }

    #[test]
    fn zoomed_out_the_plan_uses_the_level_that_draw_would() {
        let pyr = Pyramid::new(pattern(1000, 800));
        // 50%：画面上 400×300 对应原图 800×600，取第 1 级就是 400×300，正好一屏
        let p = plan_within(
            &pyr,
            view(0.5, -50.0, -50.0),
            (400, 300),
            invert(),
            MAX_PIXELS,
        );
        assert_eq!((p.level, p.x, p.y, p.w, p.h), (1, 50, 50, 400, 300));
        // 26%：第 1 级（0.26·2 = 0.52）
        let p = plan_within(&pyr, view(0.26, 0.0, 0.0), (400, 300), invert(), MAX_PIXELS);
        assert_eq!(p.level, 1);
        // 12%：第 3 级
        let p = plan_within(&pyr, view(0.12, 0.0, 0.0), (400, 300), invert(), MAX_PIXELS);
        assert_eq!(p.level, 3);
    }

    #[test]
    fn a_block_that_is_too_big_falls_back_to_a_smaller_level() {
        let pyr = Pyramid::new(pattern(1000, 800));
        let v = view(0.5, 0.0, 0.0);
        let fits = plan_within(&pyr, v, (400, 300), invert(), 400 * 300);
        assert_eq!((fits.level, fits.w, fits.h), (1, 400, 300));
        let smaller = plan_within(&pyr, v, (400, 300), invert(), 400 * 300 - 1);
        assert_eq!(smaller.level, 2);
        assert!(smaller.w * smaller.h <= 400 * 300 / 4 + 400);
        // 小到最后一级还是超了：就用最后一级，不是出错
        let last = plan_within(&pyr, v, (400, 300), invert(), 1);
        assert_eq!(last.level, pyr.levels() - 1);
    }

    #[test]
    fn mosaic_blocks_line_up_with_the_whole_picture_grid() {
        let pyr = Pyramid::new(pattern(1000, 800));
        let mosaic = Fx::Pixelate { block: 10 };
        let p = plan_within(
            &pyr,
            view(1.0, -103.0, -52.0),
            (400, 300),
            mosaic,
            MAX_PIXELS,
        );
        assert_eq!((p.x, p.y), (100, 50));
        assert_eq!((p.w % 10, p.h % 10), (0, 0));
        assert!(p.x + p.w >= 503 && p.y + p.h >= 352);
        // 缩小到第 1 级：方块变成 5 像素
        let p = plan_within(
            &pyr,
            view(0.5, -51.0, -26.0),
            (400, 300),
            mosaic,
            MAX_PIXELS,
        );
        assert_eq!(p.level, 1);
        assert_eq!((p.x % 5, p.y % 5), (0, 0));
        // 到了图边就停在图边，哪怕不是格子的整数倍
        let p = plan_within(
            &pyr,
            view(1.0, -600.0, -500.0),
            (400, 300),
            mosaic,
            MAX_PIXELS,
        );
        assert_eq!((p.x + p.w, p.y + p.h), (1000, 800));
    }

    #[test]
    fn plans_stay_inside_the_level_and_cover_what_shows() {
        let pyr = Pyramid::new(pattern(777, 531));
        let effects = [invert(), blur(35), Fx::Pixelate { block: 9 }, Fx::Emboss];
        for fx in effects {
            for zoom in [0.03, 0.1, 0.26, 0.5, 0.77, 1.0, 1.7, 5.0, 32.0] {
                for (fx_off, fy_off) in [(0.0, 0.0), (0.3, 0.8), (1.0, 1.0), (0.5, 0.0)] {
                    let win = (320usize, 240usize);
                    // 图比窗口大的轴随便挪到某个合法位置，小的轴居中
                    let axis = |len: f64, win: f64, f: f64| {
                        let size = len * zoom;
                        if size <= win {
                            (win - size) / 2.0
                        } else {
                            (win - size) * f
                        }
                    };
                    let v = view(zoom, axis(777.0, 320.0, fx_off), axis(531.0, 240.0, fy_off));
                    let p = plan_within(&pyr, v, win, fx, 200_000);
                    let lvl = pyr.level(p.level);
                    let tag = format!("{fx:?} 缩放 {zoom} 偏移 {fx_off},{fy_off} → {p:?}");
                    assert!(p.w >= 1 && p.h >= 1, "{tag}");
                    assert!(p.x + p.w <= lvl.w && p.y + p.h <= lvl.h, "{tag}");
                    // 覆盖露出的部分（按一级一个像素对应 2^level 个原图像素算，容许一个像素的取整）
                    let k = (1u64 << p.level) as f64;
                    let (vx0, vx1) = ((-v.ox / zoom).max(0.0), ((320.0 - v.ox) / zoom).min(777.0));
                    let (vy0, vy1) = ((-v.oy / zoom).max(0.0), ((240.0 - v.oy) / zoom).min(531.0));
                    assert!(p.x as f64 * k <= vx0 + 1e-9, "{tag}");
                    assert!(p.y as f64 * k <= vy0 + 1e-9, "{tag}");
                    assert!(
                        ((p.x + p.w) as f64 * k + k >= vx1) && ((p.y + p.h) as f64 * k + k >= vy1),
                        "{tag}"
                    );
                }
            }
        }
    }

    // ---------- 算出预览块 ----------

    /// 把画面画出来：原图直接画，或画预览块。
    fn screen_of(
        pic: &Arc<Picture>,
        preview: Option<(&Pyramid, Placement)>,
        v: View,
        win: (usize, usize),
    ) -> Vec<u32> {
        let mut buf = vec![0xFF1B_1B1Bu32; win.0 * win.1];
        match preview {
            Some((proxy, place)) => draw(&mut buf, win.0, win.1, proxy, place, Quality::Good),
            None => {
                let place = Placement {
                    ox: v.ox,
                    oy: v.oy,
                    zoom: v.zoom,
                };
                draw(
                    &mut buf,
                    win.0,
                    win.1,
                    &pic.frames[0].pyr,
                    place,
                    Quality::Good,
                );
            }
        }
        buf
    }

    #[test]
    fn at_100_percent_the_preview_is_the_filtered_picture_pixel_for_pixel() {
        let pic = picture_of(vec![pattern(300, 200)]);
        let win = (160usize, 120usize);
        let v = view(1.0, -40.0, -30.0);
        let mut preview = Preview::default();
        let before = screen_of(&pic, None, v, win);
        for fx in [
            invert(),
            blur(30),
            Fx::Sharpen {
                amount: 150,
                radius: 12,
                threshold: 2,
            },
            Fx::Emboss,
            Fx::Adjust(Adjust {
                brightness: 20,
                ..Adjust::NEUTRAL
            }),
        ] {
            let after = screen_of(&pic, preview.render(&pic, 0, v, win, fx), v, win);
            // 整幅图上算、再取出画面上露出的这一块
            let whole = fx.apply(pic.frames[0].pyr.base(), 1.0);
            let whole_pic = picture_of(vec![whole]);
            let want = screen_of(&whole_pic, None, v, win);
            assert!(after == want, "{fx:?}");
            assert!(after != before, "{fx:?} 应当改变画面");
        }
    }

    #[test]
    fn placement_puts_the_block_where_the_picture_would_be_drawn() {
        let pic = picture_of(vec![pattern(300, 200)]);
        let mut preview = Preview::default();
        let v = view(2.0, -100.0, -60.0);
        let (_, place) = preview.render(&pic, 0, v, (200, 150), invert()).unwrap();
        // 原图第 50 列在屏幕 x = -100 + 2·50 = 0；块从这里开始
        assert_eq!((place.ox, place.oy, place.zoom), (0.0, 0.0, 2.0));
        // 缩小到第 1 级：块一个像素是原图两个像素
        let v = view(0.5, 0.0, 0.0);
        let (proxy, place) = preview.render(&pic, 0, v, (100, 75), invert()).unwrap();
        assert_eq!(place.zoom, 1.0);
        assert_eq!((proxy.base().w, proxy.base().h), (100, 75));
    }

    #[test]
    fn unchanged_conditions_reuse_the_block_and_any_change_recomputes_it() {
        let pic = picture_of(vec![pattern(120, 90), pattern(120, 90)]);
        let win = (80usize, 60usize);
        let v = view(1.0, 0.0, 0.0);
        let mut preview = Preview::default();
        // 算好的块的像素缓冲的地址：重算会换新缓冲（旧的这时还没放掉），所以地址相同就是没重算
        let id = |p: &mut Preview, pic: &Arc<Picture>, frame, v, fx| -> usize {
            p.render(pic, frame, v, win, fx)
                .unwrap()
                .0
                .base()
                .px
                .as_ptr() as usize
        };
        let first = id(&mut preview, &pic, 0, v, invert());
        assert_eq!(
            first,
            id(&mut preview, &pic, 0, v, invert()),
            "条件相同：不重算"
        );
        // 滑块动了
        assert_ne!(
            first,
            id(&mut preview, &pic, 0, v, blur(10)),
            "滤镜变了：重算"
        );
        assert!(preview
            .cached
            .as_ref()
            .is_some_and(|c| c.effect == Effect::Fx(blur(10))));
        let before = preview.cached.as_ref().map(|c| c.plan);
        // 平移之后取框不同
        id(&mut preview, &pic, 0, view(1.0, -10.0, 0.0), blur(10));
        assert_ne!(before, preview.cached.as_ref().map(|c| c.plan));
        // 换了一帧
        id(&mut preview, &pic, 1, view(1.0, -10.0, 0.0), blur(10));
        assert_eq!(preview.cached.as_ref().map(|c| c.frame), Some(1));
        // 换了图（哪怕内容一样）
        let other = picture_of(vec![pattern(120, 90)]);
        id(&mut preview, &other, 0, view(1.0, -10.0, 0.0), blur(10));
        assert!(preview
            .cached
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.pic, &other)));
        // 清掉之后不再占着图
        preview.clear();
        assert!(preview.cached.is_none());
        assert_eq!(Arc::strong_count(&other), 1);
    }

    #[test]
    fn an_out_of_range_frame_is_clamped_to_the_last_one() {
        let pic = picture_of(vec![pattern(40, 30), pattern(40, 30)]);
        let mut preview = Preview::default();
        let ok = preview.render(&pic, 7, view(1.0, 0.0, 0.0), (40, 30), invert());
        assert!(ok.is_some());
        assert_eq!(preview.cached.as_ref().map(|c| c.frame), Some(1));
    }

    #[test]
    fn transparency_survives_so_the_checkerboard_still_shows_through() {
        let rgba: Vec<u8> = (0..60 * 40)
            .flat_map(|i| [(i % 251) as u8, 90, 200, if i % 3 == 0 { 0 } else { 255 }])
            .collect();
        let pic = picture_of(vec![Bitmap::from_rgba8(60, 40, &rgba)]);
        let mut preview = Preview::default();
        let (proxy, _) = preview
            .render(&pic, 0, view(1.0, 0.0, 0.0), (60, 40), blur(15))
            .unwrap();
        // 模糊把透明与不透明的像素混在一起：不再全是 255，也不会因此被当成不透明图
        assert!(!proxy.base().opaque);
        assert!(proxy.base().px.iter().any(|&p| p >> 24 < 255));
    }

    // ---------- 只看一个通道 ----------

    fn plane(plane: Plane, tinted: bool) -> Effect {
        Effect::Plane { plane, tinted }
    }

    #[test]
    fn a_channel_block_has_no_margin_and_no_grid() {
        let pyr = Pyramid::new(pattern(1000, 800));
        let p = plan_within(
            &pyr,
            view(1.0, -100.0, -50.0),
            (400, 300),
            plane(Plane::Red, false),
            MAX_PLANE_PIXELS,
        );
        assert_eq!(
            p,
            Plan {
                level: 0,
                x: 100,
                y: 50,
                w: 400,
                h: 300
            }
        );
    }

    #[test]
    fn a_channel_is_taken_at_full_resolution_where_a_filter_would_already_step_down() {
        // 3.6 MP 的一屏：滤镜超过 3 MP 的上限，退到第 1 级；通道放得下，仍取原图
        let pyr = Pyramid::new(pattern(2400, 1500));
        let v = view(1.0, 0.0, 0.0);
        let win = (2400, 1500);
        assert_eq!(plan(&pyr, v, win, invert().into()).level, 1);
        assert_eq!(plan(&pyr, v, win, plane(Plane::Blue, false)).level, 0);
    }

    #[test]
    fn at_100_percent_a_channel_is_the_plane_of_the_picture_pixel_for_pixel() {
        let rgba: Vec<u8> = (0..300 * 200)
            .flat_map(|i| {
                let i = i as u32;
                [
                    (i % 251) as u8,
                    (i / 7 % 256) as u8,
                    (i / 300 % 256) as u8,
                    if i.is_multiple_of(5) { 120 } else { 255 },
                ]
            })
            .collect();
        let pic = picture_of(vec![Bitmap::from_rgba8(300, 200, &rgba)]);
        let win = (160usize, 120usize);
        let v = view(1.0, -40.0, -30.0);
        let mut preview = Preview::default();
        for which in Plane::ALL {
            for tinted in [false, true] {
                let effect = plane(which, tinted);
                let after = screen_of(&pic, preview.render(&pic, 0, v, win, effect), v, win);
                let whole = pic.frames[0].pyr.base().plane(which, tinted);
                let want = screen_of(&picture_of(vec![whole]), None, v, win);
                assert!(after == want, "{which:?} 本色 {tinted}");
            }
        }
    }

    #[test]
    fn a_channel_view_is_opaque_even_over_a_transparent_picture() {
        let rgba: Vec<u8> = (0..60 * 40)
            .flat_map(|i| [(i % 251) as u8, 90, 200, if i % 3 == 0 { 0 } else { 255 }])
            .collect();
        let pic = picture_of(vec![Bitmap::from_rgba8(60, 40, &rgba)]);
        let mut preview = Preview::default();
        for which in Plane::ALL {
            let (proxy, _) = preview
                .render(&pic, 0, view(1.0, 0.0, 0.0), (60, 40), plane(which, false))
                .unwrap();
            assert!(proxy.base().opaque, "{which:?}");
        }
    }

    #[test]
    fn switching_the_channel_or_its_colouring_recomputes_the_block() {
        let pic = picture_of(vec![pattern(120, 90)]);
        let win = (80usize, 60usize);
        let v = view(1.0, 0.0, 0.0);
        let mut preview = Preview::default();
        // 只拿前后两次比：重算会换新缓冲（旧的这时还没放掉），所以地址相同就是没重算
        let mut at = |effect: Effect| -> usize {
            preview
                .render(&pic, 0, v, win, effect)
                .unwrap()
                .0
                .base()
                .px
                .as_ptr() as usize
        };
        let red = at(plane(Plane::Red, false));
        assert_eq!(red, at(plane(Plane::Red, false)), "没变：不重算");
        let green = at(plane(Plane::Green, false));
        assert_ne!(red, green, "换了通道：重算");
        let tinted = at(plane(Plane::Green, true));
        assert_ne!(green, tinted, "换了画法：重算");
        let filter = at(Effect::Fx(invert()));
        assert_ne!(tinted, filter, "从通道换成滤镜：重算");
    }
}
