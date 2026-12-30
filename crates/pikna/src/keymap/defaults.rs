//! 默认的对应关系（[`DEFAULTS`]）与带说明的默认配置文件（[`template`]）。

use super::*;

/// 默认的对应关系，用的就是配置里的写法。同一个动作有几个键时，排在前面的显示在菜单上。
pub(super) const DEFAULTS: &[(&str, &str)] = &[
    ("Escape", "escape"),
    ("Enter", "fullscreen"),
    ("F11", "fullscreen"),
    ("Right", "next"),
    ("PageDown", "next"),
    ("Space", "next"),
    ("Left", "prev"),
    ("PageUp", "prev"),
    ("Backspace", "prev"),
    ("Home", "first"),
    ("End", "last"),
    // 文件夹之间跳：浏览器里 Ctrl+PageUp/PageDown 是前后一个标签页，这里是前后一个文件夹
    ("Mod+PageUp", "prev-folder"),
    ("Mod+PageDown", "next-folder"),
    ("G", "file-list"),
    ("Shift+T", "strip"),
    ("Shift+G", "gallery"),
    ("+", "zoom-in"),
    ("=", "zoom-in"),
    ("Up", "zoom-in"),
    ("Mod++", "zoom-in"),
    ("Mod+=", "zoom-in"),
    ("-", "zoom-out"),
    ("_", "zoom-out"),
    ("Down", "zoom-out"),
    ("Mod+-", "zoom-out"),
    ("F", "fit"),
    ("0", "fit"),
    ("Mod+0", "fit"),
    ("1", "actual"),
    ("Mod+1", "actual"),
    ("2", "fit-width"),
    ("Mod+2", "fit-width"),
    ("3", "fit-height"),
    ("Mod+3", "fit-height"),
    ("4", "fill"),
    ("Mod+4", "fill"),
    // 平移：Alt+方向键看一段，再加 Mod（Ctrl，macOS 的 Cmd）一口气到边（ImageGlass 的默认也是这样）
    ("Alt+Left", "pan-left"),
    ("Alt+Right", "pan-right"),
    ("Alt+Up", "pan-up"),
    ("Alt+Down", "pan-down"),
    ("Mod+Alt+Left", "pan-to-left"),
    ("Mod+Alt+Right", "pan-to-right"),
    ("Mod+Alt+Up", "pan-to-top"),
    ("Mod+Alt+Down", "pan-to-bottom"),
    ("O", "open"),
    ("Mod+O", "open"),
    ("Mod+N", "new-window"),
    ("Mod+V", "paste"),
    ("Shift+Insert", "paste"),
    ("Mod+S", "save"),
    ("Mod+Alt+S", "save-over"),
    ("Mod+P", "print"),
    ("T", "convert"),
    ("Mod+Shift+T", "ocr"),
    ("F3", "pin"),
    ("Shift+F3", "pin-clipboard"),
    ("Alt+F3", "pin-toggle"),
    ("Mod+Shift+F3", "pin-restore"),
    ("L", "rotate-left"),
    ("R", "rotate-right"),
    ("Shift+R", "rotate-any"),
    ("H", "flip-h"),
    ("V", "flip-v"),
    ("C", "crop"),
    ("Mod+R", "resize"),
    ("Mod+E", "expand"),
    ("Shift+P", "perspective"),
    ("F4", "annotate"),
    ("Shift+A", "annotate"),
    ("W", "watermark"),
    ("Tab", "edit-view"),
    ("D", "compare"),
    ("Shift+D", "set-reference"),
    ("Alt+D", "clear-reference"),
    ("Mod+Shift+D", "compare-with"),
    // 并排对比是 D 这一家的：单图的对比、定参照、几张摆在一起比
    ("Mod+D", "compare-side"),
    ("A", "adjust"),
    ("Shift+L", "levels"),
    ("Mod+Shift+L", "auto-levels"),
    ("Shift+B", "tone"),
    ("Mod+B", "balance"),
    ("B", "blur"),
    ("S", "sharpen"),
    ("M", "mosaic"),
    ("Alt+P", "posterize"),
    ("Alt+N", "denoise"),
    ("Alt+F", "soft-focus"),
    ("Alt+U", "diffuse"),
    ("Alt+O", "oil-paint"),
    ("Alt+C", "color-filter"),
    ("Alt+R", "replace-color"),
    ("Mod+Shift+G", "grayscale"),
    ("Alt+S", "sepia"),
    ("Mod+Shift+I", "invert"),
    ("Alt+M", "emboss"),
    ("Alt+X", "edges"),
    ("Alt+E", "equalize"),
    ("Mod+Z", "undo"),
    ("Mod+Y", "redo"),
    ("Mod+Shift+Z", "redo"),
    ("I", "info"),
    ("E", "exif"),
    ("K", "pick-color"),
    ("X", "channel-next"),
    ("Shift+X", "channel-prev"),
    ("F5", "slideshow"),
    ("P", "pause"),
    (",", "frame-prev"),
    ("<", "frame-prev"),
    (".", "frame-next"),
    (">", "frame-next"),
    ("Mod+Shift+E", "export-frames"),
    ("Mod+T", "on-top"),
    ("Shift+C", "center-window"),
    ("Mod+M", "minimize"),
    ("Mod+Shift+W", "wallpaper"),
    ("Mod+C", "copy"),
    ("Mod+Insert", "copy"),
    ("Mod+Shift+C", "copy-file"),
    ("Mod+X", "cut-file"),
    ("Mod+L", "copy-path"),
    ("Mod+Shift+O", "reveal"),
    ("Alt+Enter", "properties"),
    ("Mod+I", "properties"),
    ("Mod+Shift+R", "reload"),
    ("Alt+1", "sort-name"),
    ("Alt+2", "sort-date"),
    ("Alt+3", "sort-size"),
    ("Alt+4", "sort-ext"),
    ("Alt+5", "sort-created"),
    ("Alt+6", "sort-taken"),
    ("Alt+7", "sort-random"),
    ("Alt+8", "sort-reverse"),
    ("Delete", "delete"),
    ("F2", "rename"),
    ("Shift+F2", "batch-rename"),
    ("Q", "exit"),
    ("Mod+,", "settings"),
    ("Mod+Alt+,", "edit-config"),
    ("Alt+Shift+D", "set-default"),
    ("Mod+Shift+U", "check-update"),
    ("Mod+A", "select-all"),
    ("Mod+Shift+P", "palette"),
    ("F1", "help"),
    ("?", "help"),
    // F10 reveals the toolbar: the Windows tradition makes it the menu-bar key, and the
    // toolbar is the closest kin this menu-bar-less window has; keyboard and screen-reader
    // users discover the buttons through it (#78).
    ("F10", "toolbar"),
    ("Menu", "menu"),
    ("Shift+F10", "menu"),
    // 单按一下 Alt 默认不绑菜单：别的程序的全局快捷键常带 Alt（截图软件的 Alt+A 之类），
    // 系统把字母键直接交给了那个程序，这里只看到孤零零的 Alt 按下又松开，认不出那是组合键；
    // 误判成单按，弹出的菜单还会抢走那个程序刚拿到的焦点。想要的话在配置里写 "Alt" = "menu"。
    ("mouse:left-double", "escape"),
    ("mouse:right", "menu"),
    ("mouse:middle", "fit"),
    ("mouse:back", "prev"),
    ("mouse:forward", "next"),
    ("wheel:up", "zoom-in"),
    ("wheel:down", "zoom-out"),
    ("Mod+wheel:up", "zoom-in"),
    ("Mod+wheel:down", "zoom-out"),
    ("mouse:left-drag", "move-window"),
    ("mouse:right-drag", "pan"),
];

/// 一个预设的默认绑定表。`vieas` 就是 [`DEFAULTS`] 本身；`general` 只换鼠标那两行
/// （左键拖动改成平移、双击左键改成切换全屏；右键拖动两套都是平移），其余逐行相同、
/// 顺序也不变——顺序决定菜单上给每个动作显示哪个键，不能乱。
pub(super) fn table(preset: Preset) -> Vec<(&'static str, &'static str)> {
    match preset {
        Preset::Vieas => DEFAULTS.to_vec(),
        Preset::General => DEFAULTS
            .iter()
            .map(|&(spec, command)| match spec {
                "mouse:left-double" => (spec, "fullscreen"),
                "mouse:left-drag" => (spec, "pan"),
                _ => (spec, command),
            })
            .collect(),
    }
}

/// 带说明的默认配置文件：每个设置都以注释的形式列出，去掉行首的 `# ` 才生效。
/// 默认的绑定与命令表都是从代码里生成的，永远和程序的实际行为一致。
pub fn template() -> String {
    // 一节一条译文：改了哪一节的中文，只有那一节要重译。译文要原样保留每个 `[节]` 标题与
    // `# 名字 = 值` 的示例行：设置窗口与 `pikna config set` 靠它们找到要改的那一行。
    let mut out = [
        tr("\
# pikna 的配置文件。改完保存，回到 pikna 窗口时会自动重新载入。
# 以 # 开头的行是注释；想改哪个设置，就去掉那一行开头的 # 再改。
# 不想手改也行：窗口里菜单的“设置…”与命令行的 pikna config set 改的是这同一个文件，
# 只动要改的那几行，你写的注释和排版都留着。

# 再次启动 pikna 时，把文件交给已经开着的窗口，而不是另开一个（下次启动起生效）
# single_instance = true
"),
        tr("
[window]
# on_top = false   # 窗口总在别的窗口前面；命令 on-top 可以临时切换
# corner_zoom = true   # 拖窗口的四个角，图跟着缩放，松手后窗口收成图的形状（macOS 上没有）
# corner_reach = 14   # 窗口的角往里多大一块算“在角上”，100% 缩放下的像素数（4～40）
"),
        tr("
[ui]
# language = \"auto\"   # 界面用哪种语言：auto 先按 PIKNA_LANG，没设或认不出再跟着系统；zh 中文；en 英文。改了马上生效
# theme = \"system\"   # 界面主题：system 跟着系统，也可以写内置或自定义主题的名字。改了马上生效
# toolbar = true   # 指针碰到窗口顶边时弹出工具栏；关掉就不弹，改用快捷键与右键菜单
# toolbar_delay = 500   # 指针离开工具栏后多久收起，毫秒；0 是一离开就收（0～5000）
# navigator = true   # 图比窗口大时，指针移到右上角弹出导航小窗
# navigator_delay = 400   # 指针离开导航小窗后多久收起，毫秒；0 是一离开就收（0～5000）
# font_size = 14   # 界面正文的字号，100% 缩放下的像素数（10～24）
# flash_time = 100   # 信息条上各种提示停留时间的倍数，百分数：200 是停留两倍久，50 是一半（25～400）
# strip = false   # 窗口底部的缩略图条一启动就开着；命令 strip（Shift+T）随时可以切
# strip_size = 96   # 缩略图条上缩略图的最长边，100% 缩放下的像素数（48～256）；越大看得越清，条也越高
# gallery_size = 160   # 画廊里缩略图的最长边，100% 缩放下的像素数（64～384）；越大一屏放得越少
# gallery_names = true   # 画廊里每张缩略图下面写文件名；命令 gallery（Shift+G）打开画廊
# recent_files = true   # 欢迎页列出最近打开过的几个文件，点一下再打开；关掉就不记，已经记下的也清除
"),
        tr("
# 自定义主题：每一套写一段 [[theme]]；name 与 base 必填，base 只能写内置主题，
# 没写的颜色继承 base。#rgb 与 #rrggbb 只换颜色、保留 base 原来的透明度；#rrggbbaa 连透明度一起换。
# [[theme]]
# name = \"我的浅色\"
# base = \"light\"
# accent = \"#0067c0\"
"),
        tr("
[view]
# background = \"#1b1b1b\"   # 画布底色
# zoom_step = 10           # 滚轮滚一格放大或缩小百分之几（2～50）
# pan_step = 10            # 键盘平移（Alt+方向键）一下看窗口宽（上下是高）的百分之几（1～100）
# open_zoom = \"auto\"       # 打开图片时的缩放：auto 放得下 100%、放不下缩小；actual 总是 100%；fit 总是适应窗口；
#                          # fit-width 宽占满（长图从上看起）；fit-height 高占满；fill 盖满窗口；keep 沿用上一张
# pick_format = \"hex\"      # 取色点一下复制的写法：hex 如 #3a7bd5；rgb 如 rgb(58, 123, 213)；hsl 如 hsl(215, 65%, 53%)；
#                          # hsv 如 hsv(215, 73%, 84%)；cmyk 如 cmyk(73%, 42%, 0%, 16%)
# channel_color = false    # 颜色通道查看（按 X）里红、绿、蓝用各自的颜色画；false 是灰度（透明度总是灰度）
# diff_gain = 8            # 对比的“差异”看法（按 D 切到）把差别放大几倍再画（1～64）；越大越容易看出细微的不同
"),
        tr("
[browse]
# wrap = true      # 翻到最后一张再往后翻，回到第一张；改成 false 就停在头尾
# preload = true   # 提前解码前后相邻的图，翻页更快、多占些内存
# preload_max = 48   # 超过这个大小（MB）的文件不预读，免得翻页时白白吃掉内存（1～1024）
"),
        tr("
[cache]
# size = 512       # 已解码图像占内存的上限（MB，64～16384），超过了丢最久没看的
# thumbs = 128     # 缩略图占内存的上限（MB，16～2048），超过了丢最久没看的；只存在内存里，关掉程序就没了
# thumbs_disk = 512   # 缩略图落盘缓存的上限（MB，0～4096），超过了删最久没用的；关上程序也还在，0 是不落盘
"),
        tr("
[files]
# paste_path = true   # Ctrl+V 时，剪贴板里没有图像与文件、但有一段文字是已有文件或文件夹的路径（可带引号，也认 file:// 地址），就打开它
# rename_pattern = \"{name}\"   # 批量重命名（Shift+F2、pikna rename）新名字的模板：{name} 原名、{n} 序号、{date} {time} 修改日期与时间、{folder} 文件夹名；花括号本身写成 {{ 与 }}
# rename_start = 1       # 批量重命名时序号从几开始（0～999999）
# rename_digits = 3      # 序号补零到几位（1～9），3 位是 001
# rename_ext = \"keep\"    # 扩展名的大小写：keep 照原样、lower 小写、upper 大写
"),
        tr("
[edit]
# undo_steps = 32    # 撤销历史最多保留多少步，超过了丢最老的（1～200）
# undo_memory = 768  # 撤销历史占内存的上限（MB，64～16384），大图编辑得多时先丢最老的；最近一步总是留着
# dock_panels = true # 编辑视图（Tab）里，缩放、裁剪、滤镜这些面板钉在窗口右边一列、不盖住图；改成 false 就浮在图上
# status_bar = true  # 编辑视图底部的状态栏（这张图的信息、改没改、能撤销几步）；改成 false 就不要
"),
        tr("
[slideshow]
# interval = 3     # 幻灯片每张停留几秒（0.5～3600，可以带小数）
# loop = true      # 播到最后一张之后回到第一张；改成 false 就播完即停
# fullscreen = true   # 开始幻灯片时进入全屏、停下时退出；改成 false 就在当前窗口里放
"),
        tr("
[ocr]
# engine = \"auto\"       # 文字识别用的引擎：auto（系统自带的优先，不行换 tesseract）、system、tesseract
# languages = \"zh-Hans,en\"   # 要识别的语言，先写的优先；不写就按系统的语言（也认 chi_sim,eng 这样的 tesseract 名字）
# tesseract = \"\"        # tesseract 程序的位置；不写就自己找（先看 PATH，再看常见的安装位置）
"),
        tr("
[pin]
# opacity = 100    # 贴图刚贴出来时的不透明度（10～100）；贴出来之后按住 Ctrl 滚滚轮可以再调
# border = true    # 贴图的最外一圈画一道细边框，图和背景颜色相近时靠它找得到边
# on_top = true    # 贴图总在别的窗口前面；贴出来之后按 T 可以单张切换
"),
        tr("
[default_app]
# formats = \"photos\"   # 设成默认看图软件的格式（仅 Windows）：组合名、格式或扩展名，空格隔开，-gif 是去掉
"),
        tr("
# 按键与鼠标：左边是按键或鼠标动作，右边是命令；命令写成 \"\" 就是取消它原来的绑定。
# 下面列的是 vieas 预设的默认设置（两套预设的键盘绑定相同，只差鼠标那两行）。按键写法：Ctrl+Shift+Z、Right、Space、F11、+ ……
# （Mod 在 macOS 上是 Cmd，其余是 Ctrl；单独按一下 Alt、中间不碰别的键就写 Alt）；鼠标：mouse:left-double、mouse:right、
# mouse:middle、mouse:back、mouse:forward；滚轮：wheel:up、wheel:down；
# 拖动：mouse:left-drag、mouse:right-drag（命令是 move-window、pan、zoom-region 或 none；
# 另外按住 Mod 拖动左键，总是拖出一个框、放大到框里的区域）。
[keys]
# preset = \"vieas\"   # 键位预设：vieas 或 general，决定鼠标拖动与双击的默认含义；你自己写过的绑定换预设也不受影响
"),
    ]
    .concat();
    for (spec, command) in DEFAULTS {
        out.push_str(&format!("# \"{spec}\" = \"{command}\"\n"));
    }
    out.push_str(tr("
# 外部工具（最多 8 个）：从右键菜单的“外部工具”或快捷键启动。
# run 是命令行：%f 当前文件的完整路径，%d 所在的文件夹，%n 文件名，%b 不含扩展名的文件名，
# %% 是一个百分号；命令行里没有 % 时，当前文件的路径会加在最后。路径含反斜杠时用单引号括起来。
# [[tool]]
# name = \"画图\"
# run = 'mspaint.exe \"%f\"'
# key = \"Ctrl+E\"     # 可省略：顺手绑个快捷键
"));
    out.push_str(tr("
# 可用的命令：
"));
    for action in Action::all() {
        out.push_str(&format!("#   {:<13}{}\n", action.name(), action.about()));
    }
    out
}
