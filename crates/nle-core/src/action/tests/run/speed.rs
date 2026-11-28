//! Speed actions: the percentage grammar and no-op detection.

use super::*;

// The current rate builds no ops, so the action reports a no-op: the message
// says unchanged and no dead history step appears.
#[test]
fn setting_the_current_speed_reports_no_change() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetSpeed {
            track: 0,
            clip: 1,
            rate: Seconds::from_integer(1),
        },
        0.0,
    )
    .unwrap();
    assert!(!out.changed, "{}", out.desc);
    assert!(out.desc.contains("unchanged"), "{}", out.desc);
    assert!(!h.can_undo(), "no dead history entry");
}

// `set_speed_on` compares the ops it built, not the rate it was asked for:
// 0.7× of clip #1's 3 s span lands the grid on 129 frames and the rate on
// 30/43. Asking for 7/10 again must not see "requested != c.speed" and
// record a dead step.
#[test]
fn setting_a_grid_rounded_rate_again_reports_no_change() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let rate = Seconds::new(7, 10);
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetSpeed {
            track: 0,
            clip: 1,
            rate,
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{}", out.desc);
    let Segment::Clip(c) = &p.timeline.tracks[0].segments[1] else {
        panic!("expected clip #1")
    };
    assert_eq!(c.speed, Seconds::new(30, 43), "the grid rounded the rate");
    let depth = h.depth();
    let revision = p.revision;

    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetSpeed {
            track: 0,
            clip: 1,
            rate,
        },
        0.0,
    )
    .unwrap();
    assert!(!out.changed, "{}", out.desc);
    assert!(out.desc.contains("unchanged"), "{}", out.desc);
    assert_eq!(h.depth(), depth, "the built ops are identical");
    assert_eq!(p.revision, revision, "no model write");
}
