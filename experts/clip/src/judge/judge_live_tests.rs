use super::*;
use nle_core::timeline::{Clip, Segment, TrackKind};
use nle_core::{Asset, MediaGroup, MediaPart, Seconds, Word};
use std::collections::BTreeMap;

use crate::candidate::{Candidate, CandidateSource, SelectOptions};

fn asset(id: u32, name: &str) -> Asset {
    Asset {
        id,
        path: name.into(),
        probe: nle_core::testing::Probe::new().duration("60").build(),
    }
}

fn part(asset: u32) -> MediaPart {
    MediaPart {
        asset,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(60),
    }
}

fn project() -> Project {
    let mut project = Project::new();
    project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    for (id, name) in [(1, "a.mp4"), (2, "b.mp4"), (3, "c.mp4")] {
        project.media.push(asset(id, name));
    }
    for cam in 1..=3 {
        project
            .groups
            .push(MediaGroup::new(cam, format!("CAM {cam}"), vec![part(cam)]));
    }
    project
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Video);
    project.active_sequence_mut().timeline.tracks[0]
        .segments
        .push(Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(60),
        )));
    project
}

fn candidate() -> Candidate {
    Candidate {
        asset: 1,
        asset_name: "a.mp4".into(),
        start: Seconds::from_integer(10),
        end: Seconds::from_integer(20),
        moments: Vec::new(),
        words: vec![
            Word {
                text: "hello".into(),
                start: Seconds::new(50, 5),
                end: Seconds::new(21, 2),
            },
            Word {
                text: "work".into(),
                start: Seconds::new(106, 10),
                end: Seconds::from_integer(11),
            },
            Word {
                text: "again".into(),
                start: Seconds::from_integer(15),
                end: Seconds::new(77, 5),
            },
        ],
        score: 1,
        rationale: "test".into(),
        source: CandidateSource::Selection,
    }
}

fn per_cam() -> PerCam {
    BTreeMap::from([
        (
            1,
            crate::visual::CamScore {
                luma: 100.0,
                motion: 1.0,
                frames: 10,
                ..Default::default()
            },
        ),
        (
            2,
            crate::visual::CamScore {
                luma: 90.0,
                motion: 1.0,
                frames: 10,
                ..Default::default()
            },
        ),
        (
            3,
            crate::visual::CamScore {
                luma: 80.0,
                motion: 1.0,
                frames: 10,
                ..Default::default()
            },
        ),
    ])
}

fn material_frame(cam: u32, t: f64) -> Frame {
    Frame {
        cam: Some(cam),
        t: Some(t),
        material: Some(crate::frames::Point {
            x: Some(0.5),
            y: None,
            frac: Some(0.01),
        }),
        ..Frame::default()
    }
}

#[test]
fn the_prompt_names_cameras_work_live_cut_and_speech() {
    let mut frames = FrameSet::new();
    frames.insert(2, vec![material_frame(2, 10.0), material_frame(2, 11.0)]);
    let prompt = judge_prompt(
        &project(),
        &candidate(),
        &per_cam(),
        &frames,
        1,
        [2, 3],
        &[],
        &[],
        3,
    );
    assert!(
        prompt.contains("top to bottom: CAM 1, CAM 2, CAM 3"),
        "{prompt}"
    );
    assert!(
        prompt.contains("The live cut inside this clip is: CAM 1"),
        "{prompt}"
    );
    assert!(prompt.contains("Camera roles:"), "{prompt}");
    assert!(prompt.contains("Measured material coverage"), "{prompt}");
    assert!(prompt.contains("prefer the CLOSEST camera"), "{prompt}");
    assert!(
        prompt.contains("return at least 2 contiguous spans"),
        "a 10 s moment must ask for multiple spans: {prompt}"
    );
    assert!(
        prompt.contains("CAM 2: work in 100% of frames at x≈50%"),
        "{prompt}"
    );
    assert!(prompt.contains("[0.0-1.0s] hello work"), "{prompt}");
    assert!(prompt.contains("[5.0-5.4s] again"), "{prompt}");
    assert!(prompt.contains("Return ONLY JSON"), "{prompt}");
}

#[test]
fn brightness_uses_frames_then_the_score() {
    let mut frames = FrameSet::new();
    frames.insert(
        3,
        (10..14)
            .map(|t| Frame {
                cam: Some(3),
                t: Some(t as f64),
                luma3: Some([40.0, 40.0, 40.0]),
                ..Frame::default()
            })
            .collect(),
    );
    assert_eq!(
        brightness_fact(3, &frames, &per_cam()),
        "CAM 3: brightness 40 ±0"
    );
    assert_eq!(
        brightness_fact(1, &frames, &per_cam()),
        "CAM 1: brightness 100"
    );
    assert_eq!(
        brightness_fact(9, &frames, &per_cam()),
        "CAM 9: brightness n/a"
    );
}

#[test]
fn first_json_object_skips_prose_and_stops_at_the_first_answer() {
    let text =
        "thinking\n```json\n{\"best_cam\":2,\"reason\":\"a } brace\"}\n```\n{\"best_cam\":3}";
    assert_eq!(
        first_json_object(text),
        Some("{\"best_cam\":2,\"reason\":\"a } brace\"}")
    );
    assert_eq!(first_json_object("no object"), None);
    assert_eq!(first_json_object("{\"cam\":1"), None);
}

#[cfg(unix)]
fn fake_judge(dir: &std::path::Path, answer: &str) -> JudgeOptions {
    use std::os::unix::fs::PermissionsExt;

    let bin = dir.join("judge.sh");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\n\
             [ \"$1\" = run ] || exit 3\n\
             pwd > \"{}\"\n\
             case \" $* \" in *\" -f \"*) ;; *) exit 4;; esac\n\
             cat \"{}\"\n",
            dir.join("cwd.txt").display(),
            dir.join("reply.ndjson").display()
        ),
    )
    .expect("script");
    let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&bin, permissions).expect("chmod");
    let event = serde_json::json!({"type": "text", "part": {"text": answer}}).to_string();
    std::fs::write(dir.join("reply.ndjson"), format!("{event}\n")).expect("reply");
    let sheet = dir.join("sheet.jpg");
    std::fs::write(&sheet, b"not an image").expect("sheet");
    JudgeOptions {
        sheet,
        model: "test/model".into(),
        bin,
        agent: "general".into(),
        dir: dir.to_path_buf(),
        timeout: Duration::from_secs(10),
    }
}

#[cfg(unix)]
fn live_options(judge: JudgeOptions) -> SelectOptions {
    SelectOptions {
        angles: true,
        judge: Some(judge),
        ..SelectOptions::default()
    }
}

#[cfg(unix)]
#[test]
fn a_live_judge_reply_is_clip_relative() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = live_options(fake_judge(
        dir.path(),
        r#"{"best_cam":1,"spans":[{"start":0,"end":5,"cam":3},{"start":5,"end":10,"cam":1}]}"#,
    ));
    let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(
        (spans[0].asset, spans[0].start, spans[0].end),
        (3, Seconds::from_integer(10), Seconds::from_integer(15))
    );
    assert_eq!(
        (spans[1].asset, spans[1].start, spans[1].end),
        (1, Seconds::from_integer(15), Seconds::from_integer(20))
    );
}

#[cfg(unix)]
#[test]
fn a_fake_judge_binary_plans_its_reply() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = live_options(fake_judge(dir.path(), r#"{"best_cam":3,"reason":"fake"}"#));
    let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].asset, 3);
    let cwd = std::fs::read_to_string(dir.path().join("cwd.txt")).expect("cwd");
    assert_eq!(
        std::fs::canonicalize(cwd.trim()).expect("canonical cwd"),
        std::fs::canonicalize(dir.path()).expect("canonical dir")
    );
}

#[cfg(unix)]
#[test]
fn an_empty_keep_reply_falls_back_like_a_fixture() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = live_options(fake_judge(
        dir.path(),
        r#"{"best_cam":null,"reason":"keep","spans":[],"segments":[]}"#,
    ));
    let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
    let expected = crate::angles::plan_angles(&project(), &candidate(), options.angle_hold);
    let key = |span: &crate::angles::AngleSpan| (span.asset, span.start, span.end);
    assert!(
        !expected.is_empty(),
        "the base clip gives the fallback a plan"
    );
    assert_eq!(
        spans.iter().map(key).collect::<Vec<_>>(),
        expected.iter().map(key).collect::<Vec<_>>()
    );
}

#[cfg(unix)]
#[test]
fn an_all_dead_camera_set_is_not_judged() {
    let dir = tempfile::tempdir().expect("temp dir");
    let per_cam = dir.path().join("per-cam.json");
    std::fs::write(
        &per_cam,
        r#"{"per_cam":{
          "1":{"score":0.1,"sharp":1,"luma":10,"frames_with_face":0,"frames":10,"motion":0},
          "2":{"score":0.1,"sharp":1,"luma":10,"frames_with_face":0,"frames":10,"motion":0}
        }}"#,
    )
    .expect("per-cam");
    let options = SelectOptions {
        angles: true,
        per_cam: Some(per_cam),
        judge: Some(JudgeOptions {
            sheet: dir.path().join("sheet.jpg"),
            model: "test/model".into(),
            bin: dir.path().join("missing-judge"),
            agent: "general".into(),
            dir: dir.path().to_path_buf(),
            timeout: Duration::from_secs(10),
        }),
        ..SelectOptions::default()
    };
    let spans = crate::plan::planned_angles(&project(), &candidate(), &options)
        .expect("fallback, not a model call");
    let expected = crate::angles::plan_angles(&project(), &candidate(), options.angle_hold);
    assert!(
        !expected.is_empty(),
        "the base clip gives the fallback a plan"
    );
    let key = |span: &crate::angles::AngleSpan| (span.asset, span.start, span.end);
    assert_eq!(
        spans.iter().map(key).collect::<Vec<_>>(),
        expected.iter().map(key).collect::<Vec<_>>()
    );
}

#[cfg(unix)]
#[test]
fn null_reply_fields_are_tolerated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = live_options(fake_judge(
        dir.path(),
        r#"{"best_cam":3,"reason":null,"spans":null,"reject_flags":null}"#,
    ));
    let spans = crate::plan::planned_angles(&project(), &candidate(), &options).expect("plan");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].asset, 3);
}

#[cfg(unix)]
#[test]
fn a_segments_only_live_reply_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let options = live_options(fake_judge(
        dir.path(),
        r#"{"best_cam":null,"spans":[],"segments":[{"index":0,"cam":3}]}"#,
    ));
    let error =
        crate::plan::planned_angles(&project(), &candidate(), &options).expect_err("segments-only");
    assert!(error.to_string().contains("segments"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_project_without_cam_groups_is_not_judged() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut plain = Project::new();
    plain.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    plain.media.push(asset(1, "a.mp4"));
    plain.media.push(asset(2, "b.mp4"));
    plain
        .active_sequence_mut()
        .timeline
        .add_track(TrackKind::Video);
    plain.active_sequence_mut().timeline.tracks[0]
        .segments
        .push(Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(60),
        )));
    let options = SelectOptions {
        angles: true,
        judge: Some(JudgeOptions {
            sheet: dir.path().join("sheet.jpg"),
            model: "test/model".into(),
            bin: dir.path().join("missing-judge"),
            agent: "general".into(),
            dir: dir.path().to_path_buf(),
            timeout: Duration::from_secs(10),
        }),
        ..SelectOptions::default()
    };
    let spans = crate::plan::planned_angles(&plain, &candidate(), &options)
        .expect("fallback, not a model call");
    let expected = crate::angles::plan_angles(&plain, &candidate(), options.angle_hold);
    assert!(
        !expected.is_empty(),
        "the base clip gives the fallback a plan"
    );
    let key = |span: &crate::angles::AngleSpan| (span.asset, span.start, span.end);
    assert_eq!(
        spans.iter().map(key).collect::<Vec<_>>(),
        expected.iter().map(key).collect::<Vec<_>>()
    );
}

#[cfg(unix)]
#[test]
fn a_failing_judge_names_the_configured_binary() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let bin = dir.path().join("bad-judge");
    std::fs::write(&bin, "#!/bin/sh\nexit 3\n").expect("script");
    let mut permissions = std::fs::metadata(&bin).expect("stat").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&bin, permissions).expect("chmod");
    let sheet = dir.path().join("sheet.jpg");
    std::fs::write(&sheet, b"not an image").expect("sheet");
    let judge = JudgeOptions {
        sheet,
        model: "test/model".into(),
        bin,
        agent: "general".into(),
        dir: dir.path().to_path_buf(),
        timeout: Duration::from_secs(10),
    };
    let error = run_live_judge(&judge, "prompt").expect_err("failed child");
    assert!(error.to_string().contains("bad-judge exited"), "{error}");
}

#[test]
fn judge_cameras_skip_dead_cams_but_keep_partial_rows() {
    let mut per_cam = per_cam();
    per_cam.get_mut(&2).expect("cam 2").luma = 10.0;
    assert_eq!(
        judge_cameras(&project(), &candidate(), &per_cam, &[]),
        vec![1, 3]
    );
    per_cam.get_mut(&1).expect("cam 1").luma = 10.0;
    per_cam.get_mut(&3).expect("cam 3").luma = 10.0;
    assert!(judge_cameras(&project(), &candidate(), &per_cam, &[]).is_empty());

    // A usable camera with a short part is still a sheet row; clipgen's
    // judgeCams do not filter range coverage.
    let mut short = project();
    short.groups[0].parts[0] = MediaPart {
        asset: 1,
        group_start: Seconds::from_integer(0),
        file_start: Seconds::from_integer(0),
        duration: Seconds::from_integer(5),
    };
    let one = BTreeMap::from([(
        1,
        crate::visual::CamScore {
            luma: 100.0,
            motion: 1.0,
            ..Default::default()
        },
    )]);
    assert_eq!(judge_cameras(&short, &candidate(), &one, &[]), vec![1]);
    let prompt = judge_prompt(
        &short,
        &candidate(),
        &one,
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        3,
    );
    assert!(
        prompt.contains("The live cut inside this clip is: CAM 1. "),
        "{prompt}"
    );

    // A project with no `CAM n` groups has no rows, even with scores.
    let mut plain = Project::new();
    plain.active_sequence_mut().fps = Some(Seconds::from_integer(30));
    plain.media.push(asset(1, "a.mp4"));
    assert!(judge_cameras(&plain, &candidate(), &PerCam::new(), &[]).is_empty());
    assert!(judge_cameras(&plain, &candidate(), &one, &[]).is_empty());
}

#[test]
fn the_judge_allowlist_excludes_holding_slides() {
    let mut project = project();
    project.media.push(asset(8, "slide.mp4"));
    project
        .groups
        .push(MediaGroup::new(8, "CAM 8", vec![part(8)]));
    let allowed = [1, 2, 3, 4];
    assert_eq!(
        judge_cameras(&project, &candidate(), &PerCam::new(), &allowed),
        vec![1, 2, 3]
    );
    let prompt = judge_prompt(
        &project,
        &candidate(),
        &PerCam::new(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &allowed,
        3,
    );
    assert!(!prompt.contains("CAM 8"), "{prompt}");

    // A reply that names the excluded slide is not an angle.
    let reply = crate::judge::JudgeReply {
        best_cam: Some(8),
        confidence: None,
        reason: String::new(),
        spans: Vec::new(),
        segments: Vec::new(),
        reject_flags: Vec::new(),
    };
    let spans = crate::judge::plan_judged_angles_full(
        &project,
        &candidate(),
        &reply,
        &PerCam::new(),
        [2, 3],
        &FrameSet::new(),
        1,
        &allowed,
        true,
        false,
        &[],
    );
    assert!(spans.is_empty(), "an excluded slide is not an angle");
}

#[test]
fn a_programme_candidate_is_not_named_as_a_camera() {
    let mut project = project();
    project.media.push(asset(4, "programme.mp4"));
    project
        .groups
        .push(MediaGroup::new(4, "PRG", vec![part(4)]));
    let mut candidate = candidate();
    candidate.asset = 4;
    candidate.asset_name = "programme.mp4".into();
    let prompt = judge_prompt(
        &project,
        &candidate,
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        3,
    );
    assert!(
        prompt.contains("not one of the project's camera assets"),
        "{prompt}"
    );
    assert!(!prompt.contains("CAM programme.mp4"), "{prompt}");
}

#[test]
fn a_dead_live_camera_is_not_called_a_programme() {
    let mut per_cam = per_cam();
    per_cam.get_mut(&1).expect("cam 1").luma = 10.0;
    let prompt = judge_prompt(
        &project(),
        &candidate(),
        &per_cam,
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        3,
    );
    assert!(
        prompt
            .contains("The live cut inside this clip is: CAM 1, which is not in the judged rows."),
        "{prompt}"
    );
    assert!(!prompt.contains("camera assets"), "{prompt}");
}

#[test]
fn prompt_names_exact_sheet_column_times() {
    let prompt = judge_prompt(
        &project(),
        &candidate(),
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        3,
    );
    assert!(
        prompt.contains("Sheet columns are at clip-relative times [0.0s, 3.3s, 6.7s]"),
        "{prompt}"
    );
    let five = judge_prompt(
        &project(),
        &candidate(),
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &[],
        &[],
        5,
    );
    assert!(
        five.contains("[0.0s, 2.0s, 4.0s, 6.0s, 8.0s]"),
        "five columns use duration * c / 5: {five}"
    );
}

#[test]
fn human_directives_reach_the_live_prompt() {
    let prompt = judge_prompt(
        &project(),
        &candidate(),
        &per_cam(),
        &FrameSet::new(),
        1,
        [2, 3],
        &["keep CAM 2 on the host".into()],
        &[],
        3,
    );
    assert!(
        prompt.contains("HUMAN DIRECTIVES") && prompt.contains("- keep CAM 2 on the host"),
        "{prompt}"
    );
}
#[cfg(unix)]
#[test]
fn a_composite_judges_each_moment_with_its_own_sheet() {
    let first = tempfile::tempdir().expect("first dir");
    let second = tempfile::tempdir().expect("second dir");
    let options = SelectOptions {
        angles: true,
        moment_judges: vec![
            fake_judge(
                first.path(),
                r#"{"best_cam":null,"spans":[{"start":0,"end":5,"cam":3}]}"#,
            ),
            fake_judge(second.path(), r#"{"best_cam":1}"#),
        ],
        ..SelectOptions::default()
    };
    let mut candidate = candidate();
    candidate.start = Seconds::from_integer(10);
    candidate.end = Seconds::from_integer(25);
    candidate.moments = vec![
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(15),
        },
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(20),
            end: Seconds::from_integer(25),
        },
    ];
    let spans = crate::plan::planned_angles(&project(), &candidate, &options).expect("plan");
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(
        (spans[0].asset, spans[0].start, spans[0].end),
        (3, Seconds::from_integer(10), Seconds::from_integer(15))
    );
    assert_eq!(
        (spans[1].asset, spans[1].start, spans[1].end),
        (1, Seconds::from_integer(20), Seconds::from_integer(25))
    );
}

#[cfg(unix)]
#[test]
fn a_composite_splice_does_not_repeat_the_same_camera() {
    let first = tempfile::tempdir().expect("first dir");
    let second = tempfile::tempdir().expect("second dir");
    let options = SelectOptions {
        angles: true,
        moment_judges: vec![
            fake_judge(first.path(), r#"{"best_cam":1}"#),
            fake_judge(second.path(), r#"{"best_cam":1}"#),
        ],
        ..SelectOptions::default()
    };
    let mut candidate = candidate();
    candidate.start = Seconds::from_integer(10);
    candidate.end = Seconds::from_integer(25);
    candidate.moments = vec![
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(15),
        },
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(20),
            end: Seconds::from_integer(25),
        },
    ];
    let spans = crate::plan::planned_angles(&project(), &candidate, &options).expect("plan");
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_ne!(
        spans[0].asset, spans[1].asset,
        "a non-contiguous splice must not jumpcut on the same camera: {spans:?}"
    );
    assert_eq!(
        spans[1].asset, 2,
        "the equal-length later span moves to CAM 2"
    );
}

#[cfg(unix)]
#[test]
fn a_composite_splice_respects_judge_cams_and_scores() {
    let first = tempfile::tempdir().expect("first dir");
    let second = tempfile::tempdir().expect("second dir");
    let mut candidate = candidate();
    candidate.start = Seconds::from_integer(10);
    candidate.end = Seconds::from_integer(25);
    candidate.moments = vec![
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(15),
        },
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(20),
            end: Seconds::from_integer(25),
        },
    ];
    let options = SelectOptions {
        angles: true,
        judge_cams: vec![1],
        moment_judges: vec![
            fake_judge(first.path(), r#"{"best_cam":1}"#),
            fake_judge(second.path(), r#"{"best_cam":1}"#),
        ],
        ..SelectOptions::default()
    };
    let spans = crate::plan::planned_angles(&project(), &candidate, &options).expect("plan");
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(spans[1].asset, 1, "a splice cannot escape --judge-cams");

    let scores = tempfile::tempdir().expect("scores dir");
    let path = scores.path().join("per-cam.json");
    std::fs::write(
        &path,
        r#"{"per_cam":{"3":{"score":0.8,"sharp":300.0,"luma":100.0,"frames_with_face":0,"frames":10,"motion":1.0}}}"#,
    )
    .expect("scores");
    let options = SelectOptions {
        angles: true,
        per_cam: Some(path),
        moment_judges: vec![
            fake_judge(first.path(), r#"{"best_cam":1}"#),
            fake_judge(second.path(), r#"{"best_cam":1}"#),
        ],
        ..SelectOptions::default()
    };
    let spans = crate::plan::planned_angles(&project(), &candidate, &options).expect("plan");
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert_eq!(
        spans[1].asset, 3,
        "a splice picks only a scored usable camera: {spans:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_composite_with_the_wrong_number_of_sheets_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let options = SelectOptions {
        angles: true,
        moment_judges: vec![fake_judge(dir.path(), r#"{"best_cam":1}"#)],
        ..SelectOptions::default()
    };
    let mut candidate = candidate();
    candidate.moments = vec![
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(10),
            end: Seconds::from_integer(15),
        },
        crate::candidate::CandidateMoment {
            start: Seconds::from_integer(20),
            end: Seconds::from_integer(25),
        },
    ];
    let error = crate::plan::planned_angles(&project(), &candidate, &options)
        .expect_err("one sheet cannot judge two moments");
    assert!(
        error.to_string().contains("one --judge-sheet per moment"),
        "{error}"
    );
}

#[path = "judge_policy_tests.rs"]
mod policy;
