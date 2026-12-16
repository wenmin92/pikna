//! 把 `config.toml` 里的各节读进 [`Config`]：每一节一个 `read_*`，读不懂的地方记进
//! [`Problems`]（那一行跳过，别的照常读）。

use super::*;

impl Config {
    pub(super) fn read_view(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "background" => &mut self.background,
                "zoom_step" => {
                    self.zoom_step = problems.whole(e, tr("滚轮每格缩放的百分比"), &ZOOM_STEP);
                    continue;
                }
                "pan_step" => {
                    self.pan_step = problems.whole(e, tr("键盘平移一下看窗口的百分比"), &PAN_STEP);
                    continue;
                }
                "open_zoom" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        match OpenZoom::from_key(text) {
                            Some(mode) => self.open_zoom = Some(mode),
                            None => problems.add(
                                e.line,
                                tr_fmt!(
                                    "[view] open_zoom：“{text}”不是打开时的缩放方式，\
                                     应写 auto、actual、fit、fit-width、fit-height、fill 或 keep",
                                    text = text
                                ),
                            ),
                        }
                    }
                    continue;
                }
                "pick_format" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        match PickFormat::from_key(text) {
                            Some(format) => self.pick_format = Some(format),
                            None => problems.add(
                                e.line,
                                tr_fmt!(
                                    "[view] pick_format：“{text}”不是颜色值的写法，\
                                     应写 hex、rgb、hsl、hsv 或 cmyk",
                                    text = text
                                ),
                            ),
                        }
                    }
                    continue;
                }
                "channel_color" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.channel_color = Some(v);
                    }
                    continue;
                }
                "diff_gain" => {
                    self.diff_gain = problems.whole(e, tr("差异的放大倍数"), &DIFF_GAIN);
                    continue;
                }
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[view] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            let Some(text) = problems.want(e, tr("颜色字符串"), Value::as_str) else {
                continue;
            };
            match parse_color(text) {
                Some(color) => *slot = Some(color),
                None => problems.add(
                    e.line,
                    tr_fmt!(
                        "“{text}”不是颜色，应写成 \"#rrggbb\" 或 \"#rgb\"",
                        text = text
                    ),
                ),
            }
        }
    }

    pub(super) fn read_window(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "on_top" => &mut self.on_top,
                "corner_zoom" => &mut self.corner_zoom,
                "corner_reach" => {
                    self.corner_reach =
                        problems.whole(e, tr("拖角的判定范围（像素）"), &CORNER_REACH);
                    continue;
                }
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[window] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    pub(super) fn read_ui(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "font_size" => {
                    self.font_size = problems.whole(e, tr("字号"), &FONT_SIZE);
                    continue;
                }
                "toolbar_delay" => {
                    self.toolbar_delay =
                        problems.whole(e, tr("工具栏收起前的等待（毫秒）"), &HIDE_DELAY_MS);
                    continue;
                }
                "navigator_delay" => {
                    self.navigator_delay =
                        problems.whole(e, tr("导航小窗收起前的等待（毫秒）"), &HIDE_DELAY_MS);
                    continue;
                }
                "flash_time" => {
                    self.flash_time = problems.whole(e, tr("提示停留时间的倍数（%）"), &FLASH_TIME);
                    continue;
                }
                "language" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        match Pref::from_key(text) {
                            Some(pref) => self.language = Some(pref),
                            None => problems.add(
                                e.line,
                                tr_fmt!(
                                    "[ui] language：“{text}”不是界面语言，应写 auto、zh 或 en",
                                    text = text
                                ),
                            ),
                        }
                    }
                    continue;
                }
                "theme" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        if self.has_theme(text) {
                            self.theme = Some(text.to_string());
                        } else {
                            problems.add(
                                e.line,
                                tr_fmt!(
                                    "[ui] theme：“{text}”不是界面主题，应写 {choices}",
                                    text = text,
                                    choices = self.theme_choice_list()
                                ),
                            );
                        }
                    }
                    continue;
                }
                "strip_size" => {
                    self.strip_size = problems.whole(e, tr("缩略图的最长边（像素）"), &STRIP_SIZE);
                    continue;
                }
                "gallery_size" => {
                    self.gallery_size =
                        problems.whole(e, tr("画廊缩略图的最长边（像素）"), &GALLERY_SIZE);
                    continue;
                }
                "toolbar" => &mut self.toolbar,
                "navigator" => &mut self.navigator,
                "strip" => &mut self.strip,
                "gallery_names" => &mut self.gallery_names,
                "recent_files" => &mut self.recent_files,
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[ui] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    pub(super) fn read_theme(&mut self, table: &toml::Table, problems: &mut Problems) {
        let mut complete = true;
        let name = match table.get("name") {
            None => {
                problems.add(
                    table.line,
                    tr("[[theme]] 缺少 name（主题名），这一整段被忽略"),
                );
                complete = false;
                None
            }
            Some(entry) => match problems.want(entry, tr("字符串"), Value::as_str) {
                Some(raw) => {
                    let name = raw.trim();
                    if name.is_empty() {
                        problems.add(table.line, tr("[[theme]] name 不能是空的，这一整段被忽略"));
                        complete = false;
                        None
                    } else if name == "system" {
                        problems.add(
                            table.line,
                            tr("[[theme]] name 不能叫 system，这一整段被忽略"),
                        );
                        complete = false;
                        None
                    } else if crate::ui::theme::is_builtin_theme(name) {
                        problems.add(
                            table.line,
                            tr_fmt!(
                                "[[theme]] name：“{name}”与内置主题重名，这一整段被忽略",
                                name = name
                            ),
                        );
                        complete = false;
                        None
                    } else if self.themes.iter().any(|theme| theme.entry.id == name) {
                        problems.add(
                            table.line,
                            tr_fmt!(
                                "[[theme]] name：“{name}”与前面的自定义主题重名，这一整段被忽略",
                                name = name
                            ),
                        );
                        complete = false;
                        None
                    } else {
                        Some(name.to_string())
                    }
                }
                None => {
                    complete = false;
                    None
                }
            },
        };
        let base = match table.get("base") {
            None => {
                problems.add(
                    table.line,
                    tr("[[theme]] 缺少 base（要继承的内置主题），这一整段被忽略"),
                );
                complete = false;
                None
            }
            Some(entry) => match problems.want(entry, tr("字符串"), Value::as_str) {
                Some(base) => match crate::ui::theme::builtin_theme(base) {
                    Some(entry) => Some((base.to_string(), entry)),
                    None => {
                        problems.add(
                            table.line,
                            tr_fmt!(
                                "[[theme]] base：“{base}”不是内置主题，这一整段被忽略",
                                base = base
                            ),
                        );
                        complete = false;
                        None
                    }
                },
                None => {
                    complete = false;
                    None
                }
            },
        };
        if !complete {
            return;
        }
        let (name, (base, base_entry)) = match (name, base) {
            (Some(name), Some(base)) => (name, base),
            _ => return,
        };

        let mut theme = base_entry.theme;
        for e in &table.entries {
            if matches!(e.key.as_str(), "name" | "base") {
                continue;
            }
            let Some(text) = problems.want(e, tr("颜色字符串"), Value::as_str) else {
                continue;
            };
            let Some(color) = crate::ui::theme::parse_theme_color(text) else {
                problems.add(
                    e.line,
                    tr_fmt!(
                        "“{text}”不是主题颜色，应写成 \"#rgb\"、\"#rrggbb\" 或 \"#rrggbbaa\"",
                        text = text
                    ),
                );
                continue;
            };
            if !crate::ui::theme::apply_theme_color(&mut theme, &e.key, color) {
                problems.add(
                    e.line,
                    tr_fmt!("[[theme]] 里不认识的设置“{key}”", key = e.key),
                );
            }
        }
        self.themes.push(CustomTheme {
            base,
            entry: ThemeEntry {
                id: name.clone(),
                label: name,
                polarity: base_entry.polarity,
                theme,
                custom: true,
            },
            line: table.line,
        });
    }

    pub(super) fn read_browse(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "wrap" => &mut self.wrap,
                "preload" => &mut self.preload,
                "preload_max" => {
                    self.preload_max =
                        problems.whole(e, tr("不预读的文件大小（MB）"), &PRELOAD_MAX_MB);
                    continue;
                }
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[browse] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    pub(super) fn read_cache(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "size" => self.cache_mb = problems.whole(e, tr("缓存上限（MB）"), &CACHE_MB),
                "thumbs" => {
                    self.thumb_cache_mb =
                        problems.whole(e, tr("缩略图缓存上限（MB）"), &THUMB_CACHE_MB);
                }
                "thumbs_disk" => {
                    self.thumbs_disk_mb =
                        problems.whole(e, tr("缩略图落盘缓存上限（MB）"), &THUMBS_DISK_MB);
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[cache] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    pub(super) fn read_edit(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "undo_steps" => {
                    self.undo_steps = problems.whole(e, tr("撤销的步数"), &UNDO_STEPS);
                }
                "undo_memory" => {
                    self.undo_memory = problems.whole(e, tr("撤销占内存的上限（MB）"), &UNDO_MB);
                }
                "dock_panels" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.edit_dock = Some(v);
                    }
                }
                "status_bar" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.edit_status = Some(v);
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[edit] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    pub(super) fn read_files(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "paste_path" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.paste_path = Some(v);
                    }
                }
                "rename_pattern" => {
                    let Some(text) = problems.want(e, tr("字符串"), Value::as_str) else {
                        continue;
                    };
                    match batch::check_pattern(text) {
                        Ok(()) => self.rename_pattern = Some(text.trim().to_string()),
                        Err(why) => {
                            problems
                                .add(e.line, tr_fmt!("[files] rename_pattern：{why}", why = why));
                        }
                    }
                }
                "rename_start" => {
                    self.rename_start =
                        problems.whole(e, tr("批量重命名的起始序号"), &RENAME_START);
                }
                "rename_digits" => {
                    self.rename_digits =
                        problems.whole(e, tr("批量重命名的序号位数"), &RENAME_DIGITS);
                }
                "rename_ext" => {
                    let Some(text) = problems.want(e, tr("字符串"), Value::as_str) else {
                        continue;
                    };
                    match ExtCase::parse(text) {
                        Some(case) => self.rename_ext = Some(case),
                        None => problems.add(
                            e.line,
                            tr_fmt!(
                                "[files] rename_ext：“{text}”不是扩展名的写法，\
                                 应写 keep、lower 或 upper",
                                text = text
                            ),
                        ),
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[files] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    pub(super) fn read_default_app(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "formats" => {
                    let Some(text) = problems.want(e, tr("格式表达式（字符串）"), Value::as_str)
                    else {
                        continue;
                    };
                    match choice::parse(text) {
                        Ok(_) => self.default_formats = Some(choice::normalize(text)),
                        Err(why) => {
                            problems.add(e.line, tr_fmt!("[default_app] formats：{why}", why = why))
                        }
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[default_app] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    pub(super) fn read_ocr(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let key = e.key.as_str();
            if !matches!(key, "engine" | "languages" | "tesseract") {
                problems.add(e.line, tr_fmt!("[ocr] 里不认识的设置“{key}”", key = key));
                continue;
            }
            let Some(text) = problems.want(e, tr("字符串"), Value::as_str) else {
                continue;
            };
            match key {
                "engine" => match Engine::from_key(text) {
                    Some(engine) => self.ocr_engine = Some(engine),
                    None => problems.add(
                        e.line,
                        tr_fmt!(
                            "[ocr] engine：“{text}”不是识别引擎，应写 auto、system 或 tesseract",
                            text = text
                        ),
                    ),
                },
                "languages" => match langs::parse_list(text) {
                    Ok(list) => self.ocr_languages = Some(list),
                    Err(why) => problems.add(e.line, tr_fmt!("[ocr] languages：{why}", why = why)),
                },
                // 空串是“自己去找”
                _ => {
                    self.ocr_tesseract = Some(text.trim())
                        .filter(|t| !t.is_empty())
                        .map(PathBuf::from);
                }
            }
        }
    }

    pub(super) fn read_pin(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "opacity" => {
                    self.pin_opacity = problems.whole(e, tr("贴图的不透明度"), &PIN_OPACITY);
                    continue;
                }
                "border" => &mut self.pin_border,
                "on_top" => &mut self.pin_on_top,
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[pin] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    pub(super) fn read_slideshow(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "interval" => {
                    let Some(secs) = problems.want(e, tr("秒数（数字）"), Value::as_number)
                    else {
                        continue;
                    };
                    if SLIDESHOW_SECS.contains(&secs) {
                        self.slideshow_interval = Some(Duration::from_secs_f64(secs));
                    } else {
                        problems.add(
                            e.line,
                            tr_fmt!(
                                "幻灯片每张停留 {secs} 秒不合适，应在 {start}～{end} 之间",
                                start = SLIDESHOW_SECS.start(),
                                end = SLIDESHOW_SECS.end(),
                                secs = secs
                            ),
                        );
                    }
                }
                "loop" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.slideshow_loop = Some(v);
                    }
                }
                "fullscreen" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.slideshow_fullscreen = Some(v);
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[slideshow] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    pub(super) fn read_keys(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            // preset 不是绑定（也不是合法的扳机写法）：先挑出来，验过名字再收
            if e.key == "preset" {
                if let Some(name) = problems.want(e, tr("预设名（字符串）"), Value::as_str)
                {
                    let name = name.trim();
                    if crate::keymap::Preset::from_name(name).is_some() {
                        self.keys_preset = Some(name.to_string());
                    } else {
                        problems.add(
                            e.line,
                            tr_fmt!("键位预设“{name}”不存在，应写 vieas 或 general", name = name),
                        );
                    }
                }
                continue;
            }
            if let Some(command) = problems.want(e, tr("命令名（字符串）"), Value::as_str) {
                self.keys.push(Binding {
                    trigger: e.key.clone(),
                    command: command.trim().to_string(),
                    line: e.line,
                });
            }
        }
    }

    pub(super) fn read_tool(&mut self, table: &toml::Table, problems: &mut Problems) {
        let mut name = None;
        let mut run = None;
        let mut key = None;
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "name" => &mut name,
                "run" => &mut run,
                "key" => &mut key,
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[[tool]] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            *slot = problems
                .want(e, tr("字符串"), Value::as_str)
                .map(str::to_string);
        }
        let Some(run) = run.filter(|r| !r.trim().is_empty()) else {
            problems.add(
                table.line,
                tr("[[tool]] 缺少 run（要执行的命令行），这一项被忽略"),
            );
            return;
        };
        if self.tools.len() >= MAX_TOOLS {
            problems.add(
                table.line,
                tr_fmt!(
                    "外部工具最多 {MAX_TOOLS} 个，这一项被忽略",
                    MAX_TOOLS = MAX_TOOLS
                ),
            );
            return;
        }
        let name = name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| program_name(&run));
        self.tools.push(ToolSpec {
            name,
            run,
            key: key.filter(|k| !k.trim().is_empty()),
            line: table.line,
        });
    }
}

/// 命令行里程序的名字（不含目录与扩展名），没起名的外部工具拿它当菜单上的字。
pub(super) fn program_name(run: &str) -> String {
    let run = run.trim();
    let first = match run.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => run.split_whitespace().next().unwrap_or(""),
    };
    // 两种分隔符都认：配置在哪个系统上写的，路径就是哪个系统的写法
    let file = first.rsplit(['/', '\\']).next().unwrap_or(first);
    file.rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|stem| !stem.is_empty())
        .unwrap_or(file)
        .to_string()
}
