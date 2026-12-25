//! 配置与状态在应用里的落脚处：读进来之后生效、回到窗口时重新载入、外部工具、编辑配置文件。

use std::path::Path;

use super::tools::DefaultsJob;
use super::{App, GalleryPrefs, Modal, DONE_FLASH, FAILED_FLASH, LAST_STEP_FLASH, PROBLEM_FLASH};
use crate::config::setting::{Op, Setting};
use crate::config::{
    self, DEFAULT_BACKGROUND, DEFAULT_CACHE_MB, DEFAULT_CHANNEL_COLOR, DEFAULT_CORNER_ZOOM,
    DEFAULT_DIFF_GAIN, DEFAULT_EDIT_DOCK, DEFAULT_EDIT_STATUS, DEFAULT_FONT_SIZE,
    DEFAULT_GALLERY_NAMES, DEFAULT_GALLERY_SIZE, DEFAULT_NAVIGATOR, DEFAULT_ON_TOP,
    DEFAULT_PASTE_PATH, DEFAULT_PRELOAD, DEFAULT_RECENT_FILES, DEFAULT_STRIP, DEFAULT_STRIP_SIZE,
    DEFAULT_TOOLBAR, DEFAULT_WRAP, DEFAULT_ZOOM_STEP,
};
use crate::external;
use crate::i18n;
use crate::i18n::{n_, tr, tr_fmt, trn, Msg};
use crate::keymap::{self, Keymap};
use crate::platform::assoc::choice;
use crate::platform::{self, assoc};
use crate::source::Source;
use crate::ui::overlay::Tone;
use crate::ui::text::Text;

/// 检查更新在后台跑时信息条上的常驻提示。
const CHECKING_TEXT: Msg = n_("正在检查更新…");

/// 配置文件里的问题在信息条上怎么说：一条就直说，多条说第一条和总数。
fn problem_text(problems: &[String]) -> Option<String> {
    match problems {
        [] => None,
        [only] => Some(tr_fmt!("配置文件有问题：{only}", only = only)),
        [first, ..] => Some(trn!(
            problems.len(),
            "配置文件有 {problems} 处问题，第一处：{first}",
            problems = problems.len(),
            first = first
        )),
    }
}

impl App {
    /// 读进来的配置用起来：按键表、颜色、字号、缓存上限等按它来
    /// （外部工具每次用的时候才去读，不用在这里管）。返回配置里读不懂的地方。
    fn use_config(&mut self) -> Vec<String> {
        // 界面语言变了：中日韩字体与西文字体谁先谁后跟着变，字体表连同画好的字形重来一份
        if i18n::lang() != self.text_lang {
            self.text_lang = i18n::lang();
            self.text = Text::new();
        }
        let cfg = &self.settings.config;
        // 主题设置变了马上换表；设置窗口的系统标题栏也跟着固定主题/跟随系统调整。
        // 刚从固定主题退回跟随系统时，Linux 要补查一次系统明暗（固定主题期间本来不查）。
        let catalog_change = self.theme_state.set_catalog(cfg.theme_catalog());
        let preference_change = self.theme_state.set_preference(cfg.theme.as_deref());
        let theme_change = crate::ui::theme::PreferenceChange {
            changed: catalog_change.changed || preference_change.changed,
            entered_system: catalog_change.entered_system || preference_change.entered_system,
        };
        self.sync_settings_window_theme();
        self.sync_tool_window_theme();
        let (keymap, problems) = Keymap::from_config(cfg);
        self.keymap = keymap;
        self.bg = cfg.background.unwrap_or(DEFAULT_BACKGROUND);
        self.zoom_factor = 1.0 + f64::from(cfg.zoom_step.unwrap_or(DEFAULT_ZOOM_STEP)) / 100.0;
        self.font_px = cfg.font_size.unwrap_or(DEFAULT_FONT_SIZE);
        self.wrap = cfg.wrap.unwrap_or(DEFAULT_WRAP);
        self.preload = cfg.preload.unwrap_or(DEFAULT_PRELOAD);
        self.preload_max = cfg.preload_max_bytes();
        self.pan_step = cfg.pan_fraction();
        self.flash_scale = cfg.flash_scale();
        self.corner_zoom = cfg.corner_zoom.unwrap_or(DEFAULT_CORNER_ZOOM);
        self.corner_reach = cfg.corner_reach_px();
        self.navigator_on = cfg.navigator.unwrap_or(DEFAULT_NAVIGATOR);
        self.edit_dock = cfg.edit_dock.unwrap_or(DEFAULT_EDIT_DOCK);
        self.edit_status = cfg.edit_status.unwrap_or(DEFAULT_EDIT_STATUS);
        self.paste_path = cfg.paste_path.unwrap_or(DEFAULT_PASTE_PATH);
        self.chrome
            .set_enabled(cfg.toolbar.unwrap_or(DEFAULT_TOOLBAR));
        self.chrome.set_hide_delay(cfg.toolbar_hide_delay());
        self.nav.set_hide_delay(cfg.navigator_hide_delay());
        if !self.navigator_on {
            self.nav.cancel();
        }
        let (steps, bytes) = cfg.undo_limits();
        self.history.set_limits(steps, bytes);
        self.open_zoom = cfg.open_zoom.unwrap_or_default();
        self.pick_format = cfg.pick_format.unwrap_or_default();
        self.channel_tinted = cfg.channel_color.unwrap_or(DEFAULT_CHANNEL_COLOR);
        self.diff_gain = cfg.diff_gain.unwrap_or(DEFAULT_DIFF_GAIN);
        let budget = (cfg.cache_mb.unwrap_or(DEFAULT_CACHE_MB) as usize) << 20;
        let on_top = cfg.on_top.unwrap_or(DEFAULT_ON_TOP);
        let strip_on = cfg.strip.unwrap_or(DEFAULT_STRIP);
        let strip_size = cfg.strip_size.unwrap_or(DEFAULT_STRIP_SIZE);
        let gallery = GalleryPrefs {
            size: cfg.gallery_size.unwrap_or(DEFAULT_GALLERY_SIZE),
            names: cfg.gallery_names.unwrap_or(DEFAULT_GALLERY_NAMES),
        };
        let thumb_budget = cfg.thumb_cache_bytes();
        let thumb_disk_budget = cfg.thumbs_disk_bytes();
        let recent_on = cfg.recent_files.unwrap_or(DEFAULT_RECENT_FILES);
        // 关了“记住最近打开的文件”：已经记下的也清掉，不留着一份看不见的名单
        if !recent_on && self.settings.state.clear_files() {
            self.settings.save_state();
        }
        // 屏幕上的这张不能被淘汰
        let shown: Vec<&Source> = self.shown.iter().collect();
        self.cache.set_budget(budget, &shown);
        // 缩略图的内存上限也一样：条上与画廊里露着的那几张不能被淘汰
        let mut on_screen = self.strip_pinned();
        on_screen.extend(self.gallery_pinned());
        let pinned: Vec<&Source> = on_screen.iter().collect();
        self.thumbs.set_budget(thumb_budget, &pinned);
        self.thumbs.set_disk_budget(thumb_disk_budget);
        // 画廊的缩略图大小、名字显不显示变了：开着的画廊按新的重排
        self.set_gallery_prefs(gallery);
        // 缩略图的边长变了：条按新的高度重排，缩略图按新的边长重做
        if strip_size != self.strip.size {
            self.strip.size = strip_size;
            self.strip.restart();
        }
        // 只在配置里的值变了才去开关条：命令 strip 临时切换的结果，不该被无关的设置改动冲掉
        if strip_on != self.strip.config {
            self.strip.config = strip_on;
            self.set_strip(strip_on);
        }
        // 只在配置里的值变了才去动窗口：命令 on-top 临时切换的结果，不该被无关的设置改动冲掉
        if on_top != self.on_top_config {
            self.on_top_config = on_top;
            self.set_on_top(on_top);
        }
        // 开着的操作一览按新的键位重排
        self.help_rebuild();
        // 留的边变了窗口跟着重排：编辑视图里面板钉还是浮、状态栏要不要，缩略图条的开关与大小
        self.sync_frame();
        if self.edit_view && self.tool.is_some() {
            self.make_room_for_tool();
        }
        if theme_change.entered_system {
            self.query_system_theme_on_focus();
        }
        self.request_redraw();
        problems
    }

    /// 配置（重新）读进来了：按键表、颜色、外部工具都按它来。读不懂的地方亮在信息条里，
    /// 其余照常生效。`reloaded` 为真表示是用户改了文件之后重读的，没问题时也说一声。
    pub(super) fn apply_config(&mut self, reloaded: bool) {
        let problems = self.use_config();
        // 设置窗口开着：文件是在外面改的，窗口照新的内容刷新
        self.sync_settings_window(None);
        match problem_text(&problems) {
            Some(text) => self.flash(text, Tone::Error, Some(PROBLEM_FLASH)),
            None if reloaded => {
                self.flash(tr("已重新载入配置").into(), Tone::Normal, Some(DONE_FLASH))
            }
            None => {}
        }
    }

    /// 设置窗口要改配置文件里的几项：写进去、马上生效，再把结果交回窗口
    /// （成了没成、文件现在的样子）。文件里本来就有的问题这里不再提：窗口改的是别处，
    /// 每点一下都弹一次只会打扰。返回的就是交给窗口的那份结果（文件变了没有，或没写成的原因）。
    pub(super) fn change_settings(&mut self, ops: &[Op]) -> Result<bool, String> {
        let result = self.settings.change(ops);
        if matches!(result, Ok(true)) {
            self.use_config();
        }
        self.sync_settings_window(Some(result.clone()));
        result
    }

    /// 窗口回到前台：配置文件被改过就重新载入。
    pub(super) fn reload_config_if_changed(&mut self) {
        if self.settings.reload_config() {
            self.apply_config(true);
        }
    }

    /// 启动第 `n` 个外部工具，让它处理当前文件（图像在压缩包里时就是压缩包本身）。
    pub(super) fn run_tool(&mut self, n: u8) {
        let Some(tool) = self.settings.config.tools.get(usize::from(n)) else {
            return;
        };
        // 粘贴来的图没有文件可交给它（工具栏与菜单里这一项本来就是灰的）
        let Some(file) = self
            .list
            .current()
            .and_then(Source::container)
            .map(Path::to_path_buf)
        else {
            return;
        };
        let name = tool.name.clone();
        match external::launch(&tool.run, &file) {
            Ok(()) => self.flash(
                tr_fmt!("已启动 {name}", name = name),
                Tone::Normal,
                Some(DONE_FLASH),
            ),
            Err(why) => self.flash(
                tr_fmt!("{name}：{why}", name = name, why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 用文本编辑器打开配置文件；还没有就先建一份带说明的。
    pub(super) fn edit_config(&mut self) {
        let Some(path) = self.settings.config_path().map(Path::to_path_buf) else {
            self.flash(
                tr("找不到存放配置文件的位置").into(),
                Tone::Error,
                Some(FAILED_FLASH),
            );
            return;
        };
        if let Err(e) = config::create_if_missing(&path, &keymap::template()) {
            let why = tr_fmt!("无法创建配置文件 {path}：{e}", path = path.display(), e = e);
            self.flash(why, Tone::Error, Some(FAILED_FLASH));
            return;
        }
        match platform::open_in_text_editor(&path) {
            Ok(()) => self.flash(
                tr_fmt!("已打开 {}，保存后回到这里就会生效", path.display()),
                Tone::Normal,
                Some(PROBLEM_FLASH),
            ),
            Err(why) => self.flash(why, Tone::Error, Some(FAILED_FLASH)),
        }
    }

    /// 检查更新：只有用户点了才查一次。后台线程请系统的 curl 向 GitHub 发一个 GET，
    /// 把最新发布的版本标签拿来和自己的版本比（Issue #34）。程序自己没有网络代码，
    /// 联网的是 curl；结果回来时信息条或提问里见分晓（`finish_update_check`）。
    pub(super) fn check_update(&mut self) {
        if self.update_busy {
            // 还在查：把常驻的提示再亮出来就是，不另起一次
            self.flash(CHECKING_TEXT.tr().into(), Tone::Normal, None);
            return;
        }
        self.update_busy = true;
        self.flash(CHECKING_TEXT.tr().into(), Tone::Normal, None);
        let slot = self.update_result.clone();
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("pikna-update-check".into())
            .spawn(move || {
                let outcome = crate::update::check();
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(outcome);
                }
                let _ = proxy.send_event(crate::app::UserEvent::UpdateChecked);
            });
    }

    /// 后台的检查更新回来了：按结果亮信息条或提问。
    pub(super) fn finish_update_check(&mut self) {
        self.update_busy = false;
        let outcome = self
            .update_result
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        // “正在检查”的常驻提示该收了——除非用户中途又触发了别的提示把它换掉了
        if self.flash_is_update_check() {
            self.flash = None;
        }
        match outcome {
            Some(crate::update::Outcome::Current) => self.flash(
                tr_fmt!(
                    "已经是最新版本（{current}）",
                    current = env!("CARGO_PKG_VERSION")
                ),
                Tone::Normal,
                Some(PROBLEM_FLASH),
            ),
            Some(crate::update::Outcome::Newer(tag)) => {
                self.modal = Some(Modal::UpdateNewer(tag));
                self.request_redraw();
            }
            Some(crate::update::Outcome::Failed(why)) => {
                self.modal = Some(Modal::UpdateFailed(why));
                self.request_redraw();
            }
            None => {}
        }
    }

    /// 信息条上留着的还是“正在检查更新…”。
    fn flash_is_update_check(&self) -> bool {
        self.flash
            .as_ref()
            .is_some_and(|f| f.text == CHECKING_TEXT.tr())
    }

    /// 登记为默认看图软件。Windows 上登记完再打开系统的“默认应用”页，最后一步由用户点选；
    /// Linux 上登记就是设好了。macOS 没有这样的做法，直接把该怎么办说出来。
    /// 结果也在信息条里说了；没成功时返回的是同一句话。
    pub(super) fn set_default_viewer(&mut self) -> Result<(), String> {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => {
                let why = tr_fmt!("找不到程序自己的位置：{e}", e = e);
                self.flash(why.clone(), Tone::Error, Some(FAILED_FLASH));
                return Err(why);
            }
        };
        let report = match assoc::register(&exe) {
            Ok(report) => report,
            Err(why) => {
                self.flash(why.clone(), Tone::Error, Some(FAILED_FLASH));
                return Err(why);
            }
        };
        // 说明的第一行是一句话的结果，其余是给命令行看的细节
        let summary = report.lines().next().unwrap_or_default();
        match assoc::open_settings() {
            // 设置页盖在窗口前面，回来时还得看得到该怎么点：有最后一步的系统直接说怎么点，留得久一些
            Ok(()) => match assoc::last_step_hint() {
                Some(hint) => self.flash(hint, Tone::Normal, Some(LAST_STEP_FLASH)),
                None => self.flash(summary.into(), Tone::Normal, Some(PROBLEM_FLASH)),
            },
            Err(why) => {
                let text = format!("{summary}{why}");
                self.flash(text.clone(), Tone::Error, Some(FAILED_FLASH));
                return Err(text);
            }
        }
        Ok(())
    }

    /// “默认程序”页让办的事：办完把一句话的结果（可以带细节）交回设置窗口。
    pub(super) fn defaults_job(&mut self, job: DefaultsJob) {
        let text = match job {
            DefaultsJob::Claim(formats) => self.claim_formats(&formats),
            DefaultsJob::Restore => restore_formats(),
            DefaultsJob::Guide => match self.set_default_viewer() {
                Ok(()) => {
                    tr("已登记，并打开了系统的“默认应用”设置页：在那里点选 Pikna").to_string()
                }
                Err(why) => why,
            },
        };
        let restorable = assoc::backed_up();
        self.settings_defaults_done(text, restorable);
    }

    /// 把 `formats`（格式表达式）里的格式设成默认程序，返回给面板的结果。
    /// 实验性的做法没成，就退回到登记并打开系统设置页，让用户自己点选。
    fn claim_formats(&mut self, formats: &str) -> String {
        let chosen = match choice::parse(formats) {
            Ok(chosen) => chosen,
            Err(why) => return why,
        };
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => return tr_fmt!("找不到程序自己的位置：{e}", e = e),
        };
        // 记住这次的选择：下回打开这一页、或命令行 set-default 没写格式时就用它
        let remembered = self.change_settings(&[Op::set(Setting::DefaultFormats.name(), formats)]);
        let mut text = match assoc::claim(&exe, &chosen) {
            Ok(done) => done.summary(),
            Err(why) => {
                let guided = match self.set_default_viewer() {
                    Ok(()) => tr("已退回到登记，并打开了系统的“默认应用”设置页：在那里点选 Pikna")
                        .to_string(),
                    Err(guide) => guide,
                };
                tr_fmt!(
                    "实验性做法没成：{why}。{guided}",
                    why = why,
                    guided = guided
                )
            }
        };
        if let Err(why) = remembered {
            // 整句包起来：别的语言的括号与空格都不同，不能把尾巴直接接在后面
            text = tr_fmt!(
                "{text}（没能记住这次选的格式：{why}）",
                text = text,
                why = why
            );
        }
        text
    }
}

/// 把设成默认的格式换回原来的默认程序，返回给面板的结果。
fn restore_formats() -> String {
    match assoc::restore() {
        Ok(done) if done.is_empty() => tr("没有记着要换回的默认程序").to_string(),
        Ok(done) => done.summary(),
        Err(why) => why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_are_summarised_by_count() {
        assert_eq!(problem_text(&[]), None);
        assert_eq!(
            problem_text(&["第 3 行：不对".to_string()]).as_deref(),
            Some("配置文件有问题：第 3 行：不对")
        );
        let two = ["第 3 行：甲".to_string(), "第 9 行：乙".to_string()];
        assert_eq!(
            problem_text(&two).as_deref(),
            Some("配置文件有 2 处问题，第一处：第 3 行：甲")
        );
    }
}
