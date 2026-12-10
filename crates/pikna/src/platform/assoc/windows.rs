//! Windows：写当前用户的注册表（`HKEY_CURRENT_USER`），不需要管理员权限，也不动系统文件。
//!
//! 登记三样东西：
//! 1. 每个类别的 ProgID `pikna.<类别>`（显示名、图标、“打开”命令），以及每个扩展名下的
//!    `OpenWithProgids`——于是右键“打开方式”里有 pikna，“默认应用”里选这个扩展名时也有；
//! 2. `Applications\pikna.exe`——给“打开方式 → 选择其他应用”用；
//! 3. `Software\pikna\Capabilities` 加 `RegisteredApplications`——设置“默认应用”列表里的 pikna 条目。
//!    Windows 11 上那一页把 `Capabilities` 里的每个扩展名列成一行让用户逐个点，所以这里只放真该由 pikna 来当默认的类型，
//!    不放 [`OPEN_WITH_ONLY`] 里那些（PDF、设计软件的工程文件……）；它们在“打开方式”里照常有。
//!
//! Windows 10 / 11 不允许程序自己把自己设成默认（用户的选择带校验哈希，被别人改了会被重置），
//! 所以最后一步必须由用户在“设置 → 应用 → 默认应用”里点一下；登记之后用 [`open_settings`] 把那一页打开，
//! 并按系统版本说明怎么点最省事（Windows 10 有“照片查看器”一选就换一批，Windows 11 只能逐个类型来，见 [`last_step_hint`]）。
//!
//! 先算出要做的全部操作（[`register_plan`]、[`unregister_plan`]，纯函数，好测试），再逐条执行（[`apply`]）。

use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
    UI::{
        Shell::{SHChangeNotify, ShellExecuteW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

use super::claim;
use super::regkit::{delete_tree, delete_value, read_text, set_value, value_exists, Data};
use super::{enabled_families, Family, FAMILIES, OPEN_WITH_ONLY};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::platform::wide;

/// 在“默认应用”里登记的名字，同时是 `Software\<名字>` 与 `RegisteredApplications` 里的值名。
pub(super) const APP_NAME: &str = "pikna";
const DESCRIPTION: Msg = n_("小巧、快速的看图软件");

/// 注册表树的位置（相对 `HKEY_CURRENT_USER`）。
/// 正式用 `Software`；测试换成一棵私有的子树，免得动到真实的文件关联。
pub(super) struct Layout {
    software: String,
}

impl Layout {
    pub(super) fn real() -> Self {
        Self::under("Software")
    }

    /// 以 `software` 为根的一棵树（测试用私有的子树）。
    pub(super) fn under(software: &str) -> Self {
        Self {
            software: software.into(),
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

    /// 系统记着用户给这个扩展名选了哪个程序的键（带哈希，见 [`super::userchoice`]）。`ext` 不带点。
    pub(super) fn user_choice(&self, ext: &str) -> String {
        format!(
            r"{}\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.{ext}\UserChoice",
            self.software
        )
    }

    /// 系统记着“已经为这个类型提示过用户”的地方；值名 `<ProgID>_.<扩展名>`，值是 0。
    pub(super) fn toasts(&self) -> String {
        format!(
            r"{}\Microsoft\Windows\CurrentVersion\ApplicationAssociationToasts",
            self.software
        )
    }

    /// pikna 把“设成默认之前是哪个程序”记在这里（值名 `.扩展名`，值是 ProgID，空串表示原来没有选过）。
    pub(super) fn backup(&self) -> String {
        format!(r"{}\{APP_NAME}\DefaultBackup", self.software)
    }
}

pub(super) fn prog_id(family: &Family) -> String {
    format!("pikna.{}", family.id)
}

/// 这一类在设置“默认应用”里列给用户选吗？不列的只放进“打开方式”（见 [`OPEN_WITH_ONLY`]）。
fn offered_as_default(family: &Family) -> bool {
    !OPEN_WITH_ONLY.contains(&family.id)
}

/// 注册表里的一步操作。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Op {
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
pub(super) fn register_plan(
    layout: &Layout,
    exe: &Path,
    families: &[(&Family, Vec<&str>)],
) -> Vec<Op> {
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
        text(&caps, Some("ApplicationDescription"), DESCRIPTION.tr()),
        text(&caps, Some("ApplicationIcon"), &icon),
        text(&layout.registered_apps(), Some(APP_NAME), &caps),
        // 先清掉上一次登记留下的类型：这一次要列哪些以现在的构建与名单为准，旧的不该赖着
        Op::DeleteTree {
            key: format!(r"{caps}\FileAssociations"),
        },
    ];
    for (family, exts) in families {
        let id = prog_id(family);
        let class = format!(r"{classes}\{id}");
        ops.push(text(&class, None, family.label.tr()));
        ops.push(text(&format!(r"{class}\DefaultIcon"), None, &icon));
        ops.push(text(
            &format!(r"{class}\shell\open\command"),
            None,
            &command,
        ));
        for ext in exts {
            let dotted = format!(".{ext}");
            ops.push(marker(&format!(r"{classes}\{dotted}\OpenWithProgids"), &id));
            if offered_as_default(family) {
                ops.push(text(
                    &format!(r"{caps}\FileAssociations"),
                    Some(&dotted),
                    &id,
                ));
            }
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

/// 逐条执行；遇到第一个失败就停下，说明是哪个键、系统怎么说。
pub(super) fn apply(ops: &[Op]) -> Result<(), String> {
    for op in ops {
        let (key, result) = match op {
            Op::Text { key, name, text } => {
                (key, set_value(key, name.as_deref(), Data::Text(text)))
            }
            Op::Marker { key, name } => (key, set_value(key, Some(name), Data::None)),
            Op::DeleteValue { key, name } => (key, delete_value(key, name)),
            Op::DeleteTree { key } => (key, delete_tree(key)),
        };
        result.map_err(|code| {
            tr_fmt!(
                "{key}：{error}",
                key = key,
                error = io::Error::from_raw_os_error(code as i32)
            )
        })?;
    }
    Ok(())
}

/// 告诉资源管理器“文件关联变了”，让它重新读，不必注销或重启。
pub(super) fn notify_shell() {
    // SAFETY: 只发一个全局通知，不带任何指针。
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
}

/// Windows 11 的内部版本号从这里起：设置里“默认应用”页的做法与 Windows 10 不同。
const WINDOWS_11_BUILD: u32 = 22_000;

/// 系统的内部版本号（`CurrentBuildNumber`）；读不到就是 `None`。
fn windows_build() -> Option<u32> {
    let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let name = wide("CurrentBuildNumber");
    let mut buf = [0u16; 16];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: 缓冲区长度与 `bytes` 一致；字符串以 0 结尾且在调用期间有效。
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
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
    String::from_utf16_lossy(&buf[..units]).trim().parse().ok()
}

/// 是不是 Windows 11；读不到版本号就按 Windows 10 的说法讲（两种说法都不会把人带错路）。
fn is_windows_11(build: Option<u32>) -> bool {
    build.is_some_and(|b| b >= WINDOWS_11_BUILD)
}

/// 登记完、设置页打开之后，信息条上那一句：最后一步怎么点最省事。
fn hint_for(build: Option<u32>) -> &'static str {
    if is_windows_11(build) {
        tr("已登记。设置页里把 .jpg、.png 等格式逐个点一下，选成 pikna")
    } else {
        tr("已登记。设置页里点“照片查看器”选 pikna，常见格式大多一次就换好")
    }
}

/// 同一件事给命令行看的完整说法，包括为什么不能一键全设。
fn steps_for(build: Option<u32>) -> &'static str {
    if is_windows_11(build) {
        tr("请在“设置 → 应用 → 默认应用 → pikna”里，点某种类型（如 .jpg）那一行，在列表里选 pikna 并确认；\
         常用的几种做完就行，其余的用到时右键“打开方式”也能选。\
         Windows 11 没有“全部设为默认”的按钮（只有浏览器有），只能逐个来。\n")
    } else {
        tr(
            "请在“设置 → 应用 → 默认应用”里点“照片查看器”，在列表里选 pikna：\
         JPG、PNG、BMP、GIF、TIFF 等常见格式大多一次就换好；\
         没换到的，再点同一页最下面的“按文件类型选择默认应用”逐个选。\n",
        )
    }
}

/// 最后一步怎么点，压成信息条上的一句话（按这台机器的系统版本说）。
pub fn last_step_hint() -> Option<String> {
    Some(hint_for(windows_build()).into())
}

/// 登记完给用户看的说明：第一行是一句话的结果，后面是细节，最后是还要用户自己点的那一步。
fn report(exe: &Path, families: &[(&Family, Vec<&str>)], build: Option<u32>) -> String {
    let names = |offered: bool| -> Vec<&str> {
        families
            .iter()
            .filter(|(family, _)| offered_as_default(family) == offered)
            .flat_map(|(_, exts)| exts.iter().copied())
            .collect()
    };
    let (offered, open_only) = (names(true), names(false));
    let mut text = tr_fmt!(
        "已把 pikna 登记为可选的默认看图软件（只改了当前用户的注册表，没有动系统文件）。\n\
         程序：{exe}\n\
         “默认应用”里可选的类型：{count} 种（{list}）\n",
        exe = exe.display(),
        count = offered.len(),
        list = offered.join(" ")
    );
    if !open_only.is_empty() {
        text.push_str(&tr_fmt!(
            "只放进右键“打开方式”的类型：{count} 种（{list}），它们另有自己的默认程序，不去抢\n",
            count = open_only.len(),
            list = open_only.join(" ")
        ));
    }
    text.push_str(tr(
        "还差最后一步：Windows 不允许程序替你决定默认程序，要你自己点一下。\n",
    ));
    text.push_str(steps_for(build));
    text
}

/// 把 pikna 登记为可选的默认看图软件，返回给用户看的说明。
pub fn register(exe: &Path) -> Result<String, String> {
    let families = enabled_families();
    apply(&register_plan(&Layout::real(), exe, &families))
        .map_err(|e| tr_fmt!("无法写入注册表：{e}", e = e))?;
    notify_shell();
    Ok(report(exe, &families, windows_build()))
}

/// 撤销登记：删掉 [`register`] 写下的全部内容（没登记过也不算错）。
/// 用 `set-default` 设过的默认程序先换回原来的：登记一删，备份也跟着没了。
pub fn unregister() -> Result<String, String> {
    let restored = claim::restore();
    apply(&unregister_plan(&Layout::real())).map_err(|e| tr_fmt!("无法清理注册表：{e}", e = e))?;
    notify_shell();
    let mut text = String::from(tr("已撤销 pikna 的默认程序登记。\n"));
    match restored {
        Ok(done) if !done.is_empty() => text.push_str(&done.report()),
        Ok(_) => {}
        Err(why) => text.push_str(&tr_fmt!("换回原来的默认程序时出错：{why}\n", why = why)),
    }
    text.push_str(tr(
        "如果你曾在“默认应用”里自己把某些类型设成了 pikna，那些类型现在会回到“请选择应用”，\
         到设置里重新选一个即可。\n",
    ));
    Ok(text)
}

/// 登记文字里随界面语言写的几项重写一遍：程序描述与各类型的显示名。其余各项（图标、打开命令、
/// 关联清单）与语言无关，不生成——用户对默认程序的选择是系统记的，本来就不在登记的写法里，碰不到。
fn retranslate_plan(layout: &Layout, families: &[(&Family, Vec<&str>)]) -> Vec<Op> {
    let mut ops = vec![text(
        &layout.capabilities(),
        Some("ApplicationDescription"),
        DESCRIPTION.tr(),
    )];
    for (family, _) in families {
        ops.push(text(
            &format!(r"{}\{}", layout.classes(), prog_id(family)),
            None,
            family.label.tr(),
        ));
    }
    ops
}

/// 按 `layout` 指的树重写登记文字（测试换成私有的子树）。
fn retranslate_in(layout: &Layout) {
    // 没登记过就不动：重写会把键建出来，那就成了半份登记
    if !value_exists(&layout.registered_apps(), APP_NAME) {
        return;
    }
    // 登记文字已经是现在的语言也不动：多数时候检查到这就结束了，免得每次重读配置都写一遍
    if read_text(&layout.capabilities(), Some("ApplicationDescription")).as_deref()
        == Some(DESCRIPTION.tr())
    {
        return;
    }
    if apply(&retranslate_plan(layout, &enabled_families())).is_ok() {
        notify_shell();
    }
}

/// 界面语言变了，或者登记文字与现在的语言对不上（例如在 pikna 没开的时候改了配置文件）：
/// 已经登记过就把随语言的那几项登记文字重写成现在的语言，资源管理器的“类型”一栏与设置里的
/// 程序描述跟着变。写不进注册表就拉倒：文字旧一点不妨碍用，下次改语言还会再试。
pub fn retranslate() {
    retranslate_in(&Layout::real());
}

/// 打开系统设置里 pikna 的“默认应用”页（Windows 11 直接定位到 pikna，Windows 10 打开总页面）。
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
        Err(tr("没能自动打开设置页，请手动打开“设置 → 应用 → 默认应用”").into())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::regkit::{key_exists, last_write, read_text, value_exists};
    use super::super::sandbox::Sandbox;
    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Program Files\pikna\pikna.exe")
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
        let command = r#""C:\Program Files\pikna\pikna.exe" "%1""#;
        assert_eq!(
            text_at(
                &plan,
                r"Software\Classes\pikna.png\shell\open\command",
                None
            ),
            Some(command)
        );
        assert_eq!(
            text_at(
                &plan,
                r"Software\Classes\Applications\pikna.exe\shell\open\command",
                None
            ),
            Some(command)
        );
        assert_eq!(
            text_at(&plan, r"Software\Classes\pikna.jpeg\DefaultIcon", None),
            Some(r#""C:\Program Files\pikna\pikna.exe",0"#)
        );
    }

    #[test]
    fn every_extension_is_offered_under_its_own_class() {
        let plan = real_plan();
        let caps = r"Software\pikna\Capabilities\FileAssociations";
        let supported = r"Software\Classes\Applications\pikna.exe\SupportedTypes";
        for (family, exts) in enabled_families() {
            let id = format!("pikna.{}", family.id);
            assert_eq!(
                text_at(&plan, &format!(r"Software\Classes\{id}"), None),
                Some(family.label.tr())
            );
            for ext in exts {
                let key = format!(r"Software\Classes\.{ext}\OpenWithProgids");
                assert!(
                    has_marker(&plan, &key, &id),
                    ".{ext} 的“打开方式”里要有 {id}"
                );
                // “默认应用”里列不列由名单定：只放进“打开方式”的类别不进 Capabilities
                let listed = text_at(&plan, caps, Some(&format!(".{ext}")));
                if offered_as_default(family) {
                    assert_eq!(listed, Some(id.as_str()), ".{ext} 要列在“默认应用”里");
                } else {
                    assert_eq!(listed, None, ".{ext} 只该在“打开方式”里");
                }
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
            "pikna.png"
        ));
        assert!(has_marker(
            &plan,
            r"Software\Classes\.jfif\OpenWithProgids",
            "pikna.jpeg"
        ));
        assert_eq!(text_at(&plan, caps, Some(".tif")), Some("pikna.tiff"));
    }

    #[test]
    fn the_settings_entry_points_at_the_capabilities_key() {
        let plan = real_plan();
        assert_eq!(
            text_at(&plan, r"Software\RegisteredApplications", Some("pikna")),
            Some(r"Software\pikna\Capabilities")
        );
        let caps = r"Software\pikna\Capabilities";
        assert_eq!(text_at(&plan, caps, Some("ApplicationName")), Some("pikna"));
        assert_eq!(
            text_at(&plan, caps, Some("ApplicationDescription")),
            Some(DESCRIPTION.tr())
        );
        assert!(text_at(&plan, caps, Some("ApplicationIcon")).is_some_and(|i| i.ends_with(",0")));
    }

    /// 不看这个构建开了哪些特性：把所有类别都当成打得开的。
    fn every_family() -> Vec<(&'static Family, Vec<&'static str>)> {
        FAMILIES.iter().map(|f| (f, f.exts.to_vec())).collect()
    }

    #[test]
    fn open_with_only_types_stay_out_of_the_default_apps_list() {
        let plan = register_plan(&Layout::real(), &exe(), &every_family());
        let caps = r"Software\pikna\Capabilities\FileAssociations";
        let supported = r"Software\Classes\Applications\pikna.exe\SupportedTypes";
        // PDF、设计软件的文件、动画光标：“打开方式”里有，设置的“默认应用”里没有
        for ext in ["pdf", "ai", "eps", "xcf", "kra", "ani"] {
            let id = format!("pikna.{ext}");
            let key = format!(r"Software\Classes\.{ext}\OpenWithProgids");
            assert!(has_marker(&plan, &key, &id), ".{ext} 的“打开方式”里要有");
            assert_eq!(
                text_at(&plan, supported, Some(&format!(".{ext}"))),
                Some("")
            );
            assert_eq!(
                text_at(&plan, caps, Some(&format!(".{ext}"))),
                None,
                ".{ext}"
            );
        }
        // 常见的图片、设计师也常看的格式：都在“默认应用”里
        for (ext, id) in [
            ("png", "pikna.png"),
            ("jpg", "pikna.jpeg"),
            ("webp", "pikna.webp"),
            ("gif", "pikna.gif"),
            ("tif", "pikna.tiff"),
            ("heic", "pikna.heif"),
            ("svg", "pikna.svg"),
            ("psd", "pikna.psd"),
        ] {
            assert_eq!(text_at(&plan, caps, Some(&format!(".{ext}"))), Some(id));
        }
    }

    #[test]
    fn registering_again_first_forgets_the_types_an_older_registration_listed() {
        let plan = real_plan();
        let list = r"Software\pikna\Capabilities\FileAssociations";
        let clear = Op::DeleteTree { key: list.into() };
        let cleared = plan.iter().position(|op| *op == clear);
        let listed = plan
            .iter()
            .position(|op| matches!(op, Op::Text { key, .. } if key == list));
        assert!(cleared.is_some() && listed.is_some());
        assert!(cleared < listed, "先清旧的，再写新的");
    }

    #[test]
    fn the_last_step_is_explained_for_the_systems_version() {
        // Windows 10（也包括读不到版本的情形）：有“照片查看器”这个类别，选一次就换一批
        for build in [Some(19045), Some(21999), None] {
            assert!(!is_windows_11(build), "{build:?}");
            assert!(hint_for(build).contains("照片查看器"), "{build:?}");
            assert!(steps_for(build).contains("照片查看器"), "{build:?}");
        }
        // Windows 11：只能逐个类型来，也直说为什么
        for build in [Some(22000), Some(26100)] {
            assert!(is_windows_11(build), "{build:?}");
            assert!(!hint_for(build).contains("照片查看器"), "{build:?}");
            assert!(hint_for(build).contains("逐个"), "{build:?}");
            assert!(
                steps_for(build).contains("没有“全部设为默认”的按钮"),
                "{build:?}"
            );
        }
        // 信息条上只放得下一行；说明里的每一句都要有句号收尾，命令行里才不会黏在一起
        assert!(!hint_for(Some(19045)).contains('\n'));
        assert!(steps_for(Some(19045)).ends_with("。\n"));
        assert!(steps_for(Some(26100)).ends_with("。\n"));
    }

    #[test]
    fn in_english_the_last_step_is_explained_for_the_systems_version() {
        with_lang(Lang::En, || {
            for build in [Some(19045), None] {
                assert!(hint_for(build).contains("“Photo Viewer”"), "{build:?}");
                assert!(steps_for(build).contains("“Photo Viewer”"), "{build:?}");
            }
            for build in [Some(22000), Some(26100)] {
                assert!(!hint_for(build).contains("Photo Viewer"), "{build:?}");
                assert!(hint_for(build).contains("click each of .jpg"), "{build:?}");
                assert!(
                    steps_for(build).contains("no “Set all as default” button"),
                    "{build:?}"
                );
            }
            assert!(!hint_for(Some(19045)).contains('\n'));
            for build in [Some(19045), Some(26100)] {
                assert!(steps_for(build).ends_with(".\n"), "{build:?}");
                for text in [hint_for(build), steps_for(build)] {
                    assert!(!has_cjk(text), "{text}");
                }
            }
        });
    }

    #[test]
    fn the_registered_names_follow_the_language_at_registration_time() {
        let caps = r"Software\pikna\Capabilities";
        let png = r"Software\Classes\pikna.png";
        let zh = real_plan();
        assert_eq!(text_at(&zh, png, None), Some("PNG 图像"));
        assert_eq!(
            text_at(&zh, caps, Some("ApplicationDescription")),
            Some("小巧、快速的看图软件")
        );
        with_lang(Lang::En, || {
            let en = real_plan();
            assert_eq!(text_at(&en, png, None), Some("PNG image"));
            assert_eq!(
                text_at(&en, caps, Some("ApplicationDescription")),
                Some("A tiny, fast image viewer")
            );
            // 程序名不翻译
            assert_eq!(text_at(&en, caps, Some("ApplicationName")), Some("pikna"));
        });
    }

    #[test]
    fn the_system_version_can_be_read_here() {
        // 能跑 Rust 程序的 Windows 都不早于 Windows 10 的 10240
        assert!(windows_build().is_some_and(|build| build >= 10_240));
    }

    #[test]
    fn the_report_counts_what_was_registered_and_says_what_is_left_to_do() {
        let families = every_family();
        let count = |offered: bool| -> usize {
            families
                .iter()
                .filter(|(family, _)| offered_as_default(family) == offered)
                .map(|(_, exts)| exts.len())
                .sum()
        };
        let text = report(&exe(), &families, Some(19045));
        assert!(text.starts_with("已把 pikna 登记为可选的默认看图软件"));
        assert!(text.contains(r"C:\Program Files\pikna\pikna.exe"));
        assert!(text.contains(&format!("可选的类型：{} 种", count(true))));
        assert!(text.contains(&format!("“打开方式”的类型：{} 种", count(false))));
        assert!(text.contains("还差最后一步"));
        assert!(text.contains("照片查看器"));
        // 一个“只放进打开方式”的类别都没有时，不提这一行
        let photos: Vec<_> = families
            .into_iter()
            .filter(|(family, _)| offered_as_default(family))
            .collect();
        assert!(!report(&exe(), &photos, Some(26100)).contains("“打开方式”的类型"));
    }

    #[test]
    fn the_report_reads_in_english_too() {
        with_lang(Lang::En, || {
            let families = every_family();
            let text = report(&exe(), &families, Some(19045));
            assert!(
                text.starts_with("pikna has been registered as a selectable default image viewer"),
                "{text}"
            );
            assert!(text.contains(r"C:\Program Files\pikna\pikna.exe"), "{text}");
            assert!(
                text.contains("Types selectable in “Default apps”: "),
                "{text}"
            );
            assert!(
                text.contains("Types only added to the right-click “Open with”: "),
                "{text}"
            );
            assert!(text.contains("One last step"), "{text}");
            assert!(text.contains("“Photo Viewer”"), "{text}");
            assert!(!has_cjk(&text), "{text}");
        });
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

    #[test]
    fn registering_writes_what_windows_looks_for() {
        let sandbox = Sandbox::new("write");
        let layout = sandbox.layout();
        apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap();

        let command = r#""C:\Program Files\pikna\pikna.exe" "%1""#;
        let class = sandbox.path(r"Classes\pikna.png");
        assert_eq!(read_text(&class, None).as_deref(), Some("PNG 图像"));
        assert_eq!(
            read_text(&format!(r"{class}\shell\open\command"), None).as_deref(),
            Some(command)
        );
        let app = sandbox.path(r"Classes\Applications\pikna.exe");
        assert_eq!(
            read_text(&app, Some("FriendlyAppName")).as_deref(),
            Some("pikna")
        );
        // 值是空串也要读得出来（`SupportedTypes`），没有数据的标记值要“存在”
        assert_eq!(
            read_text(&format!(r"{app}\SupportedTypes"), Some(".png")).as_deref(),
            Some("")
        );
        assert!(value_exists(
            &sandbox.path(r"Classes\.png\OpenWithProgids"),
            "pikna.png"
        ));
        // 设置里的条目指向 Capabilities，而 Capabilities 里写着文件关联
        let caps = sandbox.path(r"pikna\Capabilities");
        assert_eq!(
            read_text(&sandbox.path("RegisteredApplications"), Some("pikna")).as_deref(),
            Some(caps.as_str())
        );
        assert_eq!(
            read_text(&format!(r"{caps}\FileAssociations"), Some(".webp")).as_deref(),
            Some("pikna.webp")
        );
        assert_eq!(
            read_text(&caps, Some("ApplicationName")).as_deref(),
            Some("pikna")
        );
    }

    #[test]
    fn registering_twice_changes_nothing() {
        let sandbox = Sandbox::new("twice");
        let layout = sandbox.layout();
        let plan = register_plan(&layout, &exe(), &enabled_families());
        apply(&plan).unwrap();
        apply(&plan).unwrap();
        let class = sandbox.path(r"Classes\pikna.jpeg");
        assert_eq!(read_text(&class, None).as_deref(), Some("JPEG 图像"));
    }

    #[test]
    fn a_listing_left_by_an_older_registration_is_dropped() {
        let sandbox = Sandbox::new("stale");
        let layout = sandbox.layout();
        // 旧版本把 PDF 也列进了“默认应用”
        let list = sandbox.path(r"pikna\Capabilities\FileAssociations");
        set_value(&list, Some(".pdf"), Data::Text("pikna.pdf")).unwrap();
        apply(&register_plan(&layout, &exe(), &every_family())).unwrap();
        assert!(!value_exists(&list, ".pdf"), "旧的列表项应当被清掉");
        assert!(value_exists(&list, ".png"));
        // “打开方式”里的 PDF 仍然在
        assert!(value_exists(
            &sandbox.path(r"Classes\.pdf\OpenWithProgids"),
            "pikna.pdf"
        ));
    }

    #[test]
    fn unregistering_leaves_nothing_of_ours_behind() {
        let sandbox = Sandbox::new("undo");
        let layout = sandbox.layout();
        apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap();
        apply(&unregister_plan(&layout)).unwrap();

        assert!(!key_exists(&sandbox.path(r"Classes\pikna.png")));
        assert!(!key_exists(
            &sandbox.path(r"Classes\Applications\pikna.exe")
        ));
        assert!(!key_exists(&sandbox.path("pikna")));
        assert!(!value_exists(
            &sandbox.path("RegisteredApplications"),
            "pikna"
        ));
        assert!(!value_exists(
            &sandbox.path(r"Classes\.png\OpenWithProgids"),
            "pikna.png"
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
        assert!(!value_exists(&key, "pikna.png"));
    }

    /// 重写只含登记里随语言的那几项：与登记的计划对一遍，凡是重写的一项不漏、一项不多。
    #[test]
    fn retranslating_covers_exactly_the_localized_parts_of_registering() {
        let layout = Layout::real();
        let families = enabled_families();
        let rewrite = retranslate_plan(&layout, &families);
        let prefix = format!(r"{}\pikna.", layout.classes());
        let localized = |op: &&Op| match op {
            Op::Text { key, name, .. } => {
                key == &layout.capabilities() && name.as_deref() == Some("ApplicationDescription")
                    || name.is_none()
                        && key
                            .strip_prefix(prefix.as_str())
                            .is_some_and(|rest| !rest.contains('\\'))
            }
            _ => false,
        };
        let registered = real_plan();
        let expected: Vec<&Op> = registered.iter().filter(localized).collect();
        assert_eq!(rewrite.len(), expected.len());
        for op in &expected {
            assert!(rewrite.contains(*op), "重写时漏了 {op:?}");
        }
    }

    #[test]
    fn retranslating_rewrites_the_text_in_the_new_language() {
        let sandbox = Sandbox::new("retranslate");
        let layout = sandbox.layout();
        with_lang(Lang::Zh, || {
            apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap()
        });
        let class = sandbox.path(r"Classes\pikna.png");
        let caps = sandbox.path(r"pikna\Capabilities");
        assert_eq!(read_text(&class, None).as_deref(), Some("PNG 图像"));

        with_lang(Lang::En, || retranslate_in(&layout));
        assert_eq!(read_text(&class, None).as_deref(), Some("PNG image"));
        assert_eq!(
            read_text(&caps, Some("ApplicationDescription")).as_deref(),
            Some("A tiny, fast image viewer")
        );
        // 与语言无关的项原样留着
        assert_eq!(
            read_text(&format!(r"{class}\shell\open\command"), None).as_deref(),
            Some(r#""C:\Program Files\pikna\pikna.exe" "%1""#)
        );
        assert!(value_exists(
            &sandbox.path(r"Classes\.png\OpenWithProgids"),
            "pikna.png"
        ));

        // 换回来也一样
        with_lang(Lang::Zh, || retranslate_in(&layout));
        assert_eq!(read_text(&class, None).as_deref(), Some("PNG 图像"));
    }

    #[test]
    fn retranslating_without_registration_writes_nothing() {
        let sandbox = Sandbox::new("retranslate-empty");
        let layout = sandbox.layout();
        with_lang(Lang::En, || retranslate_in(&layout));
        assert!(!key_exists(&sandbox.path("pikna")));
        assert!(!key_exists(&sandbox.path(r"Classes\pikna.png")));
        assert!(!value_exists(
            &sandbox.path("RegisteredApplications"),
            "pikna"
        ));
    }

    #[test]
    fn retranslating_when_already_in_the_current_language_writes_nothing() {
        let sandbox = Sandbox::new("retranslate-same");
        let layout = sandbox.layout();
        with_lang(Lang::Zh, || {
            apply(&register_plan(&layout, &exe(), &enabled_families())).unwrap()
        });
        let caps = sandbox.path(r"pikna\Capabilities");
        let before = last_write(&caps).unwrap();
        with_lang(Lang::Zh, || retranslate_in(&layout));
        assert_eq!(last_write(&caps).unwrap(), before, "不该重写");
    }
}
