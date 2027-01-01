//! Full-fade ownership and transition sides through extend/delete boundaries.

use super::*;
use crate::timeline::{Clip, Effect, Gap, Segment, TransitionKind, TransitionSource};

fn clip(id: u32, asset: u32, in_: i64, out: i64) -> Segment {
    Segment::Clip(Clip {
        id,
        asset,
        asset_in: Seconds::from_integer(in_),
        asset_out: Seconds::from_integer(out),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

fn transition(p: &Project, index: usize) -> crate::timeline::Transition {
    match &p.timeline.video_track().unwrap().segments[index] {
        Segment::Transition(t) => t.clone(),
        other => panic!("expected a transition at {index}, got {other:?}"),
    }
}

#[test]
fn absorbing_a_clip_into_a_straddled_blend_keeps_the_side_valid() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(1, a, 0, 2),
        clip(2, a, 0, 3),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    // The gap grows over clip #1 and straddles the blend; its absorbed clip
    // side must become black against the gap, not dangle toward a missing clip.
    let batch = extend_gap_tail_on(&p, 0, 0, 2.5, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    match &segs[..] {
        [Segment::Gap(g), Segment::Transition(t), Segment::Clip(c)] => {
            assert_eq!(g.duration, Seconds::new(5, 2));
            assert_eq!(t.dur, Seconds::new(1, 2));
            assert!(matches!(t.a, TransitionSource::Black), "{t:?}");
            assert!(matches!(t.b, TransitionSource::Clip { .. }), "{t:?}");
            assert_eq!(c.id, 2);
            assert_eq!(c.asset_in, Seconds::from_integer(1));
        }
        other => panic!("expected gap/blend/clip, got {other:?}"),
    }
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn absorbing_a_clip_into_a_straddled_blend_refuses_a_dangling_side() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, a, 0, 3), clip(2, a, 0, 2), clip(3, a, 0, 2)];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        5.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let before = p.clone();

    // Clip #1 absorbs clip #2 and straddles the blend formerly owned by #2/#3;
    // the blend's outgoing side cannot remain attached to the removed clip.
    let error = absorb_outward_on(&p, 0, 1, false, 4.5).unwrap_err();
    assert!(
        matches!(error, EditError::BlendNoHandle { .. }),
        "{error:?}"
    );
    assert_eq!(without_revision(&p), without_revision(&before));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

fn setup_owned_head_fade() -> Project {
    let mut p = clip_pair();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(2, a, 0, 2),
        clip(3, a, 1, 3),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        1.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    p
}

fn setup_owned_tail_fade() -> Project {
    let mut p = clip_pair();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, a, 0, 2),
        clip(2, a, 0, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        4.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    p
}

#[test]
fn trimming_beside_an_owned_fade_leaves_it_untouched() {
    // Head fade `[gap][owned fade][clip #3]`: trimming #3's head is beside
    // the owned span, so it must open a gap instead of stretching the fade.
    let mut p = setup_owned_head_fade();
    let owned = transition(&p, 1);
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 4.0, false, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        transition(&p, 1),
        owned,
        "trimming beside the fade left it alone"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    // Tail fade `[clip #1][owned fade][gap]`: the mirror trim-out.
    let mut p = setup_owned_tail_fade();
    let owned = transition(&p, 1);
    let mut h = History::default();
    let batch = trim_at_on(&p, 0, 1.0, true, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        transition(&p, 2),
        owned,
        "trimming beside the fade left it alone"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn extending_beside_an_owned_fade_leaves_it_untouched() {
    // Head fade: extend #3's head while it borders the owned span directly.
    let mut p = setup_owned_head_fade();
    let owned = transition(&p, 1);
    let mut h = History::default();
    let batch = extend_edge_on(&p, 0, 3, true, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        transition(&p, 1),
        owned,
        "extending beside the fade left it alone"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    // Tail fade: extend #1's tail while it borders the owned span directly.
    let mut p = setup_owned_tail_fade();
    let owned = transition(&p, 1);
    let mut h = History::default();
    let batch = extend_edge_on(&p, 0, 1, false, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        transition(&p, 1),
        owned,
        "extending beside the fade left it alone"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn absorbing_a_clip_from_the_right_refuses_a_dangling_blend_side() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments =
        vec![clip(1, a, 0, 2), clip(2, a, 0, 2), clip(3, a, 3, 5)];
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
    let before = p.clone();

    // Clip #3 grows its head into the blend after covering clip #2; the
    // blend's incoming side cannot dangle toward the removed clip.
    let error = absorb_outward_on(&p, 0, 3, true, 1.5).unwrap_err();
    assert!(
        matches!(error, EditError::BlendNoHandle { .. }),
        "{error:?}"
    );
    assert_eq!(without_revision(&p), without_revision(&before));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn absorbing_a_clip_or_gap_across_an_owned_fade_is_refused() {
    let refused = |p: &Project, result: Result<Batch, EditError>| {
        let err = result.expect_err("an owned full-fade span must not be absorbed");
        assert!(matches!(err, EditError::TransitionOnlySpan), "{err:?}");
        assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    };

    // Tail fade: clip #1 extending its tail and the gap extending its head
    // both straddle the owned fade instead of truncating clip #2.
    let p = setup_owned_tail_fade();
    let before = p.clone();
    refused(&p, absorb_outward_on(&p, 0, 1, false, 3.5));
    assert_eq!(without_revision(&p), without_revision(&before));
    refused(&p, extend_gap_head_on(&p, 0, 2, 3.5, false));
    assert_eq!(without_revision(&p), without_revision(&before));

    // Head fade: the gap tail and clip #3 head are the symmetric pair.
    let p = setup_owned_head_fade();
    let before = p.clone();
    refused(&p, extend_gap_tail_on(&p, 0, 0, 2.0, false));
    assert_eq!(without_revision(&p), without_revision(&before));
    refused(&p, absorb_outward_on(&p, 0, 3, true, 2.0));
    assert_eq!(without_revision(&p), without_revision(&before));
}

#[test]
fn absorbing_a_gap_from_the_right_turns_the_straddled_side_black() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, a, 0, 2),
        clip(2, a, 0, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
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

    // The gap grows its head over clip #2 and straddles the blend; the
    // blend's incoming side must become black against the gap.
    let batch = extend_gap_head_on(&p, 0, 3, 1.5, false).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    match &segs[..] {
        [Segment::Clip(c), Segment::Transition(t), Segment::Gap(g)] => {
            assert_eq!(c.id, 1);
            assert_eq!(t.dur, Seconds::new(1, 2));
            assert!(matches!(t.a, TransitionSource::Clip { .. }), "{t:?}");
            assert!(matches!(t.b, TransitionSource::Black), "{t:?}");
            assert_eq!(g.duration, Seconds::new(5, 2));
        }
        other => panic!("expected clip/blend/gap, got {other:?}"),
    }
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn deleting_a_gap_beside_a_transition_merges_restored_clip_halves() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, a, 0, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(2, a, 2, 4),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();

    // Deleting the gap removes its adjacent blend too; restoring clip #2's
    // head makes it contiguous with clip #1 again, so the seam folds into one.
    let batch = delete_under_on(&p, 0, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let [Segment::Clip(c)] = &segs[..] else {
        panic!("expected one merged clip, got {segs:?}");
    };
    assert_eq!(c.id, 1);
    assert_eq!(c.asset_in, Seconds::from_integer(0));
    assert_eq!(c.asset_out, Seconds::from_integer(4));
    assert_eq!(p.timeline.end(), Seconds::from_integer(4));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn deleting_a_live_clip_beside_an_owned_fade_restores_the_consumed_clip() {
    let setup_head = || {
        let mut p = clip_pair();
        let a = p.media[0].id;
        p.timeline.video_track_mut().unwrap().segments = vec![
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
            clip(2, a, 0, 2),
            clip(3, a, 0, 2),
        ];
        let mut h = History::default();
        let batch = add_transition_on(
            &p,
            0,
            1.0,
            TransitionKind::FadeBlack,
            Seconds::from_integer(2),
        )
        .unwrap();
        h.apply(&mut p, batch, 0).unwrap();
        p
    };
    let setup_tail = || {
        let mut p = clip_pair();
        let a = p.media[0].id;
        p.timeline.video_track_mut().unwrap().segments = vec![
            clip(1, a, 0, 2),
            clip(2, a, 0, 2),
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        ];
        let mut h = History::default();
        let batch = add_transition_on(
            &p,
            0,
            4.0,
            TransitionKind::FadeBlack,
            Seconds::from_integer(2),
        )
        .unwrap();
        h.apply(&mut p, batch, 0).unwrap();
        p
    };

    // Head fade `[gap][owned fade #2][clip #3]`: deleting #3 restores #2 and
    // leaves #3's span as the gap.
    let mut p = setup_head();
    let mut h = History::default();
    let batch = delete_under_on(&p, 0, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let [
        Segment::Gap(left),
        Segment::Clip(restored),
        Segment::Gap(right),
    ] = &segs[..]
    else {
        panic!("expected gap/clip#2/gap, got {segs:?}");
    };
    assert_eq!(left.duration, Seconds::from_integer(1));
    assert_eq!(restored.id, 2);
    assert_eq!(restored.asset_in, Seconds::from_integer(0));
    assert_eq!(restored.asset_out, Seconds::from_integer(2));
    assert_eq!(right.duration, Seconds::from_integer(2));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    // Ripple delete of the same neighbour keeps the restored clip and ripples
    // the deleted clip's span away.
    let mut p = setup_head();
    let mut h = History::default();
    let batch = delete_ripple_on(&p, 0, 4.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let [Segment::Gap(left), Segment::Clip(restored)] = &segs[..] else {
        panic!("expected gap/clip#2, got {segs:?}");
    };
    assert_eq!(left.duration, Seconds::from_integer(1));
    assert_eq!(restored.id, 2);
    assert_eq!(p.timeline.end(), Seconds::from_integer(3));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    // Tail fade `[clip #1][owned fade #2][gap]`: deleting #1 restores #2 and
    // leaves #1's span as the leading gap.
    let mut p = setup_tail();
    let mut h = History::default();
    let batch = delete_under_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let [
        Segment::Gap(left),
        Segment::Clip(restored),
        Segment::Gap(right),
    ] = &segs[..]
    else {
        panic!("expected gap/clip#2/gap, got {segs:?}");
    };
    assert_eq!(left.duration, Seconds::from_integer(2));
    assert_eq!(restored.id, 2);
    assert_eq!(restored.asset_in, Seconds::from_integer(0));
    assert_eq!(right.duration, Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(5));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    // Ripple delete of #1 in the tail orientation mirrors the head case.
    let mut p = setup_tail();
    let mut h = History::default();
    let batch = delete_ripple_on(&p, 0, 1.0).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    let [Segment::Clip(restored), Segment::Gap(gap)] = &segs[..] else {
        panic!("expected clip#2/gap, got {segs:?}");
    };
    assert_eq!(restored.id, 2);
    assert_eq!(gap.duration, Seconds::from_integer(1));
    assert_eq!(p.timeline.end(), Seconds::from_integer(3));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn speed_change_on_a_live_neighbour_leaves_an_owned_fade_untouched() {
    // Contiguous split sources make the owned fade's side source edge line up
    // with the live neighbour's edge; ownership must still keep them apart.
    let setup_tail = || {
        let mut p = clip_pair();
        let a = p.media[0].id;
        p.timeline.video_track_mut().unwrap().segments = vec![
            clip(1, a, 0, 2),
            clip(2, a, 2, 4),
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
        ];
        let mut h = History::default();
        let batch = add_transition_on(
            &p,
            0,
            4.0,
            TransitionKind::FadeBlack,
            Seconds::from_integer(2),
        )
        .unwrap();
        h.apply(&mut p, batch, 0).unwrap();
        p
    };
    let setup_head = || {
        let mut p = clip_pair();
        let a = p.media[0].id;
        p.timeline.video_track_mut().unwrap().segments = vec![
            Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            }),
            clip(2, a, 0, 2),
            clip(3, a, 2, 4),
        ];
        let mut h = History::default();
        let batch = add_transition_on(
            &p,
            0,
            1.0,
            TransitionKind::FadeBlack,
            Seconds::from_integer(2),
        )
        .unwrap();
        h.apply(&mut p, batch, 0).unwrap();
        p
    };

    for (mut p, live) in [(setup_tail(), 1), (setup_head(), 3)] {
        let owned = transition(&p, 1);
        let mut h = History::default();
        let batch = set_speed(&p, live, Seconds::from_integer(2)).unwrap();
        assert!(
            !batch.desc.contains("transition side(s) retimed"),
            "{}",
            batch.desc
        );
        h.apply(&mut p, batch, 0).unwrap();
        assert_eq!(
            transition(&p, 1),
            owned,
            "speed on the live neighbour must not retime the owned side"
        );
        assert_eq!(clip_by_id(&p, live).speed, Seconds::from_integer(2));
        assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    }
}

#[test]
fn effect_edit_on_a_live_neighbour_leaves_an_owned_fade_untouched() {
    let mut p = clip_pair();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, a, 0, 2),
        clip(2, a, 2, 4),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        4.0,
        TransitionKind::FadeBlack,
        Seconds::from_integer(2),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let owned = transition(&p, 1);

    let batch = add_effect_on(&p, 0, 1, Effect::eq(0.2, 1.0, 1.0)).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert_eq!(
        transition(&p, 1),
        owned,
        "effects on the live neighbour must not sync into the owned side"
    );
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

#[test]
fn saved_effect_side_is_kept_when_a_clip_is_absorbed_into_a_blend() {
    // The side's static effects mirror its clip; reconciling against the
    // surviving grower clip must not treat equal static effects as mismatch.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let mut first = clip(1, a, 0, 3);
    if let Segment::Clip(c) = &mut first {
        c.effects = vec![Effect::eq(0.2, 1.0, 1.0)];
    }
    let mut second = clip(2, a, 0, 3);
    if let Segment::Clip(c) = &mut second {
        c.effects = vec![Effect::eq(0.2, 1.0, 1.0)];
    }
    p.timeline.video_track_mut().unwrap().segments = vec![first, second];
    let mut h = History::default();
    let batch = add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = absorb_outward_on(&p, 0, 1, false, 2.5).unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}

fn transition_edge_grow_fixture() -> Project {
    use crate::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    let side = |src_in: i64, src_out: i64| TransitionSource::Clip {
        asset: a,
        src_in: Seconds::from_integer(src_in),
        src_out: Seconds::from_integer(src_out),
        effects: Vec::new(),
        owner: None,
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, a, 0, 2),
        Segment::Transition(Transition {
            id: 4,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: side(2, 3),
            b: side(0, 1),
        }),
        clip(2, a, 1, 2),
        Segment::Transition(Transition {
            id: 5,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: side(2, 3),
            b: side(0, 1),
        }),
        clip(3, a, 1, 3),
    ];
    p
}

#[test]
fn destructive_grow_ending_at_a_transition_edge_refuses_or_reconciles() {
    // Clip tail grows to the start of transition #5; its side-a handle is
    // anchored to the absorbed clip, not the grower, so the edit refuses.
    let p = transition_edge_grow_fixture();
    let before = p.clone();
    let err = absorb_outward_on(&p, 0, 1, false, 4.0).unwrap_err();
    assert!(matches!(err, EditError::BlendNoHandle { .. }), "{err:?}");
    assert_eq!(without_revision(&p), without_revision(&before));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    // A gap tail growing exactly to a clip-clip blend turns its outgoing
    // side black instead of leaving it dangling.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        clip(11, a, 0, 1),
        Segment::Transition(crate::timeline::Transition {
            id: 12,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        clip(13, a, 1, 2),
    ];
    let batch = extend_gap_tail_on(&p, 0, 0, 2.0, false).expect("gap reconciles blend");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    match &p.timeline.video_track().unwrap().segments[..] {
        [Segment::Gap(g), Segment::Transition(tr), Segment::Clip(_)] => {
            assert_eq!(g.duration, Seconds::from_integer(2));
            assert!(matches!(tr.a, TransitionSource::Black), "{tr:?}");
        }
        other => panic!("expected gap/blend/clip, got {other:?}"),
    }

    // Gap head growing exactly to a blend's end turns its incoming side black.
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(21, a, 0, 1),
        Segment::Transition(crate::timeline::Transition {
            id: 22,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(1),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        clip(23, a, 1, 2),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let batch = extend_gap_head_on(&p, 0, 3, 2.0, false).expect("gap head reconciles blend");
    let mut h = History::default();
    h.apply(&mut p, batch, 0).unwrap();
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    match &p.timeline.video_track().unwrap().segments[..] {
        [Segment::Clip(_), Segment::Transition(tr), Segment::Gap(g)] => {
            assert_eq!(g.duration, Seconds::from_integer(2));
            assert!(matches!(tr.b, TransitionSource::Black), "{tr:?}");
        }
        other => panic!("expected clip/blend/gap, got {other:?}"),
    }
}

#[test]
fn boundary_grow_into_a_gap_crossing_blend_refuses_without_breaking_invariants() {
    use crate::timeline::{Transition, TransitionKind, TransitionSource};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            1,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(3),
        )),
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(3),
                src_out: Seconds::from_integer(4),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::from_integer(2),
                src_out: Seconds::from_integer(3),
                effects: Vec::new(),
                owner: None,
            },
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            3,
            a,
            Seconds::from_integer(3),
            Seconds::from_integer(5),
        )),
    ];
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    let before = p.clone();
    let result = extend_gap_tail_on(&p, 0, 0, 4.0, false);
    assert!(
        result.is_err(),
        "growing across clip #1 would leave the gap-crossing blend dangling"
    );
    assert_eq!(without_revision(&p), without_revision(&before));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
}
