//! Gap-region trims and ripple paths across adjacent-gap fragments.

use super::*;
use crate::time::Seconds;
use crate::timeline::{Gap, Segment};

/// `[Gap 1][Gap 1][Clip #7 2..4][Gap 1][Clip #9]` at 30 fps: a hostile
/// two-fragment gap region that every gap operation must fold to one gap.
fn adjacent_gap_region_fixture() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::gap(1),
        crate::testing::gap(1),
        crate::testing::clip(7, a, 0, 2),
        crate::testing::gap(1),
        crate::testing::clip(9, a, 0, 2),
    ];
    p
}

#[test]
fn absorb_into_adjacent_gap_region_folds() {
    // [Clip #7 0..2][Gap 1][Gap 1][Clip #9 4..6], #9 with 1 s of head room:
    // absorbing into either side of the two-fragment region must fold it.
    let region = || {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let (a, _) = p
            .add_asset("/media/red.mp4".into(), probe_report("10"))
            .expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![
            crate::testing::clip(7, a, 0, 2),
            crate::testing::gap(1),
            crate::testing::gap(1),
            crate::testing::clip(9, a, 1, 3),
        ];
        p
    };
    for (head, at, clip, duration) in [
        (false, 2.5, 7, Seconds::new(5, 2)),
        (true, 3.5, 9, Seconds::new(5, 2)),
    ] {
        let mut p = region();
        let batch = absorb_outward_on(&p, 0, clip, head, at).expect("absorb into gap region");
        assert!(
            batch
                .desc
                .contains(if head { "extend head" } else { "extend tail" }),
            "{head}: {}",
            batch.desc
        );
        let mut h = History::default();
        h.apply(&mut p, batch, 0).unwrap();
        assert!(p.invariants().is_ok(), "{:?}", p.invariants());
        let segs = &p.timeline.video_track().unwrap().segments;
        assert_eq!(
            segs.len(),
            3,
            "{head}: the adjacent gap region folded to one gap: {segs:?}"
        );
        assert!(
            segs.windows(2)
                .all(|pair| !matches!((&pair[0], &pair[1]), (Segment::Gap(_), Segment::Gap(_)))),
            "{head}: no adjacent gaps: {segs:?}"
        );
        assert!(
            matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::new(3, 2)),
            "{head}: surviving gap is 1.5 s: {segs:?}"
        );
        assert_eq!(clip_by_id(&p, clip).duration(), duration);
        assert_eq!(p.timeline.end(), Seconds::from_integer(6), "{head}");
    }
}

#[test]
fn extend_seam_on_adjacent_gap_region_uses_region_bounds() {
    use crate::extend::{
        Armed, CommitKind, armed_edge, commit_batch, gap_span, plan_commit, resolve_armed,
    };

    let gap = |n: i64| {
        Segment::Gap(Gap {
            duration: Seconds::from_integer(n),
        })
    };
    let clip = |id, a: u32, in_: i64, out: i64| {
        Segment::Clip(crate::timeline::Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    let with_asset = |segments: &[Segment]| {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let (a, _) = p
            .add_asset("/media/red.mp4".into(), probe_report("10"))
            .expect("asset");
        p.timeline.video_track_mut().unwrap().segments = segments
            .iter()
            .map(|seg| match seg {
                Segment::Gap(g) => Segment::Gap(g.clone()),
                Segment::Clip(c) => {
                    crate::testing::clip(c.id, a, c.asset_in.to_integer(), c.asset_out.to_integer())
                }
                other => other.clone(),
            })
            .collect();
        p
    };

    // Leading region: [Gap 1][Gap 1][Clip #9 2..4].
    let leading = || with_asset(&[gap(1), gap(1), clip(9, 0, 0, 2)]);
    let p = leading();
    assert_eq!(gap_span(&p, 1, 0), Some((0.0, 2.0)), "region bounds");
    assert!(
        resolve_armed(&p, 1.0, 0).is_err(),
        "internal gap seam is not an armable boundary"
    );
    assert_eq!(
        resolve_armed(&p, 0.0, 0),
        Ok((Armed::GapHead { index: 0 }, 0.0))
    );
    assert_eq!(
        armed_edge(&p, &Armed::GapHead { index: 1 }, 0),
        Ok(0.0),
        "any fragment resolves the region head"
    );
    assert_eq!(
        plan_commit(&p, &Armed::GapHead { index: 0 }, 0.0, 2.0, 0),
        Ok(CommitKind::Delete),
        "opposite end is the region end"
    );

    // Head trim to 1.5 measures from the region start 0 (shrinks 1.5).
    let mut p = leading();
    let batch = extend_gap_head_on(&p, 0, 1, 1.5, false).expect("region head trim");
    History::default().apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::new(1, 2)));
    assert_eq!(p.timeline.end(), Seconds::new(5, 2));

    // Middle region: [Clip #7 0..2][Gap 1][Gap 1][Clip #9 4..6].
    let middle = || with_asset(&[clip(7, 0, 0, 2), gap(1), gap(1), clip(9, 0, 0, 2)]);
    let p = middle();
    assert_eq!(gap_span(&p, 2, 0), Some((2.0, 4.0)));
    assert!(resolve_armed(&p, 3.0, 0).is_err(), "internal seam");
    let mut p = middle();
    let batch = extend_gap_tail_on(&p, 0, 2, 3.0, false).expect("region tail trim");
    History::default().apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1)));
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));

    let mut p = middle();
    let batch = extend_gap_tail_on(&p, 0, 1, 5.0, true).expect("region ripple grow");
    History::default().apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    assert_eq!(p.timeline.end(), Seconds::from_integer(7));

    // Non-ripple head overwrite to 1.0: the region grows left over Clip #7's
    // tail (trimmed to 1 s), folding both fragments into one 3 s gap.
    let mut p = middle();
    let batch = extend_gap_head_on(&p, 0, 1, 1.0, false).expect("region head overwrite");
    History::default().apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "head overwrite folded the region: {segs:?}");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    let c7 = clip_by_id(&p, 7);
    assert_eq!(
        (c7.duration(), c7.asset_out),
        (Seconds::from_integer(1), Seconds::from_integer(1))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(6));

    // Non-ripple tail overwrite to 5.0: the region overwrites Clip #9's head
    // (trimmed to 1 s), folding both fragments into one 3 s gap.
    let mut p = middle();
    let batch = extend_gap_tail_on(&p, 0, 1, 5.0, false).expect("region tail overwrite");
    History::default().apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "tail overwrite folded the region: {segs:?}");
    assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(3)));
    let c9 = clip_by_id(&p, 9);
    assert_eq!(
        (c9.duration(), c9.asset_in),
        (Seconds::from_integer(1), Seconds::from_integer(1))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(6));

    for armed in [Armed::GapTail { index: 2 }, Armed::GapHead { index: 1 }] {
        let p = middle();
        let edge = armed_edge(&p, &armed, 0).unwrap();
        let to = if matches!(armed, Armed::GapTail { .. }) {
            2.0
        } else {
            4.0
        };
        assert_eq!(
            plan_commit(&p, &armed, edge, to, 0),
            Ok(CommitKind::Delete),
            "{armed:?}"
        );
        let batch = commit_batch(&p, to, &armed, CommitKind::Delete, false, 0).unwrap();
        let mut q = p.clone();
        History::default().apply(&mut q, batch, 0).unwrap();
        assert!(q.invariants().is_ok(), "{:?}", q.invariants());
        let segs = &q.timeline.video_track().unwrap().segments;
        assert_eq!(
            segs.len(),
            2,
            "{armed:?} deleted the whole region: {segs:?}"
        );
        assert!(segs.iter().all(|s| !matches!(s, Segment::Gap(_))));
        assert_eq!(q.timeline.end(), Seconds::from_integer(4));
    }

    // Trailing region: [Clip #7 0..2][Gap 1][Gap 1].
    let p = with_asset(&[clip(7, 0, 0, 2), gap(1), gap(1)]);
    assert_eq!(
        resolve_armed(&p, 4.0, 0),
        Ok((Armed::GapTail { index: 1 }, 4.0))
    );
    assert_eq!(armed_edge(&p, &Armed::GapTail { index: 2 }, 0), Ok(4.0));
    let batch = commit_batch(
        &p,
        2.0,
        &Armed::GapTail { index: 2 },
        CommitKind::Delete,
        false,
        0,
    )
    .unwrap();
    let mut q = p.clone();
    History::default().apply(&mut q, batch, 0).unwrap();
    assert!(q.invariants().is_ok(), "{:?}", q.invariants());
    let segs = &q.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "whole trailing region removed: {segs:?}");
    assert_eq!(q.timeline.end(), Seconds::from_integer(2));
}

#[test]
fn ripple_trim_on_gap_matches_trim_at_on() {
    use crate::testing::without_revision;

    let leading = || {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let (a, _) = p
            .add_asset("/media/red.mp4".into(), probe_report("10"))
            .expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![
            Segment::Gap(Gap {
                duration: Seconds::from_integer(2),
            }),
            crate::testing::clip(7, a, 1, 3),
            crate::testing::clip(9, a, 0, 2),
        ];
        p
    };
    let compare = |p: &Project, ripple_batch: Batch, at_batch: Batch| {
        let mut a = p.clone();
        History::default().apply(&mut a, ripple_batch, 0).unwrap();
        let mut b = p.clone();
        History::default().apply(&mut b, at_batch, 0).unwrap();
        assert_eq!(
            without_revision(&a),
            without_revision(&b),
            "ripple form must agree with trim_at_on(..., ripple=true)"
        );
        assert!(a.invariants().is_ok(), "{:?}", a.invariants());
    };

    // Leading gap: `trim_out_ripple` used to try to grow the following clip
    // and fail with BeforeAsset instead of shrinking the gap.
    let p = leading();
    compare(
        &p,
        trim_out_ripple(&p, 0.5).unwrap(),
        trim_at_on(&p, 0, 0.5, true, true).unwrap(),
    );
    compare(
        &p,
        trim_in_ripple(&p, 0.5).unwrap(),
        trim_at_on(&p, 0, 0.5, false, true).unwrap(),
    );

    // Middle gap: both forms shrink the gap and slide followers instead of
    // growing the preceding clip while preserving length.
    let p = fixture();
    compare(
        &p,
        trim_in_ripple(&p, 2.5).unwrap(),
        trim_at_on(&p, 0, 2.5, false, true).unwrap(),
    );
    compare(
        &p,
        trim_out_ripple(&p, 2.5).unwrap(),
        trim_at_on(&p, 0, 2.5, true, true).unwrap(),
    );
}

#[test]
fn ripple_trim_beside_adjacent_gaps_survives_coalesce() {
    for (at, out) in [(2.0, true), (3.0, false), (3.0, true), (4.0, false)] {
        let mut p = adjacent_gap_region_fixture();
        let batch = trim_at_on(&p, 0, at, out, true).expect("ripple trim beside gaps");
        let mut h = History::default();
        h.apply(&mut p, batch, 0).unwrap();
        assert!(p.invariants().is_ok(), "{:?}", p.invariants());
        let segs = &p.timeline.video_track().unwrap().segments;
        assert!(
            matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(2)),
            "the adjacent gap region folded to one gap: {segs:?}"
        );
    }
}

#[test]
fn insert_gap_inside_adjacent_gap_region_coalesces() {
    let mut p = adjacent_gap_region_fixture();
    let batch = insert_gap_on(&p, 0, 0.5, 30).expect("insert inside a gap region");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 4, "the region folded to one gap: {segs:?}");
    assert!(
        matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3)),
        "adjacent gaps plus the inserted second became one 3 s gap: {segs:?}"
    );
}

#[test]
fn insert_gap_past_end_on_trailing_adjacent_region_coalesces() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(7, a, 0, 2),
        crate::testing::gap(1),
        crate::testing::gap(1),
    ];
    let batch = insert_gap_on(&p, 0, 5.0, 30).expect("insert gap past the end");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 2, "trailing gaps folded: {segs:?}");
    assert!(
        matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(4)),
        "trailing gaps, void and payload became one 4 s gap: {segs:?}"
    );
}

#[test]
fn partial_trim_of_adjacent_gap_region_leaves_one_gap() {
    for (at, out) in [(0.5, false), (1.5, true)] {
        let mut p = adjacent_gap_region_fixture();
        let batch = trim_at_on(&p, 0, at, out, false).unwrap();
        let mut h = History::default();
        h.apply(&mut p, batch, 0).unwrap();
        assert!(p.invariants().is_ok(), "{:?}", p.invariants());
        let segs = &p.timeline.video_track().unwrap().segments;
        assert_eq!(segs.len(), 4, "two gaps collapsed to one: {segs:?}");
        assert!(
            matches!(&segs[0], Segment::Gap(g) if g.duration == Seconds::new(3, 2)),
            "the surviving gap is 1.5 s: {segs:?}"
        );
    }
}

#[test]
fn off_grid_gap_out_trim_applies_the_exact_route_edge() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(1, a, 0, 3),
        Segment::Gap(Gap {
            duration: Seconds::new(661, 330), // ends at 1651/330, off the frame grid
        }),
    ];
    let batch = trim_at_on(&p, 0, 5.0, true, true).expect("off-grid gap out trim");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::new(65, 33)),
        "the exact clamped edge 164/33 leaves a 65/33 gap, not a re-snapped frame: {segs:?}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn off_grid_gap_in_trim_applies_the_exact_route_edge() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let mut c =
        crate::timeline::Clip::new(1, a, Seconds::from_integer(0), Seconds::from_integer(1));
    c.speed = Seconds::new(33, 100); // duration 100/33, off the frame grid
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(c),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let batch = trim_at_on(&p, 0, 3.04, false, true).expect("off-grid gap in trim");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::new(59, 30)),
        "the exact clamped edge 1011/330 leaves a 59/30 gap: {segs:?}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn off_grid_transition_trim_applies_the_exact_route_edge() {
    use crate::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    // An off-grid gap shifts the following clip/transition off the frame grid
    // while both clips and the blend stay on-grid durations (so clamp does not
    // change their source bounds).
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(1, a, 0, 1),
        Segment::Gap(Gap {
            duration: Seconds::new(1, 100),
        }),
        crate::testing::clip(3, a, 0, 1),
        Segment::Transition(Transition {
            id: 4,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let start = Seconds::new(201, 100);
    let exact = start + Seconds::new(1, 30);
    let batch = trim_at_on(&p, 0, 2.041, true, false).expect("off-grid transition trim");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let Segment::Transition(tr) = &segs[3] else {
        panic!("expected transition: {segs:?}");
    };
    assert_eq!(
        tr.dur,
        Seconds::new(1, 30),
        "right edge moved to the exact route edge {exact}"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}
