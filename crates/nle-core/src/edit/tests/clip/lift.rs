use super::*;

/// A lift replaces the range's span with an equal gap: followers stay put and
/// boundary gaps merge. Extract (`ripple`) is the default the old callers and
/// wire requests keep.
#[test]
fn lift_leaves_a_same_length_gap_at_start_middle_and_end() {
    // [clip #1 0..2][gap 1 2..3][clip #2 3..5]
    let mut start = fixture();
    let before = start.timeline.video_track().unwrap().clone();
    let batch = delete_range_on(&start, 0, 0, 0, false).unwrap();
    History::default().apply(&mut start, batch, 0).unwrap();
    let segs = &start.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert!(matches!(&segs[1], Segment::Clip(c) if c.id == 2));
    assert_eq!(start.timeline.end(), before.end(), "length preserved");

    // Lifting an isolated gap is already the gap it asks for: no history.
    let mut middle = fixture();
    let batch = delete_range_on(&middle, 0, 1, 1, false).unwrap();
    assert!(batch.ops.is_empty(), "{}", batch.desc);
    assert_eq!(
        middle.timeline.video_track().unwrap().segments,
        fixture().timeline.video_track().unwrap().segments
    );

    // A tail lift folds into the preceding gap.
    let mut end = fixture();
    let index = end.timeline.video_track().unwrap().segments.len() - 1;
    let batch = delete_range_on(&end, 0, index, index, false).unwrap();
    History::default().apply(&mut end, batch, 0).unwrap();
    let segs = &end.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Clip(c) if c.id == 1));
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert_eq!(end.timeline.end(), before.end());

    // Extract over the same start range still ripples the followers left.
    let mut extract = fixture();
    let batch = delete_range_on(&extract, 0, 0, 0, true).unwrap();
    History::default().apply(&mut extract, batch, 0).unwrap();
    assert_eq!(
        extract.timeline.end(),
        before.end() - Seconds::from_integer(2)
    );
}

/// Lifting a range that includes a blend drops it with the span: no dangling
/// side, no rewritten outside clip, and the track length is unchanged.
#[test]
fn lift_through_a_transition_leaves_a_clean_gap() {
    let mut p = clip_pair(); // [C1 0..3][C2 0..3]
    let mut h = History::default();
    let batch = add_transition(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    // [C1' 0..2][T 2..3][C2' 3..5]
    let end = p.timeline.end();

    // Selecting the left clip also selects the blend at its far edge.
    let batch = delete_range_on(&p, 0, 0, 0, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert!(
        matches!(&segs[1], Segment::Clip(c) if c.id == 2 && c.asset_in == Seconds::from_integer(1)),
        "the outside clip keeps the handle it already had"
    );
    assert_eq!(p.timeline.end(), end, "lift preserves the length");
    assert!(
        !p.timeline
            .video_track()
            .unwrap()
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Transition(_)))
    );
    h.undo(&mut p).unwrap();
    assert!(matches!(
        p.timeline.video_track().unwrap().segments[1],
        Segment::Transition(_)
    ));
}
