//! The expert's full vertical loop on the checked-in 2-cam fixture.

use nle_store::prelude::*;
mod common;

use std::process::Command;

use clip_expert::{RunOptions, SelectOptions, TranscriptFixture, propose, run, seed_transcript};
use nle_core::timeline::{Effect, Segment};
use nle_core::{Action, CanvasPreset, Fit, IntentSequence, IntentState, Seconds, TrackKind, Word};
use nle_expert_kit::{RunRecord, RunStatus};
use serde_json::Value;

#[test]
fn the_fixture_loop_proposes_applies_and_undoes_once() {
    let show = common::Show::new();
    show.add_overlay();
    let root = std::fs::canonicalize(show.root()).expect("canonical project root");
    let mut context = show.open();
    let media = context.media().expect("media.list");
    assert_eq!(media.assets.len(), 2, "the imported pool");
    let base_project = context.show().expect("the imported project");
    let base_sequence = base_project.active_sequence().clone();
    let base_active = base_project.active_id();
    let cam_b = base_project
        .media
        .iter()
        .find(|asset| {
            asset
                .path
                .file_name()
                .is_some_and(|name| name == "cam_b.mp4")
        })
        .map(|asset| asset.id)
        .expect("cam_b in the pool");
    let seeded = show.seed(&mut context);
    assert!(seeded.hash.starts_with("t1-"), "{}", seeded.hash);

    // `--propose-only` is the explicit stop before apply.
    let plans =
        clip_expert::plan(&mut context, &SelectOptions::default()).expect("plan the fixture clip");
    let proposal = propose(&mut context, &SelectOptions::default()).expect("propose");
    let intent = &proposal.intent;
    assert_eq!(intent.state, IntentState::Proposed);
    assert_eq!(intent.expert, "clip");
    assert_eq!(intent.expectations.len(), 1);
    assert!(
        intent.actions.iter().any(|action| matches!(
            action,
            Action::AddEffect {
                effect: Effect::Crop { .. },
                ..
            }
        )),
        "the plan carries a canvas-space crop: {:?}",
        intent.actions
    );
    assert_eq!(
        intent.scope.ranges.len(),
        2,
        "source read plus base-track timeline delete"
    );
    assert!(matches!(
        intent.sequence_plan,
        Some(IntentSequence::Derive { .. })
    ));
    assert_eq!(proposal.plan.candidate.label(), "second take is better");
    assert_eq!(proposal.plan.candidate.asset, seeded.asset);
    assert!(
        proposal.plan.audio.is_none(),
        "an embedded-audio show gets no audio actions"
    );
    assert!(
        matches!(
            &proposal.plan.sequence_plan,
            IntentSequence::Derive {
                audio_source: None,
                ..
            }
        ),
        "the embedded path keeps the source's audio mode"
    );
    assert_eq!(
        intent.payload["candidate"]["words"][0]["text"],
        Value::String("second".into())
    );
    assert_eq!(intent.payload["schema"], "clip.plan/8");
    let before = common::snapshot(&root);
    let workspace = context.workspace().to_path_buf();

    // A run applies directly: no approval step, no render job.
    let summary = run(
        &mut context,
        &RunOptions {
            prompt: "best highlight".into(),
            propose_only: false,
            options: SelectOptions::default(),
        },
    )
    .expect("run applies the clip");
    assert_eq!(summary.run.status, RunStatus::Applied);
    assert_eq!(summary.run.outputs.len(), 2, "portrait + landscape");
    assert_eq!(summary.run.outputs[0].label, "clip_01:9x16");
    assert!(
        summary.run.outputs[0]
            .sequence
            .is_some_and(|id| id > base_active)
    );
    let run_file = workspace.join(&summary.run_path);
    let stored: RunRecord =
        serde_json::from_slice(&std::fs::read(&run_file).expect("read run record"))
            .expect("parse run record");
    assert_eq!(stored.outputs.len(), 2);

    let project = context.show().expect("the applied project");
    let portrait_id = summary.run.outputs[0].sequence.expect("primary sequence");
    let landscape_id = summary.run.outputs[1].sequence.expect("alternate sequence");
    let portrait = project
        .sequence(portrait_id)
        .expect("the portrait sequence");
    assert_eq!(portrait.video, Some(CanvasPreset::Portrait9x16.size()));
    assert_eq!(portrait.fit, Fit::Cover);
    let landscape = project
        .sequence(landscape_id)
        .expect("the landscape sequence");
    let source_video = base_sequence.video.clone();
    assert_eq!(landscape.video, source_video);
    assert_eq!(landscape.fit, Fit::Stretch);

    let video = portrait
        .timeline
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
        .expect("a video track");
    let clips: Vec<_> = video
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Clip(clip) => Some(clip),
            _ => None,
        })
        .collect();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].id, plans.portrait.clip_id);
    assert_eq!(clips[0].asset, plans.portrait.candidate.asset);
    assert_eq!(clips[0].asset_in, plans.portrait.candidate.start);
    assert_eq!(clips[0].asset_out, plans.portrait.candidate.end);
    let planned: Vec<Effect> = plans
        .portrait
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect { clip, effect, .. } if *clip == plans.portrait.clip_id => {
                Some(effect.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(clips[0].effects, planned);
    assert!(matches!(clips[0].effects[0], Effect::Crop { .. }));

    // A clip is the base window plus its sound, not the show's overlays.
    let overlay = portrait
        .timeline
        .tracks
        .get(1)
        .expect("the derived copy keeps the track");
    assert!(
        overlay.segments.is_empty(),
        "the overlay is cleared: {:?}",
        overlay.segments
    );
    assert!(
        portrait
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
            .all(|segment| !matches!(segment, Segment::Clip(clip) if clip.asset == cam_b)),
        "no show overlay material survives in the clip"
    );
    assert_eq!(
        portrait.timeline.end(),
        plans.portrait.candidate.end - plans.portrait.candidate.start,
        "the derived sequence is the candidate duration"
    );

    let expectations: Vec<_> = project
        .annotations
        .iter()
        .filter(|annotation| annotation.sequence == portrait_id)
        .collect();
    assert_eq!(expectations.len(), 1);

    // One undo reverses the whole apply batch; sequences stay.
    context.use_sequence(portrait_id).expect("select portrait");
    context.undo().expect("one undo");
    let undone = context.show().expect("the undone project");
    assert_eq!(
        undone.active_id(),
        portrait_id,
        "the derived sequence stays"
    );
    assert_eq!(
        undone.active_sequence().timeline,
        base_sequence.timeline,
        "one undo restores the actions"
    );
    assert_eq!(
        undone
            .annotations
            .iter()
            .filter(|annotation| annotation.sequence == portrait_id)
            .count(),
        0,
        "the expectation was part of the batch"
    );

    // The expert writes only its own workspace (runs/intents) and nile state.
    let after = common::snapshot(&root);
    let engine_state = root.join(".nile");
    for path in after.keys().filter(|path| !before.contains_key(*path)) {
        if path.starts_with(&workspace)
            || path.starts_with(&engine_state)
            || path == &root.join("nile.json")
        {
            continue;
        }
        panic!("the expert wrote outside its workspace: {}", path.display());
    }
}

#[test]
fn the_mic_loop_composes_only_the_candidate_audio() {
    let show = common::Show::new_atem_mic();
    let mut context = show.open();
    let fixture = TranscriptFixture {
        asset: "cam_a.mp4".into(),
        words: vec![Word {
            text: "opening".into(),
            start: Seconds::new(1, 2),
            end: Seconds::new(3, 2),
        }],
    };
    seed_transcript(&mut context, &fixture).expect("seed a one-word transcript");
    let plans = clip_expert::plan(&mut context, &SelectOptions::default()).expect("plan");
    let plan = &plans.portrait;
    let audio = plan.audio.as_ref().expect("the mic is planned");
    assert_eq!(audio.parts.len(), 1, "{:?}", audio.parts);
    let part = &audio.parts[0];
    assert_eq!(part.source_start, plan.candidate.start);
    assert_eq!(part.source_end, plan.candidate.end);
    assert_eq!(part.timeline_start, Seconds::from_integer(0));
    assert_eq!(part.timeline_end, plan.candidate.end - plan.candidate.start);
    assert_eq!(audio.track, 1, "the mic track the import added");
    assert!(
        matches!(
            &plan.sequence_plan,
            IntentSequence::Derive {
                audio_source: Some(nle_core::AudioSource::Tracks),
                ..
            }
        ),
        "a mic clip keeps camera scratch audio out of the mix"
    );
    assert!(
        plan.actions.iter().any(|action| matches!(
            action,
            Action::DeleteRange { track, start: 0, .. } if *track == audio.track
        )),
        "the whole derived mic track is cleared: {:?}",
        plan.actions
    );
    assert!(
        plan.actions.iter().any(|action| matches!(
            action,
            Action::Paste { track, at, segment: Some(Segment::Clip(clip)), .. }
                if *track == audio.track
                    && *at == 0.0
                    && clip.asset == part.asset
                    && clip.asset_in == part.source_start
                    && clip.asset_out == part.source_end
        )),
        "the candidate mic window is pasted at zero: {:?}",
        plan.actions
    );

    let summary = run(
        &mut context,
        &RunOptions {
            prompt: "mic clip".into(),
            propose_only: false,
            options: SelectOptions::default(),
        },
    )
    .expect("run the mic clip");
    let sequence_id = summary.run.outputs[0].sequence.expect("portrait sequence");
    let project = context.show().expect("the applied project");
    let sequence = project.sequence(sequence_id).expect("the sequence");
    let video_end = sequence.timeline.tracks[plan.track].end();
    let expected = plan.candidate.end - plan.candidate.start;
    assert_eq!(video_end, expected, "the video is the candidate window");
    assert_eq!(
        sequence.timeline.end(),
        expected,
        "the derived sequence is the candidate duration"
    );
    let mic = &sequence.timeline.tracks[audio.track];
    assert_eq!(mic.end(), expected, "the mic track is not the whole show");
    let clip = match mic.segments.as_slice() {
        [Segment::Clip(clip)] => clip,
        other => panic!("the derived mic is one clip, got {other:?}"),
    };
    assert_eq!(clip.asset, part.asset);
    assert_eq!(clip.asset_in, part.source_start);
    assert_eq!(clip.asset_out, part.source_end);
    assert_eq!(
        clip.id,
        plan.clip_id + 1,
        "the audio id follows the video paste"
    );
}

#[test]
fn one_intent_proposes_and_applies_both_aspects() {
    let show = common::Show::new();
    let mut context = show.open();
    show.seed(&mut context);
    let proposals = propose(&mut context, &SelectOptions::default()).expect("propose");
    let intent = &proposals.intent;
    assert_eq!(intent.expectations.len(), 1, "primary work only");
    let alternate = intent.alternate.as_ref().expect("the 16:9 alternate");
    assert_eq!(intent.payload["schema"], "clip.plan/8");
    assert_eq!(intent.payload["aspect"], "9x16");
    assert_eq!(alternate.payload["schema"], "clip.plan/8");
    assert_eq!(alternate.payload["aspect"], "16x9");

    let summary = run(
        &mut context,
        &RunOptions {
            prompt: "both aspects".into(),
            propose_only: true,
            options: SelectOptions::default(),
        },
    )
    .expect("propose-only run");
    assert_eq!(summary.run.status, RunStatus::Proposed);
    assert_eq!(summary.run.outputs.len(), 2);
    assert!(
        summary
            .run
            .outputs
            .iter()
            .all(|o| o.state == IntentState::Proposed)
    );
    assert!(
        summary.run.outputs[0].intent > intent.id,
        "propose-only creates a fresh intent record and stops"
    );
    assert!(summary.run.outputs.iter().all(|o| o.sequence.is_none()));
}

#[test]
fn a_vertical_source_applies_a_keyed_crop() {
    use clip_expert::{Aspect, Candidate, CandidateSource, build_plan_aspect};
    use nle_core::{Action, Document, Project};

    let dir = tempfile::tempdir().expect("a temp project");
    let root = dir.path();
    let generated = Command::new("ffmpeg")
        .current_dir(root)
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=180x320:r=30:d=2",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-crf",
            "23",
            "-pix_fmt",
            "yuv420p",
            "vertical.mp4",
        ])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        generated.status.success(),
        "vertical fixture: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    for args in [
        &["init", "--force"][..],
        &[
            "sequence", "add", "Wide", "--width", "320", "--height", "180",
        ][..],
        &["sequence", "use", "2"][..],
        &["track", "add", "video"][..],
        &["add", "vertical.mp4", "--in", "0", "--out", "2"][..],
    ] {
        let out = Command::new(common::nile_bin())
            .current_dir(root)
            .arg("--project")
            .arg("nile.json")
            .args(args)
            .output()
            .expect("spawn nile");
        assert!(
            out.status.success(),
            "nile {args:?}:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let project = Project::load(&root.join("nile.json")).expect("the project");
    let asset = project
        .media
        .iter()
        .find(|asset| {
            asset
                .path
                .file_name()
                .is_some_and(|name| name == "vertical.mp4")
        })
        .expect("the vertical asset");
    let candidate = Candidate {
        source: CandidateSource::Deterministic,
        asset: asset.id,
        asset_name: "vertical.mp4".into(),
        start: Seconds::from_integer(0),
        end: Seconds::from_integer(2),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: "fixture".into(),
    };
    let plan = build_plan_aspect(&project, candidate, Aspect::Landscape).expect("landscape plan");
    let planned = plan
        .actions
        .iter()
        .find_map(|action| match action {
            Action::AddEffect {
                effect: Effect::Crop {
                    x, y, w, h, keys, ..
                },
                ..
            } => Some((*x, *y, *w, *h, keys.len())),
            _ => None,
        })
        .expect("the landscape plan adds a crop");
    assert!((planned.2 - 100.0).abs() < f64::EPSILON, "{planned:?}");
    assert!((planned.3 - 31.640_625).abs() < 0.01, "{planned:?}");
    assert!(
        planned.1 > 0.0 && planned.4 == 1,
        "one head key: {planned:?}"
    );

    let mut document = Document::new(project);
    let mut register = None;
    for action in &plan.actions {
        document
            .edit(action, 0.0, &mut register)
            .expect("apply the planned action");
    }
    let sequence = document
        .project()
        .sequence(plan.target_sequence)
        .expect("the source sequence");
    let clips: Vec<_> = sequence
        .timeline
        .tracks
        .iter()
        .flat_map(|track| &track.segments)
        .filter_map(|segment| match segment {
            Segment::Clip(clip) => Some(clip),
            _ => None,
        })
        .collect();
    let keyed: Vec<_> = clips
        .iter()
        .filter(|clip| clip.effects.iter().any(Effect::is_keyed_crop))
        .collect();
    assert_eq!(keyed.len(), 1, "exactly one keyed crop: {clips:?}");
    let effects = &keyed[0].effects;
    assert!(
        matches!(effects.first(), Some(Effect::Crop { .. })),
        "the canvas-space crop starts the stack: {effects:?}"
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Scale { .. })),
        "the fit-aware placement follows the crop: {effects:?}"
    );
    let Effect::Crop { w, h, keys, .. } = &effects[0] else {
        panic!("expected a crop");
    };
    assert!((w - 100.0).abs() < f64::EPSILON);
    assert!((h - 31.640_625).abs() < 0.01);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].at, Seconds::from_integer(0));
}
