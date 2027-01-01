//! Single- and multi-track graph compilation: clips, gaps, retime and transitions.

use super::*;
use nle_core::testing::TestProject;

// A transition on an audio track never came from an edit path (they
// refuse one there); a hand-edited project must not compile into a graph
// whose xfade reads a stream that doesn't exist — refuse with a clear
// error.
#[test]
fn a_transition_on_an_audio_track_is_refused() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![Segment::Transition(Transition {
        id: 1,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: a,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })];
    assert!(matches!(
        compile_export(&p),
        Err(CompileError::TransitionOnAudioTrack)
    ));
}

#[test]
fn a_hostile_transition_side_rate_is_refused_before_rendering() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    let big = 10_000_000_000_000_000i64;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Transition(Transition {
            id: 7,
            dur: Seconds::new(1, big - 1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: Seconds::new(1, big),
                src_out: Seconds::new(big - 1, big),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }),
        Segment::Clip(Clip::new(
            3,
            a,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
    ];
    assert!(
        matches!(compile_export(&p), Err(CompileError::TransitionRate(7))),
        "the graph compiler must refuse an unrepresentable side rate"
    );
}

#[test]
fn compiles_clips_gap_and_concat() {
    let p = project_with_two_clips();
    let plan = compile_export(&p).unwrap();

    // inputs: deduped, first-use order
    assert_eq!(
        plan.inputs,
        vec![PathBuf::from("a.mp4"), PathBuf::from("b.mp4")]
    );
    assert_eq!(plan.width, 1920);
    assert_eq!(plan.height, 1080);

    let g = &plan.graph;
    // clip 1: full 10s from input 0
    assert!(g.contains("[0:v]trim=start=0:duration=10,"), "{g}");
    assert!(g.contains("[0:a]atrim=start=0:duration=10,"), "{g}");
    // gap → black + silence
    assert!(g.contains("color=c=black:s=1920x1080:r=30/1:d=2"), "{g}");
    // clip 2: src 2–5 from input 1; b.mp4 has no audio → anullsrc
    assert!(g.contains("[1:v]trim=start=2:duration=3,"), "{g}");
    assert!(
        g.contains("anullsrc=r=48000:cl=stereo,atrim=duration=3"),
        "{g}"
    );
    // concat of 3 segments, video then audio
    assert!(g.contains("[v0][v1][v2]concat=n=3:v=1:a=0[vout]"), "{g}");
    assert!(g.contains("[a0][a1][a2]concat=n=3:v=0:a=1[aout]"), "{g}");

    // frame math: 300 + 60 + 90 = 450 frames @ 30fps
    assert_eq!(plan.frames, 450);
    assert_eq!(plan.duration, Seconds::from_integer(15));
}

#[test]
fn the_classic_single_track_graph_is_pinned() {
    // The simple case is promised byte-identical output (AGENTS.md and the
    // module docs). Substring checks cannot notice a changed separator or
    // order, so pin the whole graph; a deliberate change updates this one
    // string.
    let plan = compile_export(&project_with_two_clips()).unwrap();
    assert_eq!(
        plan.graph,
        concat!(
            "[0:v]trim=start=0:duration=10,setpts=PTS-STARTPTS,scale=1920:1080,",
            "setsar=1,fps=30/1,format=yuv420p[v0];\n",
            "[0:a]atrim=start=0:duration=10,asetpts=PTS-STARTPTS,",
            "aformat=sample_rates=48000:channel_layouts=stereo[a0];\n",
            "color=c=black:s=1920x1080:r=30/1:d=2,format=yuv420p[v1];\n",
            "anullsrc=r=48000:cl=stereo,atrim=duration=2,asetpts=PTS-STARTPTS[a1];\n",
            "[1:v]trim=start=2:duration=3,setpts=PTS-STARTPTS,scale=1920:1080,",
            "setsar=1,fps=30/1,format=yuv420p[v2];\n",
            "anullsrc=r=48000:cl=stereo,atrim=duration=3,asetpts=PTS-STARTPTS[a2];\n",
            "[v0][v1][v2]concat=n=3:v=1:a=0[vout];\n",
            "[a0][a1][a2]concat=n=3:v=0:a=1[aout]\n",
        )
    );
}

#[test]
fn speed_clip_retimes_the_graph() {
    let mut p = TestProject::new().with_fps("24").with_canvas(1920, 1080);
    let a = p.add_media("a.mp4", probe_report("10", 1920, 1080, "30000/1001", true));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::new(1001, 1250), // 24 / (30000/1001) = 0.8008x
        effects: Vec::new(),
        link: None,
    })];
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    assert!(g.contains("setpts=(PTS-STARTPTS)/0.8008"), "{g}");
    assert!(g.contains("atempo=0.8008"), "{g}");
    // the trim is the SOURCE span (5s), not the 6.24s timeline span
    assert!(g.contains("duration=5,"), "{g}");
    assert_eq!(
        plan.duration,
        Seconds::from_integer(5) / Seconds::new(1001, 1250)
    );
}

#[test]
fn a_sub_microsecond_span_is_formatted_nonzero_in_the_graph() {
    let mut p = TestProject::new().with_fps("30").with_canvas(320, 240);
    let a = p.add_media("a.mp4", probe_report("10", 320, 240, "30/1", false));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::new(1, 8_000_000_000),
        speed: Seconds::new(1, 1_000_000_000_000),
        effects: Vec::new(),
        link: None,
    })];
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    assert!(
        g.contains("trim=start=0:duration=0.000000000125,"),
        "the tiny source span must not collapse to 0: {g}"
    );
    assert!(
        g.contains("setpts=(PTS-STARTPTS)/0.000000000001"),
        "the tiny rate must not become a zero divisor: {g}"
    );
}

#[test]
fn extreme_slowdown_chains_atempo() {
    let mut p = TestProject::new().with_fps("24").with_canvas(1920, 1080);
    let a = p.add_media("a.mp4", probe_report("10", 1920, 1080, "60000/1001", true));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::new(1001, 2500), // 24 / (60000/1001) = 0.4004x
        effects: Vec::new(),
        link: None,
    })];
    let plan = compile_export(&p).unwrap();
    // atempo can't do 0.4x in one step; it splits into 0.5 x 0.8008
    assert!(
        plan.graph.contains("atempo=0.5,atempo=0.8008"),
        "{}",
        plan.graph
    );
}

#[test]
fn extreme_speedup_chains_atempo() {
    let mut p = TestProject::new().with_fps("24").with_canvas(1920, 1080);
    let a = p.add_media("a.mp4", probe_report("10", 1920, 1080, "30000/1001", true));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(5),
        effects: Vec::new(),
        link: None,
    })];
    let plan = compile_export(&p).unwrap();
    assert!(
        plan.graph.contains("atempo=2,atempo=2,atempo=1.25"),
        "{}",
        plan.graph
    );
}

#[test]
fn one_x_graph_has_no_retime() {
    let p = project_with_two_clips();
    let plan = compile_export(&p).unwrap();
    assert!(
        !plan.graph.contains("setpts=(PTS-STARTPTS)/"),
        "{}",
        plan.graph
    );
    assert!(!plan.graph.contains("atempo"), "{}", plan.graph);
}

#[test]
fn trailing_gap_segment_fills_the_export() {
    let mut p = project_with_two_clips();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Gap(Gap {
            duration: Seconds::from_integer(5),
        }));
    let plan = compile_export(&p).unwrap();
    assert!(
        plan.graph.contains("color=c=black:s=1920x1080:r=30/1:d=5"),
        "{}",
        plan.graph
    );
    assert_eq!(plan.frames, 600);
    assert_eq!(plan.duration, Seconds::from_integer(20));
}

#[test]
fn rejects_empty() {
    let empty = Project::new();
    assert!(matches!(compile_export(&empty), Err(CompileError::Empty)));
}

#[test]
fn single_track_graph_has_no_overlay_or_amix() {
    let p = project_with_two_clips();
    let g = compile_export(&p).unwrap().graph;
    assert!(!g.contains("overlay"), "{g}");
    assert!(!g.contains("amix"), "{g}");
}

#[test]
fn tracks_only_drops_video_embedded_audio() {
    let mut p = project_with_two_clips();
    p.audio = nle_core::AudioSettings {
        normalize: true,
        ..Default::default()
    };
    let mix = compile_export(&p).unwrap().graph;
    assert!(
        mix.contains("loudnorm"),
        "the mixed programme has material to normalize: {mix}"
    );

    p.audio_source = nle_core::AudioSource::Tracks;
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    assert!(
        !g.contains("[0:a]"),
        "the video clip's embedded audio is not read: {g}"
    );
    assert!(!g.contains("[1:a]"), "{g}");
    assert!(
        g.contains("anullsrc=r=48000:cl=stereo"),
        "the silent track is padded: {g}"
    );
    assert!(
        !g.contains("loudnorm"),
        "audio post has no material to normalize: {g}"
    );
}

#[test]
fn two_video_tracks_composite_with_overlay() {
    let p = project_with_two_video_tracks();
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    assert!(g.contains("overlay=format=auto"), "{g}");
    assert!(g.contains("[vout]"), "{g}");
    // The upper layer's gap is transparent; the base layer's is opaque.
    assert!(g.contains("color=c=black@0.0:s=1920x1080"), "{g}");
    assert!(g.contains("color=c=black:s=1920x1080"), "{g}");
    // The upper layer is padded from 2 s to the 15 s timeline.
    assert!(g.contains("d=13"), "{g}");
    assert_eq!(plan.duration, Seconds::from_integer(15));
    assert_eq!(plan.frames, 450);
}

#[test]
fn separate_audio_track_mixes_with_amix() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
        id: 200,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    assert!(g.contains("amix=inputs=2:normalize=0[aout]"), "{g}");
    // One video layer must flow straight to [vout] — no dangling
    // `null[vcomp]` (which ffmpeg rejected with an unconnected pad).
    assert!(g.contains("[vt0]format=yuv420p[vout]"), "{g}");
    assert!(!g.contains("null[vcomp]"), "{g}");
    assert_eq!(plan.duration, Seconds::from_integer(15));
}

#[test]
fn a_muted_sole_video_track_is_not_silently_unmuted() {
    // The fast path (one video track, no audio) ignored `muted`, so a
    // muted sole video track exported its video anyway.
    let mut p = project_with_two_clips();
    p.timeline.tracks[0].muted = true;
    assert!(matches!(compile_export(&p), Err(CompileError::AllMuted)));
}

#[test]
fn audio_only_refuses_a_fully_muted_timeline() {
    // The monitor's audio master is built through `compile_audio_only`; a
    // muted video track must be silent even though its file has audio.
    let mut p = project_with_two_clips();
    p.timeline.tracks[0].muted = true;
    assert!(matches!(
        compile_audio_only(&p, None),
        Err(CompileError::AllMuted)
    ));
}

#[test]
fn muted_tracks_are_skipped() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
        id: 200,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    p.timeline.tracks[ti].muted = true;
    let g = compile_export(&p).unwrap().graph;
    // The only remaining audio source is the video track's own audio,
    // so there's nothing to mix.
    assert!(!g.contains("amix"), "{g}");
    assert!(g.contains("[aout]"), "{g}");
}

#[test]
fn an_audio_track_exports_over_a_muted_video_timeline() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
        id: 200,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(5),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    p.timeline.tracks[0].muted = true;

    let plan = compile_export(&p).expect("black picture + audio is exportable");
    assert!(plan.graph.contains("[vbase]"), "{}", plan.graph);
    assert!(plan.graph.contains("[aout]"), "{}", plan.graph);
    assert!(
        !plan.graph.contains("[0:v]"),
        "the muted video track must not render: {}",
        plan.graph
    );

    let audio = compile_audio_only(&p, None).expect("the master still has the audio");
    assert!(audio.graph.contains("[aout]"), "{}", audio.graph);
}

#[test]
fn transition_composes_with_xfade_and_acrossfade() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    // [clip1 src 0..2] [1 s dissolve] [clip2 src 1..3] — the two sides
    // hold the trimmed-away source spans (each clip gave up 1 s).
    let clip = |id, in_, out| {
        Segment::Clip(Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(in_),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.video_track_mut().unwrap().segments = vec![
        clip(1, 0, 2),
        Segment::Transition(Transition {
            id: 3,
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
        clip(2, 1, 3),
    ];
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    // Two sides, each retimed to 1 s, crossfaded into one output.
    assert!(g.contains("xfade=transition=fade:"), "{g}");
    assert!(g.contains("acrossfade=d="), "{g}");
    assert_eq!(plan.duration, Seconds::from_integer(5), "clip|trans|clip");
}

#[test]
fn fit_modes_map_layers_to_the_canvas() {
    let mut p = project_with_two_clips();
    let g = compile_export(&p).unwrap().graph;
    assert!(g.contains("scale=1920:1080,setsar=1"), "{g}");
    assert!(!g.contains("force_original_aspect_ratio"), "{g}");

    p.fit = nle_core::Fit::Contain;
    let g = compile_export(&p).unwrap().graph;
    assert!(
        g.contains(
            "scale=1920:1080:force_original_aspect_ratio=decrease,\
             pad=1920:1080:(ow-iw)/2:(oh-ih)/2:color=black"
        ),
        "{g}"
    );

    p.fit = nle_core::Fit::Cover;
    let g = compile_export(&p).unwrap().graph;
    assert!(
        g.contains("scale=1920:1080:force_original_aspect_ratio=increase,crop=1920:1080"),
        "{g}"
    );

    // An upper video layer pads transparent, so a letterboxed overlay does
    // not occlude the tracks below it.
    p.fit = nle_core::Fit::Contain;
    let asset = p.media[0].id;
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![Segment::Clip(Clip {
        id: 90,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let g = compile_export(&p).unwrap().graph;
    assert!(
        g.contains("color=black@0.0"),
        "an overlay's contain pad must be transparent: {g}"
    );
}

#[test]
fn a_tracks_only_transition_does_not_read_camera_audio() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Transition(Transition {
            id: 3,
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
        Segment::Clip(Clip {
            id: 2,
            asset: a,
            asset_in: Seconds::from_integer(1),
            asset_out: Seconds::from_integer(3),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ];
    p.audio_source = nle_core::AudioSource::Tracks;
    let g = compile_export(&p).unwrap().graph;
    assert!(!g.contains("[0:a]"), "no camera audio in the blend: {g}");
    assert!(
        g.contains("acrossfade=d="),
        "the silent sides still blend: {g}"
    );
}

/// A black side on an upper track is a blend to whatever is below when the
/// lower track has picture under the span: fade the upper alpha instead of
/// painting opaque black over it. With a lower gap, keep the black side.
#[test]
fn an_upper_black_transition_reveals_a_lower_segment() {
    let build = |lower_picture: bool, kind: TransitionKind| {
        let mut p = TestProject::new().with_fps("30").with_canvas(320, 180);
        let asset = p.add_media("/media/cam.mp4", probe_report("4", 320, 180, "30/1", true));
        p.timeline.video_track_mut().unwrap().segments = vec![if lower_picture {
            Segment::Clip(Clip::new(
                1,
                asset,
                Seconds::from_integer(0),
                Seconds::from_integer(2),
            ))
        } else {
            Segment::Gap(Gap {
                duration: Seconds::from_integer(2),
            })
        }];
        let ti = p.timeline.add_track(TrackKind::Video);
        p.timeline.tracks[ti].segments = vec![
            Segment::Transition(Transition {
                id: 2,
                dur: Seconds::from_integer(1),
                kind,
                a: TransitionSource::Black,
                b: TransitionSource::Clip {
                    asset,
                    src_in: Seconds::from_integer(0),
                    src_out: Seconds::from_integer(1),
                    effects: Vec::new(),
                    owner: None,
                },
            }),
            Segment::Clip(Clip::new(
                3,
                asset,
                Seconds::from_integer(1),
                Seconds::from_integer(2),
            )),
        ];
        compile_export(&p).unwrap().graph
    };

    let over_picture = build(true, TransitionKind::Dissolve);
    assert!(
        over_picture.contains("fade=t=in:st=0:d=1:alpha=1"),
        "the upper side fades in over the lower picture:\n{over_picture}"
    );
    assert!(
        over_picture.contains("afade=t=in:st=0:d=1"),
        "its audio fades with it:\n{over_picture}"
    );
    assert!(
        !over_picture.contains("xfade"),
        "no xfade to an opaque black source:\n{over_picture}"
    );

    let over_gap = build(false, TransitionKind::Dissolve);
    assert!(
        over_gap.contains("xfade=transition=fade:"),
        "a lower gap keeps the black-side blend:\n{over_gap}"
    );
    assert!(
        over_gap.contains("color=c=black:s=320x180"),
        "the black source is still there over a gap:\n{over_gap}"
    );

    // A black side over lower picture makes both transition kinds an alpha
    // crossfade to the lower composite; `fadeblack` would hide it.
    let fadeblack = build(true, TransitionKind::FadeBlack);
    assert!(
        fadeblack.contains("fade=t=in:st=0:d=1:alpha=1") && !fadeblack.contains("xfade"),
        "a black side over picture reveals the lower segment for both kinds:\n{fadeblack}"
    );
}

#[test]
fn a_dip_compiles_as_two_frame_exact_halves_through_its_color() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    let side = |i: i64| TransitionSource::Clip {
        asset: a,
        src_in: Seconds::new(i, 30),
        src_out: Seconds::new(i + 30, 30),
        effects: Vec::new(),
        owner: None,
    };
    let dip = |dur: Seconds| {
        Segment::Transition(Transition {
            id: 3,
            dur,
            kind: TransitionKind::Dip {
                color: nle_core::timeline::Rgb {
                    r: 0x12,
                    g: 0xab,
                    b: 0xff,
                },
            },
            a: side(0),
            b: side(30),
        })
    };
    // One second at 30 fps = 30 frames: 15 out, 15 in. The incoming half
    // starts on the solid color and reaches the picture on its last frame.
    p.timeline.video_track_mut().unwrap().segments = vec![dip(Seconds::from_integer(1))];
    let plan = compile_export(&p).unwrap();
    let g = &plan.graph;
    assert!(
        !g.contains("xfade"),
        "no xfade for an arbitrary dip color:\n{g}"
    );
    assert!(g.contains("fade=t=out:st=0:d=0.5:color=0x12abff"), "{g}");
    assert!(g.contains("trim=end_frame=15"), "{g}");
    assert!(
        g.contains("fade=t=in:st=0:d=0.466667:color=0x12abff"),
        "{g}"
    );
    assert!(
        g.contains("trim=start_frame=15:end_frame=30") && g.contains("concat=n=2:v=1:a=0"),
        "the two halves join back into one 30-frame clip:\n{g}"
    );
    assert!(
        g.contains("acrossfade=d=1"),
        "audio stays on acrossfade:\n{g}"
    );
    assert_eq!(plan.frames, 30);

    // An odd frame count gives the extra frame to the incoming half.
    p.fps = Some(Seconds::from_integer(25));
    p.timeline.video_track_mut().unwrap().segments = vec![dip(Seconds::from_integer(1))];
    let g = compile_export(&p).unwrap().graph;
    assert!(g.contains("trim=end_frame=12"), "{g}");
    assert!(
        g.contains("trim=start_frame=12:end_frame=25"),
        "13 incoming frames:\n{g}"
    );
    assert!(g.contains("fade=t=in:st=0:d=0.48:color=0x12abff"), "{g}");
}

#[test]
fn a_one_frame_dip_is_the_solid_color_frame() {
    let mut p = project_with_two_clips();
    let a = p.media[0].id;
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Transition(Transition {
        id: 3,
        dur: Seconds::new(1, 30),
        kind: TransitionKind::Dip {
            color: nle_core::timeline::Rgb::WHITE,
        },
        a: TransitionSource::Clip {
            asset: a,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::new(1, 30),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })];
    let g = compile_export(&p).unwrap().graph;
    assert!(g.contains("trim=start_frame=0:end_frame=1"), "{g}");
    assert!(g.contains("fade=t=in:st=0:d=0:color=0xffffff"), "{g}");
    assert!(g.contains("null,format=yuva420p"), "{g}");
    assert!(
        g.contains("nullsink"),
        "the rendered outgoing side is still consumed:\n{g}"
    );
    assert!(!g.contains("fade=t=out"), "no outgoing half:\n{g}");
}

#[test]
fn a_dip_on_an_upper_track_over_picture_stays_opaque() {
    let mut p = TestProject::new().with_fps("30").with_canvas(320, 180);
    let asset = p.add_media("/media/cam.mp4", probe_report("4", 320, 180, "30/1", true));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dip {
                color: nle_core::timeline::Rgb::WHITE,
            },
            a: TransitionSource::Black,
            b: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        Segment::Clip(Clip::new(
            3,
            asset,
            Seconds::from_integer(1),
            Seconds::from_integer(2),
        )),
    ];
    let g = compile_export(&p).unwrap().graph;
    assert!(
        g.contains("color=0xffffff") && !g.contains("alpha=1"),
        "a dip covers the lower picture with its color:\n{g}"
    );
}

#[test]
fn annotations_are_notes_not_rendered_titles() {
    let mut p = project_with_two_clips();
    let plain = compile_export(&p).unwrap().graph;
    let seq = p.active_id();
    p.add_annotation(
        seq,
        nle_core::AnnotationKind::Note {
            text: "not a title".into(),
        },
        nle_core::Anchor::Sequence {
            time: Seconds::from_integer(1),
        },
        nle_core::Provenance {
            actor: nle_core::Actor::Human,
            at: 0,
        },
    )
    .unwrap();
    let graph = compile_export(&p).unwrap().graph;
    assert_eq!(graph, plain);
    assert!(!graph.contains("drawtext"), "{graph}");
}

#[test]
fn nested_sequence_refuses_export_instead_of_painting_black() {
    let mut p = project_with_two_clips();
    let asset = p.media[0].id;
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(3),
    ))];
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Sequence(nle_core::timeline::NestedSequence::new(
            1,
            child,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        ))];
    assert!(matches!(
        compile_export(&p),
        Err(CompileError::NestedSequence(1))
    ));
}
