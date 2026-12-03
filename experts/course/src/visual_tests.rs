use super::*;

fn live(cam: f64) -> FrameSample {
    FrameSample {
        cam: Some(cam),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity {
            mag: Some(1_200_000.0),
        }),
    }
}

fn frozen(cam: f64) -> FrameSample {
    FrameSample {
        cam: Some(cam),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity { mag: Some(10.0) }),
    }
}

fn black(cam: f64) -> FrameSample {
    FrameSample {
        cam: Some(cam),
        luma: Some(0.0),
        faces: Vec::new(),
        activity: Some(Activity { mag: Some(0.0) }),
    }
}

fn face() -> FrameSample {
    FrameSample {
        cam: Some(1.0),
        luma: Some(70.0),
        faces: vec![FaceBox { x: Some(0.5) }],
        activity: Some(Activity {
            mag: Some(1_000_000.0),
        }),
    }
}

#[test]
fn moving_work_cams_are_live() {
    let score = score_evidence(
        &[live(2.0), live(2.0), live(3.0), face()],
        ScoreOptions::default(),
    );
    assert_eq!(score.verdict, VisualVerdict::Live);
    assert_eq!(score.motion_share, 1.0);
    assert_eq!(score.face_share, 1.0);
}

#[test]
fn a_frozen_work_cam_is_static_not_live() {
    let score = score_evidence(
        &[frozen(2.0), frozen(2.0), frozen(3.0), frozen(3.0)],
        ScoreOptions::default(),
    );
    assert_eq!(score.verdict, VisualVerdict::Static);
}

#[test]
fn black_work_cams_are_unusable() {
    assert_eq!(
        score_evidence(
            &[black(1.0), black(2.0), black(3.0)],
            ScoreOptions::default()
        )
        .verdict,
        VisualVerdict::Unusable
    );
    assert_eq!(
        score_evidence(&[face(), black(2.0), black(3.0)], ScoreOptions::default()).verdict,
        VisualVerdict::Unusable
    );
}

#[test]
fn a_group_subject_box_is_not_evidence() {
    let frame = || FrameSample {
        cam: Some(2.0),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: Some(Activity { mag: Some(0.0) }),
    };
    let score = score_evidence(&[frame(), frame(), frame()], ScoreOptions::default());
    assert_eq!(score.verdict, VisualVerdict::Static);
}

#[test]
fn the_first_frame_without_flow_is_not_frozen() {
    let no_flow = FrameSample {
        cam: Some(2.0),
        luma: Some(70.0),
        faces: Vec::new(),
        activity: None,
    };
    let score = score_evidence(
        &[no_flow, live(2.0), live(2.0), live(2.0)],
        ScoreOptions::default(),
    );
    assert_eq!(score.motion_share, 1.0);
}

#[test]
fn no_frames_is_unknown_never_a_pass() {
    let score = score_evidence(&[], ScoreOptions::default());
    assert_eq!(score.verdict, VisualVerdict::Unknown);
    assert_eq!(score.notes, ["no frames sampled"]);
}

#[test]
fn shown_steps_come_first_then_hits() {
    let item = WindowItem {
        steps: vec![
            WindowStep {
                step: "freezer".into(),
                status: "shown".into(),
                shoot: Some("a".into()),
                start: Some(3800.0),
                end: Some(3900.0),
            },
            WindowStep {
                step: "clips".into(),
                status: "absent".into(),
                shoot: None,
                start: None,
                end: None,
            },
        ],
        hits: vec![WindowHit {
            shoot: "a".into(),
            start: Some(100.0),
            end: Some(110.0),
            kind: Some("mention".into()),
            confidence: Some(0.9),
        }],
    };
    let candidates = window_candidates(&item);
    assert_eq!(candidates[0].kind, "step");
    assert_eq!(candidates.len(), 2);
}

fn candidate(shoot: &str, start: f64, end: f64, kind: &str, confidence: f64) -> WindowCandidate {
    WindowCandidate {
        shoot: shoot.into(),
        start,
        end,
        kind: kind.into(),
        step: None,
        confidence,
    }
}

#[test]
fn a_demonstrated_step_outranks_a_high_confidence_mention() {
    let windows = choose_windows(
        &[
            candidate("a", 100.0, 110.0, "mention", 0.95),
            candidate("b", 5000.0, 5100.0, "step", 1.0),
            candidate("a", 3000.0, 3050.0, "demo", 0.8),
        ],
        &BTreeMap::from([("a".into(), 9000.0), ("b".into(), 9000.0)]),
        10.0,
        2,
    );
    assert_eq!(
        windows
            .iter()
            .map(|window| (window.shoot.as_str(), window.start))
            .collect::<Vec<_>>(),
        [("a", 2990.0), ("b", 4990.0)]
    );
}

#[test]
fn two_moments_of_one_take_are_not_sampled_twice() {
    let windows = choose_windows(
        &[
            candidate("a", 100.0, 110.0, "demo", 0.9),
            candidate("a", 120.0, 130.0, "demo", 0.8),
            candidate("a", 900.0, 910.0, "teach", 0.7),
        ],
        &BTreeMap::from([("a".into(), 1000.0)]),
        10.0,
        2,
    );
    assert_eq!(windows.len(), 2);
    assert_eq!(
        windows
            .iter()
            .map(|window| window.start)
            .collect::<Vec<_>>(),
        [90.0, 890.0]
    );
}

#[test]
fn identical_windows_match_and_moved_windows_do_not() {
    let a = [Window {
        shoot: "s".into(),
        start: 100.2,
        end: 200.4,
        hits: Vec::new(),
    }];
    assert_eq!(
        window_signature(&a),
        window_signature(&[Window {
            shoot: "s".into(),
            start: 100.4,
            end: 199.6,
            hits: Vec::new(),
        }])
    );
    assert_ne!(
        window_signature(&a),
        window_signature(&[Window {
            shoot: "s".into(),
            start: 300.0,
            end: 400.0,
            hits: Vec::new(),
        }])
    );
}
