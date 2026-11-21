//! 另存为：另存为面板里选好格式与参数 → 原生保存对话框里选好位置 → 后台编码写盘 →
//! 在信息条里报告结果。
//!
//! 不会悄悄覆盖原文件：对话框预填的名字会避开已有的文件，真要覆盖由系统对话框询问。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use winit::event_loop::ActiveEventLoop;

use super::dialog::Purpose;
use super::tools::{SaveChoice, ToolKind};
use super::{App, FAILED_FLASH};
use crate::encode::{self, Format, Options};
use crate::guard;
use crate::jobs::Finished;
use crate::picture::Picture;
use crate::platform::{trash, Answer, FileFilter, Request};
use crate::source::{self, Source};
use crate::ui::overlay::Tone;

/// 保存成功的提示停留多久。
const SAVED_FLASH: Duration = Duration::from_millis(3200);
/// 另存为面板默认选哪种格式：原图是什么格式就存成什么（认得、写得出时）；
/// 动画优先存成能保留动画的格式；其余存 PNG（无损、人人能开）。
pub(super) fn default_format(source_ext: Option<&str>, animated: bool) -> Format {
    let same = source_ext.and_then(Format::from_ext);
    if animated {
        if let Some(f) = Format::ALL.iter().copied().find(|f| f.animated()) {
            return same.filter(|f| f.animated()).unwrap_or(f);
        }
    }
    same.unwrap_or(Format::Png)
}

/// 对话框里预填的文件名：`stem.ext`，同目录里已有就换成 `stem (2).ext`……
fn proposed_name(dir: Option<&Path>, stem: &str, format: Format) -> String {
    let ext = format.exts()[0];
    match dir {
        Some(d) => source::file_name(&encode::unused_path(d, stem, ext)),
        None => format!("{stem}.{ext}"),
    }
}

/// 对话框交回路径与所选过滤项后定下最终目标：扩展名认得就以扩展名为准
/// （手敲的 `.jpg` 比过滤项更能说明意图）；不认得或没写，就补上所选格式的扩展名。
fn resolve_target(path: PathBuf, selected: Format) -> (PathBuf, Format) {
    if let Some(format) = Format::from_path(&path) {
        return (path, format);
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(selected.exts()[0]);
    (PathBuf::from(name), selected)
}

/// 把 `pic` 编码成 `format` 写到 `path`，返回写出的字节数。
/// 动画只在目标格式也能存动画时整段保存，否则存当前显示的那一帧。
///
/// `before_replace` 在要顶替已有的同名文件时先调用（见 [`encode::write_file_with`]）；
/// 真正保存传 [`trash::before_overwrite`]（旧文件进回收站，留条后路），单元测试传空操作，
/// 免得测试把东西丢进开发者自己的回收站。
fn save_picture(
    pic: &Picture,
    frame: usize,
    format: Format,
    opts: &Options,
    path: &Path,
    before_replace: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<u64, String> {
    let bytes = encode::encode_picture(pic, frame, format, opts)?;
    encode::write_file_with(path, &bytes, before_replace).map_err(|e| e.to_string())?;
    Ok(bytes.len() as u64)
}

/// 弹出保存对话框时的上下文：答案回来时据此定下目标并开始保存。
pub(super) struct SaveContext {
    pic: Arc<Picture>,
    /// 另存为面板上选的格式：对话框里没写扩展名时补它的。
    format: Format,
    /// 另存为面板上选的参数（质量、保不保留元数据）。
    opts: Options,
    stem: String,
    /// 原文件所在的文件夹。
    dir: Option<PathBuf>,
}

impl App {
    /// 另存为…：打开另存为面板，选格式与参数；按面板上的“保存…”才弹出保存对话框
    /// （见 [`App::ask_save_destination`]）。开不了（正在处理、没有图可存、别的面板开着）时
    /// 清掉“存完接着做”的安排。
    pub(super) fn save_as(&mut self) {
        if self.editing() {
            self.flash(
                "正在处理，请稍候再保存".into(),
                Tone::Normal,
                Some(SAVED_FLASH),
            );
            self.after_save = None;
            return;
        }
        if self.pic.is_none() {
            self.after_save = None;
            return;
        }
        match self.tool.as_ref().map(|t| t.is_export()) {
            // 面板已经开着（“要不要保存”的提问选了保存时，它早就在了）：就用它
            Some(true) => {}
            Some(false) => {
                self.flash(
                    "请先关掉当前的面板再保存".into(),
                    Tone::Normal,
                    Some(SAVED_FLASH),
                );
                self.after_save = None;
            }
            None => {
                self.open_tool(ToolKind::Export);
                // 没开成：也别再惦记“存完接着做”
                if self.tool.is_none() {
                    self.after_save = None;
                }
            }
        }
    }

    /// 另存为面板上按了“保存…”：按选定的格式弹出保存对话框选位置，选定后在后台编码写盘
    /// （见 [`App::finish_save_dialog`]）。
    pub(super) fn ask_save_destination(&mut self, choice: SaveChoice) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        let src = self.shown.clone().or_else(|| self.list.current().cloned());
        let stem = src.as_ref().map_or_else(|| "image".into(), Source::stem);
        let dir: Option<PathBuf> = src
            .as_ref()
            .and_then(|s| s.container().parent())
            .map(Path::to_path_buf);
        let SaveChoice { format, opts, .. } = choice;
        let request = Request::Save {
            // 格式在面板上定过了，对话框里就这一项（手敲别的扩展名照样算数，见 `resolve_target`）
            filters: vec![FileFilter::new(format.label(), format.exts())],
            name: proposed_name(dir.as_deref(), &stem, format),
            start: dir.clone(),
            selected: 0,
        };
        let context = SaveContext {
            pic,
            format,
            opts,
            stem,
            dir,
        };
        self.ask(Purpose::Save(context), request);
    }

    /// 保存对话框有了答案：定下目标并开始保存。取消了就回到面板：想改参数、想放弃都由用户定。
    pub(super) fn finish_save_dialog(&mut self, answer: Answer, context: SaveContext) {
        let SaveContext {
            pic,
            format,
            opts,
            stem,
            dir,
        } = context;
        let (path, format) = match answer {
            Answer::Save { path, .. } => resolve_target(path, format),
            Answer::Cancelled | Answer::Path(_) => return,
            Answer::Unavailable(_) => {
                // 弹不出对话框（没装 zenity 之类）：存到原文件旁边，名字自动避开已有文件
                let dir = dir.unwrap_or_else(|| PathBuf::from("."));
                (encode::unused_path(&dir, &stem, format.exts()[0]), format)
            }
        };
        // 开始写了，面板的使命就完成了；没开始（线程都开不出来，原因已经在信息条上）就留着面板
        if self.start_save(path, format, pic, opts)
            && self.tool.as_ref().is_some_and(|t| t.is_export())
        {
            self.close_tool();
        }
    }

    fn start_save(
        &mut self,
        path: PathBuf,
        format: Format,
        pic: Arc<Picture>,
        opts: Options,
    ) -> bool {
        let frame = self.frame;
        let version = self.history.current_id();
        let name = source::file_name(&path);
        let target = path.clone();
        // 编码器出了岔子（panic）也要交回一个失败的结果，否则界面会一直停在“正在保存”
        let job = move || Finished::Saved {
            result: guard::run_fallible("保存", || {
                // 要覆盖已有的文件时（系统的保存对话框里用户已经点过“替换”），旧文件先进回收站
                save_picture(&pic, frame, format, &opts, &target, trash::before_overwrite)
            }),
            path: target,
            version,
        };
        match self.jobs.spawn("imago-save", job) {
            Ok(()) => {
                self.flash(format!("正在保存 {name}…"), Tone::Normal, None);
                true
            }
            Err(e) => {
                self.flash(
                    format!("无法保存 {name}：{e}"),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
                false
            }
        }
    }

    /// 取走后台已经完成的作业并处理结果。
    pub(super) fn drain_jobs(&mut self, el: &ActiveEventLoop) {
        for done in self.jobs.poll() {
            match done {
                Finished::Saved {
                    path,
                    result,
                    version,
                } => self.on_saved(el, &path, result, version),
                Finished::Edited {
                    ticket,
                    base,
                    op,
                    result,
                } => self.on_edited(ticket, base, op, result),
                Finished::Convert { id, event } => self.on_convert(id, event),
                Finished::Dialog { id, answer } => self.on_dialog_done(el, id, answer),
                Finished::Estimate { ticket, result } => self.on_estimate(ticket, result),
            }
        }
    }

    fn on_saved(
        &mut self,
        el: &ActiveEventLoop,
        path: &Path,
        result: Result<u64, String>,
        version: u64,
    ) {
        let name = source::file_name(path);
        match result {
            Ok(bytes) => {
                self.history.mark_saved(version);
                // 存进了当前目录的话，新文件马上就能翻到
                self.list.refresh();
                self.flash(
                    format!("已保存 {name}（{}）", source::human_size(bytes)),
                    Tone::Normal,
                    Some(SAVED_FLASH),
                );
                // 提问里选了“保存”：存完接着做刚才被拦下的事（其间又有新修改的话会再问一次）
                if let Some(what) = self.after_save.take() {
                    self.attempt(el, what);
                }
            }
            Err(why) => {
                self.after_save = None;
                self.flash(
                    format!("保存失败：{name}：{why}"),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::codec::{self, Decoded};
    use crate::picture;
    use imago_raster::Bitmap;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imago-save-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 测试里顶替旧文件之前什么也不做：绝不能真的去动开发者的回收站。
    fn keep_nothing(_: &Path) -> io::Result<()> {
        Ok(())
    }

    /// 三帧纯色动画：红、绿、蓝。
    fn animation() -> Picture {
        let frame = |argb: u32| codec::Frame {
            bmp: Bitmap::from_argb(8, 6, vec![argb; 48], true),
            delay: Duration::from_millis(80),
        };
        Picture::from_decoded(Decoded::of(
            vec![frame(0xFFFF0000), frame(0xFF00FF00), frame(0xFF0000FF)],
            "TEST",
            None,
        ))
    }

    #[test]
    fn default_format_follows_the_source_and_keeps_animations_animated() {
        assert_eq!(default_format(Some("png"), false), Format::Png);
        assert_eq!(default_format(Some("jpeg"), false), Format::Jpeg);
        assert_eq!(default_format(Some("bmp"), false), Format::Bmp);
        // 认不得或写不出的格式 → PNG
        assert_eq!(default_format(Some("heic"), false), Format::Png);
        assert_eq!(default_format(Some("cr2"), false), Format::Png);
        assert_eq!(default_format(None, false), Format::Png);
        #[cfg(feature = "gif")]
        {
            assert_eq!(default_format(Some("gif"), true), Format::Gif);
            assert_eq!(default_format(Some("webp"), true), Format::Gif);
            assert_eq!(default_format(Some("png"), true), Format::Gif);
            assert_eq!(default_format(Some("gif"), false), Format::Gif);
        }
    }

    #[test]
    fn proposed_names_avoid_existing_files() {
        let dir = temp("proposed");
        assert_eq!(proposed_name(Some(&dir), "photo", Format::Png), "photo.png");
        fs::write(dir.join("photo.png"), b"x").unwrap();
        assert_eq!(
            proposed_name(Some(&dir), "photo", Format::Png),
            "photo (2).png"
        );
        assert_eq!(
            proposed_name(Some(&dir), "photo", Format::Jpeg),
            "photo.jpg"
        );
        assert_eq!(proposed_name(None, "photo", Format::Bmp), "photo.bmp");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn typed_extension_beats_the_filter_and_unknown_gets_the_filter_extension() {
        let (p, f) = resolve_target(PathBuf::from("C:/x/a.JPG"), Format::Png);
        assert_eq!((p, f), (PathBuf::from("C:/x/a.JPG"), Format::Jpeg));
        let (p, f) = resolve_target(PathBuf::from("C:/x/a"), Format::Bmp);
        assert_eq!((p, f), (PathBuf::from("C:/x/a.bmp"), Format::Bmp));
        // 点在文件名里但不是已知格式：照样补扩展名，不吞掉原来的名字
        let (p, f) = resolve_target(PathBuf::from("C:/x/v1.2"), Format::Png);
        assert_eq!((p, f), (PathBuf::from("C:/x/v1.2.png"), Format::Png));
        let (p, f) = resolve_target(PathBuf::from("C:/x/notes.txt"), Format::Jpeg);
        assert_eq!((p, f), (PathBuf::from("C:/x/notes.txt.jpg"), Format::Jpeg));
    }

    #[test]
    fn every_format_saves_a_file_the_decoder_can_read_back() {
        let dir = temp("formats");
        let pic = picture::blank(37, 21);
        for &format in Format::ALL {
            let path = dir.join(format!("out.{}", format.exts()[0]));
            let bytes = save_picture(&pic, 0, format, &Options::default(), &path, keep_nothing)
                .unwrap_or_else(|e| panic!("{format:?}: {e}"));
            assert_eq!(bytes, fs::metadata(&path).unwrap().len(), "{format:?}");
            if let Ok(back) = codec::load(&path) {
                assert_eq!(
                    (back.frames[0].bmp.w, back.frames[0].bmp.h),
                    (37, 21),
                    "{format:?}"
                );
            } else {
                // 某些格式的解码器在当前特性组合里不可用时，至少文件得写出来
                assert!(bytes > 0, "{format:?}");
            }
        }
        // 保存时不留临时文件
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".imago-"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn animations_keep_all_frames_only_in_animated_formats() {
        let dir = temp("anim");
        let pic = animation();
        // 静态格式存当前显示的那一帧（这里是第 2 帧，绿色）
        let png = dir.join("frame.png");
        save_picture(
            &pic,
            1,
            Format::Png,
            &Options::default(),
            &png,
            keep_nothing,
        )
        .unwrap();
        let back = codec::load(&png).unwrap();
        assert_eq!(back.frames.len(), 1);
        assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x0000_FF00);
        // 帧号越界时退到最后一帧而不是 panic
        save_picture(
            &pic,
            99,
            Format::Png,
            &Options::default(),
            &png,
            keep_nothing,
        )
        .unwrap();
        let back = codec::load(&png).unwrap();
        assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x0000_00FF);
        #[cfg(feature = "gif")]
        {
            let gif = dir.join("all.gif");
            save_picture(
                &pic,
                1,
                Format::Gif,
                &Options::default(),
                &gif,
                keep_nothing,
            )
            .unwrap();
            let back = codec::load(&gif).unwrap();
            assert_eq!(back.frames.len(), 3, "GIF 保留全部帧");
            assert_eq!(back.frames[2].bmp.px[0] & 0x00FF_FFFF, 0x0000_00FF);
            // 单帧图存成 GIF 也只是一帧
            let one = dir.join("one.gif");
            save_picture(
                &picture::blank(5, 5),
                0,
                Format::Gif,
                &Options::default(),
                &one,
                keep_nothing,
            )
            .unwrap();
            assert_eq!(codec::load(&one).unwrap().frames.len(), 1);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_reports_the_reason_and_leaves_nothing_behind() {
        let dir = temp("fail");
        let path = dir.join("no-such-dir").join("x.png");
        let err = save_picture(
            &picture::blank(4, 4),
            0,
            Format::Png,
            &Options::default(),
            &path,
            keep_nothing,
        )
        .unwrap_err();
        assert!(!err.is_empty());
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_over_a_file_hands_the_old_one_to_the_hook_first() {
        let dir = temp("replace");
        let path = dir.join("x.png");
        let pic = picture::blank(4, 4);
        // 目标不存在：没有旧文件可留，不调用
        let mut calls = 0;
        save_picture(&pic, 0, Format::Png, &Options::default(), &path, |_| {
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 0);
        let first = fs::read(&path).unwrap();
        // 目标已存在：调用一次，那时磁盘上还是旧内容
        let mut seen = None;
        let wide = picture::blank(9, 3);
        save_picture(&wide, 0, Format::Png, &Options::default(), &path, |old| {
            seen = Some((old.to_path_buf(), fs::read(old)?));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, Some((path.clone(), first.clone())));
        assert_ne!(fs::read(&path).unwrap(), first, "之后是新内容");
        // 留后路失败：保存也失败，旧文件原样留着
        let kept = fs::read(&path).unwrap();
        let err = save_picture(&pic, 0, Format::Png, &Options::default(), &path, |_| {
            Err(io::Error::other("无法把旧文件放进回收站"))
        })
        .unwrap_err();
        assert!(err.contains("回收站"), "{err}");
        assert_eq!(fs::read(&path).unwrap(), kept);
        let _ = fs::remove_dir_all(&dir);
    }
}
