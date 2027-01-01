use super::*;
use crate::edit::SyncPlan;
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, Segment};

#[test]
fn i_trims_clip_head_and_leaves_a_gap() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_in(&p, 1.0).unwrap();
    assert!(batch.desc.contains("trim in"), "{}", batch.desc);
    h.apply(&mut p, batch, 0).unwrap();
    // [Gap 1 @0..1] [Clip #1 [1..2) src 2..3] [Gap 1 @2..3] [Clip #2]
    let track = p.timeline.video_track().unwrap();
    assert!(
        matches!(&track.segments[0], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    let c = clip_by_id(&p, 1);
    assert_eq!(c.asset_in, Seconds::from_integer(2));
    assert_eq!(c.duration(), Seconds::from_integer(1));
    assert_eq!(clip_ids(&p), vec![1, 2]);
    assert_eq!(
        clip_by_id(&p, 2).duration(),
        Seconds::from_integer(2),
        "follower unmoved"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "end preserved");
    h.undo(&mut p).unwrap();
    assert_eq!(clip_by_id(&p, 1).asset_in, Seconds::from_integer(1));
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 3);
}

#[test]
fn o_trims_clip_tail_and_leaves_a_gap() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_out(&p, 4.0).unwrap(); // mid clip #2 [3..5)
    h.apply(&mut p, batch, 0).unwrap();
    let c = clip_by_id(&p, 2);
    assert_eq!(c.asset_out, Seconds::from_integer(1), "src 0..1");
    assert_eq!(c.duration(), Seconds::from_integer(1));
    // the trimmed material's gap sits AFTER the clip (index 3)
    let track = p.timeline.video_track().unwrap();
    assert!(
        matches!(&track.segments[3], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "end preserved");
    h.undo(&mut p).unwrap();
    assert_eq!(clip_by_id(&p, 2).asset_out, Seconds::from_integer(2));
}

#[test]
fn i_against_gap_grows_it_instead_of_splitting() {
    let mut p = fixture(); // [Clip #1] [Gap 1] [Clip #2 [3..5)]
    let mut h = History::default();
    let batch = trim_in(&p, 4.0).unwrap(); // 1s off clip #2's head
    h.apply(&mut p, batch, 0).unwrap();
    // no new segment: the existing gap absorbed the trimmed second
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 3);
    assert!(
        matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2))
    );
    let c = clip_by_id(&p, 2);
    assert_eq!(c.asset_in, Seconds::from_integer(1));
    assert_eq!(c.duration(), Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "end preserved");
    h.undo(&mut p).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert!(
        matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    assert_eq!(clip_by_id(&p, 2).asset_in, Seconds::from_integer(0));
}

#[test]
fn o_against_gap_grows_it_instead_of_splitting() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_out(&p, 1.0).unwrap(); // 1s off clip #1's tail
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 3);
    assert!(
        matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(2))
    );
    let c = clip_by_id(&p, 1);
    assert_eq!(c.asset_out, Seconds::from_integer(2));
    assert_eq!(p.timeline.end(), Seconds::from_integer(5), "end preserved");
    h.undo(&mut p).unwrap();
    assert_eq!(clip_by_id(&p, 1).asset_out, Seconds::from_integer(3));
}

#[test]
fn i_ripple_against_gap_leaves_no_gap_trace() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_in_ripple(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    // only the clip shortened: the neighboring gap is untouched
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 3);
    assert!(
        matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    assert_eq!(clip_by_id(&p, 2).duration(), Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(4), "shrunk by 1");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
}

#[test]
fn o_ripple_against_gap_leaves_no_gap_trace() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_out_ripple(&p, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 3);
    assert!(
        matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1))
    );
    assert_eq!(clip_by_id(&p, 1).duration(), Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(4), "shrunk by 1");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
}

#[test]
fn i_against_clip_still_inserts_a_gap() {
    // [Clip #1] [Clip #2], no gap between: trimming still splits.
    let mut p = fixture();
    p.timeline.video_track_mut().unwrap().segments.remove(1);
    let mut h = History::default();
    let batch = trim_in(&p, 3.5).unwrap(); // 1.5 off clip #2's head
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(track.segments.len(), 3);
    assert!(matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::new(3, 2)));
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 2);
}

#[test]
fn i_ripple_shrinks_and_slides_followers() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_in_ripple(&p, 1.5).unwrap(); // mid clip #1
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        clip_by_id(&p, 1).duration(),
        Seconds::new(1, 2),
        "head trimmed 1.5"
    );
    assert_eq!(
        clip_by_id(&p, 2).duration(),
        Seconds::from_integer(2),
        "source kept"
    );
    assert_eq!(p.timeline.end(), Seconds::new(7, 2), "shrunk by 1.5");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
}

#[test]
fn o_ripple_shrinks_and_slides_followers() {
    let mut p = fixture();
    let mut h = History::default();
    let batch = trim_out_ripple(&p, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_by_id(&p, 2).duration(), Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(4), "shrunk by 1");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
}

#[test]
fn i_on_gap_extends_prev_clip_tail() {
    let mut p = fixture(); // gap [2..3)
    let mut h = History::default();
    let batch = trim_in(&p, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let c = clip_by_id(&p, 1);
    assert_eq!(
        c.asset_out,
        Seconds::new(7, 2),
        "tail grew 0.5 into the gap"
    );
    // the region's remaining half stays a gap
    let track = p.timeline.video_track().unwrap();
    assert!(matches!(&track.segments[1], Segment::Gap(g) if g.duration == Seconds::new(1, 2)));
    h.undo(&mut p).unwrap();
    assert_eq!(clip_by_id(&p, 1).asset_out, Seconds::from_integer(3));
}

#[test]
fn o_on_gap_extends_next_clip_head() {
    let mut p = fixture();
    // clip #2's head needs source before its in-point: src 1..3
    p.timeline.video_track_mut().unwrap().segments[2] = Segment::Clip(Clip {
        id: 2,
        asset: 1,
        asset_in: Seconds::from_integer(1),
        asset_out: Seconds::from_integer(3),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut h = History::default();
    let batch = trim_out(&p, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let c = clip_by_id(&p, 2);
    assert_eq!(c.asset_in, Seconds::new(1, 2), "head grew 0.5 earlier");
    assert_eq!(c.duration(), Seconds::new(5, 2));
    h.undo(&mut p).unwrap();
    assert_eq!(clip_by_id(&p, 2).asset_in, Seconds::from_integer(1));
}

#[test]
fn o_on_gap_without_head_material_is_rejected() {
    let p = fixture(); // clip #2 src 0..2 — nothing before 0
    assert!(matches!(
        trim_out(&p, 2.5),
        Err(EditError::BeforeAsset { .. })
    ));
}

#[test]
fn o_on_trailing_gap_shortens_the_tail() {
    let mut p = fixture();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Gap(Gap {
            duration: Seconds::from_integer(3),
        })); // trailing [5..8)
    let mut h = History::default();
    let batch = trim_out(&p, 6.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert!(matches!(&track.segments[3], Segment::Gap(g) if g.duration == Seconds::new(3, 2)));
    assert_eq!(p.timeline.end(), Seconds::new(13, 2), "6.5");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));
}

#[test]
fn i_on_leading_gap_shortens_from_the_front() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    let mut h = History::default();
    let batch = trim_in(&p, 1.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let track = p.timeline.video_track().unwrap();
    assert!(matches!(&track.segments[0], Segment::Gap(g) if g.duration == Seconds::new(1, 2)));
    assert_eq!(
        p.timeline.end(),
        Seconds::new(5, 2),
        "everything slid left 1.5"
    );
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));
}

#[test]
fn ripple_gap_trims_shrink_without_growing_neighbours() {
    // [Clip #1 [0..2) src 1..3] [Gap 1 @2..3] [Clip #2 [3..5)]
    let mut p = fixture();
    let mut h = History::default();
    // In-edge at 2.5: remove 0.5 from the gap; clip #1 is untouched.
    let batch = ripple_gap_in(&p, 2.5).unwrap();
    assert_eq!(
        batch.sync,
        SyncPlan::new(Seconds::from_integer(2), Seconds::new(-1, 2)),
        "the in-edge plan removes the gap head [2, 2.5)"
    );
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        clip_by_id(&p, 1).duration(),
        Seconds::from_integer(2),
        "clip #1 intact"
    );
    assert!(
        matches!(&p.timeline.video_track().unwrap().segments[1], Segment::Gap(g) if g.duration == Seconds::new(1, 2))
    );
    assert_eq!(p.timeline.end(), Seconds::new(9, 2), "shrunk by 0.5");
    h.undo(&mut p).unwrap();
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
    // Out-edge at 2.5: same net shrink, from the back.
    let batch = ripple_gap_out(&p, 2.5).unwrap();
    assert_eq!(
        batch.sync,
        SyncPlan::new(Seconds::new(5, 2), Seconds::new(-1, 2)),
        "the out-edge plan removes the gap tail [2.5, 3)"
    );
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_by_id(&p, 1).duration(), Seconds::from_integer(2));
    assert_eq!(p.timeline.end(), Seconds::new(9, 2));
    // Not on a gap → NoGap; at the gap's start → nothing to remove.
    assert!(matches!(ripple_gap_in(&p, 0.5), Err(EditError::NoGap)));
    let fresh = fixture();
    assert!(matches!(
        ripple_gap_in(&fresh, 2.0),
        Err(EditError::NothingToTrim(_))
    ));
}

#[test]
fn delete_segment_leaves_a_gap_or_ripples() {
    // A plain clip delete leaves a gap (merged with the neighbour);
    // a ripple delete closes; a gap always ripples.
    let mut q = fixture();
    let mut h = History::default();
    let batch = delete_segment(&q, 0, false).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    assert_eq!(q.timeline.end(), Seconds::from_integer(5), "length held");
    assert!(
        matches!(&q.timeline.video_track().unwrap().segments[0], Segment::Gap(g) if g.duration == Seconds::from_integer(3))
    );
    h.undo(&mut q).unwrap();
    let batch = delete_segment(&q, 0, true).unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    assert_eq!(
        q.timeline.end(),
        Seconds::from_integer(3),
        "shrunk by clip #1"
    );
    assert!(matches!(
        &q.timeline.video_track().unwrap().segments[0],
        Segment::Gap(_)
    ));
}

/// The track as `(label, start, duration)` rows, so an assertion pins every
/// seam instead of a segment count.
fn shape(p: &Project) -> Vec<(String, Seconds, Seconds)> {
    let track = p.timeline.video_track().unwrap();
    let mut start = Seconds::from_integer(0);
    track
        .segments
        .iter()
        .map(|seg| {
            let label = match seg {
                Segment::Gap(_) => "gap".to_string(),
                Segment::Clip(c) => format!("clip #{}", c.id),
                Segment::Transition(t) => format!("blend #{}", t.id),
                Segment::Text(t) => format!("text #{}", t.id),
                Segment::Adjustment(a) => format!("adjustment #{}", a.id),
                Segment::Sequence(n) => format!("nested #{}", n.id),
            };
            let (at, dur) = (start, seg.duration());
            start += dur;
            (label, at, dur)
        })
        .collect()
}

#[test]
fn edge_trims_at_a_shared_cut_still_address_the_two_neighbours() {
    // [Gap 1 @0..1] [Clip #7 1..3] [Gap 1 @3..4] [Clip #9 4..6]
    // At t = 3 clip #7 ends and the gap starts: `i`/`I` address the clip,
    // `o`/`O` the gap — two different neighbours at one cut. The clip keeps
    // one frame (a trim never deletes a clip); the gap is still consumed. The
    // ids are deliberately offset from the segment indices (7 at 1, 9 at 3)
    // so an id-vs-index mix-up cannot pass by coincidence.
    let shared_cut = || {
        let mut p = Project::new();
        p.fps = Some(Seconds::new(30, 1));
        let (a, _) = p
            .add_asset("/media/red.mp4".into(), probe_report("10"))
            .expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
            Segment::Clip(Clip {
                id: 7,
                asset: a,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(2),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            }),
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
            Segment::Clip(Clip {
                id: 9,
                asset: a,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(2),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            }),
        ];
        p
    };
    let run = |out: bool, ripple: bool| {
        let mut p = shared_cut();
        let batch = trim_at_on(&p, 0, 3.0, out, ripple).expect("edge trim at a shared cut");
        let mut h = History::default();
        h.apply(&mut p, batch, 0).unwrap();
        p
    };
    let gap = |start: i64, dur: i64| {
        (
            "gap".to_string(),
            Seconds::from_integer(start),
            Seconds::from_integer(dur),
        )
    };
    let clip = |id: u32, start: i64, dur: i64| {
        (
            format!("clip #{id}"),
            Seconds::from_integer(start),
            Seconds::from_integer(dur),
        )
    };

    // `i`: clip #7 keeps its last frame; the trimmed head grows the leading
    // gap, and the followers stay put (the timeline length is unchanged).
    let i = run(false, false);
    assert_eq!(
        shape(&i),
        vec![
            (
                "gap".to_string(),
                Seconds::from_integer(0),
                Seconds::new(89, 30)
            ),
            (
                "clip #7".to_string(),
                Seconds::new(89, 30),
                Seconds::new(1, 30)
            ),
            gap(3, 1),
            clip(9, 4, 2),
        ],
        "`i` leaves clip #7 one frame, not a merged gap"
    );
    assert_eq!(i.timeline.end(), Seconds::from_integer(6), "length held");

    // `I`: the clip keeps one frame and the followers slide left by the
    // trimmed head (59 frames).
    let capital_i = run(false, true);
    assert_eq!(
        shape(&capital_i),
        vec![
            gap(0, 1),
            (
                "clip #7".to_string(),
                Seconds::from_integer(1),
                Seconds::new(1, 30)
            ),
            (
                "gap".to_string(),
                Seconds::new(31, 30),
                Seconds::from_integer(1)
            ),
            (
                "clip #9".to_string(),
                Seconds::new(61, 30),
                Seconds::from_integer(2)
            ),
        ],
        "`I` keeps clip #7's last frame and slides clip #9"
    );
    assert_eq!(
        capital_i.timeline.end(),
        Seconds::new(121, 30),
        "shrunk by 59 frames"
    );

    // `o`: the gap is the consumed segment; clip #9 slides onto the cut.
    let o = run(true, false);
    assert_eq!(
        shape(&o),
        vec![gap(0, 1), clip(7, 1, 2), clip(9, 3, 2)],
        "`o` consumes the gap, not clip #7"
    );
    let slid = clip_by_id(&o, 9);
    assert_eq!(
        slid.asset_in,
        Seconds::from_integer(0),
        "clip #9 slides onto the cut with its material untouched"
    );
    assert_eq!(
        slid.asset_out,
        Seconds::from_integer(2),
        "clip #9's out-point is untouched"
    );
    assert_eq!(o.timeline.end(), Seconds::from_integer(5), "shrunk by 1");

    // `O`: a gap delete is inherently a ripple, so the flag changes nothing.
    let capital_o = run(true, true);
    assert_eq!(
        shape(&capital_o),
        vec![gap(0, 1), clip(7, 1, 2), clip(9, 3, 2)],
        "a gap delete ripples under either case"
    );
    assert_eq!(shape(&capital_o), shape(&o), "`O` equals `o` here");
    assert_eq!(
        clip_by_id(&capital_o, 9).asset_in,
        Seconds::from_integer(0),
        "`O` slides clip #9 with its material untouched"
    );
    assert_eq!(
        clip_by_id(&capital_o, 9).asset_out,
        Seconds::from_integer(2),
        "`O` leaves clip #9's out-point alone"
    );
    assert_eq!(
        capital_o.timeline.end(),
        Seconds::from_integer(5),
        "`O` shrunk by 1"
    );
}

/// [Clip #7 0..2] [Clip #9 2..4], same asset, 30 fps.
fn two_clips() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::clip(7, a, 0, 2),
        crate::testing::clip(9, a, 0, 2),
    ];
    p
}

fn row(label: &str, start: Seconds, dur: Seconds) -> (String, Seconds, Seconds) {
    (label.to_string(), start, dur)
}

#[test]
fn a_trim_at_a_clips_opposite_edge_keeps_one_frame() {
    // `o` at the clip's own start used to delete it; it now keeps its first
    // visible frame and leaves the rest as a gap.
    let mut p = two_clips();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 0.0, true, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row("clip #7", Seconds::from_integer(0), Seconds::new(1, 30)),
            row("gap", Seconds::new(1, 30), Seconds::new(59, 30)),
            row(
                "clip #9",
                Seconds::from_integer(2),
                Seconds::from_integer(2)
            ),
        ],
        "clip #7 keeps one frame, the rest becomes a gap"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(4), "length held");

    // The ripple form closes the gap: the followers slide left by 59 frames.
    let mut p = two_clips();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 0.0, true, true).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row("clip #7", Seconds::from_integer(0), Seconds::new(1, 30)),
            row("clip #9", Seconds::new(1, 30), Seconds::from_integer(2)),
        ],
        "the ripple form leaves no gap"
    );
    assert_eq!(
        p.timeline.end(),
        Seconds::new(61, 30),
        "shrunk by the trimmed 59 frames"
    );
}

#[test]
fn a_leading_clip_trimmed_in_keeps_its_last_frame() {
    // `i` at the leading clip's end: the trimmed head becomes a new leading
    // gap (there is no previous gap to grow).
    let mut p = two_clips();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 2.0, false, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row("gap", Seconds::from_integer(0), Seconds::new(59, 30)),
            row("clip #7", Seconds::new(59, 30), Seconds::new(1, 30)),
            row(
                "clip #9",
                Seconds::from_integer(2),
                Seconds::from_integer(2)
            ),
        ],
        "clip #7 keeps its last frame"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));
}

#[test]
fn a_trailing_clip_trimmed_out_keeps_its_first_frame() {
    // `o` at the trailing clip's start: the trimmed tail becomes a trailing
    // gap.
    let mut p = two_clips();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 2.0, true, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row(
                "clip #7",
                Seconds::from_integer(0),
                Seconds::from_integer(2)
            ),
            row("clip #9", Seconds::from_integer(2), Seconds::new(1, 30)),
            row("gap", Seconds::new(61, 30), Seconds::new(59, 30)),
        ],
        "clip #9 keeps its first frame"
    );
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));
}

#[test]
fn a_speed_retimed_clip_keeps_one_frame_of_source() {
    // 2x means one timeline frame is two source frames.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(2),
        effects: Vec::new(),
        link: None,
    })];
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 0.0, true, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let c = clip_by_id(&p, 7);
    assert_eq!(c.duration(), Seconds::new(1, 30), "one timeline frame");
    assert_eq!(
        c.asset_out,
        Seconds::new(1, 15),
        "which is two source frames at 2x"
    );
}

#[test]
fn adjacent_gaps_trim_as_one_region() {
    // [Gap 1][Gap 1][Clip #7 2..4][Clip #9 4..6]: adjacent gaps read as one
    // two-second gap region.
    let project = || {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let (a, _) = p
            .add_asset("/media/red.mp4".into(), probe_report("10"))
            .expect("asset");
        p.timeline.video_track_mut().unwrap().segments = vec![
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
            Segment::Clip(Clip {
                id: 7,
                asset: a,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(2),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            }),
            Segment::Clip(Clip {
                id: 9,
                asset: a,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(2),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
                link: None,
            }),
        ];
        p
    };

    // `i` at the region's end consumes both gap fragments, like one Gap 2.
    let mut p = project();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 2.0, false, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row(
                "clip #7",
                Seconds::from_integer(0),
                Seconds::from_integer(2)
            ),
            row(
                "clip #9",
                Seconds::from_integer(2),
                Seconds::from_integer(2)
            ),
        ]
    );

    // An internal gap seam trims the region (leaves one 1 s gap), not one
    // fragment's edge.
    let mut p = project();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 1.0, false, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row("gap", Seconds::from_integer(0), Seconds::from_integer(1)),
            row(
                "clip #7",
                Seconds::from_integer(1),
                Seconds::from_integer(2)
            ),
            row(
                "clip #9",
                Seconds::from_integer(3),
                Seconds::from_integer(2)
            ),
        ]
    );

    // Trimming clip #7's head grows the whole preceding gap region and
    // coalesces it with the adjacent fragment.
    let mut p = project();
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 3.0, false, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        shape(&p),
        vec![
            row("gap", Seconds::from_integer(0), Seconds::from_integer(3)),
            row(
                "clip #7",
                Seconds::from_integer(3),
                Seconds::from_integer(1)
            ),
            row(
                "clip #9",
                Seconds::from_integer(4),
                Seconds::from_integer(2)
            ),
        ]
    );
}

#[test]
fn a_one_frame_clip_cannot_be_trimmed_at_its_opposite_edge() {
    // There is no frame left to give: a trim here is a no-op, never a delete.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 30),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    for (out, at) in [(true, 0.0), (false, 1.0 / 30.0)] {
        assert!(
            matches!(
                trim_at_on(&p, 0, at, out, false),
                Err(EditError::NothingToTrim(_))
            ),
            "out={out} at {at} refuses instead of deleting"
        );
    }
    assert_eq!(clip_by_id(&p, 7).duration(), Seconds::new(1, 30));
}
