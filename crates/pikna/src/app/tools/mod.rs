//! Editing tools: edits with parameters (resize, crop, color, ...) use a form panel.
//! Applying the parameters creates one edit step; while the panel is open the image itself
//! does not change (filters only preview on the canvas). In normal viewing, panels that are
//! adjusted against the picture live in their own small system windows, leaving the image
//! window untouched; in the edit view the same panels are embedded again, normally docked
//! into the right-hand column. Batch conversion is a panel too ([`convert`]), but it does
//! not edit the current picture: it converts a whole folder in the background. Save as
//! ([`export`]) likewise does not edit the picture; it only chooses the format and options,
//! while the canvas previews the compressed result and the real file size.
//!
//! 每个工具是一个小状态机：[`resize`] 这样的子模块负责建表单、响应表单事件，
//! 返回 [`Outcome`]；本模块负责把键盘、鼠标、绘制接到表单上，以及开关面板时的窗口处理。

pub(crate) mod annotate;
mod batch_rename;
mod color_rows;
mod convert;
mod crop;
mod expand;
mod explain;
mod export;
mod files;
mod filter;
mod host;
mod jpeg_rows;
mod ocr;
mod palette;
mod perspective;
mod preview;
mod rename;
mod resize;
pub(super) mod room;
mod rotate;
mod settings;
mod settings_window;
pub(in crate::app) mod tool_window;
mod watermark;
mod watermark_rows;
mod webp_rows;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pikna_raster::{Bitmap, Filter, Fx};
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
use crate::i18n::{tr, tr_fmt};
use crate::jobs::Finished;
use crate::keymap::{self, Trigger};
use crate::picture::Picture;
use crate::platform::{self, Request};
use crate::source::Source;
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
    /// 标注：画笔、文字、箭头、形状或区域马赛克，松手即成为一步编辑。
    Annotate,
    /// 文字水印：文字按九宫格位置叠到整张图上。
    Watermark,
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
    Annotate(Box<annotate::State>),
    Watermark(watermark::State),
    Resize(resize::State),
    Expand(expand::State),
    Rotate(rotate::State),
    Perspective(perspective::State),
    Crop(crop::State),
    Filter(filter::State),
    /// 批量转换的设置、进行中的一批与 watermark 一节的缓存，装箱免得整个枚举都跟着变大。
    Convert(Box<convert::State>),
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
    /// Close the tool in place WITHOUT committing any pending annotation session (`✕` discard).
    Discard,
    /// Nudge the OS cursor by `(dx, dy)` pixels (for fine `W/A/S/D` pixel positioning).
    NudgeCursor(i32, i32),
    /// 关掉面板并执行这步编辑。
    Apply(EditOp),
    /// 弹出系统的“选择文件夹”对话框（从给定位置开始浏览），选完把结果交回面板。
    PickFolder(Option<PathBuf>),
    /// 弹出系统的“打开”对话框挑一个图像文件当水印（从给定位置开始浏览）；
    /// 选好以后上一层在后台解码，结果交回面板（见 [`Tool::image_loaded`]）。
    PickImage(Option<PathBuf>),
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
    /// 把 `target` 改成 `name`（已经查过合不合规矩）：目标是打开面板那一刻定下的文件，
    /// 不随之后的游标与列表漂移。改成了面板就关；没改成，原因交回面板，面板留着。
    Rename {
        target: PathBuf,
        name: String,
    },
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
    /// Copy a composited bitmap directly to the clipboard (used by the annotation bar).
    CopyBitmap(Box<Bitmap>),
    /// Pin a clean bitmap together with its live non-destructive annotation scene.
    PinScene {
        clean: Box<Bitmap>,
        scene: Box<crate::annotate::AnnotationScene>,
    },
    /// Commit the active annotation session and trigger Save immediately.
    SaveAnnotated,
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
        self.paint_overlay(c, em, view, (0, 0));
        self.paint_form(c, text, em, None);
    }

    /// 画出工具在画面上的叠加层（裁剪框、透视校正的四个角、旋转的参考线、识别出的文字框……）。
    /// 编辑视图里它先画，工具栏、状态栏与右边那一列随后不透明地盖上来，叠加层就不会画到栏上。
    /// `cursor` 是此刻指针在窗口里的位置：标注的笔刷圈跟着它走。
    pub(super) fn paint_overlay(
        &mut self,
        c: &mut Canvas,
        em: u32,
        view: &View,
        cursor: (i32, i32),
    ) {
        match &mut self.state {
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
            State::Annotate(s) => s.paint(c, view, &self.form, cursor),
            State::Watermark(s) => s.paint(c, view, &self.form),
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

    /// Context-sensitive shortcut hints shown in the bottom-left overlay card while
    /// an interactive canvas tool is active (#84).
    pub(super) fn mode_hints(&self) -> Option<(String, Vec<crate::ui::hints::HintItem>)> {
        use crate::ui::hints::HintItem;
        match &self.state {
            State::Annotate(s) => Some((tr("标注快捷键").into(), s.mode_hints())),
            State::Crop(_) => Some((
                tr("裁剪快捷键").into(),
                vec![
                    HintItem::new(tr("拖动"), tr("框选/调边")),
                    HintItem::new("Shift", tr("锁定比例")),
                    HintItem::new("Enter", tr("应用")),
                    HintItem::new("Esc", tr("取消")),
                ],
            )),
            State::Perspective(_) => Some((
                tr("透视校正快捷键").into(),
                vec![
                    HintItem::new(tr("拖四角"), tr("对齐角点")),
                    HintItem::new("Enter", tr("应用")),
                    HintItem::new("Esc", tr("取消")),
                ],
            )),
            State::Rotate(_) => Some((
                tr("旋转快捷键").into(),
                vec![
                    HintItem::new(tr("方向键 / 滚轮"), tr("微调角度")),
                    HintItem::new("Enter", tr("应用")),
                    HintItem::new("Esc", tr("取消")),
                ],
            )),
            _ => None,
        }
    }

    /// 编辑视图里这块面板钉在窗口右边那一列上：它是对着这张图调的（改图的、另存为、识别文字），
    /// 要边看图边调。转换、改名、文件列表、命令面板、设置与画面无关，仍浮在窗口正中。
    pub(super) fn docks(&self) -> bool {
        self.edits_picture() || self.needs_picture()
    }

    fn on_event(&mut self, ev: Event) -> Outcome {
        match &mut self.state {
            State::Annotate(s) => s.on_event(&mut self.form, ev),
            State::Watermark(s) => s.on_event(&mut self.form, ev),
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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

    /// Whether the tool is adjusted while looking at the picture. These panels either
    /// dock into the edit view or live in their own window, so the canvas stays visible.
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Rotate(_)
            | State::Perspective(_)
            | State::Crop(_)
            | State::Filter(_)
            | State::Export(_)
            | State::Ocr(_) => true,
        }
    }

    /// Whether this panel lives in its own small system window rather than inside the
    /// image window. Picture-adjacent tools do in normal viewing mode. In the edit view
    /// they are embedded again — docked into the right-hand column normally, or floating
    /// inside the image window when the user has disabled docking. Panels that do not
    /// need the picture stay embedded: they never caused the sideways growth.
    pub(super) fn uses_own_window(&self, edit_view: bool) -> bool {
        self.needs_picture() && !edit_view
    }

    /// 面板要不要无边框的紧凑条形态（不要系统标题栏，点空白处拖动）：目前只有标注工具条
    /// 是这种形态——它本身已经带着关闭格，而且越不像对话框越顺手。
    pub(super) fn wants_frameless(&self) -> bool {
        matches!(self.state, State::Annotate(_))
    }

    /// 面板里正调着的滤镜：开着“预览”、而且真会改动图像时有值，画面上就按它显示效果。
    pub(super) fn preview_fx(&self) -> Option<Fx> {
        match &self.state {
            State::Filter(s) => s.preview(&self.form),
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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

    /// 画面上该换着显示的整张图：另存为面板里“压缩之后的样子”，或重新编辑标注时的无标注底图。
    pub(super) fn preview_picture(&self) -> Option<&Picture> {
        match &self.state {
            State::Annotate(s) => s.preview_picture(),
            State::Export(s) => s.preview(&self.form),
            State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
    #[cfg(test)]
    fn canvas_press(&mut self, p: (f64, f64), view: &View, em: u32, clicks: u8, alt: bool) -> bool {
        self.canvas_press_with(
            p,
            view,
            em,
            clicks,
            alt,
            crate::annotate::GestureMods::default(),
        )
    }

    fn canvas_press_with(
        &mut self,
        p: (f64, f64),
        view: &View,
        em: u32,
        clicks: u8,
        alt: bool,
        mods: crate::annotate::GestureMods,
    ) -> bool {
        match &mut self.state {
            State::Watermark(_)
            | State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Annotate(s) => s.press(p, view, mods, u32::from(clicks), &mut self.form),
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
    #[cfg(test)]
    fn canvas_drag(&mut self, p: (f64, f64), view: &View) -> bool {
        self.canvas_drag_with(p, view, crate::annotate::GestureMods::default())
    }

    fn canvas_drag_with(
        &mut self,
        p: (f64, f64),
        view: &View,
        mods: crate::annotate::GestureMods,
    ) -> bool {
        match &mut self.state {
            State::Watermark(_)
            | State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Annotate(s) => s.drag_to(p, view, mods),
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
            State::Watermark(_)
            | State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Annotate(s) => s.release(&mut self.form),
            State::Rotate(s) => s.release(&mut self.form),
            State::Perspective(s) => s.release(),
            State::Filter(s) => s.release(),
            State::Ocr(s) => s.release(&mut self.form),
            State::Crop(s) => s.release(&mut self.form),
        }
    }

    /// 水印面板要的图片在后台解码好了（或失败了）：路径、名字与预乘位图的第一帧，或失败原因。
    /// 面板已经关了、或不是水印面板在等，结果直接丢掉。
    pub(super) fn image_loaded(&mut self, result: Result<(PathBuf, String, Bitmap), String>) {
        match &mut self.state {
            State::Watermark(s) => s.image_loaded(&mut self.form, result),
            State::Convert(s) => s.image_loaded(&mut self.form, result),
            _ => {}
        }
    }

    /// 面板开出来的时候要不要载回上次那张图片水印（批量转换的水印记忆；别的工具没有）。
    /// 宿主在面板装好后据此启动后台解码，结果走 [`Tool::image_loaded`] 回来。
    pub(super) fn watermark_reload(&self) -> Option<PathBuf> {
        match &self.state {
            State::Convert(s) => s.watermark_reload(),
            _ => None,
        }
    }

    pub(super) fn canvas_dragging(&self) -> bool {
        match &self.state {
            State::Watermark(_)
            | State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => false,
            State::Annotate(s) => s.dragging(),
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
            State::Watermark(_)
            | State::Resize(_)
            | State::Expand(_)
            | State::Convert(_)
            | State::Export(_)
            | State::Rename(_)
            | State::BatchRename(_)
            | State::Files(_)
            | State::Palette(_)
            | State::Settings(_) => CursorIcon::Default,
            State::Annotate(s) => s.cursor(p, view),
            State::Rotate(_) => CursorIcon::Crosshair,
            State::Perspective(s) => s.cursor(p, view, em),
            State::Filter(s) => s.cursor(p, view),
            State::Ocr(s) => s.cursor(p, view),
            State::Crop(s) => s.cursor(p, view, em),
        }
    }

    /// 标注开着且当前是画笔/记号笔/橡皮擦/取色放大镜：指针移动要重画。
    pub(super) fn annotate_ring_tracks_cursor(&self) -> bool {
        match &self.state {
            State::Annotate(s) => s.ring_visible(),
            _ => false,
        }
    }

    /// Forward current modifier state (`Alt` / `Shift`) for pixel-grid loupe preview.
    pub(super) fn annotate_set_mods(&mut self, alt: bool, shift: bool, space: bool) {
        if let State::Annotate(s) = &mut self.state {
            s.set_live_mods(alt, shift, space);
        }
    }

    /// Whether the annotation eyedropper color sampler is currently armed.
    #[cfg(test)]
    pub(super) fn annotate_eyedropper_active(&self) -> bool {
        matches!(&self.state, State::Annotate(s) if s.eyedropper_active())
    }

    /// Pass whether `Ctrl`/`Cmd` is held for forced shadow export (`Ctrl+Click` on Copy/Save/Pin).
    pub(super) fn annotate_set_export_shadow(&mut self, on: bool) {
        if let State::Annotate(s) = &mut self.state {
            s.set_export_shadow(on);
        }
    }

    /// Wheel handler supporting `Shift+Wheel` symmetric scaling of the selected annotation.
    pub(super) fn annotate_wheel_with(&mut self, steps: f64, shift: bool) -> bool {
        let State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.wheel_with(steps, shift, &mut self.form);
        true
    }

    /// Hover-open/close state for the `⋮` OutputMenu popup.
    pub(in crate::app) fn annotate_hover_more(&mut self, open: bool) {
        if let State::Annotate(s) = &mut self.state {
            s.set_more_hovered(open, &mut self.form);
        }
    }

    pub(in crate::app) fn annotate_more_is_hover_open(&self) -> bool {
        matches!(&self.state, State::Annotate(s) if s.more_is_hover_open())
    }

    pub(in crate::app) fn annotate_output_menu_open(&self) -> bool {
        matches!(&self.state, State::Annotate(s) if s.output_menu_open())
    }

    /// Enable or disable split two-window strip mode (Row 1 in `ToolWindow`, Row 2 in `ToolSubWindow`).
    pub(in crate::app) fn set_split_strip(&mut self, on: bool) {
        if let State::Annotate(s) = &mut self.state {
            s.set_split_strip(on, &mut self.form);
        }
    }

    /// Detached Row 2 sub-bar form when floating in split mode with an active tool selected.
    pub(in crate::app) fn annotate_sub_form(&self) -> Option<&Form> {
        match &self.state {
            State::Annotate(s) => s.sub_form_visible(),
            _ => None,
        }
    }

    /// Mutable access to the detached Row 2 sub-bar form when visible.
    pub(in crate::app) fn annotate_sub_form_mut(&mut self) -> Option<&mut Form> {
        match &mut self.state {
            State::Annotate(s) => s.sub_form_visible_mut(),
            _ => None,
        }
    }

    /// Open a split-popover toggle's configuration menu directly (bottom-right `▾` or right-click).
    pub(in crate::app) fn annotate_open_split_popover(&mut self, id: &'static str) -> bool {
        match &mut self.state {
            State::Annotate(s) => s.open_split_popover(id, &mut self.form),
            _ => false,
        }
    }

    pub(super) fn take_session_edit_with_shadow(&mut self, force_shadow: bool) -> Option<EditOp> {
        match &mut self.state {
            State::Annotate(s) => s.take_flattened_with_shadow(force_shadow),
            _ => None,
        }
    }

    /// 系统的“选择文件夹”对话框交回了结果（`None` 是取消）。
    pub(super) fn folder_picked(&mut self, picked: Option<PathBuf>) {
        match &mut self.state {
            State::Convert(s) => s.folder_picked(&mut self.form, picked),
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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

    /// 驱动一个表单事件（只有测试用；生产路径是宿主的 `tool_event`）。
    #[cfg(test)]
    pub(in crate::app::tools) fn on_event_for_test(&mut self, ev: Event) {
        self.on_event(ev);
    }

    /// 这是标注面板时取出它的状态（只有测试要核对面板与会话的同步）。
    #[cfg(test)]
    pub(in crate::app::tools) fn as_annotate(&self) -> Option<&annotate::State> {
        match &self.state {
            State::Annotate(s) => Some(s),
            _ => None,
        }
    }

    /// 这是设置窗口：取出它的状态与表单。
    fn as_settings(&mut self) -> Option<(&mut settings::State, &mut Form)> {
        match &mut self.state {
            State::Settings(s) => Some((s.as_mut(), &mut self.form)),
            State::Annotate(_)
            | State::Watermark(_)
            | State::Resize(_)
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

/// 重采样算法在“算法”选项里的名字（缩放、旋转、透视共用）。
fn filter_label(filter: Filter) -> &'static str {
    match filter {
        Filter::Nearest => tr("最近邻"),
        Filter::Bilinear => tr("双线性"),
        Filter::Bicubic => tr("双三次"),
        Filter::Lanczos => "Lanczos",
    }
}
/// Parse `#rrggbb` (the `#` optional, either case) into an opaque color; `None` when it
/// does not look like one. Lenient by design: half-typed input must not clobber the last
/// valid custom color (annotation/watermark panels, issue #67 D4).
pub(super) fn parse_hex_color(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(hex, 16)
            .ok()
            .map(|rgb| 0xFF00_0000 | rgb)
    } else {
        None
    }
}

/// Render an opaque color as six lowercase hex digits (`rrggbb`): how the custom-color
/// input box is prefilled and refilled.
pub(super) fn hex_digits_of(color: u32) -> String {
    format!("{:06x}", color & 0x00FF_FFFF)
}

/// 窗口系统的按键换成表单认得的按键；表单用不到的键返回 `None`。
pub(crate) fn form_key(key: &Key) -> Option<form::Key> {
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
pub(crate) fn form_mods(shift: bool, ctrl: bool, alt: bool, logo: bool, mac: bool) -> form::Mods {
    let command = mac && logo;
    form::Mods {
        shift,
        ctrl: (ctrl && !alt) || command,
        alt: (alt && !ctrl) || (logo && !command),
    }
}

#[cfg(test)]
mod tests;
