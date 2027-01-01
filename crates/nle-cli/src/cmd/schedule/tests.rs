//! Chunk-planner, cache-key and scheduler tests.

use super::*;

use super::cache::chunk_hash;
use super::planner::{
    Chunk, boundaries_on_frames, candidates, choose_cuts, chunks, frame_aligned, snap, transitions,
};
use super::run::{chunk_project, run};
use crate::cmd::export::QualityPreset;
use nle_core::timeline::{Clip, Gap, TrackKind, TransitionKind, TransitionSource};

fn project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 180,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe())
        .expect("asset");
    p.timeline.tracks = vec![Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![
            Segment::Clip(Clip::new(
                a,
                a,
                Seconds::from_integer(0),
                Seconds::from_integer(2),
            )),
            Segment::Transition(Transition {
                id: 1,
                dur: Seconds::from_integer(1),
                kind: TransitionKind::Dissolve,
                a: TransitionSource::Clip {
                    asset: a,
                    src_in: Seconds::from_integer(2),
                    src_out: Seconds::from_integer(3),
                    effects: Vec::new(),
                    owner: None,
                },
                b: TransitionSource::Clip {
                    asset: a,
                    src_in: Seconds::from_integer(0),
                    src_out: Seconds::from_integer(1),
                    effects: Vec::new(),
                    owner: None,
                },
            }),
            Segment::Clip(Clip::new(
                a,
                a,
                Seconds::from_integer(1),
                Seconds::from_integer(3),
            )),
        ],
    }];
    p
}

fn probe() -> nle_core::RawProbe {
    nle_core::testing::Probe::new()
        .size(320, 180)
        .duration("10")
        .build()
}

#[test]
fn sub_frame_segments_disable_the_scheduler() {
    let mut p = project();
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
        c.speed = Seconds::new(7, 3);
    }
    assert!(!frame_aligned(&p));
    let mut p = project();
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
        c.asset_in = Seconds::new(1, 7);
    }
    assert!(!frame_aligned(&p));
    let p = project();
    assert!(frame_aligned(&p));
}

// A user `--fps` of 5e18 makes `segment * fps` overflow `Ratio<i64>`: the
// plain `*` panicked in debug (`nile export --parallel 2`) and wrapped in
// release. `frame_aligned` must refuse; `snap`'s frame product must also stay
// checked after that gate, and an unrepresentable midpoint must reject the
// whole planner instead of leaving an off-grid cut.
#[test]
fn an_extreme_rate_is_refused_by_the_planner() {
    let mut p = project();
    p.fps = Some(Seconds::new(5_000_000_000_000_000_000, 1));
    assert!(!frame_aligned(&p));

    let fps = Seconds::new(3_000_000_000_000_000_001, 3);
    // 9 s lands exactly on 9; the 4.5 s midpoint rounds to a frame whose
    // `frame / fps` numerator no longer fits `i64`.
    assert_eq!(
        snap(Some(&fps), Seconds::from_integer(9)),
        Some(Seconds::from_integer(9))
    );
    assert_eq!(snap(Some(&fps), Seconds::new(9, 2)), None);

    // `snap` runs on the candidates/total path *after* `frame_aligned`
    // passes. A frame count times a large denominator must refuse (`None`),
    // never overflow `i64`: the product is taken in `i128`, and the reduced
    // frame that no longer fits is a typed refusal.
    let huge = Seconds::new(6_000_000_000_000_000_001, 3);
    let snapped = std::panic::catch_unwind(|| snap(Some(&huge), Seconds::from_integer(6)));
    assert!(snapped.is_ok(), "snap overflowed on an extreme rate");
    assert_eq!(
        snapped.unwrap(),
        None,
        "an unrepresentable grid position is refused"
    );

    // [clip 0..3][transition 3..6][clip 6..9]: the 4.5 s midpoint is the
    // candidate that used to come back snapped to 4.5 s even though its grid
    // position is unrepresentable. The chunked path must be refused whole.
    let mut p = project();
    p.fps = Some(fps);
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
        c.asset_out = Seconds::from_integer(3);
    }
    if let Segment::Transition(t) = &mut p.timeline.tracks[0].segments[1] {
        t.dur = Seconds::from_integer(3);
    }
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[2] {
        c.asset_in = Seconds::from_integer(0);
        c.asset_out = Seconds::from_integer(3);
    }
    assert_eq!(p.timeline.end(), Seconds::from_integer(9));
    assert!(frame_aligned(&p), "the gate passes: 3 s spans are on grid");
    assert_eq!(choose_cuts(&p, 2), None, "the 4.5 s midpoint is off grid");
}

#[test]
fn boundaries_include_transition_midpoints() {
    let p = project();
    let total = p.timeline.end();
    let points = candidates(&p).unwrap();
    assert!(points.contains(&(Seconds::from_integer(2) + Seconds::new(1, 2))));
    assert!(points.contains(&total));
}

/// The fixture is `[clip 0..2][transition 2..3][clip 3..5]`, so the only
/// interior cut points are 2, 2.5 (the blend midpoint) and 3.
#[test]
fn cuts_land_on_the_nearest_cut_point_not_a_raw_fraction() {
    let p = project();
    // Thirds of 5 s are 1.667 and 3.333 — neither is a cut, so the
    // scheduler must fall back to the nearest one, never encode from the
    // middle of a clip's frame.
    assert_eq!(
        choose_cuts(&p, 3).unwrap(),
        vec![
            Seconds::from_integer(0),
            Seconds::from_integer(2),
            Seconds::from_integer(3),
            p.timeline.end(),
        ]
    );
}

#[test]
fn one_or_zero_workers_is_the_single_export() {
    let p = project();
    let whole = vec![Seconds::from_integer(0), p.timeline.end()];
    assert_eq!(choose_cuts(&p, 1).unwrap(), whole);
    // `--parallel 0` must not divide by zero on the way to "no split".
    assert_eq!(choose_cuts(&p, 0).unwrap(), whole);
}

#[test]
fn every_split_is_sorted_bounded_and_distinct() {
    let p = project();
    for workers in 2..=8 {
        let cuts = choose_cuts(&p, workers).unwrap();
        assert_eq!(cuts.first(), Some(&Seconds::from_integer(0)), "{workers}");
        assert_eq!(cuts.last(), Some(&p.timeline.end()), "{workers}");
        for pair in cuts.windows(2) {
            assert!(pair[0] < pair[1], "unordered or empty range: {pair:?}");
        }
        assert!(
            cuts.len() <= workers + 1,
            "more cuts than requested: {cuts:?}"
        );
    }
}

#[test]
fn degenerate_cut_lists_produce_no_chunks() {
    let p = project();
    assert!(chunks(&p, &[]).unwrap().is_empty());
    assert!(chunks(&p, &[Seconds::from_integer(1)]).unwrap().is_empty());
    // Repeated cuts would be zero-width chunks; they are skipped, not
    // passed to ffmpeg as `-ss N -to N`.
    let repeated = [Seconds::from_integer(0), Seconds::from_integer(0)];
    assert!(chunks(&p, &repeated).unwrap().is_empty());
}

#[test]
fn snap_rounds_to_the_nearest_frame() {
    let fps = Seconds::from_integer(30);
    // 1.01 s is 30.3 frames -> frame 30; 1.02 s is 30.6 -> frame 31.
    assert_eq!(
        snap(Some(&fps), Seconds::new(101, 100)),
        Some(Seconds::from_integer(1))
    );
    assert_eq!(
        snap(Some(&fps), Seconds::new(102, 100)),
        Some(Seconds::new(31, 30))
    );
    // No fps (a probe that failed) leaves the time alone.
    assert_eq!(
        snap(None, Seconds::new(101, 100)),
        Some(Seconds::new(101, 100))
    );
}

#[test]
fn transitions_are_reported_with_their_output_span() {
    assert_eq!(
        transitions(&project()),
        vec![(Seconds::from_integer(2), Seconds::from_integer(3))]
    );
}

#[test]
fn a_zero_or_missing_fps_disables_the_scheduler() {
    let mut p = project();
    p.fps = None;
    assert!(!frame_aligned(&p));
    p.fps = Some(Seconds::from_integer(0));
    assert!(!frame_aligned(&p));
}

fn audible(mut p: Project) -> Project {
    p.media[0].probe.streams.push(nle_core::RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        sample_rate: Some("48000".into()),
        channels: Some(2),
        channel_layout: Some("stereo".into()),
        ..Default::default()
    });
    p
}

/// Audio post is a whole-programme stage: a chunk graph must carry the
/// plain mix, or every chunk (and every seam) gets its own loudnorm/fades.
#[test]
fn a_chunk_graph_never_applies_audio_post() {
    let mut p = audible(project());
    p.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::from_integer(1),
        fade_out: Seconds::from_integer(1),
    };
    let full = nle_ffmpeg::compile_export(&p).unwrap().graph;
    assert!(full.contains("loudnorm"), "{full}");
    assert!(full.contains("afade"), "{full}");

    let chunk = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::from_integer(2),
        pre: Seconds::from_integer(0),
        post: Seconds::from_integer(2),
    };
    let sub = chunk_project(&p, &chunk).unwrap();
    let g = nle_ffmpeg::compile_export(&sub).unwrap().graph;
    assert!(!g.contains("loudnorm"), "{g}");
    assert!(!g.contains("afade"), "{g}");
}

#[test]
fn audio_post_settings_do_not_invalidate_chunks() {
    let p = project();
    let spec = ExportOptions::default().spec(Path::new("/tmp/out.mp4"));
    let one = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::from_integer(2),
        pre: Seconds::from_integer(0),
        post: Seconds::from_integer(2),
    };
    let mut posted = p.clone();
    posted.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::from_integer(1),
        fade_out: Seconds::from_integer(1),
    };
    assert_eq!(
        chunk_hash(&p, &spec, &one),
        chunk_hash(&posted, &spec, &one),
        "chunks are audio-post-free, so the settings must not rebuild them"
    );
}

#[test]
fn an_empty_timeline_has_nothing_to_schedule() {
    let mut skipped = None;
    let out = Path::new("/tmp/out.mp4");
    let result = run(
        &Project::new(),
        Path::new("/tmp/p.json"),
        out,
        &ExportOptions::default(),
        4,
        true,
        &mut skipped,
    )
    .unwrap();
    assert!(result.is_none());
    assert_eq!(skipped, Some("nothing to split"));
}

#[test]
fn chunk_hash_is_stable_but_respects_the_chunk_and_the_preset() {
    let p = project();
    let out = Path::new("/tmp/out.mp4");
    let balanced = ExportOptions::default().spec(out);
    let max = ExportOptions {
        preset: Some(QualityPreset::Max),
        ..Default::default()
    }
    .spec(out);
    let one = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::from_integer(2),
        pre: Seconds::from_integer(0),
        post: Seconds::from_integer(2),
    };
    let two = Chunk {
        a: Seconds::from_integer(2),
        b: Seconds::from_integer(5),
        pre: Seconds::from_integer(2),
        post: Seconds::from_integer(5),
    };
    assert_eq!(
        chunk_hash(&p, &balanced, &one),
        chunk_hash(&p, &balanced, &one)
    );
    assert_ne!(
        chunk_hash(&p, &balanced, &one),
        chunk_hash(&p, &balanced, &two)
    );
    assert_ne!(chunk_hash(&p, &balanced, &one), chunk_hash(&p, &max, &one));
}

#[test]
fn moving_the_playhead_does_not_invalidate_chunks() {
    let p = project();
    let spec = ExportOptions::default().spec(Path::new("/tmp/out.mp4"));
    let one = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::from_integer(2),
        pre: Seconds::from_integer(0),
        post: Seconds::from_integer(2),
    };
    // The TUI persists the playhead on every seek; no render reads it, so
    // it must not be part of the cache key.
    let mut moved = p.clone();
    moved.set_playhead(1.5);
    assert_ne!(moved.playhead, p.playhead);
    assert_eq!(chunk_hash(&p, &spec, &one), chunk_hash(&moved, &spec, &one));
}

#[test]
fn chunk_hash_ignores_other_sequences() {
    let p = project();
    let spec = ExportOptions::default().spec(Path::new("/tmp/out.mp4"));
    let one = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::from_integer(2),
        pre: Seconds::from_integer(0),
        post: Seconds::from_integer(2),
    };
    let mut other = p.clone();
    let id = other
        .add_sequence("Second", Some(Seconds::from_integer(24)), None)
        .unwrap();
    let sequence = other.sequence_mut(id).unwrap();
    sequence.playhead = Seconds::from_integer(3);
    sequence.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(Gap {
        duration: Seconds::from_integer(2),
    })];
    assert_eq!(
        chunk_hash(&p, &spec, &one),
        chunk_hash(&other, &spec, &one),
        "a move or edit in sequence 2 must not invalidate sequence 1"
    );

    other.select_sequence(id).unwrap();
    assert_ne!(
        chunk_hash(&p, &spec, &one),
        chunk_hash(&other, &spec, &one),
        "switching the active sequence changes what is rendered"
    );
}

/// The fixture plus a second video track reading a 24 fps source: a cut at
/// 1/30 s is a project frame but not a frame of that source.
fn two_rate_project() -> Project {
    let mut p = project();
    let mut probe24 = probe();
    probe24.streams[0].r_frame_rate = Some("24/1".into());
    let (b, _) = p
        .add_asset("/media/blue.mp4".into(), probe24)
        .expect("asset");
    p.timeline.tracks.push(Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![Segment::Clip(Clip::new(
            b,
            b,
            Seconds::from_integer(0),
            Seconds::from_integer(5),
        ))],
    });
    p
}

#[test]
fn a_cut_inside_another_tracks_clip_must_land_on_its_source_frame() {
    let p = two_rate_project();
    let off_grid = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::new(1, 30),
        pre: Seconds::from_integer(0),
        post: Seconds::new(1, 30),
    };
    assert!(!boundaries_on_frames(&p, &[off_grid]));
    // 1/3 s is frame 10 at 30 fps and frame 8 at 24 fps.
    let on_grid = Chunk {
        a: Seconds::from_integer(0),
        b: Seconds::new(1, 3),
        pre: Seconds::from_integer(0),
        post: Seconds::new(1, 3),
    };
    assert!(boundaries_on_frames(&p, &[on_grid]));
}

fn blend(id: u32, a: u32, dur: Seconds) -> Segment {
    Segment::Transition(Transition {
        id,
        dur,
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: a,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset: a,
            src_in: Seconds::from_integer(1),
            src_out: Seconds::from_integer(2),
            effects: Vec::new(),
            owner: None,
        },
    })
}

fn gap(duration: Seconds) -> Segment {
    Segment::Gap(Gap { duration })
}

/// Two blends on different tracks: widening for the second (2.0..3.0)
/// reaches the first (2.9..3.1). One pass would stop at 3.0 and slice the
/// first blend in half.
#[test]
fn widening_follows_a_chain_of_transitions_on_other_tracks() {
    let mut p = project();
    let a = p.media[0].id;
    p.timeline.tracks = vec![
        Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments: vec![gap(Seconds::new(29, 10)), blend(1, a, Seconds::new(2, 10))],
        },
        Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments: vec![
                gap(Seconds::from_integer(2)),
                blend(2, a, Seconds::from_integer(1)),
            ],
        },
    ];
    let cuts = vec![
        Seconds::from_integer(2),
        Seconds::new(21, 10),
        Seconds::new(31, 10),
    ];
    let chunks = chunks(&p, &cuts).unwrap();
    assert_eq!(chunks[0].pre, Seconds::from_integer(2));
    assert_eq!(chunks[0].post, Seconds::new(31, 10));
}

#[test]
fn chunk_project_turns_a_hostile_slice_into_an_error_not_a_panic() {
    let mut p = project();
    let d = 5_000_000_000_000_000_000i64;
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[0] {
        c.asset_in = Seconds::new(1, d);
        c.asset_out = Seconds::new(2, d);
        c.speed = Seconds::new(1, d);
    } else {
        panic!("expected a clip");
    }
    p.timeline.tracks[0].segments.truncate(1);
    let chunk = Chunk {
        a: Seconds::new(1, 2),
        b: Seconds::from_integer(1),
        pre: Seconds::new(1, 2),
        post: Seconds::from_integer(1),
    };
    let result = std::panic::catch_unwind(|| chunk_project(&p, &chunk));
    assert!(
        result.is_ok(),
        "chunk_project panicked on hostile rationals"
    );
    assert!(result.unwrap().is_err());
}

#[test]
fn chunks_include_the_whole_transition_around_a_midpoint_split() {
    let p = project();
    let cuts = vec![
        Seconds::from_integer(0),
        Seconds::from_integer(2) + Seconds::new(1, 2),
        p.timeline.end(),
    ];
    let chunks = chunks(&p, &cuts).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].pre, Seconds::from_integer(0));
    assert_eq!(chunks[0].post, Seconds::from_integer(3));
    assert_eq!(chunks[1].pre, Seconds::from_integer(2));
    assert_eq!(chunks[1].post, p.timeline.end());
    p.timeline
        .slice_range(chunks[0].pre, chunks[0].post)
        .unwrap();
    p.timeline
        .slice_range(chunks[1].pre, chunks[1].post)
        .unwrap();
}
