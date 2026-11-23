use std::time::{Duration, Instant};

use super::Clicks;

const GAP: Duration = Duration::from_millis(500);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn quick_presses_in_one_place_count_up_to_three() {
    let (mut c, t0) = (Clicks::default(), Instant::now());
    assert_eq!(c.press(t0, (10.0, 10.0), GAP), 1);
    assert_eq!(c.press(t0 + ms(200), (10.0, 10.0), GAP), 2);
    assert_eq!(
        c.press(t0 + ms(400), (11.0, 9.0), GAP),
        3,
        "差一两个像素还算同一处"
    );
    // 第四下又从头数
    assert_eq!(c.press(t0 + ms(600), (10.0, 10.0), GAP), 1);
    assert_eq!(c.press(t0 + ms(800), (10.0, 10.0), GAP), 2);
}

#[test]
fn a_slow_press_starts_over() {
    let (mut c, t0) = (Clicks::default(), Instant::now());
    assert_eq!(c.press(t0, (0.0, 0.0), GAP), 1);
    assert_eq!(
        c.press(t0 + ms(500), (0.0, 0.0), GAP),
        2,
        "刚好卡在间隔上还算"
    );
    assert_eq!(c.press(t0 + ms(1100), (0.0, 0.0), GAP), 1, "隔得久了重新数");
    // 间隔是从上一次按下算起的，不是从第一次
    assert_eq!(c.press(t0 + ms(1500), (0.0, 0.0), GAP), 2);
}

#[test]
fn a_press_somewhere_else_starts_over() {
    let (mut c, t0) = (Clicks::default(), Instant::now());
    assert_eq!(c.press(t0, (0.0, 0.0), GAP), 1);
    assert_eq!(c.press(t0 + ms(100), (30.0, 0.0), GAP), 1);
    assert_eq!(c.press(t0 + ms(200), (30.0, 3.0), GAP), 2);
}

#[test]
fn the_interval_comes_from_the_caller() {
    let (mut c, t0) = (Clicks::default(), Instant::now());
    assert_eq!(c.press(t0, (0.0, 0.0), ms(100)), 1);
    assert_eq!(
        c.press(t0 + ms(200), (0.0, 0.0), ms(100)),
        1,
        "系统设置的间隔短，这就不算连着"
    );
    assert_eq!(c.press(t0 + ms(300), (0.0, 0.0), ms(1000)), 2);
}

#[test]
fn a_clock_that_runs_backwards_does_not_panic() {
    let (mut c, t0) = (Clicks::default(), Instant::now());
    let later = t0 + ms(300);
    assert_eq!(c.press(later, (0.0, 0.0), GAP), 1);
    // 时刻比上一次还早：当作同时发生
    assert_eq!(c.press(t0, (0.0, 0.0), GAP), 2);
}
