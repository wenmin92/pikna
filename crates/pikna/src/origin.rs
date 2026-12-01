//! 一张图能不能无损地存回 JPEG：它来自哪个 JPEG 文件，只经过了哪些旋转、翻转。
//!
//! 打开 JPEG 时记下来源（文件、当时的样子、EXIF 方向）；之后每做一步纯旋转、翻转就合进去，
//! 缩放、裁剪、滤镜会改动像素值，来源随之作废。真保存时回头读原文件，
//! 在 DCT 系数上把这些变换重做一遍（见 [`crate::lossless`]），不经过像素，也就没有第二次压缩损失。

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use crate::cache::{stamp_of, Stamp};
use crate::i18n::tr;
use crate::lossless::{self, Orient, Output};
use crate::source::Source;

/// 磁盘上那个文件现在的样子。同一次打开得来的所有图（撤销历史里的每一步）共用一份：
/// 存回原位之后更新一次（见 [`Origin::saved_over`]），改了名也只告诉它一声
/// （见 [`Origin::moved`]），大家就都还认得它。
#[derive(Debug)]
struct FileState(Mutex<Current>);

#[derive(Clone, Debug)]
struct Current {
    /// 文件现在在哪里；用户在程序里给它改了名，这里就跟着换。
    source: Source,
    /// 文件的样子；和磁盘上现在的对不上，就是被别人动过了，手里记的变换不再适用。
    stamp: Stamp,
    /// 磁盘上的文件相当于把刚打开时的文件做了这个变换（刚打开时是“不变”）。
    base: Orient,
}

impl FileState {
    fn get(&self) -> Current {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 在锁里改：读、改、写不会被别的线程插进来。
    fn update(&self, change: impl FnOnce(&mut Current)) {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

#[derive(Clone, Debug)]
pub struct Origin {
    file: Arc<FileState>,
    /// 从刚打开时文件里的系数走到画面上这张图，一共要做的变换（包含 EXIF 方向）。
    transform: Orient,
}

impl Origin {
    /// 刚打开的 JPEG：画面是按 `exif_orientation` 摆正之后的样子。取不到文件的样子（`stamp` 为 `None`）
    /// 就没法事后核对原文件还是不是那个，宁可不记。
    pub fn new(source: &Source, stamp: Stamp, exif_orientation: u8) -> Option<Origin> {
        stamp?;
        Some(Origin {
            file: Arc::new(FileState(Mutex::new(Current {
                source: source.clone(),
                stamp,
                base: Orient::NONE,
            }))),
            transform: Orient::from_exif(exif_orientation),
        })
    }

    /// 在画面上又做了一步旋转或翻转之后的来源。
    pub fn then(&self, step: Orient) -> Origin {
        Origin {
            transform: self.transform.then(step),
            ..self.clone()
        }
    }

    /// 回头读原文件，把变换在系数上重做一遍，得到可以直接存盘的 JPEG。
    /// `shown` 是画面上现在的尺寸，拿来对账：对不上就是哪里弄错了，宁可报错也不存一张错的图。
    pub fn render(&self, shown: (usize, usize)) -> Result<Output, String> {
        let now = self.file.get();
        if stamp_of(&now.source) != now.stamp {
            return Err(tr("原文件已被改动或移走").into());
        }
        // 文件若被这张图自己存回过原位，磁盘上的已经不是打开时的样子：先退回去，再做该做的
        let orient = now.base.inverse().then(self.transform);
        let data = now.source.read()?;
        let out = lossless::transform(&data, orient).map_err(|e| e.to_string())?;
        if (out.full_width, out.full_height) != shown {
            return Err(tr("原文件与画面对不上").into());
        }
        Ok(out)
    }

    /// 画面上这张图的像素就是磁盘上那个文件原样的像素：没转过、没翻过（EXIF 方向也是“不变”），
    /// 文件也没有被别人动过。
    pub fn is_unchanged(&self) -> bool {
        let now = self.file.get();
        self.transform == Orient::NONE
            && now.base == Orient::NONE
            && stamp_of(&now.source) == now.stamp
    }

    /// 这张图刚被存成了 JPEG 文件 `target`。要是它正是来源那个文件（存回了原位），
    /// 记下磁盘上的新样子，之后接着旋转、翻转再存仍然是无损的，撤销历史里的各步也一样。
    pub fn saved_over(&self, target: &Path) {
        self.file.update(|now| {
            if !now.source.is_file(target) {
                return;
            }
            let stamp = stamp_of(&now.source);
            if stamp.is_none() {
                return;
            }
            // 新文件就是画面上这张图（`transform` 是相对刚打开时的文件说的，所以直接取它，不必叠加）
            now.stamp = stamp;
            now.base = self.transform;
        });
    }

    /// 文件 `from` 被改成了 `to`：来源要是正指着 `from`，以后就到新的地方去找它（指着别的文件的不动）。
    /// 改名不动文件的内容，修改时间与长度照旧，手里记的样子和变换都继续有效；
    /// 撤销历史里的每一步共用同一份，告诉其中一张就够了。
    pub fn moved(&self, from: &Source, to: &Source) {
        self.file.update(|now| {
            if now.source == *from {
                now.source = to.clone();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    use pikna_raster::{Bitmap, Extent, Fill, Filter};

    use super::*;
    use crate::archive::testkit::{build, Item, Options};
    use crate::codec;
    use crate::edit::EditOp;
    use crate::picture::Picture;

    /// 48×32、4:2:0：宽高都是 16 的整倍数，怎么转都不必切边。
    const ALIGNED: &[u8] = include_bytes!("../tests/lossless/b420-48x32.jpg");
    /// 61×45、4:2:0：转起来要切边。
    const ODD: &[u8] = include_bytes!("../tests/lossless/b420-61x45.jpg");
    /// 同样大小，带 EXIF 方向 6（要顺时针转 90° 才是正的）。
    const SIDEWAYS: &[u8] = include_bytes!("../tests/lossless/exif6-61x45.jpg");

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikna-origin-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 把 `bytes` 存成 `dir` 下的文件并像程序那样打开它。
    fn open(dir: &Path, name: &str, bytes: &[u8]) -> (Source, Picture) {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        let src = Source::file(&path);
        let pic = Picture::load(&src).expect("能打开");
        (src, pic)
    }

    fn shown(pic: &Picture) -> (usize, usize) {
        (pic.w as usize, pic.h as usize)
    }

    fn pixels(data: &[u8]) -> Bitmap {
        let d = codec::load_bytes(data, "x.jpg").expect("写出来的 JPEG 能解");
        d.frames.into_iter().next().unwrap().bmp
    }

    fn origin_of(pic: &Picture) -> &Origin {
        pic.origin.as_ref().expect("该有来源")
    }

    /// 两张图每个通道的（最大差，平均差）。
    fn difference(a: &Bitmap, b: &Bitmap) -> (u32, f64) {
        assert_eq!((a.w, a.h), (b.w, b.h), "尺寸不同");
        let diffs = a.px.iter().zip(&b.px).flat_map(|(x, y)| {
            [0, 8, 16].map(|shift| ((x >> shift) & 255).abs_diff((y >> shift) & 255))
        });
        let (mut max, mut sum) = (0, 0u64);
        for d in diffs {
            max = max.max(d);
            sum += u64::from(d);
        }
        (max, sum as f64 / (a.px.len() * 3) as f64)
    }

    /// 在系数上转出来的图，和在像素上转出来的图只差解码时取整、色度上采样的那一点点。
    /// 真有错的话（方向、翻转弄反）差的是几十上百。
    fn assert_same_look(saved: &[u8], shown: &Picture) {
        let (max, mean) = difference(&pixels(saved), shown.frames[0].pyr.base());
        assert!(max <= 8 && mean <= 0.5, "最大差 {max}，平均差 {mean:.3}");
    }

    #[test]
    fn a_jpeg_remembers_its_file_and_an_untouched_picture_saves_to_the_same_pixels() {
        let dir = temp("plain");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        let out = origin_of(&pic).render(shown(&pic)).unwrap();
        assert_eq!((out.width, out.height), (48, 32));
        assert_eq!((out.full_width, out.full_height), (48, 32), "一点没切");
        // 重新写过的文件，解出来和原文件一个像素都不差
        assert_eq!(pixels(&out.data).px, pic.frames[0].pyr.base().px);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_an_exif_orientation_is_saved_upright() {
        let dir = temp("upright");
        let (_, pic) = open(&dir, "side.jpg", SIDEWAYS);
        // 文件里存的是 61×45，画面上已经转正成 45×61
        assert_eq!(shown(&pic), (45, 61));
        let out = origin_of(&pic).render(shown(&pic)).unwrap();
        assert_eq!((out.full_width, out.full_height), (45, 61));
        // 存出来的文件本身就是正的（不再靠方向标签），宽边不满一块的地方切掉了
        let saved = pixels(&out.data);
        assert_eq!((saved.w, saved.h), (out.width, out.height));
        assert_eq!((saved.w, saved.h), (32, 61));
        // 顺时针转 90° 之后，原图最下面不满一块的 13 行转到了画面最左边，被切掉的就是它；
        // 剩下的部分和画面上对应的那一块一致（方向弄反的话差的是几十上百）。
        // 切口那一列色度上采样本来就不同（画面上它的旁边还有被切掉的像素），不比。
        let skip = 2;
        let kept = pic.frames[0]
            .pyr
            .base()
            .cropped(45 - saved.w + skip, 0, saved.w - skip, saved.h)
            .unwrap();
        let inside = saved.cropped(skip, 0, saved.w - skip, saved.h).unwrap();
        let (max, mean) = difference(&inside, &kept);
        assert!(max <= 8 && mean <= 0.5, "最大差 {max}，平均差 {mean:.3}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_picture_with_the_files_own_pixels_counts_as_unchanged() {
        let dir = temp("unchanged");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        assert!(origin_of(&pic).is_unchanged());

        // 转过、翻过：画面不再是文件里的像素；转回去又是了
        let turned = EditOp::RotateRight.apply_to(&pic);
        assert!(!origin_of(&turned).is_unchanged());
        let back = EditOp::RotateLeft.apply_to(&turned);
        assert!(origin_of(&back).is_unchanged());

        // EXIF 方向不是“不变”的文件：画面是转正之后的样子，与文件里的像素不是一回事
        let (_, side) = open(&dir, "side.jpg", SIDEWAYS);
        assert!(!origin_of(&side).is_unchanged());

        // 文件被别人改了（这里是换了内容）：画面与磁盘对不上
        fs::write(dir.join("a.jpg"), ODD).unwrap();
        assert!(!origin_of(&pic).is_unchanged());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotations_and_flips_pile_up_into_one_transform() {
        let dir = temp("compose");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        let turned = EditOp::RotateRight.apply_to(&pic);
        let both = EditOp::FlipH.apply_to(&turned);
        assert_eq!(shown(&both), (32, 48));
        let out = origin_of(&both).render(shown(&both)).unwrap();
        // 和一次做完这两步是一样的，字节都一样
        let direct = lossless::transform(ALIGNED, Orient::ROTATE_CW.then(Orient::FLIP_H)).unwrap();
        assert_eq!(out.data, direct.data);
        // 画面上的样子与存出来的一致（整块对齐，一点不丢）
        assert_same_look(&out.data, &both);

        // 转过去再转回来：什么也没变
        let back = EditOp::RotateLeft.apply_to(&turned);
        let out = origin_of(&back).render(shown(&back)).unwrap();
        assert_eq!(
            out.data,
            lossless::transform(ALIGNED, Orient::NONE).unwrap().data
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotating_by_a_whole_number_of_quarter_turns_keeps_the_lossless_chain() {
        let dir = temp("angle");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        let spin = |centi, extent| {
            EditOp::Rotate {
                centi,
                extent,
                fill: Fill::WHITE,
                filter: Filter::Lanczos,
            }
            .apply_to(&pic)
        };
        let saved = |turned: &Picture| origin_of(turned).render(shown(turned)).unwrap();

        // 顺时针 90° 且画布随之放大：与“向右旋转”是一回事，存出来的字节都一样
        let right = spin(9000, Extent::Expand);
        assert_eq!(shown(&right), (32, 48));
        let out = saved(&right);
        let direct = lossless::transform(ALIGNED, Orient::ROTATE_CW).unwrap();
        assert_eq!(out.data, direct.data);
        assert_same_look(&out.data, &right);

        // 逆时针：-90° 与 270° 都是它
        let left = lossless::transform(ALIGNED, Orient::ROTATE_CCW).unwrap();
        for centi in [-9000, 27_000] {
            let turned = spin(centi, Extent::Expand);
            assert_eq!(saved(&turned).data, left.data, "{centi}");
            assert_same_look(&left.data, &turned);
        }

        // 转 180°，画布取哪一种都不变
        let upside_down = lossless::transform(ALIGNED, Orient::from_exif(3)).unwrap();
        for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
            let turned = spin(18_000, extent);
            assert_eq!(shown(&turned), (48, 32), "{extent:?}");
            assert_eq!(saved(&turned).data, upside_down.data, "{extent:?}");
            assert_same_look(&upside_down.data, &turned);
        }

        // 整圈：画面就是文件里的像素
        assert!(origin_of(&spin(36_000, Extent::Crop)).is_unchanged());

        // 接着再翻、再转，仍然叠在同一条无损的链上
        let more = EditOp::FlipH.apply_to(&right);
        let direct = lossless::transform(ALIGNED, Orient::ROTATE_CW.then(Orient::FLIP_H)).unwrap();
        assert_eq!(saved(&more).data, direct.data);

        // 斜着转，或者画布不换的转 90°（截掉一块）：像素变了，来源作废
        for (centi, extent) in [
            (4500, Extent::Expand),
            (9000, Extent::Keep),
            (9000, Extent::Crop),
            (-27_000, Extent::Keep),
        ] {
            assert!(spin(centi, extent).origin.is_none(), "{centi} {extent:?}");
        }
        // 原图的来源不受影响
        assert!(pic.origin.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_that_changes_pixel_values_ends_the_lossless_chain_for_good() {
        let dir = temp("chain");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        let cropped = EditOp::Crop {
            x: 0,
            y: 0,
            w: 16,
            h: 16,
        }
        .apply_to(&pic);
        assert!(cropped.origin.is_none());
        // 之后再怎么转也接不回去了
        assert!(EditOp::RotateLeft.apply_to(&cropped).origin.is_none());
        // 原图的来源不受影响
        assert!(pic.origin.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_trimmed_edge_is_reported_and_the_picture_is_still_checked_against_the_screen() {
        let dir = temp("trim");
        let (_, pic) = open(&dir, "odd.jpg", ODD);
        let turned = EditOp::FlipH.apply_to(&pic);
        let out = origin_of(&turned).render(shown(&turned)).unwrap();
        // 61 不是 16 的倍数，左右翻转要把右边不满一块的切掉
        assert_eq!((out.full_width, out.full_height), (61, 45));
        assert_eq!((out.width, out.height), (48, 45));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_was_touched_or_removed_since_opening_is_refused() {
        let dir = temp("stale");
        let (src, pic) = open(&dir, "a.jpg", ALIGNED);
        let origin = origin_of(&pic);
        assert!(origin.render(shown(&pic)).is_ok());

        // 内容换了（长度不同，修改时间也会变）
        let path = src.container().unwrap().to_path_buf();
        std::thread::sleep(Duration::from_millis(30));
        fs::write(&path, ODD).unwrap();
        let why = origin.render(shown(&pic)).unwrap_err();
        assert!(why.contains("改动"), "{why}");

        fs::remove_file(&path).unwrap();
        let why = origin.render(shown(&pic)).unwrap_err();
        assert!(why.contains("改动或移走"), "{why}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_file_is_found_again_by_every_picture_of_the_same_opening() {
        let dir = temp("renamed");
        let (src, pic) = open(&dir, "a.jpg", ALIGNED);
        let turned = EditOp::RotateRight.apply_to(&pic);
        let (old, new) = (
            src.container().unwrap().to_path_buf(),
            dir.join("renamed.jpg"),
        );

        // 改了名而没有告诉来源：找不到文件，什么也存不了
        fs::rename(&old, &new).unwrap();
        assert!(origin_of(&turned).render(shown(&turned)).is_err());

        // 指着别的文件的来源不跟着动：改的不是它的文件
        let elsewhere = Source::file(dir.join("elsewhere.jpg"));
        origin_of(&pic).moved(&elsewhere, &Source::file(dir.join("wrong.jpg")));
        assert!(origin_of(&turned).render(shown(&turned)).is_err());

        // 告诉其中一张就够了：撤销历史里的各步共用同一份，都认得新名字
        origin_of(&pic).moved(&src, &Source::file(&new));
        assert!(origin_of(&pic).is_unchanged());
        let out = origin_of(&turned).render(shown(&turned)).unwrap();
        assert_eq!(
            out.data,
            lossless::transform(ALIGNED, Orient::ROTATE_CW)
                .unwrap()
                .data
        );

        // 之后存回新名字的文件，来源接着认得磁盘上的新样子
        let saved = dir.join("renamed.jpg");
        fs::write(&saved, &out.data).unwrap();
        origin_of(&turned).saved_over(&saved);
        assert!(origin_of(&turned).render(shown(&turned)).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_size_that_does_not_match_the_file_is_refused() {
        let dir = temp("mismatch");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        let why = origin_of(&pic).render((49, 32)).unwrap_err();
        assert!(why.contains("对不上"), "{why}");
        // 横竖弄反也算
        assert!(origin_of(&pic).render((32, 48)).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn other_formats_and_system_decoded_files_have_no_origin() {
        let dir = temp("others");
        let png = crate::encode::encode_picture(
            &crate::picture::blank(8, 8),
            0,
            crate::encode::Format::Png,
            &crate::encode::Options::default(),
        )
        .unwrap()
        .bytes;
        let (_, pic) = open(&dir, "a.png", &png);
        assert!(pic.origin.is_none());
        // 不是 JPEG 的数据放在 .jpg 里：照实际内容认，来源也不记
        let (_, pic) = open(&dir, "really-png.jpg", &png);
        assert!(pic.origin.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_jpeg_inside_an_archive_can_be_saved_losslessly_too() {
        let dir = temp("archive");
        let zip = dir.join("photos.zip");
        fs::write(
            &zip,
            build(
                &[Item::deflated("shots/a.jpg", ALIGNED)],
                &Options::default(),
            ),
        )
        .unwrap();
        let src = Source::Entry {
            archive: zip,
            name: "shots/a.jpg".into(),
        };
        let pic = Picture::load(&src).expect("能打开");
        let turned = EditOp::RotateLeft.apply_to(&pic);
        let out = origin_of(&turned).render(shown(&turned)).unwrap();
        assert_eq!(
            out.data,
            lossless::transform(ALIGNED, Orient::ROTATE_CCW)
                .unwrap()
                .data
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_readable_file_there_is_nothing_to_remember() {
        assert!(Origin::new(&Source::file("nowhere/x.jpg"), None, 1).is_none());
    }

    /// 像真保存那样：把 `pic` 无损地写回来源文件，并告诉它。
    fn save_over_the_source(pic: &Picture, path: &Path) -> Vec<u8> {
        let origin = origin_of(pic);
        let out = origin.render(shown(pic)).expect("存得出来");
        // 隔开一点时间：文件系统的修改时间精度有限，别让“存过”看起来像“没动过”
        std::thread::sleep(Duration::from_millis(30));
        fs::write(path, &out.data).unwrap();
        origin.saved_over(path);
        out.data
    }

    #[test]
    fn after_saving_over_the_source_more_lossless_saves_still_work() {
        let dir = temp("over");
        let (src, original) = open(&dir, "a.jpg", ALIGNED);
        let path = src.container().unwrap().to_path_buf();
        let turned = EditOp::RotateRight.apply_to(&original);
        let saved = save_over_the_source(&turned, &path);

        // 接着再翻转、再存：是在“转过的文件”上做的，结果仍然是原图做了这两步
        let flipped = EditOp::FlipH.apply_to(&turned);
        let out = origin_of(&flipped).render(shown(&flipped)).unwrap();
        assert_eq!(
            out.data,
            lossless::transform(&saved, Orient::FLIP_H).unwrap().data
        );
        assert_eq!(
            parse_coefficients(&out.data),
            parse_coefficients(
                &lossless::transform(ALIGNED, Orient::ROTATE_CW.then(Orient::FLIP_H))
                    .unwrap()
                    .data
            ),
            "系数和从原图一次做完两步的一模一样"
        );

        // 撤销历史里更早的那一步（还没转）也还认得：退回去再存
        let undone = origin_of(&original).render(shown(&original)).unwrap();
        assert_eq!(
            parse_coefficients(&undone.data),
            parse_coefficients(&lossless::transform(ALIGNED, Orient::NONE).unwrap().data)
        );
        // 再存一次、再转一次，也一样
        let saved = save_over_the_source(&flipped, &path);
        let again = EditOp::RotateLeft.apply_to(&flipped);
        let out = origin_of(&again).render(shown(&again)).unwrap();
        assert_eq!(
            out.data,
            lossless::transform(&saved, Orient::ROTATE_CCW)
                .unwrap()
                .data
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 比较两个 JPEG 文件的画面要比系数，不能比字节（表头可能不同）。
    fn parse_coefficients(data: &[u8]) -> (usize, usize, Vec<Vec<i16>>) {
        let j = lossless::read_coefficients(data).expect("读得出");
        (
            j.width,
            j.height,
            j.planes.into_iter().map(|p| p.coefs).collect(),
        )
    }

    #[test]
    fn without_telling_it_a_file_written_behind_its_back_is_refused() {
        let dir = temp("behind");
        let (src, original) = open(&dir, "a.jpg", ALIGNED);
        let path = src.container().unwrap().to_path_buf();
        let turned = EditOp::RotateRight.apply_to(&original);
        let out = origin_of(&turned).render(shown(&turned)).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        fs::write(&path, &out.data).unwrap();
        // 没有 saved_over：文件变了，旧的记录不再适用
        let why = origin_of(&turned).render(shown(&turned)).unwrap_err();
        assert!(why.contains("改动"), "{why}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_somewhere_else_changes_nothing() {
        let dir = temp("elsewhere");
        let (_, pic) = open(&dir, "a.jpg", ALIGNED);
        let other = dir.join("copy.jpg");
        let turned = EditOp::RotateRight.apply_to(&pic);
        let out = origin_of(&turned).render(shown(&turned)).unwrap();
        fs::write(&other, &out.data).unwrap();
        origin_of(&turned).saved_over(&other);
        // 原文件没动，记录照旧能用
        assert!(origin_of(&turned).render(shown(&turned)).is_ok());
        assert!(origin_of(&pic).render(shown(&pic)).is_ok());
        // 路径不存在也不 panic
        origin_of(&pic).saved_over(&dir.join("missing.jpg"));
        let _ = fs::remove_dir_all(&dir);
    }
}
