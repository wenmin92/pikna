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
use super::tools::{remembered_save_choice, SaveChoice, ToolKind};
use super::{App, FAILED_FLASH};
use crate::config::ExportPrefs;
use crate::encode::{self, Encoded, Format, Options, Written};
use crate::folder::FileList;
use crate::guard;
use crate::i18n::{tr, tr_fmt};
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

/// 把 `pic` 编码成 `format` 写到 `path`，返回写出了什么。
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
) -> Result<Written, String> {
    let Encoded { bytes, cut, .. } = encode::encode_picture(pic, frame, format, opts)?;
    encode::write_file_with(path, &bytes, before_replace).map_err(|e| e.to_string())?;
    // 只有装得下注释的格式才有；明说了要写的与这张图原来带的不同，才算改过
    let commented = format.keeps_comment()
        && opts
            .comment
            .as_deref()
            .is_some_and(|text| text != pic.meta.comment.as_deref().unwrap_or(""));
    Ok(Written {
        bytes: bytes.len() as u64,
        trimmed: cut.is_some(),
        commented,
    })
}

/// [`save_picture`]，再加一件事：JPEG 被存回了它自己的位置时，让这张图（连同撤销历史里的各步）
/// 继续认得磁盘上的新文件，接着旋转、翻转再存才仍然是无损的（见 [`crate::origin::Origin::saved_over`]）。
fn save_tracked(
    pic: &Picture,
    frame: usize,
    format: Format,
    opts: &Options,
    path: &Path,
    before_replace: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<Written, String> {
    let written = save_picture(pic, frame, format, opts, path, before_replace)?;
    if let (Format::Jpeg, Some(origin)) = (format, &pic.origin) {
        origin.saved_over(path);
    }
    Ok(written)
}

/// 刚存好的那一版（`version`）正是眼前这张粘贴来的图：它还显示着（没被别的图顶掉——
/// 要换的图一开始粘贴列表就先换了，所以显示的与列表里的对不上）、存的期间也没再改过
/// （`current` 是眼下的内容编号）。别的图的“另存为”是复制一份，不改它自己的名字。
fn pasted_was_saved(
    shown: Option<&Source>,
    listed: Option<&Source>,
    current: u64,
    version: u64,
) -> bool {
    matches!(shown, Some(Source::Pasted(_))) && shown == listed && current == version
}

/// 覆盖保存要写的文件：眼前这张图对应的普通文件，而且文件列表也还停在它身上。
/// 翻页的载入还没完成时眼前是旧图、列表已经指向新文件，那时不能把旧图写进新文件。
fn over_target<'a>(shown: Option<&'a Source>, listed: Option<&Source>) -> Option<&'a Path> {
    match shown {
        Some(Source::File(path)) if shown == listed => Some(path),
        _ => None,
    }
}

/// 覆盖保存存成什么格式：认原文件的扩展名。写回去不能悄悄丢东西——格式写不出的、
/// 动画写进存不下动画的格式只剩一帧、多页文档只存得下眼前这一页，都拒绝并说明原因，
/// 请用“另存为”自己选。
fn over_format(pic: &Picture, path: &Path) -> Result<Format, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let Some(format) = Format::from_ext(ext) else {
        return Err(if ext.is_empty() {
            tr("没有扩展名的文件认不出格式，请用“另存为”").into()
        } else {
            tr_fmt!(
                "这种格式（.{ext}）只能看、写不回去，请用“另存为”换个格式",
                ext = ext
            )
        });
    };
    if pic.paged {
        return Err(tr("多页文档写回去只剩眼前这一页，会丢掉别的页，请用“另存为”").into());
    }
    if pic.animated() && !format.animated() {
        return Err(tr("这个格式存不下动画，写回去只剩一帧，请用“另存为”").into());
    }
    Ok(format)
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
                tr("正在处理，请稍候再保存").into(),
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
                    tr("请先关掉当前的面板再保存").into(),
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

    /// 覆盖保存：不问位置、不开面板，把改过的图直接写回原文件。格式认原文件的扩展名，
    /// 质量等选项照另存为面板上次的（见 [`remembered_save_choice`]），只有 EXIF 与色彩配置
    /// 一律带着——覆盖的是这张图本身，不能因为上次导出瘦身版时取消了勾选就把它们丢了。
    /// 原文件先进回收站，留条后路（见 [`trash::before_overwrite_safely`]）；
    /// 编码成功了才动旧文件，编码失败时原文件原样不动。
    ///
    /// 存不了的情形（见 [`over_format`]）不悄悄变通，说明原因，请用“另存为”。
    pub(super) fn save_over(&mut self) {
        if self.editing() {
            self.flash(
                tr("正在处理，请稍候再保存").into(),
                Tone::Normal,
                Some(SAVED_FLASH),
            );
            return;
        }
        let Some(pic) = self.pic.clone() else {
            return;
        };
        let Some(path) =
            over_target(self.shown.as_ref(), self.list.current()).map(Path::to_path_buf)
        else {
            self.flash(
                tr("正在载入别的图，请稍候再保存").into(),
                Tone::Normal,
                Some(SAVED_FLASH),
            );
            return;
        };
        let format = match over_format(&pic, &path) {
            Ok(format) => format,
            Err(why) => {
                self.flash(why, Tone::Normal, Some(FAILED_FLASH));
                return;
            }
        };
        let prefs = ExportPrefs {
            keep_metadata: true,
            ..self.settings.state.export.clone()
        };
        let choice = remembered_save_choice(pic.clone(), self.frame, format, &prefs);
        // 没有保存对话框，用户没点过“替换”：旧文件放不进回收站（又没人答应永久删除）就不覆盖
        let owner = self.owner_handle();
        self.start_save(path, choice.format, pic, choice.opts, move |old| {
            trash::before_overwrite_safely(old, owner)
        });
    }

    /// 另存为面板上按了“保存…”：按选定的格式弹出保存对话框选位置，选定后在后台编码写盘
    /// （见 [`App::finish_save_dialog`]）。
    pub(super) fn ask_save_destination(&mut self, choice: SaveChoice) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        // 文档的第 2 页起默认叫“文档名-页码”，免得一页一页另存时互相覆盖
        let src = self.shown_page();
        let stem = src.as_ref().map_or_else(|| "image".into(), Source::stem);
        let dir: Option<PathBuf> = src
            .as_ref()
            .and_then(|s| s.container().and_then(Path::parent))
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
        // 要覆盖已有的文件时（系统的保存对话框里用户已经点过“替换”），旧文件先进回收站
        if self.start_save(path, format, pic, opts, trash::before_overwrite)
            && self.tool.as_ref().is_some_and(|t| t.is_export())
        {
            self.close_tool();
        }
    }

    /// 在后台把 `pic` 编码成 `format` 写到 `path`。`before_replace` 在顶替已有的文件之前调用
    /// （见 [`save_picture`]）。线程都开不出来时返回 `false`，原因已经在信息条上。
    fn start_save(
        &mut self,
        path: PathBuf,
        format: Format,
        pic: Arc<Picture>,
        opts: Options,
        before_replace: impl FnOnce(&Path) -> io::Result<()> + Send + 'static,
    ) -> bool {
        let frame = self.frame;
        let version = self.history.current_id();
        let name = source::file_name(&path);
        let target = path.clone();
        // 编码器出了岔子（panic）也要交回一个失败的结果，否则界面会一直停在“正在保存”
        let job = move || Finished::Saved {
            result: guard::run_fallible(tr("保存"), || {
                save_tracked(&pic, frame, format, &opts, &target, before_replace)
            }),
            path: target,
            version,
        };
        match self.jobs.spawn("pikna-save", job) {
            Ok(()) => {
                self.flash(tr_fmt!("正在保存 {name}…", name = name), Tone::Normal, None);
                true
            }
            Err(e) => {
                self.flash(
                    tr_fmt!("无法保存 {name}：{e}", name = name, e = e),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
                false
            }
        }
    }

    /// 眼前这张图正是刚存好的 `path`，而且之后没有再动过它、也没有翻到别处去。
    fn is_showing_saved_file(&self, path: &Path) -> bool {
        let shown = self.shown.as_ref();
        shown.is_some_and(|s| s.is_file(path))
            && shown == self.list.current()
            && !self.history.dirty()
    }

    /// 粘贴来的图存成了文件 `path`：眼前这张图从此就是这个文件——标题、翻页用的文件夹、改名与
    /// 在文件管理器中显示都认它。画面、撤销历史与视图原样不动（存下的就是眼前的样子），
    /// 和改名一个路数（见 [`App::rename_current_to`]）。
    fn adopt_saved_file(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let list = FileList::from_file(&path, self.settings.state.sort);
        // 粘贴来的那一份再没有人会要了，别占着缓存
        if let Some(pasted) = self.shown.take() {
            self.cache.remove(&pasted);
        }
        self.shown = list.current().cloned();
        self.list = list;
        if let Some(win) = &self.window {
            win.set_title(&self.title());
        }
        // 换了文件夹，前后相邻的是哪几张也跟着换了
        self.preload();
        self.scan_dates(false);
        self.request_redraw();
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
                Finished::Copied(result) => self.on_copied(result),
                Finished::Pasted { ticket, result } => self.on_pasted(el, ticket, result),
                Finished::Printed(result) => self.on_printed(result),
                Finished::Properties(result) => self.on_properties(result),
                Finished::Pinned(result) => self.on_pinned(result),
                Finished::Wallpaper(result) => self.on_wallpaper(result),
                Finished::Frames(result) => self.on_frames_exported(result),
                Finished::Stats { id, stats } => self.on_stats(id, stats),
                Finished::SourceSize { id, bytes } => self.on_source_size(id, bytes),
                Finished::Tile { ticket, result } => self.on_tile(ticket, result),
                Finished::Ocr { ticket, result } => self.on_ocr(ticket, result),
                Finished::Reference {
                    ticket,
                    name,
                    result,
                } => self.on_reference(ticket, name, result),
                Finished::DatesProgress {
                    ticket,
                    done,
                    total,
                } => self.on_dates_progress(ticket, done, total),
                Finished::Dates { ticket } => self.on_dates(ticket),
            }
        }
    }

    fn on_saved(
        &mut self,
        el: &ActiveEventLoop,
        path: &Path,
        result: Result<Written, String>,
        version: u64,
    ) {
        let name = source::file_name(path);
        match result {
            Ok(written) => {
                self.history.mark_saved(version);
                // 存进了当前目录的话，新文件马上就能翻到
                self.refresh_list();
                self.flash(
                    tr_fmt!(
                        "已保存 {name}（{written}）",
                        written = source::human_size(written.bytes),
                        name = name
                    ),
                    Tone::Normal,
                    Some(SAVED_FLASH),
                );
                // 提问里选了“保存”：存完接着做刚才被拦下的事（其间又有新修改的话会再问一次）
                if let Some(what) = self.after_save.take() {
                    self.attempt(el, what);
                } else if pasted_was_saved(
                    self.shown.as_ref(),
                    self.list.current(),
                    self.history.current_id(),
                    version,
                ) {
                    // 粘贴来的图没有文件，这一存它就有了
                    self.adopt_saved_file(path);
                } else if (written.trimmed || written.commented) && self.is_showing_saved_file(path)
                {
                    // 存回的正是眼前这张，而它与文件已经不一样了：无损保存切掉了边缘（画面上多出来的
                    // 那一圈不在文件里），或者注释改了（信息面板与下次另存为面板填的还是旧的）。
                    // 重新打开存下的文件，所见即所存，之后接着改也还能无损地存
                    self.show_current();
                }
            }
            Err(why) => {
                self.after_save = None;
                self.flash(
                    tr_fmt!("保存失败：{name}：{why}", name = name, why = why),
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
    use crate::edit::EditOp;
    use crate::lossless;
    use crate::picture;
    use crate::source::Pasted;
    use pikna_raster::Bitmap;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikna-save-{tag}-{}", std::process::id()));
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
    fn a_pasted_picture_takes_the_saved_file_as_its_own_only_while_it_is_still_the_one_shown() {
        let pasted = Source::Pasted(Pasted::new(vec![1], "png"));
        let newer = Source::Pasted(Pasted::new(vec![1], "png"));
        let file = Source::file("a.png");
        assert!(pasted_was_saved(Some(&pasted), Some(&pasted), 7, 7));
        // 存的期间又改过：眼前的已经不是存下的那一版，它仍是没存的粘贴图
        assert!(!pasted_was_saved(Some(&pasted), Some(&pasted), 8, 7));
        // 存的期间粘贴了新的一张：列表已经换了，显示的还是旧的
        assert!(!pasted_was_saved(Some(&pasted), Some(&newer), 7, 7));
        // 普通文件的“另存为”是复制一份，不改它自己的名字
        assert!(!pasted_was_saved(Some(&file), Some(&file), 7, 7));
        assert!(!pasted_was_saved(None, None, 7, 7));
    }

    #[test]
    fn saving_over_only_writes_the_file_that_is_both_shown_and_listed() {
        let a = Source::file("a.png");
        let b = Source::file("b.png");
        let pasted = Source::Pasted(Pasted::new(vec![1], "png"));
        assert_eq!(over_target(Some(&a), Some(&a)), Some(Path::new("a.png")));
        // 翻页的载入还没完成：眼前是 a，列表已经指向 b——写进 b 就是把旧图盖在新文件上
        assert_eq!(over_target(Some(&a), Some(&b)), None);
        assert_eq!(over_target(Some(&a), None), None);
        // 粘贴来的图、压缩包里的图、什么也没显示：没有“原文件”可写
        assert_eq!(over_target(Some(&pasted), Some(&pasted)), None);
        assert_eq!(over_target(None, None), None);
    }

    #[test]
    fn saving_over_keeps_the_files_own_format_and_refuses_what_would_lose_content() {
        let still = picture::blank(8, 6);
        assert_eq!(over_format(&still, Path::new("a.png")), Ok(Format::Png));
        assert_eq!(over_format(&still, Path::new("a.JPG")), Ok(Format::Jpeg));
        assert_eq!(over_format(&still, Path::new("a.jfif")), Ok(Format::Jpeg));
        assert_eq!(over_format(&still, Path::new("a.bmp")), Ok(Format::Bmp));
        // 写不出的格式：说清是哪种，不偷偷换成别的格式
        let heic = over_format(&still, Path::new("a.heic")).unwrap_err();
        assert!(heic.contains(".heic") && heic.contains("另存为"), "{heic}");
        let bare = over_format(&still, Path::new("README")).unwrap_err();
        assert!(bare.contains("扩展名"), "{bare}");
        // 动画写进存不下动画的格式只剩一帧：拒绝
        let movie = animation();
        let flat = over_format(&movie, Path::new("a.png")).unwrap_err();
        assert!(flat.contains("动画") && flat.contains("另存为"), "{flat}");
        #[cfg(feature = "gif")]
        assert_eq!(over_format(&movie, Path::new("a.gif")), Ok(Format::Gif));
        // 多页文档只存得下眼前这一页：拒绝，哪怕格式本身写得出
        let mut book = animation();
        book.paged = true;
        let pages = over_format(&book, Path::new("a.png")).unwrap_err();
        assert!(
            pages.contains("多页") && pages.contains("另存为"),
            "{pages}"
        );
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
            let written = save_picture(&pic, 0, format, &Options::default(), &path, keep_nothing)
                .unwrap_or_else(|e| panic!("{format:?}: {e}"));
            let bytes = written.bytes;
            assert!(!written.trimmed, "{format:?}: 不是无损保存，不会切边");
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
            .filter(|e| e.file_name().to_string_lossy().starts_with(".pikna-"))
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

    fn lossless() -> Options {
        Options {
            lossless: true,
            ..Options::default()
        }
    }

    /// 48×32 的 4:2:0 JPEG，怎么转都不必切边。
    const PHOTO: &[u8] = include_bytes!("../../tests/lossless/b420-48x32.jpg");

    #[test]
    fn a_lossless_save_writes_the_rotated_file_without_recompressing() {
        let dir = temp("lossless");
        let path = dir.join("photo.jpg");
        fs::write(&path, PHOTO).unwrap();
        let pic = Picture::load(&Source::file(&path)).unwrap();
        let turned = EditOp::RotateRight.apply_to(&pic);

        let copy = dir.join("turned.jpg");
        let written =
            save_tracked(&turned, 0, Format::Jpeg, &lossless(), &copy, keep_nothing).unwrap();
        assert_eq!(written.bytes, fs::metadata(&copy).unwrap().len());
        assert!(!written.trimmed, "48×32 整块对齐，一点不切");
        // 画面是转过来的（32×48），内容就是原文件在系数上转了一遍
        let back = codec::load(&copy).unwrap();
        assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (32, 48));
        let direct = crate::lossless::transform(PHOTO, crate::lossless::Orient::ROTATE_CW).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), direct.data);
        // 存到别处：原文件没动
        assert_eq!(fs::read(&path).unwrap(), PHOTO);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lossless_save_leaves_the_comment_alone_unless_told_to_change_it() {
        let dir = temp("comment");
        let path = dir.join("photo.jpg");
        // 原文件里有一条注释
        fs::write(&path, lossless::with_comment(PHOTO, "原来的注释").unwrap()).unwrap();
        let pic = Picture::load(&Source::file(&path)).unwrap();
        assert_eq!(pic.meta.comment.as_deref(), Some("原来的注释"));
        let turned = EditOp::RotateRight.apply_to(&pic);
        let comments_in = |file: &Path| -> Vec<String> {
            let bytes = fs::read(file).unwrap();
            lossless::comments(&bytes)
                .into_iter()
                .map(|c| String::from_utf8_lossy(c).into_owned())
                .collect()
        };
        let save = |name: &str, comment: Option<&str>| {
            let to = dir.join(name);
            let opts = Options {
                comment: comment.map(str::to_string),
                ..lossless()
            };
            let written = save_tracked(&turned, 0, Format::Jpeg, &opts, &to, keep_nothing).unwrap();
            (to, written.commented)
        };

        // 没明说：原文件里的注释原样留着
        let (kept, commented) = save("kept.jpg", None);
        assert_eq!(comments_in(&kept), ["原来的注释"]);
        assert!(!commented, "注释没动");
        // 明说了：只换注释段，画面不重新压缩
        let (changed, commented) = save("changed.jpg", Some("拍于海边"));
        assert_eq!(comments_in(&changed), ["拍于海边"]);
        assert!(commented, "换了一条");
        let put_back = lossless::with_comment(&fs::read(&changed).unwrap(), "原来的注释");
        assert_eq!(put_back.unwrap(), fs::read(&kept).unwrap());
        // 明说的与原来的一样：没有变化，不必当成改过
        let (_, commented) = save("same.jpg", Some("原来的注释"));
        assert!(!commented);
        // 空串：不要注释
        let (cleared, commented) = save("cleared.jpg", Some(""));
        assert!(comments_in(&cleared).is_empty());
        assert!(commented, "删掉也是改");
        // 存出来的文件读回来，注释就是这一条
        let back = codec::load(&changed).unwrap();
        assert_eq!(back.meta.comment.as_deref(), Some("拍于海边"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn png_and_gif_comments_are_written_and_reported_like_jpeg_ones() {
        let dir = temp("comment-others");
        let pic = picture::blank(6, 4);
        let says = |text: &str| Options {
            comment: Some(text.to_string()),
            ..Options::default()
        };
        let formats = [
            Format::Png,
            Format::Jpeg,
            #[cfg(feature = "gif")]
            Format::Gif,
        ];
        for format in formats {
            let ext = format.exts()[0];
            // 加一条：写进去了，也算改过
            let noted = dir.join(format!("noted.{ext}"));
            let written =
                save_picture(&pic, 0, format, &says("拍于海边"), &noted, keep_nothing).unwrap();
            assert!(written.commented, "{format:?}: 加了一条");
            let reopened = Picture::load(&Source::file(&noted)).unwrap();
            assert_eq!(
                reopened.meta.comment.as_deref(),
                Some("拍于海边"),
                "{format:?}"
            );
            // 与它原来带的一样：没有变化
            let same = dir.join(format!("same.{ext}"));
            let written =
                save_picture(&reopened, 0, format, &says("拍于海边"), &same, keep_nothing).unwrap();
            assert!(!written.commented, "{format:?}: 一字未改");
            // 明说不要：删了也是改
            let cleared = dir.join(format!("cleared.{ext}"));
            let written =
                save_picture(&reopened, 0, format, &says(""), &cleared, keep_nothing).unwrap();
            assert!(written.commented, "{format:?}: 删掉也是改");
            assert_eq!(
                codec::load(&cleared).unwrap().meta.comment,
                None,
                "{format:?}"
            );
        }
        // BMP 装不下注释：说了也没写，不算改过
        let bmp = dir.join("noted.bmp");
        let written =
            save_picture(&pic, 0, Format::Bmp, &says("用不上"), &bmp, keep_nothing).unwrap();
        assert!(!written.commented);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotating_and_saving_over_the_original_can_be_repeated_losslessly() {
        let dir = temp("repeat");
        let path = dir.join("photo.jpg");
        fs::write(&path, PHOTO).unwrap();
        let pic = Picture::load(&Source::file(&path)).unwrap();

        // 转一下，覆盖原文件
        let turned = EditOp::RotateRight.apply_to(&pic);
        save_tracked(&turned, 0, Format::Jpeg, &lossless(), &path, keep_nothing).unwrap();
        let once = fs::read(&path).unwrap();
        assert_ne!(once, PHOTO);
        // 再转一下，再覆盖：仍然能无损存，而且是在第一次存下的文件上接着做
        std::thread::sleep(Duration::from_millis(30));
        let again = EditOp::RotateRight.apply_to(&turned);
        save_tracked(&again, 0, Format::Jpeg, &lossless(), &path, keep_nothing).unwrap();
        let twice = fs::read(&path).unwrap();
        let expected = crate::lossless::transform(&once, crate::lossless::Orient::ROTATE_CW);
        assert_eq!(twice, expected.unwrap().data);
        let back = codec::load(&path).unwrap();
        assert_eq!(
            (back.frames[0].bmp.w, back.frames[0].bmp.h),
            (48, 32),
            "转了两次"
        );
        // 没有留下临时文件
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".pikna-"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lossy_save_over_the_original_does_not_spoil_later_lossless_saves() {
        let dir = temp("mixed");
        let path = dir.join("photo.jpg");
        fs::write(&path, PHOTO).unwrap();
        let pic = Picture::load(&Source::file(&path)).unwrap();
        let turned = EditOp::RotateLeft.apply_to(&pic);
        // 用户取消了“无损保存”：重新压缩着覆盖原文件
        save_tracked(
            &turned,
            0,
            Format::Jpeg,
            &Options::default(),
            &path,
            keep_nothing,
        )
        .unwrap();
        // 之后再转、再存：对新文件仍是无损的（新文件已经是转过的了，所以只差这一步）
        std::thread::sleep(Duration::from_millis(30));
        let flipped = EditOp::FlipH.apply_to(&turned);
        save_tracked(&flipped, 0, Format::Jpeg, &lossless(), &path, keep_nothing).unwrap();
        let back = codec::load(&path).unwrap();
        assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (32, 48));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lossless_save_that_has_to_cut_the_edge_says_so() {
        let dir = temp("trimmed");
        let path = dir.join("odd.jpg");
        // 61×45、4:2:0：水平翻转要舍去不满一个 MCU 的 13 列
        fs::write(&path, include_bytes!("../../tests/lossless/b420-61x45.jpg")).unwrap();
        let pic = Picture::load(&Source::file(&path)).unwrap();
        let flipped = EditOp::FlipH.apply_to(&pic);
        let copy = dir.join("flipped.jpg");
        let written =
            save_tracked(&flipped, 0, Format::Jpeg, &lossless(), &copy, keep_nothing).unwrap();
        assert!(written.trimmed);
        let back = codec::load(&copy).unwrap();
        assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (48, 45));
        // 不要求无损时同样的画面照常存全：一列不少，也不算切过
        let full = dir.join("full.jpg");
        let written = save_tracked(
            &flipped,
            0,
            Format::Jpeg,
            &Options::default(),
            &full,
            keep_nothing,
        )
        .unwrap();
        assert!(!written.trimmed);
        let back = codec::load(&full).unwrap();
        assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (61, 45));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lossless_save_of_a_picture_without_a_jpeg_origin_is_refused_not_faked() {
        let dir = temp("refused");
        let path = dir.join("out.jpg");
        let err = save_tracked(
            &picture::blank(16, 16),
            0,
            Format::Jpeg,
            &lossless(),
            &path,
            keep_nothing,
        )
        .unwrap_err();
        assert!(err.contains("不是只经过旋转"), "{err}");
        assert!(!path.exists(), "没存成就不该留下文件");
        let _ = fs::remove_dir_all(&dir);
    }
}
