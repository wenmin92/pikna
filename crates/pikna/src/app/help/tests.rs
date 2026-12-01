use super::should_show_welcome;

#[test]
fn the_guide_pops_up_on_the_first_start_when_there_is_a_picture_to_show() {
    assert!(should_show_welcome(false, true));
}

#[test]
fn the_guide_pops_up_only_once() {
    assert!(!should_show_welcome(true, true), "弹过了就不再弹");
    assert!(!should_show_welcome(true, false));
}

#[test]
fn an_empty_window_keeps_its_welcome_card_uncovered() {
    // 空窗口：正中间的欢迎卡片自己写着“按 F1 看全部操作”，再弹清单只会把它盖住
    // （默认的小窗口里尤其如此）。这一次不弹；不弹就不记“弹过了”，等哪次带着图启动再弹
    assert!(!should_show_welcome(false, false));
}
