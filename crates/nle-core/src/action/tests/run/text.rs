//! Text segments through the action catalog: add/edit, trims, typed refusals
//! and one-entry undo.

use super::*;
use crate::timeline::{Rgb, TextAlign, TextPosition, TextSegment, TextStyle};

fn style() -> TextStyle {
    TextStyle {
        size_pct: 12,
        color: Rgb { r: 255, g: 0, b: 0 },
        background: Some(Rgb { r: 0, g: 0, b: 0 }),
        box_color: None,
        align: TextAlign::Left,
        position: TextPosition::Bottom,
        font: Some("/tmp/font.ttf".into()),
    }
}

fn text_segments(p: &Project) -> Vec<TextSegment> {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|s| match s {
            Segment::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn add(at: f64, len: crate::TextLen, text: &str) -> Action {
    Action::AddText {
        track: 0,
        at,
        len,
        text: text.into(),
        style: style(),
    }
}

#[test]
fn add_text_ripples_in_with_a_fresh_id_and_undoes_in_one_step() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(2.0, crate::TextLen::Frames(30), "Hello"),
        2.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    let texts = text_segments(&p);
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].text, "Hello");
    assert_eq!(texts[0].duration, Seconds::from_integer(1));
    assert_eq!(texts[0].style, style());
    assert_eq!(texts[0].id, 3, "fresh id after clips #1 and #2");
    // 2.0 s sits inside clip #1 (1..4): the clip split around the text, so
    // the track grew by the text's 1 s.
    assert_eq!(p.timeline.end(), Seconds::from_integer(9));

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert!(text_segments(&p).is_empty());
    assert_eq!(p.timeline.end(), Seconds::from_integer(8));
    let _ = run_action(&mut p, &mut h, &mut reg, &Action::Redo, 0.0).unwrap();
    assert_eq!(text_segments(&p).len(), 1);
}

#[test]
fn add_text_refusals_leave_the_project_unchanged() {
    let mut p = fixture();
    let before = p.clone();
    let mut reg = None;
    let mut h = History::default();
    // An audio track has no picture for text.
    let mut audio = fixture();
    audio.timeline.add_track(TrackKind::Audio);
    let err = run_action(
        &mut audio,
        &mut h,
        &mut reg,
        &Action::AddText {
            track: 1,
            at: 0.0,
            len: crate::TextLen::Frames(30),
            text: "Hi".into(),
            style: TextStyle::default(),
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::TextNeedsVideo), "{err:?}");
    // Empty, control-character and oversized text are refused typed.
    let mut long = "a".repeat(crate::timeline::MAX_TEXT_BYTES + 1);
    long.push('b');
    for bad in ["", "a\u{0007}b", long.as_str()] {
        let err = run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::AddText {
                track: 0,
                at: 2.0,
                len: crate::TextLen::Frames(30),
                text: bad.into(),
                style: TextStyle::default(),
            },
            2.0,
        )
        .unwrap_err();
        assert!(matches!(err, EditError::InvalidText(_)), "{bad:?}: {err:?}");
    }
    // A zero-length text is refused at action level.
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &add(2.0, crate::TextLen::Frames(0), "Hi"),
            2.0
        ),
        Err(EditError::InvalidText(_))
    ));
    // Out-of-range size is refused.
    let mut huge = style();
    huge.size_pct = 101;
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::AddText {
                track: 0,
                at: 2.0,
                len: crate::TextLen::Frames(30),
                text: "Hi".into(),
                style: huge,
            },
            2.0,
        ),
        Err(EditError::InvalidText(_))
    ));
    assert_eq!(p.timeline, before.timeline);
}

#[test]
fn set_text_edits_content_and_style_by_id_and_by_position() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(0.0, crate::TextLen::Seconds(2.0), "Old"),
        0.0,
    )
    .unwrap();
    let id = text_segments(&p)[0].id;
    let new_style = TextStyle {
        size_pct: 20,
        color: Rgb { r: 0, g: 255, b: 0 },
        ..TextStyle::default()
    };
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetText {
            track: 0,
            target: Target::Clip(id),
            text: "New".into(),
            style: new_style.clone(),
        },
        0.0,
    )
    .unwrap();
    let t = &text_segments(&p)[0];
    assert_eq!((t.id, t.text.as_str()), (id, "New"));
    assert_eq!(t.style, new_style);
    assert_eq!(t.duration, Seconds::from_integer(2));

    // The text sits at 0..2; a position target inside it resolves it.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetText {
            track: 0,
            target: Target::At(1.0),
            text: "Newer".into(),
            style: new_style.clone(),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(text_segments(&p)[0].text, "Newer");
    // A later clip is not text.
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::SetText {
                track: 0,
                target: Target::At(3.0),
                text: "x".into(),
                style: TextStyle::default(),
            },
            0.0,
        ),
        Err(EditError::NoText)
    ));
    // Undo restores the previous text in one step.
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(text_segments(&p)[0].text, "New");
}

#[test]
fn text_trim_clamps_to_one_frame_and_ripples_like_a_clip() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(0.0, crate::TextLen::Seconds(2.0), "T"),
        0.0,
    )
    .unwrap();
    let id = text_segments(&p)[0].id;
    // Leave-gap trim of the out-edge to 1.5 s: the text shortens and a gap
    // takes its tail.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: 1.5,
            ripple: false,
            target: Some(crate::TrimTarget::Clip(id)),
        },
        1.5,
    )
    .unwrap();
    assert_eq!(text_segments(&p)[0].duration, Seconds::new(3, 2));

    // Ripple trim to one frame: the text holds exactly one frame.
    let frame_at = crate::time::secs_f64(&Seconds::new(1, 30));
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: frame_at,
            ripple: true,
            target: Some(crate::TrimTarget::Clip(id)),
        },
        frame_at,
    )
    .unwrap();
    assert_eq!(text_segments(&p)[0].duration, Seconds::new(1, 30));
    // A one-frame text cannot be trimmed shorter.
    assert!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::TrimOut {
                track: 0,
                at: frame_at / 2.0,
                ripple: true,
                target: Some(crate::TrimTarget::Clip(id)),
            },
            frame_at,
        )
        .is_err()
    );
}

#[test]
fn split_speed_effects_and_transitions_refuse_a_text_typed() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(0.0, crate::TextLen::Seconds(2.0), "T"),
        0.0,
    )
    .unwrap();
    let id = text_segments(&p)[0].id;
    let before = p.clone();
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::Split { track: 0, at: 1.0 },
            1.0
        ),
        Err(EditError::TextSplit)
    ));
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::SetSpeed {
                track: 0,
                clip: id,
                rate: Seconds::from_integer(2),
            },
            0.0
        ),
        Err(EditError::TextSpeed)
    ));
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::AddEffect {
                track: 0,
                clip: id,
                effect: Effect::eq(0.0, 1.0, 1.0),
                index: None,
            },
            0.0
        ),
        Err(EditError::TextEffects)
    ));
    // A transition at the text's far edge refuses instead of blending it.
    assert!(matches!(
        edit::add_transition(
            &p,
            0,
            2.0,
            TransitionKind::Dissolve,
            Seconds::from_integer(1)
        ),
        Err(EditError::TextTransition)
    ));
    assert_eq!(p.timeline, before.timeline);
}

#[test]
fn text_added_to_the_base_track_syncs_other_tracks() {
    let mut p = fixture();
    let a = p.media[0].id;
    let overlay = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[overlay].segments = vec![Segment::Clip(Clip::new(
        10,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(3),
    ))];
    let mut reg = None;
    let mut h = History::default();
    // Adding a 1 s text at the base track's start grows the base by 1 s; the
    // synced overlay takes a matching 1 s gap so its clip keeps its source
    // alignment.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(0.0, crate::TextLen::Frames(30), "T"),
        0.0,
    )
    .unwrap();
    let overlay_track = &p.timeline.tracks[overlay];
    assert!(
        matches!(overlay_track.segments.first(), Some(Segment::Gap(g)) if g.duration == Seconds::from_integer(1)),
        "{:?}",
        overlay_track.segments
    );
    let clip_start = overlay_track
        .segments
        .iter()
        .position(|s| matches!(s, Segment::Clip(c) if c.id == 10))
        .map(|i| overlay_track.start_of(i));
    assert_eq!(clip_start, Some(Seconds::from_integer(1)));
}

#[test]
fn sub_frame_text_paste_is_refused_typed() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let before = p.timeline.clone();
    let paste = |duration: Seconds| Action::Paste {
        track: 0,
        at: 2.0,
        ripple: true,
        segment: Some(Segment::Text(TextSegment {
            id: 0,
            duration,
            text: "Hi".into(),
            style: TextStyle::default(),
        })),
    };
    let err = run_action(&mut p, &mut h, &mut reg, &paste(Seconds::new(1, 60)), 2.0).unwrap_err();
    assert!(
        matches!(err, EditError::InvalidText(ref why) if why.contains("at least one frame")),
        "{err:?}"
    );
    assert_eq!(
        p.timeline, before,
        "refused paste leaves the track unchanged"
    );
    assert_eq!(h.depth(), 0);

    // Exactly one frame is accepted and keeps its exact duration.
    run_action(&mut p, &mut h, &mut reg, &paste(Seconds::new(1, 30)), 2.0).unwrap();
    let pasted = text_segments(&p);
    assert_eq!(pasted.len(), 1);
    assert_eq!(pasted[0].duration, Seconds::new(1, 30));
}

#[test]
fn add_text_past_the_end_leaves_a_gap() {
    let mut p = fixture(); // ends at 8 s
    let mut reg = None;
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(10.0, crate::TextLen::Frames(30), "Late"),
        10.0,
    )
    .unwrap();
    let track = p.timeline.video_track().unwrap();
    assert_eq!(
        track.end(),
        Seconds::from_integer(11),
        "void 8..10 + 1 s text"
    );
    let text_index = track
        .segments
        .iter()
        .position(|s| matches!(s, Segment::Text(_)))
        .expect("text");
    assert_eq!(track.start_of(text_index), Seconds::from_integer(10));
    assert!(
        matches!(track.segments.get(text_index.wrapping_sub(1)), Some(Segment::Gap(g)) if g.duration == Seconds::from_integer(2)),
        "{:?}",
        track.segments
    );
}

#[test]
fn gap_and_ripple_paste_at_text_start_insert_before() {
    // A standalone gap/text layout: [gap 1s][text 0..2 at 1..3].
    let mut p = crate::Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), crate::testing::probe_report("10"))
        .expect("asset");
    let _ = a;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Text(TextSegment {
            id: 1,
            duration: Seconds::from_integer(2),
            text: "T".into(),
            style: style(),
        }),
    ];
    let before = p.clone();
    let gap = Action::InsertGap {
        track: 0,
        at: 1.0,
        len: crate::GapLen::Frames(30),
    };
    let mut h = History::default();
    let mut reg = None;
    run_action(&mut p, &mut h, &mut reg, &gap, 1.0).unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[..], [Segment::Gap(g), Segment::Text(t)]
            if g.duration == Seconds::from_integer(2) && t.id == 1),
        "gap inserted before the text (coalesced with the preceding gap): {segs:?}"
    );
    assert_eq!(
        p.timeline.end(),
        before.timeline.video_track().unwrap().end() + Seconds::from_integer(1)
    );

    // Ripple paste of a clip at the exact text start inserts before it too.
    let mut p = crate::Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), crate::testing::probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Text(TextSegment {
        id: 1,
        duration: Seconds::from_integer(2),
        text: "T".into(),
        style: style(),
    })];
    let clip = Segment::Clip(Clip::new(
        5,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ));
    let mut reg = Some(Register::of(&p, clip));
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: None,
        },
        0.0,
    )
    .unwrap();
    let segs = &p.timeline.video_track().unwrap().segments;
    assert!(
        matches!(&segs[..], [Segment::Clip(c), Segment::Text(t)] if c.asset == a && t.id == 1),
        "paste inserted before text: {segs:?}"
    );
}

#[test]
fn base_text_insert_handles_a_synced_overlay_text() {
    let mut p = fixture();
    let vi = p.timeline.add_track(TrackKind::Video);
    p.timeline.track_mut(vi).unwrap().segments = vec![Segment::Text(TextSegment {
        id: 10,
        duration: Seconds::from_integer(2),
        text: "SIDE".into(),
        style: style(),
    })];
    let before = p.clone();
    let mut h = History::default();
    let mut reg = None;
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &add(1.0, crate::TextLen::Frames(30), "MAIN"),
        1.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::TextSplit), "{err:?}");
    assert_eq!(
        p.timeline, before.timeline,
        "base edit is refused before it lands"
    );
    assert_eq!(h.depth(), 0);
}
