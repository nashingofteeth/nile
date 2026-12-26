use super::*;
use nle_core::VideoSettings;
use nle_core::media::RawStream;
use nle_core::timeline::{
    Clip as TimelineClip, Ease, Effect, Gap as TimelineGap, Keyframe, OffsetParams, ScaleParams,
    Segment as TimelineSegment, Transition, TransitionKind, TransitionSource,
};

// A fully-muted video timeline previews as black, not an error — the
// monitor keeps working and shows nothing rather than the muted composite.
#[test]
fn a_muted_video_timeline_previews_as_black() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let probe = nle_core::testing::probe_video("10");
    p.add_asset("/media/red.mp4".into(), probe).expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 2)];
    p.timeline.tracks[0].muted = true;
    let windows = composite_windows(&p).unwrap();
    assert!(!windows.is_empty(), "the timeline still previews");
    assert!(
        windows.iter().all(|w| matches!(w.kind, WindowKind::Gap)),
        "every window is black"
    );
}
#[test]
fn a_composite_span_never_cuts_a_transition() {
    let secs = Seconds::from_integer;
    let w = |start: Seconds, end: Seconds, mix: bool| Window {
        start,
        end,
        kind: if mix {
            WindowKind::Mix
        } else {
            WindowKind::Gap
        },
    };

    // A mix run [1,3) with a transition [1.5,2.5) inside it: already
    // contained, so the span is unchanged.
    let windows = vec![
        w(secs(0), secs(1), false),
        w(secs(1), secs(2), true),
        w(secs(2), secs(3), true),
        w(secs(3), secs(4), false),
    ];
    assert_eq!(
        composite_spans(&windows, &[(Seconds::new(3, 2), Seconds::new(5, 2))]),
        vec![(secs(1), secs(3))]
    );

    // A transition straddling the run's edge widens it (the windows are
    // cut at the transition's edges too, since those are cut points).
    let windows = vec![
        w(secs(0), Seconds::new(1, 2), false),
        w(Seconds::new(1, 2), secs(1), false),
        w(secs(1), secs(2), true),
        w(secs(2), Seconds::new(5, 2), false),
        w(Seconds::new(5, 2), secs(3), false),
    ];
    assert_eq!(
        composite_spans(&windows, &[(Seconds::new(1, 2), Seconds::new(5, 2))]),
        vec![(Seconds::new(1, 2), Seconds::new(5, 2))]
    );

    // One transition straddling two runs pulls them into a single span.
    let windows = vec![
        w(secs(0), secs(1), false),
        w(secs(1), secs(2), true),
        w(secs(2), secs(3), false),
        w(secs(3), secs(4), true),
    ];
    assert_eq!(
        composite_spans(&windows, &[(Seconds::new(3, 2), Seconds::new(7, 2))]),
        vec![(secs(1), secs(4))]
    );
}
// The composite picks a transition over the layer below (it is rendered
// material) and routes it through the proxy cache.
#[test]
fn composite_plan_mixes_a_black_side_over_a_lower_clip() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (low, _) = p
        .add_asset("/media/low.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Transition(Transition {
        id: 9,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: low,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })];

    let windows = composite_windows(&p).unwrap();
    assert_eq!(windows.len(), 2, "the transition's cuts split the low clip");
    match &windows[0] {
        Window {
            start,
            end,
            kind: WindowKind::Mix,
        } => {
            assert_eq!(
                (*start, *end),
                (Seconds::from_integer(0), Seconds::from_integer(1))
            );
        }
        other => panic!("expected the black side to composite over the lower clip, got {other:?}"),
    }
    // Without lower picture the same transition is ordinary rendered
    // material (its own proxy).
    let mut empty = p.clone();
    empty.timeline.tracks[0].segments = vec![TimelineSegment::Gap(nle_core::timeline::Gap {
        duration: Seconds::from_integer(4),
    })];
    let empty_windows = composite_windows(&empty).unwrap();
    match &empty_windows[0] {
        Window {
            kind: WindowKind::Segment(TimelineSegment::Transition(_), offset),
            ..
        } => assert_eq!(*offset, Seconds::from_integer(0)),
        other => panic!("expected the transition segment over a gap, got {other:?}"),
    }
    // Below the top track's end, the low clip shows through.
    match &windows[1] {
        Window {
            kind: WindowKind::Segment(TimelineSegment::Clip(c), offset),
            ..
        } => {
            assert_eq!((c.asset, *offset), (low, Seconds::from_integer(1)));
        }
        other => panic!("expected the low clip, got {other:?}"),
    }
}
#[test]
fn a_window_with_another_audible_track_is_a_composite() {
    // `probe_report` is video-only, so an overlap of two *video* layers is
    // still one source's sound. Give the assets audio and the overlap needs
    // the rendered mix.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let mut with_audio = probe_report("10");
    with_audio.streams.push(RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        ..Default::default()
    });
    let (low, _) = p
        .add_asset("/media/low.mp4".into(), with_audio.clone())
        .expect("asset");
    let (high, _) = p
        .add_asset("/media/high.mp4".into(), with_audio)
        .expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
        TimelineSegment::Clip(TimelineClip {
            id: 2,
            asset: high,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
    ];
    assert_eq!(low, 1);
    let mixed: Vec<bool> = composite_windows(&p)
        .unwrap()
        .iter()
        .map(|w| matches!(w.kind, WindowKind::Mix))
        .collect();
    assert_eq!(
        mixed,
        vec![false, true, false],
        "[0,1) one source, [1,3) both layers audible, [3,4) one source"
    );

    // Muting the overlay leaves one audible track: the cheap path again.
    p.timeline.tracks[ti].muted = true;
    assert!(
        composite_windows(&p)
            .unwrap()
            .iter()
            .all(|w| !matches!(w.kind, WindowKind::Mix)),
        "a muted layer is silent and invisible"
    );
}
#[test]
fn an_audio_track_makes_its_span_a_composite() {
    // A separate audio track is inaudible through `edl://` (one source per
    // entry), so its span must be rendered and mixed.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let mut with_audio = probe_report("10");
    with_audio.streams.push(RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        ..Default::default()
    });
    let (_a, _) = p
        .add_asset("/media/red.mp4".into(), with_audio)
        .expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ai = p.timeline.add_track(nle_core::timeline::TrackKind::Audio);
    p.timeline.tracks[ai].segments = vec![
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
        seg_clip(2, 0, 1),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let mixed: Vec<bool> = composite_windows(&p)
        .unwrap()
        .iter()
        .map(|w| matches!(w.kind, WindowKind::Mix))
        .collect();
    assert_eq!(
        mixed,
        vec![false, true, false],
        "[1,2) is where the audio track has material"
    );
}
#[test]
fn composite_plan_proxies_effect_and_speed_clips() {
    // An effect clip…
    let mut p = composite_project();
    if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[1].segments[1] {
        c.effects = vec![Effect::eq(0.1, 1.0, 1.0)];
    }
    let windows = composite_windows(&p).unwrap();
    match &windows[1] {
        Window {
            kind: WindowKind::Segment(seg, _),
            ..
        } => assert!(crate::proxy::needs_proxy(&p, seg), "{seg:?}"),
        other => panic!("expected the top clip window, got {other:?}"),
    }

    // …and a retimed clip (an EDL entry would play it at 1×).
    let mut p = composite_project();
    if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[1].segments[1] {
        c.speed = Seconds::new(1, 2);
    }
    let windows = composite_windows(&p).unwrap();
    match &windows[1] {
        Window {
            kind: WindowKind::Segment(seg, _),
            ..
        } => assert!(crate::proxy::needs_proxy(&p, seg), "{seg:?}"),
        other => panic!("expected the top clip window, got {other:?}"),
    }
}
// A crop or a scale-down is transparent at its edges: with picture below,
// the monitor needs the export's overlay (a rendered composite), not the
// clip's own proxy.
#[test]
fn a_masked_layer_over_picture_is_a_composite() {
    for effect in [
        Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 100.0 - 10.0 - 0.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::scale(50.0, 50.0),
        Effect::offset(10.0, 0.0),
    ] {
        let mut p = composite_project();
        if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[1].segments[1] {
            c.effects = vec![effect];
        }
        let mixed: Vec<bool> = composite_windows(&p)
            .unwrap()
            .iter()
            .map(|w| matches!(w.kind, WindowKind::Mix))
            .collect();
        assert_eq!(
            mixed,
            vec![false, true, false],
            "the masked high clip must reveal the low clip"
        );
    }

    // A keyed geometry effect can mask at a key even with a full-frame base.
    for effect in [
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![Keyframe::new(
                Seconds::new(1, 2),
                Ease::Linear,
                ScaleParams { w: 50.0, h: 50.0 },
            )],
            origin: Seconds::from_integer(0),
        },
        Effect::Offset {
            x: 0.0,
            y: 0.0,
            keys: vec![Keyframe::new(
                Seconds::new(1, 2),
                Ease::Linear,
                OffsetParams { x: 10.0, y: 0.0 },
            )],
            origin: Seconds::from_integer(0),
        },
    ] {
        let mut p = composite_project();
        if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[1].segments[1] {
            c.effects = vec![effect];
        }
        let mixed: Vec<bool> = composite_windows(&p)
            .unwrap()
            .iter()
            .map(|w| matches!(w.kind, WindowKind::Mix))
            .collect();
        assert_eq!(
            mixed,
            vec![false, true, false],
            "a keyed masked high clip must reveal the low clip"
        );
    }

    // A contain fit leaves transparent bars even without an effect.
    let mut p = composite_project();
    p.fit = nle_core::Fit::Contain;
    let mixed: Vec<bool> = composite_windows(&p)
        .unwrap()
        .iter()
        .map(|w| matches!(w.kind, WindowKind::Mix))
        .collect();
    assert_eq!(
        mixed,
        vec![false, true, false],
        "a contain overlay must reveal the low clip"
    );

    // A zoom (above 100%) still covers the canvas: no composite.
    let mut p = composite_project();
    if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[1].segments[1] {
        c.effects = vec![Effect::scale(200.0, 200.0)];
    }
    let mixed: Vec<bool> = composite_windows(&p)
        .unwrap()
        .iter()
        .map(|w| matches!(w.kind, WindowKind::Mix))
        .collect();
    assert_eq!(mixed, vec![false, false, false]);

    // With nothing below (the low track is a gap), the clip's own proxy
    // already shows black margins — no composite render is needed.
    let mut p = composite_project();
    if let TimelineSegment::Clip(c) = &mut p.timeline.tracks[1].segments[1] {
        c.effects = vec![Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 100.0 - 10.0 - 0.0,
            h: 100.0 - 0.0 - 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        }];
    }
    p.timeline.tracks[0].segments = vec![TimelineSegment::Gap(TimelineGap {
        duration: Seconds::from_integer(4),
    })];
    let mixed: Vec<bool> = composite_windows(&p)
        .unwrap()
        .iter()
        .map(|w| matches!(w.kind, WindowKind::Mix))
        .collect();
    assert_eq!(mixed, vec![false, false, false]);
}
// The plan is built before any render so the status row can say "2/5":
// count the windows/spans that need a proxy without running ffmpeg.
#[test]
fn the_proxy_plan_counts_renders_before_starting() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let _ = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![seg_clip(1, 0, 2), seg_clip(2, 0, 2)];
    for seg in &mut p.timeline.video_track_mut().unwrap().segments {
        if let TimelineSegment::Clip(c) = seg {
            c.effects = vec![Effect::scale(2.0, 2.0)];
        }
    }
    let steps = composite_steps(&p).unwrap();
    assert_eq!(
        steps.iter().filter(|s| step_needs_proxy(&p, s)).count(),
        2,
        "one render per effect clip"
    );

    // Without effects the plan still exists but needs no renders.
    let mut q = Project::new();
    q.fps = p.fps;
    q.video = p.video.clone();
    let _ = q
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset");
    q.timeline.video_track_mut().unwrap().segments = vec![seg_clip(1, 0, 2), seg_clip(2, 0, 2)];
    let steps = composite_steps(&q).unwrap();
    assert_eq!(steps.iter().filter(|s| step_needs_proxy(&q, s)).count(), 0);
}
#[test]
fn composite_picks_the_topmost_clip_and_falls_through_gaps() {
    let p = composite_project();
    let segs = composite_segments(&p, Path::new("t.json")).unwrap();
    assert_eq!(
        segs,
        vec![
            // [0,1) top is a gap → the low clip shows, source 0..1.
            Segment::Clip {
                path: "/media/low.mp4".into(),
                start: Seconds::from_integer(0),
                length: Seconds::from_integer(1),
            },
            // [1,2) top clip wins.
            Segment::Clip {
                path: "/media/high.mp4".into(),
                start: Seconds::from_integer(0),
                length: Seconds::from_integer(1),
            },
            // [2,4) top is a gap again → low clip, source 2..4.
            Segment::Clip {
                path: "/media/low.mp4".into(),
                start: Seconds::from_integer(2),
                length: Seconds::from_integer(2),
            },
        ]
    );
}
#[test]
fn composite_top_clip_wins_over_a_lower_clip() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let _ = p
        .add_asset("/media/low.mp4".into(), probe_report("10"))
        .expect("asset");
    let (high, _) = p
        .add_asset("/media/high.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 2)]; // asset 1 (low)
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Clip(TimelineClip {
        id: 2,
        asset: high,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let segs = composite_segments(&p, Path::new("t.json")).unwrap();
    assert_eq!(
        segs,
        vec![Segment::Clip {
            path: "/media/high.mp4".into(),
            start: Seconds::from_integer(0),
            length: Seconds::from_integer(2),
        }]
    );
}
#[test]
fn composite_is_black_only_when_every_track_is_a_gap() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let _ = p
        .add_asset("/media/low.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![TimelineSegment::Gap(TimelineGap {
        duration: Seconds::from_integer(3),
    })];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Gap(TimelineGap {
        duration: Seconds::from_integer(2),
    })];
    // Timeline end is the longer track (3 s); both gaps read black.
    let segs = composite_segments(&p, Path::new("t.json")).unwrap();
    assert_eq!(
        segs,
        vec![Segment::Gap {
            length: Seconds::from_integer(3)
        }]
    );
}

#[test]
fn a_tracks_only_video_track_is_not_an_audible_mix() {
    // Two video layers with embedded audio. `Mix` hears the overlap; `Tracks`
    // drops a video track's embedded sound, so the overlap is not a mix.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let mut with_audio = probe_report("10");
    with_audio.streams.push(RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        ..Default::default()
    });
    let _low = p
        .add_asset("/media/low.mp4".into(), with_audio.clone())
        .expect("asset")
        .0;
    let high = p
        .add_asset("/media/high.mp4".into(), with_audio)
        .expect("asset")
        .0;
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
        TimelineSegment::Clip(TimelineClip {
            id: 2,
            asset: high,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let mixed = |p: &Project| {
        composite_windows(p)
            .unwrap()
            .iter()
            .map(|w| matches!(w.kind, WindowKind::Mix))
            .collect::<Vec<_>>()
    };
    p.audio_source = nle_core::AudioSource::Mix;
    assert_eq!(mixed(&p), vec![false, true, false], "mix hears the overlap");
    p.audio_source = nle_core::AudioSource::Tracks;
    assert_eq!(
        mixed(&p),
        vec![false, false, false],
        "tracks drops a video track's embedded sound"
    );
}

// A transparent text over picture must render as a composite (Mix): the
// cheap single-segment proxy would be black-backed. On the base track, or
// with an opaque background card, the text is its own single proxy segment.
#[test]
fn transparent_text_over_picture_is_a_mix_window() {
    use nle_core::timeline::{TextSegment, TextStyle};
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 640,
        height: 360,
    });
    let probe = nle_core::testing::probe_video("10");
    p.add_asset("/media/red.mp4".into(), probe).expect("asset");
    let text = |id: u32, dur: i64, style: TextStyle| {
        TimelineSegment::Text(TextSegment {
            id,
            duration: secs(dur),
            text: "Title".into(),
            style,
        })
    };
    let gap = |dur: i64| {
        TimelineSegment::Gap(TimelineGap {
            duration: secs(dur),
        })
    };
    // Base track: clip 0..4; upper track: gap 1 s, transparent text 1..2 s.
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![gap(1), text(20, 1, TextStyle::default()), gap(2)];
    let windows = composite_windows(&p).expect("windows");
    let at_one = windows
        .iter()
        .find(|w| w.start == secs(1) && w.end == secs(2))
        .expect("window at 1..2");
    assert!(
        matches!(at_one.kind, WindowKind::Mix),
        "transparent text over picture must composite: {:?}",
        at_one.kind
    );
    let at_three = windows
        .iter()
        .find(|w| w.start == secs(2) && w.end == secs(4))
        .expect("window at 2..4");
    assert!(
        matches!(at_three.kind, WindowKind::Segment(_, _)),
        "the base clip alone stays a single segment: {:?}",
        at_three.kind
    );

    // Opaque background card: a full-frame picture of its own — no Mix.
    p.timeline.tracks[ti].segments = vec![
        gap(1),
        text(
            21,
            1,
            TextStyle {
                background: Some(nle_core::timeline::Rgb { r: 0, g: 0, b: 0 }),
                ..TextStyle::default()
            },
        ),
        gap(2),
    ];
    let windows = composite_windows(&p).expect("windows");
    let at_one = windows
        .iter()
        .find(|w| w.start == secs(1) && w.end == secs(2))
        .expect("window at 1..2");
    assert!(
        matches!(at_one.kind, WindowKind::Segment(_, _)),
        "an opaque title card is its own segment: {:?}",
        at_one.kind
    );

    // Transparent text on the base track: no picture below, single segment.
    p.timeline.tracks[0].segments = vec![gap(1), text(22, 1, TextStyle::default()), gap(2)];
    p.timeline.tracks[ti].segments = vec![gap(4)];
    let windows = composite_windows(&p).expect("windows");
    let at_one = windows
        .iter()
        .find(|w| w.start == secs(1) && w.end == secs(2))
        .expect("window at 1..2");
    assert!(
        matches!(at_one.kind, WindowKind::Segment(_, _)),
        "base-track text is text over black, not a mix: {:?}",
        at_one.kind
    );
}

#[test]
fn a_dip_black_side_over_a_lower_clip_stays_a_segment_proxy() {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (low, _) = p
        .add_asset("/media/low.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Transition(Transition {
        id: 9,
        dur: Seconds::from_integer(1),
        kind: TransitionKind::Dip {
            color: nle_core::timeline::Rgb::WHITE,
        },
        a: TransitionSource::Clip {
            asset: low,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })];

    let windows = composite_windows(&p).unwrap();
    match &windows[0] {
        Window {
            kind: WindowKind::Segment(TimelineSegment::Transition(t), offset),
            ..
        } => {
            assert_eq!(
                t.kind,
                TransitionKind::Dip {
                    color: nle_core::timeline::Rgb::WHITE,
                }
            );
            assert_eq!(*offset, Seconds::from_integer(0));
        }
        other => panic!("an opaque dip must play as its own segment proxy, got {other:?}"),
    }
}

// An adjustment layer is transparent when picking the topmost picture, but an
// adjustment span forces the rendered composite (Mix) so the monitor shows
// the grade; muting the adjustment track removes both effects.
#[test]
fn an_adjustment_span_forces_a_mixed_composite_window() {
    use nle_core::timeline::{AdjustmentSegment, Effect};
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let (_low, _) = p
        .add_asset("/media/low.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![seg_clip(1, 0, 4)];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        TimelineSegment::Gap(TimelineGap { duration: secs(1) }),
        TimelineSegment::Adjustment(AdjustmentSegment {
            id: 2,
            duration: secs(2),
            effects: vec![Effect::eq(0.0, 1.0, 0.0)],
        }),
        TimelineSegment::Gap(TimelineGap { duration: secs(1) }),
    ];
    let windows = composite_windows(&p).expect("windows");
    assert_eq!(windows.len(), 3);
    assert!(
        matches!(windows[1].kind, WindowKind::Mix),
        "the adjustment span is a composite: {:?}",
        windows
            .iter()
            .map(|w| (&w.kind, w.start, w.end))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        composite_spans(&windows, &crate::preview::composite::transition_spans(&p)),
        vec![(secs(1), secs(3))],
        "the mix window becomes one composite span"
    );
    assert!(
        matches!(
            windows[0].kind,
            WindowKind::Segment(TimelineSegment::Clip(_), _)
        ) && matches!(
            windows[2].kind,
            WindowKind::Segment(TimelineSegment::Clip(_), _)
        ),
        "outside the span the lower clip plays raw"
    );

    // The layer remains transparent for picking: an unmuted adjustment over
    // an empty base still composites (graded black); muting it turns the
    // timeline back into gap/raw segments.
    p.timeline.tracks[ti].muted = true;
    let muted = composite_windows(&p).expect("windows");
    assert!(
        muted.iter().all(|w| !matches!(w.kind, WindowKind::Mix)),
        "a muted adjustment contributes nothing: {:?}",
        muted.iter().map(|w| &w.kind).collect::<Vec<_>>()
    );
    p.timeline.tracks[ti].muted = false;
    p.timeline.tracks[0].segments = vec![TimelineSegment::Gap(TimelineGap { duration: secs(4) })];
    let black = composite_windows(&p).expect("windows");
    assert!(
        matches!(black[1].kind, WindowKind::Mix),
        "a base-black adjustment span still renders the grade"
    );
}
