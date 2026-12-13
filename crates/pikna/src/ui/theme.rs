//! 界面主题：核心自绘界面零件共用的一张颜色表。
//!
//! 颜色写成 `0xAARRGGBB`，alpha 是不透明度（与 [`super::canvas`] 的约定一致）。现在只有深色表；
//! 画布底色仍是 `view.background` 自己的设置，不属于这里。直方图的红绿蓝通道色、标注调色板这类
//! 有内容语义的颜色也不进这张表；裁剪、旋转、透视等编辑参考线与贴图窗口的颜色尚未全部收拢。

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
};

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
}
