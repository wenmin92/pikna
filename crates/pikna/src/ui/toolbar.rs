//! 自动隐藏的工具栏：指针碰到窗口顶边才从上方露出来（沿用 Vieas 的习惯：平时整个窗口都留给画面）。
//!
//! 本模块只管布局、命中测试与绘制；显示/隐藏的时机与按钮的动作由 `app` 决定。

use std::collections::HashMap;
use std::rc::Rc;

use super::canvas::Canvas;
use super::icons::{self, Icon};
use super::text::Text;
use crate::folder::{Order, SortKey};
use crate::i18n::{n_, Msg};

/// 用户能触发的一件事：工具栏按钮、右键菜单项与快捷键最终都落到某个动作上。
/// 动作在配置文件里的名字见 `app::keymap`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Prev,
    Next,
    /// 跳到第一张、最后一张。没有工具栏按钮。
    First,
    Last,
    /// 跳到上一个、下一个同级的文件夹（跳过没有图像的），打开它的第一张；眼前是压缩包时，
    /// 在同一个文件夹里的压缩包之间跳。没有工具栏按钮，只出现在右键菜单与快捷键里。
    PrevFolder,
    NextFolder,
    /// 文件列表：列出当前文件夹（或压缩包）里的全部图像，按名字筛，选一张转到它。
    /// 工具栏上有“列表”按钮。
    FileList,
    ZoomOut,
    ZoomIn,
    Fit,
    Actual,
    /// 适应宽度：宽刚好占满窗口（窗口随图走时是屏幕的工作区），长图往下拖着看。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    FitWidth,
    /// 适应高度：高刚好占满窗口，宽图往右拖着看。没有工具栏按钮。
    FitHeight,
    /// 填满窗口：缩到把窗口盖满、不留空白，图的一条轴会超出去。没有工具栏按钮。
    Fill,
    /// 键盘平移：图比窗口大时往左、右、上、下看一段（窗口宽或高的十分之一），长按连续滚动；
    /// 没超出窗口的方向不动。没有工具栏按钮，也不在右键菜单里，只有快捷键。
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
    /// 一口气平移到最左、最右、最上、最下：长图从头看起、看到结尾。同样只有快捷键。
    PanToLeft,
    PanToRight,
    PanToTop,
    PanToBottom,
    /// 缩放到固定的一档（25%、50%、100%、200%、400%、800%，[`crate::view::ZOOM_PRESETS`]
    /// 里的第几档）。只出现在右键菜单“视图 → 缩放到”里，没有配置里的名字。
    ZoomTo(u8),
    /// 取色：开着时指针下那一点的颜色显示在信息条里，点一下复制它的颜色值；再按一次或按 Esc 退出。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    PickColor,
    /// 颜色通道：依次只看红、绿、蓝（图有透明度再加一档透明度），再按一次回到彩色；
    /// 只是换个看法，不改图。没有工具栏按钮，只出现在右键菜单与快捷键里。
    ChannelNext,
    /// 倒着切通道。没有工具栏按钮，也不在右键菜单里，只有快捷键。
    ChannelPrev,
    Open,
    /// 新窗口：再开一个 pikna 窗口，打开眼前这张图所在的文件夹（开着单实例时也不交给已经开着的窗口），
    /// 两边各看各的。没有工具栏按钮，只出现在右键菜单与快捷键里。
    NewWindow,
    /// 从剪贴板打开：里面是文件（文件管理器里复制的）就打开它，是图像（截图、网页上“复制图片”）
    /// 就当作一张没有文件的图来看。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Paste,
    /// 另存为：转换格式、保存编辑结果。
    Save,
    /// 覆盖保存：把改过的图写回原文件，格式、质量等照另存为面板上次的选项；
    /// 原文件先放进回收站，留条后路。没有工具栏按钮，只出现在右键菜单与快捷键里。
    SaveOver,
    /// 批量转换：把当前文件夹（或压缩包）里的全部图像转成别的格式。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Convert,
    /// 识别文字：认出当前图像（含还没保存的修改）里的文字，在图上框出每一行，选好复制或存成文本。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Ocr,
    /// 贴图：把正在看的图（裁剪面板开着又框了选区时是选区）钉在屏幕最上层，位置与大小都是它此刻的样子，
    /// 可以拖到别处、缩放、调不透明度，边做事边对照。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Pin,
    /// 把剪贴板里的图（截图、复制的图像文件）钉在屏幕最上层。同样没有工具栏按钮。
    PinClipboard,
    /// 旋转、翻转：没有工具栏按钮，只出现在右键菜单与快捷键里。
    RotateLeft,
    RotateRight,
    FlipH,
    FlipV,
    /// 任意角度旋转：打开面板调角度、画布与空白处的填法，画面上实时预览。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    RotateAny,
    /// 透视校正：打开面板，拖图上的四个角把拍歪的建筑、文档拉正，画面上实时预览。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Perspective,
    /// 裁剪、缩放与扩展画布：打开面板调参数。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Crop,
    Resize,
    Expand,
    /// 色彩校正、色阶、明暗域、色彩平衡、模糊、锐化、马赛克、色调分离，以及降噪、柔焦、扩散、油画、
    /// 颜色滤镜、替换颜色：打开面板调参数，画面上实时预览。同样没有工具栏按钮。
    Adjust,
    Levels,
    Tone,
    Balance,
    Blur,
    Sharpen,
    Mosaic,
    Posterize,
    Denoise,
    SoftFocus,
    Diffuse,
    OilPaint,
    ColorFilter,
    ReplaceColor,
    /// 没有参数的效果：菜单里一点就生效。
    Grayscale,
    Sepia,
    Invert,
    Emboss,
    Edges,
    Equalize,
    /// 自动色阶：红、绿、蓝各自把最暗与最亮的 0.5% 以外的范围拉满，一点即用。
    AutoLevels,
    Undo,
    Redo,
    Info,
    /// 详细信息面板：EXIF（相机、拍摄参数、GPS）、色彩配置，以及文件里夹带的文字。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Exif,
    /// 缩略图条：窗口底部一排缩略图，点哪张看哪张，在条上滚滚轮是翻页。窗口随之长高一条，图在屏幕上不动。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Strip,
    /// 画廊：整个窗口排成一面缩略图墙，方向键选、回车或点一下打开，Esc 回到看图。窗口小了会先撑大，
    /// 关掉时缩回。开着时对着画面的操作都停用，删除、属性、复制路径这类文件类命令改对着选中的那一格
    /// （见 [`Action::in_gallery`]）。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Gallery,
    Fullscreen,
    /// 幻灯片：隔几秒自动翻页，开始时进入全屏。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Slideshow,
    /// 动画（GIF、WebP……）暂停与继续播放，以及一帧一帧地看（看帧就是停下来看，会暂停）。
    /// 没有工具栏按钮，暂停出现在右键菜单里，逐帧只有快捷键。
    Pause,
    FramePrev,
    FrameNext,
    /// 导出全部帧：问一个文件夹，把动画的每一帧各存成一个 PNG，放进它里面新建的“名字-frames”文件夹。
    /// 只有会自己播放的动画用得上；多页文档的页用批量转换导出（页码写 `all`）。
    /// 没有工具栏按钮，只出现在右键菜单里，也可以绑键。
    ExportFrames,
    /// 窗口置顶（总在别的窗口前面）。同样没有工具栏按钮。
    OnTop,
    /// 把当前图像（含还没保存的修改）放进剪贴板。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Copy,
    /// 把当前文件放进剪贴板，像在文件管理器里复制一样。同样没有工具栏按钮。
    CopyFile,
    /// 剪切当前文件：放进剪贴板并标明“移动”，到文件管理器里粘贴时才真的把它搬过去，
    /// 这里不动文件（macOS 的访达没有剪切，放进去的是复制，到目的地按 Option+Command+V 才是移动）。
    /// 同样没有工具栏按钮。
    CutFile,
    /// 把当前文件的路径（文字）放进剪贴板。同样没有工具栏按钮。
    CopyPath,
    /// 在文件管理器里显示当前文件。没有工具栏按钮，只出现在右键菜单里。
    Reveal,
    /// 打开系统自带的文件属性窗口（Windows 的“属性”、macOS 访达的“显示简介”、Linux 文件管理器的属性）。
    /// 压缩包里的图看的是压缩包本身。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Properties,
    /// 重新载入：重新读一遍文件夹，再从文件里重新解码眼前这一张（文件在别处改过、
    /// 文件夹里多了或少了文件之后用）；没存的修改会被放弃，所以要先问一声。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Reload,
    /// 把窗口挪到屏幕工作区的正中。同样没有工具栏按钮。
    CenterWindow,
    /// 把当前图像设为桌面壁纸。没有工具栏按钮，只出现在右键菜单里。
    Wallpaper,
    /// 打印当前图像（含还没保存的修改）：Windows 打开系统的“打印图片”向导，
    /// 其他系统送到默认打印机。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Print,
    /// 翻页的顺序：按名称、修改时间、大小、扩展名、创建时间、拍摄日期排，随机洗牌，以及倒序。没有工具栏按钮，
    /// 只出现在右键菜单“翻页 → 排序”里。
    SortName,
    SortDate,
    SortSize,
    SortExt,
    SortCreated,
    /// 拍摄日期（EXIF 的拍摄时间）：日期要到后台去读，读好了才排得准；没有日期的排在最后。
    SortTaken,
    /// 随机：每选一次重新洗牌。
    SortRandom,
    SortReverse,
    /// 删除当前文件（放进回收站）。没有工具栏按钮：删东西的按钮不该离鼠标那么近。
    Delete,
    /// 给当前文件改名：打开一个面板，在文件夹里直接改。没有工具栏按钮，只出现在右键菜单与快捷键里。
    Rename,
    /// 批量重命名：按一条规则（名字模板、查找替换、序号、扩展名大小写）给这个文件夹里的全部图像改名，
    /// 改之前先预览，永不覆盖别的文件，改完可以撤销。没有工具栏按钮，只出现在右键菜单与快捷键里。
    BatchRename,
    Close,
    /// “后退一步”：全屏时退出全屏，不在全屏时退出程序（Esc 与双击的默认动作）。
    Escape,
    /// 在光标处弹出右键菜单（鼠标右键、菜单键的默认动作）。
    ShowMenu,
    /// 设置窗口：在窗口里改配置文件里的设置、快捷键与外部工具（和命令行 `pikna config` 改的是同一份文件）。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Settings,
    /// 操作一览：把现在生效的快捷键与鼠标操作列成一页，给新用户看（第一次启动时自己弹出一次）。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Help,
    /// 命令面板：把全部命令列成一张表，键入几个字就筛，回车执行（和 VS Code、Windows Terminal 里的一样）。
    /// 没有工具栏按钮，只出现在右键菜单与快捷键里。
    Palette,
    /// 用系统的文本编辑器打开配置文件（没有就先建一份带说明的）。
    EditConfig,
    /// 登记为默认看图软件（macOS 上是说明在访达里怎么设）。没有工具栏按钮，只出现在右键菜单里。
    SetDefault,
    /// 编辑视图：工具栏换成编辑用的那一套（撤销与重做、变换、调色、滤镜，随时能对比原图）。
    /// 再按一次回到看图。
    EditView,
    /// 对比：这张图 → 另一幅（原图，定着参照时是参照图）→ 左右分屏（中间的线可以拖）→ 差异，轮流切换。
    Compare,
    /// 把眼前这张图定为对比参照：翻到别的图上也留着，拿它去比各张图。没有工具栏按钮。
    SetReference,
    /// 取消对比参照，以后又只和改动之前的原图比。没有工具栏按钮。
    ClearReference,
    /// 挑一个图像文件定为对比参照，立刻左右分屏对比。没有工具栏按钮。
    CompareWith,
    /// 编辑视图工具栏上的下拉菜单（第 n 个，从 0 数起）。只出现在工具栏上，没有名字，不能绑键。
    EditMenu(u8),
    /// 启动第 n 个外部工具（从 0 数起）。
    Tool(u8),
}

impl Action {
    /// 这个动作是对着当前这张图改的（做一步编辑、开编辑面板、撤销重做）。
    /// 编辑视图里改图的面板开着时点这样的按钮，会先收起面板再做新的，不必先去点“取消”。
    pub fn edits_picture(self) -> bool {
        match self {
            Action::RotateLeft
            | Action::RotateRight
            | Action::FlipH
            | Action::FlipV
            | Action::RotateAny
            | Action::Perspective
            | Action::Crop
            | Action::Resize
            | Action::Expand
            | Action::Adjust
            | Action::Levels
            | Action::Tone
            | Action::Balance
            | Action::Blur
            | Action::Sharpen
            | Action::Mosaic
            | Action::Posterize
            | Action::Denoise
            | Action::SoftFocus
            | Action::Diffuse
            | Action::OilPaint
            | Action::ColorFilter
            | Action::ReplaceColor
            | Action::Grayscale
            | Action::Sepia
            | Action::Invert
            | Action::Emboss
            | Action::Edges
            | Action::Equalize
            | Action::AutoLevels
            | Action::Undo
            | Action::Redo => true,
            Action::Prev
            | Action::Next
            | Action::First
            | Action::Last
            | Action::PrevFolder
            | Action::NextFolder
            | Action::FileList
            | Action::ZoomOut
            | Action::ZoomIn
            | Action::Fit
            | Action::Actual
            | Action::FitWidth
            | Action::FitHeight
            | Action::Fill
            | Action::PanLeft
            | Action::PanRight
            | Action::PanUp
            | Action::PanDown
            | Action::PanToLeft
            | Action::PanToRight
            | Action::PanToTop
            | Action::PanToBottom
            | Action::ZoomTo(_)
            | Action::PickColor
            | Action::ChannelNext
            | Action::ChannelPrev
            | Action::Open
            | Action::NewWindow
            | Action::Paste
            | Action::Save
            | Action::SaveOver
            | Action::Convert
            | Action::Ocr
            | Action::Pin
            | Action::PinClipboard
            | Action::Info
            | Action::Exif
            | Action::Strip
            | Action::Gallery
            | Action::Fullscreen
            | Action::Slideshow
            | Action::Pause
            | Action::FramePrev
            | Action::FrameNext
            | Action::ExportFrames
            | Action::OnTop
            | Action::Copy
            | Action::CopyFile
            | Action::CutFile
            | Action::CopyPath
            | Action::Reveal
            | Action::Properties
            | Action::Reload
            | Action::CenterWindow
            | Action::Wallpaper
            | Action::Print
            | Action::SortName
            | Action::SortDate
            | Action::SortSize
            | Action::SortExt
            | Action::SortCreated
            | Action::SortTaken
            | Action::SortRandom
            | Action::SortReverse
            | Action::Delete
            | Action::Rename
            | Action::BatchRename
            | Action::Close
            | Action::Escape
            | Action::ShowMenu
            | Action::Settings
            | Action::Help
            | Action::Palette
            | Action::EditConfig
            | Action::SetDefault
            | Action::EditView
            | Action::Compare
            | Action::SetReference
            | Action::ClearReference
            | Action::CompareWith
            // 下拉菜单自己不改图：选中的那一项才改，到时候再收起面板
            | Action::EditMenu(_)
            | Action::Tool(_) => false,
        }
    }

    /// 画廊开着时还能用的动作：开关本身、退出、窗口的摆放、弹出菜单、设置与命令面板这些和“这一张”无关的，
    /// 换排序（画廊里选中的那一张跟着文件走），“放大”“缩小”（这时调的是缩略图的大小，不是画面），
    /// 还有只要有个文件路径就能做的文件类命令：删除、在文件管理器里显示、属性、复制路径、复制与剪切文件——
    /// 这时它们对着的是选中的那一格（摆在眼前、带着亮框），不是看不见的那张图（见 `App::file_target`）。
    /// 别的一概停用：画廊盖住了画面，对着看不见的那张图改、存、复制像素，一不留神就出事。
    pub fn in_gallery(self) -> bool {
        matches!(
            self,
            Action::Gallery
                | Action::ZoomIn
                | Action::ZoomOut
                | Action::Escape
                | Action::Close
                | Action::Fullscreen
                | Action::OnTop
                | Action::CenterWindow
                | Action::ShowMenu
                | Action::Palette
                | Action::Settings
                | Action::EditConfig
                | Action::Delete
                | Action::Reveal
                | Action::Properties
                | Action::CopyPath
                | Action::CopyFile
                | Action::CutFile
                | Action::SortName
                | Action::SortDate
                | Action::SortSize
                | Action::SortExt
                | Action::SortCreated
                | Action::SortTaken
                | Action::SortRandom
                | Action::SortReverse
        )
    }
}

#[derive(Clone, Copy)]
enum Face {
    Icon(Icon),
    Label(Msg),
    /// 点开下拉菜单的按钮：文字加一个小三角。
    Menu(Msg),
}

/// 工具栏有两套按钮：平时看图用的，和编辑视图里编辑用的。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bar {
    #[default]
    View,
    Edit,
}

impl Bar {
    /// 从左到右的按钮，以及单独靠右的最后一个。
    fn buttons(self) -> (&'static [(Action, Face)], (Action, Face)) {
        match self {
            Bar::View => (BUTTONS, CLOSE),
            Bar::Edit => (EDIT_BUTTONS, EDIT_BACK),
        }
    }
}

/// 从左到右的按钮；关闭按钮单独靠右。
const BUTTONS: &[(Action, Face)] = &[
    (Action::Prev, Face::Icon(Icon::Prev)),
    (Action::Next, Face::Icon(Icon::Next)),
    (Action::ZoomOut, Face::Icon(Icon::ZoomOut)),
    (Action::ZoomIn, Face::Icon(Icon::ZoomIn)),
    (Action::Fit, Face::Icon(Icon::Fit)),
    (Action::Actual, Face::Label(n_("1:1"))),
    (Action::Open, Face::Icon(Icon::Open)),
    (Action::FileList, Face::Label(n_("列表"))),
    (Action::Save, Face::Icon(Icon::Save)),
    (Action::EditView, Face::Icon(Icon::Edit)),
    (Action::Info, Face::Icon(Icon::Info)),
    (Action::Fullscreen, Face::Icon(Icon::Fullscreen)),
];
const CLOSE: (Action, Face) = (Action::Close, Face::Icon(Icon::Close));

/// 编辑视图的按钮：窗口窄了从右往左丢，所以最要紧的排在前面（撤销重做、对比、常用变换）。
/// “返回”单独靠右。
const EDIT_BUTTONS: &[(Action, Face)] = &[
    (Action::Undo, Face::Icon(Icon::Undo)),
    (Action::Redo, Face::Icon(Icon::Redo)),
    (Action::Compare, Face::Label(n_("对比"))),
    (Action::EditMenu(0), Face::Menu(n_("旋转"))),
    (Action::Crop, Face::Label(n_("裁剪"))),
    (Action::Resize, Face::Label(n_("缩放"))),
    (Action::Expand, Face::Label(n_("画布"))),
    (Action::EditMenu(1), Face::Menu(n_("调色"))),
    (Action::EditMenu(2), Face::Menu(n_("滤镜"))),
    (Action::Save, Face::Icon(Icon::Save)),
];
const EDIT_BACK: (Action, Face) = (Action::EditView, Face::Label(n_("返回")));

const BAR_BG: u32 = 0xEB1E1E1E;
const HOVER_BG: u32 = 0xFF3E3E3E;
const PRESSED_BG: u32 = 0xFF565656;
const CLOSE_HOVER_BG: u32 = 0xFFC42B1C;
const ICON: u32 = 0xFFEDEDED;
const ICON_DISABLED: u32 = 0xFF6E6E6E;
const ICON_ACTIVE: u32 = 0xFF8AB4F8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub action: Action,
    pub x: i32,
    pub w: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub bar_h: i32,
    pub cells: Vec<Cell>,
}

impl Layout {
    /// 条内某点命中的按钮。
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        if y < 0 || y >= self.bar_h {
            return None;
        }
        self.cells
            .iter()
            .find(|c| x >= c.x && x < c.x + c.w)
            .map(|c| c.action)
    }

    /// 点在工具栏条内（含没有按钮的空白处）。
    pub fn contains(&self, y: i32) -> bool {
        (0..self.bar_h).contains(&y)
    }
}

/// 工具栏的高度（也是按钮的边长）。
pub fn bar_height(em: u32) -> i32 {
    (em as f32 * 2.6).round() as i32
}

/// 指针离顶边多近才弹出工具栏。
pub fn hot_zone(em: u32) -> i32 {
    (em as f32 * 0.7).round().max(4.0) as i32
}

/// 文字按钮的宽度估算：汉字等宽，占一个字号；西文与数字约六成。
/// 排布不去量真正的字形（没有字体时也排得出来，测试也不依赖字体）。
fn label_width(label: &str, em: u32) -> i32 {
    let units: f32 = label
        .chars()
        .map(|c| if c.is_ascii() { 0.6 } else { 1.0 })
        .sum();
    (units * em as f32).ceil() as i32
}

/// 一个按钮占的宽度：图标按钮是个正方形，文字按钮按字数加左右留白，下拉按钮再加三角的位置。
fn cell_width(face: Face, em: u32) -> i32 {
    let pad = (em as f32 * 1.4).round() as i32;
    match face {
        Face::Icon(_) => bar_height(em),
        Face::Label(s) => label_width(s.tr(), em) + pad,
        Face::Menu(s) => label_width(s.tr(), em) + pad + arrow_room(em),
    }
}

/// 下拉按钮里，文字右边留给小三角（含它与文字的间隔）的宽度。
fn arrow_room(em: u32) -> i32 {
    let (half, gap) = arrow_metrics(em);
    gap + 2 * half + 1
}

/// `bar` 这一套按钮一个不丢地排下需要的宽度：常驻在窗口顶上的编辑工具栏，窗口至少要这么宽。
pub fn bar_width(bar: Bar, em: u32) -> i32 {
    let (buttons, last) = bar.buttons();
    buttons
        .iter()
        .chain(std::iter::once(&last))
        .map(|(_, face)| cell_width(*face, em))
        .sum()
}

/// 窗口宽 `width` 时看图工具栏的排布：放不下的按钮从右往左丢弃，关闭按钮始终保留（窗口够宽时）。
/// 程序里按当前是哪一套按钮走 [`layout_for`]；这个是测试里省事的写法。
#[cfg(test)]
pub fn layout(width: i32, em: u32) -> Layout {
    layout_for(Bar::View, width, em)
}

/// 窗口宽 `width` 时 `bar` 这一套按钮的排布：放不下的按钮从右往左丢弃，
/// 最右边那个（看图时是关闭，编辑视图里是返回）始终保留（窗口够宽时）。
pub fn layout_for(bar: Bar, width: i32, em: u32) -> Layout {
    let bar_h = bar_height(em);
    let (buttons, last) = bar.buttons();
    let last_w = cell_width(last.1, em);
    let mut cells = Vec::new();
    if width < last_w {
        return Layout { bar_h, cells };
    }
    let last_x = width - last_w;
    let mut x = 0;
    for (action, face) in buttons {
        let w = cell_width(*face, em);
        if x + w > last_x {
            break;
        }
        cells.push(Cell {
            action: *action,
            x,
            w,
        });
        x += w;
    }
    cells.push(Cell {
        action: last.0,
        x: last_x,
        w: last_w,
    });
    Layout { bar_h, cells }
}

/// 绘制时需要的状态；也决定哪些动作当前可用（工具栏与右键菜单共用）。
#[derive(Clone, Copy, Default)]
pub struct Look {
    pub hover: Option<Action>,
    pub pressed: Option<Action>,
    /// 信息条常驻中（“信息”按钮高亮）。
    pub info_on: bool,
    /// 详细信息面板开着。
    pub exif_on: bool,
    /// 操作一览开着。
    pub help_on: bool,
    /// 缩略图条开着（菜单上打勾）。
    pub strip_on: bool,
    /// 画廊开着（菜单上打勾）：只有 [`Action::in_gallery`] 的动作还能用。
    pub gallery_on: bool,
    /// 全屏中（“全屏”按钮高亮）。
    pub fullscreen_on: bool,
    /// 幻灯片播放中。
    pub slideshow_on: bool,
    /// 眼前不止一帧：多帧的动画或多页的文档（`paged`）；以及用户把动画停住了。
    pub animated: bool,
    pub paged: bool,
    pub paused: bool,
    /// 眼前是会自己播放的多帧动画（GIF、APNG、动画 WebP……）：多页文档的页、PDF 的页不算，
    /// 它们的“帧”是页，不能导出成一组图。
    pub is_animation: bool,
    /// 窗口置顶中，以及这个窗口系统能不能置顶（Wayland 不让程序自己置顶）。
    pub on_top_on: bool,
    pub can_pin: bool,
    /// 有多于一张图可翻页。
    pub can_navigate: bool,
    /// 有图像可缩放。
    pub has_picture: bool,
    /// 当前列表项对应磁盘上的一个文件。
    pub has_file: bool,
    /// 当前列表项是磁盘上的一个独立文件（压缩包里的页不能单独删，也不能当文件复制）。
    pub loose_file: bool,
    /// 撤销栈、重做栈里还有东西。
    pub can_undo: bool,
    pub can_redo: bool,
    /// 有还没存盘的修改（包括还在后台做的）。
    pub unsaved: bool,
    /// 编辑工具的面板开着：改动图像的动作先让位给面板。
    pub tool_open: bool,
    /// 配置了几个外部工具。
    pub tool_count: usize,
    /// 列表现在的排序方式。
    pub sort: Order,
    /// 编辑视图开着：工具栏是编辑用的那一套。
    pub edit_view: bool,
    /// 眼前看的不是“编辑后”：正在对比（看原图，或左右分屏）。
    pub compare_on: bool,
    /// 取色开着（菜单上打勾；开着的永远能关掉）。
    pub pick_on: bool,
    /// 正在只看一个通道（菜单上打勾；开着的永远能关掉）。
    pub channel_on: bool,
    /// 有原图可对比：这张图改过，撤销历史里留着改之前的样子。
    pub has_original: bool,
    /// 定着对比参照：翻到别的图上也有它可比（取消参照要它在）。
    pub has_reference: bool,
    /// 编辑视图里开着一块对着这张图改的面板（缩放、裁剪、滤镜……）：
    /// 点别的编辑按钮可以直接换过去，不必先取消它。
    pub tool_switchable: bool,
}

impl Look {
    /// 工具栏现在用哪一套按钮。
    pub fn bar(&self) -> Bar {
        if self.edit_view {
            Bar::Edit
        } else {
            Bar::View
        }
    }

    /// 能不能动手改图：没有面板开着，或者面板是编辑视图里对着这张图改的（那就换过去）。
    fn free_to_edit(&self) -> bool {
        !self.tool_open || self.tool_switchable
    }

    pub fn enabled(&self, a: Action) -> bool {
        // 画廊盖着画面：对着“这一张”的操作都停，免得对着看不见的图误删误改
        if self.gallery_on && !a.in_gallery() {
            return false;
        }
        match a {
            Action::Prev | Action::Next | Action::First | Action::Last => self.can_navigate,
            // 要有文件夹（或压缩包）可站，同级有没有别的要去看了才知道（没有就在信息条里说）；
            // 面板开着时让位（面板是对着这份列表开的，换了文件夹它就作废了）
            Action::PrevFolder | Action::NextFolder => self.has_file && !self.tool_open,
            // 要有别的图可转到；面板开着时让位（它是对着这份列表开的，也不与别的面板同时开）
            Action::FileList => self.can_navigate && !self.tool_open,
            // 画廊开着时调的是缩略图的大小，不看画面：眼前的图打不开也照样能调
            Action::ZoomOut | Action::ZoomIn => self.has_picture || self.gallery_on,
            Action::Fit
            | Action::Actual
            | Action::FitWidth
            | Action::FitHeight
            | Action::Fill
            | Action::PanLeft
            | Action::PanRight
            | Action::PanUp
            | Action::PanDown
            | Action::PanToLeft
            | Action::PanToRight
            | Action::PanToTop
            | Action::PanToBottom
            | Action::ZoomTo(_)
            | Action::Save => self.has_picture,
            // 对着画面上的像素取色：面板开着（画面是它的预览）与对比（看的未必是现在这张）时让位；
            // 开着的永远能关掉
            Action::PickColor => {
                self.pick_on || (self.has_picture && !self.tool_open && !self.compare_on)
            }
            // 看通道换的是画面本身：对比（画面是原图或分屏）与面板开着（画面是面板的预览）时让位；
            // 开着的永远能退回彩色
            Action::ChannelNext | Action::ChannelPrev => {
                self.channel_on || (self.has_picture && !self.tool_open && !self.compare_on)
            }
            Action::RotateLeft
            | Action::RotateRight
            | Action::FlipH
            | Action::FlipV
            | Action::RotateAny
            | Action::Perspective
            | Action::Crop
            | Action::Resize
            | Action::Expand
            | Action::Adjust
            | Action::Levels
            | Action::Tone
            | Action::Balance
            | Action::Blur
            | Action::Sharpen
            | Action::Mosaic
            | Action::Posterize
            | Action::Denoise
            | Action::SoftFocus
            | Action::Diffuse
            | Action::OilPaint
            | Action::ColorFilter
            | Action::ReplaceColor
            | Action::Grayscale
            | Action::Sepia
            | Action::Invert
            | Action::Emboss
            | Action::Edges
            | Action::Equalize
            | Action::AutoLevels => self.has_picture && self.free_to_edit(),
            Action::Undo => self.can_undo && self.free_to_edit(),
            Action::Redo => self.can_redo && self.free_to_edit(),
            // 开着的永远能退出；要进得有图，而且不能正在用别的面板（设置、转换、改名……）
            Action::EditView => self.edit_view || (self.has_picture && !self.tool_open),
            // 要有可比的：改动前的样子，或定着的参照；面板开着时画面是面板的预览，对比让位
            Action::Compare => {
                self.has_picture && (self.has_original || self.has_reference) && !self.tool_open
            }
            // 定参照与挑参照都是对着眼前这张图：面板开着时让位，免得顺手一按打断调了一半的参数
            Action::SetReference | Action::CompareWith => self.has_picture && !self.tool_open,
            // 有参照才有得取消（面板开着时也行：只是丢掉一个记着的图）
            Action::ClearReference => self.has_reference,
            Action::EditMenu(_) => self.has_picture && self.free_to_edit(),
            // 没有图也能粘贴（欢迎页上直接 Ctrl+V）；面板开着时让位，免得顺手一按丢了调了一半的参数
            Action::Paste => !self.tool_open,
            Action::Reveal | Action::Properties => self.has_file,
            // 要写回去得是磁盘上的独立文件（压缩包里的、粘贴来的都没有可改写的原件），
            // 而且有改动可存；面板开着时让位（另存为与各工具面板有自己的保存流程）
            Action::SaveOver => {
                self.loose_file && self.has_picture && self.unsaved && !self.tool_open
            }
            // 文件里来的才有路径可复制、才有东西可重新读；粘贴来的图没有。面板开着时让位：
            // 重新载入会换掉眼前的图，面板正对着它改
            Action::CopyPath => self.loose_file,
            Action::Reload => self.has_file && !self.tool_open,
            // 全屏时窗口占满整块屏幕，没有位置可挪
            Action::CenterWindow => !self.fullscreen_on,
            Action::Delete | Action::Rename | Action::BatchRename => {
                self.loose_file && !self.tool_open
            }
            // 换顺序要有列表，而且不能正在改图或批量转换（面板是对着这份列表开的）；
            // 压缩包里的图只有名字可排，改不了依据，倒序照样可以；随机洗出来的牌没有顺序可倒
            Action::SortName => self.has_file && !self.tool_open,
            Action::SortReverse => {
                self.has_file && !self.tool_open && self.sort.key != SortKey::Random
            }
            Action::SortDate
            | Action::SortSize
            | Action::SortExt
            | Action::SortCreated
            | Action::SortTaken
            | Action::SortRandom => self.loose_file && !self.tool_open,
            Action::Copy | Action::Wallpaper | Action::Print => self.has_picture,
            Action::CopyFile | Action::CutFile => self.loose_file,
            Action::Convert => self.has_file && !self.tool_open,
            // 要有图，面板开着时让位：识别的是此刻的画面，面板里调着的东西还没生效
            Action::Ocr => self.has_picture && !self.tool_open,
            // 贴的是此刻的画面；裁剪面板开着时贴它框出的选区，所以面板开着也行。剪贴板里有没有图要读了才知道
            Action::Pin => self.has_picture,
            Action::PinClipboard => true,
            // 播放中永远能停；要开始得有的翻，而且不能正在改图
            Action::Slideshow => self.slideshow_on || (self.can_navigate && !self.tool_open),
            // 动画才有得停、有帧可看，文档的页只有得翻；面板开着时动画本来就停在当前这一帧，帧号不能再动
            Action::Pause => self.animated && !self.paged && !self.tool_open,
            Action::FramePrev | Action::FrameNext => self.animated && !self.tool_open,
            // 导出的是眼前这段动画的各帧；面板开着时让位（画面是面板的预览，帧号也不能再动）
            Action::ExportFrames => self.is_animation && !self.tool_open,
            // 开着的永远能关；要打开得有图，而且不能正在改图（面板与工具面板抢地方）
            Action::Exif => self.exif_on || (self.has_picture && !self.tool_open),
            // 条一开一关窗口就要跟着重排，面板开着时（它也在窗口里占地方）让位
            Action::Strip => !self.tool_open,
            // 开着的永远能关；要打开得站在文件夹（或压缩包）里，而且别的大块的东西都不在：
            // 面板（抢地方）、编辑视图（它有自己的栏）、幻灯片（自己在翻）、对比（画面是另一幅）
            Action::Gallery => {
                self.gallery_on
                    || (self.has_file
                        && !self.tool_open
                        && !self.edit_view
                        && !self.slideshow_on
                        && !self.compare_on)
            }
            Action::OnTop => self.can_pin,
            // 命令面板是面板：开着别的面板时让位（命令面板开着时再按它的键是关掉，由面板自己处理）
            Action::Palette => !self.tool_open,
            // 开着的永远能关；要打开不能正在改图（面板与工具面板抢地方）
            Action::Help => self.help_on || !self.tool_open,
            // 新开的是另一个进程，和这个窗口里的面板、修改互不相干
            Action::Open
            | Action::NewWindow
            | Action::Info
            | Action::Fullscreen
            | Action::Close
            | Action::Escape
            | Action::ShowMenu
            | Action::EditConfig
            // 设置是自己的窗口，不与面板抢画面，什么时候都能开
            | Action::Settings
            | Action::SetDefault => true,
            Action::Tool(n) => self.has_file && usize::from(n) < self.tool_count,
        }
    }

    /// 开关类动作当前是否处于开启状态。
    pub fn active(&self, a: Action) -> bool {
        match a {
            Action::Info => self.info_on,
            Action::EditView => self.edit_view,
            Action::Compare => self.compare_on,
            Action::Exif => self.exif_on,
            Action::Strip => self.strip_on,
            Action::Gallery => self.gallery_on,
            Action::Help => self.help_on,
            Action::PickColor => self.pick_on,
            Action::ChannelNext | Action::ChannelPrev => self.channel_on,
            Action::Fullscreen => self.fullscreen_on,
            Action::Slideshow => self.slideshow_on,
            Action::Pause => self.paused,
            Action::SortName => self.sort.key == SortKey::Name,
            Action::SortDate => self.sort.key == SortKey::Modified,
            Action::SortSize => self.sort.key == SortKey::Size,
            Action::SortExt => self.sort.key == SortKey::Extension,
            Action::SortCreated => self.sort.key == SortKey::Created,
            Action::SortTaken => self.sort.key == SortKey::Taken,
            Action::SortRandom => self.sort.key == SortKey::Random,
            Action::SortReverse => self.sort.reverse && self.sort.key != SortKey::Random,
            Action::OnTop => self.on_top_on,
            _ => false,
        }
    }
}

/// 图标蒙版缓存：同一图标同一尺寸只渲染一次。
#[derive(Default)]
pub struct Toolbar {
    masks: HashMap<(Icon, usize), Rc<Vec<u8>>>,
}

impl Toolbar {
    fn mask(&mut self, icon: Icon, size: usize) -> Rc<Vec<u8>> {
        self.masks
            .entry((icon, size))
            .or_insert_with(|| Rc::new(icons::render(icon, size)))
            .clone()
    }

    pub fn draw(&mut self, c: &mut Canvas, text: &mut Text, em: u32, lay: &Layout, look: &Look) {
        c.fill_rect(0, 0, c.w, lay.bar_h as usize, BAR_BG);
        let icon_size = (em as f32 * 1.35).round() as usize;
        let (buttons, last) = look.bar().buttons();
        let all = buttons.iter().chain(std::iter::once(&last));
        for (action, face) in all {
            let Some(cell) = lay.cells.iter().find(|c| c.action == *action) else {
                continue;
            };
            let enabled = look.enabled(*action);
            let hovered = enabled && look.hover == Some(*action);
            if hovered {
                let bg = if look.pressed == Some(*action) {
                    PRESSED_BG
                } else if *action == Action::Close {
                    CLOSE_HOVER_BG
                } else {
                    HOVER_BG
                };
                c.fill_rect(cell.x, 0, cell.w as usize, lay.bar_h as usize, bg);
            }
            let color = if !enabled {
                ICON_DISABLED
            } else if look.active(*action) {
                ICON_ACTIVE
            } else {
                ICON
            };
            match face {
                Face::Icon(icon) => {
                    let mask = self.mask(*icon, icon_size);
                    let x = cell.x + (cell.w - icon_size as i32) / 2;
                    let y = (lay.bar_h - icon_size as i32) / 2;
                    c.blit_mask(x, y, icon_size, icon_size, &mask, color);
                }
                Face::Label(s) => {
                    let s = s.tr();
                    let w = text.width(s, em);
                    let x = cell.x + (cell.w - w) / 2;
                    let y = (lay.bar_h - text.line_height(em)) / 2;
                    text.draw(c, x, y, s, em, color);
                }
                Face::Menu(s) => {
                    let s = s.tr();
                    let (half, gap) = arrow_metrics(em);
                    let arrow_w = 2 * half + 1;
                    let w = text.width(s, em);
                    let x = cell.x + (cell.w - (w + gap + arrow_w)) / 2;
                    let lh = text.line_height(em);
                    let y = (lay.bar_h - lh) / 2;
                    text.draw(c, x, y, s, em, color);
                    // 小三角朝下，贴着字的中线
                    let top = y + lh / 2 - half / 2;
                    draw_arrow(c, x + w + gap, top, half, color);
                }
            }
        }
    }
}

/// 下拉按钮里小三角的半宽，以及它与文字的间隔（像素）。
fn arrow_metrics(em: u32) -> (i32, i32) {
    let half = ((em as f32 * 0.28).round() as i32).max(2);
    let gap = ((em as f32 * 0.3).round() as i32).max(2);
    (half, gap)
}

/// 画一个朝下的小三角：左上角在 `(x, y)`，上边宽 `2 * half + 1`，高 `half + 1`。
fn draw_arrow(c: &mut Canvas, x: i32, y: i32, half: i32, color: u32) {
    for i in 0..=half {
        c.fill_rect(x + i, y + i, (2 * (half - i) + 1) as usize, 1, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn layout_places_buttons_left_to_right_and_close_at_the_right_edge() {
        let l = layout(800, 14);
        let h = bar_height(14);
        assert_eq!(l.bar_h, h);
        assert_eq!(l.cells.len(), BUTTONS.len() + 1);
        assert_eq!(l.cells[0].action, Action::Prev);
        assert_eq!(l.cells[0].x, 0);
        assert_eq!(l.cells[1].x, h);
        let last = l.cells.last().unwrap();
        assert_eq!(last.action, Action::Close);
        assert_eq!(last.x + last.w, 800);
        // 互不重叠
        for w in l.cells.windows(2) {
            assert!(w[0].x + w[0].w <= w[1].x);
        }
    }

    #[test]
    fn narrow_windows_drop_buttons_from_the_right_but_keep_close() {
        let h = bar_height(14);
        let l = layout(h * 4, 14);
        let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
        assert_eq!(
            names,
            vec![Action::Prev, Action::Next, Action::ZoomOut, Action::Close]
        );
        // 比一个按钮还窄：什么也放不下
        assert!(layout(h - 1, 14).cells.is_empty());
        // 刚好一个按钮宽：只剩关闭
        let l = layout(h, 14);
        assert_eq!(l.cells.len(), 1);
        assert_eq!(l.cells[0].action, Action::Close);
    }

    #[test]
    fn hit_testing_uses_cells_and_bar_height() {
        let l = layout(800, 14);
        let h = l.bar_h;
        assert_eq!(l.hit(1, 1), Some(Action::Prev));
        assert_eq!(l.hit(h + 1, h - 1), Some(Action::Next));
        assert_eq!(l.hit(799, 0), Some(Action::Close));
        assert_eq!(l.hit(1, h), None, "条的下沿之外");
        assert_eq!(l.hit(1, -1), None);
        // 按钮之间没有空隙，按钮区与关闭键之间的空白不触发任何动作
        let gap_x = l.cells[l.cells.len() - 2].x + h + 5;
        assert_eq!(l.hit(gap_x, 5), None);
        assert!(l.contains(5) && !l.contains(h));
    }

    #[test]
    fn delete_needs_a_loose_file_and_yields_to_an_open_panel() {
        let none = Look::default();
        assert!(!none.enabled(Action::Delete));
        let file = Look {
            loose_file: true,
            has_file: true,
            ..none
        };
        assert!(file.enabled(Action::Delete));
        // 压缩包里的一页：能“在文件夹中显示”，但不能单独删
        let page = Look {
            loose_file: false,
            has_file: true,
            ..none
        };
        assert!(page.enabled(Action::Reveal) && !page.enabled(Action::Delete));
        // 编辑面板开着：先让位
        let busy = Look {
            tool_open: true,
            ..file
        };
        assert!(!busy.enabled(Action::Delete));
    }

    #[test]
    fn rename_follows_delete_a_loose_file_not_busy_with_a_panel() {
        let none = Look::default();
        assert!(!none.enabled(Action::Rename));
        let file = Look {
            loose_file: true,
            has_file: true,
            ..none
        };
        assert!(file.enabled(Action::Rename));
        // 压缩包里的一页没有自己的文件名可改
        let page = Look {
            loose_file: false,
            has_file: true,
            ..none
        };
        assert!(!page.enabled(Action::Rename));
        // 打不开的文件（没有图）也能改名；面板开着时让位
        assert!(!file.has_picture && file.enabled(Action::Rename));
        let busy = Look {
            tool_open: true,
            ..file
        };
        assert!(!busy.enabled(Action::Rename));
    }

    #[test]
    fn batch_rename_is_there_exactly_when_rename_is() {
        let none = Look::default();
        let file = Look {
            loose_file: true,
            has_file: true,
            ..none
        };
        // 压缩包里的一页：没有自己的文件，也就没有一个文件夹的文件可批量改
        let page = Look {
            loose_file: false,
            has_file: true,
            ..none
        };
        let busy = Look {
            tool_open: true,
            ..file
        };
        for (what, look) in [
            ("没图", none),
            ("文件", file),
            ("页", page),
            ("面板开着", busy),
        ] {
            assert_eq!(
                look.enabled(Action::BatchRename),
                look.enabled(Action::Rename),
                "{what}"
            );
        }
        assert!(file.enabled(Action::BatchRename));
        assert!(!file.has_picture, "打不开的文件也能批量改名");
    }

    #[test]
    fn paste_works_with_nothing_on_show_and_yields_to_an_open_panel() {
        // 没开任何图、没有文件夹，正是最需要“从剪贴板打开”的时候
        let none = Look::default();
        assert!(!none.has_picture && !none.has_file && none.enabled(Action::Paste));
        // 不管眼前是文件、压缩包里的一页，还是上一次贴进来的图
        for look in [
            Look {
                has_picture: true,
                has_file: true,
                loose_file: true,
                ..none
            },
            Look {
                has_picture: true,
                has_file: true,
                ..none
            },
            Look {
                has_picture: true,
                ..none
            },
        ] {
            assert!(look.enabled(Action::Paste));
        }
        // 面板开着：先让位，免得改到一半图被换掉
        let busy = Look {
            tool_open: true,
            has_picture: true,
            ..none
        };
        assert!(!busy.enabled(Action::Paste));
    }

    #[test]
    fn a_slideshow_needs_something_to_turn_to_but_can_always_be_stopped() {
        let none = Look::default();
        assert!(!none.enabled(Action::Slideshow), "只有一张图没什么好放");
        let many = Look {
            can_navigate: true,
            ..none
        };
        assert!(many.enabled(Action::Slideshow) && !many.active(Action::Slideshow));
        // 面板开着、正在改图：不能开始
        let editing = Look {
            tool_open: true,
            ..many
        };
        assert!(!editing.enabled(Action::Slideshow));
        // 播放中：不论怎样都能停
        let playing = Look {
            slideshow_on: true,
            ..editing
        };
        assert!(playing.enabled(Action::Slideshow) && playing.active(Action::Slideshow));
    }

    #[test]
    fn pausing_and_frame_stepping_only_apply_to_a_moving_picture_with_no_panel_open() {
        const ALL: [Action; 3] = [Action::Pause, Action::FramePrev, Action::FrameNext];
        let still = Look {
            has_picture: true,
            ..Look::default()
        };
        for a in ALL {
            assert!(!still.enabled(a), "静态图像没有可停的");
        }
        let moving = Look {
            animated: true,
            ..still
        };
        for a in ALL {
            assert!(moving.enabled(a));
        }
        // 多页文档：能翻页，但它不会自己播放，没有可停的
        let pages = Look {
            paged: true,
            ..moving
        };
        assert!(!pages.enabled(Action::Pause));
        assert!(pages.enabled(Action::FramePrev) && pages.enabled(Action::FrameNext));
        // 面板开着：动画本来就停在当前这一帧，帧号不能再动
        let editing = Look {
            tool_open: true,
            ..moving
        };
        for a in ALL {
            assert!(!editing.enabled(a));
        }
        // 只有“暂停”是开关；停住时它亮着，逐帧不是开关
        let stopped = Look {
            paused: true,
            ..moving
        };
        assert!(stopped.active(Action::Pause) && !moving.active(Action::Pause));
        assert!(!stopped.active(Action::FramePrev) && !stopped.active(Action::FrameNext));
    }

    #[test]
    fn exporting_frames_needs_a_real_animation_and_no_panel() {
        let still = Look {
            has_picture: true,
            ..Look::default()
        };
        assert!(!still.enabled(Action::ExportFrames), "静态图像没有帧");
        // 多页文档与 PDF 的“帧”是页：能翻，但不是动画，导不成一组图
        let pages = Look {
            animated: true,
            paged: true,
            ..still
        };
        assert!(!pages.enabled(Action::ExportFrames));
        let document = Look {
            animated: true,
            ..still
        };
        assert!(!document.enabled(Action::ExportFrames));
        let moving = Look {
            animated: true,
            is_animation: true,
            ..still
        };
        assert!(moving.enabled(Action::ExportFrames));
        // 停住的动画照样能导
        let stopped = Look {
            paused: true,
            ..moving
        };
        assert!(stopped.enabled(Action::ExportFrames));
        let editing = Look {
            tool_open: true,
            ..moving
        };
        assert!(!editing.enabled(Action::ExportFrames), "面板开着时让位");
        assert!(!moving.active(Action::ExportFrames), "它不是开关");
        assert!(!Action::ExportFrames.edits_picture());
    }

    #[test]
    fn the_browsing_order_needs_a_list_and_archives_only_sort_by_name() {
        const ALL: [Action; 8] = [
            Action::SortName,
            Action::SortDate,
            Action::SortSize,
            Action::SortExt,
            Action::SortCreated,
            Action::SortTaken,
            Action::SortRandom,
            Action::SortReverse,
        ];
        for a in ALL {
            assert!(!Look::default().enabled(a), "没有列表就没什么好排");
        }
        // 压缩包里的页：有列表，但不是磁盘上的独立文件，没有修改时间和大小可排
        let archive = Look {
            has_file: true,
            ..Look::default()
        };
        assert!(archive.enabled(Action::SortName) && archive.enabled(Action::SortReverse));
        for a in [
            Action::SortDate,
            Action::SortSize,
            Action::SortExt,
            Action::SortCreated,
            Action::SortTaken,
            Action::SortRandom,
        ] {
            assert!(!archive.enabled(a), "{a:?}");
        }
        let folder = Look {
            loose_file: true,
            ..archive
        };
        for a in ALL {
            assert!(folder.enabled(a));
        }
        // 随机洗出来的牌没有顺序可倒：倒序灰着，也不亮
        let shuffled = Look {
            sort: Order {
                key: SortKey::Random,
                reverse: true,
            },
            ..folder
        };
        assert!(!shuffled.enabled(Action::SortReverse) && !shuffled.active(Action::SortReverse));
        assert!(shuffled.enabled(Action::SortRandom), "再选一次就是重新洗牌");
        // 面板开着：列表正被用着，先别动
        let editing = Look {
            tool_open: true,
            ..folder
        };
        for a in ALL {
            assert!(!editing.enabled(a));
        }
    }

    #[test]
    fn the_sort_items_show_which_order_is_in_force() {
        let plain = Look::default();
        assert!(plain.active(Action::SortName), "默认按名称排");
        assert!(!plain.active(Action::SortDate) && !plain.active(Action::SortSize));
        assert!(!plain.active(Action::SortReverse));
        let newest_first = Look {
            sort: Order {
                key: SortKey::Modified,
                reverse: true,
            },
            ..plain
        };
        assert!(!newest_first.active(Action::SortName) && !newest_first.active(Action::SortSize));
        assert!(newest_first.active(Action::SortDate) && newest_first.active(Action::SortReverse));
        let biggest_first = Look {
            sort: Order {
                key: SortKey::Size,
                reverse: false,
            },
            ..plain
        };
        assert!(biggest_first.active(Action::SortSize) && !biggest_first.active(Action::SortDate));
        for (key, action) in [
            (SortKey::Extension, Action::SortExt),
            (SortKey::Created, Action::SortCreated),
            (SortKey::Taken, Action::SortTaken),
            (SortKey::Random, Action::SortRandom),
        ] {
            let look = Look {
                sort: Order {
                    key,
                    reverse: false,
                },
                ..plain
            };
            for other in [
                Action::SortName,
                Action::SortDate,
                Action::SortSize,
                Action::SortExt,
                Action::SortCreated,
                Action::SortTaken,
                Action::SortRandom,
            ] {
                assert_eq!(look.active(other), other == action, "{key:?} {other:?}");
            }
        }
    }

    #[test]
    fn copying_needs_a_picture_and_copying_the_file_needs_a_loose_file() {
        let none = Look::default();
        assert!(!none.enabled(Action::Copy) && !none.enabled(Action::CopyFile));
        let picture = Look {
            has_picture: true,
            has_file: true,
            ..none
        };
        assert!(picture.enabled(Action::Copy));
        assert!(
            !picture.enabled(Action::CopyFile),
            "压缩包里的一页没有自己的文件"
        );
        let loose = Look {
            loose_file: true,
            ..picture
        };
        assert!(loose.enabled(Action::CopyFile));
        // 打不开的图（没有画面）仍是个文件，文件还是能复制的
        let broken = Look {
            has_picture: false,
            ..loose
        };
        assert!(!broken.enabled(Action::Copy) && broken.enabled(Action::CopyFile));
        // 面板开着也能复制：复制的是已经在画面上的那张
        let panel = Look {
            tool_open: true,
            ..loose
        };
        assert!(panel.enabled(Action::Copy) && panel.enabled(Action::CopyFile));
    }

    #[test]
    fn cutting_the_file_follows_copying_it_and_properties_need_any_file() {
        let none = Look::default();
        assert!(!none.enabled(Action::CutFile) && !none.enabled(Action::Properties));
        // 压缩包里的一页：没有自己的文件可剪，但压缩包本身有属性可看
        let in_archive = Look {
            has_picture: true,
            has_file: true,
            ..none
        };
        assert!(!in_archive.enabled(Action::CutFile));
        assert!(in_archive.enabled(Action::Properties));
        let loose = Look {
            loose_file: true,
            ..in_archive
        };
        assert!(loose.enabled(Action::CutFile) && loose.enabled(Action::Properties));
        // 打不开的图也是个文件；面板开着也行：剪切不动文件，属性窗口是系统的
        let panel = Look {
            has_picture: false,
            tool_open: true,
            ..loose
        };
        assert!(panel.enabled(Action::CutFile) && panel.enabled(Action::Properties));
    }

    #[test]
    fn a_wallpaper_or_a_print_needs_only_a_picture_on_screen() {
        for action in [Action::Wallpaper, Action::Print] {
            let none = Look::default();
            assert!(!none.enabled(action), "{action:?}");
            // 压缩包里的一页没有自己的文件，画面照样能当壁纸、能打印
            let page = Look {
                has_picture: true,
                has_file: true,
                ..none
            };
            assert!(page.enabled(action), "{action:?}");
            // 面板开着也行：交出去的是已经在画面上的那张
            let panel = Look {
                tool_open: true,
                ..page
            };
            assert!(panel.enabled(action), "{action:?}");
            // 打不开的图没有画面
            let broken = Look {
                has_picture: false,
                ..page
            };
            assert!(!broken.enabled(action), "{action:?}");
        }
    }

    #[test]
    fn the_details_panel_needs_a_picture_and_can_always_be_closed() {
        let none = Look::default();
        assert!(!none.enabled(Action::Exif), "没有图，没有可看的");
        let picture = Look {
            has_picture: true,
            ..none
        };
        assert!(picture.enabled(Action::Exif) && !picture.active(Action::Exif));
        // 改图的面板开着：不让再开（两块面板抢地方）
        let editing = Look {
            tool_open: true,
            ..picture
        };
        assert!(!editing.enabled(Action::Exif));
        // 已经开着的：图没了（打不开的文件）或开了工具面板，也要能关
        let open = Look {
            exif_on: true,
            ..editing
        };
        assert!(open.enabled(Action::Exif) && open.active(Action::Exif));
        let broken = Look {
            has_picture: false,
            exif_on: true,
            ..none
        };
        assert!(broken.enabled(Action::Exif));
    }

    #[test]
    fn the_help_is_there_without_a_picture_and_can_always_be_closed() {
        let none = Look::default();
        assert!(
            none.enabled(Action::Help) && !none.active(Action::Help),
            "欢迎页上也要能看"
        );
        // 改图的面板开着：不让再开（两块面板抢地方）
        let editing = Look {
            tool_open: true,
            ..none
        };
        assert!(!editing.enabled(Action::Help));
        // 已经开着的，随时能关
        let open = Look {
            help_on: true,
            ..editing
        };
        assert!(open.enabled(Action::Help) && open.active(Action::Help));
    }

    #[test]
    fn pinning_the_window_depends_on_the_window_system() {
        let none = Look::default();
        assert!(!none.enabled(Action::OnTop), "窗口系统不让就灰掉");
        let can = Look {
            can_pin: true,
            ..none
        };
        assert!(can.enabled(Action::OnTop) && !can.active(Action::OnTop));
        let pinned = Look {
            on_top_on: true,
            ..can
        };
        assert!(pinned.active(Action::OnTop));
    }

    #[test]
    fn a_path_and_a_reload_need_a_file_on_disk() {
        let none = Look::default();
        assert!(!none.enabled(Action::CopyPath) && !none.enabled(Action::Reload));
        // 压缩包里的一页：有压缩包可重新读，却没有自己的路径可复制
        let page = Look {
            has_picture: true,
            has_file: true,
            ..none
        };
        assert!(page.enabled(Action::Reload) && !page.enabled(Action::CopyPath));
        // 普通文件两样都行
        let loose = Look {
            loose_file: true,
            ..page
        };
        assert!(loose.enabled(Action::Reload) && loose.enabled(Action::CopyPath));
        // 打不开的文件没有画面，照样能重新读（也许是文件刚被修好），路径照样能复制
        let broken = Look {
            has_picture: false,
            ..loose
        };
        assert!(broken.enabled(Action::Reload) && broken.enabled(Action::CopyPath));
        // 面板开着：重新载入会换掉面板正对着的图，让位；路径与画面无关
        let panel = Look {
            tool_open: true,
            ..loose
        };
        assert!(!panel.enabled(Action::Reload) && panel.enabled(Action::CopyPath));
    }

    #[test]
    fn saving_over_needs_a_loose_file_with_something_to_save() {
        let none = Look::default();
        assert!(!none.enabled(Action::SaveOver));
        // 普通文件、有图、有没存的修改：行
        let edited = Look {
            has_picture: true,
            has_file: true,
            loose_file: true,
            unsaved: true,
            ..none
        };
        assert!(edited.enabled(Action::SaveOver));
        // 没有改动：没有可存的
        let clean = Look {
            unsaved: false,
            ..edited
        };
        assert!(!clean.enabled(Action::SaveOver));
        // 压缩包里的页、粘贴来的图：没有可改写的原件
        let page = Look {
            loose_file: false,
            ..edited
        };
        assert!(!page.enabled(Action::SaveOver));
        let pasted = Look {
            has_file: false,
            ..page
        };
        assert!(!pasted.enabled(Action::SaveOver));
        // 面板开着时让位
        let panel = Look {
            tool_open: true,
            ..edited
        };
        assert!(!panel.enabled(Action::SaveOver));
        // 它自己不改图，不受“面板能不能换”的影响
        assert!(!Action::SaveOver.edits_picture());
    }

    #[test]
    fn centring_the_window_needs_a_window_that_can_move() {
        assert!(
            Look::default().enabled(Action::CenterWindow),
            "没有图也能把窗口挪到正中"
        );
        let full = Look {
            fullscreen_on: true,
            ..Look::default()
        };
        assert!(!full.enabled(Action::CenterWindow), "全屏时没有位置可挪");
    }

    #[test]
    fn hot_zone_is_thin_but_never_zero() {
        assert!(hot_zone(14) >= 4 && hot_zone(14) < bar_height(14));
        assert!(hot_zone(1) >= 4);
    }

    #[test]
    fn drawing_marks_hover_and_disabled_states() {
        let mut text = Text::new();
        let mut tb = Toolbar::default();
        let em = 14;
        let l = layout(400, em);
        let (w, h) = (400usize, 60usize);
        let paint = |tb: &mut Toolbar, text: &mut Text, look: Look| {
            let mut buf = vec![0xFF000000u32; w * h];
            tb.draw(&mut Canvas::new(&mut buf, w, h), text, em, &l, &look);
            buf
        };
        let base = Look {
            can_navigate: true,
            has_picture: true,
            ..Look::default()
        };
        let plain = paint(&mut tb, &mut text, base);
        // 条外保持原样，条内被涂
        assert_eq!(plain[(l.bar_h as usize + 2) * w + 5], 0xFF000000);
        assert_ne!(plain[2 * w + 2], 0xFF000000);
        // 悬停的按钮底色更亮
        let hovered = paint(
            &mut tb,
            &mut text,
            Look {
                hover: Some(Action::Next),
                ..base
            },
        );
        let corner = (l.cells[1].x + 1) as usize;
        assert_ne!(plain[w + corner], hovered[w + corner]);
        // 不可用的按钮不响应悬停
        let disabled = Look {
            can_navigate: false,
            hover: Some(Action::Next),
            ..base
        };
        let d = paint(&mut tb, &mut text, disabled);
        let none = paint(
            &mut tb,
            &mut text,
            Look {
                can_navigate: false,
                ..base
            },
        );
        assert_eq!(d[w + corner], none[w + corner]);
    }

    // ---------- 编辑视图的那一套按钮 ----------

    fn edit_layout(width: i32) -> Layout {
        layout_for(Bar::Edit, width, 14)
    }

    #[test]
    fn the_view_bar_is_the_default_and_layout_is_layout_for_the_view_bar() {
        assert_eq!(Bar::default(), Bar::View);
        assert_eq!(layout(900, 14), layout_for(Bar::View, 900, 14));
        assert_eq!(Look::default().bar(), Bar::View);
        let editing = Look {
            edit_view: true,
            ..Look::default()
        };
        assert_eq!(editing.bar(), Bar::Edit);
    }

    #[test]
    fn the_view_bar_has_a_button_that_enters_the_edit_view() {
        let l = layout(4000, 14);
        assert!(l.cells.iter().any(|c| c.action == Action::EditView));
        // 紧挨在“另存为”之后、“信息”之前
        let at = |a| l.cells.iter().position(|c| c.action == a).unwrap();
        assert_eq!(at(Action::EditView), at(Action::Save) + 1);
        assert_eq!(at(Action::Info), at(Action::EditView) + 1);
    }

    #[test]
    fn the_view_bar_has_a_file_list_button_right_after_open() {
        let l = layout(4000, 14);
        let at = |a| l.cells.iter().position(|c| c.action == a).unwrap();
        assert_eq!(at(Action::FileList), at(Action::Open) + 1);
        // 要有别的图可转到；面板开着时让位
        let several = Look {
            can_navigate: true,
            ..Look::default()
        };
        assert!(several.enabled(Action::FileList));
        assert!(!Look::default().enabled(Action::FileList));
        assert!(!Look {
            tool_open: true,
            ..several
        }
        .enabled(Action::FileList));
        assert!(!several.active(Action::FileList), "它不是开关");
    }

    #[test]
    fn the_edit_bar_lists_its_buttons_left_to_right_with_back_at_the_right_edge() {
        let l = edit_layout(1200);
        let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
        assert_eq!(
            names,
            vec![
                Action::Undo,
                Action::Redo,
                Action::Compare,
                Action::EditMenu(0),
                Action::Crop,
                Action::Resize,
                Action::Expand,
                Action::EditMenu(1),
                Action::EditMenu(2),
                Action::Save,
                Action::EditView,
            ]
        );
        let last = l.cells.last().unwrap();
        assert_eq!(last.x + last.w, 1200, "“返回”贴着右边");
        assert_eq!(l.cells[0].x, 0);
        for pair in l.cells.windows(2) {
            assert!(pair[0].x + pair[0].w <= pair[1].x, "按钮不重叠");
        }
        assert!(l.cells.iter().all(|c| c.w > 0));
        assert_eq!(l.bar_h, bar_height(14), "两套按钮一样高");
    }

    #[test]
    fn a_bar_exactly_as_wide_as_its_bar_width_shows_every_button_and_one_less_pixel_drops_one() {
        for (bar, em) in [(Bar::Edit, 14), (Bar::Edit, 20), (Bar::View, 14)] {
            let need = bar_width(bar, em);
            let (buttons, _) = bar.buttons();
            let all = layout_for(bar, need, em);
            assert_eq!(all.cells.len(), buttons.len() + 1, "{bar:?} {em}：一个不丢");
            let fewer = layout_for(bar, need - 1, em);
            assert_eq!(
                fewer.cells.len(),
                buttons.len(),
                "{bar:?} {em}：少一像素丢一个"
            );
        }
        // 字号大了要的宽度也跟着大
        assert!(bar_width(Bar::Edit, 28) > bar_width(Bar::Edit, 14) * 3 / 2);
    }

    #[test]
    fn text_buttons_are_wider_than_icons_and_a_drop_down_is_wider_than_its_label() {
        let l = edit_layout(1200);
        let width = |a: Action| l.cells.iter().find(|c| c.action == a).unwrap().w;
        let icon = bar_height(14);
        assert_eq!(width(Action::Undo), icon);
        assert_eq!(width(Action::Save), icon);
        // 两个汉字的文字按钮：比正方形宽，放得下字
        assert!(width(Action::Crop) > icon);
        assert!(width(Action::Crop) >= label_width("裁剪", 14));
        // 同样两个字的下拉按钮多一个小三角
        assert_eq!(
            width(Action::EditMenu(0)) - width(Action::Crop),
            arrow_room(14)
        );
        // 字号大了，按钮跟着变宽
        let big = layout_for(Bar::Edit, 2400, 28);
        let crop = |l: &Layout| l.cells.iter().find(|c| c.action == Action::Crop).unwrap().w;
        assert!(crop(&big) > crop(&l) * 3 / 2);
    }

    #[test]
    fn label_widths_count_a_cjk_character_as_one_em_and_latin_as_less() {
        assert_eq!(label_width("", 14), 0);
        assert_eq!(label_width("裁剪", 14), 28);
        assert!(label_width("1:1", 14) < label_width("裁剪", 14));
        assert_eq!(label_width("ab", 20), 24);
    }

    #[test]
    fn the_english_labels_are_english_and_make_the_edit_bar_wider() {
        let zh = bar_width(Bar::Edit, 14);
        with_lang(Lang::En, || {
            // 两个汉字换成一个英文单词，按钮要宽些；窗口的最小宽度也跟着变
            assert!(bar_width(Bar::Edit, 14) > zh);
            let mut seen = 0;
            for bar in [Bar::View, Bar::Edit] {
                let (buttons, last) = bar.buttons();
                for (_, face) in buttons.iter().chain(std::iter::once(&last)) {
                    if let Face::Label(s) | Face::Menu(s) = face {
                        assert!(!has_cjk(s.tr()), "{}", s.zh());
                        seen += 1;
                    }
                }
            }
            assert_eq!(seen, 10, "看图 2 个文字按钮，编辑（含返回）8 个");
            // 按钮排得下：一个不少，互不重叠
            let l = layout_for(Bar::Edit, bar_width(Bar::Edit, 14), 14);
            assert_eq!(l.cells.len(), Bar::Edit.buttons().0.len() + 1);
            for w in l.cells.windows(2) {
                assert!(w[0].x + w[0].w <= w[1].x);
            }
        });
        // 回到中文，宽度也回到原来的
        assert_eq!(bar_width(Bar::Edit, 14), zh);
    }

    #[test]
    fn a_narrow_edit_bar_drops_buttons_from_the_right_but_keeps_back() {
        let wide = edit_layout(1200);
        let back = wide.cells.last().unwrap().w;
        // 只放得下返回与撤销：其余的从右往左丢
        let h = bar_height(14);
        let l = edit_layout(back + h);
        let names: Vec<Action> = l.cells.iter().map(|c| c.action).collect();
        assert_eq!(names, vec![Action::Undo, Action::EditView]);
        // 再窄一点：只剩返回
        let l = edit_layout(back + h - 1);
        assert_eq!(
            l.cells.iter().map(|c| c.action).collect::<Vec<_>>(),
            vec![Action::EditView]
        );
        let l = edit_layout(back);
        assert_eq!(l.cells.len(), 1);
        assert_eq!(l.cells[0].x, 0);
        // 连返回都放不下：什么也没有
        assert!(edit_layout(back - 1).cells.is_empty());
        // 丢的是右边的：每一档留下的都是前面的一段
        let mut kept = 0;
        for width in (back..1200).step_by(7) {
            let n = edit_layout(width).cells.len();
            assert!(n >= kept, "窗口变宽按钮只会多不会少");
            kept = n;
        }
        assert_eq!(kept, wide.cells.len(), "够宽时按钮一个不少");
    }

    #[test]
    fn hit_testing_works_on_the_edit_bar_too() {
        let l = edit_layout(1200);
        let at = |a: Action| l.cells.iter().find(|c| c.action == a).unwrap();
        let crop = at(Action::Crop);
        assert_eq!(l.hit(crop.x + 2, 3), Some(Action::Crop));
        assert_eq!(l.hit(crop.x + crop.w - 1, 3), Some(Action::Crop));
        assert_eq!(l.hit(crop.x + crop.w, 3), Some(Action::Resize));
        assert_eq!(l.hit(1199, 3), Some(Action::EditView));
        assert_eq!(l.hit(crop.x + 2, l.bar_h), None);
        // 返回与最后一个按钮之间的空白不触发任何动作
        let save = at(Action::Save);
        assert_eq!(l.hit(save.x + save.w + 2, 3), None);
    }

    #[test]
    fn the_buttons_of_each_bar_are_not_listed_twice() {
        for bar in [Bar::View, Bar::Edit] {
            let l = layout_for(bar, 4000, 14);
            for (i, a) in l.cells.iter().enumerate() {
                assert!(
                    l.cells[..i].iter().all(|b| b.action != a.action),
                    "{:?} 在 {bar:?} 里排了两次",
                    a.action
                );
            }
        }
    }

    #[test]
    fn the_edit_view_is_entered_with_a_picture_and_no_panel_and_can_always_be_left() {
        let none = Look::default();
        assert!(!none.enabled(Action::EditView), "没有图，没什么可编辑的");
        let picture = Look {
            has_picture: true,
            ..none
        };
        assert!(picture.enabled(Action::EditView) && !picture.active(Action::EditView));
        // 别的面板（设置、转换……）开着：先不进
        let busy = Look {
            tool_open: true,
            ..picture
        };
        assert!(!busy.enabled(Action::EditView));
        // 已经在编辑视图里：随时能退出，哪怕图没了或面板开着
        let inside = Look {
            edit_view: true,
            ..busy
        };
        assert!(inside.enabled(Action::EditView) && inside.active(Action::EditView));
        let gone = Look {
            edit_view: true,
            has_picture: false,
            ..none
        };
        assert!(gone.enabled(Action::EditView));
    }

    #[test]
    fn comparing_needs_an_original_and_no_panel() {
        let none = Look::default();
        assert!(!none.enabled(Action::Compare));
        let edited = Look {
            has_picture: true,
            has_original: true,
            ..none
        };
        assert!(edited.enabled(Action::Compare) && !edited.active(Action::Compare));
        // 面板开着时画面是面板的预览：对比让位
        let busy = Look {
            tool_open: true,
            tool_switchable: true,
            ..edited
        };
        assert!(!busy.enabled(Action::Compare));
        // 正在对比的会高亮
        let on = Look {
            compare_on: true,
            ..edited
        };
        assert!(on.active(Action::Compare));
        // 没改过的图没得对比（哪怕有图）
        let fresh = Look {
            has_picture: true,
            ..none
        };
        assert!(!fresh.enabled(Action::Compare));
    }

    #[test]
    fn a_reference_makes_comparing_possible_and_is_set_only_while_no_panel_is_open() {
        let none = Look::default();
        for action in [
            Action::SetReference,
            Action::CompareWith,
            Action::ClearReference,
        ] {
            assert!(!none.enabled(action), "{action:?}：什么都没有时不可用");
        }
        // 没改过的图也能定参照、挑参照；只是还没有参照可取消，也没得对比
        let fresh = Look {
            has_picture: true,
            ..none
        };
        assert!(fresh.enabled(Action::SetReference) && fresh.enabled(Action::CompareWith));
        assert!(!fresh.enabled(Action::ClearReference) && !fresh.enabled(Action::Compare));
        // 定着参照：没改过的图也能和它对比，也能取消；对比开着时高亮
        let referenced = Look {
            has_reference: true,
            ..fresh
        };
        assert!(referenced.enabled(Action::Compare) && !referenced.active(Action::Compare));
        assert!(referenced.enabled(Action::ClearReference));
        let on = Look {
            compare_on: true,
            ..referenced
        };
        assert!(on.active(Action::Compare));
        // 面板开着：对比、定参照、挑参照让位；取消参照只是丢掉一个记着的图，照常能用
        let busy = Look {
            tool_open: true,
            ..referenced
        };
        assert!(!busy.enabled(Action::Compare));
        assert!(!busy.enabled(Action::SetReference) && !busy.enabled(Action::CompareWith));
        assert!(busy.enabled(Action::ClearReference));
        // 眼前没有图（比如打开了空文件夹）：没有可对比的；参照还记着，要取消照样能取消
        let empty = Look {
            has_picture: false,
            ..referenced
        };
        assert!(!empty.enabled(Action::Compare) && empty.enabled(Action::ClearReference));
    }

    #[test]
    fn the_drop_down_buttons_need_a_picture_and_yield_to_a_foreign_panel() {
        let none = Look::default();
        assert!(!none.enabled(Action::EditMenu(0)));
        let picture = Look {
            has_picture: true,
            ..none
        };
        for n in 0..3 {
            assert!(picture.enabled(Action::EditMenu(n)));
        }
        let busy = Look {
            tool_open: true,
            ..picture
        };
        assert!(!busy.enabled(Action::EditMenu(1)));
        // 编辑视图里改图的面板开着：可以换着开别的
        let swapping = Look {
            tool_switchable: true,
            ..busy
        };
        assert!(swapping.enabled(Action::EditMenu(1)));
    }

    #[test]
    fn an_open_edit_panel_yields_to_other_edits_only_when_it_may_be_swapped() {
        let base = Look {
            has_picture: true,
            has_file: true,
            loose_file: true,
            can_undo: true,
            can_redo: true,
            can_navigate: true,
            has_original: true,
            tool_open: true,
            ..Look::default()
        };
        let swappable = Look {
            tool_switchable: true,
            ..base
        };
        for action in Action::all() {
            if action.edits_picture() {
                assert!(!base.enabled(action), "{action:?}：面板开着时该让位");
                assert!(
                    swappable.enabled(action),
                    "{action:?}：编辑视图里该能换过去"
                );
            } else {
                // 能不能换面板只对改图的动作有影响
                assert_eq!(
                    base.enabled(action),
                    swappable.enabled(action),
                    "{action:?} 不是改图的动作，不该受影响"
                );
            }
        }
    }

    #[test]
    fn exactly_the_editing_actions_are_marked_as_editing() {
        let editing = [
            Action::RotateLeft,
            Action::RotateRight,
            Action::FlipH,
            Action::FlipV,
            Action::RotateAny,
            Action::Perspective,
            Action::Crop,
            Action::Resize,
            Action::Expand,
            Action::Adjust,
            Action::Levels,
            Action::Tone,
            Action::Balance,
            Action::Blur,
            Action::Sharpen,
            Action::Mosaic,
            Action::Posterize,
            Action::Denoise,
            Action::SoftFocus,
            Action::Diffuse,
            Action::OilPaint,
            Action::ColorFilter,
            Action::ReplaceColor,
            Action::Grayscale,
            Action::Sepia,
            Action::Invert,
            Action::Emboss,
            Action::Edges,
            Action::Equalize,
            Action::AutoLevels,
            Action::Undo,
            Action::Redo,
        ];
        for action in Action::all() {
            assert_eq!(
                action.edits_picture(),
                editing.contains(&action),
                "{action:?}"
            );
        }
        // 保存、对比、进出编辑视图、下拉菜单本身都不算（它们不改图，或自己决定改什么）
        for action in [
            Action::Save,
            Action::Compare,
            Action::EditView,
            Action::EditMenu(0),
        ] {
            assert!(!action.edits_picture(), "{action:?}");
        }
    }

    #[test]
    fn the_edit_bar_draws_its_icons_labels_and_drop_down_arrows() {
        let mut text = Text::new();
        let mut tb = Toolbar::default();
        let em = 14;
        let (w, h) = (900usize, 60usize);
        let l = layout_for(Bar::Edit, w as i32, em);
        let paint = |tb: &mut Toolbar, text: &mut Text, look: Look| {
            let mut buf = vec![0xFF000000u32; w * h];
            tb.draw(&mut Canvas::new(&mut buf, w, h), text, em, &l, &look);
            buf
        };
        let base = Look {
            edit_view: true,
            has_picture: true,
            can_undo: true,
            ..Look::default()
        };
        let on = paint(&mut tb, &mut text, base);
        // 条内被涂，条外保持原样
        assert_ne!(on[2 * w + 2], 0xFF000000);
        assert_eq!(on[(l.bar_h as usize + 2) * w + 5], 0xFF000000);
        // 撤销可用与不可用，图标的颜色不同
        let off = paint(
            &mut tb,
            &mut text,
            Look {
                can_undo: false,
                ..base
            },
        );
        let undo = l.cells[0];
        let cell_pixels = |buf: &[u32]| -> Vec<u32> {
            (0..l.bar_h as usize)
                .flat_map(|y| {
                    (undo.x as usize..(undo.x + undo.w) as usize)
                        .map(move |x| (y, x))
                        .collect::<Vec<_>>()
                })
                .map(|(y, x)| buf[y * w + x])
                .collect()
        };
        assert_ne!(cell_pixels(&on), cell_pixels(&off));
        // 按钮之间的空白处就是条的底色；下拉按钮里（至少有小三角）必须画出了东西，没有字体时也一样
        let save = l.cells.iter().find(|c| c.action == Action::Save).unwrap();
        let bg = on[2 * w + (save.x + save.w + 10) as usize];
        let rotate = l
            .cells
            .iter()
            .find(|c| c.action == Action::EditMenu(0))
            .unwrap();
        let ink = (0..l.bar_h as usize).any(|y| {
            (rotate.x as usize..(rotate.x + rotate.w) as usize).any(|x| on[y * w + x] != bg)
        });
        assert!(ink, "下拉按钮里什么也没画出来");
    }

    #[test]
    fn the_drop_down_arrow_points_down_and_is_symmetric() {
        for em in [10, 14, 20, 28] {
            let (half, gap) = arrow_metrics(em);
            assert!(half >= 2 && gap >= 2, "字号 {em}");
            let (w, h) = (2 * half as usize + 5, half as usize + 5);
            let mut buf = vec![0u32; w * h];
            draw_arrow(&mut Canvas::new(&mut buf, w, h), 2, 2, half, 0xFFFFFFFF);
            let row = |y: usize| (0..w).filter(|&x| buf[y * w + x] != 0).count();
            // 上边最宽，每往下一行两边各收一格，最下面一行只有一个点
            assert_eq!(row(2), 2 * half as usize + 1, "字号 {em}");
            assert_eq!(row(2 + half as usize), 1, "字号 {em}");
            for i in 0..half as usize {
                assert_eq!(row(2 + i) - row(3 + i), 2, "字号 {em}");
            }
            assert_eq!(row(1), 0);
            assert_eq!(row(3 + half as usize), 0);
            // 左右对称
            for y in 2..=2 + half as usize {
                for x in 0..w {
                    assert_eq!(buf[y * w + x], buf[y * w + (w - 1 - x)], "字号 {em} 行 {y}");
                }
            }
        }
    }

    #[test]
    fn the_room_a_drop_down_leaves_for_its_arrow_matches_what_is_drawn() {
        for em in [10, 14, 20, 28, 40] {
            let (half, gap) = arrow_metrics(em);
            assert_eq!(arrow_room(em), gap + 2 * half + 1, "字号 {em}");
        }
    }

    #[test]
    fn the_back_button_is_highlighted_while_the_edit_view_is_on() {
        let inside = Look {
            edit_view: true,
            has_picture: true,
            ..Look::default()
        };
        assert!(inside.active(Action::EditView));
        // 看图的那套里，进入编辑视图的按钮同样会亮着
        assert!(Look {
            edit_view: true,
            ..Look::default()
        }
        .active(Action::EditView));
    }

    #[test]
    fn the_gallery_needs_a_folder_to_stand_in_and_no_other_full_screen_thing() {
        let none = Look::default();
        assert!(!none.enabled(Action::Gallery), "什么都没打开，没有图可排");
        let viewing = Look {
            has_picture: true,
            has_file: true,
            loose_file: true,
            can_navigate: true,
            ..none
        };
        assert!(viewing.enabled(Action::Gallery) && !viewing.active(Action::Gallery));
        // 粘贴来的图没有文件夹可排
        let pasted = Look {
            has_file: false,
            loose_file: false,
            ..viewing
        };
        assert!(!pasted.enabled(Action::Gallery));
        // 面板、编辑视图、幻灯片、对比各占一整屏，画廊不叠上去
        for (look, why) in [
            (
                Look {
                    tool_open: true,
                    ..viewing
                },
                "面板开着",
            ),
            (
                Look {
                    edit_view: true,
                    ..viewing
                },
                "编辑视图",
            ),
            (
                Look {
                    slideshow_on: true,
                    ..viewing
                },
                "幻灯片",
            ),
            (
                Look {
                    compare_on: true,
                    ..viewing
                },
                "对比",
            ),
        ] {
            assert!(!look.enabled(Action::Gallery), "{why}时不该能开画廊");
        }
        // 开着的永远能关，而且菜单上打着勾；哪怕眼前的文件没了
        let open = Look {
            gallery_on: true,
            ..viewing
        };
        assert!(open.enabled(Action::Gallery) && open.active(Action::Gallery));
        let gone = Look {
            gallery_on: true,
            has_file: false,
            has_picture: false,
            ..none
        };
        assert!(gone.enabled(Action::Gallery));
    }

    #[test]
    fn while_the_gallery_is_open_only_what_does_not_touch_the_picture_still_works() {
        let open = Look {
            gallery_on: true,
            has_picture: true,
            has_file: true,
            loose_file: true,
            can_navigate: true,
            can_undo: true,
            can_redo: true,
            unsaved: true,
            has_original: true,
            can_pin: true,
            ..Look::default()
        };
        // 灰着的都不在白名单里，白名单里的在这样一份“什么都具备”的处境里都能用
        for action in Action::all() {
            assert_eq!(
                open.enabled(action),
                action.in_gallery(),
                "{action:?}：画廊开着时的可用与否该和白名单一致"
            );
        }
        // 对着画面的几样要紧的：改、存、复制像素都不能碰；改名要跟着重排，画廊里暂时不做
        for action in [
            Action::Rename,
            Action::BatchRename,
            Action::Save,
            Action::SaveOver,
            Action::Copy,
            Action::Crop,
            Action::Undo,
            Action::Next,
            Action::Prev,
            Action::Strip,
        ] {
            assert!(!open.enabled(action), "{action:?}：画廊开着时该灰");
        }
        // 弹出菜单、命令面板、设置、退出与窗口的摆放不在此列；文件类命令对着选中的那一格，也能用
        for action in [
            Action::ShowMenu,
            Action::Palette,
            Action::Settings,
            Action::Escape,
            Action::Close,
            Action::Fullscreen,
            Action::OnTop,
            Action::CenterWindow,
            Action::SortName,
            Action::SortReverse,
            Action::Delete,
            Action::Reveal,
            Action::Properties,
            Action::CopyPath,
            Action::CopyFile,
            Action::CutFile,
        ] {
            assert!(open.enabled(action), "{action:?}：画廊开着时该能用");
        }
        // “放大”“缩小”调的是缩略图的大小，不看画面：眼前的图打不开（没有画面）时也能用；
        // 画廊关着就还是看画面的，没有画面时灰着
        let blind = Look {
            has_picture: false,
            ..open
        };
        for action in [Action::ZoomIn, Action::ZoomOut] {
            assert!(
                blind.enabled(action),
                "{action:?}：画廊里没有画面也能调缩略图"
            );
            let shut = Look {
                gallery_on: false,
                ..blind
            };
            assert!(
                !shut.enabled(action),
                "{action:?}：没开画廊时没有画面就灰着"
            );
        }
        // 画廊关着，这个限制就不在
        let shut = Look {
            gallery_on: false,
            ..open
        };
        assert!(shut.enabled(Action::Delete) && shut.enabled(Action::Next));
    }

    #[test]
    fn in_the_gallery_the_file_commands_follow_the_selected_file_not_the_picture() {
        // `has_file` 与 `loose_file` 在画廊里说的是选中的那一格（见 `App::file_target`）
        let file_commands = [
            Action::Delete,
            Action::Reveal,
            Action::Properties,
            Action::CopyPath,
            Action::CopyFile,
            Action::CutFile,
        ];
        let on_disk = Look {
            gallery_on: true,
            has_file: true,
            loose_file: true,
            ..Look::default()
        };
        // 眼前的图打不开（没有画面）也不碍事：对着的是文件，不是像素
        assert!(!on_disk.has_picture);
        for action in file_commands {
            assert!(on_disk.enabled(action), "{action:?}：选中的是磁盘上的文件");
        }
        // 选中的是压缩包里的一格：有压缩包可显示、可看属性，但没有单独的文件可删、可复制
        let in_archive = Look {
            loose_file: false,
            ..on_disk
        };
        for action in [Action::Reveal, Action::Properties] {
            assert!(in_archive.enabled(action), "{action:?}：压缩包本身是文件");
        }
        for action in [
            Action::Delete,
            Action::CopyPath,
            Action::CopyFile,
            Action::CutFile,
        ] {
            assert!(
                !in_archive.enabled(action),
                "{action:?}：压缩包里的一格没有单独的文件"
            );
        }
        // 有面板开着（比如设置）时，删除让位：免得顺手一按删了面板正对着的东西
        let busy = Look {
            tool_open: true,
            ..on_disk
        };
        assert!(!busy.enabled(Action::Delete));
        // 画廊里的菜单上，文件类命令是亮的，对着画面的命令是灰的
        for action in file_commands {
            assert!(action.in_gallery(), "{action:?}");
        }
        for action in [
            Action::Rename,
            Action::Copy,
            Action::Save,
            Action::Wallpaper,
        ] {
            assert!(!action.in_gallery(), "{action:?}");
        }
    }
}
