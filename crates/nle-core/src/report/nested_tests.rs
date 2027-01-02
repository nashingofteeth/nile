//! Nested report provenance tests: colliding ids, windows and recursion.

use std::path::Path;

use crate::flatten::{NestedStep, SegmentOrigin};
use crate::project::{Project, VideoSettings};
use crate::report::{FrameLocation, FrameSource, RenderReport};
use crate::time::Seconds;
use crate::timeline::{Clip, NestedSequence, Segment, Track, TrackKind};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn clip(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, secs(start), secs(end)))
}

fn nested(id: u32, target: u32, start: i64, end: i64) -> Segment {
    Segment::Sequence(NestedSequence::new(id, target, secs(start), secs(end)))
}

fn video_track(segments: Vec<Segment>) -> Track {
    Track::with_segments(TrackKind::Video, segments)
}

fn project() -> Project {
    let mut project = Project::new();
    project.fps = Some(secs(30));
    project.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    for name in ["a.mp4", "b.mp4", "c.mp4"] {
        project
            .add_asset(
                format!("/media/{name}").into(),
                crate::testing::probe_video("10"),
            )
            .expect("asset");
    }
    project
}

#[test]
fn nested_report_provenance_distinguishes_colliding_clip_ids_and_trimmed_windows() {
    let mut project = project();
    let fps = project.fps;
    let video = project.video.clone();
    let child = project.add_sequence("Child", fps, video).unwrap();
    project.sequence_mut(child).unwrap().timeline.tracks =
        vec![video_track(vec![clip(1, 2, 0, 4)])];
    project.timeline.tracks = vec![video_track(vec![clip(1, 1, 0, 2), nested(2, child, 1, 3)])];

    let report = RenderReport::try_build(&project, Path::new("out.mp4"), 120, None).unwrap();
    assert_eq!(report.frame_map.len(), 2);
    let origin = SegmentOrigin {
        sequence: child,
        segment: 1,
        nested: vec![NestedStep {
            segment: 2,
            sequence: child,
            sequence_in: secs(1),
            sequence_out: secs(3),
        }],
    };
    assert_eq!(report.frame_map[0].origin, None);
    assert_eq!(
        report.frame_map[0].source,
        FrameSource::Clip {
            clip: 1,
            asset: 1,
            source_start: secs(0),
            source_end: secs(2),
            speed: secs(1),
        }
    );
    assert_eq!(report.frame_map[1].origin, Some(origin.clone()));
    assert!(matches!(
        report.frame_map[1].source,
        FrameSource::Clip {
            clip: 1,
            asset: 2,
            ..
        }
    ));
    assert_eq!(
        report.locate(15),
        Some(FrameLocation::Clip {
            timeline: Seconds::new(1, 2),
            clip: 1,
            asset: 1,
            source: Seconds::new(1, 2),
            origin: None,
        })
    );
    let located = report.locate(75).expect("nested frame");
    assert!(
        matches!(
            located,
            FrameLocation::Clip {
                timeline,
                clip: 1,
                asset: 2,
                source,
                origin: Some(ref o),
            } if timeline == Seconds::new(5, 2)
                && source == Seconds::new(3, 2)
                && *o == origin
        ),
        "{located:?}"
    );

    let json = serde_json::to_value(&report).unwrap();
    assert!(json["frame_map"][0].get("origin").is_none());
    assert_eq!(json["frame_map"][1]["origin"]["sequence"], child);
    assert_eq!(json["frame_map"][1]["origin"]["nested"][0]["segment"], 2);
    assert_eq!(
        json["frame_map"][1]["origin"]["nested"][0]["sequence_in"],
        "1/1"
    );
    assert!(
        report
            .summary(Path::new("out.mp4"))
            .contains("span(s) (1 nested)"),
        "{}",
        report.summary(Path::new("out.mp4"))
    );
}

#[test]
fn nested_report_records_recursive_trimmed_windows_and_leaf_sequence() {
    let mut project = project();
    let fps = project.fps;
    let video = project.video.clone();
    let leaf = project.add_sequence("Leaf", fps, video.clone()).unwrap();
    let middle = project.add_sequence("Middle", fps, video).unwrap();
    project.sequence_mut(leaf).unwrap().timeline.tracks = vec![video_track(vec![clip(7, 2, 0, 5)])];
    project.sequence_mut(middle).unwrap().timeline.tracks =
        vec![video_track(vec![nested(20, leaf, 0, 4)])];
    project.timeline.tracks = vec![video_track(vec![nested(10, middle, 1, 3)])];

    let report = RenderReport::try_build(&project, Path::new("out.mp4"), 60, None).unwrap();
    let origin = SegmentOrigin {
        sequence: leaf,
        segment: 7,
        nested: vec![
            NestedStep {
                segment: 10,
                sequence: middle,
                sequence_in: secs(1),
                sequence_out: secs(3),
            },
            NestedStep {
                segment: 20,
                sequence: leaf,
                sequence_in: secs(1),
                sequence_out: secs(3),
            },
        ],
    };
    assert_eq!(report.frame_map.len(), 1);
    assert_eq!(report.frame_map[0].origin, Some(origin.clone()));
    assert!(matches!(
        report.frame_map[0].source,
        FrameSource::Clip {
            clip: 7,
            asset: 2,
            ..
        }
    ));
    assert_eq!(report.nested_span_count(), 1);
    let located = report.locate(15).expect("recursive frame");
    assert!(
        matches!(
            located,
            FrameLocation::Clip {
                timeline,
                clip: 7,
                asset: 2,
                source,
                origin: Some(ref o),
            } if timeline == Seconds::new(1, 2)
                && source == Seconds::new(3, 2)
                && *o == origin
        ),
        "{located:?}"
    );
}

#[test]
fn flat_reports_stay_compact_without_nested_provenance() {
    let mut project = project();
    project.timeline.tracks = vec![video_track(vec![clip(1, 1, 0, 2)])];
    let report = RenderReport::try_build(&project, Path::new("out.mp4"), 60, None).unwrap();
    assert_eq!(report.frame_map[0].origin, None);
    assert_eq!(report.nested_span_count(), 0);
    let json = serde_json::to_value(&report).unwrap();
    assert!(json["frame_map"][0].get("origin").is_none());
    assert!(!report.summary(Path::new("out.mp4")).contains("nested"));
}
