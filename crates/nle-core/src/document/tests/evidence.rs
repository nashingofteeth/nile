//! Pure `intent.preview` evidence bundles: clip/playhead diff, existing-check
//! verdicts and bounded references.

use super::*;
use crate::analysis::AnalysisStores;
use crate::annotation::{Anchor, Annotation, AnnotationKind, ClipPoint};
use crate::expect::CheckResult;
use crate::expect::Expectation;
use crate::intent::{
    EvidenceBundle, Intent, IntentExpectation, MAX_EVIDENCE_AUDIO_SUMMARIES, MAX_EVIDENCE_REPORTS,
    MAX_EVIDENCE_STILLS, PlayheadAnchor, PlayheadEvidence,
};
use crate::project::AudioSource;
use crate::provenance::{Actor, Provenance};
use crate::timeline::{Track, TrackKind};

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn clip_seg(id: u32, asset: u32, out: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, s(0), s(out)))
}

fn project_with_audio() -> Project {
    let mut p = Project::new();
    p.fps = Some(s(30));
    p.add_asset(
        "/media/a.mp4".into(),
        crate::testing::Probe::new().duration("4").audio().build(),
    )
    .unwrap();
    p.add_asset(
        "/media/b.mp4".into(),
        crate::testing::Probe::new().duration("4").build(),
    )
    .unwrap();
    p.timeline.tracks[0].segments = vec![clip_seg(1, 1, 2), clip_seg(2, 1, 2)];
    p.timeline.tracks.push(Track {
        kind: TrackKind::Audio,
        muted: false,
        sync: true,
        segments: vec![clip_seg(3, 1, 1)],
    });
    p
}

fn intent() -> Intent {
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        Actor::Agent("clip/0.1".into()),
        1,
        "Cut the opener".into(),
        7,
    );
    intent.id = 4;
    intent.base_revision = 7;
    intent.created = 123;
    intent
}

fn add_expectation(project: &mut Project, expect: Expectation) -> Annotation {
    let anchor = Anchor::Timeline {
        start: ClipPoint {
            clip: 1,
            source: s(0),
        },
        end: ClipPoint {
            clip: 1,
            source: s(1),
        },
    };
    let id = project
        .add_annotation(
            1,
            AnnotationKind::Expectation { expect },
            anchor,
            Provenance {
                actor: Actor::Agent("clip/0.1".into()),
                at: 1,
            },
        )
        .unwrap();
    project
        .annotations
        .iter()
        .find(|annotation| annotation.id == id)
        .cloned()
        .unwrap()
}

fn playhead() -> PlayheadEvidence {
    PlayheadEvidence {
        sequence_before: 1,
        sequence_after: 1,
        before: s(1),
        anchor: Some(PlayheadAnchor::Clip {
            clip: 1,
            source: s(0),
        }),
        explicit: None,
        after: s(1),
        moved: false,
    }
}

#[test]
fn bundle_reports_the_clip_diff_verdicts_refs_and_provenance() {
    let before = project_with_audio();
    let mut after = before.clone();
    after.timeline.tracks[0].segments = vec![clip_seg(1, 1, 1), clip_seg(4, 2, 1)];

    let pass = add_expectation(
        &mut after,
        Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    );
    let fail = add_expectation(
        &mut after,
        Expectation::Cam {
            asset: Some(2),
            group: None,
            tolerance_frames: 0,
        },
    );
    let unverifiable = add_expectation(
        &mut after,
        Expectation::WordsComplete {
            min_coverage: 1.0,
            transcript: Some("t1-0000000000000000".into()),
        },
    );
    let expectations = vec![pass, fail, unverifiable];

    let bundle = EvidenceBundle::build(
        &before,
        &after,
        &expectations,
        &intent(),
        playhead(),
        &AnalysisStores::empty(),
    );

    let provenance = &bundle.provenance;
    assert_eq!(provenance.intent, 4);
    assert_eq!(provenance.expert, "clip");
    assert_eq!(provenance.expert_version, "0.1");
    assert_eq!(provenance.actor, Actor::Agent("clip/0.1".into()));
    assert_eq!(provenance.base_revision, 7);
    assert_eq!(provenance.created, 123);

    assert_eq!(bundle.diff.sequences.len(), 1);
    let sequence = &bundle.diff.sequences[0];
    assert_eq!(sequence.sequence, 1);
    assert_eq!(sequence.before_duration, Some(s(4)));
    assert_eq!(sequence.after_duration, Some(s(2)));
    assert_eq!(sequence.duration_delta, s(-2));
    assert_eq!(sequence.tracks.len(), 1, "unchanged audio track omitted");
    let track = &sequence.tracks[0];
    assert_eq!(track.track, 0);
    assert_eq!(track.before_segments, Some(2));
    assert_eq!(track.after_segments, Some(2));
    assert_eq!(track.added_clips, vec![4]);
    assert_eq!(track.removed_clips, vec![2]);
    assert_eq!(track.changed_clips, vec![1]);
    assert!(track.segments_changed);
    assert_eq!(bundle.diff.playhead, playhead());

    let results: Vec<CheckResult> = bundle
        .expectations
        .iter()
        .map(|verdict| verdict.outcome.result)
        .collect();
    assert_eq!(
        results,
        vec![
            CheckResult::Pass,
            CheckResult::Fail,
            CheckResult::Unverifiable
        ]
    );
    assert_eq!(bundle.expectations[0].outcome.check, "cam");
    assert_eq!(bundle.expectations[2].outcome.check, "words_complete");
    assert!(
        bundle.expectations[2]
            .outcome
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("transcript")),
        "{:?}",
        bundle.expectations[2].outcome
    );

    assert_eq!(bundle.refs.stills.len(), 2);
    assert_eq!(
        bundle.refs.stills[0],
        crate::StillRef {
            sequence: 1,
            at: Seconds::new(1, 2),
            frame: 15,
            clip: Some(1),
        }
    );
    assert_eq!(
        bundle.refs.stills[1],
        crate::StillRef {
            sequence: 1,
            at: Seconds::new(3, 2),
            frame: 45,
            clip: Some(4),
        }
    );
    let sheet = bundle.refs.contact_sheet.as_ref().expect("contact sheet");
    assert_eq!(sheet.sequence, 1);
    assert_eq!(sheet.start, Seconds::new(1, 2));
    assert_eq!(sheet.end, Seconds::new(3, 2));
    assert_eq!(sheet.columns, crate::CONTACT_SHEET_COLUMNS);
    assert!(sheet.timestamps);

    assert_eq!(bundle.refs.audio_summary.len(), 1);
    let audio = &bundle.refs.audio_summary[0];
    assert_eq!(audio.sequence, 1);
    let old = audio.before.as_ref().expect("before audio");
    assert_eq!(old.duration, s(4));
    assert!(old.has_audio);
    assert_eq!(old.audio_source, AudioSource::Mix);
    assert_eq!((old.audio_tracks, old.audio_clips), (1, 1));
    let new = audio.after.as_ref().expect("after audio");
    assert_eq!(new.duration, s(2));
    assert!(new.has_audio);

    assert_eq!(bundle.refs.reports.len(), 1);
    let report = &bundle.refs.reports[0];
    assert_eq!(report.sequence, 1);
    assert_eq!(report.revision, after.revision);
    assert_eq!(report.frame_count, 60);
    assert_eq!(report.expectations, 3);

    // The whole report is public JSON state: exact times round-trip.
    let text = serde_json::to_string(&bundle).expect("bundle json");
    let decoded: EvidenceBundle = serde_json::from_str(&text).expect("bundle decode");
    assert_eq!(decoded, bundle);
}

#[test]
fn stills_audio_and_report_refs_are_bounded() {
    let mut before = Project::new();
    before.fps = Some(s(30));
    before
        .add_asset("/media/a.mp4".into(), crate::testing::probe_video("12"))
        .unwrap();
    before.add_sequence("Second", Some(s(30)), None).unwrap();
    before.add_sequence("Third", Some(s(30)), None).unwrap();
    let mut after = before.clone();
    for id in 1..=3 {
        let segments = if id == 1 {
            (1..=12).map(|id| clip_seg(id, 1, 1)).collect()
        } else {
            vec![clip_seg(1, 1, 1)]
        };
        after
            .sequences
            .iter_mut()
            .find(|sequence| sequence.id == id)
            .unwrap()
            .timeline
            .tracks[0]
            .segments = segments;
    }

    let bundle = EvidenceBundle::build(
        &before,
        &after,
        &[],
        &intent(),
        playhead(),
        &AnalysisStores::empty(),
    );
    assert_eq!(bundle.refs.stills.len(), MAX_EVIDENCE_STILLS);
    assert!(bundle.refs.stills.iter().all(|still| still.sequence == 1));
    assert_eq!(
        bundle.refs.audio_summary.len(),
        MAX_EVIDENCE_AUDIO_SUMMARIES
    );
    assert_eq!(bundle.refs.audio_summary[0].sequence, 1);
    assert_eq!(bundle.refs.audio_summary[1].sequence, 2);
    assert_eq!(bundle.refs.reports.len(), MAX_EVIDENCE_REPORTS);
    assert_eq!(bundle.refs.reports[0].sequence, 1);
    assert_eq!(bundle.refs.reports[0].frame_count, 360);
    assert_eq!(bundle.refs.reports[0].expectations, 0);
    assert_eq!(bundle.refs.reports[1].sequence, 2);
    let sheet = bundle.refs.contact_sheet.as_ref().expect("contact sheet");
    assert_eq!(sheet.sequence, 1);
    assert_eq!(sheet.start, Seconds::new(1, 2));
    assert_eq!(sheet.end, Seconds::new(15, 2));
}

#[test]
fn track_sync_change_is_reported() {
    let before = project_with_audio();
    let mut after = before.clone();
    after.timeline.tracks[1].sync = false;

    let bundle = EvidenceBundle::build(
        &before,
        &after,
        &[],
        &intent(),
        playhead(),
        &AnalysisStores::empty(),
    );
    let tracks = &bundle.diff.sequences[0].tracks;
    assert_eq!(tracks.len(), 1, "{:?}", bundle.diff);
    let track = &tracks[0];
    assert_eq!(track.track, 1);
    assert!(track.sync_changed);
    assert!(!track.muted_changed);
    assert!(!track.kind_changed);
    assert!(!track.segments_changed);
    assert_eq!(track.before_segments, Some(1));
    assert_eq!(track.after_segments, Some(1));
}

#[test]
fn still_fallback_uses_predicted_after_playhead() {
    let mut before = Project::new();
    before.fps = Some(s(30));
    before
        .add_asset("/media/a.mp4".into(), crate::testing::probe_video("4"))
        .unwrap();
    before.timeline.tracks[0].segments = vec![clip_seg(1, 1, 2), clip_seg(2, 1, 2)];
    let mut after = before.clone();
    after.timeline.tracks[0].segments = vec![clip_seg(2, 1, 2)];
    after.playhead = s(1);
    let landed = PlayheadEvidence {
        sequence_before: 1,
        sequence_after: 1,
        before: s(1),
        anchor: None,
        explicit: None,
        after: s(0),
        moved: true,
    };

    let bundle = EvidenceBundle::build(
        &before,
        &after,
        &[],
        &intent(),
        landed.clone(),
        &AnalysisStores::empty(),
    );
    assert_eq!(bundle.diff.playhead, landed);
    assert!(bundle.diff.sequences[0].tracks[0].added_clips.is_empty());
    assert!(bundle.diff.sequences[0].tracks[0].changed_clips.is_empty());
    assert_eq!(bundle.refs.stills.len(), 1);
    assert_eq!(
        bundle.refs.stills[0],
        crate::StillRef {
            sequence: 1,
            at: s(0),
            frame: 0,
            clip: None,
        }
    );
}

#[test]
fn preview_expectation_provenance_matches_apply_actor() {
    let mut doc = document();
    let actor = Actor::Agent("clip/0.1".into());
    let mut intent = Intent::proposed(
        "clip".into(),
        "0.1".into(),
        actor.clone(),
        1,
        "Preview provenance".into(),
        doc.revision(),
    );
    intent.expectations = vec![IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: s(0),
            },
            end: ClipPoint {
                clip: 1,
                source: s(1),
            },
        },
        expect: Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    }];

    let mut register = None;
    let (_, _, previewed) = doc
        .preview_intent_run(&intent, 0.0, &mut register)
        .expect("preview");
    assert_eq!(previewed.len(), 1);
    assert_eq!(previewed[0].provenance.actor, actor);
    assert!(doc.project().annotations.is_empty(), "preview is a read");

    let mut applied = document();
    applied.set_actor(intent.actor.clone());
    applied
        .apply_intent_with_alternate(
            None,
            intent.sequence,
            &intent.actions,
            &intent.expectations,
            None,
            0.0,
            &mut register,
        )
        .expect("apply");
    assert_eq!(
        previewed[0].provenance.actor,
        applied.project().annotations[0].provenance.actor
    );
}
