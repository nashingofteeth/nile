use std::collections::HashSet;

use super::*;
use crate::jobs::ExportPreset;
use crate::project::{AudioSource, Fit, Project, VideoSettings};
use crate::testing::Probe;
use crate::timeline::{
    AdjustmentSegment, Clip, NestedSequence, TextSegment, TextStyle, Track, TrackKind, Transition,
    TransitionKind, TransitionSource,
};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn asset(p: &mut Project, name: &str) -> u32 {
    p.add_asset(
        format!("/media/{name}.mp4").into(),
        Probe::new()
            .duration("20")
            .size(320, 240)
            .rate("30/1")
            .audio()
            .build(),
    )
    .expect("asset")
    .0
}

fn base_project() -> (Project, u32) {
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let asset = asset(&mut p, "a");
    (p, asset)
}

fn new_child(p: &mut Project, name: &str) -> u32 {
    let fps = p.fps;
    let video = p.video.clone();
    p.add_sequence(name, fps, video).expect("sequence")
}

fn clip(id: u32, asset: u32, start: i64, end: i64) -> Segment {
    Segment::Clip(Clip::new(id, asset, secs(start), secs(end)))
}

fn speed_clip(id: u32, asset: u32, start: i64, end: i64, speed: Seconds) -> Segment {
    let mut clip = Clip::new(id, asset, secs(start), secs(end));
    clip.speed = speed;
    Segment::Clip(clip)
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

fn set_root_tracks(p: &mut Project, tracks: Vec<Track>) {
    p.sequence_mut(1).expect("root").timeline.tracks = tracks;
}

fn set_sequence_tracks(p: &mut Project, id: u32, tracks: Vec<Track>) {
    p.sequence_mut(id).expect("sequence").timeline.tracks = tracks;
}

fn segment_durations(track: &Track) -> Vec<Seconds> {
    track.segments.iter().map(Segment::duration).collect()
}

fn clip_source(segment: &Segment) -> (Seconds, Seconds) {
    match segment {
        Segment::Clip(clip) => (clip.asset_in, clip.asset_out),
        other => panic!("expected clip, got {other:?}"),
    }
}

fn assert_flat(result: &FlattenedTimeline) {
    result
        .timeline
        .validate()
        .expect("flattened timeline validates");
    assert!(
        result.timeline.tracks.iter().all(|track| track
            .segments
            .iter()
            .all(|s| !matches!(s, Segment::Sequence(_)))),
        "no nested segment may remain"
    );
    let mut ids = HashSet::new();
    for track in &result.timeline.tracks {
        for segment in &track.segments {
            let id = match segment {
                Segment::Clip(c) => Some(c.id),
                Segment::Text(t) => Some(t.id),
                Segment::Adjustment(a) => Some(a.id),
                Segment::Transition(t) => Some(t.id),
                Segment::Gap(_) | Segment::Sequence(_) => None,
            };
            if let Some(id) = id {
                assert!(id > 0 && id < u32::MAX, "bad fresh id {id}");
                assert!(ids.insert(id), "duplicate flat id {id}");
                assert!(result.origins.contains_key(&id), "missing origin for {id}");
            }
            if let Segment::Transition(tr) = segment {
                for side in [&tr.a, &tr.b] {
                    if let Some(owner) = side.owner() {
                        assert!(owner > 0 && owner < u32::MAX, "bad owner id {owner}");
                        assert!(ids.insert(owner), "duplicate owner id {owner}");
                        assert!(result.origins.contains_key(&owner));
                    }
                }
            }
        }
    }
}

fn transition(id: u32, asset: u32) -> Segment {
    Segment::Transition(Transition {
        id,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: secs(2),
            src_out: secs(3),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset,
            src_in: secs(1),
            src_out: secs(2),
            effects: Vec::new(),
            owner: None,
        },
    })
}

fn flat_project_invariants(
    p: &Project,
    flat: &FlattenedTimeline,
) -> Result<(), crate::project::InvariantError> {
    let mut out = p.clone();
    let root = out.sequence_mut(1).expect("root");
    root.timeline = flat.timeline.clone();
    root.playhead = secs(0);
    out.invariants()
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

#[test]
fn root_tracks_map_original_track_numbers_to_flattened_base_tracks() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![
            video_track(vec![clip(1, asset, 0, 2)]),
            audio_track(vec![clip(2, asset, 0, 2)]),
        ],
    );
    set_root_tracks(
        &mut p,
        vec![
            video_track(vec![nested(1, child, 0, 2)]),
            audio_track(vec![clip(2, asset, 0, 2)]),
        ],
    );
    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_eq!(
        flat.timeline.tracks.len(),
        3,
        "child audio extra follows base"
    );
    assert_eq!(
        flat.root_tracks,
        vec![0, 2],
        "root video maps to child-video; root audio maps past the child-audio extra"
    );

    // A flat sequence maps every root track to itself.
    let (mut flat_project, asset) = base_project();
    set_root_tracks(
        &mut flat_project,
        vec![
            video_track(vec![clip(1, asset, 0, 1)]),
            audio_track(vec![clip(2, asset, 0, 1)]),
        ],
    );
    let flat = flatten_sequence(&flat_project, 1, None).expect("flat");
    assert_eq!(flat.root_tracks, vec![0, 1]);
}

#[test]
fn flatten_full_and_windowed_inlines_nested_base_with_exact_origins() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(&mut p, child, vec![video_track(vec![clip(7, asset, 0, 4)])]);
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            clip(1, asset, 0, 2),
            gap(1),
            nested(4, child, 1, 3),
        ])],
    );

    let full = flatten_sequence(&p, 1, None).expect("full flatten");
    assert_flat(&full);
    assert_eq!(full.timeline.tracks.len(), 1);
    let track = &full.timeline.tracks[0];
    assert_eq!(segment_durations(track), vec![secs(2), secs(1), secs(2)]);
    assert_eq!(clip_source(&track.segments[0]), (secs(0), secs(2)));
    assert_eq!(clip_source(&track.segments[2]), (secs(1), secs(3)));
    let root_leaf = match &track.segments[0] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    let child_leaf = match &track.segments[2] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    assert_eq!(
        full.origins[&root_leaf],
        SegmentOrigin {
            sequence: 1,
            segment: 1
        }
    );
    assert_eq!(
        full.origins[&child_leaf],
        SegmentOrigin {
            sequence: child,
            segment: 7
        }
    );
    assert!(full.origins.len() == 2);

    let windowed = flatten_sequence(&p, 1, Some((secs(1), secs(4)))).expect("windowed flatten");
    assert_flat(&windowed);
    let track = &windowed.timeline.tracks[0];
    assert_eq!(segment_durations(track), vec![secs(1), secs(1), secs(1)]);
    // root clip [0,2) sliced to its source [1,2), nested child window trimmed to [1,2).
    assert_eq!(clip_source(&track.segments[0]), (secs(1), secs(2)));
    assert_eq!(clip_source(&track.segments[2]), (secs(1), secs(2)));
    let child_leaf = match &track.segments[2] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    assert_eq!(
        windowed.origins[&child_leaf],
        SegmentOrigin {
            sequence: child,
            segment: 7
        }
    );
}

#[test]
fn child_overlays_and_audio_align_after_parent_track_up_to_root_end() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![
            video_track(vec![clip(1, asset, 0, 2)]),
            video_track(vec![clip(2, asset, 0, 2)]),
            audio_track(vec![clip(3, asset, 0, 2)]),
        ],
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![gap(1), nested(9, child, 0, 2), gap(1)])],
    );

    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    assert_eq!(flat.timeline.tracks.len(), 3);
    assert_eq!(flat.timeline.tracks[0].kind, TrackKind::Video);
    assert_eq!(flat.timeline.tracks[1].kind, TrackKind::Video);
    assert_eq!(flat.timeline.tracks[2].kind, TrackKind::Audio);
    for (ti, track) in flat.timeline.tracks.iter().enumerate() {
        assert_eq!(
            segment_durations(track),
            vec![secs(1), secs(2), secs(1)],
            "track {ti} must align to the root timeline end"
        );
        assert_eq!(clip_source(&track.segments[1]), (secs(0), secs(2)));
    }
    let overlay_id = match &flat.timeline.tracks[1].segments[1] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    let audio_id = match &flat.timeline.tracks[2].segments[1] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    assert_eq!(
        flat.origins[&overlay_id],
        SegmentOrigin {
            sequence: child,
            segment: 2
        }
    );
    assert_eq!(
        flat.origins[&audio_id],
        SegmentOrigin {
            sequence: child,
            segment: 3
        }
    );
}

#[test]
fn muted_child_and_parent_tracks_never_contribute() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    let mut muted_base = video_track(vec![clip(1, asset, 0, 2)]);
    muted_base.muted = true;
    let mut muted_overlay = video_track(vec![clip(2, asset, 0, 2)]);
    muted_overlay.muted = true;
    let overlay = video_track(vec![clip(3, asset, 0, 2)]);
    set_sequence_tracks(&mut p, child, vec![muted_base, overlay, muted_overlay]);
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            clip(1, asset, 0, 1),
            nested(4, child, 0, 2),
        ])],
    );

    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    assert_eq!(
        flat.timeline.tracks.len(),
        2,
        "only the unmuted overlay extra"
    );
    let parent = &flat.timeline.tracks[0];
    assert_eq!(segment_durations(parent), vec![secs(1), secs(2)]);
    assert!(matches!(parent.segments[1], Segment::Gap(_)));
    let extra = &flat.timeline.tracks[1];
    assert_eq!(segment_durations(extra), vec![secs(1), secs(2)]);
    assert_eq!(clip_source(&extra.segments[1]), (secs(0), secs(2)));
    assert!(
        flat.origins
            .values()
            .all(|origin| origin.sequence != child || origin.segment == 3),
        "muted child leaves must not appear: {:?}",
        flat.origins
    );
    assert_eq!(flat.origins.len(), 2, "root leaf + unmuted child overlay");

    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![
            video_track(vec![clip(1, asset, 0, 2)]),
            video_track(vec![clip(2, asset, 0, 2)]),
        ],
    );
    let mut muted_parent = video_track(vec![clip(1, asset, 0, 1), nested(4, child, 0, 2)]);
    muted_parent.muted = true;
    set_root_tracks(&mut p, vec![muted_parent]);
    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    assert_eq!(
        flat.timeline.tracks.len(),
        1,
        "parent mute omits all extras"
    );
    assert!(flat.timeline.tracks[0].muted);
    assert_eq!(
        segment_durations(&flat.timeline.tracks[0]),
        vec![secs(1), secs(2)]
    );
    assert!(matches!(
        flat.timeline.tracks[0].segments[1],
        Segment::Gap(_)
    ));
    assert_eq!(flat.origins.len(), 1);
    assert_eq!(
        flat.origins.values().next().copied(),
        Some(SegmentOrigin {
            sequence: 1,
            segment: 1
        })
    );
}

#[test]
fn audio_track_nesting_inlines_first_child_audio_and_ignores_child_video() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![
            video_track(vec![clip(8, asset, 0, 2)]),
            audio_track(vec![clip(1, asset, 0, 2)]),
            audio_track(vec![clip(2, asset, 0, 2)]),
        ],
    );
    set_root_tracks(
        &mut p,
        vec![
            video_track(vec![clip(1, asset, 0, 4)]),
            audio_track(vec![gap(1), nested(9, child, 0, 2), gap(1)]),
        ],
    );

    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    assert_eq!(flat.timeline.tracks.len(), 3);
    assert_eq!(flat.timeline.tracks[0].kind, TrackKind::Video);
    assert_eq!(flat.timeline.tracks[1].kind, TrackKind::Audio);
    assert_eq!(flat.timeline.tracks[2].kind, TrackKind::Audio);
    assert_eq!(segment_durations(&flat.timeline.tracks[0]), vec![secs(4)]);
    assert_eq!(
        segment_durations(&flat.timeline.tracks[1]),
        vec![secs(1), secs(2), secs(1)]
    );
    assert_eq!(
        segment_durations(&flat.timeline.tracks[2]),
        vec![secs(1), secs(2), secs(1)]
    );
    // The root video clip is also in origins; check the ignored child leaf id
    // never appears.
    assert!(
        flat.origins
            .values()
            .all(|origin| origin.sequence != child || origin.segment != 8)
    );
    assert_eq!(
        flat.origins.len(),
        3,
        "root video leaf + child base audio + child extra audio"
    );

    let child_without_audio = new_child(&mut p, "NoAudio");
    set_sequence_tracks(
        &mut p,
        child_without_audio,
        vec![video_track(vec![clip(1, asset, 0, 2)])],
    );
    set_root_tracks(
        &mut p,
        vec![
            video_track(vec![clip(1, asset, 0, 2)]),
            audio_track(vec![nested(5, child_without_audio, 0, 2)]),
        ],
    );
    let flat = flatten_sequence(&p, 1, None).expect("flatten audio without audio");
    assert_flat(&flat);
    assert_eq!(flat.timeline.tracks.len(), 2);
    assert_eq!(segment_durations(&flat.timeline.tracks[1]), vec![secs(2)]);
    assert!(matches!(
        flat.timeline.tracks[1].segments[0],
        Segment::Gap(_)
    ));
}

#[test]
fn recursive_nesting_uses_leaf_provenance_and_allows_repeated_siblings() {
    let (mut p, asset) = base_project();
    let middle = new_child(&mut p, "Middle");
    let leaf = new_child(&mut p, "Leaf");
    set_sequence_tracks(&mut p, leaf, vec![video_track(vec![clip(5, asset, 0, 2)])]);
    set_sequence_tracks(
        &mut p,
        middle,
        vec![video_track(vec![nested(9, leaf, 0, 2)])],
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            nested(2, middle, 0, 2),
            nested(3, middle, 0, 2),
        ])],
    );

    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    let track = &flat.timeline.tracks[0];
    assert_eq!(segment_durations(track), vec![secs(2), secs(2)]);
    let first = match &track.segments[0] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    let second = match &track.segments[1] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    assert_ne!(first, second);
    let expected = SegmentOrigin {
        sequence: leaf,
        segment: 5,
    };
    assert_eq!(flat.origins[&first], expected);
    assert_eq!(flat.origins[&second], expected);
    assert_eq!(flat.origins.len(), 2);
}

#[test]
fn transition_cut_is_typed_and_aligned_transitions_keep_origins() {
    let (mut p, asset) = base_project();
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            clip(1, asset, 0, 2),
            transition(2, asset),
            clip(3, asset, 2, 4),
        ])],
    );
    let cut = (secs(1), Seconds::new(5, 2));
    assert_eq!(
        flatten_sequence(&p, 1, Some(cut)).unwrap_err(),
        FlattenError::TransitionCut {
            sequence: 1,
            start: cut.0,
            end: cut.1,
        }
    );
    // Aligned boundaries that leave the transition outside are allowed.
    flatten_sequence(&p, 1, Some((secs(0), secs(2)))).expect("ends at transition start");
    flatten_sequence(&p, 1, Some((secs(3), secs(5)))).expect("starts at transition end");

    let full = flatten_sequence(&p, 1, Some((secs(0), secs(5)))).expect("includes transition");
    assert_flat(&full);
    let transition_id = match &full.timeline.tracks[0].segments[1] {
        Segment::Transition(tr) => tr.id,
        _ => unreachable!(),
    };
    assert_eq!(
        full.origins[&transition_id],
        SegmentOrigin {
            sequence: 1,
            segment: 2
        }
    );

    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![video_track(vec![
            clip(1, asset, 0, 2),
            transition(2, asset),
            clip(3, asset, 2, 4),
        ])],
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![Segment::Sequence(NestedSequence::new(
            1, child, cut.0, cut.1,
        ))])],
    );
    assert_eq!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::TransitionCut {
            sequence: child,
            start: cut.0,
            end: cut.1,
        }
    );
}

#[test]
fn missing_self_and_cyclic_targets_are_rejected_without_validate() {
    let (mut p, asset) = base_project();
    assert_eq!(
        flatten_sequence(&p, 99, None).unwrap_err(),
        FlattenError::MissingSequence(99)
    );

    set_root_tracks(&mut p, vec![video_track(vec![nested(1, 99, 0, 1)])]);
    assert_eq!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::MissingTarget {
            sequence: 1,
            segment: 1,
            target: 99,
        }
    );

    set_root_tracks(&mut p, vec![video_track(vec![nested(1, 1, 0, 1)])]);
    assert_eq!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::SelfReference {
            sequence: 1,
            segment: 1,
        }
    );

    let third = new_child(&mut p, "Third");
    let second = new_child(&mut p, "Second");
    set_sequence_tracks(
        &mut p,
        second,
        vec![video_track(vec![nested(1, third, 0, 1)])],
    );
    set_sequence_tracks(
        &mut p,
        third,
        vec![video_track(vec![nested(1, second, 0, 1)])],
    );
    set_root_tracks(&mut p, vec![video_track(vec![nested(1, second, 0, 1)])]);
    assert_eq!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::Cycle {
            path: vec![second, third, second],
        }
    );
    let _ = asset;
}

#[test]
fn invalid_and_out_of_bounds_windows_are_rejected() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(&mut p, child, vec![video_track(vec![clip(1, asset, 0, 2)])]);
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            clip(1, asset, 0, 2),
            nested(2, child, 0, 2),
        ])],
    );

    assert!(matches!(
        flatten_sequence(&p, 1, Some((secs(1), secs(1)))).unwrap_err(),
        FlattenError::InvalidWindow { .. }
    ));
    assert!(matches!(
        flatten_sequence(&p, 1, Some((secs(-1), secs(1)))).unwrap_err(),
        FlattenError::InvalidWindow { .. }
    ));
    assert_eq!(
        flatten_sequence(&p, 1, Some((secs(0), secs(10)))).unwrap_err(),
        FlattenError::WindowOutOfBounds {
            sequence: 1,
            segment: None,
            start: secs(0),
            end: secs(10),
            length: secs(4),
        }
    );

    set_root_tracks(&mut p, vec![video_track(vec![nested(2, child, 0, 9)])]);
    assert_eq!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::WindowOutOfBounds {
            sequence: child,
            segment: Some(2),
            start: secs(0),
            end: secs(9),
            length: secs(2),
        }
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![Segment::Sequence(NestedSequence::new(
            2,
            child,
            secs(-1),
            secs(1),
        ))])],
    );
    assert!(matches!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::InvalidWindow { .. }
    ));
}

#[test]
fn transition_owner_ids_are_remapped_to_fresh_ids_with_origins() {
    let (mut p, asset) = base_project();
    set_root_tracks(
        &mut p,
        vec![video_track(vec![Segment::Transition(Transition {
            id: 2,
            dur: secs(1),
            kind: TransitionKind::Dip {
                color: crate::timeline::Rgb::BLACK,
            },
            a: TransitionSource::Clip {
                asset,
                src_in: secs(0),
                src_out: secs(1),
                effects: Vec::new(),
                owner: Some(5),
            },
            b: TransitionSource::Black,
        })])],
    );
    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    let Segment::Transition(tr) = &flat.timeline.tracks[0].segments[0] else {
        unreachable!()
    };
    let owner = tr.a.owner().expect("owner");
    assert_ne!(owner, 5);
    assert_ne!(owner, tr.id);
    assert_eq!(
        flat.origins[&tr.id],
        SegmentOrigin {
            sequence: 1,
            segment: 2
        }
    );
    assert_eq!(
        flat.origins[&owner],
        SegmentOrigin {
            sequence: 1,
            segment: 5
        }
    );
}

#[test]
fn flatten_keeps_transition_adjacency_invariants() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(&mut p, child, vec![video_track(vec![clip(1, asset, 0, 2)])]);
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            full_fade_owner(asset),
            nested(3, child, 0, 2),
        ])],
    );
    p.invariants().expect("root fixture is valid");

    // Child clip directly after a Black transition side would break
    // transition adjacency; refuse typed instead of emitting invalid output.
    let err = flatten_sequence(&p, 1, None).unwrap_err();
    assert!(
        matches!(err, FlattenError::TransitionAdjacency { sequence: 1, .. }),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .contains("transition side b is black beside clip"),
        "{err}"
    );

    // A leading gap keeps adjacency valid and the flattened project passes the
    // full shared invariant checker.
    let child_gap = new_child(&mut p, "ChildGap");
    set_sequence_tracks(
        &mut p,
        child_gap,
        vec![video_track(vec![gap(1), clip(1, asset, 0, 1)])],
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            full_fade_owner(asset),
            nested(3, child_gap, 0, 2),
        ])],
    );
    p.invariants().expect("gap fixture is valid");
    let flat = flatten_sequence(&p, 1, None).expect("adjacent gap is valid");
    assert_flat(&flat);
    flat_project_invariants(&p, &flat).expect("flattened output passes project invariants");
}

#[test]
fn empty_child_extras_are_omitted_or_precisely_documented() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![
            video_track(vec![clip(1, asset, 0, 2)]),
            video_track(vec![gap(2), clip(2, asset, 0, 2)]),
            audio_track(vec![gap(2), clip(3, asset, 0, 2)]),
        ],
    );
    set_root_tracks(&mut p, vec![video_track(vec![nested(4, child, 0, 2)])]);

    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    assert_eq!(
        flat.timeline.tracks.len(),
        1,
        "window-empty extra video/audio tracks must be omitted"
    );
    assert_eq!(segment_durations(&flat.timeline.tracks[0]), vec![secs(2)]);
    assert_eq!(flat.origins.len(), 1);
    assert_eq!(
        flat.origins.values().next().copied(),
        Some(SegmentOrigin {
            sequence: child,
            segment: 1
        })
    );
}

#[test]
fn overflowing_nested_window_is_invalid_window() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(&mut p, child, vec![video_track(vec![clip(1, asset, 0, 1)])]);
    let huge = Segment::Sequence(NestedSequence::new(
        2,
        child,
        Seconds::new(i64::MIN, 1),
        Seconds::new(i64::MAX, 1),
    ));
    set_root_tracks(&mut p, vec![video_track(vec![huge.clone()])]);

    let err = flatten_sequence(&p, 1, None).unwrap_err();
    assert!(
        matches!(
            err,
            FlattenError::InvalidWindow {
                sequence,
                segment: Some(2),
                ..
            } if sequence == child
        ),
        "{err:?}"
    );
    assert!(
        err.to_string().contains(&format!("sequence #{child}")),
        "{err}"
    );
    assert!(err.to_string().contains("segment #2"), "{err}");

    let mut muted = video_track(vec![huge]);
    muted.muted = true;
    set_root_tracks(&mut p, vec![muted]);
    let err = flatten_sequence(&p, 1, None).unwrap_err();
    assert!(
        matches!(
            err,
            FlattenError::InvalidWindow {
                sequence,
                segment: Some(2),
                ..
            } if sequence == child
        ),
        "{err:?}"
    );
}

mod review;
