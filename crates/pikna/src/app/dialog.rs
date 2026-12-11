//! 文件对话框的流程：弹出 → 等答案 → 按弹出它的目的接着做。
//!
//! Windows 的原生对话框同步弹出，返回时答案已经有了；其他平台把请求交给后台线程里的外部程序
//! （zenity / kdialog / osascript），主线程照常转着事件循环。两条路的答案都经 `Jobs` 的通道回来，
//! 后续处理完全一样。对话框开着的时候窗口不响应鼠标与键盘（和原生模态对话框一样），
//! 只有关闭按钮例外：关窗会先把对话框叫停。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use winit::event_loop::ActiveEventLoop;

use super::editing::Pending;
use super::frames::FramesTarget;
use super::recognize::TextTarget;
use super::save::SaveContext;
use super::{App, FAILED_FLASH};
use crate::guard;
use crate::i18n::{tr, tr_fmt};
use crate::jobs::Finished;
use crate::platform::{self, Answer, Request};
use crate::ui::overlay::Tone;

/// 弹出对话框是为了什么：答案回来后据此接着做。
pub(super) enum Purpose {
    /// 打开图像或压缩包。
    Open,
    /// 另存为：带着弹出时的上下文，选好目标后开始保存。
    Save(SaveContext),
    /// 转换面板里的“指定文件夹”。
    Folder,
    /// 识别文字面板里的“另存为…”：答案回来后把文字写成文本文件。
    Text(TextTarget),
    /// 导出全部帧要放进哪个文件夹：答案回来后开始导出。
    Frames(FramesTarget),
    /// 挑一个图像文件当对比参照：答案回来后载入它，立刻左右分屏对比。
    Reference,
    /// 水印面板挑一个图像文件：答案回来后后台解码，结果交回面板。
    WatermarkImage,
}

/// 屏幕上正开着的对话框。
pub(super) struct Dialog {
    id: u64,
    purpose: Purpose,
    /// 置位会杀掉外部的对话框程序。
    cancel: Arc<AtomicBool>,
    /// 等待期间信息条上的提示（答案回来时收掉它）；同步弹出的对话框没有。
    waiting: Option<String>,
}

impl App {
    /// 有对话框开着：此时窗口不响应鼠标与键盘。
    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// 弹出对话框；答案回来后按 `purpose` 处理（见 [`App::on_dialog_done`]）。
    pub(super) fn ask(&mut self, purpose: Purpose, request: Request) {
        // 已经有一个开着的（输入被挡住，正常走不到这里）：以新的为准，旧的叫停
        self.cancel_dialog();
        // 对话框开着时鼠标事件都被吃掉，按到一半的拖动不会再有“松开”
        self.forget_pointer_state();
        self.dialog_ids += 1;
        let id = self.dialog_ids;
        let cancel = Arc::new(AtomicBool::new(false));
        self.dialog = Some(Dialog {
            id,
            purpose,
            cancel: cancel.clone(),
            waiting: None,
        });
        let Some(win) = self.window.clone() else {
            self.jobs.post(Finished::Dialog {
                id,
                answer: Answer::Cancelled,
            });
            return;
        };
        // 原生对话框（Windows）：同步弹出，答案经通道交给下一轮事件循环
        if let Some(answer) = platform::native_dialog(&win, &request) {
            self.jobs.post(Finished::Dialog { id, answer });
            return;
        }
        // 其他平台：外部程序在后台线程里跑
        let parent = platform::parent_window_id(&win);
        let title = request.title();
        let spawned = self.jobs.spawn("pikna-dialog", move || Finished::Dialog {
            id,
            // 收发出了岔子（panic）也要交回一个答案，否则窗口会一直被“开着的对话框”挡住
            answer: guard::run(tr("弹出对话框"), || {
                platform::external_dialog(&request, parent, &cancel)
            })
            .unwrap_or_else(Answer::Unavailable),
        });
        match spawned {
            Ok(()) => {
                // 对话框可能被别的窗口盖住：信息条上说明窗口为什么没反应
                let text = tr_fmt!("正在等待“{title}”对话框…", title = title);
                self.flash(text.clone(), Tone::Normal, None);
                if let Some(d) = self.dialog.as_mut() {
                    d.waiting = Some(text);
                }
            }
            Err(e) => self.jobs.post(Finished::Dialog {
                id,
                answer: Answer::Unavailable(tr_fmt!("无法启动对话框：{e}", e = e)),
            }),
        }
    }

    /// 对话框的答案回来了。编号对不上的（对话框已被叫停）直接丢掉。
    pub(super) fn on_dialog_done(&mut self, el: &ActiveEventLoop, id: u64, answer: Answer) {
        let Some(dialog) = self.dialog.take_if(|d| d.id == id) else {
            return;
        };
        self.clear_waiting(dialog.waiting.as_deref());
        self.answered(el, dialog.purpose, answer);
    }

    /// 叫停开着的对话框（关窗、退出时用）：杀掉外部程序，该清的状态清掉。
    pub(super) fn cancel_dialog(&mut self) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        dialog.cancel.store(true, Ordering::SeqCst);
        self.clear_waiting(dialog.waiting.as_deref());
        match dialog.purpose {
            Purpose::Open => {}
            // 保存没做成：别再惦记着“存完接着做”
            Purpose::Save(_) => self.after_save = None,
            Purpose::Folder => {
                if let Some(tool) = self.tool.as_mut() {
                    tool.folder_picked(None);
                }
            }
            // 文字没存成：面板还开着，用户接着选、接着复制都行
            Purpose::Text(_) => {}
            // 没选文件夹就是不导了
            Purpose::Frames(_) => {}
            // 没挑文件就是不比了
            Purpose::Reference => {}
            // 没挑文件就是不加水印了：面板留在原地，接着挑接着调都行
            Purpose::WatermarkImage => {}
        }
        self.request_redraw();
    }

    /// 收掉等待提示（只收自己的：信息条上已经换成别的消息就不动它）。
    fn clear_waiting(&mut self, text: Option<&str>) {
        let ours = self
            .flash
            .as_ref()
            .is_some_and(|f| f.until.is_none() && Some(f.text.as_str()) == text);
        if ours {
            self.flash = None;
        }
        self.request_redraw();
    }

    /// 按弹出对话框的目的处理答案。
    fn answered(&mut self, el: &ActiveEventLoop, purpose: Purpose, answer: Answer) {
        match purpose {
            Purpose::Open => match answer {
                Answer::Path(path) => self.attempt(el, Pending::Open(path)),
                Answer::Unavailable(why) => self.dialog_failed(&why),
                Answer::Save { .. } | Answer::Cancelled => {}
            },
            Purpose::Save(context) => self.finish_save_dialog(answer, context),
            Purpose::Folder => {
                let picked = match answer {
                    Answer::Path(path) => Some(path),
                    Answer::Unavailable(why) => {
                        self.dialog_failed(&why);
                        None
                    }
                    Answer::Save { .. } | Answer::Cancelled => None,
                };
                if let Some(tool) = self.tool.as_mut() {
                    tool.folder_picked(picked);
                }
            }
            Purpose::Text(target) => self.finish_text_dialog(answer, target),
            Purpose::Frames(target) => self.finish_frames_dialog(answer, target),
            Purpose::Reference => match answer {
                Answer::Path(path) => self.load_reference(path),
                Answer::Unavailable(why) => self.dialog_failed(&why),
                Answer::Save { .. } | Answer::Cancelled => {}
            },
            Purpose::WatermarkImage => match answer {
                Answer::Path(path) => self.load_watermark_image(path),
                Answer::Unavailable(why) => self.dialog_failed(&why),
                Answer::Save { .. } | Answer::Cancelled => {}
            },
        }
        // 模态对话框期间窗口可能被遮挡过
        self.request_redraw();
    }

    fn dialog_failed(&mut self, why: &str) {
        self.flash(why.to_string(), Tone::Error, Some(FAILED_FLASH));
    }
}
