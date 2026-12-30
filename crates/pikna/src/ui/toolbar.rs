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
    /// Toggle visibility of all live pin windows (restores the last closed pin if none are live).
    PinToggle,
    /// Restore the most recently closed pin window with its live annotations intact.
    PinRestore,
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
    /// 标注：画笔、文字、箭头、形状或区域马赛克，在图上拖拽预览，松手应用。
    Annotate,
    /// 文字水印：单行文字按九宫格位置叠到整张图上。
    Watermark,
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
    /// Reveal the toolbar for a few seconds: the same effect as the pointer touching the top
    /// edge, giving people who do not use a mouse a way to discover the buttons (while it is
    /// shown it is in the accessibility tree, so screen readers can read them out — #78).
    /// No toolbar button, only a key.
    ShowToolbar,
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
    /// 窗口最小化：收进任务栏（或系统里相当的地方）。工具栏右端的窗控聚簇里有一钮。
    Minimize,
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
    /// 全选：画廊里选中全部格子（只在画廊里能用）。没有工具栏按钮，出现在右键菜单“翻页”与快捷键里。
    SelectAll,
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
    /// 检查更新：用默认浏览器打开 Releases 页，程序自己不联网（Issue #34）。
    /// 没有工具栏按钮，只出现在右键菜单与命令面板里。
    CheckUpdate,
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
    /// 并排对比：画廊里选中的 2～4 张各占一格同时看，缩放平移联动。没有工具栏按钮。
    CompareSide,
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
            | Action::Annotate
            | Action::Watermark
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
            | Action::PinToggle
            | Action::PinRestore
            | Action::Info
            | Action::Exif
            | Action::Strip
            | Action::Gallery
            | Action::SelectAll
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
            | Action::Minimize
            | Action::ShowToolbar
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
            | Action::CheckUpdate
            | Action::EditView
            | Action::Compare
            | Action::SetReference
            | Action::ClearReference
            | Action::CompareWith
            | Action::CompareSide
            // 下拉菜单自己不改图：选中的那一项才改，到时候再收起面板
            | Action::EditMenu(_)
            | Action::Tool(_) => false,
        }
    }

    /// 画廊开着时还能用的动作：开关本身、退出、窗口的摆放、弹出菜单、设置与命令面板这些和“这一张”无关的，
    /// 换排序（画廊里选中的那一张跟着文件走），“放大”“缩小”（这时调的是缩略图的大小，不是画面），
    /// 还有只要有个文件路径就能做的文件类命令：删除、在文件管理器里显示、属性、复制路径、复制与剪切文件、
    /// 改名、批量重命名与批量转换——这时它们对着的是选区（只吃路径的跳过选区里的非文件项），
    /// 不是看不见的那张图（见 `App::file_target`）。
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
                | Action::Minimize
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
                | Action::Rename
                | Action::BatchRename
                | Action::Convert
                | Action::SelectAll
                | Action::CompareSide
                | Action::Undo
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

    /// 并排对比开着时还能用的动作：退出/切换对比本身，缩放与平移（这时对着格子），
    /// 窗口的摆放、弹出菜单、命令面板、设置、帮助这些和图的内容无关的。
    /// 别的一概停用：对比态是只读的，编辑、保存、删除都先退出对比再说——
    /// 好几张图摆在一起，对着“当前这张”的动作在这里说不清是对谁。
    pub fn in_sideby(self) -> bool {
        matches!(
            self,
            Action::CompareSide
                | Action::ZoomIn
                | Action::ZoomOut
                | Action::Fit
                | Action::Actual
                | Action::PanLeft
                | Action::PanRight
                | Action::PanUp
                | Action::PanDown
                | Action::PanToLeft
                | Action::PanToRight
                | Action::PanToTop
                | Action::PanToBottom
                | Action::Escape
                | Action::Close
                | Action::Fullscreen
                | Action::OnTop
                | Action::CenterWindow
                | Action::Minimize
                | Action::ShowMenu
                | Action::Palette
                | Action::Settings
                | Action::Help
                | Action::EditConfig
        )
    }
}

#[derive(Clone, Copy)]
pub enum Face {
    Icon(Icon),
    Label(Msg),
    /// 点开下拉菜单的按钮：文字加一个小三角。
    Menu(Msg),
}

/// 一排按钮：动作配脸面（图标、文字或下拉）。
pub type ButtonRow = &'static [(Action, Face)];

/// 工具栏有两套按钮：平时看图用的，和编辑视图里编辑用的。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bar {
    #[default]
    View,
    Edit,
}

impl Bar {
    /// 从左到右的按钮，以及靠右的窗控聚簇（编辑视图里只是“返回”一个）。
    pub fn buttons(self) -> (ButtonRow, ButtonRow) {
        match self {
            Bar::View => (BUTTONS, WINDOW_CONTROLS),
            Bar::Edit => (EDIT_BUTTONS, EDIT_TAIL),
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
];
/// 右端的窗控聚簇：最小化、全屏、关闭——照系统标题栏的顺序。空着的条身是拖动把手。
const WINDOW_CONTROLS: &[(Action, Face)] = &[
    (Action::Minimize, Face::Icon(Icon::Minimize)),
    (Action::Fullscreen, Face::Icon(Icon::Fullscreen)),
    (Action::Close, Face::Icon(Icon::Close)),
];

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
    (Action::Annotate, Face::Label(n_("标注"))),
    (Action::Watermark, Face::Label(n_("水印"))),
    (Action::EditMenu(1), Face::Menu(n_("调色"))),
    (Action::EditMenu(2), Face::Menu(n_("滤镜"))),
    (Action::Save, Face::Icon(Icon::Save)),
];
const EDIT_TAIL: &[(Action, Face)] = &[(Action::EditView, Face::Label(n_("返回")))];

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
    let (buttons, tail) = bar.buttons();
    buttons
        .iter()
        .chain(tail.iter())
        .map(|(_, face)| cell_width(*face, em))
        .sum()
}

/// 窗口宽 `width` 时看图工具栏的排布：放不下的按钮从右往左丢弃，右端聚簇最后一个始终保留（窗口够宽时）。
/// 程序里按当前是哪一套按钮走 [`layout_for`]；这个是测试里省事的写法。
#[cfg(test)]
pub fn layout(width: i32, em: u32) -> Layout {
    layout_for(Bar::View, width, em)
}

/// 窗口宽 `width` 时 `bar` 这一套按钮的排布：放不下的按钮从右往左丢弃；
/// 右端聚簇（看图时是最小化、全屏、关闭，编辑视图里是返回）整体靠右，
/// 窗口窄了聚簇自己从左边开始丢，最右边那个始终保留（窗口够宽时）。
pub fn layout_for(bar: Bar, width: i32, em: u32) -> Layout {
    let bar_h = bar_height(em);
    let (buttons, tail) = bar.buttons();
    // 聚簇从右往左排：窗口窄了先丢左边的（看图时先丢最小化、再丢全屏），
    // 最右边的留到最后（看图时是关闭，编辑视图里是返回）
    let mut tail_x = width;
    let mut kept = 0;
    for (_, face) in tail.iter().rev() {
        let w = cell_width(*face, em);
        if tail_x - w < 0 {
            break;
        }
        tail_x -= w;
        kept += 1;
    }
    // 连最右边那个都放不下时整个条是空的：窗控（或返回）是窄窗底下条存在的意义，
    // 留下一行功能钮却连关都关不掉是本末倒置
    if kept == 0 {
        return Layout {
            bar_h,
            cells: Vec::new(),
        };
    }
    let kept_tail = &tail[tail.len() - kept..];
    let mut cells = Vec::new();
    let mut x = 0;
    for (action, face) in buttons {
        let w = cell_width(*face, em);
        if x + w > tail_x {
            break;
        }
        cells.push(Cell {
            action: *action,
            x,
            w,
        });
        x += w;
    }
    let mut x = tail_x;
    for (action, face) in kept_tail {
        let w = cell_width(*face, em);
        cells.push(Cell {
            action: *action,
            x,
            w,
        });
        x += w;
    }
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
    /// 并排对比开着：只有 [`Action::in_sideby`] 的动作还能用。
    pub sideby_on: bool,
    /// 画廊选区里的格数：2～4 才能进并排对比。
    pub compare_picks: usize,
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
    /// The open panel is one that can move into the edit view's right-hand dock.
    /// Picture-adjacent panels may therefore follow the user into the edit view;
    /// unrelated panels (settings, conversion, renaming, ...) still block the switch.
    pub tool_dockable: bool,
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
        // 并排对比盖着一切：只放行它自己的一套（见 [`Action::in_sideby`]）
        if self.sideby_on && !a.in_sideby() {
            return false;
        }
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
            | Action::Annotate
            | Action::Watermark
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
            // An active edit view can always be left. Entering needs a picture; dockable
            // panels follow the user into it, while unrelated panels still block the switch.
            Action::EditView => {
                self.edit_view
                    || (self.has_picture && (!self.tool_open || self.tool_dockable))
            }
            // 要有可比的：改动前的样子，或定着的参照；面板开着时画面是面板的预览，对比让位
            Action::Compare => {
                self.has_picture && (self.has_original || self.has_reference) && !self.tool_open
            }
            // 定参照与挑参照都是对着眼前这张图：面板开着时让位，免得顺手一按打断调了一半的参数
            Action::SetReference | Action::CompareWith => self.has_picture && !self.tool_open,
            // 并排对比：开着永远能退出来；进去要画廊里选中 2～4 格
            Action::CompareSide => {
                self.sideby_on || (2..=crate::sideby::MAX).contains(&self.compare_picks)
            }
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
            Action::PinClipboard | Action::PinToggle | Action::PinRestore => true,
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
            // 全选是画廊里的动作：画廊没开没有可选的
            Action::SelectAll => self.gallery_on,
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
            | Action::Minimize
            | Action::ShowToolbar
            | Action::Close
            | Action::Escape
            | Action::ShowMenu
            | Action::EditConfig
            // 设置是自己的窗口，不与面板抢画面，什么时候都能开
            | Action::Settings
            | Action::SetDefault
            // 只是请浏览器开个页面，什么也不依赖
            | Action::CheckUpdate => true,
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
        let theme = c.theme;
        c.fill_rect(0, 0, c.w, lay.bar_h as usize, theme.toolbar.bar_bg);
        let icon_size = (em as f32 * 1.35).round() as usize;
        let (buttons, tail) = look.bar().buttons();
        let all = buttons.iter().chain(tail.iter());
        for (action, face) in all {
            let Some(cell) = lay.cells.iter().find(|c| c.action == *action) else {
                continue;
            };
            let enabled = look.enabled(*action);
            let hovered = enabled && look.hover == Some(*action);
            if hovered {
                let bg = if look.pressed == Some(*action) {
                    theme.toolbar.pressed_bg
                } else if *action == Action::Close {
                    theme.toolbar.close_hover_bg
                } else {
                    theme.toolbar.hover_bg
                };
                c.fill_rect(cell.x, 0, cell.w as usize, lay.bar_h as usize, bg);
            }
            let color = if !enabled {
                theme.toolbar.icon_disabled
            } else if look.active(*action) {
                theme.accent
            } else {
                theme.toolbar.icon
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

/// Localized display label for an icon-only toolbar button.
fn icon_name(action: Action) -> Option<Msg> {
    Some(match action {
        Action::Prev => n_("上一张"),
        Action::Next => n_("下一张"),
        Action::ZoomOut => n_("缩小"),
        Action::ZoomIn => n_("放大"),
        Action::Fit => n_("适应屏幕"),
        Action::Open => n_("打开…"),
        Action::Save => n_("另存为…"),
        Action::EditView => n_("编辑视图"),
        Action::Info => n_("显示信息"),
        Action::Minimize => n_("窗口最小化"),
        Action::Fullscreen => n_("全屏"),
        Action::Close => n_("退出"),
        Action::Undo => n_("撤销"),
        Action::Redo => n_("重做"),
        _ => return None,
    })
}

/// Localized label for any toolbar button (shared by hover tooltips and a11y).
pub fn button_name(action: Action, face: Face) -> Option<String> {
    match face {
        Face::Label(m) | Face::Menu(m) => Some(m.tr().to_string()),
        Face::Icon(_) => icon_name(action).map(|m| m.tr().to_string()),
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
mod tests;
