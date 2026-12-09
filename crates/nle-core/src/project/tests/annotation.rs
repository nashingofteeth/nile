use super::*;
use std::fs;

#[test]
fn annotations_validate_their_source_anchor() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    let note = |text: &str| AnnotationKind::Note {
        text: text.to_string(),
    };
    let id = p
        .add_annotation(
            1,
            note("hello"),
            Anchor::Source {
                source: SourceRef::Asset { id: asset },
                time: Seconds::new(3, 2),
            },
            provenance(),
        )
        .unwrap();
    assert_eq!(p.annotation(id).unwrap().text(), Some("hello"));

    assert!(matches!(
        p.add_annotation(
            1,
            note(" "),
            Anchor::Source {
                source: SourceRef::Asset { id: asset },
                time: Seconds::from_integer(0),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("needs text")
    ));
    assert!(matches!(
        p.add_annotation(
            1,
            note("past the end"),
            Anchor::Source {
                source: SourceRef::Asset { id: asset },
                time: Seconds::from_integer(2),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("no media")
    ));
    assert!(matches!(
        p.add_annotation(
            1,
            note("negative"),
            Anchor::Source {
                source: SourceRef::Asset { id: asset },
                time: -Seconds::from_integer(1),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("negative")
    ));

    let group = p
        .add_group(
            "CAM 3",
            vec![MediaPart {
                asset,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(2),
            }],
        )
        .unwrap();
    p.add_annotation(
        1,
        note("on the group clock"),
        Anchor::Source {
            source: SourceRef::Group { id: group },
            time: Seconds::from_integer(1),
        },
        provenance(),
    )
    .unwrap();
    assert!(matches!(
        p.add_annotation(
            1,
            note("group end is exclusive"),
            Anchor::Source {
                source: SourceRef::Group { id: group },
                time: Seconds::from_integer(2),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("no media")
    ));
    assert!(matches!(
        p.add_annotation(
            99,
            note("missing sequence"),
            Anchor::Source {
                source: SourceRef::Asset { id: asset },
                time: Seconds::from_integer(0),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("sequence #99")
    ));
}

#[test]
fn timeline_anchors_validate_the_clip_and_source() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let note = || AnnotationKind::Note {
        text: "on the timeline".into(),
    };
    let point = |source: Seconds| ClipPoint { clip: 1, source };

    let id = p
        .add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::new(3, 2)),
                end: point(Seconds::new(3, 2)),
            },
            provenance(),
        )
        .unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::new(3, 2), Seconds::new(3, 2)))
    );

    let range = p
        .add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::from_integer(0)),
                end: point(Seconds::from_integer(1)),
            },
            provenance(),
        )
        .unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(range).unwrap()),
        Some((Seconds::from_integer(0), Seconds::from_integer(1)))
    );

    assert!(
        p.add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::from_integer(0)),
                end: point(Seconds::from_integer(0)),
            },
            provenance(),
        )
        .is_ok()
    );
    // A range may end on the clip's tail; the boundary is a position.
    let tail = p
        .add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::from_integer(1)),
                end: point(Seconds::from_integer(2)),
            },
            provenance(),
        )
        .unwrap();
    assert_eq!(
        p.annotation_span(p.annotation(tail).unwrap()),
        Some((Seconds::from_integer(1), Seconds::from_integer(2)))
    );
    assert!(matches!(
        p.add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::from_integer(0)),
                end: point(Seconds::new(5, 2)),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("no media")
    ));
    // A point is a frame reference, not a boundary: the tail is closed
    // only for a range end.
    assert!(matches!(
        p.add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::from_integer(2)),
                end: point(Seconds::from_integer(2)),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("no media")
    ));
    assert!(matches!(
        p.add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: point(Seconds::from_integer(1)),
                end: point(Seconds::from_integer(0)),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("before it starts")
    ));
    assert!(matches!(
        p.add_annotation(
            1,
            note(),
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 99,
                    source: Seconds::from_integer(0),
                },
                end: point(Seconds::from_integer(0)),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("clip #99")
    ));
}

#[test]
fn annotations_guard_the_asset_and_group_they_anchor_to() {
    let mut p = Project::new();
    let (used, _) = p
        .add_asset(
            "/media/used.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    let (spare, _) = p
        .add_asset(
            "/media/spare.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    let id = p
        .add_annotation(
            1,
            AnnotationKind::Marker { text: None },
            Anchor::Source {
                source: SourceRef::Asset { id: used },
                time: Seconds::from_integer(0),
            },
            provenance(),
        )
        .unwrap();
    assert!(matches!(
        p.remove_asset(used),
        Err(ProjectError::AssetInAnnotation(asset, ref ids))
            if asset == used && ids == &vec![id]
    ));
    assert!(p.asset(used).is_some(), "the asset survives the refusal");

    let group = p
        .add_group(
            "CAM 3",
            vec![MediaPart {
                asset: spare,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(2),
            }],
        )
        .unwrap();
    let group_annotation = p
        .add_annotation(
            1,
            AnnotationKind::Marker { text: None },
            Anchor::Source {
                source: SourceRef::Group { id: group },
                time: Seconds::from_integer(1),
            },
            provenance(),
        )
        .unwrap();
    assert!(matches!(
        p.remove_group(group),
        Err(ProjectError::GroupInAnnotation(id, ref ids))
            if id == group && ids == &vec![group_annotation]
    ));
    assert!(p.group(group).is_some(), "the group survives the refusal");
}

/// A selector names a project object by id: add and load both refuse a
/// stale reference instead of evaluating a check that can never resolve.
#[test]
fn expectation_selectors_must_name_pooled_media() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let anchor = || Anchor::Timeline {
        start: ClipPoint {
            clip: 1,
            source: Seconds::from_integer(0),
        },
        end: ClipPoint {
            clip: 1,
            source: Seconds::from_integer(1),
        },
    };
    let expectation = |expect| AnnotationKind::Expectation { expect };

    for (expect, message) in [
        (
            Expectation::Cam {
                asset: Some(99),
                group: None,
                tolerance_frames: 0,
            },
            "asset #99 not found",
        ),
        (
            Expectation::Absent {
                asset: None,
                group: Some(99),
                black: false,
                tolerance_frames: 0,
            },
            "media group #99 not found",
        ),
        (
            Expectation::NoSliver {
                min_frames: 2,
                asset: Some(99),
            },
            "asset #99 not found",
        ),
        (
            Expectation::SubjectInFrame {
                product: "a1-0000000000000000".into(),
                asset: 99,
                label: "face".into(),
                subject_id: None,
                margin_pct: 5.0,
                min_confidence: 1.0,
                tolerance_frames: 0,
            },
            "asset #99 not found",
        ),
    ] {
        let err = p
            .add_annotation(1, expectation(expect), anchor(), provenance())
            .unwrap_err();
        assert!(
            matches!(err, ProjectError::Annotation(_, ref e) if e == message),
            "{err}"
        );
    }

    // The pooled asset is accepted.
    let id = p
        .add_annotation(
            1,
            expectation(Expectation::Cam {
                asset: Some(asset),
                group: None,
                tolerance_frames: 0,
            }),
            anchor(),
            provenance(),
        )
        .unwrap();
    assert!(p.annotation(id).is_some());

    // A hand-edited file is refused on load with the same message.
    let mut value = serde_json::to_value(&p).unwrap();
    value["annotations"][0]["kind"]["expect"]["asset"] = serde_json::json!(99);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    let err = Project::load(&path).unwrap_err();
    assert!(
        matches!(err, ProjectError::Annotation(_, ref e) if e == "asset #99 not found"),
        "{err}"
    );
}

/// A selector is a use: `media rm`/`group rm` refuse an expectation's
/// subject exactly like a source anchor, whatever the annotation status.
#[test]
fn expectation_selectors_guard_asset_and_group_removal() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (used, _) = p
        .add_asset(
            "/media/used.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    let (spare, _) = p
        .add_asset(
            "/media/spare.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        used,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let anchor = || Anchor::Timeline {
        start: ClipPoint {
            clip: 1,
            source: Seconds::from_integer(0),
        },
        end: ClipPoint {
            clip: 1,
            source: Seconds::from_integer(1),
        },
    };
    let cam_asset = p
        .add_annotation(
            1,
            AnnotationKind::Expectation {
                expect: Expectation::Cam {
                    asset: Some(spare),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            anchor(),
            provenance(),
        )
        .unwrap();
    assert_eq!(p.asset_annotation_usage(spare), vec![cam_asset]);
    assert!(matches!(
        p.remove_asset(spare),
        Err(ProjectError::AssetInAnnotation(id, ref ids))
            if id == spare && ids == &vec![cam_asset]
    ));

    // A subject check names its asset too: the same guard covers it.
    let subject = p
        .add_annotation(
            1,
            AnnotationKind::Expectation {
                expect: Expectation::SubjectInFrame {
                    product: "a1-0000000000000000".into(),
                    asset: spare,
                    label: "face".into(),
                    subject_id: None,
                    margin_pct: 5.0,
                    min_confidence: 1.0,
                    tolerance_frames: 0,
                },
            },
            anchor(),
            provenance(),
        )
        .unwrap();
    assert_eq!(p.asset_annotation_usage(spare), vec![cam_asset, subject]);
    assert!(matches!(
        p.remove_asset(spare),
        Err(ProjectError::AssetInAnnotation(id, ref ids))
            if id == spare && ids.contains(&subject)
    ));

    let group = p
        .add_group(
            "CAM 3",
            vec![MediaPart {
                asset: spare,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(2),
            }],
        )
        .unwrap();
    let cam_group = p
        .add_annotation(
            1,
            AnnotationKind::Expectation {
                expect: Expectation::Cam {
                    asset: None,
                    group: Some(group),
                    tolerance_frames: 0,
                },
            },
            anchor(),
            provenance(),
        )
        .unwrap();
    assert_eq!(p.group_annotation_usage(group), vec![cam_group]);
    assert!(matches!(
        p.remove_group(group),
        Err(ProjectError::GroupInAnnotation(id, ref ids))
            if id == group && ids == &vec![cam_group]
    ));

    // Removing the check releases the group, then the asset (still named
    // by the cam and subject expectations) stays refused until they go too.
    p.remove_annotation(cam_group).unwrap();
    p.remove_group(group).unwrap();
    assert!(matches!(
        p.remove_asset(spare),
        Err(ProjectError::AssetInAnnotation(id, ref ids))
            if id == spare && ids.contains(&cam_asset) && ids.contains(&subject)
    ));
    p.remove_annotation(cam_asset).unwrap();
    assert!(matches!(
        p.remove_asset(spare),
        Err(ProjectError::AssetInAnnotation(id, ref ids))
            if id == spare && ids == &vec![subject]
    ));
    p.remove_annotation(subject).unwrap();
    assert!(p.remove_asset(spare).is_ok());
}

#[test]
fn a_sequence_marker_can_sit_on_a_gap_and_be_retitled() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
        Segment::Gap(crate::timeline::Gap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let id = p
        .add_annotation(
            1,
            AnnotationKind::marker("gap marker"),
            Anchor::Sequence {
                time: Seconds::from_integer(2),
            },
            provenance(),
        )
        .unwrap();
    let marker = p.annotation(id).unwrap();
    assert_eq!(
        p.annotation_span(marker),
        Some((Seconds::from_integer(2), Seconds::from_integer(2)))
    );

    // A blank retitle is a bare marker, and the id/anchor survive.
    assert!(p.retitle_annotation(id, "  ").unwrap());
    assert_eq!(p.annotation(id).unwrap().text(), None);
    assert!(matches!(
        p.annotation(id).unwrap().anchor,
        Anchor::Sequence { .. }
    ));
    // A no-op retitle records nothing.
    assert!(!p.retitle_annotation(id, "").unwrap());
}

#[test]
fn a_sequence_marker_rejects_a_negative_time_and_survives_shortening() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    assert!(matches!(
        p.add_annotation(
            1,
            AnnotationKind::marker("bad"),
            Anchor::Sequence {
                time: Seconds::from_integer(-1),
            },
            provenance(),
        ),
        Err(ProjectError::Annotation(_, ref e)) if e.contains("negative sequence time")
    ));
    let id = p
        .add_annotation(
            1,
            AnnotationKind::marker("late"),
            Anchor::Sequence {
                time: Seconds::from_integer(5),
            },
            provenance(),
        )
        .unwrap();
    // The timeline is only 2 s; the point is kept for a later grow.
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::from_integer(5), Seconds::from_integer(5)))
    );
    // Shortening further does not drop it.
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(crate::timeline::Gap {
        duration: Seconds::from_integer(1),
    })];
    assert_eq!(
        p.annotation_span(p.annotation(id).unwrap()),
        Some((Seconds::from_integer(5), Seconds::from_integer(5)))
    );
}
