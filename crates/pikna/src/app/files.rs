//! 文件操作：删除当前文件，给当前文件改名（一个或整个文件夹批量改），看当前文件的属性。
//!
//! “删除”只是放进回收站，随时找得回来，所以不再多问一句；这和翻看大量照片时随手清理的节奏相配。
//! 回收站放不下时（外接磁盘上没有）绝不悄悄永久删除：说明情况，文件原样留着。
//!
//! 改名不动画面：看到的图、缩放与位置、没保存的修改都原样留着，只有各处记着的名字换成新的。

use std::path::{Path, PathBuf};

use super::{App, RenameMove, DONE_FLASH, FAILED_FLASH};
use crate::cache::Slot;
use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, trn, Msg};
use crate::jobs::Finished;
use crate::platform::{properties, trash};
use crate::rename::{self, batch};
use crate::source::{self, Source};
use crate::ui::overlay::Tone;

/// 用户语境里的“回收站”：macOS 叫废纸篓。
const TRASH_NAME: Msg = if cfg!(target_os = "macos") {
    n_("废纸篓")
} else {
    n_("回收站")
};

/// 这批文件（不一定都在同一个文件夹里）的“同一个文件夹里不在这一批里的东西的名字”：
/// 按各自的文件夹分别收，合在一起。跨文件夹撞名不算问题（不在一个地方），合在一起的名单
/// 只是让同文件夹的撞名查得出来；多报了也就是预览里标一个其实撞不着的名字，改的时候不受影响。
pub(super) fn others_for(paths: &[PathBuf]) -> Vec<String> {
    let mut folders: Vec<&Path> = Vec::new();
    for path in paths {
        if let Some(folder) = path.parent() {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
    }
    let mut out = Vec::new();
    for folder in folders {
        let mine: Vec<PathBuf> = paths
            .iter()
            .filter(|p| p.parent() == Some(folder))
            .cloned()
            .collect();
        out.extend(batch::others_in(folder, &mine));
    }
    out
}

/// `indices` 这些下标里（按下标顺序）的真实磁盘文件，带着各自的下标；压缩包里的页、
/// 剪贴板来的图之类的非文件项跳过，报个数。删除、复制、剪切、复制路径、改名都靠它挑食。
pub(super) fn real_files_in(
    sources: &[Source],
    indices: &[usize],
) -> (Vec<(usize, PathBuf)>, usize) {
    let mut files = Vec::new();
    let mut skipped = 0;
    for &i in indices {
        match sources.get(i) {
            Some(Source::File(path)) => files.push((i, path.clone())),
            Some(_) => skipped += 1,
            None => {}
        }
    }
    (files, skipped)
}

/// 批量删除怎么报：删成几个、跳过几个（不是磁盘上的文件）、删不掉几个，缺哪段不说哪段；
/// 有删成的就提一句回收站找得回来。一个也没删成（全跳过）时说得明白，不提回收站。
fn delete_report(deleted: usize, skipped: usize, failed: usize) -> String {
    // 几段都是完整的话，后面的段自己带着前导分隔符（译文里的空格好跟着它走，不落尾巴）
    let mut msg = String::new();
    if deleted > 0 {
        msg.push_str(&trn!(
            deleted,
            "已删除 {n} 个（在{trash}里找得回来）",
            n = deleted,
            trash = TRASH_NAME
        ));
    }
    if failed > 0 {
        msg.push_str(&if msg.is_empty() {
            trn!(failed, "{n} 个删不掉", n = failed)
        } else {
            trn!(failed, "，{n} 个删不掉", n = failed)
        });
    }
    if skipped > 0 {
        msg.push_str(&if msg.is_empty() {
            trn!(skipped, "跳过 {n} 个", n = skipped)
        } else {
            trn!(skipped, "，跳过 {n} 个", n = skipped)
        });
    }
    msg
}

/// 撤销删除怎么报：还原几个、撞车几个、回收站里找不到几个、别的原因失败几个，
/// 缺哪段不说哪段；一个也没还原时说得明白。
fn restore_report(outcome: &trash::Restored) -> String {
    let mut msg = String::new();
    let restored = outcome.restored.len();
    if restored > 0 {
        msg.push_str(&trn!(restored, "已还原 {n} 个", n = restored));
    }
    let collided = outcome.collided.len();
    if collided > 0 {
        msg.push_str(&if msg.is_empty() {
            trn!(
                collided,
                "{n} 个原位置被占，留在{trash}里",
                n = collided,
                trash = TRASH_NAME
            )
        } else {
            trn!(
                collided,
                "，{n} 个原位置被占，留在{trash}里",
                n = collided,
                trash = TRASH_NAME
            )
        });
    }
    let missing = outcome.missing.len();
    if missing > 0 {
        msg.push_str(&if msg.is_empty() {
            trn!(
                missing,
                "{n} 个在{trash}里已找不到",
                n = missing,
                trash = TRASH_NAME
            )
        } else {
            trn!(
                missing,
                "，{n} 个在{trash}里已找不到",
                n = missing,
                trash = TRASH_NAME
            )
        });
    }
    let failed = outcome.failed.len();
    if failed > 0 {
        msg.push_str(&if msg.is_empty() {
            trn!(failed, "{n} 个没能还原", n = failed)
        } else {
            trn!(failed, "，{n} 个没能还原", n = failed)
        });
    }
    msg
}

impl App {
    /// 删除“这一张”（见 [`App::file_target`]）：放进回收站，从列表里去掉。平时删的是当前文件，
    /// 接着显示相邻的一张（删的是最后一张就退到前一张，没有图了就回到欢迎页）；画廊开着时删的是选中的那一格，
    /// 游标落在顶替它的那一格上，眼前那张图只要不是它就不动。压缩包里的页不能单独删；
    /// 批量转换正在读这个文件夹时也不删。删的是当前图时有未保存的修改也不用问：
    /// 文件都送走了，修改没有地方可存。
    pub(super) fn delete_target(&mut self) {
        if self.converting() {
            self.flash(
                tr("正在批量转换：请等它做完，或先取消").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        let indices = self.target_indices();
        let (files, skipped) = real_files_in(self.list.sources(), &indices);
        if files.is_empty() {
            // 空选区（或对着的不是文件）什么也不做；全是非文件项时报一声跳过
            if skipped > 0 {
                self.flash(
                    delete_report(0, skipped, 0),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
            }
            return;
        }
        if files.len() == 1 && skipped == 0 {
            self.delete_one(files[0].0, files[0].1.clone());
            return;
        }
        self.delete_many(files, skipped);
    }

    /// 删一个文件（单文件选区、看图界面）：按原来的样子报，名字写进提示里。
    fn delete_one(&mut self, at: usize, path: PathBuf) {
        let name = source::file_name(&path);
        let mut batch = trash::delete_files(std::slice::from_ref(&path));
        if let Some((original, trashed)) = batch.trashed.pop() {
            self.undo_deletions.push(vec![(original, trashed)]);
            self.forget_deleted(at, &Source::File(path));
            self.flash(
                tr_fmt!(
                    "已删除 {name}（在{trash}里找得回来）",
                    name = name,
                    trash = TRASH_NAME
                ),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        match batch.failed.pop() {
            Some((_, trash::Failure::Unavailable)) => self.flash(
                tr_fmt!(
                    "这里放不进{trash}，没有删除 {name}（可以在文件管理器里删）",
                    trash = TRASH_NAME,
                    name = name
                ),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
            Some((_, trash::Failure::Failed(why))) => self.flash(
                tr_fmt!("无法删除 {name}：{why}", name = name, why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
            None => {}
        }
    }

    /// 删一批文件（画廊的多格选区）：一批送进回收站，进得去的整批记进撤销账
    /// （撤销时一批一起回来）；删成的凭路径从列表里忘掉（下标要现找）；
    /// 跳过与删不掉的个数写进最后一句总结里。回收不了的位置删除直接失败，
    /// 文件原封不动——永久删除不是这个操作该干的事。
    fn delete_many(&mut self, files: Vec<(usize, PathBuf)>, skipped: usize) {
        let paths: Vec<PathBuf> = files.iter().map(|(_, p)| p.clone()).collect();
        let batch = trash::delete_files(&paths);
        let deleted = batch.trashed.len();
        let failed = batch.failed.len();
        if !batch.trashed.is_empty() {
            self.undo_deletions.push(batch.trashed.clone());
        }
        for (original, _) in &batch.trashed {
            let now = self
                .list
                .sources()
                .iter()
                .position(|src| matches!(src, Source::File(p) if p == original));
            if let Some(at) = now {
                self.forget_deleted(at, &Source::File(original.clone()));
            }
        }
        let tone = if deleted == 0 || failed > 0 {
            Tone::Error
        } else {
            Tone::Normal
        };
        let flash = if tone == Tone::Error {
            FAILED_FLASH
        } else {
            DONE_FLASH
        };
        self.flash(delete_report(deleted, skipped, failed), tone, Some(flash));
    }

    /// 撤销最近一批删除：照记住的下落从回收站挪回原位。原位置的上级目录没了就重建；
    /// 被占的、回收站里找不到的跳过，个数照实报。回来之后重新列一遍文件夹，
    /// 回到当前文件夹里的文件自然重现。
    pub(super) fn undo_delete(&mut self) {
        let Some(pairs) = self.undo_deletions.pop() else {
            return;
        };
        let outcome = trash::restore(&pairs);
        if !outcome.restored.is_empty() {
            self.refresh_list();
        }
        let tone = if outcome.restored.is_empty() {
            Tone::Error
        } else {
            Tone::Normal
        };
        let flash = if tone == Tone::Error {
            FAILED_FLASH
        } else {
            DONE_FLASH
        };
        self.flash(restore_report(&outcome), tone, Some(flash));
    }

    /// 列表里第 `at` 项（`gone`）的文件已经进了回收站：缓存、缩略图、列表里都忘掉它。
    /// 删的是眼前这张：改显示相邻的一张（正在等的那张可能就是它，别再等了，按新的当前项重新显示）；
    /// 画廊开着删的是别的一格：眼前这张不动，只是前后相邻的是哪几张可能变了。
    /// 画廊开着时游标凭文件找回来：文件没了就落在顶替它的那一格上，列表空了就收起画廊。
    fn forget_deleted(&mut self, at: usize, gone: &Source) {
        self.cache.remove(gone);
        self.thumbs.forget(gone);
        let shown = at == self.list.position();
        self.list.remove_at(at);
        if shown {
            self.stop_waiting();
            self.show_current();
        } else {
            self.preload();
            // 标题里写着“第几张（共几张）”，眼前这张的位置、总数都可能变了
            if let Some(win) = &self.window {
                win.set_title(&self.title());
            }
        }
        self.gallery_resync();
    }

    /// 把 `target` 改成 `name`（改名面板已经查过名字合不合规矩；`target` 是打开面板那一刻定下的文件，
    /// 见工具面板的 `Outcome::Rename`）。改成了就关掉面板：列表、缓存、图里记的 JPEG 来源都跟上新名字，
    /// 窗口标题也换掉。没改成（名字被占了、文件被别的程序开着、文件已经不在……）就把原因写回面板，
    /// 面板留着让人接着改。
    pub(super) fn rename_file_to(&mut self, target: &Path, name: &str) {
        let from = target.to_path_buf();
        let to = match rename::apply(&from, name) {
            Ok(to) => to,
            Err(why) => {
                if let Some(tool) = self.tool.as_mut() {
                    tool.rename_failed(&why);
                }
                return;
            }
        };
        self.close_tool();
        self.follow_renames(&[(from, to)]);
        self.flash(
            tr_fmt!("已重命名为 {name}", name = name),
            Tone::Normal,
            Some(DONE_FLASH),
        );
        self.request_redraw();
    }

    /// 一个或一批文件已经改了名（`moves` 是每个文件的旧路径与新路径）：让各处记着名字的地方都跟上。
    /// 列表、缓存、图里记的 JPEG 来源交给 [`rename::follow_many`]；这里再改自己记着的：
    /// 正显示的是哪个文件、后台正在为哪个文件解码、眼前若是“打不开”的说明、窗口标题、前后相邻的预读。
    fn follow_renames(&mut self, moves: &[RenameMove]) {
        let current = match self.list.current() {
            Some(Source::File(path)) => Some(path.clone()),
            _ => None,
        };
        rename::follow_many(
            moves,
            current.as_deref(),
            &mut self.list,
            &mut self.cache,
            self.pic.iter().chain(self.history.pictures()),
        );
        // 一个来源改名之后的样子（文档的某一页也算）；这批里没有它是 `None`。
        // 要对着改名之前的路径一字不差地比：对调之后，旧路径指向的已经是另一个文件了
        let renamed = |src: &Source| -> Option<Source> {
            let Source::File(path) = src.document() else {
                return None;
            };
            let (_, to) = moves.iter().find(|(from, _)| from == path)?;
            Some(Source::file(to).page(src.page_index()))
        };
        if let Some(new) = self.shown.as_ref().and_then(renamed) {
            self.shown = Some(new);
        }
        // 后台正在为旧名字解码：交回来也对不上了，按新名字重新要一次
        if let Some(moved) = self.wanted.as_ref().and_then(renamed) {
            self.wanted = Some(moved.clone());
            self.loader.request(&moved);
        }
        // 眼前是“这个文件打不开”的说明：标题里写着旧名字，按新名字重新写
        if self.pic.is_none() {
            let now = current.as_ref().and_then(|cur| {
                let (_, to) = moves.iter().find(|(from, _)| from == cur)?;
                Some(Source::file(to))
            });
            if let Some(new) = now {
                // Unvalidated read: recalling a remembered failure does not need a stat,
                // and one stat on a network drive down is one freeze (#73)
                if let Some((Slot::Failed(why), _)) = self.cache.unvalidated(&new) {
                    self.present_error(&new, &why);
                }
            }
        }
        if let Some(win) = &self.window {
            win.set_title(&self.title());
        }
        // 画廊的游标记着文件：它改名了就跟着到新名字（按名字排序时位置会变，靠重同步凭文件找回来）
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.rename_followed(renamed);
        }
        self.gallery_resync();
        // 名字变了，前后相邻的是哪几张也可能跟着变
        self.preload();
    }

    /// 批量重命名面板要用的东西：要改名的文件（当前文件所在文件夹里、列表中的全部图像，
    /// 按翻页的顺序）、那个文件夹里别的东西的名字（新名字不能和它们重）、
    /// 上一批改名在这个文件夹里还能撤销几个。当前不是磁盘上的文件时是 `None`。
    pub(super) fn batch_rename_inputs(&self) -> Option<(Vec<PathBuf>, Vec<String>, Option<usize>)> {
        if self.gallery.is_some() {
            // 画廊开着：对着选区里的真实文件（哪怕只有一格）；压缩包条目之类的跳过
            let indices = self.target_indices();
            let (files, _) = real_files_in(self.list.sources(), &indices);
            let paths: Vec<PathBuf> = files.into_iter().map(|(_, p)| p).collect();
            if paths.is_empty() {
                return None;
            }
            return Some((
                paths.clone(),
                others_for(&paths),
                self.rename_undo_count(&paths),
            ));
        }
        let Some(Source::File(current)) = self.list.current() else {
            return None;
        };
        let folder = current.parent()?;
        let paths: Vec<PathBuf> = self
            .list
            .sources()
            .iter()
            .filter_map(|src| match src {
                Source::File(path) if path.parent() == Some(folder) => Some(path.clone()),
                _ => None,
            })
            .collect();
        let others = batch::others_in(folder, &paths);
        // 撤销只管改在这个文件夹里的那一批：换了个文件夹还摆着“撤销”会让人摸不着头脑
        let undoable = self
            .rename_undo
            .as_ref()
            .filter(|done| batch::happened_in(done, folder))
            .map(Vec::len);
        Some((paths, others, undoable))
    }

    /// 上一批批量改名发生在这些文件所在的文件夹里时，它可以撤销（按头一个文件的文件夹算）。
    fn rename_undo_count(&self, paths: &[PathBuf]) -> Option<usize> {
        let folder = paths.first()?.parent()?;
        self.rename_undo
            .as_ref()
            .filter(|done| batch::happened_in(done, folder))
            .map(Vec::len)
    }

    /// 批量重命名面板定下了要做的改名（每项是旧路径与新路径，已经查过名字合不合规矩、会不会撞名）：
    /// 真去改。改成了就关掉面板，各处记着的名字都跟上，并记下来供撤销；
    /// 没改成（文件被别的程序占着、面板开着时被人动过……）已经改的会退回原样，
    /// 原因写回面板，面板留着让人接着改。
    pub(super) fn batch_rename_to(&mut self, moves: Vec<RenameMove>) {
        if let Err(why) = batch::execute(&moves) {
            if let Some(tool) = self.tool.as_mut() {
                tool.rename_failed(&why);
            }
            return;
        }
        self.close_tool();
        self.follow_renames(&moves);
        let count = moves.len();
        self.rename_undo = Some(moves);
        self.flash(
            trn!(
                count,
                "已重命名 {count} 个文件（批量重命名面板里可以撤销）",
                count = count
            ),
            Tone::Normal,
            Some(DONE_FLASH),
        );
        self.request_redraw();
    }

    /// 撤销上一批批量改名：每个文件改回原来的名字。改不回去（有文件在这之后被动过）就一个也不动，
    /// 原因写回面板，面板留着，上一批仍然记着。
    pub(super) fn undo_batch_rename(&mut self) {
        let Some(done) = self.rename_undo.take() else {
            self.close_tool();
            return;
        };
        let back: Vec<RenameMove> = done
            .iter()
            .map(|(from, to)| (to.clone(), from.clone()))
            .collect();
        if let Err(why) = batch::execute(&back) {
            self.rename_undo = Some(done);
            if let Some(tool) = self.tool.as_mut() {
                tool.rename_failed(&why);
            }
            return;
        }
        self.close_tool();
        self.follow_renames(&back);
        self.flash(
            trn!(
                back.len(),
                "已撤销：{count} 个文件改回了原来的名字",
                count = back.len()
            ),
            Tone::Normal,
            Some(DONE_FLASH),
        );
        self.request_redraw();
    }

    /// 打开系统自带的属性窗口看“这一张”的文件（见 [`App::file_target`]；图在压缩包里时看的是压缩包本身）。
    /// 窗口弹出来就是回应，不另外说话；弹不出来（没有文件管理器服务……）才在信息条里说原因。
    pub(super) fn show_properties(&mut self) {
        let Some(file) = self.file_target().and_then(Source::container) else {
            return;
        };
        let file = file.to_path_buf();
        let owner = self.owner_handle();
        if !properties::IN_BACKGROUND {
            self.on_properties(properties::show(owner, &file));
            return;
        }
        // 借外部命令的系统要等它跑完：放到后台，出了岔子（panic）也要交回结果
        let spawned = self.jobs.spawn("pikna-properties", move || {
            Finished::Properties(guard::run_fallible(tr("显示属性"), move || {
                properties::show(owner, &file)
            }))
        });
        if let Err(e) = spawned {
            self.on_properties(Err(tr_fmt!("无法开始：{e}", e = e)));
        }
    }

    /// 属性窗口的结果：失败时说原因。
    pub(super) fn on_properties(&mut self, result: Result<(), String>) {
        if let Err(why) = result {
            self.flash(
                tr_fmt!("无法显示属性：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Source;

    fn sources() -> Vec<Source> {
        vec![
            Source::file("a.png"),
            Source::Entry {
                archive: std::path::PathBuf::from("z.zip"),
                name: "in.png".to_string(),
            },
            Source::file("b.png"),
            Source::file("c.png"),
        ]
    }

    #[test]
    fn real_files_in_collects_files_in_order_and_counts_skips() {
        let srcs = sources();
        // 下标 0,1,2,3 里：1 是压缩包条目（跳过），其余三个是真实文件，按下标顺序
        let (files, skipped) = real_files_in(&srcs, &[0, 1, 2, 3]);
        assert_eq!(skipped, 1);
        let names: Vec<String> = files
            .iter()
            .map(|(_, p)| crate::source::file_name(p))
            .collect();
        assert_eq!(names, vec!["a.png", "b.png", "c.png"]);
        // 下标跟着文件走：忘掉它们时要凭下标从列表里删
        assert_eq!(
            files.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            vec![0, 2, 3]
        );
    }

    #[test]
    fn real_files_in_empty_selection_is_empty() {
        let srcs = sources();
        let (files, skipped) = real_files_in(&srcs, &[]);
        assert!(files.is_empty());
        assert_eq!(skipped, 0);
    }

    #[test]
    fn delete_report_composes_parts() {
        // 全删成：提回收站
        let msg = delete_report(3, 0, 0);
        assert!(msg.contains('3'), "{msg}");
        assert!(msg.contains("回收站") || msg.contains("废纸篓"), "{msg}");
        assert!(!msg.contains("跳过"), "{msg}");
        // 有跳过：报个数
        let msg = delete_report(5, 2, 0);
        assert!(msg.contains('5') && msg.contains('2'), "{msg}");
        assert!(msg.contains("跳过"), "{msg}");
        // 有失败：也报个数
        let msg = delete_report(4, 0, 1);
        assert!(msg.contains('4') && msg.contains('1'), "{msg}");
        // 一个也没删成（全跳过）：说得明白
        let msg = delete_report(0, 2, 0);
        assert!(msg.contains('2'), "{msg}");
        assert!(!msg.contains("回收站") && !msg.contains("废纸篓"), "{msg}");
    }

    /// 造一份还原结果。
    fn restored(
        restored: usize,
        collided: usize,
        missing: usize,
        failed: usize,
    ) -> trash::Restored {
        let paths = |n: usize, tag: &str| {
            (0..n)
                .map(|i| std::path::PathBuf::from(format!("{tag}{i}.png")))
                .collect()
        };
        trash::Restored {
            restored: paths(restored, "r"),
            collided: paths(collided, "c"),
            missing: paths(missing, "m"),
            failed: paths(failed, "f")
                .into_iter()
                .map(|p| (p, String::new()))
                .collect(),
        }
    }

    #[test]
    fn restore_report_composes_parts() {
        // 全还原：只有一句
        let msg = restore_report(&restored(3, 0, 0, 0));
        assert!(msg.contains('3'), "{msg}");
        assert!(msg.contains("还原"), "{msg}");
        assert!(!msg.contains("撞车") && !msg.contains("找不到"), "{msg}");
        // 撞车、找不到、失败都报个数
        let msg = restore_report(&restored(2, 1, 1, 1));
        for want in ['2', '1'] {
            assert!(msg.contains(want), "{msg}");
        }
        // 一个也没还原：也说得明白
        let msg = restore_report(&restored(0, 2, 0, 0));
        assert!(msg.contains('2'), "{msg}");
        assert!(msg.contains("被占"), "{msg}");
    }

    #[test]
    fn in_english_the_restore_report_inflects_with_the_count() {
        use crate::i18n::{with_lang, Lang};
        with_lang(Lang::En, || {
            let msg = restore_report(&restored(1, 1, 0, 0));
            assert!(msg.contains("Restored 1 file"), "{msg}");
            assert!(msg.contains("1 file already sitting"), "{msg}");
            let msg = restore_report(&restored(3, 0, 2, 1));
            assert!(msg.contains("Restored 3 files"), "{msg}");
            assert!(msg.contains("2 files could no longer"), "{msg}");
            assert!(msg.contains("1 file could not be restored"), "{msg}");
            assert!(!crate::i18n::tests::has_cjk(&msg), "{msg}");
        });
    }
}
