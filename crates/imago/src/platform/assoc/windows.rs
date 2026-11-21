//! Windows：写当前用户的注册表（`HKEY_CURRENT_USER`），不需要管理员权限，也不动系统文件。
//!
//! 登记三样东西：
//! 1. 每个类别的 ProgID `imago.<类别>`（显示名、图标、“打开”命令），以及每个扩展名下的
//!    `OpenWithProgids`——于是右键“打开方式”里有 imago，“默认应用”里选这个扩展名时也有；
//! 2. `Applications\imago.exe`——给“打开方式 → 选择其他应用”用；
//! 3. `Software\imago\Capabilities` 加 `RegisteredApplications`——设置“默认应用”列表里的 imago 条目。
//!
//! Windows 10 / 11 不允许程序自己把自己设成默认（用户的选择带校验哈希，被别人改了会被重置），
//! 所以最后一步必须由用户在“设置 → 应用 → 默认应用”里点一下；登记之后用 [`open_settings`] 把那一页打开。
//!
//! 先算出要做的全部操作（[`register_plan`]、[`unregister_plan`]，纯函数，好测试），再逐条执行（[`apply`]）。

use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_NONE, REG_OPTION_NON_VOLATILE, REG_SZ,
    },
    UI::{
        Shell::{SHChangeNotify, ShellExecuteW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

use super::{enabled_families, Family, FAMILIES};
use crate::platform::wide;

/// 在“默认应用”里登记的名字，同时是 `Software\<名字>` 与 `RegisteredApplications` 里的值名。
const APP_NAME: &str = "imago";
const DESCRIPTION: &str = "小巧、快速的看图软件";

/// 注册表树的位置（相对 `HKEY_CURRENT_USER`）。
/// 正式用 `Software`；测试换成一棵私有的子树，免得动到真实的文件关联。
struct Layout {
    software: String,
}

impl Layout {
    fn real() -> Self {
        Self {
            software: "Software".into(),
        }
    }

    /// 文件类型与程序条目的根（HKCR 的用户部分）。
    fn classes(&self) -> String {
        format!(r"{}\Classes", self.software)
    }

    /// 程序自己的 `Capabilities` 键。
    fn capabilities(&self) -> String {
        format!(r"{}\{APP_NAME}\Capabilities", self.software)
    }

    /// 设置里“默认应用”列表的来源：值名是程序名，值是它的 `Capabilities` 键路径。
    fn registered_apps(&self) -> String {
        format!(r"{}\RegisteredApplications", self.software)
    }
}

fn prog_id(family: &Family) -> String {
    format!("imago.{}", family.id)
}

/// 注册表里的一步操作。
#[derive(Debug, PartialEq, Eq)]
enum Op {
    /// 字符串值；`name` 为 `None` 是这个键的默认值。
    Text {
        key: String,
        name: Option<String>,
        text: String,
    },
    /// 没有数据的值（`REG_NONE`）：`OpenWithProgids` 里用它表示“这个程序也能打开”。
    Marker {
        key: String,
        name: String,
    },
    DeleteValue {
        key: String,
        name: String,
    },
    DeleteTree {
        key: String,
    },
}

fn text(key: &str, name: Option<&str>, text: &str) -> Op {
    Op::Text {
        key: key.into(),
        name: name.map(Into::into),
        text: text.into(),
    }
}

fn marker(key: &str, name: &str) -> Op {
    Op::Marker {
        key: key.into(),
        name: name.into(),
    }
}

/// 登记要做的全部操作：`families` 是这个构建打得开的类别及其扩展名。
fn register_plan(layout: &Layout, exe: &Path, families: &[(&Family, Vec<&str>)]) -> Vec<Op> {
    let exe = exe.display().to_string();
    let command = format!("\"{exe}\" \"%1\"");
    let icon = format!("\"{exe}\",0");
    let classes = layout.classes();
    let caps = layout.capabilities();
    let app = format!(r"{classes}\Applications\{APP_NAME}.exe");

    let mut ops = vec![
        // “打开方式 → 选择其他应用”里的程序条目
        text(&app, Some("FriendlyAppName"), APP_NAME),
        text(&format!(r"{app}\DefaultIcon"), None, &icon),
        text(&format!(r"{app}\shell\open\command"), None, &command),
        // 设置“默认应用”列表里的条目
        text(&caps, Some("ApplicationName"), APP_NAME),
        text(&caps, Some("ApplicationDescription"), DESCRIPTION),
        text(&caps, Some("ApplicationIcon"), &icon),
        text(&layout.registered_apps(), Some(APP_NAME), &caps),
    ];
    for (family, exts) in families {
        let id = prog_id(family);
        let class = format!(r"{classes}\{id}");
        ops.push(text(&class, None, family.label));
        ops.push(text(&format!(r"{class}\DefaultIcon"), None, &icon));
        ops.push(text(
            &format!(r"{class}\shell\open\command"),
            None,
            &command,
        ));
        for ext in exts {
            let dotted = format!(".{ext}");
            ops.push(marker(&format!(r"{classes}\{dotted}\OpenWithProgids"), &id));
            ops.push(text(
                &format!(r"{caps}\FileAssociations"),
                Some(&dotted),
                &id,
            ));
            ops.push(text(&format!(r"{app}\SupportedTypes"), Some(&dotted), ""));
        }
    }
    ops
}

/// 撤销登记要做的全部操作。不看当前构建开了哪些特性：所有类别、所有扩展名都清，
/// 这样换过构建、或者以前登记过更多类型，也能清干净。
fn unregister_plan(layout: &Layout) -> Vec<Op> {
    let classes = layout.classes();
    let mut ops = Vec::new();
    for family in FAMILIES {
        let id = prog_id(family);
        ops.push(Op::DeleteTree {
            key: format!(r"{classes}\{id}"),
        });
        for ext in family.exts {
            ops.push(Op::DeleteValue {
                key: format!(r"{classes}\.{ext}\OpenWithProgids"),
                name: id.clone(),
            });
        }
    }
    ops.push(Op::DeleteTree {
        key: format!(r"{classes}\Applications\{APP_NAME}.exe"),
    });
    ops.push(Op::DeleteTree {
        key: format!(r"{}\{APP_NAME}", layout.software),
    });
    ops.push(Op::DeleteValue {
        key: layout.registered_apps(),
        name: APP_NAME.into(),
    });
    ops
}

/// Win32 错误码。
type Code = u32;

fn ok_if(code: Code, also_fine: &[Code]) -> Result<(), Code> {
    if code == ERROR_SUCCESS || also_fine.contains(&code) {
        Ok(())
    } else {
        Err(code)
    }
}

/// 要删的东西本来就不存在，不算错。
const MISSING: [Code; 2] = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND];

fn name_ptr(name: &Option<Vec<u16>>) -> *const u16 {
    name.as_ref().map_or(null(), |n| n.as_ptr())
}

/// 值的内容：文字，或者没有数据。
enum Data<'a> {
    Text(&'a str),
    None,
}

/// 创建（已有就打开）键，写一个值。
fn set_value(key: &str, name: Option<&str>, data: Data) -> Result<(), Code> {
    let key = wide(key);
    let name = name.map(wide);
    let mut hkey: HKEY = null_mut();
    // SAFETY: 路径以 0 结尾且在调用期间有效；其余指针为空或指向局部变量。
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        )
    };
    ok_if(code, &[])?;
    let code = match data {
        Data::Text(s) => {
            let w = wide(s);
            // SAFETY: `hkey` 刚打开；数据是以 0 结尾的 UTF-16，字节数把结尾的 0 也算上。
            unsafe {
                RegSetValueExW(
                    hkey,
                    name_ptr(&name),
                    0,
                    REG_SZ,
                    w.as_ptr().cast(),
                    (w.len() * 2) as u32,
                )
            }
        }
        // SAFETY: 同上；没有数据，指针为空、长度为 0。
        Data::None => unsafe { RegSetValueExW(hkey, name_ptr(&name), 0, REG_NONE, null(), 0) },
    };
    // SAFETY: `hkey` 是上面成功打开的句柄，只关一次。
    unsafe { RegCloseKey(hkey) };
    ok_if(code, &[])
}

fn delete_value(key: &str, name: &str) -> Result<(), Code> {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: 两个字符串都以 0 结尾且在调用期间有效。
    let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    ok_if(code, &MISSING)
}

fn delete_tree(key: &str) -> Result<(), Code> {
    let key = wide(key);
    // SAFETY: 路径以 0 结尾且在调用期间有效。
    let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
    ok_if(code, &MISSING)
}

/// 逐条执行；遇到第一个失败就停下，说明是哪个键、系统怎么说。
fn apply(ops: &[Op]) -> Result<(), String> {
    for op in ops {
        let (key, result) = match op {
            Op::Text { key, name, text } => {
                (key, set_value(key, name.as_deref(), Data::Text(text)))
            }
            Op::Marker { key, name } => (key, set_value(key, Some(name), Data::None)),
            Op::DeleteValue { key, name } => (key, delete_value(key, name)),
            Op::DeleteTree { key } => (key, delete_tree(key)),
        };
        result.map_err(|code| format!("{key}：{}", io::Error::from_raw_os_error(code as i32)))?;
    }
    Ok(())
}

/// 告诉资源管理器“文件关联变了”，让它重新读，不必注销或重启。
fn notify_shell() {
    // SAFETY: 只发一个全局通知，不带任何指针。
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
}

/// 把 imago 登记为可选的默认看图软件，返回给用户看的说明。
pub fn register(exe: &Path) -> Result<String, String> {
    let families = enabled_families();
    apply(&register_plan(&Layout::real(), exe, &families))
        .map_err(|e| format!("无法写入注册表：{e}"))?;
    notify_shell();
    let all: Vec<&str> = families
        .iter()
        .flat_map(|(_, exts)| exts.iter().copied())
        .collect();
    Ok(format!(
        "已把 imago 登记为可选的默认看图软件（只改了当前用户的注册表，没有动系统文件）。\n\
         程序：{}\n\
         类型：{} 种扩展名（{}）\n\
         还差最后一步：Windows 不允许程序替你决定默认程序，\
         请在“设置 → 应用 → 默认应用”里为这些类型选 imago。\n",
        exe.display(),
        all.len(),
        all.join(" ")
    ))
}

/// 撤销登记：删掉 [`register`] 写下的全部内容（没登记过也不算错）。
pub fn unregister() -> Result<String, String> {
    apply(&unregister_plan(&Layout::real())).map_err(|e| format!("无法清理注册表：{e}"))?;
    notify_shell();
    Ok("已撤销 imago 的默认程序登记。\n\
        如果你曾在“默认应用”里把某些类型设成了 imago，那些类型现在会回到“请选择应用”，\
        到设置里重新选一个即可。\n"
        .into())
}

/// 打开系统设置里 imago 的“默认应用”页（Windows 11 直接定位到 imago，Windows 10 打开总页面）。
pub fn open_settings() -> Result<(), String> {
    let verb = wide("open");
    let uri = wide(&format!(
        "ms-settings:defaultapps?registeredAppUser={APP_NAME}"
    ));
    // SAFETY: 字符串都以 0 结尾且在调用期间有效；其余参数为空。
    let handle = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            uri.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute 的约定：返回值大于 32 才是成功
    if handle as isize > 32 {
        Ok(())
    } else {
        Err("没能自动打开设置页，请手动打开“设置 → 应用 → 默认应用”".into())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use windows_sys::Win32::System::Registry::{
        RegGetValueW, RegOpenKeyExW, KEY_READ, RRF_RT_ANY, RRF_RT_REG_SZ,
    };

    use super::*;

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Program Files\imago\imago.exe")
    }

    fn real_plan() -> Vec<Op> {
        register_plan(&Layout::real(), &exe(), &enabled_families())
    }

    fn text_at<'a>(plan: &'a [Op], key: &str, name: Option<&str>) -> Option<&'a str> {
        plan.iter().find_map(|op| match op {
            Op::Text {
                key: k,
                name: n,
                text,
            } if k == key && n.as_deref() == name => Some(text.as_str()),
            _ => None,
        })
    }

    fn has_marker(plan: &[Op], key: &str, name: &str) -> bool {
        plan.iter()
            .any(|op| matches!(op, Op::Marker { key: k, name: n } if k == key && n == name))
    }

    #[test]
    fn the_command_quotes_both_the_program_and_the_argument() {
        let plan = real_plan();
        let command = r#""C:\Program Files\imago\imago.exe" "%1""#;
        assert_eq!(
            text_at(
                &plan,
                r"Software\Classes\imago.png\shell\open\command",
                None
            ),
            Some(command)
        );
        assert_eq!(
            text_at(
                &plan,
                r"Software\Classes\Applications\imago.exe\shell\open\command",
                None
            ),
            Some(command)
        );
        assert_eq!(
            text_at(&plan, r"Software\Classes\imago.jpeg\DefaultIcon", None),
            Some(r#""C:\Program Files\imago\imago.exe",0"#)
        );
    }

    #[test]
    fn every_extension_is_offered_under_its_own_class() {
        let plan = real_plan();
        let caps = r"Software\imago\Capabilities\FileAssociations";
        let supported = r"Software\Classes\Applications\imago.exe\SupportedTypes";
        for (family, exts) in enabled_families() {
            let id = format!("imago.{}", family.id);
            assert_eq!(
                text_at(&plan, &format!(r"Software\Classes\{id}"), None),
                Some(family.label)
            );
            for ext in exts {
                let key = format!(r"Software\Classes\.{ext}\OpenWithProgids");
                assert!(
                    has_marker(&plan, &key, &id),
                    ".{ext} 的“打开方式”里要有 {id}"
                );
                assert_eq!(
                    text_at(&plan, caps, Some(&format!(".{ext}"))),
                    Some(id.as_str())
                );
                assert_eq!(
                    text_at(&plan, supported, Some(&format!(".{ext}"))),
                    Some("")
                );
            }
        }
        // 抽几个具体的看看
        assert!(has_marker(
            &plan,
            r"Software\Classes\.png\OpenWithProgids",
            "imago.png"
        ));
        assert!(has_marker(
            &plan,
            r"Software\Classes\.jfif\OpenWithProgids",
            "imago.jpeg"
        ));
        assert_eq!(text_at(&plan, caps, Some(".tif")), Some("imago.tiff"));
    }

    #[test]
    fn the_settings_entry_points_at_the_capabilities_key() {
        let plan = real_plan();
        assert_eq!(
            text_at(&plan, r"Software\RegisteredApplications", Some("imago")),
            Some(r"Software\imago\Capabilities")
        );
        let caps = r"Software\imago\Capabilities";
        assert_eq!(text_at(&plan, caps, Some("ApplicationName")), Some("imago"));
        assert_eq!(
            text_at(&plan, caps, Some("ApplicationDescription")),
            Some(DESCRIPTION)
        );
        assert!(text_at(&plan, caps, Some("ApplicationIcon")).is_some_and(|i| i.ends_with(",0")));
    }

    /// 撤销要覆盖登记写下的每一处：要么整棵树删掉，要么把那个值删掉。
    #[test]
    fn unregistering_covers_everything_registering_writes() {
        let layout = Layout::real();
        let undo = unregister_plan(&layout);
        let removed = |key: &str, name: Option<&str>| {
            undo.iter().any(|op| match op {
                Op::DeleteTree { key: tree } => {
                    key == tree || key.starts_with(&format!(r"{tree}\"))
                }
                Op::DeleteValue { key: k, name: n } => key == k && name == Some(n.as_str()),
                Op::Text { .. } | Op::Marker { .. } => false,
            })
        };
        for op in real_plan() {
            match op {
                Op::Text { key, name, .. } => {
                    assert!(removed(&key, name.as_deref()), "撤销时漏了 {key} {name:?}");
                }
                Op::Marker { key, name } => {
                    assert!(removed(&key, Some(&name)), "撤销时漏了 {key} {name}");
                }
                Op::DeleteValue { .. } | Op::DeleteTree { .. } => {}
            }
        }
    }

    // ---------- 真的写注册表：关在一棵私有的子树里，不碰真实的文件关联 ----------

    /// 私有子树；离开作用域时整棵删掉。
    struct Sandbox(String);

    impl Sandbox {
        fn new(tag: &str) -> Self {
            Self(format!(r"Software\imago-test-{}-{tag}", std::process::id()))
        }

        fn layout(&self) -> Layout {
            Layout {
                software: self.0.clone(),
            }
        }

        fn path(&self, rest: &str) -> String {
            format!(r"{}\{rest}", self.0)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = delete_tree(&self.0);
        }
    }

    fn key_exists(key: &str) -> bool {
        let key = wide(key);
        let mut hkey: HKEY = null_mut();
        // SAFETY: 路径以 0 结尾；句柄成功才关。
        unsafe {
            let code = RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut hkey);
            if code == ERROR_SUCCESS {
                RegCloseKey(hkey);
            }
            code == ERROR_SUCCESS
        }
    }

    fn value_exists(key: &str, name: &str) -> bool {
        let (key, name) = (wide(key), wide(name));
        // SAFETY: 字符串以 0 结尾；不取数据，只问有没有。
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_ANY,
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        code == ERROR_SUCCESS
    }

    /// 读字符串值（`name` 为 `None` 读键的默认值）。
    fn read_text(key: &str, name: Option<&str>) -> Option<String> {
        let (key, name) = (wide(key), name.map(wide));
        let mut buf = vec![0u16; 1024];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: 缓冲区长度与 `bytes` 一致；字符串以 0 结尾。
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name_ptr(&name),
                RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if code != ERROR_SUCCESS {
            return None;
        }
        let units = (bytes as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..units]))
    }

    #[test]
    fn registering_writes_what_windows_looks_for() {
        let sandbox = Sandbox::new("write");
        let layout = sandbox.layout();
        apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap();

        let command = r#""C:\Program Files\imago\imago.exe" "%1""#;
        let class = sandbox.path(r"Classes\imago.png");
        assert_eq!(read_text(&class, None).as_deref(), Some("PNG 图像"));
        assert_eq!(
            read_text(&format!(r"{class}\shell\open\command"), None).as_deref(),
            Some(command)
        );
        let app = sandbox.path(r"Classes\Applications\imago.exe");
        assert_eq!(
            read_text(&app, Some("FriendlyAppName")).as_deref(),
            Some("imago")
        );
        // 值是空串也要读得出来（`SupportedTypes`），没有数据的标记值要“存在”
        assert_eq!(
            read_text(&format!(r"{app}\SupportedTypes"), Some(".png")).as_deref(),
            Some("")
        );
        assert!(value_exists(
            &sandbox.path(r"Classes\.png\OpenWithProgids"),
            "imago.png"
        ));
        // 设置里的条目指向 Capabilities，而 Capabilities 里写着文件关联
        let caps = sandbox.path(r"imago\Capabilities");
        assert_eq!(
            read_text(&sandbox.path("RegisteredApplications"), Some("imago")).as_deref(),
            Some(caps.as_str())
        );
        assert_eq!(
            read_text(&format!(r"{caps}\FileAssociations"), Some(".webp")).as_deref(),
            Some("imago.webp")
        );
        assert_eq!(
            read_text(&caps, Some("ApplicationName")).as_deref(),
            Some("imago")
        );
    }

    #[test]
    fn registering_twice_changes_nothing() {
        let sandbox = Sandbox::new("twice");
        let layout = sandbox.layout();
        let plan = register_plan(&layout, &exe(), &enabled_families());
        apply(&plan).unwrap();
        apply(&plan).unwrap();
        let class = sandbox.path(r"Classes\imago.jpeg");
        assert_eq!(read_text(&class, None).as_deref(), Some("JPEG 图像"));
    }

    #[test]
    fn unregistering_leaves_nothing_of_ours_behind() {
        let sandbox = Sandbox::new("undo");
        let layout = sandbox.layout();
        apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap();
        apply(&unregister_plan(&layout)).unwrap();

        assert!(!key_exists(&sandbox.path(r"Classes\imago.png")));
        assert!(!key_exists(
            &sandbox.path(r"Classes\Applications\imago.exe")
        ));
        assert!(!key_exists(&sandbox.path("imago")));
        assert!(!value_exists(
            &sandbox.path("RegisteredApplications"),
            "imago"
        ));
        assert!(!value_exists(
            &sandbox.path(r"Classes\.png\OpenWithProgids"),
            "imago.png"
        ));
    }

    #[test]
    fn unregistering_when_nothing_is_registered_is_not_an_error() {
        let sandbox = Sandbox::new("empty");
        apply(&unregister_plan(&sandbox.layout())).unwrap();
    }

    #[test]
    fn other_programs_entries_survive_unregistering() {
        let sandbox = Sandbox::new("others");
        let layout = sandbox.layout();
        // 同一个扩展名的 OpenWithProgids 里还有别家程序
        let key = sandbox.path(r"Classes\.png\OpenWithProgids");
        set_value(&key, Some("Other.Viewer"), Data::None).unwrap();
        apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap();
        apply(&unregister_plan(&layout)).unwrap();
        assert!(value_exists(&key, "Other.Viewer"));
        assert!(!value_exists(&key, "imago.png"));
    }
}
