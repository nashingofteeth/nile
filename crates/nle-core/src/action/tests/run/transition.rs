//! Transition actions: add, retime and playhead landing.

use super::*;
use crate::timeline::Transition;

#[test]
fn a_transition_action_retimes_an_existing_blend() {
    let mut p = fixture();
    let mut reg = None;
    let action = |len| Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(len),
    };
    let dur = |p: &Project| {
        p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .find_map(|s| match s {
                Segment::Transition(t) => Some(t.dur),
                _ => None,
            })
            .unwrap()
    };
    run(&mut p, &mut reg, &action(TransitionLen::Frames(30))).unwrap();
    assert_eq!(dur(&p), Seconds::from_integer(1));

    // The original cut is the blend's far edge, and still addresses it.
    let out = run(&mut p, &mut reg, &action(TransitionLen::Frames(15))).unwrap();
    assert!(out.changed);
    assert!(out.desc.contains("15 frames"), "{}", out.desc);
    assert_eq!(dur(&p), Seconds::new(1, 2));

    // A rate is relative to the current length: 50% doubles it.
    run(&mut p, &mut reg, &action(TransitionLen::Percent(50.0))).unwrap();
    assert_eq!(dur(&p), Seconds::from_integer(1));

    // 100% is a no-op, not a history entry.
    let out = run(&mut p, &mut reg, &action(TransitionLen::Percent(100.0))).unwrap();
    assert!(!out.changed);
    assert!(out.desc.contains("unchanged"), "{}", out.desc);

    // A rate with no blend at the position refuses.
    let out = run(
        &mut p,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 0.5,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Percent(50.0)),
        },
    );
    assert!(matches!(out, Err(EditError::NoTransition(_))));
}

#[test]
fn a_dip_action_adds_and_keeps_its_color_through_a_retime() {
    let mut p = fixture();
    let mut reg = None;
    let kind = TransitionKind::Dip {
        color: crate::timeline::Rgb {
            r: 0x10,
            g: 0x20,
            b: 0x30,
        },
    };
    let out = run(
        &mut p,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(kind),
            len: Some(TransitionLen::Frames(30)),
        },
    )
    .unwrap();
    assert!(out.desc.contains("#102030"), "{}", out.desc);
    let blend = |p: &Project| {
        p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .find_map(|s| match s {
                Segment::Transition(t) => Some(t.kind),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(blend(&p), kind);
    run(
        &mut p,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: None,
            len: Some(TransitionLen::Frames(15)),
        },
    )
    .unwrap();
    assert_eq!(blend(&p), kind, "an omitted-kind retime keeps the kind");
}

// The frame-count form must report the no-op too, not only the percentage
// form: equal frames build no ops, so a front-end can skip the anchor policy.
#[test]
fn an_unchanged_frame_retime_reports_no_change_and_no_history() {
    let mut p = fixture();
    let mut reg = None;
    let action = |len| Action::Transition {
        track: 0,
        at: 4.0,
        kind: Some(TransitionKind::Dissolve),
        len: Some(len),
    };
    run(&mut p, &mut reg, &action(TransitionLen::Frames(30))).unwrap(); // 1 s blend
    let before = p.timeline.video_track().unwrap().segments.clone();
    let mut h = History::default();
    // The playhead is inside the blend [3, 4), the TUI's retime case.
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &action(TransitionLen::Frames(30)),
        3.5,
    )
    .unwrap();
    assert!(!out.changed, "the same frame count is a no-op");
    assert_eq!(out.playhead, None, "it carries no landing frame");
    assert_eq!(h.depth(), 0, "a no-op writes no history entry");
    assert_eq!(p.timeline.video_track().unwrap().segments, before);
}

// The cut a transition is added to sits in the middle of the new blend
// (the neighbours overlap there), so the playhead lands on its midpoint —
// not on either edge.
#[test]
fn a_transition_lands_on_its_midpoint() {
    // (at a seam the blend sits on the *preceding* frames: the clip
    // gives up material backward, so the blend here owns [t−dur, t).)
    let mut p = fixture(); // [Gap][Clip #1 1..4][Gap][Clip #2 6..8]
    let mut reg = None;
    let out = run(
        &mut p,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(30)),
        },
    )
    .unwrap();
    // The clip gives up 1 s, so the blend owns [3, 4): midpoint 3.5.
    assert_eq!(out.playhead, Some(105), "the middle of the blend");
    // Deleting at the blend's first frame still removes the blend and
    // hands the trimmed frames back.
    let out = run(
        &mut p,
        &mut reg,
        &Action::Delete {
            track: 0,
            target: Target::At(3.0),
            ripple: false,
        },
    )
    .unwrap();
    assert!(out.desc.contains("transition"), "{}", out.desc);
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        !segs.iter().any(|s| matches!(s, Segment::Transition(_))),
        "the blend is gone: {segs:?}"
    );
    match &segs[..] {
        [
            Segment::Gap(_),
            Segment::Clip(c),
            Segment::Gap(_),
            Segment::Clip(_),
        ] => {
            assert_eq!(
                (c.asset_in, c.asset_out),
                (0.into(), 3.into()),
                "the clip is whole again"
            );
        }
        other => panic!("expected the clip restored, got {other:?}"),
    }
}

// The frame-grid degenerate case: a ONE-frame blend's midpoint
// (start + half a frame) rounds up out of it — the blend owns a single
// frame, and the playhead must stay on it, not hop past it.
#[test]
fn a_one_frame_blend_lands_on_its_own_frame() {
    let mut p = fixture(); // [Gap][Clip #1 1..4][Gap][Clip #2 6..8]
    let mut reg = None;
    // The blend at a seam sits on the preceding frames (the clip gives
    // up material backward), so a one-frame blend at 4.0 owns [4−1f, 4):
    // frame 119, not 120.
    let out = run(
        &mut p,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(1)),
        },
    )
    .unwrap();
    assert_eq!(out.playhead, Some(119), "the blend's own frame");
}

fn only_transition(p: &Project) -> Transition {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .find_map(|s| match s {
            Segment::Transition(t) => Some(t.clone()),
            _ => None,
        })
        .expect("a transition")
}

#[test]
fn a_kind_only_edit_preserves_identity_and_sides_and_undoes_in_one_step() {
    let mut p = fixture();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(30)),
        },
        0.0,
    )
    .unwrap();
    let before = only_transition(&p);
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::FadeBlack),
            len: None,
        },
        3.5,
    )
    .unwrap();
    assert!(out.changed);
    assert!(
        out.desc.contains("change transition") && out.desc.contains("fade black"),
        "{}",
        out.desc
    );
    assert_eq!(h.depth(), depth + 1, "kind-only is one undo entry");
    let after = only_transition(&p);
    assert_eq!(after.kind, TransitionKind::FadeBlack);
    assert_eq!(after.id, before.id);
    assert_eq!(
        after.dur, before.dur,
        "kind-only keeps the current duration"
    );
    assert_eq!(after.a, before.a, "outgoing side is untouched");
    assert_eq!(after.b, before.b, "incoming side is untouched");
    assert_eq!(after.a.owner(), before.a.owner());

    h.undo(&mut p).unwrap();
    assert_eq!(only_transition(&p), before, "one undo restores the kind");
    h.redo(&mut p).unwrap();
    assert_eq!(only_transition(&p), after, "redo restores the kind change");

    // Omitted kind retimes only; the current kind stays.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: None,
            len: Some(TransitionLen::Frames(15)),
        },
        3.5,
    )
    .unwrap();
    let retimed = only_transition(&p);
    assert_eq!(retimed.kind, TransitionKind::FadeBlack);
    assert_eq!(retimed.dur, Seconds::new(1, 2));

    // Both omitted on an existing blend is a no-op with no history entry.
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: None,
            len: None,
        },
        3.5,
    )
    .unwrap();
    assert!(!out.changed);
    assert!(out.desc.contains("unchanged"), "{}", out.desc);
    assert_eq!(h.depth(), depth);
}

#[test]
fn a_kind_and_length_edit_is_one_undo_entry_and_keeps_the_identity() {
    let mut p = fixture();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(30)),
        },
        0.0,
    )
    .unwrap();
    let before = only_transition(&p);
    let target = TransitionKind::Dip {
        color: crate::timeline::Rgb {
            r: 0x12,
            g: 0xab,
            b: 0xff,
        },
    };
    let depth = h.depth();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(target),
            len: Some(TransitionLen::Frames(15)),
        },
        3.5,
    )
    .unwrap();
    assert!(out.changed);
    assert!(out.desc.contains("15 frames"), "{}", out.desc);
    assert!(out.desc.contains("dip #12abff"), "{}", out.desc);
    assert_eq!(h.depth(), depth + 1, "kind + length is one history entry");
    let after = only_transition(&p);
    assert_eq!(after.kind, target);
    assert_eq!(after.dur, Seconds::new(1, 2));
    assert_eq!(after.id, before.id, "the transition id is preserved");
    assert_eq!(after.a.owner(), before.a.owner());
    assert_eq!(after.b.owner(), before.b.owner());

    h.undo(&mut p).unwrap();
    assert_eq!(only_transition(&p), before, "undo reverts both changes");
    h.redo(&mut p).unwrap();
    assert_eq!(only_transition(&p), after, "redo reapplies both changes");
}

#[test]
fn a_kind_only_edit_keeps_the_playhead_frame() {
    let mut p = fixture();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::Dissolve),
            len: Some(TransitionLen::Frames(30)),
        },
        0.0,
    )
    .unwrap();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::FadeBlack),
            len: None,
        },
        3.1,
    )
    .unwrap();
    assert!(out.changed);
    assert_eq!(
        out.playhead, None,
        "kind-only edit has no landing frame; the caller keeps the playhead"
    );

    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Transition {
            track: 0,
            at: 4.0,
            kind: Some(TransitionKind::FadeBlack),
            len: Some(TransitionLen::Frames(15)),
        },
        3.1,
    )
    .unwrap();
    assert!(
        out.playhead.is_some(),
        "a length change still lands on the blend midpoint"
    );
}
