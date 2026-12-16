//! 按名字改与查设置：一次修改 [`Op`]，把一串修改落到 `config.toml` 的文本与文件上
//! （[`apply`]、[`apply_to_file`]：只动要改的那几行，改完读回来核对），
//! 以及 `pikna config get` 与 `list` 用的 [`get`]、[`list`]。

use super::*;

/// 一次修改：名字加值，或者取消。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Set(String, String),
    Unset(String),
}

impl Op {
    pub fn set(name: impl Into<String>, value: impl Into<String>) -> Op {
        Op::Set(name.into(), value.into())
    }

    pub fn unset(name: impl Into<String>) -> Op {
        Op::Unset(name.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolField {
    Name,
    Run,
    Key,
}

impl ToolField {
    fn key(self) -> &'static str {
        match self {
            ToolField::Name => "name",
            ToolField::Run => "run",
            ToolField::Key => "key",
        }
    }

    fn of(self, tool: &ToolSpec) -> String {
        match self {
            ToolField::Name => tool.name.clone(),
            ToolField::Run => tool.run.clone(),
            ToolField::Key => tool.key.clone().unwrap_or_default(),
        }
    }
}

/// 名字指的是什么。
enum Target {
    Plain(Setting),
    /// 一个按键或鼠标动作（它的写法）。
    Key(String),
    /// 键位预设（`keys.preset`——preset 不是合法的触发写法，占不了绑定的位子）。
    KeyPreset,
    /// 第几个（从 0 数起）外部工具的哪一项。
    ToolField(usize, ToolField),
    /// 整个外部工具。
    Tool(usize),
}

fn parse_name(name: &str) -> Result<Target, String> {
    let name = name.trim();
    if let Some(setting) = Setting::ALL.iter().find(|s| s.name() == name) {
        return Ok(Target::Plain(*setting));
    }
    if let Some(spec) = name.strip_prefix("keys.") {
        let spec = spec.trim();
        return if spec.is_empty() {
            Err(tr("keys. 后面要写按键或鼠标动作，如 keys.Ctrl+S").to_string())
        } else if spec == "preset" {
            Ok(Target::KeyPreset)
        } else {
            Ok(Target::Key(spec.to_string()))
        };
    }
    if let Some(rest) = name.strip_prefix("tool.") {
        let (n, field) = match rest.split_once('.') {
            Some((n, field)) => (n, Some(field)),
            None => (rest, None),
        };
        let slot = n
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_TOOLS).contains(n))
            .ok_or_else(|| {
                tr_fmt!(
                    "外部工具的序号应是 1 到 {MAX_TOOLS}，这里写的是“{n}”",
                    MAX_TOOLS = MAX_TOOLS,
                    n = n
                )
            })?
            - 1;
        return match field {
            None => Ok(Target::Tool(slot)),
            Some("name") => Ok(Target::ToolField(slot, ToolField::Name)),
            Some("run") => Ok(Target::ToolField(slot, ToolField::Run)),
            Some("key") => Ok(Target::ToolField(slot, ToolField::Key)),
            Some(other) => Err(tr_fmt!(
                "外部工具只有 name、run、key 三项，没有“{other}”",
                other = other
            )),
        };
    }
    // 漏写表名的（background 而不是 view.background）提醒一下
    let hint = Setting::ALL
        .iter()
        .find(|s| s.name().rsplit('.').next() == Some(name))
        .map(|s| tr_fmt!("，是不是想写 {}？", s.name()))
        .unwrap_or_default();
    Err(tr_fmt!(
        "不认识的设置“{name}”{hint}（pikna config list 可以看到全部）",
        name = name,
        hint = hint
    ))
}

/// 改完之后读回来，应该看到什么。
enum Expect {
    Nothing,
    Plain(Setting, Value),
    /// 触发的写法与命令的规范名字。
    Key(String, String),
    /// 键位预设的名字。
    KeyPreset(String),
    Tool(usize, ToolField, String),
}

fn verify(expect: &Expect, cfg: &Config, keymap: &Keymap) -> Result<(), String> {
    let mismatch = |what: String| {
        tr_fmt!(
            "改完读回来是 {what}，和要设的不一样，所以没有写入配置文件（遇到这种情况请报告）",
            what = what
        )
    };
    match expect {
        Expect::Nothing => Ok(()),
        Expect::Plain(setting, value) => {
            let got = setting.current(cfg);
            if got == *value {
                Ok(())
            } else {
                Err(mismatch(show_value(&got)))
            }
        }
        Expect::Key(spec, command) => {
            let got = keymap.command_of(spec)?;
            if got == *command {
                Ok(())
            } else {
                Err(mismatch(format!("“{got}”")))
            }
        }
        Expect::KeyPreset(name) => {
            let got = cfg.keys_preset.as_deref().unwrap_or("vieas");
            if got == name {
                Ok(())
            } else {
                Err(mismatch(format!("“{got}”")))
            }
        }
        Expect::Tool(slot, field, value) => {
            let got = cfg
                .tools
                .get(*slot)
                .map(|t| field.of(t))
                .unwrap_or_default();
            if got == *value {
                Ok(())
            } else {
                Err(mismatch(format!("“{got}”")))
            }
        }
    }
}

fn tool_at(cfg: &Config, slot: usize) -> Result<&ToolSpec, String> {
    cfg.tools.get(slot).ok_or_else(|| {
        tr_fmt!(
            "第 {} 个外部工具还不存在（现在有 {} 个）",
            slot + 1,
            cfg.tools.len()
        )
    })
}

/// 外部工具的快捷键也是“触发 = 命令”，检查时拿第一个工具槽的命令名顶替。
const TOOL_COMMAND: &str = "tool1";

fn set_tool(
    text: &str,
    cfg: &Config,
    slot: usize,
    field: ToolField,
    raw: &str,
) -> Result<(String, Expect), String> {
    let raw = raw.trim();
    match field {
        ToolField::Run if raw.is_empty() => {
            return Err(tr("run 不能是空的（要执行的命令行）").to_string())
        }
        ToolField::Key if raw.is_empty() => return unset_tool_field(text, cfg, slot, field),
        ToolField::Key => {
            keymap::check_binding(raw, TOOL_COMMAND)?;
        }
        ToolField::Name | ToolField::Run => {}
    }
    let value = Value::Str(raw.to_string());
    let expect = Expect::Tool(slot, field, raw.to_string());
    let Some(tool) = cfg.tools.get(slot) else {
        let have = cfg.tools.len();
        if slot > have {
            return Err(tr_fmt!(
                "现在只有 {have} 个外部工具，新建的从 tool.{arg0} 开始",
                arg0 = have + 1,
                have = have
            ));
        }
        if field != ToolField::Run {
            let n = slot + 1;
            return Err(tr_fmt!(
                "第 {n} 个外部工具还不存在，先用 pikna config set tool.{n}.run <命令行> 建出来",
                n = n
            ));
        }
        return Ok((edit::append_tool(text, &[("run", &value)]), expect));
    };
    let at = At {
        place: Place::Tool(tool.line),
        key: field.key(),
        quote_key: false,
        same: None,
    };
    Ok((edit::set(text, &at, &value)?, expect))
}

fn unset_tool_field(
    text: &str,
    cfg: &Config,
    slot: usize,
    field: ToolField,
) -> Result<(String, Expect), String> {
    let tool = tool_at(cfg, slot)?;
    let at = At {
        place: Place::Tool(tool.line),
        key: field.key(),
        quote_key: false,
        same: None,
    };
    Ok((edit::unset(text, &at)?, Expect::Nothing))
}

fn set(text: &str, cfg: &Config, name: &str, raw: &str) -> Result<(String, Expect), String> {
    match parse_name(name)? {
        Target::Plain(setting) => {
            let value = setting
                .parse_in_config(raw, cfg)
                .map_err(|why| tr_fmt!("{setting}：{why}", setting = setting.name(), why = why))?;
            // 整数秒写成 3 而不是 3.0
            let written = match &value {
                Value::Float(x) if x.fract() == 0.0 => Value::Int(*x as i64),
                other => other.clone(),
            };
            let (table, key) = setting.place();
            let at = At {
                place: Place::Table(table),
                key,
                quote_key: false,
                same: None,
            };
            Ok((
                edit::set(text, &at, &written)?,
                Expect::Plain(setting, value),
            ))
        }
        Target::Key(spec) => {
            let command = keymap::check_binding(&spec, raw.trim())?;
            let same = |key: &str| keymap::same_trigger(key, &spec);
            let at = At {
                place: Place::Table("keys"),
                key: &spec,
                quote_key: true,
                same: Some(&same),
            };
            let next = edit::set(text, &at, &Value::Str(command.clone()))?;
            Ok((next, Expect::Key(spec.clone(), command)))
        }
        Target::KeyPreset => {
            let name = raw.trim();
            if keymap::Preset::from_name(name).is_none() {
                return Err(tr_fmt!(
                    "键位预设“{name}”不存在，应写 vieas 或 general",
                    name = name
                ));
            }
            let at = At {
                place: Place::Table("keys"),
                key: "preset",
                quote_key: false,
                same: None,
            };
            let next = edit::set(text, &at, &Value::Str(name.to_string()))?;
            Ok((next, Expect::KeyPreset(name.to_string())))
        }
        Target::ToolField(slot, field) => set_tool(text, cfg, slot, field, raw),
        Target::Tool(_) => Err(tr(
            "整个外部工具不能直接设值：分别设 tool.N.run、tool.N.name、tool.N.key；\
             不要了用 unset tool.N",
        )
        .to_string()),
    }
}

fn unset(text: &str, cfg: &Config, name: &str) -> Result<(String, Expect), String> {
    match parse_name(name)? {
        Target::Plain(setting) => {
            let (table, key) = setting.place();
            let at = At {
                place: Place::Table(table),
                key,
                quote_key: false,
                same: None,
            };
            Ok((edit::unset(text, &at)?, Expect::Nothing))
        }
        Target::Key(spec) => {
            let same = |key: &str| keymap::same_trigger(key, &spec);
            let at = At {
                place: Place::Table("keys"),
                key: &spec,
                quote_key: true,
                same: Some(&same),
            };
            Ok((edit::unset(text, &at)?, Expect::Nothing))
        }
        Target::KeyPreset => {
            let at = At {
                place: Place::Table("keys"),
                key: "preset",
                quote_key: false,
                same: None,
            };
            Ok((edit::unset(text, &at)?, Expect::Nothing))
        }
        Target::ToolField(_, ToolField::Run) => {
            Err(tr("run 是外部工具必不可少的一项；不要这个工具了，用 unset tool.N").to_string())
        }
        Target::ToolField(slot, field) => unset_tool_field(text, cfg, slot, field),
        Target::Tool(slot) => {
            let tool = tool_at(cfg, slot)?;
            Ok((edit::remove_tool(text, tool.line)?, Expect::Nothing))
        }
    }
}

/// 去掉问题开头的“第 N 行：”，只剩说了什么（改动会让后面的行号挪位）。
fn bare(problem: &str) -> &str {
    split_at_line(problem).map_or(problem, |(_, what)| what)
}

/// 改完之后比改之前多出来的第一个问题；没有多出来就是 `None`。
/// 同一句话出现几次就算几个；问题多到几千条的文件也是线性的。
pub(super) fn new_problem(before: &[String], after: &[String]) -> Option<String> {
    let mut old: HashMap<&str, usize> = HashMap::new();
    for problem in before {
        *old.entry(bare(problem)).or_default() += 1;
    }
    after
        .iter()
        .find(|problem| match old.get_mut(bare(problem)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .cloned()
}

fn apply_one(text: &str, op: &Op) -> Result<String, String> {
    let before = Config::parse(text);
    let (next, expect) = match op {
        Op::Set(name, raw) => set(text, &before, name, raw)?,
        Op::Unset(name) => unset(text, &before, name)?,
    };
    let after = Config::parse(&next);
    let (keymap, problems) = Keymap::from_config(&after);
    let (_, old_problems) = Keymap::from_config(&before);
    // 改完冒出新的问题，说明这一改把文件弄坏了
    if let Some(problem) = new_problem(&old_problems, &problems) {
        return Err(tr_fmt!(
            "改完配置文件会出问题（{problem}），所以没有写入",
            problem = problem
        ));
    }
    verify(&expect, &after, &keymap)?;
    Ok(next)
}

/// 把 `ops` 依次用在 `text` 上，返回改后的文本。任何一步出了问题（名字不对、值不合适、
/// 改完读不回来、文件里冒出新的问题）就整个不改。
pub fn apply(text: &str, ops: &[Op]) -> Result<String, String> {
    let mut text = text.to_string();
    for op in ops {
        text = apply_one(&text, op)?;
    }
    Ok(text)
}

/// 把 `ops` 写进 `path` 指的配置文件；文件还没有，就先照带说明的模板建出来再改。
/// 全有或全无；没有任何实际改动时不碰文件。返回文件是不是真的变了。
pub fn apply_to_file(path: &Path, ops: &[Op]) -> Result<bool, String> {
    let text = match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| tr_fmt!("{} 不是有效的 UTF-8 文本，没有改动它", path.display()))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => keymap::template(),
        Err(e) => return Err(tr_fmt!("读不了 {path}：{e}", path = path.display(), e = e)),
    };
    let next = apply(&text, ops)?;
    if next == text {
        return Ok(false);
    }
    write_atomically(path, &next)
        .map_err(|e| tr_fmt!("写不了 {path}：{e}", path = path.display(), e = e))?;
    Ok(true)
}

/// `pikna config get <名字>`：一个设置现在的值（开关、颜色、秒数、命令名、外部工具的某一项）。
pub fn get(cfg: &Config, name: &str) -> Result<String, String> {
    Ok(match parse_name(name)? {
        Target::Plain(setting) => show_value(&setting.current(cfg)),
        Target::Key(spec) => Keymap::from_config(cfg).0.command_of(&spec)?,
        Target::KeyPreset => cfg.keys_preset.as_deref().unwrap_or("vieas").to_string(),
        Target::ToolField(slot, field) => field.of(tool_at(cfg, slot)?),
        Target::Tool(_) => {
            return Err(tr(
                "整个外部工具没有单一的值，请分别取 tool.N.name、tool.N.run、tool.N.key",
            )
            .to_string())
        }
    })
}

/// `pikna config list`：每个普通设置的现在值（和默认值不同的注明默认值），
/// 再列出用户在配置里写的按键与外部工具。
pub fn list(cfg: &Config) -> String {
    let mut out = String::new();
    for setting in Setting::ALL {
        let value = show_value(&setting.current(cfg));
        let default = show_value(&setting.default_value());
        let note = if value == default {
            String::new()
        } else {
            // 前面空一格：英文的 “(default x)” 要和上一句分开；中文里也无妨
            format!(" {}", tr_fmt!("（默认 {default}）", default = default))
        };
        out.push_str(&format!(
            "{:<20}{:<10}{}{note}\n",
            setting.name(),
            value,
            setting.about()
        ));
    }
    if !cfg.keys.is_empty() {
        out.push_str(tr(
            "\n你写的按键与鼠标动作（每个命令现在绑着什么见 pikna keys）：\n",
        ));
        for binding in &cfg.keys {
            let command = match binding.command.as_str() {
                "" => tr("\"\"（取消默认绑定）"),
                other => other,
            };
            out.push_str(&format!("keys.{:<20}{command}\n", binding.trigger));
        }
    }
    if !cfg.tools.is_empty() {
        out.push_str(tr("\n外部工具：\n"));
        for (i, tool) in cfg.tools.iter().enumerate() {
            let n = i + 1;
            out.push_str(&format!("tool.{n}.name  {}\n", tool.name));
            out.push_str(&format!("tool.{n}.run   {}\n", tool.run));
            if let Some(key) = &tool.key {
                out.push_str(&format!("tool.{n}.key   {key}\n"));
            }
        }
    }
    out
}
