//! The expert's full vertical loop on the checked-in 2-cam fixture.

mod common;

use std::process::Command;
use std::time::Duration;

use clip_expert::{
    SelectOptions, TranscriptFixture, deliver, propose, report_path, seed_transcript,
};
use nle_core::timeline::{Effect, Segment};
use nle_core::{
    Action, CanvasPreset, CheckResult, Fit, IntentSequence, IntentState, Seconds, TrackKind, Word,
};
use serde_json::Value;

#[test]
fn the_fixture_loop_proposes_applies_exports_checks_and_undoes_once() {
    let show = common::Show::new();
    show.add_overlay();
    // macOS reaches the temp dir through `/var -> /private/var`; the session
    // canonicalizes the root, so the snapshot must use the same spelling.
    let root = std::fs::canonicalize(show.root()).expect("canonical project root");
    let mut context = show.open();
    let media = context.media().expect("media.list");
    assert_eq!(media.assets.len(), 2, "the imported pool");
    let cam_a = media
        .assets
        .iter()
        .find(|asset| {
            asset
                .path
                .file_name()
                .is_some_and(|name| name == "cam_a.mp4")
        })
        .expect("cam_a in the pool");
    assert_eq!((cam_a.width, cam_a.height), (Some(320), Some(240)));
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
    let base_overlay = &base_sequence.timeline.tracks[1];
    assert!(
        base_overlay
            .segments
            .iter()
            .any(|segment| matches!(segment, Segment::Clip(_))),
        "the fixture's second video track holds an overlay clip"
    );

    let seeded = show.seed(&mut context);
    assert!(seeded.hash.starts_with("t1-"), "{}", seeded.hash);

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
    let intent_id = intent.id;
    drop(context);

    // The human gate is a separate command in a separate process.
    show.approve(intent_id);

    let before = common::snapshot(&root);
    let mut context = show.open();
    let workspace = context.workspace().to_path_buf();
    let escaped = deliver(
        &mut context,
        intent_id,
        Some(std::path::PathBuf::from("../escape.mp4")),
        Duration::from_secs(1),
    )
    .expect_err("an escaping output must be refused before apply");
    assert!(
        matches!(escaped, clip_expert::Error::OutsideWorkspace(_)),
        "{escaped:?}"
    );
    assert_eq!(
        context.intent(intent_id).expect("intent").state,
        IntentState::Approved,
        "the refused path did not apply the intent"
    );

    let delivery = deliver(&mut context, intent_id, None, Duration::from_secs(180))
        .expect("deliver the approved intent");

    assert_eq!(delivery.applied.intent.expert, "clip");
    assert_eq!(delivery.sequence, base_active + 1);
    assert_eq!(delivery.checks.checks.len(), 1);
    assert_eq!(delivery.checks.summary.fail, 0, "{:?}", delivery.checks);
    assert!(delivery.checks.summary.pass >= 1, "{:?}", delivery.checks);
    assert!(matches!(
        delivery.checks.checks[0].result,
        CheckResult::Pass
    ));
    assert_eq!(
        delivery.artifact.path,
        report_path(intent_id),
        "the report lands under reports/"
    );
    assert!(
        delivery.output.starts_with(&workspace),
        "{:?}",
        delivery.output
    );
    assert!(delivery.output.is_file(), "{:?}", delivery.output);
    let report_file = workspace.join(&delivery.artifact.path);
    let report: Value = serde_json::from_slice(&std::fs::read(&report_file).expect("read report"))
        .expect("parse report");
    assert_eq!(report["schema"], "clip.report/5");
    assert_eq!(report["intent"], intent_id);
    assert_eq!(report["candidate"]["words"][0]["text"], "second");
    assert_eq!(
        report["selection"],
        "deterministic transcript run; no model call"
    );
    assert!(report["checks"]["report"]["frame_count"].as_i64().unwrap() > 0);

    let project = context.show().expect("the applied project");
    assert_ne!(project.active_id(), base_active, "the derive became active");
    let target = project.active_sequence();
    assert_eq!(target.video, Some(CanvasPreset::Portrait9x16.size()));
    assert_eq!(target.fit, Fit::Cover);
    let video = target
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
    assert_eq!(clips[0].id, proposal.plan.clip_id);
    assert_eq!(clips[0].asset, proposal.plan.candidate.asset);
    assert_eq!(clips[0].asset_in, proposal.plan.candidate.start);
    assert_eq!(clips[0].asset_out, proposal.plan.candidate.end);
    let planned: Vec<Effect> = proposal
        .plan
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::AddEffect { clip, effect, .. } if *clip == proposal.plan.clip_id => {
                Some(effect.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(clips[0].effects, planned);
    assert!(matches!(clips[0].effects[0], Effect::Crop { .. }));

    // A clip is the base window plus its sound, not the show's overlays: the
    // source's second video track is cleared, so the derived duration is the
    // candidate's, not the material that followed it.
    let overlay = target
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
        target
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
            .all(|segment| !matches!(segment, Segment::Clip(clip) if clip.asset == cam_b)),
        "no show overlay material survives in the clip"
    );
    assert_eq!(
        target.timeline.end(),
        proposal.plan.candidate.end - proposal.plan.candidate.start,
        "the derived sequence is the candidate duration"
    );

    let expectations: Vec<_> = project
        .annotations
        .iter()
        .filter(|annotation| annotation.sequence == target.id)
        .collect();
    assert_eq!(expectations.len(), 1);

    // One undo reverses the whole apply batch: the base cut comes back and
    // the expectation goes with it. Sequence creation itself is not undoable.
    context.undo().expect("one undo");
    let undone = context.show().expect("the undone project");
    assert_eq!(undone.active_id(), target.id, "the derived sequence stays");
    assert_eq!(
        undone.active_sequence().timeline,
        base_sequence.timeline,
        "one undo restores the actions"
    );
    assert_eq!(
        undone
            .annotations
            .iter()
            .filter(|annotation| annotation.sequence == target.id)
            .count(),
        0,
        "the expectation was part of the batch"
    );
    assert!(report_file.is_file(), "the report survives the undo");

    // The expert's direct writes stay in its workspace. nile's own state
    // (`nile.json`, `.nile/`) is the engine's, not the expert's.
    let after = common::snapshot(&root);
    check_workspace(&before, &after, &root, &workspace);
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
    let proposal = propose(&mut context, &SelectOptions::default()).expect("propose");
    let plan = &proposal.plan;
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
    let intent_id = proposal.intent.id;
    drop(context);

    show.approve(intent_id);
    let mut context = show.open();
    let delivery = deliver(&mut context, intent_id, None, Duration::from_secs(180))
        .expect("deliver the mic clip");
    assert!(delivery.output.is_file(), "{:?}", delivery.output);

    let project = context.show().expect("the delivered project");
    let sequence = project
        .sequence(delivery.sequence)
        .expect("the delivered sequence");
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

    let report_file = context.workspace().join(&delivery.artifact.path);
    let report: Value = serde_json::from_slice(&std::fs::read(&report_file).expect("read report"))
        .expect("parse report");
    assert_eq!(report["schema"], "clip.report/5");
    assert_eq!(report["audio"]["parts"][0]["timeline_start"], "0/1");

    let seconds = nle_core::secs_f64(&expected);
    let exported = common::duration_seconds(&delivery.output);
    assert!(
        (exported - seconds).abs() < 0.1,
        "export {exported} s, expected {seconds} s"
    );
}

fn check_workspace(
    before: &std::collections::BTreeMap<std::path::PathBuf, (u64, Option<std::time::SystemTime>)>,
    after: &std::collections::BTreeMap<std::path::PathBuf, (u64, Option<std::time::SystemTime>)>,
    root: &std::path::Path,
    workspace: &std::path::Path,
) {
    let engine_state = root.join(".nile");
    for path in after.keys().filter(|path| !before.contains_key(*path)) {
        if path.starts_with(workspace)
            || path.starts_with(&engine_state)
            || path == &root.join("nile.json")
        {
            continue;
        }
        panic!("the expert wrote outside its workspace: {}", path.display());
    }
}

#[test]
fn the_fixture_angle_loop_proposes_applies_and_delivers() {
    let show = common::Show::new_atem();
    show.add_overlay();
    let mut context = show.open();
    let fixture = TranscriptFixture {
        asset: "cam_a.mp4".into(),
        words: vec![Word {
            text: "opening".into(),
            start: Seconds::new(1, 10),
            end: Seconds::new(9, 5),
        }],
    };
    seed_transcript(&mut context, &fixture).expect("seed the first part");
    let options = SelectOptions {
        angles: true,
        angle_hold: Seconds::new(4, 25),
        padding: Seconds::from_integer(0),
        ..SelectOptions::default()
    };
    let proposal = propose(&mut context, &options).expect("an angle proposal");
    assert!(
        proposal.plan.angles.len() >= 2,
        "the fixture has two base cameras: {:?}",
        proposal.plan.angles
    );
    assert!(
        proposal
            .plan
            .actions
            .iter()
            .any(|action| matches!(action, Action::DeleteRange { start: 0, .. })),
        "an angle plan clears the program first"
    );
    let intent = proposal.intent.id;
    let clips = proposal.plan.angles.len();
    let first_id = proposal.plan.clip_id;
    drop(context);

    show.approve(intent);
    let mut context = show.open();
    let delivery = deliver(&mut context, intent, None, Duration::from_secs(180))
        .expect("deliver the angle plan");
    assert_eq!(delivery.checks.summary.fail, 0, "{:?}", delivery.checks);

    let project = context.show().expect("the delivered project");
    let sequence = project
        .sequence(delivery.sequence)
        .expect("the delivered sequence");
    let pasted = sequence.timeline.tracks[0]
        .segments
        .iter()
        .filter_map(|segment| match segment {
            Segment::Clip(clip) => Some(clip),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pasted.len(), clips, "one clip per angle span");
    assert_eq!(pasted[0].id, first_id, "the predicted first id is real");
    assert!(
        pasted.windows(2).all(|pair| pair[0].id < pair[1].id),
        "the pasted ids are sequential"
    );
    assert!(
        pasted
            .iter()
            .all(|clip| { matches!(clip.effects.first(), Some(Effect::Crop { .. })) }),
        "every angle has its own crop"
    );
}

#[test]
fn one_intent_proposes_and_delivers_both_aspects() {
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
    assert!(
        proposals.portrait.actions.iter().any(|action| matches!(
            action,
            Action::AddEffect {
                effect: Effect::Crop { .. },
                ..
            }
        )),
        "the portrait plan crops"
    );
    assert!(
        !proposals
            .landscape
            .actions
            .iter()
            .any(|action| matches!(action, Action::AddEffect { .. })),
        "the source-aspect plan adds no crop"
    );
    assert!(
        matches!(
            proposals.landscape.sequence_plan,
            IntentSequence::Derive {
                canvas: None,
                fit: None,
                ..
            }
        ),
        "landscape inherits the source canvas and fit"
    );
    let source_video = context
        .show()
        .expect("the source project")
        .active_sequence()
        .video
        .clone();
    let intent_id = intent.id;
    drop(context);

    show.approve(intent_id);
    let mut context = show.open();
    let deliveries =
        clip_expert::deliver_all(&mut context, intent_id, None, Duration::from_secs(180))
            .expect("deliver both aspects");
    let alternate = deliveries.alternate.as_ref().expect("the 16:9 file");
    assert_eq!(
        deliveries.primary.report.aspect,
        Some(clip_expert::Aspect::Portrait)
    );
    assert_eq!(
        alternate.report.aspect,
        Some(clip_expert::Aspect::Landscape)
    );
    assert_eq!(
        deliveries
            .primary
            .output
            .file_name()
            .and_then(|name| name.to_str()),
        Some(format!("intent-{intent_id}-9x16.mp4").as_str())
    );
    assert_eq!(
        alternate.output.file_name().and_then(|name| name.to_str()),
        Some(format!("intent-{intent_id}-16x9.mp4").as_str())
    );
    assert!(deliveries.primary.output.is_file());
    assert!(alternate.output.is_file());
    assert_eq!(
        deliveries.primary.artifact.path,
        clip_expert::report_path(intent_id)
    );
    assert_eq!(
        alternate.artifact.path,
        clip_expert::report_path_for(intent_id, Some(clip_expert::Aspect::Landscape))
    );
    assert_eq!(deliveries.primary.checks.summary.fail, 0);
    assert_eq!(alternate.checks.summary.fail, 0);
    let listed = clip_expert::deliverables(&mut context, None, false).expect("list deliverables");
    assert_eq!(listed.clips.len(), 2, "{:?}", listed.clips);
    assert_eq!(
        listed
            .clips
            .iter()
            .filter_map(|clip| clip.aspect.as_deref())
            .collect::<Vec<_>>(),
        vec!["16x9", "9x16"]
    );

    let project = context.show().expect("the applied project");
    let portrait = project
        .sequence(deliveries.primary.sequence)
        .expect("the portrait sequence");
    assert_eq!(portrait.video, Some(CanvasPreset::Portrait9x16.size()));
    let landscape = project
        .sequence(alternate.sequence)
        .expect("the landscape sequence");
    assert_eq!(landscape.video, source_video);
    assert_eq!(landscape.fit, Fit::Stretch);
}

/// The landscape plan must turn a vertical camera into a keyed height window,
/// and that effect must survive the real catalog apply path. Hand-authoring
/// the crop in an engine test would pass even if this planner regressed.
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
