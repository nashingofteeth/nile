use super::*;

#[test]
fn crop_origin_advances_and_scales_with_the_clip() {
    let mut c = Clip::new(1, 1, Seconds::from_integer(0), Seconds::from_integer(2));
    c.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![
            CropKey {
                at: Seconds::new(1, 2),
                x: 0.0,
                y: 0.0,
                w: 50.0,
                h: 50.0,
            },
            CropKey {
                at: Seconds::new(3, 2),
                x: 50.0,
                y: 0.0,
                w: 50.0,
                h: 50.0,
            },
        ],
        origin: Seconds::from_integer(0),
    }];
    c.rebase_crop_keys(Seconds::from_integer(1));
    let Effect::Crop { keys, origin, .. } = &c.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::from_integer(1),
        "the head moves, not the keys"
    );
    assert_eq!(keys[0].at, Seconds::new(1, 2), "the authored key stays");
    assert_eq!(keys[1].at, Seconds::new(3, 2));

    c.scale_crop_keys(Seconds::new(1, 2));
    let Effect::Crop { keys, origin, .. } = &c.effects[0] else {
        panic!("crop");
    };
    assert_eq!(
        *origin,
        Seconds::new(1, 2),
        "the origin retimes with the keys"
    );
    assert_eq!(keys[0].at, Seconds::new(1, 4));
    assert_eq!(keys[1].at, Seconds::new(3, 4));
}

fn crop_key(at: i64, x: f64, y: f64, w: f64, h: f64) -> CropKey {
    CropKey {
        at: Seconds::from_integer(at),
        x,
        y,
        w,
        h,
    }
}

fn crop_effect(base: (f64, f64, f64, f64), keys: Vec<CropKey>) -> Effect {
    Effect::Crop {
        x: base.0,
        y: base.1,
        w: base.2,
        h: base.3,
        keys,
        origin: Seconds::from_integer(0),
    }
}

fn crop_pass(
    (start, end): (i64, i64),
    (x0, y0, x1, y1): (f64, f64, f64, f64),
    (w, h): (f64, f64),
) -> CropPass {
    crop_pass_rendered((start, end, end), (x0, y0, x1, y1), (w, h))
}

fn crop_pass_rendered(
    (start, end, render_end): (i64, i64, i64),
    (x0, y0, x1, y1): (f64, f64, f64, f64),
    (w, h): (f64, f64),
) -> CropPass {
    CropPass {
        start: Seconds::from_integer(start),
        end: Seconds::from_integer(end),
        render_start: Seconds::from_integer(start),
        render_end: Seconds::from_integer(render_end),
        origin: Seconds::from_integer(0),
        x0,
        y0,
        x1,
        y1,
        w,
        h,
    }
}

#[test]
fn crop_passes_cover_static_head_key_tail_and_exact_end_cases() {
    let cases = [
        (
            "no keys is one static pass",
            crop_effect((10.0, 20.0, 50.0, 60.0), Vec::new()),
            2,
            vec![crop_pass((0, 2), (10.0, 20.0, 10.0, 20.0), (50.0, 60.0))],
        ),
        (
            "a single key draws the head ramp, then holds",
            crop_effect(
                (0.0, 0.0, 100.0, 100.0),
                vec![crop_key(1, 10.0, 20.0, 50.0, 40.0)],
            ),
            2,
            vec![
                crop_pass((0, 1), (0.0, 0.0, 10.0, 20.0), (100.0, 100.0)),
                crop_pass((1, 2), (10.0, 20.0, 10.0, 20.0), (50.0, 40.0)),
            ],
        ),
        (
            "two keys after a head ramp",
            crop_effect(
                (0.0, 0.0, 100.0, 100.0),
                vec![
                    crop_key(1, 10.0, 10.0, 50.0, 50.0),
                    crop_key(3, 30.0, 20.0, 40.0, 30.0),
                ],
            ),
            5,
            vec![
                crop_pass((0, 1), (0.0, 0.0, 10.0, 10.0), (100.0, 100.0)),
                crop_pass((1, 3), (10.0, 10.0, 30.0, 20.0), (50.0, 50.0)),
                crop_pass((3, 5), (30.0, 20.0, 30.0, 20.0), (40.0, 30.0)),
            ],
        ),
        (
            "the last window holds to the clip end",
            crop_effect(
                (0.0, 0.0, 100.0, 100.0),
                vec![crop_key(1, 10.0, 20.0, 50.0, 40.0)],
            ),
            4,
            vec![
                crop_pass((0, 1), (0.0, 0.0, 10.0, 20.0), (100.0, 100.0)),
                crop_pass((1, 4), (10.0, 20.0, 10.0, 20.0), (50.0, 40.0)),
            ],
        ),
        (
            "a key at the exact duration only ends the head ramp",
            crop_effect(
                (0.0, 0.0, 100.0, 100.0),
                vec![crop_key(2, 25.0, 25.0, 50.0, 50.0)],
            ),
            2,
            vec![crop_pass((0, 2), (0.0, 0.0, 25.0, 25.0), (100.0, 100.0))],
        ),
        (
            "a lone past-end key ramps and stops at the clip end",
            crop_effect(
                (0.0, 0.0, 100.0, 100.0),
                vec![crop_key(3, 25.0, 25.0, 50.0, 50.0)],
            ),
            2,
            vec![crop_pass_rendered(
                (0, 3, 2),
                (0.0, 0.0, 25.0, 25.0),
                (100.0, 100.0),
            )],
        ),
        (
            "a past-end key endpoints the final pass",
            crop_effect(
                (0.0, 25.0, 20.0, 20.0),
                vec![
                    crop_key(1, 0.0, 25.0, 20.0, 20.0),
                    crop_key(20, 70.0, 25.0, 20.0, 20.0),
                ],
            ),
            10,
            vec![
                crop_pass((0, 1), (0.0, 25.0, 0.0, 25.0), (20.0, 20.0)),
                crop_pass_rendered((1, 20, 10), (0.0, 25.0, 70.0, 25.0), (20.0, 20.0)),
            ],
        ),
    ];
    for (name, effect, duration, expected) in cases {
        assert_eq!(
            crop_passes(&effect, Seconds::from_integer(duration)),
            expected,
            "{name}"
        );
    }
}

#[test]
fn crop_pass_windows_clamp_at_their_ends() {
    let pass = crop_pass((1, 3), (0.0, 10.0, 40.0, 30.0), (50.0, 25.0));
    assert_eq!(
        pass.window_at(Seconds::from_integer(0)),
        CropWindow {
            x: 0.0,
            y: 10.0,
            w: 50.0,
            h: 25.0,
        }
    );
    assert_eq!(
        pass.window_at(Seconds::from_integer(2)),
        CropWindow {
            x: 20.0,
            y: 20.0,
            w: 50.0,
            h: 25.0,
        }
    );
    assert_eq!(
        pass.window_at(Seconds::from_integer(4)),
        CropWindow {
            x: 40.0,
            y: 30.0,
            w: 50.0,
            h: 25.0,
        }
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "crop key before the clip head")]
fn crop_passes_debug_assert_on_a_negative_key() {
    let effect = crop_effect(
        (0.0, 0.0, 100.0, 100.0),
        vec![
            crop_key(-1, 10.0, 10.0, 50.0, 50.0),
            crop_key(1, 20.0, 20.0, 40.0, 40.0),
        ],
    );
    let _ = crop_passes(&effect, Seconds::from_integer(2));
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "crop keys must be strictly increasing")]
fn crop_passes_debug_assert_on_unsorted_keys() {
    let effect = crop_effect(
        (0.0, 0.0, 100.0, 100.0),
        vec![
            crop_key(2, 10.0, 10.0, 50.0, 50.0),
            crop_key(1, 20.0, 20.0, 40.0, 40.0),
        ],
    );
    let _ = crop_passes(&effect, Seconds::from_integer(3));
}

#[test]
fn crop_passes_skip_a_negative_key_without_the_debug_assert() {
    // Call the plan helper directly: this test must pass in a release
    // build too, where the public planner's debug assertion is gone.
    let keys = [
        crop_key(-1, 10.0, 10.0, 50.0, 50.0),
        crop_key(1, 20.0, 20.0, 40.0, 40.0),
        crop_key(2, 30.0, 30.0, 30.0, 30.0),
    ];
    let refs: Vec<&CropKey> = keys.iter().collect();
    let passes = keyed_passes(
        CropWindow {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        },
        &refs,
        Seconds::from_integer(2),
    );
    assert_eq!(
        passes,
        vec![crop_pass((1, 2), (20.0, 20.0, 30.0, 30.0), (40.0, 40.0))]
    );
    assert!(
        passes
            .iter()
            .all(|pass| pass.start >= Seconds::from_integer(0))
    );
}

#[test]
fn head_trim_moves_the_origin_and_keeps_sampling_the_authored_line() {
    let effect = crop_effect(
        (0.0, 25.0, 20.0, 20.0),
        vec![
            crop_key(1, 0.0, 25.0, 20.0, 20.0),
            crop_key(20, 70.0, 25.0, 20.0, 20.0),
        ],
    );
    let duration = Seconds::from_integer(10);
    let cut = Seconds::from_integer(5);
    let original = crop_passes(&effect, duration)
        .iter()
        .rev()
        .find(|pass| pass.render_start <= cut)
        .expect("a pass covers the trim point")
        .window_at(cut);
    assert!(
        (original.x - 280.0 / 19.0).abs() < 1e-9,
        "the renderer interpolates key 1→20 over [1, 20], cut at 10: {original:?}"
    );

    let mut clip = Clip::new(1, 1, Seconds::from_integer(5), duration);
    clip.effects = vec![effect.clone()];
    clip.rebase_crop_keys(cut);
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, cut, "the origin moves to the trimmed head");
    assert_eq!(keys.len(), 2, "the authored keys are untouched");
    assert_eq!(keys[0].at, Seconds::from_integer(1));

    let local = Seconds::new(1, 2);
    assert_eq!(
        clip.effects[0].crop_window_at(local, duration - cut),
        effect.crop_window_at(cut + local, duration),
        "the trimmed clip samples the same authored line"
    );
}

#[test]
fn a_right_rebase_keeps_the_authored_keys_and_the_uncut_window() {
    // Base x 0 → key x 42.5 over 2 s; split at frame 38 of 24 fps. The head
    // is a sample, not a key: the right half moves the origin so its window
    // at every local frame equals the un-cut window at the authored frame.
    let effect = crop_effect(
        (0.0, 0.0, 50.0, 100.0),
        vec![crop_key(2, 42.5, 0.0, 50.0, 100.0)],
    );
    let duration = Seconds::new(11, 5);
    let cut = Seconds::new(38, 24);
    let at_cut = effect
        .crop_window_at(cut, duration)
        .expect("the head pass covers the cut");
    assert_eq!(
        at_cut.x, 33.645833333333336,
        "sampling still lands on the authored line"
    );

    let mut clip = Clip::new(1, 1, Seconds::from_integer(0), duration);
    clip.effects = vec![effect.clone()];
    clip.rebase_crop_keys(cut);
    let Effect::Crop { keys, origin, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    assert_eq!(*origin, cut);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].at, Seconds::from_integer(2), "no key was rewritten");
    assert_eq!(
        clip.effects[0].crop_window_at(Seconds::from_integer(0), duration - cut),
        effect.crop_window_at(cut, duration),
        "the right head is the un-cut window at the cut"
    );
    assert_eq!(
        clip.effects[0].crop_window_at(Seconds::new(1, 24), duration - cut),
        effect.crop_window_at(Seconds::new(39, 24), duration),
        "the first post-cut frame samples the same line"
    );
}

#[test]
fn a_cut_keeps_the_authored_pass_and_only_clips_its_render_window() {
    // Base x 0 → key x 42.5 over 2 s, cut at frame 7 of 24 fps. The pass
    // must still spell the authored 0→42.5 line; the renderer gets the cut
    // as an origin/frame offset, never as a sampled `x0`.
    let effect = crop_effect(
        (0.0, 0.0, 50.0, 100.0),
        vec![crop_key(2, 42.5, 0.0, 50.0, 100.0)],
    );
    let duration = Seconds::new(11, 5);
    let cut = Seconds::new(7, 24);
    let un_cut = effect.clone();
    let mut clip = Clip::new(1, 1, Seconds::from_integer(0), duration);
    clip.effects = vec![effect];
    clip.rebase_crop_keys(cut);

    let passes = crop_passes(&clip.effects[0], duration - cut);
    assert_eq!(passes.len(), 2, "the clipped head pass and the held tail");
    let pass = passes[0];
    assert_eq!(pass.start, Seconds::from_integer(0), "authored start");
    assert_eq!(pass.end, Seconds::from_integer(2), "authored endpoint");
    assert_eq!(pass.origin, cut, "the cut is an offset, not a key");
    assert_eq!(pass.render_start, Seconds::from_integer(0));
    assert_eq!(pass.render_end, Seconds::from_integer(2) - cut);
    assert_eq!(
        (pass.x0, pass.x1),
        (0.0, 42.5),
        "the pass still carries the authored endpoints"
    );
    for local in [
        Seconds::from_integer(0),
        Seconds::new(1, 24),
        Seconds::new(7, 24),
    ] {
        assert_eq!(
            clip.effects[0].crop_window_at(local, duration - cut),
            un_cut.crop_window_at(cut + local, duration),
            "local {local} samples the un-cut line"
        );
    }
}

#[test]
fn a_head_extend_holds_the_base_before_the_authored_head() {
    // Moving the origin negative reveals material before the authored line;
    // there is no keybed there, so the static base holds until local 0.
    let mut effect = crop_effect(
        (10.0, 20.0, 50.0, 40.0),
        vec![crop_key(1, 20.0, 20.0, 50.0, 40.0)],
    );
    let Effect::Crop { origin, .. } = &mut effect else {
        panic!("crop");
    };
    *origin = -Seconds::from_integer(1);
    let passes = crop_passes(&effect, Seconds::from_integer(2));
    assert_eq!(passes.len(), 2, "base hold + authored head ramp");
    assert_eq!(
        (passes[0].start, passes[0].end),
        (-Seconds::from_integer(1), Seconds::from_integer(0))
    );
    assert_eq!(passes[0].render_start, Seconds::from_integer(0));
    assert_eq!(passes[0].render_end, Seconds::from_integer(1));
    assert_eq!((passes[0].x0, passes[0].x1), (10.0, 10.0));
    assert_eq!(
        effect.crop_window_at(Seconds::from_integer(0), Seconds::from_integer(2)),
        Some(CropWindow {
            x: 10.0,
            y: 20.0,
            w: 50.0,
            h: 40.0,
        })
    );
    assert_eq!(
        effect.crop_window_at(Seconds::new(3, 2), Seconds::from_integer(2)),
        Some(CropWindow {
            x: 15.0,
            y: 20.0,
            w: 50.0,
            h: 40.0,
        }),
        "after the authored head the original ramp resumes"
    );
}

#[test]
fn a_past_end_key_interpolates_then_stops_at_the_duration() {
    // Keeper and endpoint keys are on the authored spacing (1 → 20), so at
    // 5 s the window is 70 × 4/19; at the clip end it is 70 × 9/19, not the
    // endpoint's 70. Rendering stops at 10 s, not at the key's 20 s.
    let effect = crop_effect(
        (0.0, 0.0, 100.0, 100.0),
        vec![
            crop_key(1, 0.0, 0.0, 50.0, 50.0),
            crop_key(20, 70.0, 0.0, 50.0, 50.0),
        ],
    );
    let pass = crop_passes(&effect, Seconds::from_integer(10))
        .into_iter()
        .last()
        .expect("a pass covers the tail");
    assert_eq!(pass.start, Seconds::from_integer(1));
    assert_eq!(pass.end, Seconds::from_integer(20), "authored endpoint");
    assert_eq!(pass.render_start, Seconds::from_integer(1));
    assert_eq!(pass.render_end, Seconds::from_integer(10), "cut at the end");
    assert!((pass.window_at(Seconds::from_integer(5)).x - 280.0 / 19.0).abs() < 1e-9);
    assert!((pass.window_at(Seconds::from_integer(10)).x - 630.0 / 19.0).abs() < 1e-9);
}

#[test]
fn a_lone_past_end_key_ramps_and_stops_at_the_duration() {
    // A first key past the end still defines the head ramp: the base moves
    // toward it and the render stops at 2 s, rather than holding the base.
    let effect = crop_effect(
        (0.0, 0.0, 100.0, 100.0),
        vec![crop_key(4, 80.0, 0.0, 50.0, 50.0)],
    );
    let pass = crop_passes(&effect, Seconds::from_integer(2))
        .into_iter()
        .next()
        .expect("the head ramp");
    assert_eq!(pass.start, Seconds::from_integer(0));
    assert_eq!(pass.end, Seconds::from_integer(4));
    assert_eq!(pass.render_start, Seconds::from_integer(0));
    assert_eq!(pass.render_end, Seconds::from_integer(2));
    assert!((pass.window_at(Seconds::from_integer(1)).x - 20.0).abs() < 1e-9);
    assert!((pass.window_at(Seconds::from_integer(2)).x - 40.0).abs() < 1e-9);
}
