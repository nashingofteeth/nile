//! Nested-sequence export: flattening before the classic/multi-track choice.

use super::*;
use nle_core::timeline::{
    AdjustmentSegment, NestedSequence, TextSegment, TextStyle, Track, Transition, TransitionKind,
    TransitionSource,
};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn clip(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, secs(start), secs(end)))
}

fn nested(id: u32, target: u32, start: i64, end: i64) -> Segment {
    Segment::Sequence(NestedSequence::new(id, target, secs(start), secs(end)))
}

fn gap(seconds: i64) -> Segment {
    Segment::Gap(Gap {
        duration: secs(seconds),
    })
}

fn video_track(segments: Vec<Segment>) -> Track {
    Track::with_segments(TrackKind::Video, segments)
}

fn audio_track(segments: Vec<Segment>) -> Track {
    Track::with_segments(TrackKind::Audio, segments)
}

fn font() -> String {
    super::super::text::SYSTEM_FONTS
        .iter()
        .copied()
        .find(|p| std::path::Path::new(p).is_file())
        .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
        .to_string()
}

fn text(id: u32, dur: i64) -> Segment {
    Segment::Text(TextSegment {
        id,
        duration: secs(dur),
        text: "Nested".into(),
        style: TextStyle {
            font: Some(font()),
            ..TextStyle::default()
        },
    })
}

fn child_with_tracks(p: &mut Project, name: &str, tracks: Vec<Track>) -> u32 {
    let fps = p.fps;
    let video = p.video.clone();
    let id = p.add_sequence(name, fps, video).expect("child sequence");
    p.sequence_mut(id).expect("child").timeline.tracks = tracks;
    id
}

fn nested_only(p: &mut Project, child: u32, start: i64, end: i64) {
    p.timeline.video_track_mut().unwrap().segments = vec![nested(1, child, start, end)];
}

fn full_fade_owner(asset: u32) -> Segment {
    Segment::Transition(Transition {
        id: 2,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: secs(0),
            src_out: secs(1),
            effects: Vec::new(),
            owner: Some(5),
        },
        b: TransitionSource::Black,
    })
}

fn assert_same_plan(a: &ExportPlan, b: &ExportPlan) {
    assert_eq!(a.graph, b.graph);
    assert_eq!(a.inputs, b.inputs);
    assert_eq!(a.input_starts, b.input_starts);
    assert_eq!(a.input_images, b.input_images);
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    assert_eq!(a.fps, b.fps);
    assert_eq!(a.frames, b.frames);
    assert_eq!(a.duration, b.duration);
    assert_eq!(a.texts, b.texts);
}

#[test]
fn nested_single_video_uses_the_classic_concat_path_identical_to_flat() {
    let flat = project_with_two_clips();
    let mut p = flat.clone();
    let child = child_with_tracks(&mut p, "Child", flat.timeline.tracks.clone());
    nested_only(&mut p, child, 0, 15);

    let nested_plan = compile_export(&p).expect("nested classic export");
    let flat_plan = compile_export(&flat).expect("flat classic export");
    assert_same_plan(&nested_plan, &flat_plan);
    assert!(
        nested_plan
            .graph
            .contains("[v0][v1][v2]concat=n=3:v=1:a=0[vout]"),
        "{}",
        nested_plan.graph
    );
    assert!(
        !nested_plan.graph.contains("overlay"),
        "{}",
        nested_plan.graph
    );
    assert!(
        matches!(
            &p.timeline.video_track().unwrap().segments[0],
            Segment::Sequence(_)
        ),
        "compiling did not mutate the caller's nested timeline"
    );
}

#[test]
fn nested_window_trim_matches_the_equivalent_flat_slice() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let a1 = p.media[1].id;
    let child_tracks = vec![video_track(vec![
        clip(1, a0, 0, 4),
        gap(1),
        clip(2, a1, 0, 3),
    ])];
    let child = child_with_tracks(&mut p, "Child", child_tracks);
    nested_only(&mut p, child, 1, 6);

    let flat = p.with_active_timeline(nle_core::Timeline {
        tracks: vec![video_track(vec![
            clip(1, a0, 1, 4),
            gap(1),
            clip(2, a1, 0, 1),
        ])],
    });
    let nested_plan = compile_export(&p).expect("nested window export");
    let flat_plan = compile_export(&flat).expect("flat slice export");
    assert_same_plan(&nested_plan, &flat_plan);
    assert_eq!(nested_plan.duration, secs(5));
    assert_eq!(nested_plan.frames, 150);
}

#[test]
fn nested_overlays_text_adjustment_and_audio_match_flat_and_audio_only() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let a1 = p.media[1].id;
    p.audio.fade_in = Seconds::new(1, 2);
    let child_tracks = vec![
        video_track(vec![clip(1, a0, 0, 2), text(2, 1)]),
        video_track(vec![
            clip(3, a1, 0, 1),
            gap(1),
            Segment::Adjustment(AdjustmentSegment {
                id: 4,
                duration: secs(1),
                effects: vec![Effect::eq(0.0, 1.0, 0.8)],
            }),
        ]),
        audio_track(vec![clip(5, a0, 0, 3)]),
    ];
    let child = child_with_tracks(&mut p, "Child", child_tracks.clone());
    let fade_in = p.audio.fade_in;
    p.sequence_mut(child).unwrap().audio.fade_in = fade_in;
    nested_only(&mut p, child, 0, 3);
    let flat = p.with_active_timeline(nle_core::Timeline {
        tracks: child_tracks,
    });

    let nested_plan = compile_export(&p).expect("nested multi-track export");
    let flat_plan = compile_export(&flat).expect("flat multi-track export");
    assert_same_plan(&nested_plan, &flat_plan);
    let g = &nested_plan.graph;
    assert!(g.contains("overlay=format=auto"), "{g}");
    assert!(g.contains("drawtext="), "{g}");
    assert!(
        g.contains("eq=brightness=0:contrast=1:saturation=0.8"),
        "{g}"
    );
    assert!(g.contains("amix=inputs="), "{g}");
    assert_eq!(nested_plan.texts.len(), 1);
    assert_eq!(nested_plan.texts[0].text, "Nested");

    let nested_audio = compile_audio_only(&p, None).expect("nested audio master");
    let flat_audio = compile_audio_only(&flat, None).expect("flat audio master");
    assert_same_plan(&nested_audio, &flat_audio);
    assert_eq!(
        super::super::filter::audio_post_filter(&p).expect("flatten"),
        super::super::filter::audio_post_filter(&flat).expect("flatten"),
        "audio post sees the flattened timeline's audio material"
    );
    assert!(
        super::super::filter::audio_post_filter(&p)
            .expect("flatten")
            .expect("fade chain")
            .contains("afade=t=in"),
        "the sequence fade survives flattening"
    );
}

#[test]
fn nested_audio_post_does_not_silently_drop_flatten_errors() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let video = p.video.clone();
    let child = p
        .add_sequence("Child", Some(secs(24)), video)
        .expect("child sequence");
    p.sequence_mut(child).unwrap().timeline.tracks = vec![video_track(vec![clip(1, a0, 0, 2)])];
    p.audio.normalize = true;
    p.sequence_mut(child).unwrap().audio.normalize = true;
    nested_only(&mut p, child, 0, 2);

    let post = super::super::filter::audio_post_filter(&p).expect_err("audio post must refuse");
    assert!(
        matches!(
            post,
            nle_core::FlattenError::SettingsMismatch {
                sequence,
                field: "fps",
            } if sequence == child
        ),
        "{post:?}"
    );
    let post_gain = super::super::filter::audio_post_filter_with_gain(&p, Some(3.0))
        .expect_err("gained audio post must refuse");
    assert!(matches!(
        post_gain,
        nle_core::FlattenError::SettingsMismatch { sequence, .. } if sequence == child
    ));
    let measured = super::super::measure_normalize_gain(&p).expect_err("measurement must refuse");
    assert!(matches!(
        measured,
        nle_core::FlattenError::SettingsMismatch { sequence, .. } if sequence == child
    ));
}

#[test]
fn recursive_nesting_matches_the_equivalent_flat_leaf() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let grandchild = child_with_tracks(
        &mut p,
        "Grandchild",
        vec![video_track(vec![clip(9, a0, 0, 2)])],
    );
    let middle = child_with_tracks(
        &mut p,
        "Middle",
        vec![video_track(vec![nested(7, grandchild, 0, 2)])],
    );
    nested_only(&mut p, middle, 0, 2);
    let flat = p.with_active_timeline(nle_core::Timeline {
        tracks: vec![video_track(vec![clip(1, a0, 0, 2)])],
    });
    assert_same_plan(
        &compile_export(&p).expect("recursive nested export"),
        &compile_export(&flat).expect("flat leaf export"),
    );
}

#[test]
fn a_legal_transition_inside_a_nested_window_matches_flat() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let transition = Segment::Transition(Transition {
        id: 2,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: a0,
            src_in: secs(2),
            src_out: secs(3),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset: a0,
            src_in: secs(0),
            src_out: secs(1),
            effects: Vec::new(),
            owner: None,
        },
    });
    let child_tracks = vec![video_track(vec![
        clip(1, a0, 0, 2),
        transition,
        clip(3, a0, 1, 3),
    ])];
    let child = child_with_tracks(&mut p, "Child", child_tracks.clone());
    nested_only(&mut p, child, 0, 5);
    let flat = p.with_active_timeline(nle_core::Timeline {
        tracks: child_tracks,
    });
    let nested_plan = compile_export(&p).expect("nested transition export");
    let flat_plan = compile_export(&flat).expect("flat transition export");
    assert_same_plan(&nested_plan, &flat_plan);
    assert!(
        nested_plan.graph.contains("xfade=transition=fade:"),
        "{}",
        nested_plan.graph
    );
}

#[test]
fn nested_settings_mismatch_refuses_typed_naming_the_field() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let video = p.video.clone();
    let child = p
        .add_sequence("Child", Some(secs(24)), video)
        .expect("child sequence");
    p.sequence_mut(child).unwrap().timeline.tracks = vec![video_track(vec![clip(1, a0, 0, 2)])];
    nested_only(&mut p, child, 0, 2);
    let Err(err) = compile_export(&p) else {
        panic!("settings mismatch must refuse");
    };
    assert!(
        matches!(
            err,
            CompileError::Flatten(nle_core::FlattenError::SettingsMismatch {
                sequence,
                field: "fps",
            }) if sequence == child
        ),
        "{err:?}"
    );
    let message = err.to_string();
    assert!(
        message.contains(&format!("nested sequence #{child}")),
        "{message}"
    );
    assert!(message.contains("fps"), "{message}");
}

#[test]
fn nested_transition_adjacency_and_cut_refusals_are_typed() {
    let mut p = project_with_two_clips();
    let a0 = p.media[0].id;
    let child = child_with_tracks(&mut p, "Child", vec![video_track(vec![clip(1, a0, 0, 2)])]);
    p.timeline.video_track_mut().unwrap().segments =
        vec![full_fade_owner(a0), nested(3, child, 0, 2)];
    let Err(err) = compile_export(&p) else {
        panic!("unsafe adjacency must refuse");
    };
    assert!(
        matches!(
            err,
            CompileError::Flatten(nle_core::FlattenError::TransitionAdjacency { sequence: 1, .. })
        ),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .contains("transition side b is black beside clip"),
        "{err}"
    );

    let transition = Segment::Transition(Transition {
        id: 2,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: a0,
            src_in: secs(0),
            src_out: secs(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    });
    let cut_child = child_with_tracks(
        &mut p,
        "Cut",
        vec![video_track(vec![
            clip(1, a0, 0, 2),
            transition,
            clip(3, a0, 1, 3),
        ])],
    );
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Sequence(NestedSequence::new(
        1,
        cut_child,
        secs(1),
        Seconds::new(5, 2),
    ))];
    let Err(err) = compile_export(&p) else {
        panic!("cut transition must refuse");
    };
    assert!(
        matches!(
            err,
            CompileError::Flatten(nle_core::FlattenError::TransitionCut {
                sequence,
                ..
            }) if sequence == cut_child
        ),
        "{err:?}"
    );
}
