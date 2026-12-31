//! Range Lift tests: leaving other tracks in place and playhead anchoring.

use super::*;

/// A lift does not change the base track's length, so the other tracks stay
/// exactly where they were; Extract still removes the same span from them.
#[test]
fn a_lift_leaves_other_tracks_in_place() {
    let with_overlay = || {
        let mut p = fixture(); // base: [gap 1][clip #1 1..4][gap 2][clip #2 6..8]
        let a = p.media[0].id;
        let ai = p.timeline.add_track(TrackKind::Audio);
        p.timeline.tracks[ai].segments = vec![Segment::Clip(Clip {
            id: 10,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(8),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })];
        (p, ai)
    };

    let (mut p, ai) = with_overlay();
    let overlay = p.timeline.tracks[ai].segments.clone();
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 1,
            end: 1,
            ripple: false,
        },
        1.0,
    )
    .unwrap();
    assert!(out.changed);
    assert_eq!(
        p.timeline.tracks[ai].segments, overlay,
        "Lift keeps the other track's timing"
    );
    assert_eq!(
        p.timeline.video_track().unwrap().segments.len(),
        2,
        "clip #1 and its neighbouring gaps became one gap"
    );

    let (mut p, ai) = with_overlay();
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 1,
            end: 1,
            ripple: true,
        },
        1.0,
    )
    .unwrap();
    assert_ne!(
        p.timeline.tracks[ai].segments, overlay,
        "Extract still removes the span from the other track"
    );
}

/// Lifting an isolated gap rebuilds the same track, so it is the model's
/// no-op: no history entry and no landing frame. The range start used to be
/// reported unconditionally, which jumped the playhead on a `D` that did
/// nothing.
#[test]
fn a_lift_of_an_isolated_gap_reports_no_playhead() {
    let mut p = fixture(); // [gap 1][clip #1 1..4][gap 2][clip #2 6..8]
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 0,
            end: 0,
            ripple: false,
        },
        0.0,
    )
    .unwrap();
    assert!(!out.changed, "the gap already is what it asks for");
    assert_eq!(out.playhead, None, "a no-op must not move the playhead");
    assert_eq!(h.depth(), 0, "a no-op writes no history");
}

/// A Lift shortens nothing, so the current offset stays inside the gap that
/// replaced the clip: the outcome carries no landing frame and the caller
/// keeps its position. Extract, by contrast, lands on the range start (the
/// previous test's `range_delete_and_paste_are_catalog_actions`).
#[test]
fn a_lift_keeps_the_playhead_offset() {
    let mut p = fixture(); // clip #1 spans [1, 4)
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 1,
            end: 1,
            ripple: false,
        },
        2.0,
    )
    .unwrap();
    assert!(out.changed, "the clip really became a gap");
    assert_eq!(
        out.playhead, None,
        "a Lift leaves the playhead to its caller"
    );
    let tr = p.timeline.video_track().unwrap();
    assert_eq!(
        p.timeline.end(),
        Seconds::from_integer(8),
        "length unchanged"
    );
    let idx = tr
        .index_at(Seconds::from_integer(2))
        .expect("the offset is still inside the timeline");
    let Segment::Gap(gap) = &tr.segments[idx] else {
        panic!("the same offset now sits in the replacement gap");
    };
    assert!(
        tr.start_of(idx) <= Seconds::from_integer(2)
            && Seconds::from_integer(2) < tr.start_of(idx) + gap.duration,
        "the merged gap covers the untouched offset"
    );
}
