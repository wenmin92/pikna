//! 程序自己记的状态：关掉再打开还想留着的小事（信息条开关、转换面板上次的选项）。
//!
//! 和用户写的 `config.toml` 分开存：状态每次变动都要重写整个文件，用户的注释与排版会被冲掉，
//! 所以程序只写这一份，从不动 `config.toml`。读的时候宽松：不认识的、类型不对的、越界的
//! 一律当没写，用默认值，不报错——状态文件坏了不该吓到人。

use std::path::PathBuf;

use super::toml::{self, Value};
use crate::encode::{Options, PngLevel, Sampling};
use crate::folder::{Order, SortKey};
use crate::i18n::tr;

/// PNG、GIF、BMP 的几项选项（颜色数、抖动、PNG 压缩力度）：另存为与批量转换两个面板各记一份。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorPrefs {
    /// 颜色数的上限，2..=256；0 是不限（见 [`Options::colors`]）。
    pub colors: u16,
    /// 减色时用抖动。
    pub dither: bool,
    /// PNG 的压缩力度。
    pub png_level: PngLevel,
}

impl Default for ColorPrefs {
    fn default() -> Self {
        let defaults = Options::default();
        Self {
            colors: 0,
            dither: defaults.dither,
            png_level: defaults.png_level,
        }
    }
}

impl ColorPrefs {
    /// 颜色数能填的最大值：索引色图像最多 256 项。
    pub const MAX_COLORS: u16 = 256;

    /// 套到编码参数上。
    pub fn apply(&self, opts: &mut Options) {
        opts.colors = (self.colors >= 2).then_some(self.colors.min(Self::MAX_COLORS));
        opts.dither = self.dither;
        opts.png_level = self.png_level;
    }

    /// 读一张表里写的；缺的、类型不对的、不认识的保持原样。小于 2 的颜色数当作不限。
    fn read(&mut self, table: &toml::Table) {
        if let Some(Value::Int(n)) = get(table, "colors") {
            self.colors = if n >= 2 {
                n.min(i64::from(Self::MAX_COLORS)) as u16
            } else {
                0
            };
        }
        if let Some(Value::Bool(on)) = get(table, "dither") {
            self.dither = on;
        }
        if let Some(Value::Str(text)) = get(table, "png_level") {
            if let Some(level) = PngLevel::parse(&text) {
                self.png_level = level;
            }
        }
    }

    fn write(&self, out: &mut String) {
        put(out, "colors", Value::Int(i64::from(self.colors)));
        put(out, "dither", Value::Bool(self.dither));
        put(
            out,
            "png_level",
            Value::Str(self.png_level.key().to_string()),
        );
    }
}

/// JPEG 压缩的几项选项（质量以外）：另存为与批量转换两个面板各记一份。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JpegPrefs {
    /// 色度采样。
    pub sampling: Sampling,
    /// 渐进式。
    pub progressive: bool,
    /// 文件大小的上限，单位 KB（1 KB = 1024 字节）；0 是不限。
    pub max_kb: u32,
}

impl Default for JpegPrefs {
    fn default() -> Self {
        let defaults = Options::default();
        Self {
            sampling: defaults.jpeg_sampling,
            progressive: defaults.jpeg_progressive,
            max_kb: 0,
        }
    }
}

impl JpegPrefs {
    /// 大小上限（KB）能填的最大值：再大的数也没意义，别让坏文件塞进来离谱的值。
    pub const MAX_KB: u32 = 1_000_000;

    /// 套到编码参数上。
    pub fn apply(&self, opts: &mut Options) {
        opts.jpeg_sampling = self.sampling;
        opts.jpeg_progressive = self.progressive;
        opts.jpeg_max_bytes = (self.max_kb > 0).then(|| u64::from(self.max_kb) * 1024);
    }

    /// 读一张表里写的；缺的、类型不对的、不认识的保持原样。
    fn read(&mut self, table: &toml::Table) {
        if let Some(Value::Str(text)) = get(table, "sampling") {
            if let Some(sampling) = Sampling::parse(&text) {
                self.sampling = sampling;
            }
        }
        if let Some(Value::Bool(on)) = get(table, "progressive") {
            self.progressive = on;
        }
        if let Some(Value::Int(kb)) = get(table, "max_kb") {
            self.max_kb = kb.clamp(0, i64::from(Self::MAX_KB)) as u32;
        }
    }

    fn write(&self, out: &mut String) {
        put(out, "sampling", Value::Str(self.sampling.key().to_string()));
        put(out, "progressive", Value::Bool(self.progressive));
        put(out, "max_kb", Value::Int(i64::from(self.max_kb)));
    }
}

/// 「加水印」一节上次用的参数（批量转换面板）。
///
/// 颜色与位置记下标而不记值：面板只从那两张固定表里挑，读回来时下标越界在使用处
/// 被夹回表尾（见 `watermark_rows`），表的内容变了也不会读出离谱的东西。
/// 图片水印记的是路径不是位图：状态文件装不下图，下次打开面板时重新解码，
/// 文件没了面板里照常报原因，不挡别的操作。
#[derive(Clone, Debug, PartialEq)]
pub struct WatermarkPrefs {
    /// 「加水印」勾着。
    pub on: bool,
    /// 图片模式（`false` 是文字模式）。
    pub image_mode: bool,
    /// 要写到每张图上的文字。
    pub text: String,
    pub font_size: u32,
    /// 颜色在面板那张固定表里的下标；`CUSTOM`（6）是自定义，那时看 `custom_color`。
    pub color: usize,
    /// 自定义颜色（`#rrggbb` 解出的不透明色）：颜色下标指到自定义时才用。
    pub custom_color: u32,
    /// 不透明度，1..=100。
    pub opacity: u8,
    /// 九宫格位置在面板那张固定表里的下标。
    pub position: usize,
    pub margin: i32,
    /// 图片缩放：0 是原始尺寸，否则按宽度百分比（1..=400）。
    pub scale_percent: u32,
    /// 图片水印的路径（文字模式也留着：切回去时还在）；没挑过是 `None`。
    pub image_path: Option<PathBuf>,
}

impl Default for WatermarkPrefs {
    /// 与面板字段的出厂摆法一致（见 `watermark_rows::fields`）：文字模式、白色、右下。
    fn default() -> Self {
        Self {
            on: false,
            image_mode: false,
            text: String::new(),
            font_size: 32,
            color: 4,
            custom_color: 0xFFFF_8800,
            opacity: 40,
            position: 8,
            margin: 16,
            scale_percent: 20,
            image_path: None,
        }
    }
}

impl WatermarkPrefs {
    /// 宽进严出：缺的、类型不对的、越界的逐项回默认或夹住。
    fn read(&mut self, table: &toml::Table) {
        if let Some(Value::Bool(b)) = get(table, "wm_on") {
            self.on = b;
        }
        if let Some(Value::Bool(b)) = get(table, "wm_image_mode") {
            self.image_mode = b;
        }
        if let Some(Value::Str(s)) = get(table, "wm_text") {
            self.text = s;
        }
        if let Some(Value::Int(n)) = get(table, "wm_font_size") {
            self.font_size = n.clamp(4, 256) as u32;
        }
        if let Some(Value::Int(n)) = get(table, "wm_color") {
            self.color = n.max(0) as usize;
        }
        if let Some(Value::Int(n)) = get(table, "wm_custom_color") {
            self.custom_color = n.clamp(0, 0xFFFF_FFFF) as u32;
        }
        if let Some(Value::Int(n)) = get(table, "wm_opacity") {
            self.opacity = n.clamp(1, 100) as u8;
        }
        if let Some(Value::Int(n)) = get(table, "wm_position") {
            self.position = n.max(0) as usize;
        }
        if let Some(Value::Int(n)) = get(table, "wm_margin") {
            self.margin = n.clamp(0, 4096) as i32;
        }
        if let Some(Value::Int(n)) = get(table, "wm_scale_percent") {
            self.scale_percent = n.clamp(0, 400) as u32;
        }
        if let Some(Value::Str(p)) = get(table, "wm_image_path") {
            self.image_path = Some(PathBuf::from(p)).filter(|p| !p.as_os_str().is_empty());
        }
    }

    fn write(&self, out: &mut String) {
        put(out, "wm_on", Value::Bool(self.on));
        put(out, "wm_image_mode", Value::Bool(self.image_mode));
        if !self.text.is_empty() {
            put(out, "wm_text", Value::Str(self.text.clone()));
        }
        put(out, "wm_font_size", Value::Int(i64::from(self.font_size)));
        put(out, "wm_color", Value::Int(self.color as i64));
        put(
            out,
            "wm_custom_color",
            Value::Int(i64::from(self.custom_color)),
        );
        put(out, "wm_opacity", Value::Int(i64::from(self.opacity)));
        put(out, "wm_position", Value::Int(self.position as i64));
        put(out, "wm_margin", Value::Int(i64::from(self.margin)));
        put(
            out,
            "wm_scale_percent",
            Value::Int(i64::from(self.scale_percent)),
        );
        if let Some(path) = &self.image_path {
            put(
                out,
                "wm_image_path",
                Value::Str(path.to_string_lossy().into_owned()),
            );
        }
    }
}

/// 转换面板上次用的选项。
///
/// 重名时怎么办（改名、覆盖、跳过）故意不记：下一次不小心带着“覆盖”去转，是会丢文件的。
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertPrefs {
    /// 输出格式的扩展名（`jpg`、`png`……）；`None` 是“原格式”。
    pub format: Option<String>,
    pub quality: u8,
    /// WebP 用无损保存；关掉用有损（质量同 `quality`）。
    pub webp_lossless: bool,
    pub jpeg: JpegPrefs,
    pub colors: ColorPrefs,
    pub shrink: bool,
    /// “缩小大图”时的最长边。
    pub limit: u32,
    pub keep_metadata: bool,
    /// 去掉位置信息（EXIF 的 GPS、XMP 与 IPTC 的地点字段），见 #39。
    pub strip_location: bool,
    /// 输出到指定文件夹（`folder`），而不是各图像旁边。
    pub to_folder: bool,
    pub folder: Option<PathBuf>,
    /// 「加水印」一节的参数。
    pub watermark: WatermarkPrefs,
}

impl Default for ConvertPrefs {
    fn default() -> Self {
        Self {
            format: None,
            quality: Options::default().jpeg_quality,
            webp_lossless: true,
            jpeg: JpegPrefs::default(),
            colors: ColorPrefs::default(),
            shrink: false,
            limit: 2048,
            keep_metadata: true,
            strip_location: false,
            to_folder: false,
            folder: None,
            watermark: WatermarkPrefs::default(),
        }
    }
}

/// 另存为面板上次用的选项。
///
/// 格式故意不记：每张图默认存成它自己的格式，比沿用上一张存的格式更合情理。
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPrefs {
    pub quality: u8,
    /// WebP 用无损保存；关掉用有损（质量同 `quality`）。
    pub webp_lossless: bool,
    pub jpeg: JpegPrefs,
    pub colors: ColorPrefs,
    pub keep_metadata: bool,
    /// 去掉位置信息（EXIF 的 GPS、XMP 与 IPTC 的地点字段），见 #39。
    pub strip_location: bool,
    /// 在画面上预览压缩之后的样子。
    pub preview: bool,
    /// JPEG 只旋转、翻转时不重新压缩（面板上只有这样的图才有这一项）。
    pub lossless: bool,
}

impl Default for ExportPrefs {
    fn default() -> Self {
        Self {
            quality: Options::default().jpeg_quality,
            webp_lossless: true,
            jpeg: JpegPrefs::default(),
            colors: ColorPrefs::default(),
            keep_metadata: true,
            strip_location: true,
            preview: true,
            lossless: true,
        }
    }
}

/// 全部要记的状态。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// 常驻信息条开着。
    pub info: bool,
    /// 第一次启动时的操作一览已经弹出过了：只弹一次，以后要看自己按键（见 [`crate::guide`]）。
    pub welcomed: bool,
    /// 键位预设那一问的进度（#29）。三态：
    /// `None`——老用户（升级时状态文件里还没有这个键）：永远不问；
    /// `Some(false)`——装好之后还没问过：第一次见到欢迎卡片时问；
    /// `Some(true)`——问过了（答没答都算）：不再问。
    /// 为什么靠它而不是靠“状态文件在不在”：第一次启动就带图的人，状态文件会被
    /// 最近打开等写出来，可卡片还一次都没露过面——文件在不在分辨不出这种人与老用户，
    /// 这个键分辨得出（老用户的文件里永远没有它，见 `crate::config::Settings::open`）。
    pub preset_prompted: Option<bool>,
    /// 翻页的顺序：按什么排、倒不倒序。
    pub sort: Order,
    /// 命令面板里最近执行过的命令（配置文件里的命令名），最近的在前，至多 [`MAX_RECENT`] 个。
    pub recent: Vec<String>,
    /// 欢迎页“最近打开”里的文件、文件夹或压缩包（绝对路径），最近的在前，
    /// 至多 [`MAX_RECENT_FILES`] 个。设置里关了 `ui.recent_files` 就不记，已经记下的也清掉。
    pub recent_files: Vec<String>,
    pub convert: ConvertPrefs,
    pub export: ExportPrefs,
}

/// 命令面板记住最近执行过的几个命令。
pub const MAX_RECENT: usize = 8;

/// 欢迎页记住最近打开过的几个文件（界面上露出的更少，多记几个是给“这个文件没了”留余地）。
pub const MAX_RECENT_FILES: usize = 8;

/// 一条路径写得再长也没意义（各系统的上限都远小于它）：状态文件被写坏时别让离谱的东西塞进来。
const MAX_RECENT_PATH: usize = 4096;

/// 两个路径写的是不是同一个文件：Windows 的文件名不分大小写，别处照字面比。
fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

impl State {
    /// 记下刚执行了命令 `name`：排到最前，已经记过的不重复，只留最近的 [`MAX_RECENT`] 个。
    pub fn remember_command(&mut self, name: &str) {
        self.recent.retain(|n| n != name);
        self.recent.insert(0, name.to_string());
        self.recent.truncate(MAX_RECENT);
    }

    /// 记下刚打开了 `path`：排到最前，已经记过的不重复（Windows 上大小写不同的写法也是同一个文件，
    /// 留最近这一次的写法），只留最近的 [`MAX_RECENT_FILES`] 个。返回记下之后清单有没有变
    /// （本来就排在最前、写法也一样的，空的与离谱长的路径都不动它）。
    pub fn remember_file(&mut self, path: &str) -> bool {
        if path.is_empty() || path.len() > MAX_RECENT_PATH {
            return false;
        }
        if self.recent_files.first().is_some_and(|first| first == path) {
            return false;
        }
        self.recent_files.retain(|p| !same_path(p, path));
        self.recent_files.insert(0, path.to_string());
        self.recent_files.truncate(MAX_RECENT_FILES);
        true
    }

    /// 从清单里去掉 `path`（文件已经不在了）。返回清单有没有变。
    pub fn forget_file(&mut self, path: &str) -> bool {
        let before = self.recent_files.len();
        self.recent_files.retain(|p| !same_path(p, path));
        self.recent_files.len() != before
    }

    /// 清空清单。返回清单有没有变。
    pub fn clear_files(&mut self) -> bool {
        let had_some = !self.recent_files.is_empty();
        self.recent_files.clear();
        had_some
    }
}

/// 最长边的上限：再大的数也没意义，别让坏文件塞进来离谱的值。
const MAX_LIMIT: i64 = 1_000_000;

/// 表里 `key` 的值。
fn get(table: &toml::Table, key: &str) -> Option<Value> {
    table.get(key).map(|e| e.value.clone())
}

impl State {
    /// 读一份状态文本；读不懂的部分用默认值。
    pub fn parse(text: &str) -> State {
        let doc = toml::parse(text);
        let mut state = State::default();
        if let Some(Value::Bool(b)) = get(doc.root(), "info") {
            state.info = b;
        }
        if let Some(Value::Bool(b)) = get(doc.root(), "welcomed") {
            state.welcomed = b;
        }
        // 键在不在本身就是信息（三态）；写坏了的当没写：按老用户待，不问
        if let Some(Value::Bool(b)) = get(doc.root(), "preset_prompted") {
            state.preset_prompted = Some(b);
        }
        if let Some(Value::Str(text)) = get(doc.root(), "sort") {
            if let Some(key) = SortKey::parse(&text) {
                state.sort.key = key;
            }
        }
        if let Some(Value::Bool(b)) = get(doc.root(), "sort_reverse") {
            state.sort.reverse = b;
        }
        if let Some(Value::Str(list)) = get(doc.root(), "recent_commands") {
            // 逗号隔开；坏文件里的重复与超长都收拾掉
            for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                if !state.recent.iter().any(|n| n == name) && state.recent.len() < MAX_RECENT {
                    state.recent.push(name.to_string());
                }
            }
        }
        if let Some(Value::Array(items)) = get(doc.root(), "recent_files") {
            // 坏文件里的不是字符串、空的、离谱长的、重复的、太多的都收拾掉
            for item in items {
                let Value::Str(path) = item else { continue };
                let fresh = !state.recent_files.iter().any(|p| same_path(p, &path));
                if fresh
                    && !path.is_empty()
                    && path.len() <= MAX_RECENT_PATH
                    && state.recent_files.len() < MAX_RECENT_FILES
                {
                    state.recent_files.push(path);
                }
            }
        }
        if let Some(t) = doc.table("convert") {
            let c = &mut state.convert;
            if let Some(Value::Str(f)) = get(t, "format") {
                c.format = Some(f).filter(|f| !f.is_empty());
            }
            if let Some(Value::Int(q)) = get(t, "quality") {
                c.quality = q.clamp(1, 100) as u8;
            }
            if let Some(Value::Bool(b)) = get(t, "webp_lossless") {
                c.webp_lossless = b;
            }
            c.jpeg.read(t);
            c.colors.read(t);
            if let Some(Value::Bool(b)) = get(t, "shrink") {
                c.shrink = b;
            }
            if let Some(Value::Int(n)) = get(t, "limit") {
                c.limit = n.clamp(1, MAX_LIMIT) as u32;
            }
            if let Some(Value::Bool(b)) = get(t, "keep_metadata") {
                c.keep_metadata = b;
            }
            if let Some(Value::Bool(b)) = get(t, "strip_location") {
                c.strip_location = b;
            }
            if let Some(Value::Bool(b)) = get(t, "to_folder") {
                c.to_folder = b;
            }
            if let Some(Value::Str(p)) = get(t, "folder") {
                c.folder = Some(PathBuf::from(p)).filter(|p| !p.as_os_str().is_empty());
            }
            c.watermark.read(t);
        }
        if let Some(t) = doc.table("export") {
            let e = &mut state.export;
            if let Some(Value::Int(q)) = get(t, "quality") {
                e.quality = q.clamp(1, 100) as u8;
            }
            if let Some(Value::Bool(b)) = get(t, "webp_lossless") {
                e.webp_lossless = b;
            }
            e.jpeg.read(t);
            e.colors.read(t);
            if let Some(Value::Bool(b)) = get(t, "keep_metadata") {
                e.keep_metadata = b;
            }
            if let Some(Value::Bool(b)) = get(t, "strip_location") {
                e.strip_location = b;
            }
            if let Some(Value::Bool(b)) = get(t, "preview") {
                e.preview = b;
            }
            if let Some(Value::Bool(b)) = get(t, "lossless") {
                e.lossless = b;
            }
        }
        state
    }

    /// 写成文本。
    pub fn render(&self) -> String {
        let mut out = String::from(tr(
            "# pikna 自己记的状态，不用手改；要改设置请编辑 config.toml\n",
        ));
        put(&mut out, "info", Value::Bool(self.info));
        put(&mut out, "welcomed", Value::Bool(self.welcomed));
        // 三态：None（老用户）一行都不写——不然这个键一露面，他就变成“还没问过”了
        if let Some(prompted) = self.preset_prompted {
            put(&mut out, "preset_prompted", Value::Bool(prompted));
        }
        put(
            &mut out,
            "sort",
            Value::Str(self.sort.key.key().to_string()),
        );
        put(&mut out, "sort_reverse", Value::Bool(self.sort.reverse));
        if !self.recent.is_empty() {
            put(
                &mut out,
                "recent_commands",
                Value::Str(self.recent.join(",")),
            );
        }
        if !self.recent_files.is_empty() {
            put(
                &mut out,
                "recent_files",
                Value::Array(self.recent_files.iter().cloned().map(Value::Str).collect()),
            );
        }
        out.push_str("\n[convert]\n");
        let c = &self.convert;
        if let Some(format) = &c.format {
            put(&mut out, "format", Value::Str(format.clone()));
        }
        put(&mut out, "quality", Value::Int(i64::from(c.quality)));
        put(&mut out, "webp_lossless", Value::Bool(c.webp_lossless));
        c.jpeg.write(&mut out);
        c.colors.write(&mut out);
        put(&mut out, "shrink", Value::Bool(c.shrink));
        put(&mut out, "limit", Value::Int(i64::from(c.limit)));
        put(&mut out, "keep_metadata", Value::Bool(c.keep_metadata));
        put(&mut out, "strip_location", Value::Bool(c.strip_location));
        put(&mut out, "to_folder", Value::Bool(c.to_folder));
        if let Some(folder) = &c.folder {
            put(
                &mut out,
                "folder",
                Value::Str(folder.to_string_lossy().into_owned()),
            );
        }
        c.watermark.write(&mut out);
        out.push_str("\n[export]\n");
        let e = &self.export;
        put(&mut out, "quality", Value::Int(i64::from(e.quality)));
        put(&mut out, "webp_lossless", Value::Bool(e.webp_lossless));
        e.jpeg.write(&mut out);
        e.colors.write(&mut out);
        put(&mut out, "keep_metadata", Value::Bool(e.keep_metadata));
        put(&mut out, "strip_location", Value::Bool(e.strip_location));
        put(&mut out, "preview", Value::Bool(e.preview));
        put(&mut out, "lossless", Value::Bool(e.lossless));
        out
    }
}

/// 写一行 `键 = 值`。
fn put(out: &mut String, key: &str, value: Value) {
    out.push_str(&format!("{key} = {}\n", value.render()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_state_survives_a_round_trip() {
        let state = State::default();
        assert_eq!(State::parse(&state.render()), state);
    }

    #[test]
    fn a_full_state_survives_a_round_trip() {
        let state = State {
            info: true,
            welcomed: true,
            preset_prompted: Some(true),
            sort: Order {
                key: SortKey::Modified,
                reverse: true,
            },
            recent: vec!["crop".into(), "settings".into(), "print".into()],
            // 反斜杠、引号、逗号、方括号、汉字、空格、换行：路径里什么都可能有
            recent_files: vec![
                r"D:\照片\2024 夏天\IMG_0001.jpg".into(),
                r#"C:\a "quoted", [odd]\b.png"#.into(),
                "/home/我/图片/一\n行.webp".into(),
            ],
            convert: ConvertPrefs {
                format: Some("webp".into()),
                quality: 73,
                webp_lossless: false,
                jpeg: JpegPrefs {
                    sampling: Sampling::Half,
                    progressive: true,
                    max_kb: 300,
                },
                colors: ColorPrefs {
                    colors: 48,
                    dither: true,
                    png_level: PngLevel::Best,
                },
                shrink: true,
                limit: 1920,
                keep_metadata: false,
                strip_location: true,
                to_folder: true,
                folder: Some(PathBuf::from(r"D:\输出 目录\小图")),
                watermark: WatermarkPrefs {
                    on: true,
                    image_mode: true,
                    text: "样张".to_string(),
                    font_size: 48,
                    color: 2,
                    custom_color: 0xFF12_34AB,
                    opacity: 55,
                    position: 0,
                    margin: 24,
                    scale_percent: 25,
                    image_path: Some(PathBuf::from(r"D:\素材\印 章.png")),
                },
            },
            export: ExportPrefs {
                quality: 64,
                webp_lossless: false,
                jpeg: JpegPrefs {
                    sampling: Sampling::Full,
                    progressive: true,
                    max_kb: 1_000_000,
                },
                colors: ColorPrefs {
                    colors: 256,
                    dither: false,
                    png_level: PngLevel::Fast,
                },
                keep_metadata: false,
                strip_location: false,
                preview: false,
                lossless: false,
            },
        };
        assert_eq!(State::parse(&state.render()), state);
    }

    #[test]
    fn the_recent_commands_go_to_the_front_without_repeats_and_stop_at_the_limit() {
        let mut state = State::default();
        for name in ["a", "b", "c", "a"] {
            state.remember_command(name);
        }
        assert_eq!(state.recent, ["a", "c", "b"], "再用一次的排到最前，不重复");
        for n in 0..20 {
            state.remember_command(&format!("cmd{n}"));
        }
        assert_eq!(state.recent.len(), MAX_RECENT);
        assert_eq!(state.recent[0], "cmd19");
        assert_eq!(state.recent[MAX_RECENT - 1], "cmd12");
    }

    #[test]
    fn a_damaged_recent_list_is_cleaned_up_when_read() {
        let state = State::parse("recent_commands = \" a ,b,,a, c ,\"\n");
        assert_eq!(state.recent, ["a", "b", "c"]);
        let long: Vec<String> = (0..50).map(|n| format!("c{n}")).collect();
        let text = format!("recent_commands = \"{}\"\n", long.join(","));
        assert_eq!(State::parse(&text).recent.len(), MAX_RECENT);
        // 没写：空的；空的不写进文件
        assert!(State::parse("info = true\n").recent.is_empty());
        assert!(!State::default().render().contains("recent_commands"));
    }

    #[test]
    fn the_recent_files_go_to_the_front_without_repeats_and_stop_at_the_limit() {
        let mut state = State::default();
        assert!(state.remember_file("/a.jpg"));
        assert!(state.remember_file("/b.jpg"));
        assert!(state.remember_file("/c.jpg"));
        assert!(
            !state.remember_file("/c.jpg"),
            "本来就排在最前的：清单没变，不必重写状态文件"
        );
        assert!(state.remember_file("/a.jpg"));
        assert_eq!(
            state.recent_files,
            ["/a.jpg", "/c.jpg", "/b.jpg"],
            "再打开一次的排到最前，不重复"
        );
        for n in 0..20 {
            state.remember_file(&format!("/n{n}.jpg"));
        }
        assert_eq!(state.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(state.recent_files[0], "/n19.jpg");
        assert_eq!(state.recent_files[MAX_RECENT_FILES - 1], "/n12.jpg");
        // 空的与离谱长的路径不记
        let before = state.recent_files.clone();
        assert!(!state.remember_file(""));
        assert!(!state.remember_file(&"x".repeat(MAX_RECENT_PATH + 1)));
        assert_eq!(state.recent_files, before);
        assert!(state.remember_file(&"x".repeat(MAX_RECENT_PATH)));
    }

    #[test]
    fn paths_that_differ_only_in_case_are_one_file_exactly_where_the_file_system_says_so() {
        let mut state = State::default();
        assert!(state.remember_file("/Photos/A.JPG"));
        assert!(
            !state.remember_file("/Photos/A.JPG"),
            "本来就在最前、写法也一样：没变"
        );
        assert!(
            state.remember_file("/photos/a.jpg"),
            "写法不同：Windows 上是换了写法，别处是又一个文件，清单都变了"
        );
        // Windows 的文件名不分大小写：一个文件，记最近那一次的写法；别处是两个文件
        let want: &[&str] = if cfg!(windows) {
            &["/photos/a.jpg"]
        } else {
            &["/photos/a.jpg", "/Photos/A.JPG"]
        };
        assert_eq!(state.recent_files, want);
    }

    #[test]
    fn forgetting_one_file_and_clearing_all_report_whether_anything_changed() {
        let mut state = State::default();
        for path in ["/a.jpg", "/b.jpg", "/c.jpg"] {
            state.remember_file(path);
        }
        assert!(state.forget_file("/b.jpg"));
        assert_eq!(state.recent_files, ["/c.jpg", "/a.jpg"]);
        assert!(!state.forget_file("/b.jpg"), "已经不在了");
        assert!(state.clear_files());
        assert!(state.recent_files.is_empty());
        assert!(!state.clear_files(), "本来就是空的");
        assert!(!state.render().contains("recent_files"), "空的不写进文件");
    }

    #[test]
    fn a_damaged_recent_files_list_is_cleaned_up_when_read() {
        // 不是字符串的、空的、重复的统统跳过，好的照收
        let state = State::parse(
            "recent_files = [\"/a.jpg\", 3, \"\", \"/a.jpg\", true, [\"/x\"], \"/b.jpg\"]\n",
        );
        assert_eq!(state.recent_files, ["/a.jpg", "/b.jpg"]);
        // 写成了别的类型：当没写
        assert!(State::parse("recent_files = \"/a.jpg\"\n")
            .recent_files
            .is_empty());
        assert!(State::parse("recent_files = 7\n").recent_files.is_empty());
        // 太多的只留前面的 MAX_RECENT_FILES 个；离谱长的不要
        let many: Vec<String> = (0..50).map(|n| format!("\"/f{n}.jpg\"")).collect();
        let text = format!("recent_files = [{}]\n", many.join(", "));
        let state = State::parse(&text);
        assert_eq!(state.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(state.recent_files[0], "/f0.jpg");
        let long = format!(
            "recent_files = [\"{}\", \"/ok.jpg\"]\n",
            "x".repeat(MAX_RECENT_PATH + 1)
        );
        assert_eq!(State::parse(&long).recent_files, ["/ok.jpg"]);
        // 没写：空的
        assert!(State::parse("info = true\n").recent_files.is_empty());
    }

    #[test]
    fn the_recent_files_do_not_disturb_the_commands_or_the_panels_below_them() {
        let state = State {
            recent: vec!["crop".into()],
            recent_files: vec!["/a.jpg".into(), "/b.jpg".into()],
            ..State::default()
        };
        let text = state.render();
        // 根表里的键都在 [convert] 之前，不然会被当成那一节里的
        let first_table = text.find("\n[convert]").expect("有转换那一节");
        assert!(text.find("recent_files").unwrap() < first_table);
        assert_eq!(State::parse(&text), state);
    }

    #[test]
    fn jpeg_options_are_remembered_per_panel_and_default_to_the_plain_encoder() {
        let defaults = JpegPrefs::default();
        assert_eq!(defaults.sampling, Sampling::Auto);
        assert!(!defaults.progressive);
        assert_eq!(defaults.max_kb, 0, "默认不限大小");
        let state = State::parse(
            "[convert]\nsampling = \"420\"\nprogressive = true\nmax_kb = 150\n\
             [export]\nsampling = \"4:4:4\"\nmax_kb = 80\n",
        );
        let (c, e) = (state.convert.jpeg, state.export.jpeg);
        assert_eq!(
            (c.sampling, c.progressive, c.max_kb),
            (Sampling::Quarter, true, 150)
        );
        // 写法宽松：带冒号也认；没写的项照默认
        assert_eq!(
            (e.sampling, e.progressive, e.max_kb),
            (Sampling::Full, false, 80)
        );
        // 老版本写下的状态里没有这几项：全按默认
        let old = State::parse("[export]\nquality = 80\n[convert]\nquality = 60\n");
        assert_eq!(old.export.jpeg, defaults);
        assert_eq!(old.convert.jpeg, defaults);
    }

    #[test]
    fn bad_jpeg_options_fall_back_one_by_one_and_the_size_limit_is_clamped() {
        let state = State::parse(
            "[export]\nsampling = \"411\"\nprogressive = \"yes\"\nmax_kb = -5\n\
             [convert]\nsampling = 7\nmax_kb = 99999999999\nprogressive = true\n",
        );
        assert_eq!(state.export.jpeg, JpegPrefs::default());
        assert_eq!(state.convert.jpeg.sampling, Sampling::Auto);
        assert_eq!(state.convert.jpeg.max_kb, JpegPrefs::MAX_KB);
        assert!(state.convert.jpeg.progressive, "好的那一项照常采用");
    }

    #[test]
    fn bad_watermark_options_fall_back_one_by_one() {
        // 类型不对的、离谱的一律回默认；好的照常采用
        let state = State::parse(
            "[convert]\nwm_on = \"yes\"\nwm_image_mode = true\nwm_text = 7\nwm_font_size = 99999\n\
             wm_color = -3\nwm_custom_color = 99999999999\nwm_opacity = 0\nwm_position = 2\nwm_margin = -8\nwm_scale_percent = 30\n\
             wm_image_path = \"\"\n",
        );
        let wm = &state.convert.watermark;
        assert!(!wm.on, "类型不对回默认");
        assert!(wm.image_mode, "好的照常采用");
        assert!(wm.text.is_empty());
        assert_eq!(wm.font_size, 256, "字号封顶");
        assert_eq!(wm.color, 0, "负数回零");
        assert_eq!(wm.custom_color, 0xFFFF_FFFF, "自定义色封顶到 u32");
        assert_eq!(wm.opacity, 1, "不透明度夹回下界");
        assert_eq!(wm.position, 2);
        assert_eq!(wm.margin, 0, "边距负数回零");
        assert_eq!(wm.scale_percent, 30);
        assert_eq!(wm.image_path, None, "空路径等于没记");
    }

    #[test]
    fn the_scale_percent_of_zero_means_the_original_size() {
        let state = State::parse("[convert]\nwm_scale_percent = 500\nwm_margin = 5000\n");
        assert_eq!(state.convert.watermark.scale_percent, 400, "比例封顶");
        assert_eq!(state.convert.watermark.margin, 4096, "边距封顶");
        // 没写过的状态文件：全是默认，水印关着
        let old = State::parse("[convert]\nquality = 60\n");
        assert_eq!(old.convert.watermark, WatermarkPrefs::default());
        assert!(!old.convert.watermark.on);
    }

    #[test]
    fn jpeg_prefs_turn_into_encoder_options() {
        let mut opts = Options::default();
        JpegPrefs::default().apply(&mut opts);
        assert_eq!(opts, Options::default(), "默认的选项不改变编码参数");
        let prefs = JpegPrefs {
            sampling: Sampling::Quarter,
            progressive: true,
            max_kb: 200,
        };
        prefs.apply(&mut opts);
        assert_eq!(opts.jpeg_sampling, Sampling::Quarter);
        assert!(opts.jpeg_progressive);
        assert_eq!(opts.jpeg_max_bytes, Some(200 * 1024));
        // 取消上限：回到不限
        JpegPrefs { max_kb: 0, ..prefs }.apply(&mut opts);
        assert_eq!(opts.jpeg_max_bytes, None);
    }

    #[test]
    fn colour_options_are_remembered_per_panel_and_default_to_no_reduction() {
        let defaults = ColorPrefs::default();
        assert_eq!(defaults.colors, 0, "默认不减色");
        assert!(!defaults.dither);
        assert_eq!(defaults.png_level, PngLevel::Normal);
        let state = State::parse(
            "[convert]\ncolors = 64\ndither = true\npng_level = \"best\"\n\
             [export]\ncolors = 16\npng_level = \"快速\"\n",
        );
        assert_eq!(
            state.convert.colors,
            ColorPrefs {
                colors: 64,
                dither: true,
                png_level: PngLevel::Best
            }
        );
        // 写法宽松：中文的档位名也认；没写的项照默认
        assert_eq!(
            state.export.colors,
            ColorPrefs {
                colors: 16,
                dither: false,
                png_level: PngLevel::Fast
            }
        );
        // 老版本写下的状态里没有这几项：全按默认
        let old = State::parse("[export]\nquality = 80\n[convert]\nquality = 60\n");
        assert_eq!(old.export.colors, defaults);
        assert_eq!(old.convert.colors, defaults);
    }

    #[test]
    fn bad_colour_options_fall_back_one_by_one_and_the_count_is_clamped() {
        let state = State::parse(
            "[export]\ncolors = \"many\"\ndither = 1\npng_level = \"ultra\"\n\
             [convert]\ncolors = 99999\ndither = true\npng_level = 3\n",
        );
        assert_eq!(state.export.colors, ColorPrefs::default());
        assert_eq!(state.convert.colors.colors, 256, "太大的压到 256");
        assert!(state.convert.colors.dither, "好的那一项照常采用");
        assert_eq!(state.convert.colors.png_level, PngLevel::Normal);
        // 0、1、负数都是“不限”
        for text in ["0", "1", "-7"] {
            let state = State::parse(&format!("[export]\ncolors = {text}\n"));
            assert_eq!(state.export.colors.colors, 0, "colors = {text}");
        }
        assert_eq!(
            State::parse("[export]\ncolors = 2\n").export.colors.colors,
            2
        );
    }

    #[test]
    fn colour_prefs_turn_into_encoder_options() {
        let mut opts = Options::default();
        ColorPrefs::default().apply(&mut opts);
        assert_eq!(opts, Options::default(), "默认的选项不改变编码参数");
        let prefs = ColorPrefs {
            colors: 32,
            dither: true,
            png_level: PngLevel::Best,
        };
        prefs.apply(&mut opts);
        assert_eq!(opts.colors, Some(32));
        assert!(opts.dither);
        assert_eq!(opts.png_level, PngLevel::Best);
        // 取消限制：回到不限
        ColorPrefs { colors: 0, ..prefs }.apply(&mut opts);
        assert_eq!(opts.colors, None);
        // 手改出来的离谱值也不会越过 256
        ColorPrefs {
            colors: 5000,
            ..prefs
        }
        .apply(&mut opts);
        assert_eq!(opts.colors, Some(256));
    }

    #[test]
    fn export_prefs_are_read_clamped_and_fall_back_one_by_one() {
        let state = State::parse("[export]\nquality = 900\nkeep_metadata = false\npreview = 3\n");
        assert_eq!(state.export.quality, 100);
        assert!(!state.export.keep_metadata);
        assert_eq!(state.export.preview, ExportPrefs::default().preview);
        // 老版本写下的状态里没有这一项：按默认（无损）来
        assert!(state.export.lossless);
        let state = State::parse("[export]\nlossless = false\n");
        assert!(!state.export.lossless);
        let state = State::parse("[export]\nquality = 0\n");
        assert_eq!(state.export.quality, 1);
        // 转换面板与另存为面板各记各的
        let state = State::parse("[convert]\nquality = 30\n[export]\nquality = 80\n");
        assert_eq!((state.convert.quality, state.export.quality), (30, 80));
    }

    #[test]
    fn the_browsing_order_is_remembered_and_defaults_to_names_ascending() {
        assert_eq!(State::default().sort, Order::default());
        let state = State::parse("sort = \"size\"\nsort_reverse = true\n");
        assert_eq!(
            state.sort,
            Order {
                key: SortKey::Size,
                reverse: true
            }
        );
        // 写法宽松；老版本写下的状态里没有这两项：按默认
        assert_eq!(
            State::parse("sort = \"DATE\"\n").sort.key,
            SortKey::Modified
        );
        assert_eq!(State::parse("info = true\n").sort, Order::default());
    }

    #[test]
    fn a_bad_browsing_order_falls_back_one_by_one() {
        let state = State::parse("sort = \"newest\"\nsort_reverse = true\n");
        assert_eq!(state.sort.key, SortKey::Name, "不认识的依据当没写");
        assert!(state.sort.reverse, "好的那一项照常采用");
        let state = State::parse("sort = 3\nsort_reverse = \"yes\"\n");
        assert_eq!(state.sort, Order::default());
    }

    #[test]
    fn the_first_run_guide_is_remembered_once_it_has_been_shown() {
        assert!(!State::default().welcomed, "没有状态文件就是第一次启动");
        // 老版本写下的状态里没有这一项：当作还没看过，弹一次
        assert!(!State::parse("info = true\n").welcomed);
        assert!(State::parse("welcomed = true\n").welcomed);
        assert!(!State::parse("welcomed = false\n").welcomed);
        assert!(
            !State::parse("welcomed = \"yes\"\n").welcomed,
            "类型不对当没写"
        );
        // 写出去再读回来还是看过了
        let seen = State {
            welcomed: true,
            ..State::default()
        };
        assert!(State::parse(&seen.render()).welcomed);
    }

    #[test]
    fn nothing_written_means_the_defaults() {
        assert_eq!(State::parse(""), State::default());
        assert_eq!(State::parse("# 只有注释\n"), State::default());
    }

    #[test]
    fn bad_values_fall_back_one_by_one_without_spoiling_the_rest() {
        let state = State::parse(
            "info = \"yes\"\n[convert]\nquality = \"high\"\nlimit = 800\nshrink = 1\nformat = true\n",
        );
        let defaults = State::default();
        assert_eq!(state.info, defaults.info);
        assert_eq!(state.convert.quality, defaults.convert.quality);
        assert_eq!(state.convert.shrink, defaults.convert.shrink);
        assert_eq!(state.convert.format, defaults.convert.format);
        assert_eq!(state.convert.limit, 800, "好的那一项照常采用");
    }

    #[test]
    fn out_of_range_numbers_are_clamped() {
        let state = State::parse("[convert]\nquality = 500\nlimit = -3\n");
        assert_eq!(state.convert.quality, 100);
        assert_eq!(state.convert.limit, 1);
        let state = State::parse("[convert]\nquality = 0\nlimit = 99999999999\n");
        assert_eq!(state.convert.quality, 1);
        assert_eq!(state.convert.limit, MAX_LIMIT as u32);
    }

    #[test]
    fn empty_strings_mean_not_set() {
        let state = State::parse("[convert]\nformat = \"\"\nfolder = \"\"\n");
        assert_eq!(state.convert.format, None);
        assert_eq!(state.convert.folder, None);
    }

    #[test]
    fn a_garbage_file_gives_the_defaults() {
        assert_eq!(State::parse("}{ not toml at all \u{0} ["), State::default());
    }
}
