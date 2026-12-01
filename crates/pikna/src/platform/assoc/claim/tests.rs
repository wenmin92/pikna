//! 一键设为默认的测试：注册表真读真写，但只写私有的子树；“系统”是假的，
//! 它照真系统的规矩办事——只认校验值对得上的 `UserChoice`。真实的文件关联一概不动。

use std::path::PathBuf;

use super::super::choice;
use super::super::regkit::{key_exists, value_exists};
use super::super::sandbox::Sandbox;
use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";
const OTHER: &str = r"Applications\Other.exe";
const THIRD: &str = r"Applications\Third.exe";
const GONE: &str = r"Applications\Gone.exe";

/// 假的系统。
struct Fake {
    layout: Layout,
    /// 系统里还登记着的别家程序。
    known: Vec<&'static str>,
    refusal: Option<&'static str>,
    /// 对所有扩展名都装作没看见写进去的东西（模拟系统不认这种写法）。
    deaf: bool,
    /// 只对这几个扩展名装作没看见。
    deaf_to: Vec<&'static str>,
}

impl Fake {
    fn new(sandbox: &Sandbox) -> Self {
        Self {
            layout: sandbox.layout(),
            known: vec![OTHER, THIRD],
            refusal: None,
            deaf: false,
            deaf_to: Vec::new(),
        }
    }
}

impl System for Fake {
    fn refusal(&self, _sid: &str) -> Option<String> {
        self.refusal.map(str::to_owned)
    }

    fn sid(&self) -> Result<String, String> {
        Ok(SID.into())
    }

    fn effective_default(&self, ext: &str) -> Result<String, String> {
        let key = self.layout.user_choice(ext);
        let accepted = match (
            read_text(&key, Some("ProgId")),
            read_text(&key, Some("Hash")),
            last_write(&key),
        ) {
            (Some(prog), Some(hash), Ok(time))
                if !self.deaf
                    && !self.deaf_to.contains(&ext)
                    && userchoice::hash(&format!(".{ext}"), SID, &prog, time) == hash =>
            {
                Some(prog)
            }
            _ => None,
        };
        // 对不上就是系统自己的默认
        Ok(accepted.unwrap_or_else(|| format!("{ext}file")))
    }

    fn knows(&self, prog_id: &str) -> bool {
        prog_id.starts_with(OURS) || self.known.contains(&prog_id)
    }

    fn changed(&self) {}
}

fn exe() -> PathBuf {
    PathBuf::from(r"C:\Program Files\pikna\pikna.exe")
}

fn select(expr: &str) -> Selection {
    choice::parse(expr).unwrap_or_else(|e| panic!("{expr:?}：{e}"))
}

fn claim_in(layout: &Layout, sys: &Fake, expr: &str) -> Result<Claimed, String> {
    claim_with(layout, sys, &exe(), &enabled_families(), &select(expr))
}

fn progid(layout: &Layout, ext: &str) -> Option<String> {
    read_text(&layout.user_choice(ext), Some("ProgId"))
}

fn has(list: &[String], ext: &str) -> bool {
    list.iter().any(|e| e == ext)
}

#[test]
fn claiming_writes_a_choice_the_system_accepts() {
    let sandbox = Sandbox::new("claim-ok");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    write_choice(&layout, SID, "png", OTHER).unwrap();

    let claimed = claim_in(&layout, &sys, "png jpeg").unwrap();

    assert!(
        has(&claimed.set, "png") && has(&claimed.set, "jpg"),
        "{claimed:?}"
    );
    assert!(
        claimed.refused.is_empty() && claimed.stuck.is_empty(),
        "{claimed:?}"
    );
    assert_eq!(progid(&layout, "png").as_deref(), Some("pikna.png"));
    assert_eq!(sys.effective_default("png").unwrap(), "pikna.png");
    // 同一类别的几个扩展名共用一个 ProgID
    assert_eq!(sys.effective_default("jpg").unwrap(), "pikna.jpeg");
    assert_eq!(sys.effective_default("jpeg").unwrap(), "pikna.jpeg");
    // 没选的格式没被动过
    assert!(!key_exists(&layout.user_choice("gif")));
    // 登记也一并做了：系统要认得 pikna.png 才肯用
    assert!(value_exists(
        &sandbox.path(r"Classes\.png\OpenWithProgids"),
        "pikna.png"
    ));
}

#[test]
fn the_previous_default_is_recorded_before_it_is_replaced() {
    let sandbox = Sandbox::new("claim-backup");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    write_choice(&layout, SID, "png", OTHER).unwrap();

    claim_in(&layout, &sys, "png jpeg").unwrap();

    let backup = layout.backup();
    assert_eq!(read_text(&backup, Some(".png")).as_deref(), Some(OTHER));
    // 原来没有选过的，记成空串
    assert_eq!(read_text(&backup, Some(".jpg")).as_deref(), Some(""));
    assert_eq!(backed_up_with(&layout), value_names(&backup).unwrap().len());
    assert!(backed_up_with(&layout) >= 2);
}

#[test]
fn what_is_already_ours_is_left_alone_and_the_first_backup_survives() {
    let sandbox = Sandbox::new("claim-twice");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    write_choice(&layout, SID, "png", OTHER).unwrap();
    claim_in(&layout, &sys, "png").unwrap();
    let written = last_write(&layout.user_choice("png")).unwrap();

    let again = claim_in(&layout, &sys, "png").unwrap();

    // 同一类别的几个扩展名（png、apng）都已经是 pikna 的了
    assert!(
        has(&again.already, "png") && has(&again.already, "apng"),
        "{again:?}"
    );
    assert!(again.set.is_empty(), "{again:?}");
    // 没有重写：键的最后写入时间没变，备份仍是最初的程序而不是 pikna
    assert_eq!(last_write(&layout.user_choice("png")).unwrap(), written);
    assert_eq!(
        read_text(&layout.backup(), Some(".png")).as_deref(),
        Some(OTHER)
    );
}

#[test]
fn a_program_chosen_since_becomes_the_one_to_go_back_to() {
    let sandbox = Sandbox::new("claim-since");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    write_choice(&layout, SID, "png", OTHER).unwrap();
    claim_in(&layout, &sys, "png").unwrap();
    // 用户之后在系统设置里又换了一个，然后想再设成 pikna
    write_choice(&layout, SID, "png", THIRD).unwrap();

    claim_in(&layout, &sys, "png").unwrap();
    assert_eq!(
        read_text(&layout.backup(), Some(".png")).as_deref(),
        Some(THIRD)
    );

    let restored = restore_with(&layout, &sys).unwrap();
    assert!(has(&restored.back, "png"), "{restored:?}");
    assert_eq!(sys.effective_default("png").unwrap(), THIRD);
}

#[test]
fn restoring_puts_the_previous_choices_back_and_clears_the_record() {
    let sandbox = Sandbox::new("restore");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    write_choice(&layout, SID, "png", OTHER).unwrap();
    claim_in(&layout, &sys, "png jpeg").unwrap();

    let restored = restore_with(&layout, &sys).unwrap();

    assert!(
        has(&restored.back, "png") && has(&restored.back, "jpg"),
        "{restored:?}"
    );
    assert!(restored.changed.is_empty() && restored.gone.is_empty() && restored.failed.is_empty());
    // 原来是别家程序的，换回去并且系统认（校验值是对的）
    assert_eq!(sys.effective_default("png").unwrap(), OTHER);
    // 原来没选过的，回到系统自己的默认
    assert!(!key_exists(&layout.user_choice("jpg")));
    assert_eq!(sys.effective_default("jpg").unwrap(), "jpgfile");
    // 记录清掉了，提示用的记号也清了
    assert!(!key_exists(&layout.backup()));
    assert_eq!(backed_up_with(&layout), 0);
    assert!(!value_exists(&layout.toasts(), "pikna.png_.png"));
    // 再恢复一次什么也没有
    assert!(restore_with(&layout, &sys).unwrap().is_empty());
}

#[test]
fn a_choice_changed_since_is_not_touched_by_restoring() {
    let sandbox = Sandbox::new("restore-changed");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    write_choice(&layout, SID, "png", OTHER).unwrap();
    claim_in(&layout, &sys, "png jpeg").unwrap();
    // 用户后来自己把 png 换成了第三家
    write_choice(&layout, SID, "png", THIRD).unwrap();

    let restored = restore_with(&layout, &sys).unwrap();

    assert!(has(&restored.changed, "png"), "{restored:?}");
    assert!(has(&restored.back, "jpg"));
    assert_eq!(sys.effective_default("png").unwrap(), THIRD);
    assert!(!key_exists(&layout.backup()), "记录要清掉，不留旧账");
}

#[test]
fn a_previous_program_that_is_gone_is_not_brought_back() {
    let sandbox = Sandbox::new("restore-gone");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
    // 原来的程序在设成 pikna 时还在，恢复时已经卸载了
    write_choice(&layout, SID, "png", GONE).unwrap();
    claim_in(&layout, &sys, "png").unwrap();

    let restored = restore_with(&layout, &sys).unwrap();

    assert_eq!(
        restored.gone,
        vec![("png".to_owned(), GONE.to_owned())],
        "{restored:?}"
    );
    assert!(!key_exists(&layout.user_choice("png")), "留给系统去选");
    assert_eq!(sys.effective_default("png").unwrap(), "pngfile");
}

#[test]
fn a_system_that_ignores_the_write_gets_everything_rolled_back() {
    let sandbox = Sandbox::new("deaf");
    let layout = sandbox.layout();
    let mut sys = Fake::new(&sandbox);
    write_choice(&layout, SID, "png", OTHER).unwrap();
    sys.deaf = true;

    let err = claim_in(&layout, &sys, "png gif").unwrap_err();

    assert!(err.contains("系统没有采用"), "{err}");
    assert!(err.contains("已撤回"), "{err}");
    // png 回到原来的程序（用诚实的系统来验：校验值也得是对的）
    let honest = Fake::new(&sandbox);
    assert_eq!(honest.effective_default("png").unwrap(), OTHER);
    // gif 原来没选过：键也不该留下
    assert!(!key_exists(&layout.user_choice("gif")));
    // 备份与记号都不留
    assert!(!key_exists(&layout.backup()));
    assert!(!value_exists(&layout.toasts(), "pikna.png_.png"));
}

#[test]
fn a_refusal_for_one_extension_does_not_undo_the_rest() {
    let sandbox = Sandbox::new("partial");
    let layout = sandbox.layout();
    let mut sys = Fake::new(&sandbox);
    sys.deaf_to = vec!["gif"];

    let claimed = claim_in(&layout, &sys, "png gif").unwrap();

    assert!(has(&claimed.set, "png"), "{claimed:?}");
    assert_eq!(claimed.refused.len(), 1, "{claimed:?}");
    assert_eq!(claimed.refused[0].0, "gif");
    assert!(claimed.stuck.is_empty());
    assert_eq!(sys.effective_default("png").unwrap(), "pikna.png");
    assert!(!key_exists(&layout.user_choice("gif")), "没成的要撤回");
    assert!(value_exists(&layout.backup(), ".png"));
    assert!(!value_exists(&layout.backup(), ".gif"));
}

#[test]
fn a_system_on_the_new_scheme_is_refused_before_anything_is_written() {
    let sandbox = Sandbox::new("refused");
    let layout = sandbox.layout();
    let mut sys = Fake::new(&sandbox);
    sys.refusal = Some("新版校验");

    let err = claim_in(&layout, &sys, "png").unwrap_err();

    assert_eq!(err, "新版校验");
    assert!(!key_exists(&sandbox.path("pikna")), "连登记都不该做");
    assert!(!key_exists(&layout.user_choice("png")));
}

#[test]
fn nothing_this_build_can_open_is_an_error() {
    let sandbox = Sandbox::new("nothing");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));

    let err = claim_with(&layout, &sys, &exe(), &[], &select("png")).unwrap_err();

    assert!(err.contains("打不开所选的格式"), "{err}");
    assert!(!key_exists(&sandbox.path("pikna")));
}

#[test]
fn restoring_with_nothing_recorded_is_empty_not_an_error() {
    let sandbox = Sandbox::new("restore-empty");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));

    assert!(restore_with(&layout, &sys).unwrap().is_empty());
    assert_eq!(backed_up_with(&layout), 0);
}

#[test]
fn the_toast_marker_is_written_for_what_was_claimed() {
    let sandbox = Sandbox::new("toast");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));

    claim_in(&layout, &sys, "png").unwrap();

    assert!(value_exists(&layout.toasts(), "pikna.png_.png"));
}

#[test]
fn a_written_choice_is_a_progid_and_a_twelve_character_hash() {
    let sandbox = Sandbox::new("shape");
    let layout = sandbox.layout();

    write_choice(&layout, SID, "heic", "pikna.heif").unwrap();

    let key = layout.user_choice("heic");
    assert_eq!(
        read_text(&key, Some("ProgId")).as_deref(),
        Some("pikna.heif")
    );
    let hash = read_text(&key, Some("Hash")).unwrap();
    assert_eq!(hash.len(), 12, "{hash}");
    assert!(hash.ends_with('='), "{hash}");
    // 校验值按键最后写入的时间（精确到分钟）算：时间对得上才是系统认的
    let time = last_write(&key).unwrap();
    assert_eq!(hash, userchoice::hash(".heic", SID, "pikna.heif", time));
}

// ---------- 英文界面 ----------

#[test]
fn in_english_a_system_that_ignores_the_write_says_so_in_english() {
    let sandbox = Sandbox::new("deaf-en");
    let layout = sandbox.layout();
    let mut sys = Fake::new(&sandbox);
    write_choice(&layout, SID, "png", OTHER).unwrap();
    sys.deaf = true;

    let err = with_lang(Lang::En, || claim_in(&layout, &sys, "png gif")).unwrap_err();

    assert!(
        err.starts_with("The system didn’t accept the settings that were written"),
        "{err}"
    );
    assert!(err.contains(".png (The system still has pngfile)"), "{err}");
    assert!(
        err.contains(", .gif (The system still has giffile)"),
        "{err}"
    );
    assert!(err.ends_with("doesn’t work on this computer"), "{err}");
    assert!(!has_cjk(&err), "{err}");
}

#[test]
fn in_english_what_goes_wrong_while_rolling_back_is_never_hidden() {
    with_lang(Lang::En, || {
        let result = Claimed {
            refused: vec![("gif".into(), "The system still has giffile".into())],
            stuck: vec![".bmp: access denied".into(), ".tif: access denied".into()],
            ..Claimed::default()
        };
        let text = refused_everything(&result);
        assert!(
            text.ends_with(
                "doesn’t work on this computer; \
                 rolling back also failed: .bmp: access denied; .tif: access denied"
            ),
            "{text}"
        );
        assert!(!has_cjk(&text), "{text}");

        // 中途出错：没有什么要撤回的，就只说已撤回
        let sandbox = Sandbox::new("abort-en");
        let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));
        let said = abort(&layout, &sys, SID, &[], "boom".into());
        assert_eq!(said, "boom; the change just made has been rolled back");
    });
}

#[test]
fn in_english_nothing_this_build_can_open_is_explained_too() {
    let sandbox = Sandbox::new("nothing-en");
    let (layout, sys) = (sandbox.layout(), Fake::new(&sandbox));

    let err = with_lang(Lang::En, || {
        claim_with(&layout, &sys, &exe(), &[], &select("png"))
    })
    .unwrap_err();

    assert_eq!(
        err,
        "This build can’t open the chosen formats, so there is nothing to set"
    );
}

// ---------- 真的系统：只读，不改任何东西 ----------

#[test]
fn the_real_system_can_be_asked_without_changing_anything() {
    let _com = Apartment::enter();
    let sid = current_sid().unwrap();
    assert!(sid.starts_with("S-1-5-"), "{sid}");
    // 不能认定 `txtfile` 一定在：较新的 Windows（CI 的 runner 是 26300）把文本文件的 ProgID 改叫
    // `txtfilelegacy` 了，`.txt` 指向的是它。批处理文件的 `batfile` 每台 Windows 都有，另两个兜底。
    assert!(
        ["batfile", "txtfile", "txtfilelegacy"]
            .iter()
            .any(|id| Real.knows(id)),
        "每台 Windows 都至少登记着 batfile、txtfile、txtfilelegacy 里的一个"
    );
    assert!(!Real.knows(r"Applications\pikna-no-such-program.exe"));
    // 文本文件在每台 Windows 上都有默认程序可问
    assert!(Real.effective_default("txt").is_ok());
    // 这两个只是读：结果因机器而异，不断言具体值，只要不出错
    let _ = hash_version(&sid);
    let _ = Real.refusal(&sid);
}
