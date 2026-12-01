//! 兜住 panic。
//!
//! 打开的文件五花八门，第三方解码库遇到损坏的数据偶尔会 panic。放任它的话，整个程序都会
//! 跟着倒下——预读时尤其冤枉：用户根本没点名要看那张图。所以每个把文件交给解码器的
//! 工作边界都用 [`run`] 包一层：panic 变成这一个文件的错误信息，其余照常工作。
//! 主线程的事件循环也包着一层（见 `main`）：真的出了内部错误，至少能让用户看到原因，
//! 而不是窗口无声无息地消失。
//!
//! 这依赖 `panic = "unwind"`（见根目录 `Cargo.toml` 的 release 配置）；若改回 `abort`，
//! panic 会直接让进程退出，这里什么也兜不住。
//!
//! [`install_hook`] 装上之后，被兜住的 panic 不再往 stderr 打印（它不是“崩溃”），而是把
//! 发生的位置附在错误信息里，方便反馈问题；没被兜住的照旧交给原来的钩子。

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::{self, AssertUnwindSafe};
use std::sync::Once;

use crate::i18n::{tr, tr_fmt};

thread_local! {
    /// 当前线程正处在几层 [`run`] 里。
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// 当前线程最近一次被兜住的 panic 发生在哪里（钩子记下的）。
    static WHERE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// 出了 [`run`] 就把层数减回去（panic 展开时也一样）。
struct Leave;

impl Drop for Leave {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get() - 1));
    }
}

/// 装上 panic 钩子（只装一次，重复调用无妨）。
pub fn install_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if DEPTH.with(Cell::get) == 0 {
                previous(info);
                return;
            }
            let at = info
                .location()
                .map(|l| format!("{}:{}", short(l.file()), l.line()));
            WHERE.with(|w| *w.borrow_mut() = at);
        }));
    });
}

/// 运行 `work`；它 panic 了就返回说明原因的 `Err`。`what` 是在做的事（如“解码”）。
pub fn run<T>(what: &str, work: impl FnOnce() -> T) -> Result<T, String> {
    DEPTH.with(|d| d.set(d.get() + 1));
    let _leave = Leave;
    WHERE.with(|w| *w.borrow_mut() = None);
    panic::catch_unwind(AssertUnwindSafe(work)).map_err(|payload| describe(what, payload.as_ref()))
}

/// 同 [`run`]，`work` 自己也会失败：两种失败合成同一个 `Err`。
pub fn run_fallible<T>(what: &str, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    run(what, work).and_then(|result| result)
}

/// 把 panic 的载荷翻成给用户看的话。panic 的原因多半是英文的底层信息，附在后面供排查。
/// `what` 是操作名（“保存”“解码”），英文是动词原形（“Save”“Decode”），整句读作“Save failed because …”。
fn describe(what: &str, payload: &(dyn Any + Send)) -> String {
    let reason = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or(tr("原因不明"));
    // 有位置就附上：两种各是一整句，不拼碎片（括号前要不要空格，各语言写法不同）
    match WHERE.with(|w| w.borrow_mut().take()) {
        Some(at) => tr_fmt!(
            "{what}过程中程序内部出错：{reason}（{at}）",
            what = what,
            reason = reason,
            at = at
        ),
        None => tr_fmt!(
            "{what}过程中程序内部出错：{reason}",
            what = what,
            reason = reason
        ),
    }
}

/// 源文件路径缩短到有用的部分：第三方库的路径是 `…/registry/src/<索引>/<库名-版本>/src/…`，
/// 只留库名起的；自己的代码本来就是相对路径。
fn short(file: &str) -> String {
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    match parts.iter().position(|p| *p == "registry") {
        Some(i) if parts.len() > i + 3 => parts[i + 3..].join("/"),
        _ => parts.join("/"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn a_normal_result_passes_through() {
        assert_eq!(run("解码", || 7), Ok(7));
        assert_eq!(run_fallible("解码", || Ok::<_, String>(7)), Ok(7));
        assert_eq!(
            run_fallible("解码", || Err::<u8, _>("文件太短".to_string())),
            Err("文件太短".to_string())
        );
    }

    #[test]
    fn a_panic_becomes_an_error_that_says_what_and_why() {
        let e = run("解码", || -> u8 { panic!("index out of bounds") }).unwrap_err();
        assert!(e.starts_with("解码过程中程序内部出错："), "{e}");
        assert!(e.contains("index out of bounds"), "{e}");
        // 带格式参数的 panic 载荷是 String
        let n = 3;
        let e = run_fallible("保存", || -> Result<u8, String> {
            panic!("坏了 {n} 次")
        });
        assert!(e.unwrap_err().contains("坏了 3 次"));
        // 既不是 &str 也不是 String 的载荷
        let e = run("处理", || -> u8 { panic::panic_any(42u32) }).unwrap_err();
        assert!(e.contains("原因不明"), "{e}");
    }

    #[test]
    fn work_after_a_caught_panic_is_unaffected() {
        let _ = run("解码", || -> u8 { panic!("第一个") });
        assert_eq!(run("解码", || 1 + 1), Ok(2));
        // 嵌套的也一样：里层兜住的不影响外层
        let outer = run("外层", || {
            let inner = run("里层", || -> u8 { panic!("里面坏了") });
            (inner.is_err(), DEPTH.with(Cell::get))
        });
        assert_eq!(outer, Ok((true, 1)));
        assert_eq!(DEPTH.with(Cell::get), 0, "层数应当回到 0");
    }

    #[test]
    fn a_caught_panic_says_where_it_happened_once_the_hook_is_installed() {
        install_hook();
        install_hook(); // 重复装无妨
        let e = run("解码", || -> u8 { panic!("boom") }).unwrap_err();
        assert!(e.contains("guard.rs:"), "{e}");
        // 没出事的一轮不会带着上一次的位置
        assert_eq!(run("解码", || 1), Ok(1));
        let e = run("解码", || -> u8 { panic::panic_any(1u8) }).unwrap_err();
        assert_eq!(e.matches("guard.rs").count(), 1, "{e}");
    }

    #[test]
    fn the_message_is_said_in_the_language_asked_for() {
        install_hook();
        with_lang(Lang::En, || {
            // 操作名由调用的地方给（那里的 tr() 管它的语言）；框架的句子随语言
            let e = run("Decode", || -> u8 { panic!("boom") }).unwrap_err();
            assert!(
                e.starts_with("Decode failed because of an internal error: boom (")
                    && e.contains("guard.rs:")
                    && e.ends_with(')'),
                "{e}"
            );
            let e = run("Decode", || -> u8 { panic::panic_any(1u8) }).unwrap_err();
            assert!(
                e.starts_with("Decode failed because of an internal error: reason unknown ("),
                "{e}"
            );
            assert!(!has_cjk(&e), "{e}");
        });
        // 没有钩子记下位置的时候，不带括号
        WHERE.with(|w| *w.borrow_mut() = None);
        let said = with_lang(Lang::En, || describe("Save", &"disk on fire"));
        assert_eq!(
            said,
            "Save failed because of an internal error: disk on fire"
        );
        assert_eq!(
            describe("保存", &"disk on fire"),
            "保存过程中程序内部出错：disk on fire"
        );
    }

    #[test]
    fn paths_are_shortened_to_the_part_that_helps() {
        assert_eq!(
            short(
                r"C:\Users\x\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\zune-jpeg-0.5.2\src\decoder.rs"
            ),
            "zune-jpeg-0.5.2/src/decoder.rs"
        );
        assert_eq!(
            short("/home/x/.cargo/registry/src/index.crates.io-abc/png-0.18.0/src/lib.rs"),
            "png-0.18.0/src/lib.rs"
        );
        // 自己的代码是相对路径，原样（分隔符统一成 /）
        assert_eq!(
            short(r"crates\pikna\src\codec\png.rs"),
            "crates/pikna/src/codec/png.rs"
        );
        assert_eq!(short("registry"), "registry");
    }
}
