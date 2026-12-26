//! Applying an intent's typed work: sequence plan first, then one undo entry per work item.

use super::*;
use crate::AudioSource;
use crate::TrackKind;
use crate::annotation::{Anchor, ClipPoint};
use crate::expect::Expectation;
use crate::intent::{IntentExpectation, IntentSequence};

fn plan_derive() -> IntentSequence {
    IntentSequence::Derive {
        from: 1,
        name: "Intent copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: None,
        preset: None,
        audio_source: None,
        force: false,
    }
}

fn expectation() -> IntentExpectation {
    IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(0),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
        },
        expect: Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    }
}

#[test]
fn an_intent_creates_the_sequence_then_applies_one_undo_batch() {
    let mut doc = document();
    let before: usize = doc
        .project
        .timeline
        .tracks
        .iter()
        .map(|track| track.segments.len())
        .sum();
    let mut register = None;
    let batch = doc
        .apply_intent(
            Some(&plan_derive()),
            1,
            &[Action::Split { track: 0, at: 1.0 }],
            &[expectation()],
            0.0,
            &mut register,
        )
        .expect("apply intent");

    assert!(
        batch.outcome.changed,
        "the copy and split changed the model"
    );
    assert_eq!(doc.project.sequences.len(), 2);
    let target = doc.project.active_id();
    assert_ne!(target, 1, "the new sequence is the action target");
    assert_eq!(doc.project.sequence(target).unwrap().name, "Intent copy");
    assert_eq!(doc.depth(), 1, "actions + expectation are one undo entry");
    assert_eq!(doc.project.annotations.len(), 1);
    assert_eq!(doc.project.annotations[0].sequence, target);

    // One undo reverses the edit and the expectation; the created sequence
    // stays, exactly like a `sequence.add` that undo never owned.
    doc.undo().expect("undo intent batch");
    assert_eq!(doc.project.active_id(), target);
    assert!(doc.project.annotations.is_empty());
    let after: usize = doc
        .project
        .timeline
        .tracks
        .iter()
        .map(|track| track.segments.len())
        .sum();
    assert_eq!(after, before, "the split was part of the one batch");
}

#[test]
fn an_empty_intent_still_marks_a_sequence_plan() {
    let mut doc = document();
    let mut register = None;
    let batch = doc
        .apply_intent(Some(&plan_derive()), 1, &[], &[], 0.0, &mut register)
        .expect("plan only");
    assert!(batch.outcome.changed);
    assert_eq!(doc.depth(), 0, "the plan itself is not undoable");
    assert_eq!(doc.project.sequences.len(), 2);
}

#[test]
fn preview_intent_changes_nothing_and_reports_the_sequence() {
    let mut doc = document();
    let before = doc.project().clone();
    let mut register = None;
    let preview = doc
        .preview_intent(
            Some(&plan_derive()),
            1,
            &[Action::Split { track: 0, at: 1.0 }],
            &[expectation()],
            0.0,
            &mut register,
        )
        .expect("preview");
    assert!(preview.outcome.changed);
    assert_eq!(doc.project(), &before, "preview is a read");
    assert_eq!(preview.diff.sequences_added, vec![2]);
    assert_eq!(preview.diff.annotations_added.len(), 1);
}

#[test]
fn undo_redo_inside_an_intent_is_refused_and_changes_nothing() {
    let mut doc = document();
    let before = doc.project().clone();
    let mut register = None;
    assert!(matches!(
        doc.apply_intent(
            Some(&plan_derive()),
            1,
            &[Action::Undo],
            &[],
            0.0,
            &mut register
        ),
        Err(EditError::BatchUndoRedo)
    ));
    assert_eq!(doc.project(), &before, "a refused plan rolls back");
    assert_eq!(doc.project.sequences.len(), 1);
}

#[test]
fn a_no_plan_intent_targets_its_recorded_sequence() {
    let mut doc = document();
    let second = doc
        .add_sequence_with_fit("Second", Some(Seconds::from_integer(30)), None, None, None)
        .expect("second sequence");
    doc.select_sequence(1).expect("active first");
    let first_tracks = doc.project.sequence(1).unwrap().timeline.tracks.len();
    let batch = doc
        .apply_intent(
            None,
            second,
            &[Action::TrackAdd {
                kind: TrackKind::Audio,
            }],
            &[],
            0.0,
            &mut None,
        )
        .expect("apply to the recorded sequence");
    assert!(batch.outcome.changed);
    assert_eq!(doc.project.active_id(), second);
    assert_eq!(
        doc.project.sequence(1).unwrap().timeline.tracks.len(),
        first_tracks,
        "the active sequence must not be edited"
    );
    assert_eq!(
        doc.project.sequence(second).unwrap().timeline.tracks.len(),
        2
    );
}

#[test]
fn a_sequence_plan_applies_its_audio_source() {
    let mut plan = plan_derive();
    let IntentSequence::Derive { audio_source, .. } = &mut plan else {
        unreachable!();
    };
    *audio_source = Some(AudioSource::Tracks);
    let mut doc = document();
    let mut register = None;
    doc.apply_intent(Some(&plan), 1, &[], &[], 0.0, &mut register)
        .expect("plan only");
    assert_eq!(
        doc.project.active_sequence().audio_source,
        AudioSource::Tracks
    );
}

#[test]
fn a_derived_audio_source_survives_regeneration() {
    let mut plan = plan_derive();
    let IntentSequence::Derive { audio_source, .. } = &mut plan else {
        unreachable!();
    };
    *audio_source = Some(AudioSource::Tracks);
    let mut doc = document();
    let mut register = None;
    doc.apply_intent(Some(&plan), 1, &[], &[], 0.0, &mut register)
        .expect("plan only");
    let target = doc.project.active_id();
    doc.regenerate_sequence(target, true).expect("regenerate");
    assert_eq!(
        doc.project.sequence(target).unwrap().audio_source,
        AudioSource::Tracks,
        "the derive spec keeps the source override"
    );
}

#[test]
fn a_create_plan_applies_its_audio_source() {
    let plan = IntentSequence::Create {
        name: "Tracks".into(),
        fps: Some(Seconds::from_integer(30)),
        video: None,
        canvas: None,
        fit: None,
        preset: None,
        audio_source: Some(AudioSource::Tracks),
    };
    let mut doc = document();
    let mut register = None;
    doc.apply_intent(Some(&plan), 0, &[], &[], 0.0, &mut register)
        .expect("plan only");
    assert_eq!(
        doc.project.active_sequence().audio_source,
        AudioSource::Tracks
    );
}

#[test]
fn a_derive_plan_pins_an_inherited_audio_source() {
    let mut doc = document();
    doc.project
        .set_audio_source(1, AudioSource::Tracks)
        .unwrap();
    let mut plan = plan_derive();
    let IntentSequence::Derive { audio_source, .. } = &mut plan else {
        unreachable!();
    };
    *audio_source = Some(AudioSource::Tracks);
    let mut register = None;
    doc.apply_intent(Some(&plan), 1, &[], &[], 0.0, &mut register)
        .expect("plan only");
    let target = doc.project.active_id();
    doc.project.set_audio_source(1, AudioSource::Mix).unwrap();
    doc.regenerate_sequence(target, true).expect("regenerate");
    assert_eq!(
        doc.project.sequence(target).unwrap().audio_source,
        AudioSource::Tracks
    );
}

#[test]
fn an_alternate_work_applies_both_sequences_under_one_rollback() {
    let primary = plan_derive();
    let alternate_plan = IntentSequence::Derive {
        from: 1,
        name: "Alt copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: None,
        preset: None,
        audio_source: None,
        force: false,
    };
    let alternate = crate::IntentWork {
        sequence_plan: Some(alternate_plan),
        sequence: 1,
        actions: vec![Action::Split { track: 0, at: 1.0 }],
        expectations: Vec::new(),
        scope: crate::IntentScope::default(),
        payload: serde_json::Value::Null,
    };
    let mut doc = document();
    let before = doc.project.sequences.len();
    let mut register = None;
    let batch = doc
        .apply_intent_with_alternate(
            Some(&primary),
            1,
            &[Action::Split { track: 0, at: 1.0 }],
            &[],
            Some(&alternate),
            0.0,
            &mut register,
        )
        .expect("both work items");
    assert_eq!(doc.project.sequences.len(), before + 2);
    assert_eq!(
        doc.project.active_sequence().name,
        "Intent copy",
        "the primary aspect stays active"
    );
    assert!(batch.outcome.changed);
    let primary_id = doc.project.sequences[before].id;
    let alternate_id = doc.project.sequences[before + 1].id;
    for id in [primary_id, alternate_id] {
        assert_eq!(
            doc.project.sequence(id).unwrap().timeline.tracks[0]
                .segments
                .len(),
            2,
            "sequence #{id} got its own split"
        );
    }
}

#[test]
fn a_failing_alternate_rolls_back_the_primary_too() {
    let primary = plan_derive();
    let alternate = crate::IntentWork {
        sequence_plan: Some(IntentSequence::Create {
            name: "Empty".into(),
            fps: Some(Seconds::from_integer(30)),
            video: None,
            canvas: None,
            fit: None,
            preset: None,
            audio_source: None,
        }),
        sequence: 0,
        // An empty sequence has no segment to split: the alternate fails
        // after the primary already created its sequence.
        actions: vec![Action::Split { track: 0, at: 1.0 }],
        expectations: Vec::new(),
        scope: crate::IntentScope::default(),
        payload: serde_json::Value::Null,
    };
    let mut doc = document();
    let before = doc.project.clone();
    let depth = doc.depth();
    let mut register = None;
    let error = doc
        .apply_intent_with_alternate(
            Some(&primary),
            1,
            &[],
            &[],
            Some(&alternate),
            0.0,
            &mut register,
        )
        .expect_err("the alternate split fails");
    assert!(
        matches!(error, EditError::NoSegment | EditError::SegmentNotFound(_)),
        "{error:?}"
    );
    assert_eq!(doc.project(), &before, "the project rolled back");
    assert_eq!(doc.depth(), depth, "the histories rolled back");
}

/// Separate primary/alternate work on one sequence is one undo per aspect, in
/// apply order: the alternate's entry sits above the primary's. A single work
/// batch with both effects is intentionally one entry (the intent invariant).
#[test]
fn a_dual_apply_records_one_undo_per_aspect() {
    use crate::timeline::Effect;

    let crop_effect = Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 80.0,
        h: 100.0,
        keys: Vec::new(),
        origin: Seconds::from_integer(0),
    };
    let scale_effect = Effect::scale(90.0, 90.0);
    let crop = Action::AddEffect {
        track: 0,
        clip: 1,
        effect: crop_effect.clone(),
        index: None,
    };
    let scale = Action::AddEffect {
        track: 0,
        clip: 1,
        effect: scale_effect.clone(),
        index: None,
    };
    let alternate = crate::IntentWork {
        sequence_plan: None,
        sequence: 1,
        actions: vec![scale],
        expectations: Vec::new(),
        scope: crate::IntentScope::default(),
        payload: serde_json::Value::Null,
    };
    let mut doc = document();
    let mut register = None;
    doc.apply_intent_with_alternate(None, 1, &[crop], &[], Some(&alternate), 0.0, &mut register)
        .expect("dual apply");
    assert_eq!(doc.depth(), 2, "one entry per aspect");
    assert_eq!(
        clip_effects(&doc),
        vec![crop_effect.clone(), scale_effect.clone()],
        "both aspects are applied in order"
    );

    doc.undo().expect("undo the alternate");
    assert_eq!(
        clip_effects(&doc),
        vec![crop_effect.clone()],
        "the alternate's scale is reversed"
    );
    doc.undo().expect("undo the primary");
    assert!(clip_effects(&doc).is_empty(), "the crop is reversed too");

    doc.redo().expect("redo the primary");
    assert_eq!(clip_effects(&doc), vec![crop_effect.clone()]);
    doc.redo().expect("redo the alternate");
    assert_eq!(
        clip_effects(&doc),
        vec![crop_effect, scale_effect],
        "redo reapplies each aspect in order"
    );
}

#[test]
fn a_work_batch_with_two_effects_is_one_entry() {
    use crate::timeline::Effect;

    let crop = Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 80.0,
            h: 100.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        index: None,
    };
    let scale = Action::AddEffect {
        track: 0,
        clip: 1,
        effect: Effect::scale(90.0, 90.0),
        index: None,
    };
    let mut doc = document();
    let mut register = None;
    doc.apply_intent_with_alternate(None, 1, &[crop, scale], &[], None, 0.0, &mut register)
        .expect("one work");
    assert_eq!(doc.depth(), 1, "one work item is one entry");
    assert_eq!(clip_effects(&doc).len(), 2);
    doc.undo().expect("one undo");
    assert!(clip_effects(&doc).is_empty(), "the batch reverses together");
}

#[test]
fn a_dual_aspect_apply_keeps_one_entry_per_sequence_stack() {
    use crate::timeline::Effect;

    let alternate_plan = IntentSequence::Derive {
        from: 1,
        name: "Alt copy".into(),
        video: None,
        canvas: None,
        fit: None,
        fps: None,
        preset: None,
        audio_source: None,
        force: false,
    };
    let scale = Effect::scale(90.0, 90.0);
    let alternate = crate::IntentWork {
        sequence_plan: Some(alternate_plan),
        sequence: 1,
        actions: vec![Action::AddEffect {
            track: 0,
            clip: 1,
            effect: scale.clone(),
            index: None,
        }],
        expectations: Vec::new(),
        scope: crate::IntentScope::default(),
        payload: serde_json::Value::Null,
    };
    let mut doc = document();
    let before = doc.project.sequences.len();
    let mut register = None;
    doc.apply_intent_with_alternate(
        Some(&plan_derive()),
        1,
        &[Action::AddEffect {
            track: 0,
            clip: 1,
            effect: Effect::scale(80.0, 80.0),
            index: None,
        }],
        &[],
        Some(&alternate),
        0.0,
        &mut register,
    )
    .expect("dual aspect");
    let primary = doc.project.sequences[before].id;
    let alt = doc.project.sequences[before + 1].id;
    for id in [primary, alt] {
        assert_eq!(
            doc.histories().get(id).map(|h| h.depth()),
            Some(1),
            "sequence #{id} has one entry"
        );
    }
    // Active primary: its undo leaves the alternate's scale in place.
    doc.undo().expect("undo primary");
    assert!(
        doc.project
            .sequence(alt)
            .unwrap()
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
            .any(|segment| matches!(
                segment,
                crate::timeline::Segment::Clip(clip) if clip.effects == vec![scale.clone()]
            )),
        "the alternate stack still holds its scale"
    );
    doc.select_sequence(alt).expect("switch");
    doc.undo().expect("undo alternate");
    assert!(
        doc.project
            .sequence(alt)
            .unwrap()
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
            .all(|segment| !matches!(
                segment,
                crate::timeline::Segment::Clip(clip) if !clip.effects.is_empty()
            )),
        "the alternate's own undo clears it"
    );
}

fn clip_effects(doc: &Document) -> Vec<crate::timeline::Effect> {
    match &doc.project.sequence(1).unwrap().timeline.tracks[0].segments[0] {
        crate::timeline::Segment::Clip(clip) => clip.effects.clone(),
        _ => Vec::new(),
    }
}

#[test]
fn an_intent_batch_defers_annotations_like_edit_actions() {
    let mut doc = document();
    let id = doc
        .add_annotation(
            crate::annotation::AnnotationKind::Note { text: "pin".into() },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(1),
                },
                end: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(1),
                },
            },
            0,
        )
        .unwrap();
    let actions = vec![
        Action::Delete {
            track: 0,
            target: crate::action::Target::Clip(1),
            ripple: false,
        },
        Action::AnnotationRemove { id },
    ];
    doc.apply_intent(None, 1, &actions, &[], 0.0, &mut None)
        .expect("the deferred batch removes the note after the clip delete");
    assert!(doc.project.annotation(id).is_none());
}

#[test]
fn adoption_rebaseline_preserves_batch_deferral_and_grouping() {
    let mut p = Project::new();
    let mut probe = probe("10");
    probe.streams[0].r_frame_rate = Some("30000/1001".into());
    let (asset, _) = p.add_asset("/media/pooled.mp4".into(), probe).unwrap();
    // A sub-frame clip in the rate-less project: adopting the grid drops it.
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 120),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let mut doc = Document::new(p);
    doc.edit_tracks(0, |p| {
        p.timeline.tracks[0]
            .segments
            .push(Segment::Gap(crate::timeline::Gap {
                duration: Seconds::from_integer(1),
            }));
        Ok("add gap".to_string())
    })
    .unwrap();
    let pasted = Segment::Clip(Clip {
        id: 0,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    });
    let batch = doc
        .apply_intent(
            None,
            1,
            &[
                Action::Paste {
                    track: 0,
                    at: 2.0,
                    ripple: true,
                    segment: Some(pasted),
                },
                Action::Split { track: 0, at: 2.5 },
            ],
            &[],
            0.0,
            &mut None,
        )
        .unwrap();
    assert!(batch.outcome.changed);
    assert_eq!(
        doc.depth(),
        1,
        "the two actions after the adoption re-baseline group into one undo entry"
    );
}
