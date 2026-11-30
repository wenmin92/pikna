use super::*;

const RED: Option<Plane> = Some(Plane::Red);
const GREEN: Option<Plane> = Some(Plane::Green);
const BLUE: Option<Plane> = Some(Plane::Blue);
const ALPHA: Option<Plane> = Some(Plane::Alpha);

#[test]
fn forward_goes_colour_red_green_blue_and_round_again() {
    let mut at = None;
    let mut seen = Vec::new();
    for _ in 0..5 {
        at = stepped(at, 1, false);
        seen.push(at);
    }
    assert_eq!(seen, [RED, GREEN, BLUE, None, RED]);
}

#[test]
fn a_picture_with_transparency_has_a_fourth_stop() {
    let mut at = None;
    let mut seen = Vec::new();
    for _ in 0..6 {
        at = stepped(at, 1, true);
        seen.push(at);
    }
    assert_eq!(seen, [RED, GREEN, BLUE, ALPHA, None, RED]);
}

#[test]
fn backward_is_the_same_ring_the_other_way() {
    assert_eq!(stepped(None, -1, false), BLUE, "彩色往回一步是最后一个通道");
    assert_eq!(stepped(None, -1, true), ALPHA);
    assert_eq!(stepped(BLUE, -1, true), GREEN);
    assert_eq!(stepped(RED, -1, true), None, "红往回一步是彩色");
}

#[test]
fn forward_and_backward_undo_each_other() {
    for translucent in [false, true] {
        let mut stops = vec![None];
        stops.extend(planes(translucent).iter().copied().map(Some));
        for from in stops {
            assert_eq!(
                stepped(stepped(from, 1, translucent), -1, translucent),
                from
            );
            assert_eq!(
                stepped(stepped(from, -1, translucent), 1, translucent),
                from
            );
        }
    }
}

#[test]
fn transparency_on_a_picture_without_it_counts_as_colour() {
    // 从透明度的图翻到不透明的图，再按“下一个”：从彩色起，是红
    assert_eq!(stepped(ALPHA, 1, false), RED);
    assert_eq!(stepped(ALPHA, -1, false), BLUE);
}

#[test]
fn a_big_step_wraps_around() {
    assert_eq!(stepped(None, 4, false), None, "一圈是 4 步");
    assert_eq!(stepped(None, 5, true), None);
    assert_eq!(stepped(RED, -10, false), BLUE);
    assert_eq!(stepped(None, 0, false), None);
}

#[test]
fn every_plane_has_a_name_and_a_label_that_says_which_one() {
    for plane in Plane::ALL {
        assert!(!name(plane).is_empty());
        assert!(chip(plane).ends_with("通道"), "{plane:?}");
        assert!(chip(plane).starts_with(name(plane)), "{plane:?}");
    }
    let names: Vec<&str> = Plane::ALL.iter().map(|&p| name(p)).collect();
    for (i, a) in names.iter().enumerate() {
        for b in &names[i + 1..] {
            assert_ne!(a, b, "名字不能重");
        }
    }
}
