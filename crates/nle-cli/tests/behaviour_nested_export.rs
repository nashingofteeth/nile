//! Behaviour: nested sequences export through the flatten resolver and render
//! byte-identically to an equivalent flat sequence.

use nle_store::prelude::*;
mod common;

use common::*;
use nle_core::timeline::{NestedSequence, Segment};
use nle_core::{Clip, Project, Seconds, Track, TrackKind};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn clip(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, secs(start), secs(end)))
}

fn base_assets(project: &Project) -> (u32, u32, u32) {
    let clips: Vec<u32> = project
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .map(|segment| match segment {
            Segment::Clip(clip) => clip.asset,
            other => panic!("base clip expected, got {other:?}"),
        })
        .collect();
    (clips[0], clips[1], clips[2])
}

fn nest_root(project: &mut Project, child: u32, start: Seconds, end: Seconds) {
    project.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Sequence(NestedSequence::new(1, child, start, end))];
}

#[test]
fn a_nested_root_exports_byte_identically_to_its_flat_child_sequence() {
    let s = Sandbox::new();
    s.base(); // sequence #1: red 0–2, green 2–4, blue 4–6
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let fps = project.fps;
    let video = project.video.clone();
    let child = project
        .add_sequence("Child", fps, video)
        .expect("child sequence");
    let base_tracks = project.timeline.tracks.clone();
    let (red, green, _blue) = base_assets(&project);
    let mut upper = Track::with_segments(TrackKind::Video, vec![clip(4, green, 0, 1)]);
    upper.sync = false;
    let audio = Track::with_segments(TrackKind::Audio, vec![clip(5, red, 0, 2)]);
    project.sequence_mut(child).unwrap().timeline.tracks =
        vec![base_tracks[0].clone(), upper, audio];
    // Normalize on both root and child exercises the measurement pass, which
    // also flattens before clearing the normalize stage on its throwaway view.
    project.audio.normalize = true;
    project.sequence_mut(child).unwrap().audio.normalize = true;
    nest_root(&mut project, child, secs(0), secs(6));
    project.save(&path).expect("save nested project");

    s.ok(&["export", "-o", "nested.mp4"]);
    s.ok(&["export", "--sequence", &child.to_string(), "-o", "flat.mp4"]);
    assert_eq!(
        std::fs::read(s.file("nested.mp4")).expect("nested output"),
        std::fs::read(s.file("flat.mp4")).expect("flat output"),
        "nested export matches the flat child byte-for-byte (overlay + audio)"
    );
    s.ok(&["still", "--at", "0.5", "--out", "nested.png"]);
    s.ok(&[
        "still",
        "--sequence",
        &child.to_string(),
        "--at",
        "0.5",
        "--out",
        "flat.png",
    ]);
    assert_eq!(
        std::fs::read(s.file("nested.png")).expect("nested still"),
        std::fs::read(s.file("flat.png")).expect("flat still"),
        "nested still matches the flat child still with normalize configured"
    );
    s.assert_dur("nested.mp4", 6.0, "nested root duration");
    s.assert_px("nested.mp4", 0.5, GREEN, "child overlay over base red");
    s.assert_px("nested.mp4", 1.5, RED, "base red after the overlay gap");
    assert!(s.has_audio("nested.mp4"), "child audio track rendered");
    assert!(
        s.audio_mean_volume("nested.mp4", 0.0, 2.0).is_finite(),
        "nested audio is measurable"
    );
}

#[test]
fn a_nested_window_trim_exports_byte_identically_to_its_flat_slice() {
    let s = Sandbox::new();
    s.base();
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let fps = project.fps;
    let video = project.video.clone();
    let child = project
        .add_sequence("Child", fps, video.clone())
        .expect("child sequence");
    project.sequence_mut(child).unwrap().timeline.tracks = project.timeline.tracks.clone();
    let (red, green, blue) = base_assets(&project);
    let flat = project
        .add_sequence("Flat", fps, video)
        .expect("flat sequence");
    project.sequence_mut(flat).unwrap().timeline.tracks = vec![Track::with_segments(
        TrackKind::Video,
        vec![
            clip(1, red, 1, 2),
            clip(2, green, 0, 2),
            clip(3, blue, 0, 1),
        ],
    )];
    nest_root(&mut project, child, secs(1), secs(5));
    project.save(&path).expect("save nested window project");

    s.ok(&["export", "-o", "window.mp4"]);
    s.ok(&["export", "--sequence", &flat.to_string(), "-o", "slice.mp4"]);
    assert_eq!(
        std::fs::read(s.file("window.mp4")).expect("nested window output"),
        std::fs::read(s.file("slice.mp4")).expect("flat slice output"),
        "trimmed nested window matches the equivalent flat slice"
    );
    s.assert_dur("window.mp4", 4.0, "trimmed nested duration");
    s.assert_px("window.mp4", 0.5, RED, "red window");
    s.assert_px("window.mp4", 1.5, GREEN, "green window");
    s.assert_px("window.mp4", 3.5, BLUE, "blue window");
}

#[test]
fn a_nested_export_report_maps_frames_to_the_child_source() {
    let s = Sandbox::new();
    s.base();
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let fps = project.fps;
    let video = project.video.clone();
    let child = project
        .add_sequence("Child", fps, video)
        .expect("child sequence");
    project.sequence_mut(child).unwrap().timeline.tracks = project.timeline.tracks.clone();
    nest_root(&mut project, child, secs(0), secs(6));
    project.save(&path).expect("save nested project");

    s.ok(&["export", "-o", "mapped-nested.mp4"]);
    s.ok(&[
        "export",
        "--sequence",
        &child.to_string(),
        "-o",
        "mapped-flat.mp4",
    ]);
    let nested = nle_core::RenderReport::load(&nle_core::RenderReport::sidecar_path(
        &s.file("mapped-nested.mp4"),
    ))
    .expect("nested report");
    let flat = nle_core::RenderReport::load(&nle_core::RenderReport::sidecar_path(
        &s.file("mapped-flat.mp4"),
    ))
    .expect("flat report");
    assert_eq!(
        nested.frame_map.len(),
        flat.frame_map.len(),
        "nested report has the equivalent flat child spans"
    );
    for (nested_span, flat_span) in nested.frame_map.iter().zip(&flat.frame_map) {
        assert_eq!(nested_span.source, flat_span.source);
        assert_eq!(nested_span.start_frame, flat_span.start_frame);
        assert_eq!(nested_span.timeline_start, flat_span.timeline_start);
        assert_eq!(nested_span.timeline_end, flat_span.timeline_end);
        assert!(flat_span.origin.is_none(), "flat report stays compact");
        let origin = nested_span.origin.as_ref().expect("nested provenance");
        assert_eq!(origin.sequence, child);
        assert_eq!(origin.nested.len(), 1);
        assert_eq!(origin.nested[0].segment, 1);
        assert_eq!(origin.nested[0].sequence, child);
    }
    assert!(!nested.frame_map.is_empty(), "nested map has spans");
    assert!(
        nested
            .frame_map
            .iter()
            .all(|span| !matches!(span.source, nle_core::report::FrameSource::Black)),
        "nested export report must map to child sources, not Black: {:?}",
        nested.frame_map
    );
    assert!(
        matches!(
            nested.locate(15),
            Some(nle_core::FrameLocation::Clip {
                clip: 1,
                asset: 1,
                source,
                ..
            }) if source == Seconds::new(1, 2)
        ),
        "frame 15 maps into the child red clip at 0.5 s: {:?}",
        nested.locate(15)
    );
}

#[test]
fn a_nested_export_report_keeps_real_child_clip_ids() {
    let s = Sandbox::new();
    s.base();
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let fps = project.fps;
    let video = project.video.clone();
    let (red, green, blue) = base_assets(&project);
    let child = project
        .add_sequence("Child", fps, video)
        .expect("child sequence");
    project.sequence_mut(child).unwrap().timeline.tracks = vec![Track::with_segments(
        TrackKind::Video,
        vec![
            clip(7, red, 0, 2),
            clip(8, green, 0, 2),
            clip(9, blue, 0, 2),
        ],
    )];
    nest_root(&mut project, child, secs(0), secs(6));
    project.save(&path).expect("save nested project");

    s.ok(&["export", "-o", "child-ids.mp4"]);
    s.ok(&[
        "export",
        "--sequence",
        &child.to_string(),
        "-o",
        "flat-ids.mp4",
    ]);
    let nested = nle_core::RenderReport::load(&nle_core::RenderReport::sidecar_path(
        &s.file("child-ids.mp4"),
    ))
    .expect("nested report");
    let flat = nle_core::RenderReport::load(&nle_core::RenderReport::sidecar_path(
        &s.file("flat-ids.mp4"),
    ))
    .expect("flat report");
    assert_eq!(nested.frame_map.len(), flat.frame_map.len());
    for (nested_span, flat_span) in nested.frame_map.iter().zip(&flat.frame_map) {
        assert_eq!(nested_span.source, flat_span.source);
        assert_eq!(nested_span.timeline_start, flat_span.timeline_start);
        assert_eq!(nested_span.timeline_end, flat_span.timeline_end);
        let origin = nested_span.origin.as_ref().expect("nested provenance");
        assert_eq!(origin.sequence, child);
        assert_eq!(
            origin.nested[0].segment, 1,
            "root nested segment identity is recorded"
        );
    }
    assert!(
        matches!(
            nested.frame_map[0].source,
            nle_core::report::FrameSource::Clip { clip: 7, asset, .. } if asset == red
        ),
        "{:?}",
        nested.frame_map[0]
    );
    assert!(
        matches!(
            nested.locate(15),
            Some(nle_core::FrameLocation::Clip {
                clip: 7,
                asset,
                source,
                ..
            }) if asset == red && source == Seconds::new(1, 2)
        ),
        "{:?}",
        nested.locate(15)
    );
    assert!(
        matches!(
            nested.locate(75),
            Some(nle_core::FrameLocation::Clip { clip: 8, asset, .. }) if asset == green
        ),
        "{:?}",
        nested.locate(75)
    );
    assert!(
        matches!(
            nested.locate(165),
            Some(nle_core::FrameLocation::Clip { clip: 9, asset, .. }) if asset == blue
        ),
        "{:?}",
        nested.locate(165)
    );
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["report", "child-ids.mp4"])
        .output()
        .expect("run nile report");
    assert!(out.status.success(), "{}", merged(&out));
    let listing = merged(&out);
    assert!(
        listing.contains("frames"),
        "nested report is usable: {listing}"
    );
    assert!(
        listing.contains("(3 nested)"),
        "report summary names nested spans: {listing}"
    );

    let shown = s.ok(&["show"]);
    assert!(
        shown.contains("0 clip(s) + 1 nested"),
        "show header counts the nested span: {shown}"
    );
    assert!(
        shown.contains("nested sequence #1") && shown.contains(&format!("seq #{child}")),
        "show line names the nested segment and child sequence: {shown}"
    );
    let sequences = s.ok(&["sequence", "ls"]);
    assert!(
        sequences.contains("0 clip(s) + 1 nested"),
        "sequence list uses the same nested count: {sequences}"
    );
}

#[test]
fn parallel_nested_export_skips_chunking_and_matches_single() {
    let s = Sandbox::new();
    s.base();
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let fps = project.fps;
    let video = project.video.clone();
    let child = project
        .add_sequence("Child", fps, video)
        .expect("child sequence");
    project.sequence_mut(child).unwrap().timeline.tracks = project.timeline.tracks.clone();
    nest_root(&mut project, child, secs(0), secs(6));
    project.save(&path).expect("save nested project");

    let single = s.export_report("single.mp4");
    assert!(
        !single.contains("single ("),
        "the default export does not enter the chunk scheduler: {single}"
    );
    let parallel = s.ok(&["export", "--parallel", "2", "-o", "parallel.mp4"]);
    assert!(
        parallel.contains("single (nested sequences render in one pass)"),
        "parallel nested export takes the documented single-pass fallback: {parallel}"
    );
    assert!(
        !parallel.contains("2-way"),
        "no chunk scheduler ran: {parallel}"
    );
    assert_eq!(
        std::fs::read(s.file("single.mp4")).expect("single output"),
        std::fs::read(s.file("parallel.mp4")).expect("parallel output"),
        "single-pass nested export matches the plain export byte-for-byte"
    );
}

#[test]
fn nested_settings_mismatch_refuses_export_with_a_named_field() {
    let s = Sandbox::new();
    s.base();
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let video = project.video.clone();
    let child = project
        .add_sequence("Mismatch", Some(secs(24)), video)
        .expect("child sequence");
    project.sequence_mut(child).unwrap().timeline.tracks = project.timeline.tracks.clone();
    nest_root(&mut project, child, secs(0), secs(6));
    project.save(&path).expect("save mismatched project");

    let err = s.err(&["export", "-o", "refused.mp4"]);
    assert!(
        err.contains(&format!("nested sequence #{child}")),
        "names the child sequence: {err}"
    );
    assert!(err.contains("fps"), "names the mismatched field: {err}");
    assert!(
        !s.file("refused.mp4").exists(),
        "a typed refusal writes no output"
    );
}
