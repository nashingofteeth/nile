//! Effect chains and the general keyed-effect stack: geometry, ordering,
//! static byte-identity, keyed passes and the sequence fit.

use super::*;
use nle_core::testing::TestProject;
use nle_core::timeline::{CropKey, Ease, EqKey, EqParams, ScaleKey, ScaleParams};

#[test]
fn effects_run_before_the_geometry_normalize() {
    let mut p = project_with_two_clips();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![
            // 25% off each edge of 1920×1080: mask, not zoom.
            Effect::Crop {
                x: 25.0,
                y: 25.0,
                w: 100.0 - 25.0 - 25.0,
                h: 100.0 - 25.0 - 25.0,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            },
            // Half width, full height.
            Effect::scale(50.0, 100.0),
        ];
    }
    let g = compile_export(&p).unwrap().graph;
    // Effects chain after the retime, before the normalize scale. The
    // crop masks the outer quarter; the 50%/100% scale then acts on that
    // box (the 960×540 picture), not on the transparent canvas.
    assert!(
        g.contains(
            "format=yuva420p,crop=960:540:480:270:exact=1,\
                 pad=1920:1080:480:270:color=black@0,\
                 format=yuva420p,crop=960:540:480:270:exact=1,\
                 scale=480:540,pad=1920:1080:720:270:color=black@0,\
                 scale=1920:1080"
        ),
        "{g}"
    );
}

// An offset measures the distances to the edges of the frame the chain
// runs on — the asset's own picture, since effects go before the
// normalize. Resolving it against the output size instead produced a
// crop of the output's dimensions against a smaller stream (export
// refused at best, misframed at worst when the asset happens to be
// larger than the sequence).

#[test]
fn an_offset_resolves_against_the_assets_frame() {
    let mut p = project_with_two_clips(); // output 1920×1080; clip 2 is 1280×720
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[2] {
        c.effects = vec![Effect::offset(50.0, 0.0)];
    }
    let g = compile_export(&p).unwrap().graph;
    // Half of the 1280-wide frame: the picture's on-canvas part moves
    // right, leaving transparent canvas on the left.
    assert!(
        g.contains("crop=640:720:0:0:exact=1,pad=1280:720:640:0:color=black@0"),
        "{g}"
    );
    // The output's 960×1080 half-geometry must not leak into the chain.
    assert!(!g.contains("crop=960:1080"), "{g}");
}

// A transition renders its neighbours' material, so their effects apply to
// its sides too — the monitor proxy and the export use the same chain.

#[test]
fn a_transition_side_applies_the_neighbours_effects() {
    let mut p = project_with_two_clips(); // C1 0..10 · gap · C2
    let eq = Effect::eq(0.2, 1.0, 1.0);
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![eq];
    }
    let mut h = nle_core::edit::History::default();
    let batch = nle_core::edit::add_transition_on(
        &p,
        0,
        10.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let g = compile_export(&p).unwrap().graph;
    assert_eq!(
        g.matches("eq=brightness=0.2:contrast=1:saturation=1")
            .count(),
        2,
        "once on the clip, once on the transition side:\n{g}"
    );
}

/// The keyed pass crops its window and the sequence fit maps that window
/// directly onto the output. `Stretch` stays the plain `scale`.

#[test]
fn a_keyed_crop_composes_with_keyed_eq_and_scale() {
    let mut p = TestProject::new().with_canvas(320, 180);
    let asset = p.add_media("/media/cam.mp4", probe_report("2", 320, 180, "30/1", false));
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::new(3, 2));
    clip.effects = vec![
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![CropKey::of(
                Seconds::from_integer(1),
                10.0,
                10.0,
                50.0,
                50.0,
                Ease::Linear,
            )],
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![EqKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                EqParams {
                    brightness: 0.5,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            )],
            origin: Seconds::from_integer(0),
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        },
        Effect::Scale {
            w: 100.0,
            h: 100.0,
            keys: vec![ScaleKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                ScaleParams { w: 50.0, h: 50.0 },
            )],
            origin: Seconds::from_integer(0),
        },
    ];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let plan = compile_export(&p).expect("keyed stack compiles");
    let graph = &plan.graph;
    assert_eq!(plan.frames, 45, "1.5 s @ 30 fps");
    assert!(graph.contains("split=45"), "{graph}");
    assert_eq!(
        graph.matches("select=eq(n\\,").count(),
        45,
        "one frame pass per timeline frame"
    );
    // Deliverable passes supersample the source canvas at 2x (640x360).
    assert!(graph.contains("scale=640:360"), "{graph}");
    // The keyed crop's 50% window lands on the 2x canvas (320x180 pixels),
    // and the keyed eq/scale resolve in the same pass after their key time.
    assert!(
        graph.contains(
            "format=yuva420p,crop=320:180:64:36:exact=1,pad=640:360:64:36:color=black@0,\
             eq=brightness=0.5:contrast=1:saturation=1,format=yuva420p,\
             crop=320:180:64:36:exact=1,scale=160:90:threads=1,pad=640:360:144:81:color=black@0,\
             scale=320:180:flags=lanczos:threads=1"
        ),
        "{graph}"
    );

    // Preview quality renders at 1x (base canvas 320x180, no 640x360 base).
    let preview = compile_export_with_quality(&p, None, true).unwrap();
    assert!(
        preview.graph.contains("crop=160:90:32:18:exact=1")
            && !preview.graph.contains("scale=640:360"),
        "{}",
        preview.graph
    );
}

#[test]
fn a_keyed_stack_honours_the_sequence_fit() {
    let mut p = TestProject::new().with_canvas(320, 180);
    let asset = p.add_media("/media/cam.mp4", probe_report("2", 320, 180, "30/1", false));
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1));
    clip.effects = vec![Effect::Eq {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
        keys: vec![EqKey::new(
            Seconds::new(1, 2),
            Ease::Linear,
            EqParams {
                brightness: 0.25,
                contrast: 1.0,
                saturation: 1.0,
                temperature: 6500.0,
                tint: 0.0,
                highlights: 0.0,
                shadows: 0.0,
            },
        )],
        origin: Seconds::from_integer(0),
        temperature: 6500.0,
        tint: 0.0,
        highlights: 0.0,
        shadows: 0.0,
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
    p.fit = nle_core::Fit::Contain;
    let graph = compile_export(&p).unwrap().graph;
    assert!(
        graph.contains(
            "scale=320:180:flags=lanczos:force_original_aspect_ratio=decrease:threads=1,\
             pad=320:180:(ow-iw)/2:(oh-ih)/2:color=black"
        ),
        "each pass applies the sequence fit: {graph}"
    );
    assert!(
        graph.contains("eq=brightness=0.25:contrast=1:saturation=1"),
        "{graph}"
    );
    assert!(
        graph.contains("setpts=N/(30/1*TB)[v0]"),
        "passes are renumbered onto the project lattice: {graph}"
    );
}

#[test]
fn a_multitrack_keyed_effect_preserves_source_aspect_under_contain() {
    let build = |with_audio: bool| {
        let mut p = TestProject::new().with_canvas(640, 360);
        let asset = p.add_media("/media/cam.mp4", probe_report("2", 320, 240, "30/1", false));
        let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1));
        clip.effects = vec![Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            keys: vec![EqKey::new(
                Seconds::new(1, 2),
                Ease::Linear,
                EqParams {
                    brightness: 0.25,
                    contrast: 1.0,
                    saturation: 1.0,
                    temperature: 6500.0,
                    tint: 0.0,
                    highlights: 0.0,
                    shadows: 0.0,
                },
            )],
            origin: Seconds::from_integer(0),
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        }];
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
        p.fit = nle_core::Fit::Contain;
        if with_audio {
            let ti = p.timeline.add_track(TrackKind::Audio);
            p.timeline.tracks[ti].segments = vec![Segment::Gap(Gap {
                duration: Seconds::from_integer(1),
            })];
        }
        compile_export(&p).unwrap().graph
    };
    let single = build(false);
    let multi = build(true);
    for (label, graph) in [("single", &single), ("multi", &multi)] {
        // A 4:3 source renders on its own 320x240 canvas (2x = 640x480), then
        // contain letterboxes it into the 16:9 output.
        assert!(
            graph.contains("scale=640:480"),
            "{label}: source canvas supersampled: {graph}"
        );
        assert!(
            graph.contains(
                "scale=640:360:flags=lanczos:force_original_aspect_ratio=decrease:threads=1,\
                 pad=640:360:(ow-iw)/2:(oh-ih)/2:color=black"
            ),
            "{label}: contain letterboxes the source aspect: {graph}"
        );
    }
}

#[test]
fn odd_crop_window_uses_exact_size_to_match_the_geometry_tracker() {
    let mut p = TestProject::new().with_canvas(321, 241);
    let asset = p.add_media("/media/odd.mp4", probe_report("2", 321, 241, "30/1", false));
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.3,
        h: 50.0,
        keys: vec![CropKey::of(
            Seconds::new(1, 2),
            0.0,
            0.0,
            50.3,
            50.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1));
    clip.effects = vec![effect.clone()];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let geometry = Effect::geometry(std::slice::from_ref(&effect), (321, 241)).visible();
    assert_eq!((geometry.2, geometry.3), (161, 121));
    let preview = compile_export_with_quality(&p, None, true).unwrap().graph;
    assert!(
        preview.contains(&format!(
            "format=yuva420p,crop={}:{}:0:0:exact=1",
            geometry.2, geometry.3
        )),
        "the keyed preview renders the tracked odd window exactly: {preview}"
    );
    // The static chain renders the same exact odd window as the tracker.
    let static_chain = Effect::chain(std::slice::from_ref(&effect), (321, 241));
    assert!(
        static_chain.contains("crop=161:121:0:0:exact=1,"),
        "{static_chain}"
    );
}

#[test]
fn a_matte_forces_the_multitrack_graph_over_a_black_base() {
    let mut p = project_with_two_clips();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::matte(25.0, 25.0, 50.0, 50.0, 10.0)];
    }
    let graph = compile_export(&p).unwrap().graph;
    assert!(graph.contains("format=yuva420p,geq="), "{graph}");
    assert!(graph.contains("color=c=black:s=1920x1080"), "{graph}");
    assert!(graph.contains("overlay=format=auto"), "{graph}");
    assert!(
        graph.contains("vbase"),
        "the black base sits beneath the matte: {graph}"
    );
}

#[test]
fn a_transition_side_applies_a_matte_chain() {
    let mut p = project_with_two_clips(); // C1 0..10 · gap · C2
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::matte(25.0, 25.0, 50.0, 50.0, 0.0)];
    }
    let mut h = nle_core::edit::History::default();
    let batch = nle_core::edit::add_transition_on(
        &p,
        0,
        10.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let g = compile_export(&p).unwrap().graph;
    assert_eq!(
        g.matches("geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a=")
            .count(),
        2,
        "once on the clip, once on the transition side:\n{g}"
    );
}

#[test]
fn an_image_matte_compiles_a_tagged_subgraph_over_a_black_base() {
    let mut p = project_with_two_clips();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::image_matte("/masks/mask.png".into())];
    }
    let g = compile_export(&p).unwrap().graph;
    assert!(
        g.contains("movie=filename='/masks/mask.png'[v0_0_im0_raw]"),
        "{g}"
    );
    assert!(
        g.contains("[v0_0_im0_pre]split=2[v0_0_im0_base][v0_0_im0_alpha_src]"),
        "{g}"
    );
    assert!(
        g.contains("[v0_0_im0_alpha][v0_0_im0_mask]blend=all_mode=multiply[v0_0_im0_combined]"),
        "{g}"
    );
    assert!(
        g.contains("[v0_0_im0_base][v0_0_im0_combined]alphamerge"),
        "{g}"
    );
    assert!(
        g.contains("format=yuva420p[vbase]"),
        "the black base sits beneath the mask: {g}"
    );
}

#[test]
fn image_matte_tags_are_unique_across_clips_and_transition_sides() {
    let mut p = project_with_two_clips();
    for idx in [0, 2] {
        if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[idx] {
            c.effects = vec![Effect::image_matte("/masks/m.png".into())];
        }
    }
    let g = compile_export(&p).unwrap().graph;
    assert!(g.contains("[v0_0_im0_pre]"), "{g}");
    assert!(g.contains("[v0_2_im0_pre]"), "{g}");
    assert_eq!(g.matches("movie=filename='/masks/m.png'").count(), 2, "{g}");

    let mut q = project_with_two_clips();
    if let Segment::Clip(c) = &mut q.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::image_matte("/masks/m.png".into())];
    }
    let mut h = nle_core::edit::History::default();
    let batch = nle_core::edit::add_transition_on(
        &q,
        0,
        10.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    let g = compile_export(&q).unwrap().graph;
    assert!(g.contains("[v0_0_im0_pre]"), "{g}");
    assert!(g.contains("[t0_1_va_im0_pre]"), "{g}");
    assert_eq!(g.matches("movie=filename='/masks/m.png'").count(), 2, "{g}");
}

#[test]
fn an_image_matte_alpha_and_invert_compiles_to_tagged_subgraph() {
    let mut p = project_with_two_clips();
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::image_matte_with(
            "/masks/mask.png".into(),
            nle_core::timeline::ImageMatteChannel::Alpha,
            true,
        )];
    }
    let g = compile_export(&p).unwrap().graph;
    assert!(
        g.contains("movie=filename='/masks/mask.png'[v0_0_im0_raw]"),
        "{g}"
    );
    assert!(
        g.contains("[v0_0_im0_raw]format=rgba,alphaextract,scale="),
        "alpha channel extracts alpha after rgba conversion: {g}"
    );
    assert!(
        g.contains(",negate,setpts=PTS-STARTPTS[v0_0_im0_mask]"),
        "invert appends negate on the mask chain: {g}"
    );

    let mut q = project_with_two_clips();
    if let Segment::Clip(c) = &mut q.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![Effect::image_matte_with(
            "/masks/mask.png".into(),
            nle_core::timeline::ImageMatteChannel::Alpha,
            true,
        )];
    }
    let mut h = nle_core::edit::History::default();
    let batch = nle_core::edit::add_transition_on(
        &q,
        0,
        10.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    h.apply(&mut q, batch, 0).unwrap();
    let g = compile_export(&q).unwrap().graph;
    assert!(
        g.contains("[t0_1_va_im0_raw]format=rgba,alphaextract,scale="),
        "transition side carries alpha channel: {g}"
    );
    assert!(
        g.contains(",negate,setpts=PTS-STARTPTS[t0_1_va_im0_mask]"),
        "transition side carries invert: {g}"
    );
}

#[test]
fn keyed_stack_refuses_an_unbounded_frame_pass_count() {
    // The accepted fps ceiling is i64::MAX/MAX_TIMELINE_SECONDS; a one-second
    // keyed clip or adjustment at that rate asks for ~1e14 frame passes. The
    // compiler must refuse with a typed limit before building split labels.
    let fps = Seconds::new(i64::MAX, nle_core::timeline::MAX_TIMELINE_SECONDS);
    let crop = || Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::new(1, 2),
            50.0,
            0.0,
            50.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };

    let mut clip_project = TestProject::new().with_canvas(320, 180);
    clip_project.project_mut().fps = Some(fps);
    let asset = clip_project.add_media(
        "/media/cam.mp4",
        probe_report("10", 320, 180, "30/1", false),
    );
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1));
    clip.effects = vec![crop()];
    clip_project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
    let Err(err) = compile_export(&clip_project) else {
        panic!("clip pass count must be refused");
    };
    match err {
        CompileError::KeyedPassLimit { limit } => {
            assert_eq!(limit, super::super::stack::MAX_KEYED_PASSES)
        }
        other => panic!("expected KeyedPassLimit, got {other:?}"),
    }

    let mut adjustment_project = TestProject::new().with_canvas(320, 180);
    adjustment_project.project_mut().fps = Some(fps);
    let asset = adjustment_project.add_media(
        "/media/cam.mp4",
        probe_report("10", 320, 180, "30/1", false),
    );
    let clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1));
    adjustment_project
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(clip)];
    let ti = adjustment_project.timeline.add_track(TrackKind::Video);
    adjustment_project.timeline.tracks[ti].segments =
        vec![Segment::Adjustment(AdjustmentSegment {
            id: 60,
            duration: Seconds::from_integer(1),
            effects: vec![crop()],
        })];
    let Err(err) = compile_export(&adjustment_project) else {
        panic!("adjustment pass count must be refused");
    };
    assert!(
        matches!(err, CompileError::KeyedPassLimit { .. }),
        "expected KeyedPassLimit, got {err:?}"
    );
}
