//! Effect chains and keyed-crop passes: geometry, ordering and clamping.

use super::*;
use nle_core::timeline::crop_passes_at;

#[test]
fn a_keyed_crop_refuses_other_effects() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![
        Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![CropKey {
                at: Seconds::from_integer(1),
                x: 10.0,
                y: 0.0,
                w: 90.0,
                h: 100.0,
                ease: Ease::Linear,
            }],
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
        },
    ];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
    assert!(matches!(
        compile_export(&p),
        Err(CompileError::KeyedCropEffects)
    ));
}

#[test]
fn a_keyed_crop_compiles_to_size_passes_with_position_expressions() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let keys = vec![
        CropKey {
            at: Seconds::from_integer(0),
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            ease: Ease::Linear,
        },
        CropKey {
            at: Seconds::from_integer(1),
            x: 20.0,
            y: 0.0,
            w: 70.0,
            h: 50.0,
            ease: Ease::Linear,
        },
    ];
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys,
        origin: Seconds::from_integer(0),
    };
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![effect.clone()];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let passes = crop_passes_at(&effect, Seconds::from_integer(2), Seconds::from_integer(30));
    let graph = compile_export(&p).unwrap().graph;
    assert!(
        graph.contains(&format!("split={}", passes.len())),
        "{graph}"
    );
    assert!(graph.contains("crop="), "{graph}");
    assert!(
        !graph.contains("overlay="),
        "the window is the output, not a canvas layer: {graph}"
    );
    assert!(
        graph.contains(&format!("concat=n={}:v=1:a=0[v0_c]", passes.len()))
            && graph.contains("[v0_c]setpts=N/(30/1*TB)[v0]"),
        "{graph}"
    );
    assert!(
        graph.contains("n*"),
        "the per-frame x/y expressions move on the frame lattice:\n{graph}"
    );
}

/// The keyed pass supersamples the source at 2x and crops there, so a slow
/// move has half-source-pixel steps. Pin the emitted numbers literally: the
/// CV still judges the source window, while the render doubles it and
/// downscales with lanczos.
#[test]
fn the_keyed_window_is_supersampled_at_2x() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(0),
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 50.0,
            ease: Ease::Linear,
        }],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    // 320×180 at 2x: 50% is 320×180; x/y are 64/36 px. The crop expression
    // is constant inside the one pass, so it is a stable literal.
    let graph = compile_export(&p).unwrap().graph;
    assert!(graph.contains("scale=640:360"), "2x source: {graph}");
    assert!(
        graph.contains("crop=320:180:round(64):round(36)"),
        "the keyed window's emitted pixels changed:\n{graph}"
    );
    assert!(
        graph.contains("scale=320:180:flags=lanczos"),
        "the 2x window downscales with lanczos:\n{graph}"
    );
}

#[test]
fn the_linear_move_expression_stays_byte_identical() {
    let fps = Seconds::from_integer(30);
    let span = Seconds::from_integer(1);
    let offset = Seconds::from_integer(0);
    assert_eq!(
        move_expr(0.0, 288.0, span, offset, fps, 300.0, "n", Ease::Linear),
        "round(((30-n)*0+n*288)/30)"
    );
    assert_eq!(
        move_expr(0.0, 288.0, span, offset, fps, 160.0, "n", Ease::Linear),
        "min(round(((30-n)*0+n*288)/30)\\,round(160))"
    );
}

#[test]
fn smoothstep_expands_the_same_authored_frame_lattice() {
    let fps = Seconds::from_integer(30);
    let span = Seconds::from_integer(1);
    let offset = Seconds::from_integer(0);
    // t = n/30, so t*t*(3-2t) expands to n*n*(90-2n)/27000. The authored
    // line (0 → 288 px) still uses the convex form around that fraction.
    assert_eq!(
        move_expr(0.0, 288.0, span, offset, fps, 300.0, "n", Ease::Smoothstep),
        "round(((27000-n*n*(90-2*n))*0+n*n*(90-2*n)*288)/27000)"
    );
    assert_eq!(
        move_expr(0.0, 288.0, span, offset, fps, 160.0, "n", Ease::Smoothstep),
        "min(round(((27000-n*n*(90-2*n))*0+n*n*(90-2*n)*288)/27000)\\,round(160))"
    );
}

#[test]
fn a_size_step_is_densified_per_frame() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    // A 50×100 head window moves toward a 10×40 key: the sparse plan held
    // 50×100 and could overhang; the dense plan shrinks the window on the same
    // frame lattice, so each pass has its own travel.
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(1),
            x: 90.0,
            y: 60.0,
            w: 10.0,
            h: 40.0,
            ease: Ease::Linear,
        }],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let graph = compile_export(&p).unwrap().graph;
    assert!(graph.contains("split=31"), "{graph}");
    assert!(
        graph.contains("crop=320:360"),
        "the first frame is the 50×100 window at 2x:\n{graph}"
    );
    assert!(
        graph.contains("crop=64:144"),
        "the key's 10×40 window takes over on its frame:\n{graph}"
    );
    assert!(
        graph.contains("n*"),
        "the x/y move on the frame lattice:\n{graph}"
    );
}

#[test]
fn keyed_crop_filters_follow_the_shared_pass_planner() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            CropKey {
                at: Seconds::from_integer(1),
                x: 10.0,
                y: 10.0,
                w: 50.0,
                h: 50.0,
                ease: Ease::Linear,
            },
            CropKey {
                at: Seconds::from_integer(3),
                x: 30.0,
                y: 20.0,
                w: 40.0,
                h: 30.0,
                ease: Ease::Smoothstep,
            },
        ],
        origin: Seconds::from_integer(0),
    };
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(4));
    clip.effects = vec![effect.clone()];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    // The graph's pass boundaries, sizes and x/y expressions are derived
    // from the one planner the checks also sample — not a second
    // expectation written down here.
    let passes = crop_passes_at(&effect, Seconds::from_integer(4), Seconds::from_integer(30));
    assert!(passes.len() > 3, "the size changes densify per frame");
    let graph = compile_export(&p).unwrap().graph;
    assert!(
        graph.contains(&format!("split={}", passes.len())),
        "{graph}"
    );
    for pass in &passes {
        let dur = pass.end - pass.start;
        let (pw, ph) = window_size_pixels((320, 180), pass.x0, pass.y0, pass.w, pass.h);
        let (pw, ph) = (pw * 2, ph * 2);
        let px0 = 640.0 * pass.x0 / 100.0;
        let py0 = 360.0 * pass.y0 / 100.0;
        let px1 = 640.0 * pass.x1 / 100.0;
        let py1 = 360.0 * pass.y1 / 100.0;
        let cap_x = (640.0 * (100.0 - pass.w) / 100.0).max(0.0);
        let cap_y = (360.0 * (100.0 - pass.h) / 100.0).max(0.0);
        let offset = (pass.render_start + pass.origin - pass.start).max(Seconds::from_integer(0));
        let fps = Seconds::from_integer(30);
        let xexpr = move_expr(px0, px1, dur, offset, fps, cap_x, "n", pass.ease);
        let yexpr = move_expr(py0, py1, dur, offset, fps, cap_y, "n", pass.ease);
        assert!(
            graph.contains(&format!(
                "trim=start={}:end={}",
                format_seconds(&pass.start),
                format_seconds(&pass.render_end)
            )),
            "pass range {pass:?}:\n{graph}"
        );
        assert!(
            graph.contains(&format!("crop={pw}:{ph}:{xexpr}:{yexpr}")),
            "pass window {pass:?}:\n{graph}"
        );
    }
}

#[test]
fn a_shortened_clip_trims_to_the_render_end_but_keeps_the_authored_slope() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    // Authored keys at 1 and 3, but the clip ends at 2: the second pass
    // interpolates over 1→3 and renders only to 2.
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![
            CropKey {
                at: Seconds::from_integer(1),
                x: 0.0,
                y: 0.0,
                w: 50.0,
                h: 50.0,
                ease: Ease::Linear,
            },
            CropKey {
                at: Seconds::from_integer(3),
                x: 100.0,
                y: 40.0,
                w: 50.0,
                h: 50.0,
                ease: Ease::Linear,
            },
        ],
        origin: Seconds::from_integer(0),
    };
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![effect.clone()];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let passes = crop_passes(&effect, Seconds::from_integer(2));
    assert_eq!(passes.len(), 2, "head ramp + the cut final pass");
    assert_eq!(passes[1].end, Seconds::from_integer(3));
    assert_eq!(passes[1].render_end, Seconds::from_integer(2));

    let graph = compile_export(&p).unwrap().graph;
    assert!(graph.contains("split=2"), "{graph}");
    assert!(
        graph.contains("trim=start=1:end=2"),
        "the final pass renders only to the clip end:\n{graph}"
    );
    assert!(!graph.contains("trim=start=1:end=3"), "{graph}");
    let (pw, ph) = window_size_pixels((320, 180), 0.0, 0.0, 50.0, 50.0);
    let (pw, ph) = (pw * 2, ph * 2);
    let xexpr = move_expr(
        0.0,
        640.0,
        Seconds::from_integer(2),
        Seconds::from_integer(0),
        Seconds::from_integer(30),
        320.0,
        "n",
        Ease::Linear,
    );
    let yexpr = move_expr(
        0.0,
        144.0,
        Seconds::from_integer(2),
        Seconds::from_integer(0),
        Seconds::from_integer(30),
        180.0,
        "n",
        Ease::Linear,
    );
    assert!(
        graph.contains(&format!("crop={pw}:{ph}:{xexpr}:{yexpr}")),
        "the slope spans the authored 1→3 s, not the cut 1→2 s:\n{graph}"
    );
}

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
            Effect::Scale { w: 50.0, h: 100.0 },
        ];
    }
    let g = compile_export(&p).unwrap().graph;
    // Effects chain after the retime, before the normalize scale. The
    // crop masks the outer quarter; the 50%/100% scale then acts on that
    // box (the 960×540 picture), not on the transparent canvas.
    assert!(
        g.contains(
            "format=yuva420p,crop=960:540:480:270,\
                 pad=1920:1080:480:270:color=black@0,\
                 format=yuva420p,crop=960:540:480:270,\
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
        c.effects = vec![Effect::Offset { x: 50.0, y: 0.0 }];
    }
    let g = compile_export(&p).unwrap().graph;
    // Half of the 1280-wide frame: the picture's on-canvas part moves
    // right, leaving transparent canvas on the left.
    assert!(
        g.contains("crop=640:720:0:0,pad=1280:720:640:0:color=black@0"),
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
    let eq = Effect::Eq {
        brightness: 0.2,
        contrast: 1.0,
        saturation: 1.0,
    };
    if let Segment::Clip(c) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        c.effects = vec![eq];
    }
    let mut h = nle_core::edit::History::default();
    let batch = nle_core::edit::add_transition(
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
fn a_keyed_crop_honours_the_sequence_fit() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            CropKey {
                at: Seconds::from_integer(0),
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
                ease: Ease::Linear,
            },
            CropKey {
                at: Seconds::from_integer(1),
                x: 20.0,
                y: 0.0,
                w: 70.0,
                h: 50.0,
                ease: Ease::Linear,
            },
        ],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    p.fit = nle_core::Fit::Stretch;
    let stretch = compile_export(&p).unwrap().graph;
    assert!(
        stretch.contains("scale=320:180:flags=lanczos,setsar=1,format=yuv420p"),
        "stretch scales the cropped window: {stretch}"
    );
    assert!(
        !stretch.contains("force_original_aspect_ratio"),
        "{stretch}"
    );

    p.fit = nle_core::Fit::Contain;
    let contain = compile_export(&p).unwrap().graph;
    assert!(
        contain.contains("force_original_aspect_ratio=decrease")
            && contain.contains("pad=320:180")
            && contain.contains("color=black"),
        "contain letterboxes the keyed canvas: {contain}"
    );

    p.fit = nle_core::Fit::Cover;
    let cover = compile_export(&p).unwrap().graph;
    assert!(
        cover.contains("force_original_aspect_ratio=increase,crop=320:180"),
        "cover centre-crops the keyed canvas: {cover}"
    );
}

/// A keyed crop's contain pad follows the layer, not the alpha flag: the base
/// video layer must stay opaque black while an upper layer pads transparent.
#[test]
fn a_keyed_crop_pads_by_layer_in_the_multi_track_graph() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    // A 4:3 source on a 16:9 canvas, so contain really pads.
    let (asset, _) = p
        .add_asset(
            "/media/4x3.mp4".into(),
            probe_report("4", 240, 180, "30/1", false),
        )
        .expect("asset");
    let origin = Seconds::from_integer(0);
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        effects: vec![Effect::Crop {
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 50.0,
            keys: vec![CropKey {
                at: origin,
                x: 10.0,
                y: 10.0,
                w: 50.0,
                h: 50.0,
                ease: Ease::Linear,
            }],
            origin,
        }],
        ..Clip::new(1, asset, origin, Seconds::from_integer(2))
    })];
    let upper = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[upper].segments = vec![Segment::Clip(Clip::new(
        2,
        asset,
        origin,
        Seconds::from_integer(2),
    ))];
    p.fit = nle_core::Fit::Contain;

    let graph = compile_export(&p).unwrap().graph;
    assert!(
        graph.contains("color=black,setsar=1,format=yuva420p"),
        "the base keyed layer pads opaque black: {graph}"
    );
    assert!(
        graph.contains("color=black@0.0"),
        "the upper ordinary layer pads transparent: {graph}"
    );
}

#[test]
fn the_smoothstep_overflow_fallback_keeps_the_cut_offset() {
    // Extreme fps makes `denominator^3` overflow, taking `time_move`; the
    // offset must still be part of the expression or a cut restarts the ramp.
    let span = Seconds::from_integer(1);
    let fps = Seconds::from_integer(10_000_000_000_000);
    let plain = move_expr(
        0.0,
        100.0,
        span,
        Seconds::from_integer(0),
        fps,
        200.0,
        "n",
        Ease::Smoothstep,
    );
    let cut = move_expr(
        0.0,
        100.0,
        span,
        Seconds::new(1, 2),
        fps,
        200.0,
        "n",
        Ease::Smoothstep,
    );
    assert_ne!(plain, cut, "the fallback dropped the cut offset: {plain}");
}

/// The keyed size-change plan is independent of fit and source aspect: a
/// 2 s, 30 fps size-changing window is one pass per frame (never more), each
/// pass crops at 2x the authored window, and the fit only decides how the
/// cropped window meets the canvas.
#[test]
fn a_keyed_size_change_matrix_keeps_one_pass_plan_per_fit_and_aspect() {
    use nle_core::Fit;

    for (sw, sh) in [(320, 180), (240, 180), (180, 320)] {
        for fit in [Fit::Stretch, Fit::Contain, Fit::Cover] {
            let mut p = Project::new();
            p.fps = Some(Seconds::from_integer(30));
            p.video = Some(VideoSettings {
                width: 320,
                height: 180,
            });
            let (asset, _) = p
                .add_asset(
                    "/media/cam.mp4".into(),
                    probe_report("4", sw, sh, "30/1", false),
                )
                .expect("asset");
            let effect = Effect::Crop {
                x: 0.0,
                y: 0.0,
                w: 50.0,
                h: 100.0,
                keys: vec![CropKey {
                    at: Seconds::from_integer(1),
                    x: 50.0,
                    y: 0.0,
                    w: 20.0,
                    h: 40.0,
                    ease: Ease::Linear,
                }],
                origin: Seconds::from_integer(0),
            };
            let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
            clip.effects = vec![effect.clone()];
            p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
            p.fit = fit;

            let passes =
                crop_passes_at(&effect, Seconds::from_integer(2), Seconds::from_integer(30));
            assert!(
                passes.len() <= 2 * 30 + 1,
                "{sw}x{sh} {fit:?}: a 2 s, 30 fps window densifies per frame, got {}",
                passes.len()
            );
            let graph = compile_export(&p).unwrap().graph;
            assert!(
                graph.contains(&format!("split={}", passes.len())),
                "{sw}x{sh} {fit:?}: {graph}"
            );
            assert!(
                graph.contains(&format!("concat=n={}:v=1:a=0[v0_c]", passes.len()))
                    && graph.contains("[v0_c]setpts=N/(30/1*TB)[v0]"),
                "{sw}x{sh} {fit:?}: {graph}"
            );
            // The first pass is the authored 50x100 head at 2x: half the
            // source width, the full source height, doubled.
            assert!(
                graph.contains(&format!("crop={}:{}:", sw, sh * 2)),
                "{sw}x{sh} {fit:?}: {graph}"
            );
            match fit {
                Fit::Stretch => assert!(
                    graph.contains("scale=320:180:flags=lanczos,setsar=1,format=yuv420p"),
                    "{sw}x{sh} stretch: {graph}"
                ),
                Fit::Contain => assert!(
                    graph.contains("force_original_aspect_ratio=decrease")
                        && graph.contains("pad=320:180"),
                    "{sw}x{sh} contain: {graph}"
                ),
                Fit::Cover => assert!(
                    graph.contains("force_original_aspect_ratio=increase,crop=320:180"),
                    "{sw}x{sh} cover: {graph}"
                ),
            }
        }
    }
}

/// A speed-changed clip keeps the same per-frame keyed plan over its
/// shortened timeline span; a following cut adds its own segment.
#[test]
fn a_speed_changed_keyed_window_keeps_the_dense_plan_across_a_cut() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 100.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(1),
            x: 50.0,
            y: 0.0,
            w: 20.0,
            h: 40.0,
            ease: Ease::Linear,
        }],
        origin: Seconds::from_integer(0),
    };
    let mut fast = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    fast.speed = Seconds::from_integer(2);
    fast.effects = vec![effect.clone()];
    let tail = Clip::new(2, asset, Seconds::from_integer(0), Seconds::from_integer(1));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(fast), Segment::Clip(tail)];

    let passes = crop_passes_at(&effect, Seconds::from_integer(1), Seconds::from_integer(30));
    assert_eq!(passes.len(), 30, "1 s at 30 fps is one pass per frame");
    let graph = compile_export(&p).unwrap().graph;
    assert!(
        graph.contains(&format!("split={}", passes.len())),
        "{graph}"
    );
    assert!(
        graph.contains(&format!("concat=n={}:v=1:a=0[v0_c]", passes.len()))
            && graph.contains("[v0_c]setpts=N/(30/1*TB)[v0]"),
        "{graph}"
    );
}

/// Preview quality renders the keyed pass at 1x the source (proxies, the
/// stream and stills); the deliverable keeps the 2x supersample.
#[test]
fn a_preview_keyed_window_is_not_supersampled() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", false),
        )
        .expect("asset");
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(0),
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 50.0,
            ease: Ease::Linear,
        }],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    // 320×180 at 1x: 50% is 160×90; x/y are 32/18 px.
    let graph = compile_export_with_quality(&p, None, true).unwrap().graph;
    assert!(graph.contains("scale=320:180"), "1x source: {graph}");
    assert!(
        graph.contains("crop=160:90:round(32):round(18)"),
        "the preview keyed window is half the export's pixels:\n{graph}"
    );
    assert!(
        graph.contains("scale=320:180:flags=lanczos"),
        "the window still lands on the output canvas:\n{graph}"
    );
}

/// The monitor's audio master must not render the keyed-crop video chain:
/// black video sources plus the same audio mix.
#[test]
fn audio_only_skips_the_keyed_video_chain() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", true),
        )
        .expect("asset");
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(0),
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 50.0,
            ease: Ease::Linear,
        }],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let full = compile_export(&p).unwrap().graph;
    let audio = compile_audio_only(&p, None).unwrap().graph;
    assert!(full.contains("crop="), "the export still crops: {full}");
    assert!(
        !audio.contains("crop="),
        "the audio master does not render the keyed crop:\n{audio}"
    );
    assert!(audio.contains("[aout]"), "{audio}");
    assert!(
        audio.contains("atrim=start=0"),
        "the mix still reads the clip's audio:\n{audio}"
    );
}
