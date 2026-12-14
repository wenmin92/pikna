//! 界面主题：核心自绘界面零件共用的一张颜色表。
//!
//! 颜色写成 `0xAARRGGBB`，alpha 是不透明度（与 [`super::canvas`] 的约定一致）。目前有深色与浅色两套
//! 内置表，运行时再按 `ui.theme` 与系统明暗解析出当前那一张。画布底色仍是 `view.background` 自己的设置，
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
};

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

/// 运行时可选的主题目录。现在只有内置主题；配置文件里的自定义主题之后追加进来。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    entries: Vec<ThemeEntry>,
}

impl Catalog {
    /// 按设置窗口里排好的顺序列出内置主题。
    pub fn builtins() -> Catalog {
        let entries = [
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
        Catalog { entries }
    }

    pub fn entries(&self) -> &[ThemeEntry] {
        &self.entries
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

    #[cfg(test)]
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
    fn dark_and_light_keep_critical_text_readable() {
        for theme in [DARK, LIGHT] {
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
    fn the_builtin_catalog_resolves_system_and_fixed_themes() {
        let catalog = Catalog::builtins();
        assert_eq!(catalog.entries()[0].id, "dark");
        assert_eq!(catalog.entries()[1].id, "light");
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
}
