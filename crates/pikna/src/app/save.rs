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
use crate::i18n::{reason, tr, tr_fmt};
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
    encode::write_file_with(path, &bytes, before_replace).map_err(|e| reason::io_error(&e))?;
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
            // 覆盖原图是就地修改：位置信息同其余元数据一样留着，剥位置请用另存为或转换出副本
            strip_location: false,
            ..self.settings.state.export.clone()
        };
        let choice = remembered_save_choice(pic.clone(), self.frame, format, &prefs);
        // 没有保存对话框，用户没点过“替换”：旧文件放不进回收站就不覆盖，免得旧内容丢了没有后路
        self.start_save(path, choice.format, pic, choice.opts, move |old| {
            trash::before_overwrite_safely(old)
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
        // 先只装这一张：文件夹的内容由异步重枚举在后台补上（网络盘上列目录不能占界面线程，
        // Issue #71）——本地盘上毫秒级就补齐，翻页、标题里的张数跟着就位
        let list = FileList::single(Source::file(&path), self.settings.state.sort);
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
        self.refresh_list();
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
                Finished::WatermarkImage { ticket, result } => {
                    self.on_watermark_image(ticket, result)
                }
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
mod tests;
