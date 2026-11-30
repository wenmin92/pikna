//! 编辑工具：带参数的编辑（缩放、裁剪、色彩……）在窗口里弹出一个表单面板，
//! 调好参数按“应用”才生成一步编辑；面板开着期间图像本身不动（滤镜只在画面上预览）。
//! 批量转换也是一个面板（[`convert`]），但它不改当前这张图，而是在后台转换整个文件夹。
//! 另存为也是（[`export`]）：同样不改图，只是让人在保存之前挑好格式与参数，
//! 并在画面上看到压缩之后的样子与真实的文件大小。
//!
//! 每个工具是一个小状态机：[`resize`] 这样的子模块负责建表单、响应表单事件，
//! 返回 [`Outcome`]；本模块负责把键盘、鼠标、绘制接到表单上，以及开关面板时的窗口处理。

mod batch_rename;
mod color_rows;
mod convert;
mod crop;
mod expand;
mod export;
mod files;
mod filter;
mod jpeg_rows;
mod ocr;
mod palette;
mod perspective;
mod preview;
mod rename;
mod resize;
mod room;
mod rotate;
mod settings;
mod settings_window;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pikna_raster::Fx;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

pub(super) use self::export::{remembered_choice as remembered_save_choice, Choice as SaveChoice};
pub(super) use self::filter::Kind as FilterKind;
use self::perspective::Warp;
pub(super) use self::preview::{Effect, Preview};
use self::rotate::Rotation;
pub(super) use self::settings::{Job as DefaultsJob, Landing as SettingsLanding};
pub(super) use self::settings_window::SettingsWindow;

use super::dialog::Purpose;
use super::{save, App, RenameMove, FAILED_FLASH};
use crate::batch;
use crate::config::setting::Op;
use crate::config::{Config, ConvertPrefs};
use crate::edit::EditOp;
use crate::encode::Measured;
use crate::guard;
use crate::jobs::Finished;
use crate::keymap::{self, Trigger};
use crate::picture::Picture;
use crate::platform::{self, Request};
use crate::source::{self, Source};
use crate::ui::canvas::Canvas;
use crate::ui::form::{self, Event, Form};
use crate::ui::overlay::Tone;
use crate::ui::text::Text;
use crate::ui::toolbar::Action;
use crate::view::View;

/// 文字框里拖着选字、指针停在框外时，选区每隔这么久往外延伸一步。
const AUTOSCROLL_EVERY: Duration = Duration::from_millis(40);

/// 能打开的工具。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ToolKind {
    Resize,
    /// 扩展画布：四边各加几个像素，或补成某个宽高比。
    Expand,
    Crop,
    /// 带参数的滤镜：色彩校正、模糊、锐化、马赛克、色调分离、降噪、柔焦、扩散、油画、颜色滤镜、替换颜色。
    Filter(FilterKind),
    /// 任意角度旋转：先转 90° 的倍数，再微调角度，拉直歪了的照片。
    Rotate,
    /// 透视校正：拖图上的四个角，把拍歪了的建筑、文档拉正。
    Perspective,
    /// 批量转换当前文件夹（或压缩包）里的全部图像。
    Convert,
    /// 另存为：选格式与参数，保存前预览效果与文件大小。
    Export,
    /// 给当前文件改名。
    Rename,
    /// 批量重命名：按一条规则（模板、查找替换、序号……）给当前文件夹里的全部图像改名，先预览。
    BatchRename,
    /// 识别文字：把当前这张图交给识别引擎，在图上框出每一行字，选好复制或存成文本。
    Ocr,
    /// 文件列表：列出当前文件夹（或压缩包）里的全部图像，按名字筛，选一张转到它。
    Files,
    /// 命令面板：搜索全部命令，选一条执行。
    Palette,
}

/// 打开着的工具：一个表单加工具自己的状态。
pub(super) struct Tool {
    pub(super) form: Form,
    state: State,
    /// 为放下面板腾过窗口：腾之前与腾之后的大小位置。关面板时若窗口没人动过就还原。
    grown: Option<room::Grown>,
}

enum State {
    Resize(resize::State),
    Expand(expand::State),
    Rotate(rotate::State),
    Perspective(perspective::State),
    Crop(crop::State),
    Filter(filter::State),
    Convert(convert::State),
    /// 另存为的状态最大（量过的几份选项、预览……），装箱免得整个枚举都跟着变大。
    Export(Box<export::State>),
    Rename(rename::State),
    BatchRename(batch_rename::State),
    /// 带着一份配置与按键表的快照，也装箱。
    Settings(Box<settings::State>),
    /// 带着识别出的每一行与它们的位置，装箱。
    Ocr(Box<ocr::State>),
    Files(files::State),
    Palette(palette::State),
}

/// 工具对一次表单事件的决定。
enum Outcome {
    /// 继续开着（面板内容可能变了，重绘即可）。
    Stay,
    Close,
    /// 关掉面板并执行这步编辑。
    Apply(EditOp),
    /// 弹出系统的“选择文件夹”对话框（从给定位置开始浏览），选完把结果交回面板。
    PickFolder(Option<PathBuf>),
    /// 在后台开始一批转换；`id` 用来认出这一批的进展，`cancel` 变真就叫停。面板继续开着看进度。
    /// `prefs` 是这次用的选项，记下来供下次打开面板时作起点。
    StartConvert {
        id: u64,
        job: Box<batch::Job>,
        cancel: Arc<AtomicBool>,
        prefs: ConvertPrefs,
    },
    /// 在文件管理器里选中这个文件（面板继续开着）。
    Reveal(PathBuf),
    /// 另存为：按选定的格式与参数弹出保存对话框选位置。面板继续开着：对话框取消了还能接着调。
    SaveTo(SaveChoice),
    /// 放弃保存：关掉面板，也不再惦记“存完接着做”的事。
    Abandon,
    /// 把当前文件改成这个名字（已经查过合不合规矩）。改成了面板就关；没改成，原因交回面板，面板留着。
    Rename(String),
    /// 按预览里的计划批量改名（每一项是旧路径与新路径，已经查过合不合规矩、会不会撞名）。
    /// 改成了面板就关；没改成，原因交回面板，面板留着。
    BatchRename(Vec<RenameMove>),
    /// 撤销上一批批量改名。改回去了面板就关；没改成，原因交回面板，面板留着。
    BatchUndo,
    /// 设置窗口要改配置文件里的这几项（要么全改要么都不改）。面板继续开着，写完把结果交回去。
    Change(Vec<Op>),
    /// “默认程序”页要改系统里的默认程序。面板继续开着，办完把一句话的结果交回去
    /// （[`Tool::defaults_done`]）。
    Defaults(DefaultsJob),
    /// 识别文字面板要把这段文字放进剪贴板（`amount` 是复制了多少，如“3 行文字”，用来在信息条里说一声）。
    /// 面板继续开着。
    CopyText {
        text: String,
        amount: String,
    },
    /// 识别文字面板要把这段文字存成文本文件：弹出保存对话框选位置。面板继续开着：取消了还能接着选。
    SaveText(String),
    /// 裁剪面板要把框出的这一块（图像里的左边、上边、宽、高，像素）钉在屏幕上，不裁。面板继续开着。
    Pin((usize, usize, usize, usize)),
    /// 文件列表选定了翻页顺序里的第几项（从 0 数起）：关掉面板，转到它。
    Goto(usize),
    /// 命令面板选定了这条命令：关掉面板，执行它。
    Run(Action),
}

impl Tool {
    fn new(form: Form, state: State) -> Self {
        let mut tool = Self {
            form,
            state,
            grown: None,
        };
        // 不用对着图调的面板（缩放、转换、改名、设置……）摆在窗口正中；要对着图调的靠在一侧，
        // 把图让出来。两种都可以拖开，拖过之后记着位置
        tool.form.set_centered(!tool.needs_picture());
        tool
    }

    /// 画出工具：先画画面上的叠加层，再按窗口大小排布面板并盖在上面（面板浮着，不钉在栏里）。
    /// 主窗口的编辑视图要在叠加层与面板之间画窗口的几条栏，分开调 [`Tool::paint_overlay`] 与
    /// [`Tool::paint_form`]；别的窗口（设置窗口）没有栏，用这一个。
    pub(super) fn paint(&mut self, c: &mut Canvas, text: &mut Text, em: u32, view: &View) {
        self.paint_overlay(c, em, view);
        self.paint_form(c, text, em, None);
    }

    /// 画出工具在画面上的叠加层（裁剪框、透视校正的四个角、旋转的参考线、识别出的文字框……）。
    /// 编辑视图里它先画，工具栏、状态栏与右边那一列随后不透明地盖上来，叠加层就不会画到栏上。
    pub(super) fn paint_overlay(&mut self, c: &mut Canvas, em: u32, view: &View) {
        match &self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => {}
            State::Rotate(s) => s.paint(c, em),
            State::Perspective(s) => s.paint(c, view, em, &self.form),
            State::Crop(s) => s.paint(c, view, em),
            State::Ocr(s) => s.paint(c, view),
        }
    }

    /// 画出面板：按窗口大小排布后盖在最上面。`column` 是面板钉在窗口右边那一列时那一列的位置
    /// （编辑视图里，见 [`Form::set_column`]）；浮着的面板是 `None`。
    pub(super) fn paint_form(
        &mut self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        column: Option<form::Rect>,
    ) {
        self.form.set_column(column);
        self.form.layout(c.w as i32, c.h as i32, em);
        self.form.draw(c, text, em);
    }

    /// 编辑视图里这块面板钉在窗口右边那一列上：它是对着这张图调的（改图的、另存为、识别文字），
    /// 要边看图边调。转换、改名、文件列表、命令面板、设置与画面无关，仍浮在窗口正中。
    pub(super) fn docks(&self) -> bool {
        self.edits_picture() || self.needs_picture()
    }

    fn on_event(&mut self, ev: Event) -> Outcome {
        match &mut self.state {
            State::Resize(s) => s.on_event(&mut self.form, ev),
            State::Expand(s) => s.on_event(&mut self.form, ev),
            State::Rotate(s) => s.on_event(&mut self.form, ev),
            State::Perspective(s) => s.on_event(&mut self.form, ev),
            State::Crop(s) => s.on_event(&mut self.form, ev),
            State::Filter(s) => s.on_event(&mut self.form, ev),
            State::Convert(s) => s.on_event(&mut self.form, ev),
            State::Export(s) => s.on_event(&mut self.form, ev),
            State::Rename(s) => s.on_event(&mut self.form, ev),
            State::BatchRename(s) => s.on_event(&mut self.form, ev),
            State::Settings(s) => s.on_event(&mut self.form, ev),
            State::Ocr(s) => s.on_event(&mut self.form, ev),
            State::Files(s) => s.on_event(&mut self.form, ev),
            State::Palette(s) => s.on_event(&mut self.form, ev),
        }
    }

    /// 这是对着当前这张图改的面板（缩放、裁剪、旋转、滤镜……）：
    /// 编辑视图里点别的编辑按钮，可以直接换成别的面板。转换、另存为、改名、设置不算：
    /// 它们要做的事和“改这张图”无关，不该被顺手点掉。
    pub(super) fn edits_picture(&self) -> bool {
        match &self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_) => true,
            State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => false,
        }
    }

    /// 工具要对着图来调吗：要的话开面板时会把窗口撑得让图露在面板旁边。
    fn needs_picture(&self) -> bool {
        match &self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Export(_)
            | State::Ocr(_) => true,
        }
    }

    /// 面板里正调着的滤镜：开着“预览”、而且真会改动图像时有值，画面上就按它显示效果。
    pub(super) fn preview_fx(&self) -> Option<Fx> {
        match &self.state {
            State::Filter(s) => s.preview(&self.form),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => None,
        }
    }

    /// 面板里正调着的旋转：开着“预览”、而且真的转了一个角度时有值，画面上就显示转过的样子。
    pub(super) fn preview_rotation(&self) -> Option<Rotation> {
        match &self.state {
            State::Rotate(s) => s.preview(&self.form),
            State::Resize(_)
            | State::Expand(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => None,
        }
    }

    /// 面板里正调着的透视校正：开着“预览”、而且真的挪动过角时有值，画面上就显示校正过的样子。
    pub(super) fn preview_warp(&self) -> Option<Warp> {
        match &self.state {
            State::Perspective(s) => s.preview(&self.form),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => None,
        }
    }

    /// 画面上该换着显示的整张图：另存为面板里“压缩之后的样子”。尺寸与原图相同，视图原样适用。
    pub(super) fn preview_picture(&self) -> Option<&Picture> {
        match &self.state {
            State::Export(s) => s.preview(&self.form),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => None,
        }
    }

    /// 裁剪面板开着时它框出的这一块：图像里的左边、上边、宽与高（像素）；没框就是整张图。
    /// 开着的不是裁剪面板就是 `None`。贴图（[`App::pin_picture`]）用它：边裁剪边把框出的部分钉出来对照。
    pub(super) fn crop_selection(&self) -> Option<(usize, usize, usize, usize)> {
        match &self.state {
            State::Crop(s) => Some(s.rect()),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => None,
        }
    }

    /// 这是另存为面板。
    pub(super) fn is_export(&self) -> bool {
        matches!(self.state, State::Export(_))
    }

    /// 另存为面板有要去后台量的活就领出来（见 [`export::State::next_estimate`]）。
    fn next_estimate(&mut self) -> Option<export::Estimate> {
        match &mut self.state {
            State::Export(s) => s.next_estimate(&self.form),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => None,
        }
    }

    /// 后台量完了一次；不是这个面板在等的就不理，返回 `false`。
    fn on_estimate(&mut self, ticket: u64, result: Result<Measured, String>) -> bool {
        match &mut self.state {
            State::Export(s) => s.on_estimate(&mut self.form, ticket, result),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => false,
        }
    }

    /// 在面板之外的画面上按下左键：在画面上交互的工具（裁剪、旋转的拉线、透视校正的四个角、
    /// 替换颜色的取色、识别文字）接手，返回是否接手。
    /// `clicks` 是这一下连着的第几下（识别文字时双击选词、三击选整行），`alt` 是这时是不是按着 Alt
    /// （识别文字时拖动变成框选）。
    fn canvas_press(&mut self, p: (f64, f64), view: &View, em: u32, clicks: u8, alt: bool) -> bool {
        match &mut self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Rotate(s) => {
                s.press(p);
                true
            }
            State::Perspective(s) => s.press(p, view, em),
            State::Filter(s) => s.press(p, view, &mut self.form),
            State::Ocr(s) => s.press(p, view, &mut self.form, clicks, alt),
            State::Crop(s) => {
                s.press(p, view, em);
                true
            }
        }
    }

    /// 指针移动到 `p`：正在画面上拖动的话更新之，返回是否正在拖动。
    fn canvas_drag(&mut self, p: (f64, f64), view: &View) -> bool {
        match &mut self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Rotate(s) => s.drag_to(p, &mut self.form),
            State::Perspective(s) => s.drag_to(p, view, &mut self.form),
            State::Filter(s) => s.drag_to(p, view, &mut self.form),
            State::Ocr(s) => s.drag_to(p, view, &mut self.form),
            State::Crop(s) => s.drag_to(p, view, &mut self.form),
        }
    }

    /// 松开左键：结束画面上的拖动，返回之前是否真有拖动。
    fn canvas_release(&mut self) -> bool {
        match &mut self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Rotate(s) => s.release(&mut self.form),
            State::Perspective(s) => s.release(),
            State::Filter(s) => s.release(),
            State::Ocr(s) => s.release(&mut self.form),
            State::Crop(s) => s.release(&mut self.form),
        }
    }

    fn canvas_dragging(&self) -> bool {
        match &self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Rotate(s) => s.dragging(),
            State::Perspective(s) => s.dragging(),
            State::Filter(s) => s.dragging(),
            State::Ocr(s) => s.dragging(),
            State::Crop(s) => s.dragging(),
        }
    }

    /// 指针在画面上 `p` 处该显示的光标。
    fn cursor(&self, p: (f64, f64), view: &View, em: u32) -> CursorIcon {
        match &self.state {
            State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => CursorIcon::Default,
            // 拉线：整个画面上都是十字
            State::Rotate(_) => CursorIcon::Crosshair,
            State::Perspective(s) => s.cursor(p, view, em),
            State::Filter(s) => s.cursor(p, view),
            State::Ocr(s) => s.cursor(p, view),
            State::Crop(s) => s.cursor(p, view, em),
        }
    }

    /// 系统的“选择文件夹”对话框交回了结果（`None` 是取消）。
    pub(super) fn folder_picked(&mut self, picked: Option<PathBuf>) {
        match &mut self.state {
            State::Convert(s) => s.folder_picked(&mut self.form, picked),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => {}
        }
    }

    /// 后台转换交回一条进展；不是这个面板在等的（别的批、面板不是转换面板）就不理，返回 `false`。
    fn on_convert(&mut self, id: u64, event: batch::Event) -> bool {
        match &mut self.state {
            State::Convert(s) => s.on_batch(&mut self.form, id, event),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => false,
        }
    }

    /// 面板里有一批转换正在后台进行。
    pub(super) fn converting(&self) -> bool {
        match &self.state {
            State::Convert(s) => s.running(),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => false,
        }
    }

    /// 叫停后台的转换（没有的话什么也不做）。
    pub(super) fn cancel_convert(&mut self) {
        match &mut self.state {
            State::Convert(s) => s.cancel(),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_)
            | State::Ocr(_) => {}
        }
    }

    /// 去改名没有成功（改一个，或者批量改）：原因写在改名面板里，面板留着让人接着改。别的面板不理。
    pub(super) fn rename_failed(&mut self, why: &str) {
        match &self.state {
            State::Rename(_) => rename::show_failure(&mut self.form, why),
            State::BatchRename(_) => batch_rename::show_failure(&mut self.form, why),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Settings(_)
            | State::Ocr(_)
            | State::Files(_)
            | State::Palette(_) => {}
        }
    }

    /// 这是设置窗口：取出它的状态与表单。
    fn as_settings(&mut self) -> Option<(&mut settings::State, &mut Form)> {
        match &mut self.state {
            State::Settings(s) => Some((s.as_mut(), &mut self.form)),
            State::Resize(_)
            | State::Expand(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Ocr(_) => None,
        }
    }

    /// 设置窗口正等着录一个按键：下一下按键不进表单，交给 [`Tool::capture_key`]。
    fn capturing(&self) -> bool {
        matches!(&self.state, State::Settings(s) if s.capturing())
    }

    /// 录按键时按下的一个键（`trigger` 是它换成的触发，认不出来是 `None`）。
    fn capture_key(&mut self, key: &Key, trigger: Option<Trigger>) {
        if let Some((state, form)) = self.as_settings() {
            state.capture(form, key, trigger);
        }
    }

    /// 默认程序的事办完了：把结果写在设置窗口的提示里；`restorable` 是现在还能恢复几个扩展名的原默认程序。
    pub(super) fn defaults_done(&mut self, text: String, restorable: usize) {
        if let Some((state, form)) = self.as_settings() {
            state.defaults_done(form, text, restorable);
        }
    }

    /// 配置变了：设置窗口照新的内容刷新。`result` 是面板自己要改的设置写完的结果（见 [`Outcome::Change`]），
    /// 配置文件在外面被改过重读了就是 `None`。别的面板不理。
    pub(super) fn settings_synced(
        &mut self,
        config: &Config,
        result: Option<Result<bool, String>>,
    ) {
        if let Some((state, form)) = self.as_settings() {
            state.synced(form, config, result);
        }
    }

    /// 设置窗口已经开着，又要求停在 `landing` 那一页：换过去。别的面板不理。
    fn settings_land(&mut self, landing: SettingsLanding) {
        if let Some((state, form)) = self.as_settings() {
            state.land(form, landing);
        }
    }
}

/// 窗口系统的按键换成表单认得的按键；表单用不到的键返回 `None`。
pub(super) fn form_key(key: &Key) -> Option<form::Key> {
    Some(match key {
        Key::Named(named) => match named {
            NamedKey::Tab => form::Key::Tab,
            NamedKey::Enter => form::Key::Enter,
            NamedKey::Escape => form::Key::Escape,
            NamedKey::Space => form::Key::Space,
            NamedKey::Backspace => form::Key::Backspace,
            NamedKey::Delete => form::Key::Delete,
            NamedKey::Insert => form::Key::Insert,
            NamedKey::ArrowLeft => form::Key::Left,
            NamedKey::ArrowRight => form::Key::Right,
            NamedKey::ArrowUp => form::Key::Up,
            NamedKey::ArrowDown => form::Key::Down,
            NamedKey::Home => form::Key::Home,
            NamedKey::End => form::Key::End,
            NamedKey::PageUp => form::Key::PageUp,
            NamedKey::PageDown => form::Key::PageDown,
            // winit 的 NamedKey 还有上百个成员（功能键、媒体键……），表单都用不到
            _ => return None,
        },
        Key::Character(c) => {
            let mut chars = c.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => form::Key::Char(ch),
                _ => return None,
            }
        }
        Key::Unidentified(_) | Key::Dead(_) => return None,
    })
}

/// 按着的修饰键换成表单认得的样子。
///
/// - Ctrl 与 Alt 同时按着是 AltGr（打 @、€ 这类符号），在打字，不是快捷键；
/// - macOS 的主修饰键是 Cmd，在面板里当 Ctrl 用：Cmd+A/C/X/V 与别处的 Ctrl+A/C/X/V 一样；
/// - 其余带着 Win/Cmd 的组合当 Alt，免得它们打出字来。
pub(super) fn form_mods(shift: bool, ctrl: bool, alt: bool, logo: bool, mac: bool) -> form::Mods {
    let command = mac && logo;
    form::Mods {
        shift,
        ctrl: (ctrl && !alt) || command,
        alt: (alt && !ctrl) || (logo && !command),
    }
}

impl App {
    /// 对着当前图的工具要用的图。上一步编辑还在后台做、或根本没有图时没有。
    fn picture_for_tool(&mut self) -> Option<Arc<Picture>> {
        let pic = self.pic.clone()?;
        if self.editing() {
            self.flash_busy();
            return None;
        }
        Some(pic)
    }

    /// 打开一个工具面板。已经开着一个工具时不响应；改图的工具在上一步编辑还在后台做时也不响应。
    pub(super) fn open_tool(&mut self, kind: ToolKind) {
        if self.tool.is_some() {
            return;
        }
        let tool = match kind {
            ToolKind::Resize => match self.picture_for_tool() {
                Some(pic) => resize::open(&pic),
                None => return,
            },
            ToolKind::Expand => match self.picture_for_tool() {
                Some(pic) => expand::open(&pic),
                None => return,
            },
            ToolKind::Rotate => match self.picture_for_tool() {
                Some(pic) => rotate::open(&pic),
                None => return,
            },
            ToolKind::Perspective => match self.picture_for_tool() {
                Some(pic) => perspective::open(&pic),
                None => return,
            },
            ToolKind::Crop => match self.picture_for_tool() {
                Some(pic) => crop::open(&pic),
                None => return,
            },
            ToolKind::Filter(filter) => match self.picture_for_tool() {
                Some(pic) => filter::open(filter, &pic, self.frame),
                None => return,
            },
            // 转换的是磁盘上的文件，不碰当前这张图：不用图在、也不怕上一步编辑还没做完
            ToolKind::Convert => {
                if self.list.len() == 0 {
                    return;
                }
                convert::open(
                    self.list.sources().to_vec(),
                    self.has_unsaved(),
                    &self.settings.state.convert,
                )
            }
            ToolKind::Export => match self.picture_for_tool() {
                Some(pic) => {
                    let src = self.shown.clone().or_else(|| self.list.current().cloned());
                    let default = save::default_format(
                        src.as_ref().and_then(Source::ext).as_deref(),
                        pic.animated(),
                    );
                    let frame = self.frame.min(pic.frames.len() - 1);
                    let original = src.as_ref().and_then(Source::byte_len);
                    export::open(pic, frame, default, original, &self.settings.state.export)
                }
                None => return,
            },
            // 改的是磁盘上的文件名，不碰图，所以没有图（打不开的文件也想改名）、上一步编辑还没做完都不碍事
            ToolKind::Rename => match self.list.current() {
                Some(Source::File(path)) => rename::open(&source::file_name(path)),
                Some(Source::Entry { .. } | Source::Pasted(_) | Source::Page { .. }) | None => {
                    return
                }
            },
            // 同上：改的是当前文件夹里全部图像的文件名，不碰图
            ToolKind::BatchRename => match self.batch_rename_inputs() {
                Some((paths, others, undoable)) => {
                    batch_rename::open(paths, others, &self.settings.config.rename_rule(), undoable)
                }
                None => return,
            },
            // 识别的是眼前这张图的这一帧（含还没保存的编辑）：上一步编辑还在后台做时不开
            ToolKind::Ocr => match self.picture_for_tool() {
                Some(pic) => {
                    let frame = self.frame.min(pic.frames.len().saturating_sub(1));
                    ocr::open(&pic, frame, self.settings.config.ocr_prefs())
                }
                None => return,
            },
            // 只是挑一张去看：不碰当前这张图，没有图（打不开的文件）、上一步编辑还没做完都不碍事
            ToolKind::Files => {
                if self.list.len() < 2 {
                    return;
                }
                let names = self.list.sources().iter().map(files::name_of).collect();
                files::open(names, self.list.position())
            }
            // 要在面板打开之前看一眼哪些命令现在能用：面板一开，大多数命令都会因“有面板开着”而灰掉
            ToolKind::Palette => {
                let entries = palette::entries(
                    &self.toolbar_look(),
                    &self.keymap,
                    &self.settings.config.tools,
                );
                let recent = self
                    .settings
                    .state
                    .recent
                    .iter()
                    .filter_map(|name| Action::from_name(name))
                    .collect();
                palette::open(entries, recent)
            }
        };
        // 详细信息面板、操作一览让位：它们与工具面板抢同一片画面；取色也退出（画面成了面板的预览）
        self.sheet = None;
        self.close_help();
        self.pick_off();
        self.tool = Some(tool);
        // 动画停在当前这一帧：滤镜、裁剪与另存为都是对着一帧在调，关了面板再接着播；
        // 只看一个通道的也回到彩色：面板调的、识别的都是图本身，画面得是它的样子
        // （转换、改名与文件列表、命令面板不管动画，也不碍着看通道）
        if !matches!(
            kind,
            ToolKind::Convert
                | ToolKind::Rename
                | ToolKind::BatchRename
                | ToolKind::Files
                | ToolKind::Palette
        ) {
            self.anim_at = None;
            self.channel_off();
        }
        self.make_room_for_tool();
        self.pump_estimate();
        self.pump_ocr();
        self.request_redraw();
    }

    /// 关掉工具面板：窗口的最小尺寸放开；窗口若是为面板撑大的、之后没人动过，就缩回原来的大小；
    /// 钉在编辑视图右边那一列上的面板关了，那一列也还给画面（窗口缩回去）。
    pub(super) fn close_tool(&mut self) {
        if self.close_tool_in_place() {
            self.sync_frame();
        }
    }

    /// 关掉工具面板，但不重排窗口：换了一张图时用——紧接着窗口要按新图重新排一遍（见 [`App::relayout`]），
    /// 先按旧图缩一次窗口只会让它偏离原位。真关了一个面板返回 `true`。
    pub(super) fn close_tool_in_place(&mut self) -> bool {
        let Some(tool) = self.tool.take() else {
            return false;
        };
        self.preview.clear();
        self.restart_animation();
        // 面板为自己定的最小尺寸放开（编辑视图里换回它自己的下限）
        self.apply_min_size();
        if let Some(win) = &self.window {
            if let (Some(g), false) = (tool.grown, self.fullscreen) {
                // 只撤销自己做过的：窗口被用户改过大小就不管，被挪过位置就不挪回去
                let size = win.inner_size();
                let at = win.outer_position().ok();
                let size_untouched = (size.width, size.height) == g.to.0;
                if size_untouched {
                    let _ = win.request_inner_size(PhysicalSize::new(g.from.0 .0, g.from.0 .1));
                    if at.is_some_and(|p| (p.x, p.y) == g.to.1) && g.from.1 != g.to.1 {
                        win.set_outer_position(PhysicalPosition::new(g.from.1 .0, g.from.1 .1));
                    }
                }
            }
        }
        self.set_cursor_icon(CursorIcon::Default);
        self.request_redraw();
        true
    }

    /// 换光标；没变就不去打扰窗口系统。
    pub(super) fn set_cursor_icon(&mut self, icon: CursorIcon) {
        if self.cursor_icon == icon {
            return;
        }
        self.cursor_icon = icon;
        if let Some(win) = &self.window {
            win.set_cursor(icon);
        }
    }

    /// 窗口至少要放得下面板，否则面板会被截掉：设最小尺寸，必要时撑大窗口、挪回工作区内；
    /// 要对着图调的工具还要让图（居中）露在面板旁边，不被面板盖住。
    pub(super) fn make_room_for_tool(&mut self) {
        // 钉在编辑视图右边那一列上的面板：窗口按“图 + 留的边”重排（边里含这一列），不用另外腾地方
        if self.docked_tool() {
            self.arrange_tool();
            self.sync_frame();
            return;
        }
        let em = self.em();
        let picture_w = self.pic.as_ref().map_or(0.0, |p| p.w * self.view.zoom);
        // 留着边的时候（编辑视图、缩略图条）窗口还得放得下它们：工具栏的全部按钮、条底下的一块画面
        let framed_min = self.framed().then(|| self.frame_min());
        let (Some(win), Some(tool)) = (self.window.clone(), self.tool.as_mut()) else {
            return;
        };
        let size = win.inner_size();
        tool.form.set_column(None);
        tool.form.layout(size.width as i32, size.height as i32, em);
        if self.fullscreen {
            return;
        }
        let (min_w, min_h) = tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        let min = match framed_min {
            Some((w, h)) => (min.0.max(w.ceil() as u32), min.1.max(h.ceil() as u32)),
            None => min,
        };
        win.set_min_inner_size(Some(PhysicalSize::new(min.0, min.1)));
        let want_w = if tool.needs_picture() {
            (picture_w.ceil() as i64 + 2 * i64::from(tool.form.beside_width())).max(0) as u32
        } else {
            0
        };
        let Ok(at) = win.outer_position() else { return };
        let now = ((size.width, size.height), (at.x, at.y));
        let to = room::room_for(now, min, want_w, platform::work_area(win.current_monitor()));
        if to == now {
            return;
        }
        let _ = win.request_inner_size(PhysicalSize::new(to.0 .0, to.0 .1));
        win.set_outer_position(PhysicalPosition::new(to.1 .0, to.1 .1));
        // 面板中途又变大、窗口再腾一次时，关面板要缩回的还是最初的样子
        let from = tool.grown.map_or(now, |g| g.from);
        tool.grown = Some(room::Grown { from, to });
    }

    /// 键盘交给面板。
    pub(super) fn tool_key(&mut self, key: &Key) {
        // 设置窗口正等着录一个按键：这一下不进表单，而是录下来（连 Esc、Tab 也是，Esc 是放弃）
        if self.tool.as_ref().is_some_and(Tool::capturing) {
            let trigger = Trigger::from_key(key, keymap::Mods::from(self.mods));
            if let Some(tool) = self.tool.as_mut() {
                tool.capture_key(key, trigger);
            }
            self.request_redraw();
            return;
        }
        // 命令面板开着时再按它的快捷键是收起它（像 VS Code 里那样），不用伸手去按 Esc
        if self.tool.as_ref().is_some_and(Tool::is_palette)
            && Trigger::from_key(key, self.held()).and_then(|trigger| self.keymap.get(&trigger))
                == Some(Action::Palette)
        {
            self.close_tool();
            return;
        }
        let Some(k) = form_key(key) else { return };
        let mods = form_mods(
            self.mods.shift_key(),
            self.mods.control_key(),
            self.mods.alt_key(),
            self.mods.super_key(),
            cfg!(target_os = "macos"),
        );
        // 文字框里的 Ctrl+C / X / V 走系统剪贴板的文字
        let mut clipboard = self.text_clipboard();
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        // 识别文字面板：Ctrl+C 复制、Ctrl+A 全选，当作按了对应的按钮
        if let Some(id) = tool.shortcut(k, mods) {
            self.tool_event(Event::Button(id));
            return;
        }
        // 文件列表面板：焦点在名字框里时，上下键与翻页键挪动下面的列表
        if let Some(ev) = tool.steer(k, mods) {
            self.tool_event(ev);
            return;
        }
        match tool.form.key_with(k, mods, &mut clipboard) {
            Ok(ev) => self.tool_event(ev),
            Err(why) => self.flash(
                format!("无法使用剪贴板：{why}"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 输入法交来定稿的文字：写进面板里焦点所在的文字框。
    pub(super) fn tool_text(&mut self, text: &str) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let ev = tool.form.insert_text(text);
        self.tool_event(ev);
    }

    /// 输入法里正在编辑、还没定稿的文字（空串是编辑结束）：显示在文字框的光标处。
    pub(super) fn tool_preedit(&mut self, text: &str) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let ev = tool.form.set_preedit(text);
        self.tool_event(ev);
    }

    /// 面板要不要输入法（焦点在文字框上），以及光标在窗口里的位置——输入法的候选框贴着它放。
    pub(super) fn tool_text_cursor(&self) -> Option<form::Rect> {
        self.tool.as_ref().and_then(|t| t.form.caret_rect())
    }

    /// 面板里有没有文字框拿着键盘。
    pub(super) fn tool_wants_text(&self) -> bool {
        self.tool.as_ref().is_some_and(|t| t.form.wants_text())
    }

    /// 指针归面板吗：在面板上、或面板正按着东西（拖滑块、拖标题）。
    /// 正在画面上拖动（裁剪框）时指针划过面板也还是归画面。
    fn tool_wants_pointer(&self) -> bool {
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        self.tool.as_ref().is_some_and(|t| {
            !t.canvas_dragging() && (t.form.captures_mouse() || t.form.contains(x, y))
        })
    }

    /// 指针移动：在面板上就交给面板；否则更新画面上的拖动与光标。
    /// 返回真表示这次移动已处理完（不再去驱动工具栏与图像平移）。
    pub(super) fn tool_pointer_moved(&mut self) -> bool {
        if self.tool.is_none() {
            return false;
        }
        if self.tool_wants_pointer() {
            self.set_cursor_icon(CursorIcon::Default);
            let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
            let Some(tool) = self.tool.as_mut() else {
                return false;
            };
            let ev = tool.form.mouse_move(x, y);
            self.tool_event(ev);
            return true;
        }
        // 指针压在编辑视图的工具栏、状态栏或右边那一列的空白处：不是对着画面，工具不必理会
        // （正在画面上拖着东西时除外：拖出画面一点也还是那一下拖动）
        if self.over_frame(self.cursor) && !self.tool.as_ref().is_some_and(Tool::canvas_dragging) {
            if let Some(tool) = self.tool.as_mut() {
                tool.form.mouse_leave();
            }
            self.set_cursor_icon(CursorIcon::Default);
            return false;
        }
        let (p, view, em) = (self.cursor, self.view, self.em());
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        tool.form.mouse_leave();
        let dragging = tool.canvas_drag(p, &view);
        let icon = tool.cursor(p, &view, em);
        self.set_cursor_icon(icon);
        self.request_redraw();
        dragging
    }

    /// 左键按在面板上：交给面板，返回真表示已处理。
    pub(super) fn tool_form_pressed(&mut self) -> bool {
        if !self.tool_wants_pointer() {
            return false;
        }
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        // 连着按了几下：文字框里双击选词、三击选整行
        let interval = Duration::from_millis(platform::double_click_ms());
        let clicks = self
            .panel_clicks
            .press(Instant::now(), self.cursor, interval);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        // 点之前先看清压着的是什么：文件列表里双击一行就是转到它
        let confirms = clicks >= 2 && tool.double_click_acts(tool.form.part_at(x, y));
        let ev = tool.form.mouse_down_n(x, y, clicks);
        self.tool_event(ev);
        if confirms {
            self.tool_event(Event::Button("go"));
        }
        true
    }

    /// 文字框里拖着选字、指针停在框外不动：隔一小会儿把选区往外延伸一步（指针不动就没有鼠标事件，
    /// 不靠定时器选区就停住了）。条件不成立了（松手、指针回到框里、那边没有字了）就收起定时器。
    pub(super) fn tick_autoscroll(&mut self, now: Instant) {
        if !self.tool.as_ref().is_some_and(|t| t.form.autoscrolling()) {
            self.autoscroll_at = None;
            return;
        }
        let due = *self.autoscroll_at.get_or_insert(now + AUTOSCROLL_EVERY);
        if now < due {
            return;
        }
        self.autoscroll_at = Some(now + AUTOSCROLL_EVERY);
        if self.tool.as_mut().is_some_and(|t| t.form.autoscroll()) {
            self.request_redraw();
        }
    }

    /// 左键按在面板之外的画面上：在画面上交互的工具（裁剪、识别文字）接手，返回真表示已处理。
    pub(super) fn tool_canvas_pressed(&mut self) -> bool {
        if self.tool.is_none() || self.over_frame(self.cursor) {
            return false;
        }
        let (p, view, em) = (self.cursor, self.view, self.em());
        // 连着按了几下：识别文字时双击选词、三击选整行
        let interval = Duration::from_millis(platform::double_click_ms());
        let clicks = self
            .canvas_clicks
            .press(Instant::now(), self.cursor, interval);
        let alt = self.mods.alt_key();
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let taken = tool.canvas_press(p, &view, em, clicks, alt);
        if taken {
            self.request_redraw();
        }
        taken
    }

    /// 左键松开：面板正按着东西或画面上正在拖动时由工具处理，返回真表示已处理。
    pub(super) fn tool_released(&mut self) -> bool {
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        if tool.form.captures_mouse() {
            let ev = tool.form.mouse_up(x, y);
            self.tool_event(ev);
            return true;
        }
        let ended = tool.canvas_release();
        if ended {
            self.request_redraw();
        }
        ended
    }

    /// 滚轮：在面板上就调整面板里的控件，返回真表示已处理（不再缩放图像）。
    pub(super) fn tool_wheel(&mut self, steps: f64) -> bool {
        if !self.tool_wants_pointer() {
            return false;
        }
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let ev = tool.form.wheel(x, y, steps);
        self.tool_event(ev);
        true
    }

    fn tool_event(&mut self, ev: Event) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let size_before = tool.form.min_window();
        match tool.on_event(ev) {
            Outcome::Stay => {}
            Outcome::Close => self.close_tool(),
            Outcome::Apply(op) => {
                self.close_tool();
                self.edit(op);
            }
            Outcome::PickFolder(start) => self.pick_folder(start),
            Outcome::StartConvert {
                id,
                job,
                cancel,
                prefs,
            } => {
                // 下次打开面板还是这些选项
                self.settings.state.convert = prefs;
                self.settings.save_state();
                self.start_convert(id, *job, cancel);
            }
            Outcome::Reveal(path) => platform::reveal_in_file_manager(&path),
            Outcome::SaveTo(choice) => {
                // 下次打开面板还是这些选项
                self.settings.state.export = choice.prefs.clone();
                self.settings.save_state();
                self.ask_save_destination(choice);
            }
            Outcome::Abandon => {
                self.after_save = None;
                self.close_tool();
            }
            Outcome::Rename(name) => self.rename_current_to(&name),
            Outcome::BatchRename(moves) => self.batch_rename_to(moves),
            Outcome::BatchUndo => self.undo_batch_rename(),
            Outcome::Change(ops) => {
                // 面板自己会按写完的结果刷新；这里用不着这份结果
                let _ = self.change_settings(&ops);
            }
            Outcome::Defaults(job) => self.defaults_job(job),
            Outcome::CopyText { text, amount } => self.copy_text(&text, &amount),
            Outcome::SaveText(text) => self.ask_text_destination(text),
            Outcome::Pin(region) => self.pin_region(Some(region)),
            Outcome::Goto(index) => {
                // 换图要先问有没有未保存的修改（要事件循环），留到这一轮事件处理完再做
                self.close_tool();
                self.queued_goto = Some(index);
            }
            Outcome::Run(action) => {
                // 执行命令要事件循环（退出、全屏、弹对话框……），也留到这一轮事件处理完再做；
                // 面板要先收起：命令按“没有面板开着”来判断能不能用，自己也许要开别的面板
                self.close_tool();
                // 记下来供下次排在前面；固定缩放档这类没有命令名可认的不记
                if Action::from_name(action.name()) == Some(action) {
                    self.settings.state.remember_command(action.name());
                    self.settings.save_state();
                }
                self.queued_run = Some(action);
            }
        }
        // 面板的大小变了（设置窗口换页、列表多出一行）：窗口要还放得下它，否则底下的按钮就被截掉了
        if self
            .tool
            .as_ref()
            .is_some_and(|t| t.form.min_window() != size_before)
        {
            self.make_room_for_tool();
        }
        // 选项变了：另存为面板要按新的选项重新量；点了“重新识别”：识别文字面板重新开工
        self.pump_estimate();
        self.pump_ocr();
        self.request_redraw();
    }

    /// 另存为面板有活要去后台量就开工（已经有一次在量就等它回来）。
    fn pump_estimate(&mut self) {
        let Some(request) = self.tool.as_mut().and_then(Tool::next_estimate) else {
            return;
        };
        let ticket = request.ticket;
        let spawned = self
            .jobs
            .spawn("pikna-estimate", move || Finished::Estimate {
                ticket,
                // 编码器出了岔子（panic）也要交回一个结果，否则面板会一直停在“正在计算”
                result: guard::run_fallible("计算保存后的大小", || request.run()),
            });
        if let Err(e) = spawned {
            // 线程都开不出来：让面板直接报告失败。结果已经记下，不会再去重试同一套选项
            self.on_estimate(ticket, Err(format!("无法开始计算：{e}")));
        }
    }

    /// 后台量完了一次：交给面板，并按它此刻的选项看要不要再量。
    pub(super) fn on_estimate(&mut self, ticket: u64, result: Result<Measured, String>) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        if tool.on_estimate(ticket, result) {
            self.pump_estimate();
            self.request_redraw();
        }
    }

    /// 弹出系统的“选择文件夹”对话框；选择在答案回来后交回面板（见 [`App::on_dialog_done`]）。
    fn pick_folder(&mut self, start: Option<PathBuf>) {
        self.ask(Purpose::Folder, Request::Folder { start });
    }

    /// 在后台线程里转换，进展陆续交回主线程（见 [`App::on_convert`]）。
    fn start_convert(&mut self, id: u64, job: batch::Job, cancel: Arc<AtomicBool>) {
        let spawned = self.jobs.spawn_streaming("pikna-convert", move |out| {
            let ran = guard::run("转换", || {
                batch::execute(&job, &cancel, &|event| {
                    out.send(Finished::Convert { id, event });
                });
            });
            // 面板在等“做完了”；批量逻辑本身出了岔子（panic）也要让它收到结局
            if let Err(why) = ran {
                let event = batch::Event::Done(Err(why));
                out.send(Finished::Convert { id, event });
            }
        });
        if let Err(e) = spawned {
            // 线程都开不出来：让面板直接报告失败，别让它一直停在“正在准备”
            self.on_convert(id, batch::Event::Done(Err(format!("无法启动转换：{e}"))));
        }
    }

    /// 后台转换交回一条进展。
    pub(super) fn on_convert(&mut self, id: u64, event: batch::Event) {
        // 一批做完了：磁盘上多了新文件，列表重读一遍，新文件马上就能翻到
        if matches!(event, batch::Event::Done(_)) {
            self.refresh_list();
        }
        if let Some(tool) = self.tool.as_mut() {
            tool.on_convert(id, event);
        }
        self.request_redraw();
    }

    /// 后台有一批转换在做。
    pub(super) fn converting(&self) -> bool {
        self.tool.as_ref().is_some_and(Tool::converting)
    }

    /// 叫停后台的转换（程序要退出时用：先叫停再退，免得退出时白等整批做完）。
    pub(super) fn cancel_convert(&mut self) {
        if let Some(tool) = self.tool.as_mut() {
            tool.cancel_convert();
        }
    }
}

#[cfg(test)]
mod tests;
