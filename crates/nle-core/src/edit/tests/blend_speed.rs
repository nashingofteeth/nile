use super::*;
use crate::time::Seconds;
use crate::timeline::{Clip, Segment, TransitionKind};

/// The probe's 1 s clip + 1 s blend at 200%: the blend gives everything but
/// one frame back to the clip, and the other neighbour reclaims its side.
#[test]
fn speed_shrinks_a_blend_to_keep_the_clip_visible() {
    // A src 0..2 becomes A' 0..1 + a 1 s blend at the 2.0 cut; B' src 1..2.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![clip(1, 0, 2), clip(2, 0, 2)];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(clip_by_id(&p, 1).duration(), Seconds::from_integer(1));

    let batch = set_speed(&p, 1, Seconds::from_integer(2)).unwrap();
    let mut q = p.clone();
    h.apply(&mut q, batch, 0).unwrap();
    let c = clip_by_id(&q, 1);
    assert_eq!(
        (c.speed, c.duration()),
        (2.into(), Seconds::new(29, 30)),
        "the clip keeps 29 frames; one belongs to the blend"
    );
    let Segment::Transition(t) = &q.timeline.video_track().unwrap().segments[1] else {
        panic!("expected the blend")
    };
    assert_eq!(t.dur, Seconds::new(1, 30), "shrunk to one frame");
    assert_eq!(side_rate(&q, 1, true), 2.into(), "the retimed side");
    assert_eq!(side_rate(&q, 1, false), 1.into(), "the neighbour keeps 1x");
    assert_eq!(
        clip_by_id(&q, 2).duration(),
        Seconds::new(59, 30),
        "the neighbour reclaimed its handle"
    );
    assert_eq!(
        q.timeline.end(),
        p.timeline.end() - Seconds::new(1, 30),
        "only the freed frame leaves the track"
    );
}

/// A blend already at one frame cannot shrink further; a 2 s clip at 200%
/// still keeps 29 frames, and the side plays at the new rate.
#[test]
fn speed_keeps_a_one_frame_blend_at_one_frame() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let mut h = History::default();
    let batch =
        add_transition_on(&p, 0, 2.0, TransitionKind::FadeBlack, Seconds::new(1, 30)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    let batch = set_speed(&p, 1, Seconds::from_integer(2)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let Segment::Transition(t) = &segs[1] else {
        panic!("expected the fade")
    };
    assert_eq!(t.dur, Seconds::new(1, 30), "already one frame; untouched");
    assert_eq!(side_rate(&p, 1, true), 2.into());
    assert_eq!(clip_by_id(&p, 1).duration(), Seconds::new(29, 30));
}

/// When even a one-frame blend leaves the clip no frame, the refusal names
/// the blend instead of corrupting the span.
#[test]
fn speed_refuses_when_even_a_one_frame_blend_cannot_fit() {
    // A 2-frame clip with a 1-frame fade to black: at 2x the whole
    // contribution is one frame, which cannot hold both the blend and the
    // clip.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(2, 30),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        2.0 / 30.0,
        TransitionKind::FadeBlack,
        Seconds::new(1, 30),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let transition_id = match &p.timeline.video_track().unwrap().segments[1] {
        Segment::Transition(t) => t.id,
        s => panic!("expected the fade, got {s:?}"),
    };
    assert!(matches!(
        set_speed(&p, 1, Seconds::from_integer(2)),
        Err(EditError::SpeedBlend { clip: 1, id }) if id == transition_id
    ));
    assert_eq!(
        clip_by_id(&p, 1).speed,
        Seconds::from_integer(1),
        "a refusal leaves the project untouched"
    );
}
