use winit::event::TouchPhase::{Cancelled, Ended, Moved, Started};

use super::{Pointer, TouchMouse};

#[test]
fn a_tap_is_a_click() {
    let mut touch = TouchMouse::default();
    assert_eq!(
        touch.translate(7, Started, (10.0, 20.0)),
        [Pointer::Enter, Pointer::Move(10.0, 20.0), Pointer::Press]
    );
    assert_eq!(
        touch.translate(7, Ended, (10.0, 20.0)),
        [Pointer::Move(10.0, 20.0), Pointer::Release, Pointer::Leave]
    );
}

#[test]
fn it_knows_whether_a_finger_is_down() {
    let mut touch = TouchMouse::default();
    assert!(!touch.is_down());
    touch.translate(1, Started, (0.0, 0.0));
    assert!(touch.is_down());
    // 别的手指落下、抬起，都不改变“有手指在当鼠标”
    touch.translate(2, Started, (5.0, 5.0));
    touch.translate(2, Ended, (5.0, 5.0));
    assert!(touch.is_down());
    touch.translate(1, Ended, (0.0, 0.0));
    assert!(!touch.is_down());
    // 被系统收回的触摸也算抬起
    touch.translate(3, Started, (0.0, 0.0));
    assert!(touch.is_down());
    touch.translate(3, Cancelled, (0.0, 0.0));
    assert!(!touch.is_down());
}

#[test]
fn dragging_a_finger_is_dragging_the_mouse() {
    let mut touch = TouchMouse::default();
    touch.translate(1, Started, (0.0, 0.0));
    assert_eq!(
        touch.translate(1, Moved, (5.0, 6.0)),
        [Pointer::Move(5.0, 6.0)]
    );
    assert_eq!(
        touch.translate(1, Moved, (9.0, 2.0)),
        [Pointer::Move(9.0, 2.0)]
    );
    assert_eq!(
        touch.translate(1, Ended, (9.0, 3.0)),
        [Pointer::Move(9.0, 3.0), Pointer::Release, Pointer::Leave]
    );
}

#[test]
fn a_second_finger_is_left_alone_and_the_first_carries_on() {
    let mut touch = TouchMouse::default();
    touch.translate(1, Started, (0.0, 0.0));
    // 第二根手指的一生都不产生任何动作
    assert!(touch.translate(2, Started, (50.0, 50.0)).is_empty());
    assert!(touch.translate(2, Moved, (60.0, 60.0)).is_empty());
    // 第一根照常
    assert_eq!(
        touch.translate(1, Moved, (3.0, 4.0)),
        [Pointer::Move(3.0, 4.0)]
    );
    assert!(touch.translate(2, Ended, (60.0, 60.0)).is_empty());
    assert_eq!(
        touch.translate(1, Ended, (3.0, 4.0)),
        [Pointer::Move(3.0, 4.0), Pointer::Release, Pointer::Leave]
    );
}

#[test]
fn a_finger_that_stays_down_after_the_first_lifts_does_not_take_over() {
    let mut touch = TouchMouse::default();
    touch.translate(1, Started, (0.0, 0.0));
    touch.translate(2, Started, (50.0, 50.0));
    touch.translate(1, Ended, (0.0, 0.0));
    // 第 2 根从来没当过鼠标：它接着动、抬起，都不算
    assert!(touch.translate(2, Moved, (55.0, 55.0)).is_empty());
    assert!(touch.translate(2, Ended, (55.0, 55.0)).is_empty());
    // 之后新落下的手指当鼠标
    assert_eq!(
        touch.translate(3, Started, (1.0, 1.0)),
        [Pointer::Enter, Pointer::Move(1.0, 1.0), Pointer::Press]
    );
}

#[test]
fn the_next_touch_after_a_lift_starts_a_new_click() {
    let mut touch = TouchMouse::default();
    touch.translate(1, Started, (0.0, 0.0));
    touch.translate(1, Ended, (0.0, 0.0));
    // 编号复用也没关系
    assert_eq!(
        touch.translate(1, Started, (8.0, 9.0)),
        [Pointer::Enter, Pointer::Move(8.0, 9.0), Pointer::Press]
    );
}

#[test]
fn a_cancelled_touch_lets_go_where_it_was() {
    let mut touch = TouchMouse::default();
    touch.translate(1, Started, (4.0, 4.0));
    assert_eq!(
        touch.translate(1, Cancelled, (900.0, 900.0)),
        [Pointer::Release, Pointer::Leave]
    );
    // 手指空出来了
    assert_eq!(
        touch.translate(2, Started, (1.0, 2.0)),
        [Pointer::Enter, Pointer::Move(1.0, 2.0), Pointer::Press]
    );
}

#[test]
fn changes_of_a_finger_we_never_saw_start_do_nothing() {
    let mut touch = TouchMouse::default();
    assert!(touch.translate(9, Moved, (1.0, 1.0)).is_empty());
    assert!(touch.translate(9, Ended, (1.0, 1.0)).is_empty());
    assert!(touch.translate(9, Cancelled, (1.0, 1.0)).is_empty());
    // 状态没被弄乱：接着来的落下照样算数
    assert_eq!(
        touch.translate(9, Started, (2.0, 2.0)),
        [Pointer::Enter, Pointer::Move(2.0, 2.0), Pointer::Press]
    );
}

#[test]
fn a_repeated_start_of_the_same_finger_does_not_press_twice() {
    let mut touch = TouchMouse::default();
    touch.translate(1, Started, (0.0, 0.0));
    assert_eq!(
        touch.translate(1, Started, (2.0, 2.0)),
        [Pointer::Move(2.0, 2.0)]
    );
    assert_eq!(
        touch.translate(1, Ended, (2.0, 2.0)),
        [Pointer::Move(2.0, 2.0), Pointer::Release, Pointer::Leave]
    );
}

#[test]
fn presses_and_releases_always_pair_up() {
    // 随便一串乱序的触点：按下与放开必须成对，不会漏放，也不会没按就放
    let mut touch = TouchMouse::default();
    let phases = [Started, Moved, Ended, Cancelled];
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut down = false;
    for _ in 0..5000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let id = seed % 3;
        let phase = phases[(seed >> 8) as usize % phases.len()];
        for pointer in touch.translate(id, phase, (0.0, 0.0)) {
            match pointer {
                Pointer::Press => {
                    assert!(!down, "按下了两次");
                    down = true;
                }
                Pointer::Release => {
                    assert!(down, "没按就放");
                    down = false;
                }
                _ => {}
            }
        }
        assert_eq!(
            touch.is_down(),
            down,
            "“有手指按着”要与按下、放开的账对得上"
        );
    }
}
