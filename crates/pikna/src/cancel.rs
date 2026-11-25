//! “这份结果已经没人要了”的信号。
//!
//! 用户连按翻页键时，排在后面的请求会顶掉还没开始的旧请求，可已经在解码的那个只能等它自己做完。
//! 多数解码是毫秒到秒的事，等得起；另起进程画 SVG 这样的活却可能要几十秒，而且随时可以中止。
//! 所以干活的线程开工前先登记一个“还有人要吗”的判断（[`watching`]），耗时久的活每隔一会儿
//! 用 [`abandoned`] 问一句，没人要了就收手，别让用户干等、也别白占着 CPU 与内存。
//!
//! 判断挂在线程上而不是一路当参数传下去：解码要穿过很多层，绝大多数层与此无关。

use std::cell::{Cell, RefCell};

type Watch = Box<dyn Fn() -> bool>;

thread_local! {
    /// 当前线程正在做的活登记的判断（“结果没人要了吗”）。
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    /// 这一轮里有没有问到过“没人要了”。
    static GAVE_UP: Cell<bool> = const { Cell::new(false) };
}

/// 出了 [`watching`] 就撤掉判断（`work` panic 展开时也一样）。
struct Unwatch;

impl Drop for Unwatch {
    fn drop(&mut self) {
        WATCH.with(|w| *w.borrow_mut() = None);
    }
}

/// 做 `work` 期间，用 `unwanted` 判断它的结果还有没有人要。
/// 返回 `work` 的结果，以及它是不是（至少被问到过一次）没人要了——这时结果多半是个“中止了”的失败，不必理会。
pub fn watching<T>(unwanted: impl Fn() -> bool + 'static, work: impl FnOnce() -> T) -> (T, bool) {
    WATCH.with(|w| *w.borrow_mut() = Some(Box::new(unwanted)));
    GAVE_UP.with(|g| g.set(false));
    let _unwatch = Unwatch;
    let result = work();
    (result, GAVE_UP.with(Cell::get))
}

/// 结果还有人要吗？没登记判断的线程上永远是“有”。回答“没人要了”就应当尽快收手。
#[cfg_attr(not(feature = "isolated"), allow(dead_code))]
pub fn abandoned() -> bool {
    let gone = WATCH.with(|w| w.borrow().as_ref().is_some_and(|unwanted| unwanted()));
    if gone {
        GAVE_UP.with(|g| g.set(true));
    }
    gone
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use super::*;

    #[test]
    fn nobody_asks_nobody_gives_up() {
        assert!(!abandoned(), "没登记判断时总是有人要");
        let (value, gave_up) = watching(|| true, || 7);
        assert_eq!(value, 7);
        assert!(!gave_up, "活儿没去问，就不算被中止");
    }

    #[test]
    fn the_job_learns_when_nobody_wants_it_any_more() {
        let wanted = Arc::new(AtomicBool::new(true));
        let flag = wanted.clone();
        let (asked, gave_up) = watching(
            move || !flag.load(Ordering::SeqCst),
            || {
                let before = abandoned();
                wanted.store(false, Ordering::SeqCst);
                let after = abandoned();
                (before, after)
            },
        );
        assert_eq!(asked, (false, true));
        assert!(gave_up);
    }

    #[test]
    fn the_watch_does_not_outlive_the_job() {
        let _ = watching(|| true, || ());
        assert!(!abandoned(), "活干完了，判断要撤掉");
        // panic 展开时也要撤掉
        let panicked = std::panic::catch_unwind(|| watching(|| true, || panic!("中途出事")));
        assert!(panicked.is_err());
        assert!(!abandoned());
    }

    #[test]
    fn each_job_starts_with_a_clean_slate() {
        let (_, first) = watching(|| true, abandoned);
        assert!(first);
        let (_, second) = watching(|| true, || 1);
        assert!(!second, "上一轮的“没人要”不该带到下一轮");
    }

    #[test]
    fn other_threads_are_not_affected() {
        let ((), _) = watching(
            || true,
            || {
                let elsewhere = std::thread::spawn(abandoned).join().unwrap();
                assert!(!elsewhere);
            },
        );
    }
}
