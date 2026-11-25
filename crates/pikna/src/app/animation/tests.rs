use super::{position, stepped};

#[test]
fn stepping_wraps_around_at_both_ends() {
    // 一共 4 帧：0 1 2 3
    assert_eq!(stepped(1, 1, 4), 2);
    assert_eq!(stepped(3, 1, 4), 0, "最后一帧再进一帧回到第一帧");
    assert_eq!(stepped(0, -1, 4), 3, "第一帧再退一帧到最后一帧");
    assert_eq!(stepped(2, -1, 4), 1);
}

#[test]
fn stepping_by_more_than_one_lap_still_lands_inside() {
    assert_eq!(stepped(1, 9, 4), 2);
    assert_eq!(stepped(1, -9, 4), 0);
    assert_eq!(stepped(0, 0, 4), 0);
}

#[test]
fn stepping_without_frames_stays_at_zero() {
    assert_eq!(stepped(0, 1, 0), 0);
    assert_eq!(stepped(5, -1, 0), 0);
}

#[test]
fn a_single_frame_never_moves() {
    assert_eq!(stepped(0, 1, 1), 0);
    assert_eq!(stepped(0, -1, 1), 0);
}

#[test]
fn the_position_names_frames_for_animations_and_pages_for_documents() {
    assert_eq!(position(1, 5, false), "第 2 / 5 帧");
    assert_eq!(position(0, 3, true), "第 1 / 3 页");
}
