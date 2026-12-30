//! 界面主题：核心自绘界面零件共用的一张颜色表。
//!
//! 颜色写成 `0xAARRGGBB`，alpha 是不透明度（与 [`super::canvas`] 的约定一致）。除了默认的深色与浅色，
//! 还有十套按终端与编辑器标准配色适配的内置表，运行时再按 `ui.theme` 与系统明暗解析出当前那一张。
//! 画布底色仍是 `view.background` 自己的设置，
//! 不属于这里。直方图的红绿蓝通道色、标注调色板这类有内容语义的颜色也不进这张表；裁剪、旋转、透视等
//! 编辑参考线与贴图窗口的颜色尚未全部收拢。

/// 一套完整的界面颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// 强调色：焦点、选中标记、面板标题。
    pub accent: u32,
    /// 错误的强调色。
    pub accent_error: u32,
    /// 正文颜色（表单、菜单）。
    pub text: u32,
    /// 次要文字。
    pub muted: u32,
    /// 停用文字。
    pub disabled: u32,
    /// 面板外缘。
    pub panel_edge: u32,
    /// 面板里的分隔线。
    pub rule: u32,
    /// 选中的行或段。
    pub selection: u32,
    /// 主按钮的底色。
    pub primary_bg: u32,
    /// 指针停在主按钮上的底色。
    pub primary_hover: u32,
    /// 主按钮上的字。
    pub primary_text: u32,
    /// 状态栏、缩略图条、画廊与编辑视图栏位共用的不透明底色。
    pub chrome_bg: u32,
    /// 这些栏与画面之间的细线。
    pub chrome_rule: u32,
    pub form: FormTheme,
    pub menu: MenuTheme,
    pub toolbar: ToolbarTheme,
    pub status: StatusTheme,
    pub overlay: OverlayTheme,
    pub sheet: SheetTheme,
    pub thumbs: ThumbsTheme,
    pub gallery: GalleryTheme,
    pub navigator: NavigatorTheme,
    pub welcome: WelcomeTheme,
    /// Tokens for compact flush toolbars, inline controls, and floating popovers.
    pub compact: CompactTheme,
}

/// Semantic colors for compact flush toolbars, graphical combo boxes, inline
/// sliders, checkboxes, and floating popovers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompactTheme {
    pub bar_bg: u32,
    pub accent: u32,
    pub hover_bg: u32,
    pub icon: u32,
    pub icon_on: u32,
    pub sep: u32,
    pub combo_bg: u32,
    pub combo_edge: u32,
    pub combo_chev_hover: u32,
    pub check_edge: u32,
    pub track: u32,
    pub swatch_edge: u32,
    pub cur_edge: u32,
    pub card_bg: u32,
    pub card_edge: u32,
    pub list_bg: u32,
    pub list_sel_bg: u32,
}

/// 表单面板专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormTheme {
    /// 浮在画面上的面板底色。
    pub panel_bg: u32,
    /// 停靠布局（独立窗口）的底色。
    pub dock_bg: u32,
    /// 停靠布局里侧栏的底色。
    pub side_bg: u32,
    /// 浮动面板标题栏的底色。
    pub title_bg: u32,
    /// 滑杆与进度条的轨道。
    pub track: u32,
    /// 滑杆与滚动条的滑块。
    pub thumb: u32,
    /// 文本框、数字框的底色与边缘。
    pub field_bg: u32,
    pub field_edge: u32,
    /// 普通按钮的底色与悬停底色。
    pub button_bg: u32,
    pub button_hover: u32,
    /// 焦点所在行淡淡的底色。
    pub row_focus: u32,
    /// 列表相邻两行之间的细线。
    pub row_rule: u32,
    /// 盖在停用字段上的一层面板底色。
    pub dimmed: u32,
}

/// 弹出菜单专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuTheme {
    pub panel_bg: u32,
}

/// 工具栏专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarTheme {
    pub bar_bg: u32,
    pub hover_bg: u32,
    pub pressed_bg: u32,
    pub close_hover_bg: u32,
    pub icon: u32,
    pub icon_disabled: u32,
}

/// 状态栏文字的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusTheme {
    pub fg: u32,
    /// 右边那段编辑状态的颜色。
    pub fg_state: u32,
}

/// 信息条与居中说明面板的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayTheme {
    pub bar_bg: u32,
    pub bar_fg: u32,
    pub bar_bg_error: u32,
    pub bar_fg_error: u32,
    /// 说明面板、详细信息面板与欢迎卡片共用的底色与正文色。
    pub panel_bg: u32,
    pub panel_fg: u32,
}

/// 详细信息面板专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetTheme {
    /// 滚动条的轨道与滑块。
    pub track: u32,
    pub thumb: u32,
    /// 直方图的底色。
    pub plot_bg: u32,
}

/// 缩略图单元格的颜色（底栏缩略图条与画廊共用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThumbsTheme {
    /// 每一格的底色。
    pub cell_bg: u32,
    /// 指针停着的那一格的框。
    pub hover: u32,
    /// 占位格与次要文字。
    pub dim: u32,
    /// 角标（动画帧数、文档页数）的半透明衬底与上面的字：盖在缩略图上，
    /// 衬底与字自己的对比要够，与图的内容无关。
    pub badge_bg: u32,
    pub badge_fg: u32,
}

/// 画廊专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GalleryTheme {
    /// 指针停着的那一格的底色。
    pub hover_bg: u32,
    /// 选中的那一格的底色。
    pub select_bg: u32,
    /// 名字的颜色；选中的那一格更亮。
    pub name: u32,
    pub name_on: u32,
}

/// 导航小窗专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavigatorTheme {
    /// 缩略图下面的衬底。
    pub plate: u32,
    /// 窗口范围之外压暗用的颜色。
    pub shade: u32,
    /// 缩略图里图像没盖到的像素。
    pub thumb_bg: u32,
}

/// 欢迎卡片专用的颜色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WelcomeTheme {
    /// 主按钮按下时的底色。
    pub primary_down: u32,
    /// 主按钮上快捷键提示的颜色。
    pub primary_hint: u32,
    /// “最近打开”里被指着、被按着的那一行的底色。
    pub row_hover: u32,
    pub row_down: u32,
}

/// 深色主题（现在的界面）。
pub const DARK: Theme = Theme {
    accent: 0xFF8A_B4F8,
    accent_error: 0xFFFF_8A80,
    text: 0xFFE8_EAED,
    muted: 0xFF9A_A0A6,
    disabled: 0xFF6B_6F73,
    panel_edge: 0x55FF_FFFF,
    rule: 0x33FF_FFFF,
    selection: 0xFF3B_5FA8,
    primary_bg: 0xFF33_67D6,
    primary_hover: 0xFF4A_7BE8,
    primary_text: 0xFFFF_FFFF,
    chrome_bg: 0xFF1E_1E1E,
    chrome_rule: 0xFF3A_3A3A,
    form: FormTheme {
        panel_bg: 0xF524_2424,
        dock_bg: 0xFF24_2424,
        side_bg: 0xFF1D_1E20,
        title_bg: 0xFF2C_2D30,
        track: 0xFF4A_4D52,
        thumb: 0xFFF1_F3F4,
        field_bg: 0xFF17_181A,
        field_edge: 0xFF5F_6368,
        button_bg: 0xFF3C_4043,
        button_hover: 0xFF4B_4F53,
        row_focus: 0x14FF_FFFF,
        row_rule: 0x14FF_FFFF,
        dimmed: 0x9924_2424,
    },
    menu: MenuTheme {
        panel_bg: 0xFA24_2424,
    },
    toolbar: ToolbarTheme {
        bar_bg: 0xEB1E_1E1E,
        hover_bg: 0xFF3E_3E3E,
        pressed_bg: 0xFF56_5656,
        close_hover_bg: 0xFFC4_2B1C,
        icon: 0xFFED_EDED,
        icon_disabled: 0xFF6E_6E6E,
    },
    status: StatusTheme {
        fg: 0xFFD8_D8D8,
        fg_state: 0xFFA8_A8A8,
    },
    overlay: OverlayTheme {
        bar_bg: 0xD014_1414,
        bar_fg: 0xFFF2_F2F2,
        bar_bg_error: 0xE056_1414,
        bar_fg_error: 0xFFFF_E0DC,
        panel_bg: 0xF033_3333,
        panel_fg: 0xFFD8_D8D8,
    },
    sheet: SheetTheme {
        track: 0x30FF_FFFF,
        thumb: 0x90FF_FFFF,
        plot_bg: 0x5800_0000,
    },
    thumbs: ThumbsTheme {
        cell_bg: 0xFF2B_2B2B,
        hover: 0xFF9A_9A9A,
        dim: 0xFF8A_8A8A,
        badge_bg: 0xB400_0000,
        badge_fg: 0xFFE8_EAED,
    },
    gallery: GalleryTheme {
        hover_bg: 0xFF2A_2A2A,
        select_bg: 0xFF26_364D,
        name: 0xFFB4_B4B4,
        name_on: 0xFFFF_FFFF,
    },
    navigator: NavigatorTheme {
        plate: 0xE014_1414,
        shade: 0x9000_0000,
        thumb_bg: 0xFF20_2020,
    },
    welcome: WelcomeTheme {
        primary_down: 0xFF2A_58BC,
        primary_hint: 0xFFC9_D8F8,
        row_hover: 0x2EFF_FFFF,
        row_down: 0x47FF_FFFF,
    },
    compact: CompactTheme {
        bar_bg: 0xFF24_2424,
        accent: 0xFF33_67D6,
        hover_bg: 0xFF4B_4F53,
        icon: 0xFFE8_EAED,
        icon_on: 0xFFFF_FFFF,
        sep: 0xFF5A_5E64,
        combo_bg: 0xFF17_181A,
        combo_edge: 0xFF4A_4E54,
        combo_chev_hover: 0xFF3B_5FA8,
        check_edge: 0xFF8A_9098,
        track: 0xFF4A_4D52,
        swatch_edge: 0xFF60_646A,
        cur_edge: 0xFF8A_9096,
        card_bg: 0xFF24_2424,
        card_edge: 0xFF4E_5258,
        list_bg: 0xFF17_181A,
        list_sel_bg: 0xFF3B_5FA8,
    },
};

/// 浅色主题（系统中性的默认浅色界面）。
pub const LIGHT: Theme = Theme {
    accent: 0xFF1A_73E8,
    accent_error: 0xFFD9_3025,
    text: 0xFF20_2124,
    muted: 0xFF5F_6368,
    disabled: 0xFF9A_A0A6,
    panel_edge: 0x5500_0000,
    rule: 0x3300_0000,
    selection: 0xFFD7_E6F8,
    primary_bg: 0xFF1A_73E8,
    primary_hover: 0xFF17_65CC,
    primary_text: 0xFFFF_FFFF,
    chrome_bg: 0xFFF1_F3F4,
    chrome_rule: 0xFFD0_D4D9,
    form: FormTheme {
        panel_bg: 0xF5FF_FFFF,
        dock_bg: 0xFFFF_FFFF,
        side_bg: 0xFFF1_F3F4,
        title_bg: 0xFFE8_EAED,
        track: 0xFFD0_D4D9,
        thumb: 0xFF9A_A0A6,
        field_bg: 0xFFF8_F9FA,
        field_edge: 0xFFB8_BEC5,
        button_bg: 0xFFE8_EAED,
        button_hover: 0xFFDA_DCE0,
        row_focus: 0x1400_0000,
        row_rule: 0x1400_0000,
        dimmed: 0x99FF_FFFF,
    },
    menu: MenuTheme {
        panel_bg: 0xFAFF_FFFF,
    },
    toolbar: ToolbarTheme {
        bar_bg: 0xEBF1_F3F4,
        hover_bg: 0xFFE2_E5E8,
        pressed_bg: 0xFFD3_D7DB,
        close_hover_bg: 0xFFD9_3025,
        icon: 0xFF20_2124,
        icon_disabled: 0xFF9A_A0A6,
    },
    status: StatusTheme {
        fg: 0xFF3C_4043,
        fg_state: 0xFF5F_6368,
    },
    overlay: OverlayTheme {
        bar_bg: 0xD0FF_FFFF,
        bar_fg: 0xFF20_2124,
        bar_bg_error: 0xE0B3_261E,
        bar_fg_error: 0xFFFF_FFFF,
        panel_bg: 0xF0FF_FFFF,
        panel_fg: 0xFF3C_4043,
    },
    sheet: SheetTheme {
        track: 0x3000_0000,
        thumb: 0x9000_0000,
        plot_bg: 0x5800_0000,
    },
    thumbs: ThumbsTheme {
        cell_bg: 0xFFFF_FFFF,
        hover: 0xFF9A_A0A6,
        dim: 0xFF5F_6368,
        badge_bg: 0xB4FF_FFFF,
        badge_fg: 0xFF20_2124,
    },
    gallery: GalleryTheme {
        hover_bg: 0xFFFF_FFFF,
        select_bg: 0xFFD7_E6F8,
        name: 0xFF5F_6368,
        name_on: 0xFF20_2124,
    },
    navigator: NavigatorTheme {
        plate: 0xE0F1_F3F4,
        shade: 0x9000_0000,
        thumb_bg: 0xFFF8_F9FA,
    },
    welcome: WelcomeTheme {
        primary_down: 0xFF15_57B0,
        primary_hint: 0xFFD6_E5FB,
        row_hover: 0x2E00_0000,
        row_down: 0x4700_0000,
    },
    compact: CompactTheme {
        bar_bg: 0xFFF2_F2F2,
        accent: 0xFF20_80F0,
        hover_bg: 0xFFE2_E2E2,
        icon: 0xFF28_2828,
        icon_on: 0xFFFF_FFFF,
        sep: 0xFFA8_A8A8,
        combo_bg: 0xFFFD_FDFD,
        combo_edge: 0xFFC6_C6C6,
        combo_chev_hover: 0xFFCB_E8F6,
        check_edge: 0xFF76_7676,
        track: 0xFFCC_CCCC,
        swatch_edge: 0xFF78_7878,
        cur_edge: 0xFF22_2222,
        card_bg: 0xFFF5_F5F5,
        card_edge: 0xFFC8_C8C8,
        list_bg: 0xFFFF_FFFF,
        list_sel_bg: 0xFFC8_E2FC,
    },
};

/// 一套标准配色的锚点。界面零件比语法高亮多得多，所以不逐 token 抄终端配色：
/// 只取表面、正文、强调、错误与选中这些辨识色，其他零件按明暗关系从这里展开。
#[derive(Clone, Copy)]
struct BuiltinSpec {
    id: &'static str,
    label: &'static str,
    polarity: Polarity,
    /// 状态栏、工具栏等不透明的窗口框架底色。
    chrome: u32,
    /// 表单、菜单、画廊格子等面板底色。
    panel: u32,
    /// 标题栏、按钮与抬高一层的表面。
    raised: u32,
    /// 输入框与缩略图衬底等凹下去的表面。
    inset: u32,
    text: u32,
    muted: u32,
    accent: u32,
    /// 主按钮底色；有的标准配色用比链接强调色更深一档的蓝。
    primary: u32,
    primary_text: u32,
    /// 文字里的错误强调色；深色主题里常比原配色的红亮一点，才看得清。
    error: u32,
    selection: u32,
}

const BLACK_RGB: u32 = 0x00_0000;
const WHITE_RGB: u32 = 0xFF_FFFF;

/// 标准配色的顺序与设置窗口一致：Nord、Dracula 两套经典深色在前，其余成对排。
const STANDARD_SPECS: [BuiltinSpec; 10] = [
    BuiltinSpec {
        id: "nord",
        label: "Nord",
        polarity: Polarity::Dark,
        chrome: 0x2E_3440,
        panel: 0x3B_4252,
        raised: 0x43_4C5E,
        inset: 0x24_2933,
        text: 0xEC_EFF4,
        muted: 0x9F_B0C1,
        accent: 0x88_C0D0,
        primary: 0x88_C0D0,
        primary_text: BLACK_RGB,
        error: 0xCC_8188,
        selection: 0x43_4C5E,
    },
    BuiltinSpec {
        id: "dracula",
        label: "Dracula",
        polarity: Polarity::Dark,
        chrome: 0x28_2A36,
        panel: 0x34_3746,
        raised: 0x44_475A,
        inset: 0x19_1A21,
        text: 0xF8_F8F2,
        muted: 0xA6_ACCD,
        accent: 0xBD_93F9,
        primary: 0xBD_93F9,
        primary_text: BLACK_RGB,
        error: 0xFF_5555,
        selection: 0x44_475A,
    },
    BuiltinSpec {
        id: "solarized-dark",
        label: "Solarized Dark",
        polarity: Polarity::Dark,
        chrome: 0x00_2B36,
        panel: 0x06_313B,
        raised: 0x0B_3B48,
        inset: 0x00_1F27,
        text: 0xA3_AFAF,
        muted: 0x83_9496,
        accent: 0x26_8BD2,
        primary: 0x26_8BD2,
        primary_text: BLACK_RGB,
        error: 0xE3_5B59,
        selection: 0x0B_3B48,
    },
    BuiltinSpec {
        id: "solarized-light",
        label: "Solarized Light",
        polarity: Polarity::Light,
        chrome: 0xEE_E8D5,
        panel: 0xFD_F6E3,
        raised: 0xE5_DFCA,
        inset: 0xF8_F1DD,
        text: 0x30_474D,
        muted: 0x52_6D73,
        accent: 0x1E_6FA8,
        primary: 0x1E_6FA8,
        primary_text: WHITE_RGB,
        error: 0xB3_261E,
        selection: 0xD9_D2BD,
    },
    BuiltinSpec {
        id: "one-dark",
        label: "One Dark",
        polarity: Polarity::Dark,
        chrome: 0x28_2C34,
        panel: 0x2C_313C,
        raised: 0x3A_4050,
        inset: 0x21_252B,
        text: 0xAB_B2BF,
        muted: 0x98_A2B3,
        accent: 0x61_AFEF,
        primary: 0x61_AFEF,
        primary_text: BLACK_RGB,
        error: 0xE0_6C75,
        selection: 0x3A_4050,
    },
    BuiltinSpec {
        id: "one-light",
        label: "One Light",
        polarity: Polarity::Light,
        chrome: 0xFA_FAFA,
        panel: 0xFF_FFFF,
        raised: 0xE0_E1E4,
        inset: 0xF0_F0F1,
        text: 0x38_3A42,
        muted: 0x6D_6F75,
        accent: 0x38_66D0,
        primary: 0x38_66D0,
        primary_text: WHITE_RGB,
        error: 0xCA_1243,
        selection: 0xD3_DCFA,
    },
    BuiltinSpec {
        id: "gruvbox-dark",
        label: "Gruvbox Dark",
        polarity: Polarity::Dark,
        chrome: 0x28_2828,
        panel: 0x3C_3836,
        raised: 0x50_4945,
        inset: 0x1D_2021,
        text: 0xEB_DBB2,
        muted: 0xB5_A687,
        accent: 0x83_A598,
        primary: 0x83_A598,
        primary_text: BLACK_RGB,
        error: 0xFB_4934,
        selection: 0x50_4945,
    },
    BuiltinSpec {
        id: "gruvbox-light",
        label: "Gruvbox Light",
        polarity: Polarity::Light,
        chrome: 0xEB_DBB2,
        panel: 0xFB_F1C7,
        raised: 0xD5_C4A1,
        inset: 0xF2_E5BC,
        text: 0x3C_3836,
        muted: 0x66_5F52,
        accent: 0x07_6678,
        primary: 0x07_6678,
        primary_text: WHITE_RGB,
        error: 0x9D_0006,
        selection: 0xD5_C4A1,
    },
    BuiltinSpec {
        id: "github-dark",
        label: "GitHub Dark",
        polarity: Polarity::Dark,
        chrome: 0x0D_1117,
        panel: 0x16_1B22,
        raised: 0x21_262D,
        inset: 0x01_0409,
        text: 0xE6_EDF3,
        muted: 0x8C_929A,
        accent: 0x2F_81F7,
        primary: 0x1F_6FEB,
        primary_text: WHITE_RGB,
        error: 0xF8_5149,
        selection: 0x16_3F7C,
    },
    BuiltinSpec {
        id: "github-light",
        label: "GitHub Light",
        polarity: Polarity::Light,
        chrome: 0xF6_F8FA,
        panel: 0xFF_FFFF,
        raised: 0xEA_EEF2,
        inset: 0xF6_F8FA,
        text: 0x1F_2328,
        muted: 0x59_636E,
        accent: 0x09_69DA,
        primary: 0x09_69DA,
        primary_text: WHITE_RGB,
        error: 0xCF_222E,
        selection: 0xD8_E7FB,
    },
];

/// 内置主题的配置 ID（不含 `system`），按设置窗口的顺序。
pub fn builtin_theme_ids() -> impl Iterator<Item = &'static str> {
    ["dark", "light"]
        .into_iter()
        .chain(STANDARD_SPECS.iter().map(|spec| spec.id))
}

pub fn is_builtin_theme(name: &str) -> bool {
    builtin_theme_ids().any(|id| id == name)
}

/// 一套内置主题的完整目录项；配置文件里的自定义主题从它继承。
pub fn builtin_theme(id: &str) -> Option<ThemeEntry> {
    Catalog::builtins()
        .entries()
        .iter()
        .find(|entry| entry.id == id)
        .cloned()
}

/// 配置错误提示里列出的合法写法；`system` 不是目录里的主题，单独补在最前。
pub fn theme_choice_list() -> String {
    let mut names = vec!["system"];
    names.extend(builtin_theme_ids());
    names.join(", ")
}

const fn opaque(rgb: u32) -> u32 {
    0xFF00_0000 | (rgb & WHITE_RGB)
}

const fn translucent(alpha: u32, rgb: u32) -> u32 {
    (alpha << 24) | (rgb & WHITE_RGB)
}

/// 向 `b` 混 `percent`%（0 是 `a`，100 是 `b`），输入输出都是不透明的 RRGGBB。
const fn mix_rgb(a: u32, b: u32, percent: u32) -> u32 {
    let inverse = 100 - percent;
    let red = (((a >> 16) & 0xFF) * inverse + ((b >> 16) & 0xFF) * percent + 50) / 100;
    let green = (((a >> 8) & 0xFF) * inverse + ((b >> 8) & 0xFF) * percent + 50) / 100;
    let blue = ((a & 0xFF) * inverse + (b & 0xFF) * percent + 50) / 100;
    (red << 16) | (green << 8) | blue
}

/// 从一组调色锚点展开成 Pikna 需要的完整零件表。深色主题里错误条的红压暗，
/// 不然半透明的红叠到白色图像上会太亮；浅色主题里直接用这套配色的错误红。
const fn standard_theme(spec: BuiltinSpec) -> Theme {
    let dark = matches!(spec.polarity, Polarity::Dark);
    let row_tone = if dark { WHITE_RGB } else { BLACK_RGB };
    let track = mix_rgb(spec.raised, spec.text, 10);
    let error_surface = if dark {
        mix_rgb(spec.error, BLACK_RGB, 45)
    } else {
        spec.error
    };
    let bar_base = if dark {
        mix_rgb(spec.chrome, BLACK_RGB, 45)
    } else {
        spec.chrome
    };
    Theme {
        accent: opaque(spec.accent),
        accent_error: opaque(spec.error),
        text: opaque(spec.text),
        muted: opaque(spec.muted),
        disabled: opaque(mix_rgb(spec.muted, spec.chrome, 45)),
        panel_edge: translucent(0x55, row_tone),
        rule: translucent(0x33, row_tone),
        selection: opaque(spec.selection),
        primary_bg: opaque(spec.primary),
        primary_hover: opaque(mix_rgb(spec.primary, spec.text, 12)),
        primary_text: opaque(spec.primary_text),
        chrome_bg: opaque(spec.chrome),
        chrome_rule: opaque(mix_rgb(spec.chrome, spec.text, if dark { 14 } else { 9 })),
        form: FormTheme {
            panel_bg: translucent(0xF5, spec.panel),
            dock_bg: opaque(spec.panel),
            side_bg: opaque(if dark {
                mix_rgb(spec.chrome, spec.panel, 25)
            } else {
                spec.chrome
            }),
            title_bg: opaque(spec.raised),
            track: opaque(track),
            thumb: opaque(mix_rgb(track, spec.text, 35)),
            field_bg: opaque(spec.inset),
            field_edge: opaque(mix_rgb(spec.inset, spec.text, 32)),
            button_bg: opaque(spec.raised),
            button_hover: opaque(mix_rgb(spec.raised, spec.text, if dark { 12 } else { 6 })),
            row_focus: translucent(0x14, row_tone),
            row_rule: translucent(0x14, row_tone),
            dimmed: translucent(0x99, spec.panel),
        },
        menu: MenuTheme {
            panel_bg: translucent(0xFA, spec.panel),
        },
        toolbar: ToolbarTheme {
            bar_bg: translucent(0xEB, spec.chrome),
            hover_bg: opaque(mix_rgb(spec.chrome, spec.text, if dark { 14 } else { 6 })),
            pressed_bg: opaque(mix_rgb(spec.chrome, spec.text, if dark { 25 } else { 12 })),
            close_hover_bg: opaque(error_surface),
            icon: opaque(spec.text),
            icon_disabled: opaque(mix_rgb(spec.muted, spec.chrome, 45)),
        },
        status: StatusTheme {
            fg: opaque(mix_rgb(spec.text, spec.chrome, 6)),
            fg_state: opaque(spec.muted),
        },
        overlay: OverlayTheme {
            bar_bg: translucent(0xD0, bar_base),
            bar_fg: opaque(spec.text),
            bar_bg_error: translucent(0xE0, error_surface),
            bar_fg_error: opaque(WHITE_RGB),
            panel_bg: translucent(0xF0, spec.panel),
            panel_fg: opaque(mix_rgb(spec.text, spec.chrome, 6)),
        },
        sheet: SheetTheme {
            track: translucent(0x30, row_tone),
            thumb: translucent(0x90, row_tone),
            plot_bg: translucent(0x58, BLACK_RGB),
        },
        thumbs: ThumbsTheme {
            cell_bg: opaque(spec.panel),
            hover: opaque(spec.muted),
            dim: opaque(spec.muted),
            badge_bg: translucent(0xB4, if dark { BLACK_RGB } else { WHITE_RGB }),
            badge_fg: opaque(spec.text),
        },
        gallery: GalleryTheme {
            hover_bg: opaque(if dark {
                mix_rgb(spec.panel, spec.text, 6)
            } else {
                spec.panel
            }),
            select_bg: opaque(if dark {
                mix_rgb(spec.panel, spec.selection, 50)
            } else {
                spec.selection
            }),
            name: opaque(spec.muted),
            name_on: opaque(spec.text),
        },
        navigator: NavigatorTheme {
            plate: translucent(0xE0, bar_base),
            shade: translucent(0x90, BLACK_RGB),
            thumb_bg: opaque(spec.inset),
        },
        welcome: WelcomeTheme {
            primary_down: opaque(mix_rgb(spec.primary, BLACK_RGB, 15)),
            primary_hint: opaque(mix_rgb(spec.primary, spec.primary_text, 82)),
            row_hover: translucent(0x2E, row_tone),
            row_down: translucent(0x47, row_tone),
        },
        compact: CompactTheme {
            bar_bg: opaque(if dark { spec.panel } else { spec.chrome }),
            accent: opaque(spec.primary),
            hover_bg: opaque(mix_rgb(spec.raised, spec.text, if dark { 12 } else { 6 })),
            icon: opaque(spec.text),
            icon_on: opaque(spec.primary_text),
            sep: opaque(mix_rgb(spec.chrome, spec.text, if dark { 28 } else { 26 })),
            combo_bg: opaque(if dark { spec.inset } else { spec.panel }),
            combo_edge: opaque(mix_rgb(spec.inset, spec.text, if dark { 28 } else { 24 })),
            combo_chev_hover: opaque(spec.selection),
            check_edge: opaque(mix_rgb(spec.inset, spec.text, if dark { 46 } else { 52 })),
            track: opaque(track),
            swatch_edge: opaque(spec.muted),
            cur_edge: opaque(spec.text),
            card_bg: opaque(if dark {
                spec.panel
            } else {
                mix_rgb(spec.chrome, spec.panel, 50)
            }),
            card_edge: opaque(mix_rgb(spec.panel, spec.text, if dark { 24 } else { 22 })),
            list_bg: opaque(if dark { spec.inset } else { spec.panel }),
            list_sel_bg: opaque(spec.selection),
        },
    }
}

/// 配置文件里写的一个主题颜色：RGB 一定换；只有写成 `#rrggbbaa` 时才连 alpha 一起换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeColor {
    rgb: u32,
    alpha: Option<u32>,
}

/// `#rgb`、`#rrggbb` 或 `#rrggbbaa`（透明度在最后，与取色复制的写法一致）。
pub fn parse_theme_color(text: &str) -> Option<ThemeColor> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => {
            let [r, g, b] = [(n >> 8) & 0xF, (n >> 4) & 0xF, n & 0xF].map(|v| v * 17);
            Some(ThemeColor {
                rgb: (r << 16) | (g << 8) | b,
                alpha: None,
            })
        }
        6 => Some(ThemeColor {
            rgb: n,
            alpha: None,
        }),
        8 => Some(ThemeColor {
            rgb: n >> 8,
            alpha: Some(n & 0xFF),
        }),
        _ => None,
    }
}

fn theme_color_slot<'a>(theme: &'a mut Theme, key: &str) -> Option<&'a mut u32> {
    match key {
        "accent" => Some(&mut theme.accent),
        "accent_error" => Some(&mut theme.accent_error),
        "text" => Some(&mut theme.text),
        "muted" => Some(&mut theme.muted),
        "disabled" => Some(&mut theme.disabled),
        "panel_edge" => Some(&mut theme.panel_edge),
        "rule" => Some(&mut theme.rule),
        "selection" => Some(&mut theme.selection),
        "primary_bg" => Some(&mut theme.primary_bg),
        "primary_hover" => Some(&mut theme.primary_hover),
        "primary_text" => Some(&mut theme.primary_text),
        "chrome_bg" => Some(&mut theme.chrome_bg),
        "chrome_rule" => Some(&mut theme.chrome_rule),
        "form_panel_bg" => Some(&mut theme.form.panel_bg),
        "form_dock_bg" => Some(&mut theme.form.dock_bg),
        "form_side_bg" => Some(&mut theme.form.side_bg),
        "form_title_bg" => Some(&mut theme.form.title_bg),
        "form_track" => Some(&mut theme.form.track),
        "form_thumb" => Some(&mut theme.form.thumb),
        "form_field_bg" => Some(&mut theme.form.field_bg),
        "form_field_edge" => Some(&mut theme.form.field_edge),
        "form_button_bg" => Some(&mut theme.form.button_bg),
        "form_button_hover" => Some(&mut theme.form.button_hover),
        "form_row_focus" => Some(&mut theme.form.row_focus),
        "form_row_rule" => Some(&mut theme.form.row_rule),
        "form_dimmed" => Some(&mut theme.form.dimmed),
        "menu_panel_bg" => Some(&mut theme.menu.panel_bg),
        "toolbar_bar_bg" => Some(&mut theme.toolbar.bar_bg),
        "toolbar_hover_bg" => Some(&mut theme.toolbar.hover_bg),
        "toolbar_pressed_bg" => Some(&mut theme.toolbar.pressed_bg),
        "toolbar_close_hover_bg" => Some(&mut theme.toolbar.close_hover_bg),
        "toolbar_icon" => Some(&mut theme.toolbar.icon),
        "toolbar_icon_disabled" => Some(&mut theme.toolbar.icon_disabled),
        "status_fg" => Some(&mut theme.status.fg),
        "status_fg_state" => Some(&mut theme.status.fg_state),
        "overlay_bar_bg" => Some(&mut theme.overlay.bar_bg),
        "overlay_bar_fg" => Some(&mut theme.overlay.bar_fg),
        "overlay_bar_bg_error" => Some(&mut theme.overlay.bar_bg_error),
        "overlay_bar_fg_error" => Some(&mut theme.overlay.bar_fg_error),
        "overlay_panel_bg" => Some(&mut theme.overlay.panel_bg),
        "overlay_panel_fg" => Some(&mut theme.overlay.panel_fg),
        "sheet_track" => Some(&mut theme.sheet.track),
        "sheet_thumb" => Some(&mut theme.sheet.thumb),
        "sheet_plot_bg" => Some(&mut theme.sheet.plot_bg),
        "thumbs_cell_bg" => Some(&mut theme.thumbs.cell_bg),
        "thumbs_hover" => Some(&mut theme.thumbs.hover),
        "thumbs_dim" => Some(&mut theme.thumbs.dim),
        "thumbs_badge_bg" => Some(&mut theme.thumbs.badge_bg),
        "thumbs_badge_fg" => Some(&mut theme.thumbs.badge_fg),
        "gallery_hover_bg" => Some(&mut theme.gallery.hover_bg),
        "gallery_select_bg" => Some(&mut theme.gallery.select_bg),
        "gallery_name" => Some(&mut theme.gallery.name),
        "gallery_name_on" => Some(&mut theme.gallery.name_on),
        "navigator_plate" => Some(&mut theme.navigator.plate),
        "navigator_shade" => Some(&mut theme.navigator.shade),
        "navigator_thumb_bg" => Some(&mut theme.navigator.thumb_bg),
        "welcome_primary_down" => Some(&mut theme.welcome.primary_down),
        "welcome_primary_hint" => Some(&mut theme.welcome.primary_hint),
        "welcome_row_hover" => Some(&mut theme.welcome.row_hover),
        "welcome_row_down" => Some(&mut theme.welcome.row_down),
        "compact_bar_bg" => Some(&mut theme.compact.bar_bg),
        "compact_accent" => Some(&mut theme.compact.accent),
        "compact_hover_bg" => Some(&mut theme.compact.hover_bg),
        "compact_icon" => Some(&mut theme.compact.icon),
        "compact_icon_on" => Some(&mut theme.compact.icon_on),
        "compact_sep" => Some(&mut theme.compact.sep),
        "compact_combo_bg" => Some(&mut theme.compact.combo_bg),
        "compact_combo_edge" => Some(&mut theme.compact.combo_edge),
        "compact_combo_chev_hover" => Some(&mut theme.compact.combo_chev_hover),
        "compact_check_edge" => Some(&mut theme.compact.check_edge),
        "compact_track" => Some(&mut theme.compact.track),
        "compact_swatch_edge" => Some(&mut theme.compact.swatch_edge),
        "compact_cur_edge" => Some(&mut theme.compact.cur_edge),
        "compact_card_bg" => Some(&mut theme.compact.card_bg),
        "compact_card_edge" => Some(&mut theme.compact.card_edge),
        "compact_list_bg" => Some(&mut theme.compact.list_bg),
        "compact_list_sel_bg" => Some(&mut theme.compact.list_sel_bg),
        _ => None,
    }
}

/// 覆盖 `theme` 里叫 `key` 的颜色；不认识这个名字时不碰主题。
pub fn apply_theme_color(theme: &mut Theme, key: &str, color: ThemeColor) -> bool {
    let Some(slot) = theme_color_slot(theme, key) else {
        return false;
    };
    *slot = match color.alpha {
        Some(alpha) => (alpha << 24) | color.rgb,
        None => (*slot & 0xFF00_0000) | color.rgb,
    };
    true
}

/// 主题是深是浅（系统标题栏等系统界面要按它配合）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    Dark,
    Light,
}

/// 系统现在的明暗偏好；读不到、无偏好或失败都是 [`SystemTheme::Unknown`]。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemTheme {
    Dark,
    Light,
    Unknown,
}

/// 主题目录里的一套主题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeEntry {
    pub id: String,
    /// 设置窗口里的名字；`dark` 与 `light` 会再按界面语言翻成“深色/浅色”，这里保留英文原名。
    pub label: String,
    pub polarity: Polarity,
    pub theme: Theme,
    /// 配置文件里定义的自定义主题；内置主题是 false。
    pub custom: bool,
}

/// 运行时可选的主题目录：先是内置主题，配置文件里有效的自定义主题追加在后面。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    entries: Vec<ThemeEntry>,
}

impl Catalog {
    /// 按设置窗口里排好的顺序列出内置主题。
    pub fn builtins() -> Catalog {
        let mut entries: Vec<ThemeEntry> = [
            ("dark", "Dark", Polarity::Dark, DARK),
            ("light", "Light", Polarity::Light, LIGHT),
        ]
        .into_iter()
        .map(|(id, label, polarity, theme)| ThemeEntry {
            id: id.to_string(),
            label: label.to_string(),
            polarity,
            theme,
            custom: false,
        })
        .collect();
        entries.extend(STANDARD_SPECS.iter().map(|spec| ThemeEntry {
            id: spec.id.to_string(),
            label: spec.label.to_string(),
            polarity: spec.polarity,
            theme: standard_theme(*spec),
            custom: false,
        }));
        Catalog { entries }
    }

    pub fn entries(&self) -> &[ThemeEntry] {
        &self.entries
    }

    /// 把一套配置文件里的自定义主题追加到目录末尾（配置里的先后就是这里的前后）。
    pub fn push_custom(&mut self, mut entry: ThemeEntry) {
        entry.custom = true;
        self.entries.push(entry);
    }

    /// 解析用户偏好：`None`、`system` 或找不到的名字都按跟随系统；系统不明时用深色。
    pub fn resolve(&self, preference: Option<&str>, system: SystemTheme) -> Theme {
        self.resolve_entry(preference, system)
            .map(|entry| entry.theme)
            .unwrap_or(DARK)
    }

    fn resolve_entry(&self, preference: Option<&str>, system: SystemTheme) -> Option<&ThemeEntry> {
        if let Some(name) = preference.filter(|name| *name != "system") {
            if let Some(entry) = self.entries.iter().find(|entry| entry.id == name) {
                return Some(entry);
            }
        }
        let wanted = match system {
            SystemTheme::Dark | SystemTheme::Unknown => "dark",
            SystemTheme::Light => "light",
        };
        self.entries
            .iter()
            .find(|entry| entry.id == wanted)
            .or_else(|| self.entries.iter().find(|entry| entry.id == "dark"))
    }

    fn has(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.id == name)
    }
}

/// 换用户偏好的结果。`entered_system` 单独标出“从固定主题退回跟随系统”：
/// Linux 平时不查系统明暗，这一刻要补查一次，才能马上按当前系统换。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreferenceChange {
    pub changed: bool,
    pub entered_system: bool,
}

/// 应用当前的主题状态：目录、用户偏好、系统明暗与解析出来的整表。
#[derive(Clone, Debug)]
pub struct ThemeState {
    catalog: Catalog,
    preference: String,
    system: SystemTheme,
    theme: Theme,
}

impl ThemeState {
    pub fn new(catalog: Catalog, preference: Option<&str>, system: SystemTheme) -> ThemeState {
        let preference = canonical_preference(&catalog, preference);
        let theme = catalog.resolve(Some(&preference), system);
        ThemeState {
            catalog,
            preference,
            system,
            theme,
        }
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn preference(&self) -> &str {
        &self.preference
    }

    pub fn follows_system(&self) -> bool {
        self.preference == "system"
    }

    /// 当前解析出来的主题是深是浅。
    pub fn polarity(&self) -> Polarity {
        self.catalog
            .resolve_entry(Some(&self.preference), self.system)
            .map(|entry| entry.polarity)
            .unwrap_or(Polarity::Dark)
    }

    /// 换上新读出来的主题目录。偏好没变、但同名自定义主题的颜色改了也算变；
    /// 当前主题被删掉时退回跟随系统。
    pub fn set_catalog(&mut self, catalog: Catalog) -> PreferenceChange {
        let old_preference = self.preference.clone();
        let old_theme = self.theme;
        let was_system = self.follows_system();
        self.catalog = catalog;
        self.preference = canonical_preference(&self.catalog, Some(&self.preference));
        self.refresh();
        PreferenceChange {
            changed: self.preference != old_preference || self.theme != old_theme,
            entered_system: !was_system && self.follows_system(),
        }
    }

    /// 换用户偏好。`changed` 表示偏好变了，调用处应当重排/重画相关窗口。
    pub fn set_preference(&mut self, preference: Option<&str>) -> PreferenceChange {
        let preference = canonical_preference(&self.catalog, preference);
        if preference == self.preference {
            return PreferenceChange::default();
        }
        let was_system = self.follows_system();
        self.preference = preference;
        self.refresh();
        PreferenceChange {
            changed: true,
            entered_system: !was_system && self.follows_system(),
        }
    }

    /// 系统明暗变了。固定主题时只记住它，不返回到处重画；跟随系统时立即换表。
    pub fn set_system(&mut self, system: SystemTheme) -> bool {
        if system == self.system {
            return false;
        }
        let follows = self.follows_system();
        self.system = system;
        self.refresh();
        follows
    }

    fn refresh(&mut self) {
        self.theme = self.catalog.resolve(Some(&self.preference), self.system);
    }
}

fn canonical_preference(catalog: &Catalog, preference: Option<&str>) -> String {
    preference
        .filter(|name| *name == "system" || catalog.has(name))
        .unwrap_or("system")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dark_theme_keeps_the_existing_interface_colors() {
        assert_eq!(DARK.accent, 0xFF8A_B4F8);
        assert_eq!(DARK.accent_error, 0xFFFF_8A80);
        assert_eq!(DARK.text, 0xFFE8_EAED);
        assert_eq!(DARK.muted, 0xFF9A_A0A6);
        assert_eq!(DARK.disabled, 0xFF6B_6F73);
        assert_eq!(DARK.panel_edge, 0x55FF_FFFF);
        assert_eq!(DARK.rule, 0x33FF_FFFF);
        assert_eq!(DARK.selection, 0xFF3B_5FA8);
        assert_eq!(DARK.primary_bg, 0xFF33_67D6);
        assert_eq!(DARK.primary_hover, 0xFF4A_7BE8);
        assert_eq!(DARK.primary_text, 0xFFFF_FFFF);
        assert_eq!(DARK.chrome_bg, 0xFF1E_1E1E);
        assert_eq!(DARK.chrome_rule, 0xFF3A_3A3A);

        assert_eq!(DARK.form.panel_bg, 0xF524_2424);
        assert_eq!(DARK.form.dock_bg, 0xFF24_2424);
        assert_eq!(DARK.form.side_bg, 0xFF1D_1E20);
        assert_eq!(DARK.form.title_bg, 0xFF2C_2D30);
        assert_eq!(DARK.form.track, 0xFF4A_4D52);
        assert_eq!(DARK.form.thumb, 0xFFF1_F3F4);
        assert_eq!(DARK.form.field_bg, 0xFF17_181A);
        assert_eq!(DARK.form.field_edge, 0xFF5F_6368);
        assert_eq!(DARK.form.button_bg, 0xFF3C_4043);
        assert_eq!(DARK.form.button_hover, 0xFF4B_4F53);
        assert_eq!(DARK.form.row_focus, 0x14FF_FFFF);
        assert_eq!(DARK.form.row_rule, 0x14FF_FFFF);
        assert_eq!(DARK.form.dimmed, 0x9924_2424);

        assert_eq!(DARK.menu.panel_bg, 0xFA24_2424);

        assert_eq!(DARK.toolbar.bar_bg, 0xEB1E_1E1E);
        assert_eq!(DARK.toolbar.hover_bg, 0xFF3E_3E3E);
        assert_eq!(DARK.toolbar.pressed_bg, 0xFF56_5656);
        assert_eq!(DARK.toolbar.close_hover_bg, 0xFFC4_2B1C);
        assert_eq!(DARK.toolbar.icon, 0xFFED_EDED);
        assert_eq!(DARK.toolbar.icon_disabled, 0xFF6E_6E6E);

        assert_eq!(DARK.status.fg, 0xFFD8_D8D8);
        assert_eq!(DARK.status.fg_state, 0xFFA8_A8A8);

        assert_eq!(DARK.overlay.bar_bg, 0xD014_1414);
        assert_eq!(DARK.overlay.bar_fg, 0xFFF2_F2F2);
        assert_eq!(DARK.overlay.bar_bg_error, 0xE056_1414);
        assert_eq!(DARK.overlay.bar_fg_error, 0xFFFF_E0DC);
        assert_eq!(DARK.overlay.panel_bg, 0xF033_3333);
        assert_eq!(DARK.overlay.panel_fg, 0xFFD8_D8D8);

        assert_eq!(DARK.sheet.track, 0x30FF_FFFF);
        assert_eq!(DARK.sheet.thumb, 0x90FF_FFFF);
        assert_eq!(DARK.sheet.plot_bg, 0x5800_0000);

        assert_eq!(DARK.thumbs.cell_bg, 0xFF2B_2B2B);
        assert_eq!(DARK.thumbs.hover, 0xFF9A_9A9A);
        assert_eq!(DARK.thumbs.dim, 0xFF8A_8A8A);

        assert_eq!(DARK.gallery.hover_bg, 0xFF2A_2A2A);
        assert_eq!(DARK.gallery.select_bg, 0xFF26_364D);
        assert_eq!(DARK.gallery.name, 0xFFB4_B4B4);
        assert_eq!(DARK.gallery.name_on, 0xFFFF_FFFF);

        assert_eq!(DARK.navigator.plate, 0xE014_1414);
        assert_eq!(DARK.navigator.shade, 0x9000_0000);
        assert_eq!(DARK.navigator.thumb_bg, 0xFF20_2020);

        assert_eq!(DARK.welcome.primary_down, 0xFF2A_58BC);
        assert_eq!(DARK.welcome.primary_hint, 0xFFC9_D8F8);
        assert_eq!(DARK.welcome.row_hover, 0x2EFF_FFFF);
        assert_eq!(DARK.welcome.row_down, 0x47FF_FFFF);
    }

    #[test]
    fn the_light_theme_has_a_neutral_system_palette() {
        assert_eq!(LIGHT.accent, 0xFF1A_73E8);
        assert_eq!(LIGHT.accent_error, 0xFFD9_3025);
        assert_eq!(LIGHT.text, 0xFF20_2124);
        assert_eq!(LIGHT.chrome_bg, 0xFFF1_F3F4);
        assert_eq!(LIGHT.form.dock_bg, 0xFFFF_FFFF);
        assert_eq!(LIGHT.selection, 0xFFD7_E6F8);
        assert_eq!(LIGHT.primary_bg, 0xFF1A_73E8);
    }

    fn luminance(rgb: u32) -> f64 {
        let channel = |v: u32| {
            let v = v as f64 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel((rgb >> 16) & 0xFF)
            + 0.7152 * channel((rgb >> 8) & 0xFF)
            + 0.0722 * channel(rgb & 0xFF)
    }

    fn contrast(fg: u32, bg: u32) -> f64 {
        let (a, b) = (luminance(fg), luminance(bg));
        let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// 半透明的 `color` 叠在全黑或全白底上，取更差的一种对比度。
    fn worst_contrast(fg: u32, color: u32) -> f64 {
        let alpha = (color >> 24) as f64 / 255.0;
        let composite = |backdrop: u32| {
            let mut out = 0xFF00_0000;
            for shift in [16, 8, 0] {
                let c = ((color >> shift) & 0xFF) as f64;
                let b = ((backdrop >> shift) & 0xFF) as f64;
                out |= ((alpha * c + (1.0 - alpha) * b).round() as u32) << shift;
            }
            out
        };
        if alpha >= 1.0 {
            return contrast(fg, color);
        }
        contrast(fg, composite(0)).min(contrast(fg, composite(0xFF_FFFF)))
    }

    fn assert_ratio(what: &str, fg: u32, bg: u32, least: f64) {
        let ratio = worst_contrast(fg, bg);
        assert!(
            ratio >= least,
            "{what}: {ratio:.2}:1，不到 {least:.2}:1（fg #{fg:08x}, bg #{bg:08x}）"
        );
    }

    #[test]
    fn builtin_themes_keep_critical_text_readable() {
        for theme in Catalog::builtins()
            .entries()
            .iter()
            .map(|entry| entry.theme)
        {
            // 正文在不透明的窗口、表单、输入框与按钮底上至少 4.5:1
            for bg in [
                theme.chrome_bg,
                theme.form.dock_bg,
                theme.form.side_bg,
                theme.form.title_bg,
                theme.form.field_bg,
                theme.form.button_bg,
            ] {
                assert_ratio("正文/主表面", theme.text, bg, 4.5);
            }
            // 次要文字至少 3.5:1（按钮正文不是次要文字，不拿按钮底测它）
            for bg in [
                theme.chrome_bg,
                theme.form.dock_bg,
                theme.form.side_bg,
                theme.form.title_bg,
                theme.form.field_bg,
            ] {
                assert_ratio("次要文字/主表面", theme.muted, bg, 3.5);
            }
            // 面板、菜单与工具栏这些半透明层：按黑底与白底两种最坏情况合成后再测
            for bg in [
                theme.form.panel_bg,
                theme.menu.panel_bg,
                theme.toolbar.bar_bg,
                theme.overlay.panel_bg,
            ] {
                assert_ratio("正文/半透明表面", theme.text, bg, 4.5);
                assert_ratio("次要文字/半透明表面", theme.muted, bg, 3.5);
            }
            assert_ratio("工具栏图标", theme.toolbar.icon, theme.toolbar.bar_bg, 4.5);
            assert_ratio("选中行正文", theme.text, theme.selection, 4.5);
            assert_ratio("主按钮正文", theme.primary_text, theme.primary_bg, 4.5);
            assert_ratio(
                "主按钮次要提示",
                theme.welcome.primary_hint,
                theme.primary_bg,
                3.5,
            );
            assert_ratio("强调色", theme.accent, theme.chrome_bg, 4.0);
            assert_ratio("错误强调色", theme.accent_error, theme.chrome_bg, 4.0);
            assert_ratio(
                "信息条正文",
                theme.overlay.bar_fg,
                theme.overlay.bar_bg,
                4.5,
            );
            assert_ratio(
                "错误条正文",
                theme.overlay.bar_fg_error,
                theme.overlay.bar_bg_error,
                4.5,
            );
            assert_ratio("状态栏正文", theme.status.fg, theme.chrome_bg, 4.5);
            assert_ratio(
                "状态栏次要文字",
                theme.status.fg_state,
                theme.chrome_bg,
                3.5,
            );
        }
    }

    #[test]
    fn the_builtin_catalog_has_the_standard_themes_in_the_settings_order() {
        let catalog = Catalog::builtins();
        let rows: Vec<(&str, &str, Polarity)> = catalog
            .entries()
            .iter()
            .map(|entry| (entry.id.as_str(), entry.label.as_str(), entry.polarity))
            .collect();
        assert_eq!(
            rows,
            [
                ("dark", "Dark", Polarity::Dark),
                ("light", "Light", Polarity::Light),
                ("nord", "Nord", Polarity::Dark),
                ("dracula", "Dracula", Polarity::Dark),
                ("solarized-dark", "Solarized Dark", Polarity::Dark),
                ("solarized-light", "Solarized Light", Polarity::Light),
                ("one-dark", "One Dark", Polarity::Dark),
                ("one-light", "One Light", Polarity::Light),
                ("gruvbox-dark", "Gruvbox Dark", Polarity::Dark),
                ("gruvbox-light", "Gruvbox Light", Polarity::Light),
                ("github-dark", "GitHub Dark", Polarity::Dark),
                ("github-light", "GitHub Light", Polarity::Light),
            ]
        );
    }

    #[test]
    fn the_standard_themes_keep_their_palette_anchors() {
        let catalog = Catalog::builtins();
        let entry = |id: &str| {
            catalog
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .unwrap_or_else(|| panic!("目录里没有 {id}"))
        };
        let anchors = |id: &str| {
            let theme = &entry(id).theme;
            (
                theme.chrome_bg,
                theme.form.dock_bg,
                theme.form.title_bg,
                theme.form.field_bg,
                theme.text,
                theme.muted,
                theme.accent,
                theme.primary_bg,
                theme.primary_text,
                theme.accent_error,
                theme.selection,
            )
        };
        assert_eq!(
            anchors("nord"),
            (
                0xFF2E_3440,
                0xFF3B_4252,
                0xFF43_4C5E,
                0xFF24_2933,
                0xFFEC_EFF4,
                0xFF9F_B0C1,
                0xFF88_C0D0,
                0xFF88_C0D0,
                0xFF00_0000,
                0xFFCC_8188,
                0xFF43_4C5E,
            )
        );
        assert_eq!(
            anchors("dracula"),
            (
                0xFF28_2A36,
                0xFF34_3746,
                0xFF44_475A,
                0xFF19_1A21,
                0xFFF8_F8F2,
                0xFFA6_ACCD,
                0xFFBD_93F9,
                0xFFBD_93F9,
                0xFF00_0000,
                0xFFFF_5555,
                0xFF44_475A,
            )
        );
        assert_eq!(
            anchors("solarized-dark"),
            (
                0xFF00_2B36,
                0xFF06_313B,
                0xFF0B_3B48,
                0xFF00_1F27,
                0xFFA3_AFAF,
                0xFF83_9496,
                0xFF26_8BD2,
                0xFF26_8BD2,
                0xFF00_0000,
                0xFFE3_5B59,
                0xFF0B_3B48,
            )
        );
        assert_eq!(
            anchors("one-dark"),
            (
                0xFF28_2C34,
                0xFF2C_313C,
                0xFF3A_4050,
                0xFF21_252B,
                0xFFAB_B2BF,
                0xFF98_A2B3,
                0xFF61_AFEF,
                0xFF61_AFEF,
                0xFF00_0000,
                0xFFE0_6C75,
                0xFF3A_4050,
            )
        );
        assert_eq!(
            anchors("gruvbox-dark"),
            (
                0xFF28_2828,
                0xFF3C_3836,
                0xFF50_4945,
                0xFF1D_2021,
                0xFFEB_DBB2,
                0xFFB5_A687,
                0xFF83_A598,
                0xFF83_A598,
                0xFF00_0000,
                0xFFFB_4934,
                0xFF50_4945,
            )
        );
        assert_eq!(
            anchors("github-dark"),
            (
                0xFF0D_1117,
                0xFF16_1B22,
                0xFF21_262D,
                0xFF01_0409,
                0xFFE6_EDF3,
                0xFF8C_929A,
                0xFF2F_81F7,
                0xFF1F_6FEB,
                0xFFFF_FFFF,
                0xFFF8_5149,
                0xFF16_3F7C,
            )
        );
        assert_eq!(
            anchors("solarized-light"),
            (
                0xFFEE_E8D5,
                0xFFFD_F6E3,
                0xFFE5_DFCA,
                0xFFF8_F1DD,
                0xFF30_474D,
                0xFF52_6D73,
                0xFF1E_6FA8,
                0xFF1E_6FA8,
                0xFFFF_FFFF,
                0xFFB3_261E,
                0xFFD9_D2BD,
            )
        );
        assert_eq!(
            anchors("one-light"),
            (
                0xFFFA_FAFA,
                0xFFFF_FFFF,
                0xFFE0_E1E4,
                0xFFF0_F0F1,
                0xFF38_3A42,
                0xFF6D_6F75,
                0xFF38_66D0,
                0xFF38_66D0,
                0xFFFF_FFFF,
                0xFFCA_1243,
                0xFFD3_DCFA,
            )
        );
        assert_eq!(
            anchors("gruvbox-light"),
            (
                0xFFEB_DBB2,
                0xFFFB_F1C7,
                0xFFD5_C4A1,
                0xFFF2_E5BC,
                0xFF3C_3836,
                0xFF66_5F52,
                0xFF07_6678,
                0xFF07_6678,
                0xFFFF_FFFF,
                0xFF9D_0006,
                0xFFD5_C4A1,
            )
        );
        assert_eq!(
            anchors("github-light"),
            (
                0xFFF6_F8FA,
                0xFFFF_FFFF,
                0xFFEA_EEF2,
                0xFFF6_F8FA,
                0xFF1F_2328,
                0xFF59_636E,
                0xFF09_69DA,
                0xFF09_69DA,
                0xFFFF_FFFF,
                0xFFCF_222E,
                0xFFD8_E7FB,
            )
        );
    }

    #[test]
    fn the_builtin_catalog_resolves_system_and_fixed_themes() {
        let catalog = Catalog::builtins();
        assert_eq!(catalog.entries()[0].polarity, Polarity::Dark);
        assert_eq!(catalog.entries()[1].polarity, Polarity::Light);

        assert_eq!(catalog.resolve(None, SystemTheme::Dark).accent, DARK.accent);
        assert_eq!(
            catalog.resolve(None, SystemTheme::Light).accent,
            LIGHT.accent
        );
        assert_eq!(
            catalog.resolve(None, SystemTheme::Unknown).accent,
            DARK.accent
        );
        assert_eq!(
            catalog.resolve(Some("system"), SystemTheme::Light).accent,
            LIGHT.accent
        );
        assert_eq!(
            catalog.resolve(Some("light"), SystemTheme::Dark).accent,
            LIGHT.accent
        );
        assert_eq!(
            catalog.resolve(Some("nord"), SystemTheme::Light).accent,
            0xFF88_C0D0
        );
        assert_eq!(
            catalog.resolve(Some("missing"), SystemTheme::Light).accent,
            LIGHT.accent
        );
    }

    #[test]
    fn entering_system_mode_is_reported_so_linux_can_query_the_os() {
        let mut state = ThemeState::new(Catalog::builtins(), Some("light"), SystemTheme::Dark);

        let change = state.set_preference(Some("system"));
        assert!(change.changed);
        assert!(change.entered_system);

        let change = state.set_preference(Some("system"));
        assert!(!change.changed);
        assert!(!change.entered_system);

        let change = state.set_preference(Some("dark"));
        assert!(change.changed);
        assert!(!change.entered_system);

        let change = state.set_preference(Some("missing"));
        assert!(
            change.changed,
            "无效名字退回 system，也是从固定进入跟随系统"
        );
        assert!(change.entered_system);
    }

    #[test]
    fn the_theme_state_follows_the_system_only_while_system_is_selected() {
        let mut state = ThemeState::new(Catalog::builtins(), None, SystemTheme::Dark);
        assert_eq!(state.theme().accent, DARK.accent);
        assert_eq!(state.preference(), "system");
        assert!(state.follows_system());
        assert_eq!(state.polarity(), Polarity::Dark);

        assert!(state.set_system(SystemTheme::Light));
        assert_eq!(state.theme().accent, LIGHT.accent);
        assert!(!state.set_system(SystemTheme::Light));

        // 固定成浅色以后，系统再变深也不动
        assert!(state.set_preference(Some("light")).changed);
        assert_eq!(state.preference(), "light");
        assert!(!state.follows_system());
        assert!(!state.set_system(SystemTheme::Dark));
        assert_eq!(state.theme().accent, LIGHT.accent);

        // 回到跟随系统后，已经变深的系统立即反映出来
        assert!(state.set_preference(Some("system")).changed);
        assert_eq!(state.theme().accent, DARK.accent);
        assert!(state.follows_system());
    }
    #[test]
    fn custom_theme_colors_keep_the_base_alpha_unless_it_is_written() {
        let mut theme = LIGHT;
        let alpha = theme.form.panel_bg & 0xFF00_0000;

        let color = parse_theme_color("#123").expect("#rgb 是颜色");
        assert!(apply_theme_color(&mut theme, "form_panel_bg", color));
        assert_eq!(theme.form.panel_bg, alpha | 0x0011_2233);

        let color = parse_theme_color("#445566").expect("#rrggbb 是颜色");
        assert!(apply_theme_color(&mut theme, "form_panel_bg", color));
        assert_eq!(theme.form.panel_bg, alpha | 0x0044_5566);

        let color = parse_theme_color("#77889980").expect("#rrggbbaa 是颜色");
        assert!(apply_theme_color(&mut theme, "form_panel_bg", color));
        assert_eq!(theme.form.panel_bg, 0x8077_8899);

        for bad in [
            "", "123456", "#12", "#1234", "#12345", "#1234567", "#gggggg",
        ] {
            assert!(parse_theme_color(bad).is_none(), "{bad} 不该是主题颜色");
        }
        assert!(!apply_theme_color(
            &mut theme,
            "no_such_token",
            parse_theme_color("#123456").unwrap()
        ));
    }

    #[test]
    fn every_theme_token_can_be_overridden_by_a_custom_theme() {
        const TOKENS: [&str; 60] = [
            "accent",
            "accent_error",
            "text",
            "muted",
            "disabled",
            "panel_edge",
            "rule",
            "selection",
            "primary_bg",
            "primary_hover",
            "primary_text",
            "chrome_bg",
            "chrome_rule",
            "form_panel_bg",
            "form_dock_bg",
            "form_side_bg",
            "form_title_bg",
            "form_track",
            "form_thumb",
            "form_field_bg",
            "form_field_edge",
            "form_button_bg",
            "form_button_hover",
            "form_row_focus",
            "form_row_rule",
            "form_dimmed",
            "menu_panel_bg",
            "toolbar_bar_bg",
            "toolbar_hover_bg",
            "toolbar_pressed_bg",
            "toolbar_close_hover_bg",
            "toolbar_icon",
            "toolbar_icon_disabled",
            "status_fg",
            "status_fg_state",
            "overlay_bar_bg",
            "overlay_bar_fg",
            "overlay_bar_bg_error",
            "overlay_bar_fg_error",
            "overlay_panel_bg",
            "overlay_panel_fg",
            "sheet_track",
            "sheet_thumb",
            "sheet_plot_bg",
            "thumbs_cell_bg",
            "thumbs_hover",
            "thumbs_dim",
            "thumbs_badge_bg",
            "thumbs_badge_fg",
            "gallery_hover_bg",
            "gallery_select_bg",
            "gallery_name",
            "gallery_name_on",
            "navigator_plate",
            "navigator_shade",
            "navigator_thumb_bg",
            "welcome_primary_down",
            "welcome_primary_hint",
            "welcome_row_hover",
            "welcome_row_down",
        ];
        let unique: std::collections::BTreeSet<_> = TOKENS.into_iter().collect();
        assert_eq!(unique.len(), TOKENS.len(), "token 清单里有重复");
        let color = parse_theme_color("#123456").unwrap();
        for token in TOKENS {
            let mut theme = DARK;
            assert!(
                apply_theme_color(&mut theme, token, color),
                "{token} 不能覆盖"
            );
            assert_ne!(theme, DARK, "{token} 覆盖后主题没有变化");
        }
    }

    #[test]
    fn replacing_the_catalog_reloads_custom_themes_and_falls_back_when_one_is_removed() {
        let mut catalog = Catalog::builtins();
        let mut mine = catalog
            .entries()
            .iter()
            .find(|entry| entry.id == "light")
            .expect("内置浅色")
            .clone();
        mine.id = "mine".to_string();
        mine.label = "mine".to_string();
        mine.custom = true;
        mine.theme.accent = 0xFF11_2233;
        catalog.push_custom(mine.clone());

        let mut state = ThemeState::new(catalog, Some("mine"), SystemTheme::Light);
        assert_eq!(state.theme().accent, 0xFF11_2233);
        assert_eq!(state.polarity(), Polarity::Light);

        // 同名自定义主题在配置文件里改了颜色：偏好没变，解析出来的表也要立即换
        let mut next = Catalog::builtins();
        mine.theme.accent = 0xFF44_5566;
        next.push_custom(mine);
        let change = state.set_catalog(next);
        assert!(change.changed, "自定义主题改了颜色要重画");
        assert!(!change.entered_system);
        assert_eq!(state.theme().accent, 0xFF44_5566);

        // 这套自定义主题被删掉：退回跟随系统；Linux 要靠 entered_system 补查一次系统明暗
        let change = state.set_catalog(Catalog::builtins());
        assert!(change.changed);
        assert!(change.entered_system);
        assert_eq!(state.preference(), "system");
        assert_eq!(state.theme().accent, LIGHT.accent);
    }
}
