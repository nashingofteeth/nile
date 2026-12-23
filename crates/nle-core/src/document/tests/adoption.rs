use super::*;
use crate::annotation::{Anchor, ClipPoint};

#[test]
fn save_never_stores_end_at_the_extreme_supported_fps() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(i64::MAX, 86400));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(crate::timeline::Gap {
        duration: Seconds::from_integer(5),
    })];
    p.playhead = Seconds::from_integer(99);
    let mut doc = Document::new(p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let loaded = Project::load(&path).unwrap();
    assert!(loaded.last_frame() < loaded.timeline.end());
    assert!(loaded.playhead <= loaded.last_frame());
    assert!(loaded.playhead < loaded.timeline.end());
}

/// A dropped paste on a rate-less sequence restores the format it adopted
/// (no fps/video/nhistory mutation when the outcome is unchanged).
#[test]
fn a_dropped_paste_on_a_rate_less_sequence_restores_the_adopted_format() {
    let mut p = Project::new();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/pooled.mp4".into(), probe).unwrap();
    let mut doc = Document::new(p);
    let revision = doc.revision();
    let mut register = None;
    let invalid = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(3),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    });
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
    assert_eq!(doc.fps, None);
    assert_eq!(doc.video, None);
    assert_eq!(doc.revision(), revision);
    assert_eq!(doc.depth(), 0);
    assert!(doc.timeline.video_track().unwrap().segments.is_empty());
}

/// Pasted clip undone and saved: the pre-existing off-grid clip was clamped
/// in the recorded before state, so redo after save still matches.
#[test]
fn a_pasted_clip_undoes_after_save_with_an_existing_off_grid_clip() {
    let mut p = Project::new();
    let (audio_asset, _) = p
        .add_asset(
            "/media/a.wav".into(),
            crate::testing::Probe::new()
                .duration("1")
                .audio_only()
                .build(),
        )
        .unwrap();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (video_asset, _) = p.add_asset("/media/v.mp4".into(), probe).unwrap();
    let audio_track = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    p.timeline.tracks[audio_track].segments = vec![Segment::Clip(Clip {
        id: 10,
        asset: audio_asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let mut register = None;
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset: video_asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    doc.undo().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.redo().expect("redo still matches after save");
}

/// `set_sequence` snapping an existing clip and updating the recorded
/// snapshots keeps prior history undoable after save.
#[test]
fn set_sequence_adoption_keeps_prior_history_undoable_after_save() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.wav".into(),
            crate::testing::Probe::new()
                .duration("1")
                .audio_only()
                .build(),
        )
        .unwrap();
    let audio = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    let mut history = crate::edit::History::default();
    let mut register = None;
    crate::action::run_action(
        &mut p,
        &mut history,
        &mut register,
        &Action::Paste {
            track: audio,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
    )
    .unwrap();
    let mut doc = Document::with_history(p, history);
    doc.set_sequence(
        Some(Seconds::new(30000, 1001)),
        Some(crate::project::VideoSettings {
            width: 320,
            height: 240,
        }),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo()
        .expect("prior history still undoes after adoption+save");
    assert!(doc.timeline.tracks[audio].segments.is_empty());
}

#[test]
fn adoption_rescales_recorded_playhead_frames() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.wav".into(),
            crate::testing::Probe::new()
                .duration("3")
                .audio_only()
                .build(),
        )
        .unwrap();
    let audio = p.timeline.add_track(crate::timeline::TrackKind::Audio);
    let mut history = crate::edit::History::default();
    let mut register = None;
    crate::action::run_action(
        &mut p,
        &mut history,
        &mut register,
        &Action::Paste {
            track: audio,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        2.0,
    )
    .unwrap();
    let mut doc = Document::with_history(p, history);
    let fps = Seconds::new(30000, 1001);
    doc.set_sequence(Some(fps), None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    let undone = doc.undo().expect("undo prior entry after adoption");
    assert_eq!(
        undone.playhead,
        crate::time::frame_of(Some(&fps), 2.0),
        "the recorded frame is rescaled to the adopted grid"
    );
}

#[test]
fn format_adoption_reanchors_or_drops_timeline_annotations() {
    let mut p = Project::new();
    let mut probe = probe("1");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/clip.mp4".into(), probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let id = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note { text: "pin".into() },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 7,
                    source: Seconds::new(99, 100),
                },
                end: ClipPoint {
                    clip: 7,
                    source: Seconds::new(99, 100),
                },
            },
            0,
        )
        .unwrap();
    doc.set_sequence(Some(Seconds::new(30000, 1001)), None)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path)
        .expect("adopted clip clamp dropped invalid note");
    assert!(doc.project.annotation(id).is_none());
}

#[test]
fn prior_history_annotation_survives_adoption_undo_after_save() {
    let mut p = Project::new();
    let mut probe = probe("1");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/clip.mp4".into(), probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 7,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let id = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note { text: "pin".into() },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 7,
                    source: Seconds::new(1, 2),
                },
                end: ClipPoint {
                    clip: 7,
                    source: Seconds::new(1, 2),
                },
            },
            0,
        )
        .unwrap();
    doc.set_sequence(Some(Seconds::new(30000, 1001)), None)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo()
        .expect("prior annotation entry still undoes after adoption and save");
    assert!(doc.project.annotation(id).is_none());
    let _ = id;
}

fn two_track_document_without_canvas() -> (Document, u32) {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/pooled.mp4".into(), probe("10"))
        .unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let second = p.timeline.add_track(crate::timeline::TrackKind::Video);
    p.timeline.tracks[second].segments = vec![Segment::Clip(Clip {
        id: 2,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    (Document::new(p), asset)
}

fn rate_less_two_track_document() -> (Document, u32) {
    let mut p = Project::new();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/pooled.mp4".into(), probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let second = p.timeline.add_track(crate::timeline::TrackKind::Video);
    p.timeline.tracks[second].segments = vec![Segment::Clip(Clip {
        id: 2,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    (Document::new(p), asset)
}

#[test]
fn adoption_keeps_cross_track_annotation_undo() {
    let (mut doc, asset) = two_track_document_without_canvas();
    let note = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note {
                text: "other track".into(),
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 2,
                    source: Seconds::from_integer(1),
                },
                end: ClipPoint {
                    clip: 2,
                    source: Seconds::from_integer(1),
                },
            },
            0,
        )
        .unwrap();
    let mut register = None;
    doc.edit(&Action::Split { track: 0, at: 2.0 }, 0.0, &mut register)
        .unwrap();
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo().expect("undo paste after adoption");
    doc.undo().expect("undo split after adoption");
    assert!(doc.project.annotation(note).is_some());
}

#[test]
fn annotation_change_survives_later_split_across_adoption() {
    let (mut doc, asset) = two_track_document_without_canvas();
    let note = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note {
                text: "later split".into(),
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(3),
                },
                end: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(3),
                },
            },
            0,
        )
        .unwrap();
    let mut register = None;
    doc.edit(&Action::Split { track: 0, at: 2.0 }, 0.0, &mut register)
        .unwrap();
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo().expect("undo paste");
    doc.undo().expect("undo split");
    doc.undo().expect("undo add-annotation");
    assert!(doc.project.annotation(note).is_none());
}

#[test]
fn batch_adoption_after_recorded_action_groups() {
    let (mut doc, asset) = rate_less_two_track_document();
    // Record a prior track change whose snapshot contains the sub-frame clip
    // that the adopted grid will drop, forcing a mid-batch re-baseline.
    if let Segment::Clip(c) = &mut doc.project.timeline.tracks[0].segments[0] {
        c.asset_out = Seconds::new(1, 120);
    }
    doc.edit_tracks(0, |p| {
        p.timeline.tracks[0]
            .segments
            .push(Segment::Gap(crate::timeline::Gap {
                duration: Seconds::from_integer(1),
            }));
        Ok("add gap".to_string())
    })
    .unwrap();
    let batch = doc
        .edit_actions(
            &[
                Action::AnnotationAddSequence {
                    at: 0.0,
                    kind: crate::annotation::AnnotationKind::Marker { text: None },
                },
                Action::Paste {
                    track: 0,
                    at: 2.0,
                    ripple: true,
                    segment: Some(Segment::Clip(Clip {
                        id: 0,
                        asset,
                        asset_in: Seconds::from_integer(0),
                        asset_out: Seconds::from_integer(1),
                        speed: Seconds::from_integer(1),
                        effects: Vec::new(),
                    })),
                },
            ],
            0.0,
            &mut None,
        )
        .unwrap();
    assert!(batch.outcome.changed);
    assert!(doc.depth() >= 1);
}

#[test]
fn cross_track_annotation_history_survives_later_split_across_adoption() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/pooled.mp4".into(), probe("10"))
        .unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let second = p.timeline.add_track(crate::timeline::TrackKind::Video);
    p.timeline.tracks[second].segments = vec![Segment::Clip(Clip {
        id: 2,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let note = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note {
                text: "track 2".into(),
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 2,
                    source: Seconds::from_integer(3),
                },
                end: ClipPoint {
                    clip: 2,
                    source: Seconds::from_integer(3),
                },
            },
            0,
        )
        .unwrap();
    let mut register = None;
    doc.edit(&Action::Split { track: 0, at: 2.0 }, 0.0, &mut register)
        .unwrap();
    doc.edit(&Action::Split { track: 1, at: 2.0 }, 0.0, &mut register)
        .unwrap();
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 0.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nle.json");
    doc.save(&path).unwrap();
    doc.undo().expect("undo paste");
    doc.undo().expect("undo split track 2");
    doc.undo().expect("undo split track 1");
    assert!(doc.project.annotation(note).is_some());
}

#[test]
fn mid_batch_adoption_rebaseline_does_not_orphan_earlier_action() {
    let (mut doc, asset) = rate_less_two_track_document();
    if let Segment::Clip(c) = &mut doc.project.timeline.tracks[0].segments[0] {
        c.asset_out = Seconds::new(1, 120);
    }
    doc.edit_tracks(0, |p| {
        p.timeline.tracks[0]
            .segments
            .push(Segment::Gap(crate::timeline::Gap {
                duration: Seconds::from_integer(1),
            }));
        Ok("add gap".to_string())
    })
    .unwrap();
    let batch = doc
        .edit_actions(
            &[
                Action::AnnotationAddSequence {
                    at: 0.0,
                    kind: crate::annotation::AnnotationKind::Marker { text: None },
                },
                Action::Paste {
                    track: 0,
                    at: 2.0,
                    ripple: true,
                    segment: Some(Segment::Clip(Clip {
                        id: 0,
                        asset,
                        asset_in: Seconds::from_integer(1),
                        asset_out: Seconds::from_integer(2),
                        speed: Seconds::from_integer(1),
                        effects: Vec::new(),
                    })),
                },
            ],
            0.0,
            &mut None,
        )
        .unwrap();
    assert!(batch.outcome.changed);
    assert_eq!(doc.depth(), 1, "the whole batch is one undo step");
    assert_eq!(doc.project.annotations.len(), 1);
    doc.undo().unwrap();
    assert!(
        doc.project.annotations.is_empty(),
        "undoing the batch also removes the first action's marker"
    );
}

#[test]
fn adoption_clamp_keeps_history_annotations_in_their_own_state() {
    let mut p = Project::new();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/pooled.mp4".into(), probe).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(10),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let mut doc = Document::new(p);
    let note = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note {
                text: "edge".into(),
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: Seconds::new(996, 100),
                },
                end: ClipPoint {
                    clip: 1,
                    source: Seconds::new(996, 100),
                },
            },
            0,
        )
        .unwrap();
    // Record a whole-track speed change: before/after snapshots clamp to
    // different source spans at 30000/1001, straddling the note's source.
    doc.edit_tracks(0, |p| {
        if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
            c.speed = Seconds::from_integer(2);
        }
        Ok("speed up".to_string())
    })
    .unwrap();
    let mut register = None;
    doc.edit(
        &Action::Paste {
            track: 0,
            at: 6.0,
            ripple: true,
            segment: Some(Segment::Clip(Clip {
                id: 0,
                asset,
                asset_in: Seconds::from_integer(0),
                asset_out: Seconds::from_integer(1),
                speed: Seconds::from_integer(1),
                effects: Vec::new(),
            })),
        },
        0.0,
        &mut register,
    )
    .unwrap();
    doc.undo().expect("undo paste");
    doc.undo()
        .expect("undo speed change with its own annotation states");
    assert!(
        doc.project.annotation(note).is_some(),
        "the speed-1 side still supports the note after undo"
    );
}

#[test]
fn adopt_inserted_format_refuses_zero_and_oversized_probe_fps() {
    for rate in ["0/1", "9223372036854775807/1"] {
        let mut p = Project::new();
        let mut probe = probe("1");
        probe.streams[0].r_frame_rate = Some(rate.into());
        let (asset, _) = p.add_asset("/media/clip.mp4".into(), probe).unwrap();
        let seg = Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(1),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        });
        let err = p
            .adopt_inserted_format(0, std::slice::from_ref(&seg))
            .expect_err("a hostile probed rate must be refused");
        if rate == "0/1" {
            assert!(
                matches!(err, ProjectError::NonPositiveFps(1)),
                "unexpected error: {err}"
            );
        } else {
            assert!(
                matches!(err, ProjectError::FpsTooLarge(1)),
                "unexpected error: {err}"
            );
        }
        assert!(p.fps.is_none(), "refused adoption left fps unset");
    }
}
