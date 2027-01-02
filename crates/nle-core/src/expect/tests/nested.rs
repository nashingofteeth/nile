//! Nested provenance resolution in CV checks: colliding clip ids, trimmed
//! windows, recursive nesting and no_sliver run identity.

use super::*;
use crate::flatten::{NestedStep, SegmentOrigin};
use crate::report::{FrameLocation, RenderReport};
use crate::timeline::NestedSequence;

fn clip_range(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, s(start), s(end)))
}

fn nested(id: u32, target: u32, start: i64, end: i64) -> Segment {
    Segment::Sequence(NestedSequence::new(id, target, s(start), s(end)))
}

fn add_sequence(project: &mut Project, name: &str, tracks: Vec<Track>) -> u32 {
    let fps = project.fps;
    let video = project.video.clone();
    let id = project.add_sequence(name, fps, video).expect("sequence");
    project.sequence_mut(id).unwrap().timeline.tracks = tracks;
    id
}

fn muted_anchor(end: i64) -> Track {
    let mut anchor = track(vec![clip_range(99, 1, 0, end)]);
    anchor.muted = true;
    anchor
}

fn bad_crop() -> Effect {
    Effect::Crop {
        x: 50.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: Vec::new(),
        origin: s(0),
    }
}

fn good_crop() -> Effect {
    Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: Vec::new(),
        origin: s(0),
    }
}

fn nested_collision_project(child_effects: Vec<Effect>, root_effects: Vec<Effect>) -> Project {
    let mut project = base_project();
    let child = add_sequence(
        &mut project,
        "Child",
        vec![track(vec![Segment::Clip(Clip {
            effects: child_effects,
            ..Clip::new(1, 2, s(0), s(4))
        })])],
    );
    project.timeline.tracks = vec![
        track(vec![
            Segment::Clip(Clip {
                effects: root_effects,
                ..Clip::new(1, 1, s(0), s(2))
            }),
            nested(2, child, 1, 3),
        ]),
        muted_anchor(4),
    ];
    project
}

#[test]
fn work_in_frame_resolves_a_colliding_nested_clip_by_provenance() {
    let annotation = expectation(Expectation::WorkInFrame { margin_pct: 5.0 }, 99, s(2), s(4));

    let pass_project = nested_collision_project(vec![good_crop()], vec![bad_crop()]);
    let report =
        RenderReport::try_build(&pass_project, Path::new("out.mp4"), 120, None).expect("report");
    let passed = evaluate(&pass_project, &report, &annotation);
    assert_eq!(passed.result, CheckResult::Pass, "{passed:?}");

    let fail_project = nested_collision_project(vec![bad_crop()], vec![good_crop()]);
    let report =
        RenderReport::try_build(&fail_project, Path::new("out.mp4"), 120, None).expect("report");
    let failed = evaluate(&fail_project, &report, &annotation);
    assert_eq!(failed.result, CheckResult::Fail, "{failed:?}");
    assert!(
        failed.detail.unwrap().contains("margin"),
        "child clip effects were resolved"
    );
}

#[test]
fn work_in_frame_maps_trimmed_recursive_nesting_to_leaf_clip_time() {
    let mut project = base_project();
    let leaf = add_sequence(
        &mut project,
        "Leaf",
        vec![track(vec![Segment::Clip(Clip {
            effects: vec![Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 80.0,
                h: 80.0,
                keys: vec![
                    key(0, 0.0, 0.0, 80.0, 80.0),
                    key(1, 10.0, 10.0, 80.0, 80.0),
                    key(3, 10.0, 10.0, 80.0, 80.0),
                ],
                origin: s(0),
            }],
            ..Clip::new(7, 2, s(0), s(4))
        })])],
    );
    let middle = add_sequence(
        &mut project,
        "Middle",
        vec![track(vec![nested(20, leaf, 0, 4)])],
    );
    project.timeline.tracks = vec![track(vec![nested(10, middle, 1, 3)]), muted_anchor(2)];
    let report = RenderReport::try_build(&project, Path::new("out.mp4"), 60, None).expect("report");
    let annotation = expectation(Expectation::WorkInFrame { margin_pct: 5.0 }, 99, s(0), s(2));
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(
        outcome.result,
        CheckResult::Pass,
        "root t0 maps to leaf t1 where the keyed crop is valid: {outcome:?}"
    );
}

#[test]
fn subject_in_frame_resolves_a_colliding_nested_clip_and_trimmed_window() {
    let frames: Vec<_> = (0..120)
        .map(|index| {
            frame_boxes(
                index,
                vec![detected(100_000, 300_000, 200_000, 200_000, 1000)],
            )
        })
        .collect();
    let product = subject_product(Path::new("/media/b.mp4"), s(0), s(30), 0, frames);
    let stores = subject_stores(&product);
    let expect = Expectation::SubjectInFrame {
        product: product.hash(),
        asset: 2,
        label: "face".to_string(),
        subject_id: None,
        margin_pct: 5.0,
        min_confidence: 1.0,
        tolerance_frames: 0,
    };
    let annotation = expectation(expect, 99, s(2), s(4));

    let pass_project = nested_collision_project(Vec::new(), vec![bad_crop()]);
    let report =
        RenderReport::try_build(&pass_project, Path::new("out.mp4"), 120, None).expect("report");
    let located = report.locate(75).expect("frame 75");
    assert!(
        matches!(
            located,
            FrameLocation::Clip {
                clip: 1,
                asset: 2,
                origin: Some(_),
                ..
            }
        ),
        "{located:?}"
    );
    let outcome = evaluate_with(&pass_project, &report, &annotation, &stores);
    assert_eq!(
        outcome.result,
        CheckResult::Pass,
        "child clip has no crop; the colliding root crop must not apply: {outcome:?}"
    );

    let fail_project = nested_collision_project(vec![bad_crop()], Vec::new());
    let report =
        RenderReport::try_build(&fail_project, Path::new("out.mp4"), 120, None).expect("report");
    let outcome = evaluate_with(&fail_project, &report, &annotation, &stores);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("margin"),
        "child crop applied to the product box"
    );
}

#[test]
fn no_sliver_runs_do_not_merge_colliding_ids_across_provenance() {
    let child = SegmentOrigin {
        sequence: 2,
        segment: 1,
        nested: vec![NestedStep {
            segment: 2,
            sequence: 2,
            sequence_in: s(0),
            sequence_out: s(1),
        }],
    };
    let report = RenderReport {
        version: REPORT_VERSION,
        sequence: 1,
        revision: 0,
        output: "out.mp4".into(),
        fit: Fit::Stretch,
        canvas: None,
        fps: s(30),
        duration: s(2),
        frame_count: 60,
        windows: vec![RenderWindow {
            start_frame: 0,
            frames: 60,
            encoder: None,
        }],
        frame_map: vec![
            FrameSpan {
                start_frame: 0,
                frames: 30,
                timeline_start: s(0),
                timeline_end: s(1),
                source: shot(1, 1),
                origin: None,
            },
            FrameSpan {
                start_frame: 30,
                frames: 30,
                timeline_start: s(1),
                timeline_end: s(2),
                source: shot(1, 2),
                origin: Some(child),
            },
        ],
    };
    let runs = crate::expect::run::runs(&report);
    assert_eq!(
        runs.len(),
        2,
        "same clip id with distinct provenance stays split"
    );
    let project = nested_collision_project(Vec::new(), Vec::new());
    let annotation = expectation(
        Expectation::NoSliver {
            min_frames: 60,
            asset: None,
        },
        99,
        s(0),
        s(2),
    );
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("runs 30 frame(s)"),
        "each provenance run is measured on its own"
    );
}

#[test]
fn crop_stable_resolves_a_colliding_nested_clip_and_local_time() {
    let child = Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: vec![
            key(0, 10.0, 10.0, 80.0, 80.0),
            key(1, 50.0, 10.0, 80.0, 80.0),
            key(2, 10.0, 10.0, 80.0, 80.0),
        ],
        origin: s(0),
    };
    let project = nested_collision_project(vec![child], Vec::new());
    let report =
        RenderReport::try_build(&project, Path::new("out.mp4"), 120, None).expect("report");
    let annotation = expectation(
        Expectation::CropStable {
            max_move_pct_per_sec: 25.0,
            hold_size: true,
        },
        99,
        s(2),
        s(3),
    );
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("40.00 %/s"),
        "nested clip crop resolves at leaf-local time"
    );
}

#[test]
fn work_in_frame_matches_flattened_trimmed_clip_keyframes() {
    let mut project = base_project();
    let keyed = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 80.0,
        h: 80.0,
        keys: vec![
            key(0, 0.0, 0.0, 80.0, 80.0),
            key(1, 10.0, 10.0, 80.0, 80.0),
            key(3, 10.0, 10.0, 80.0, 80.0),
        ],
        origin: s(0),
    };
    let child = add_sequence(
        &mut project,
        "Child",
        vec![track(vec![Segment::Clip(Clip {
            effects: vec![keyed.clone()],
            ..Clip::new(7, 2, s(0), s(4))
        })])],
    );
    project.timeline.tracks = vec![track(vec![nested(5, child, 1, 3)]), muted_anchor(2)];

    let flat = crate::flatten_sequence(&project, project.active_id(), None).expect("flatten");
    let Segment::Clip(flat_clip) = &flat.timeline.tracks[0].segments[0] else {
        panic!("flattened nested clip");
    };
    assert_eq!(
        flat_clip.effects[0].origin(),
        s(1),
        "slice_range rebases the keyed origin onto the trimmed head"
    );
    let frame0 = flat_clip.effects[0].at(s(0));
    assert_eq!(
        frame0,
        keyed.at(s(1)),
        "flattened frame 0 samples the original key at t=1"
    );
    let good = Effect::Crop {
        x: 10.0,
        y: 10.0,
        w: 80.0,
        h: 80.0,
        keys: Vec::new(),
        origin: s(0),
    };
    assert_eq!(
        frame0,
        good.at(s(0)),
        "frame 0 resolves the valid key window"
    );

    let report = RenderReport::try_build(&project, Path::new("out.mp4"), 60, None).expect("report");
    let annotation = expectation(Expectation::WorkInFrame { margin_pct: 5.0 }, 99, s(0), s(2));
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(
        outcome.result,
        CheckResult::Pass,
        "CV verdict agrees with the flattened trimmed render: {outcome:?}"
    );
}

#[test]
fn no_sliver_merges_adjacent_sibling_windows_of_one_leaf_clip() {
    let mut project = base_project();
    let child = add_sequence(
        &mut project,
        "Child",
        vec![track(vec![clip_range(7, 2, 0, 2)])],
    );
    project.timeline.tracks = vec![
        track(vec![nested(1, child, 0, 1), nested(2, child, 1, 2)]),
        muted_anchor(2),
    ];
    let report = RenderReport::try_build(&project, Path::new("out.mp4"), 60, None).expect("report");
    assert_eq!(report.frame_map.len(), 2, "two sibling windows");
    let runs = crate::expect::run::runs(&report);
    assert_eq!(
        runs.len(),
        1,
        "same owning leaf sequence/clip merges across sibling windows"
    );
    let annotation = expectation(
        Expectation::NoSliver {
            min_frames: 60,
            asset: None,
        },
        99,
        s(0),
        s(2),
    );
    let outcome = evaluate(&project, &report, &annotation);
    assert_eq!(
        outcome.result,
        CheckResult::Pass,
        "continuous leaf picture is one 60-frame run: {outcome:?}"
    );
}

#[test]
fn crop_stable_checks_repeated_sibling_windows_at_each_span_time() {
    let make = |keys: Vec<CropKey>, windows: [(i64, i64); 2]| {
        let mut project = base_project();
        let child = add_sequence(
            &mut project,
            "Child",
            vec![track(vec![Segment::Clip(Clip {
                effects: vec![Effect::Crop {
                    x: 10.0,
                    y: 10.0,
                    w: 80.0,
                    h: 80.0,
                    keys,
                    origin: s(0),
                }],
                ..Clip::new(7, 2, s(0), s(2))
            })])],
        );
        project.timeline.tracks = vec![
            track(vec![
                nested(1, child, windows[0].0, windows[0].1),
                nested(2, child, windows[1].0, windows[1].1),
            ]),
            muted_anchor(2),
        ];
        project
    };
    let expect = expectation(
        Expectation::CropStable {
            max_move_pct_per_sec: 25.0,
            hold_size: true,
        },
        99,
        s(0),
        s(2),
    );

    // Repeated safe [0,1) siblings render local 0..1 only; the dangerous
    // 1..2 key ramp is never shown and must not be checked.
    let repeated_safe = make(
        vec![
            key(0, 10.0, 10.0, 80.0, 80.0),
            key(1, 10.0, 10.0, 80.0, 80.0),
            key(2, 50.0, 10.0, 80.0, 80.0),
        ],
        [(0, 1), (0, 1)],
    );
    let report =
        RenderReport::try_build(&repeated_safe, Path::new("out.mp4"), 60, None).expect("report");
    assert_eq!(report.frame_map.len(), 2, "two repeated sibling windows");
    let outcome = evaluate(&repeated_safe, &report, &expect);
    assert_eq!(
        outcome.result,
        CheckResult::Pass,
        "unrendered dangerous 1..2 ramp is ignored: {outcome:?}"
    );

    // Reverse-order siblings render safe 1..2 first, then dangerous 0..1;
    // the second span's own mapping must expose the 40 %/s ramp.
    let reverse = make(
        vec![
            key(0, 10.0, 10.0, 80.0, 80.0),
            key(1, 50.0, 10.0, 80.0, 80.0),
            key(2, 50.0, 10.0, 80.0, 80.0),
        ],
        [(1, 2), (0, 1)],
    );
    let report = RenderReport::try_build(&reverse, Path::new("out.mp4"), 60, None).expect("report");
    let outcome = evaluate(&reverse, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("40.00 %/s"),
        "dangerous rendered 0..1 pass is checked at its own span time"
    );

    // Continuous ascending siblings keep one affine mapping and still check
    // the dangerous second span's pass.
    let ascending = make(
        vec![
            key(0, 10.0, 10.0, 80.0, 80.0),
            key(1, 10.0, 10.0, 80.0, 80.0),
            key(2, 50.0, 10.0, 80.0, 80.0),
        ],
        [(0, 1), (1, 2)],
    );
    let report =
        RenderReport::try_build(&ascending, Path::new("out.mp4"), 60, None).expect("report");
    let outcome = evaluate(&ascending, &report, &expect);
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome.detail.unwrap().contains("40.00 %/s"),
        "ascending sibling dangerous pass is checked"
    );
}
