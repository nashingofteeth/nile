//! Applying an intent's typed work: sequence plan first, then one undo batch.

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

/// A dual apply on one sequence (a static crop plus a scale) is one undo per
/// aspect, in apply order: the alternate's entry sits above the primary's.
#[test]
fn a_dual_apply_records_one_undo_per_aspect() {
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
        effect: Effect::Scale { w: 90.0, h: 90.0 },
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
    assert_eq!(effects(&doc), 2, "both aspects are applied");

    doc.undo().expect("undo the alternate");
    assert_eq!(effects(&doc), 1, "the alternate's scale is reversed");
    assert!(matches!(
        doc.project.sequence(1).unwrap().timeline.tracks[0].segments[0],
        crate::timeline::Segment::Clip(ref clip)
            if matches!(clip.effects.as_slice(), [Effect::Crop { .. }])
    ));
    doc.undo().expect("undo the primary");
    assert_eq!(effects(&doc), 0, "the crop is reversed too");

    doc.redo().expect("redo the primary");
    assert_eq!(effects(&doc), 1);
    doc.redo().expect("redo the alternate");
    assert_eq!(effects(&doc), 2);
}

fn effects(doc: &Document) -> usize {
    match &doc.project.sequence(1).unwrap().timeline.tracks[0].segments[0] {
        crate::timeline::Segment::Clip(clip) => clip.effects.len(),
        _ => 0,
    }
}
