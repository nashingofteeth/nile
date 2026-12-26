//! Clip edits: split/undo, yank/paste, ranges and clip-addressed actions.

use super::*;

#[test]
fn edits_record_undo_history() {
    let mut p = fixture();
    let mut reg = None;
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Split { track: 0, at: 2.5 },
        2.5,
    )
    .unwrap();
    assert!(out.changed && out.playhead.is_none());
    assert!(h.can_undo());
    // Undo returns to the frame the edit was made from.
    let undone = run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(undone.playhead, Some(75), "2.5 s @ 30 fps");
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 4);
}
#[test]
fn yank_fills_the_register_and_paste_consumes_it() {
    let mut p = fixture();
    let mut reg = None;
    let out = run(
        &mut p,
        &mut reg,
        &Action::Yank {
            track: 0,
            target: Target::Clip(1),
        },
    )
    .unwrap();
    assert!(!out.changed, "a yank writes the register, not the project");
    assert!(matches!(
        reg,
        Some(Register { ref entries })
            if matches!(
                entries.as_slice(),
                [RegisterEntry {
                    segment: Segment::Clip(Clip { id: 1, .. }),
                    ..
                }]
            )
    ));
    // Pasting without a register is an error; with one it inserts.
    assert!(matches!(
        run(
            &mut p,
            &mut None,
            &Action::Paste {
                track: 0,
                at: 7.0,
                ripple: false,
                segment: None,
            },
        )
        .unwrap_err(),
        EditError::RegisterEmpty
    ));
    run(
        &mut p,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 7.0,
            ripple: true,
            segment: None,
        },
    )
    .unwrap();
    // Pasting inside clip #2 splits it: gap, #1, gap, #2a, pasted, #2b.
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 6);
}
#[test]
fn a_zero_speed_pasted_clip_is_refused_before_any_model_call() {
    let mut p = fixture();
    let before = p.clone();
    let bad = Segment::Clip(Clip {
        id: 9,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(0),
        effects: Vec::new(),
        link: None,
    });
    let mut h = History::default();
    let mut reg = None;
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(bad),
        },
        0.0,
    )
    .unwrap_err();
    assert!(
        matches!(err, EditError::BadSpeed(ref what) if what == "0"),
        "{err:?}"
    );
    assert_eq!(p, before, "the refused paste changed nothing");
    assert!(!h.can_undo(), "the refused paste recorded no history");
}

#[test]
fn a_zero_duration_pasted_gap_is_refused() {
    let mut p = fixture();
    let before = p.clone();
    let bad = Segment::Gap(Gap {
        duration: Seconds::from_integer(0),
    });
    let mut h = History::default();
    let mut reg = None;
    assert!(matches!(
        run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::Paste {
                track: 0,
                at: 1.0,
                ripple: true,
                segment: Some(bad),
            },
            1.0,
        ),
        Err(EditError::InvalidSegment(_))
    ));
    assert_eq!(p, before);
}

#[test]
fn a_clip_addressed_action_finds_its_own_track() {
    let mut p = fixture();
    let a = p.media[0].id;
    let ai = p.timeline.add_track(TrackKind::Audio);
    let clip = Segment::Clip(Clip {
        id: 0,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: ai,
            at: 0.0,
            ripple: true,
            segment: Some(clip),
        },
        0.0,
    )
    .unwrap();
    let id = match &p.timeline.track(ai).unwrap().segments[0] {
        Segment::Clip(c) => c.id,
        other => panic!("expected a clip, got {other:?}"),
    };
    // The clip lives on the audio track; `track: 0` must still find it.
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::SetSpeed {
            track: 0,
            clip: id,
            rate: Seconds::from_integer(2),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        p.timeline.track(ai).unwrap().segments[0].duration(),
        Seconds::from_integer(1),
        "the audio-track clip was retimed"
    );
}
/// A rate-less project with one pooled video asset. `rate` is the probe's
/// `r_frame_rate`; `None` models a video stream with no reported rate.
fn rate_less_project(rate: Option<&str>) -> (Project, u32) {
    let mut p = Project::new();
    let mut probe = probe_report("10");
    probe.streams[0].r_frame_rate = rate.map(str::to_string);
    let (asset, _) = p
        .add_asset("/media/pooled.mp4".into(), probe)
        .expect("asset");
    (p, asset)
}

/// A one-second clipboard/pool clip for `asset`.
fn pool_clip(asset: u32) -> Segment {
    Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

/// A pooled audio-only file (no video stream, so no probed rate).
fn add_audio_only(p: &mut Project) -> u32 {
    let mut probe = probe_report("10");
    probe
        .streams
        .retain(|stream| stream.codec_type.as_deref() == Some("audio"));
    let (asset, _) = p
        .add_asset("/media/voice.m4a".into(), probe)
        .expect("asset");
    asset
}

#[test]
fn pasting_a_video_clip_fills_a_rate_less_sequence_exactly() {
    let (mut p, asset) = rate_less_project(Some("30000/1001"));
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(pool_clip(asset)),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        p.fps,
        Some(Seconds::new(30000, 1001)),
        "the inserted clip's probed rational, not an f64 approximation"
    );
    let video = p.video.clone().expect("the clip also supplies the canvas");
    assert_eq!((video.width, video.height), (320, 240));
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 1);
}

#[test]
fn pasting_a_video_clip_keeps_an_existing_sequence_canvas() {
    let (mut p, asset) = rate_less_project(Some("30000/1001"));
    p.video = Some(crate::project::VideoSettings {
        width: 1920,
        height: 1080,
    });
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: false,
            segment: Some(pool_clip(asset)),
        },
        0.0,
    )
    .unwrap();
    let video = p.video.clone().expect("canvas stays set");
    assert_eq!((video.width, video.height), (1920, 1080));
}

#[test]
fn pasting_a_video_clip_keeps_an_existing_sequence_rate() {
    let (mut p, asset) = rate_less_project(Some("30000/1001"));
    p.fps = Some(Seconds::from_integer(24));
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: false,
            segment: Some(pool_clip(asset)),
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        p.fps,
        Some(Seconds::from_integer(24)),
        "the existing rate is kept"
    );
    let video = p.video.clone().expect("the canvas is still filled");
    assert_eq!((video.width, video.height), (320, 240));
}

#[test]
fn pasting_a_clip_without_a_probed_rate_leaves_the_sequence_rate_less() {
    let (mut p, asset) = rate_less_project(None);
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(pool_clip(asset)),
        },
        0.0,
    )
    .unwrap();
    assert!(p.fps.is_none(), "no rate is guessed for a rate-less asset");
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 1);
}

#[test]
fn pasting_a_gap_leaves_the_sequence_rate_less() {
    let mut p = Project::new();
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            })),
        },
        0.0,
    )
    .unwrap();
    assert!(p.fps.is_none(), "empty space defines no grid");
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 1);
}

#[test]
fn pasting_audio_only_material_leaves_the_sequence_rate_less() {
    let mut p = Project::new();
    let asset = add_audio_only(&mut p);
    let audio = p.timeline.add_track(TrackKind::Audio);
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: audio,
            at: 0.0,
            ripple: true,
            segment: Some(pool_clip(asset)),
        },
        0.0,
    )
    .unwrap();
    assert!(
        p.fps.is_none(),
        "an audio-track insert does not define the video grid"
    );
    assert_eq!(p.timeline.track(audio).unwrap().segments.len(), 1);
}

#[test]
fn a_range_paste_fills_a_rate_less_sequence() {
    let mut p = fixture();
    let mut reg = None;
    run(
        &mut p,
        &mut reg,
        &Action::YankRange {
            track: 0,
            start: 1,
            end: 1,
        },
    )
    .unwrap();
    let id = p.add_sequence("Rate-less", None, None).unwrap();
    p.select_sequence(id).unwrap();
    let mut h = History::default();
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PasteRange { track: 0, at: 0.0 },
        0.0,
    )
    .unwrap();
    assert_eq!(p.fps, Some(Seconds::from_integer(30)));
}

#[test]
fn a_refused_paste_restores_the_rate_it_adopted() {
    let (mut p, asset) = rate_less_project(Some("30000/1001"));
    let mut h = History::default();
    let mut reg = None;
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Paste {
            track: 0,
            at: f64::NAN,
            ripple: false,
            segment: Some(pool_clip(asset)),
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::TooLong(_)), "{err}");
    assert!(
        p.fps.is_none(),
        "the adoption belongs to the refused edit, not the sequence"
    );
    assert!(
        p.video.is_none(),
        "the refused paste must not keep the adopted canvas either"
    );
    assert!(p.timeline.video_track().unwrap().segments.is_empty());
}

#[test]
fn a_refused_range_paste_restores_the_rate_it_adopted() {
    let (mut p, asset) = rate_less_project(Some("30000/1001"));
    let mut h = History::default();
    let mut reg = Some(Register::of(&p, pool_clip(asset)));
    let err = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PasteRange {
            track: 0,
            at: f64::NAN,
        },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::TooLong(_)), "{err}");
    assert!(
        p.fps.is_none(),
        "the adoption belongs to the refused edit, not the sequence"
    );
    assert!(
        p.video.is_none(),
        "the refused range paste must not keep the adopted canvas either"
    );
    assert!(p.timeline.video_track().unwrap().segments.is_empty());
}

// A range yank is a read: the action itself reports no change and writes no
// history, so a front-end can skip the playhead anchor policy.
#[test]
fn a_bad_range_names_the_offending_index() {
    let mut p = fixture();
    let len = p.timeline.video_track().unwrap().segments.len();
    let bad_end = len + 6;
    for action in [
        Action::YankRange {
            track: 0,
            start: 0,
            end: bad_end,
        },
        Action::DeleteRange {
            track: 0,
            start: 2,
            end: bad_end,
            ripple: true,
        },
    ] {
        let err = run(&mut p, &mut None, &action).expect_err("the end is past the track");
        assert!(
            matches!(err, EditError::SegmentNotFound(index) if index == bad_end),
            "{action:?}: {err}"
        );
    }
    // A valid end with an invalid start blames the start.
    let err = run(
        &mut p,
        &mut None,
        &Action::YankRange {
            track: 0,
            start: bad_end,
            end: bad_end,
        },
    )
    .expect_err("the start is past the track");
    assert!(matches!(err, EditError::SegmentNotFound(index) if index == bad_end));
}

#[test]
fn a_range_yank_reports_no_change_and_no_history() {
    let mut p = fixture();
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::YankRange {
            track: 0,
            start: 0,
            end: 1,
        },
        0.0,
    )
    .unwrap();
    assert!(!out.changed, "a yank only writes the register");
    assert_eq!(out.playhead, None, "it carries no landing frame");
    assert_eq!(h.depth(), 0, "a read writes no history entry");
    assert!(reg.is_some(), "the register still holds the range");
}

#[test]
fn range_delete_and_paste_are_catalog_actions() {
    let mut p = fixture(); // [clip #1][gap][clip #2]
    let mut reg = None;

    let out = run(
        &mut p,
        &mut reg,
        &Action::DeleteRange {
            track: 0,
            start: 0,
            end: 1,
            ripple: true,
        },
    )
    .unwrap();
    assert!(out.changed);
    assert_eq!(out.playhead, Some(0), "the range start is the landing");
    assert_eq!(p.timeline.video_track().unwrap().segments.len(), 2);

    // Yank [clip #2, gap] into the shared register (the TUI's visual range).
    let out = run(
        &mut p,
        &mut reg,
        &Action::YankRange {
            track: 0,
            start: 0,
            end: 1,
        },
    )
    .unwrap();
    assert!(!out.changed);
    assert_eq!(reg.as_ref().map(|r| r.entries.len()), Some(2));

    // The range paste is ripple-insert; a normal paste must not silently
    // drop the second entry.
    assert!(
        run(&mut p, &mut reg, &Action::PasteRange { track: 0, at: 10.0 },)
            .unwrap()
            .changed
    );
    assert!(matches!(
        run(
            &mut p,
            &mut reg,
            &Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: None,
            },
        )
        .unwrap_err(),
        EditError::RangeRegister
    ));
}

#[test]
fn a_clamp_dropped_range_paste_reports_no_playhead() {
    let mut p = fixture();
    let subframe = Segment::Clip(Clip {
        id: 99,
        asset: p.media[0].id,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 100),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut reg = Some(Register::of(&p, subframe));
    let before = p.timeline.video_track().unwrap().segments.clone();
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::PasteRange { track: 0, at: 8.0 },
        1.0,
    )
    .unwrap();
    assert!(!out.changed, "the sub-frame chip is dropped by clamp");
    assert_eq!(out.playhead, None, "a no-op paste carries no playhead");
    assert_eq!(p.timeline.video_track().unwrap().segments, before);
    assert_eq!(h.depth(), 0, "no history entry");
}

#[test]
fn a_negative_range_paste_on_an_empty_track_refuses_without_a_history_entry() {
    let src = fixture();
    let reg = Register::of_range(
        &src,
        &[Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(1),
        })],
    );
    let mut empty = Project::new();
    empty.fps = Some(Seconds::from_integer(30));
    let mut register = Some(reg);
    let mut h = History::default();
    let err = run_action(
        &mut empty,
        &mut h,
        &mut register,
        &Action::PasteRange { track: 0, at: -1.0 },
        0.0,
    )
    .unwrap_err();
    assert!(matches!(err, EditError::NoSegment), "{err}");
    assert_eq!(h.depth(), 0);
    assert!(empty.timeline.video_track().unwrap().segments.is_empty());
}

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

/// Empty/rate-less document: a paste dropped by clamping restores the format
/// it adopted and records no history entry.
#[test]
fn a_dropped_paste_on_a_rate_less_sequence_restores_format() {
    let (p, asset) = rate_less_project(Some("30000/1001"));
    let mut doc = crate::document::Document::new(p);
    let revision = doc.revision();
    let invalid = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(3),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let mut register = None;
    let out = doc
        .edit(
            &Action::Paste {
                track: 0,
                at: 0.0,
                ripple: true,
                segment: Some(invalid),
            },
            0.0,
            &mut register,
        )
        .unwrap();
    assert!(!out.changed);
    assert!(doc.fps.is_none());
    assert!(doc.video.is_none());
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.depth(), 0);
    assert!(doc.timeline.video_track().unwrap().segments.is_empty());
}

#[test]
fn adoption_clamp_warnings_survive_a_successful_paste() {
    let (mut p, asset) = rate_less_project(Some("30000/1001"));
    // Pre-existing 1 s clip; the adopted 30000/1001 grid snaps it to ~1.001 s.
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let mut doc = crate::document::Document::new(p);
    let batch = doc
        .edit_actions(
            &[Action::Paste {
                track: 0,
                at: 1.0,
                ripple: true,
                segment: Some(pool_clip(asset)),
            }],
            0.0,
            &mut None,
        )
        .unwrap();
    assert!(batch.outcome.changed);
    assert!(
        batch.warnings.iter().any(|note| note.contains("clip #1")),
        "adoption clamp notes reach the caller: {:?}",
        batch.warnings
    );
}
