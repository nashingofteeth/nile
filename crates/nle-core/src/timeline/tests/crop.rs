use super::*;

#[test]
fn crop_keys_rebase_and_scale_with_the_clip() {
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
    }];
    c.rebase_crop_keys(Seconds::from_integer(1), Seconds::from_integer(2));
    let Effect::Crop { keys, .. } = &c.effects[0] else {
        panic!("crop");
    };
    assert_eq!(keys[0].at, Seconds::from_integer(0));
    assert_eq!(keys[0].x, 25.0, "the cut value becomes the new head");
    assert_eq!(keys[0].w, 50.0);
    assert_eq!(keys[1].at, Seconds::new(1, 2));
    assert_eq!(keys[1].x, 50.0);

    c.scale_crop_keys(Seconds::new(1, 2));
    let Effect::Crop { keys, .. } = &c.effects[0] else {
        panic!("crop");
    };
    assert_eq!(keys[0].at, Seconds::from_integer(0));
    assert_eq!(keys[1].at, Seconds::new(1, 4));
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
        render_end: Seconds::from_integer(render_end),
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
fn head_trim_rebases_to_the_rendered_tail_key_window() {
    let effect = crop_effect(
        (0.0, 25.0, 20.0, 20.0),
        vec![
            crop_key(1, 0.0, 25.0, 20.0, 20.0),
            crop_key(20, 70.0, 25.0, 20.0, 20.0),
        ],
    );
    // The pre-trim clip is [0, 10) with a key past its end. A head trim
    // at 5 leaves `asset_in = 5` (duration 5) and only then rebases.
    let rendered = crop_passes(&effect, Seconds::from_integer(10))
        .iter()
        .rev()
        .find(|pass| pass.start <= Seconds::from_integer(5))
        .expect("a pass covers the trim point")
        .window_at(Seconds::from_integer(5));
    assert!(
        (rendered.x - 280.0 / 19.0).abs() < 1e-9,
        "the renderer interpolates key 1→20 over [1, 20], cut at 10: {rendered:?}"
    );

    let mut clip = Clip::new(1, 1, Seconds::from_integer(5), Seconds::from_integer(10));
    clip.effects = vec![effect.clone()];
    clip.rebase_crop_keys(Seconds::from_integer(5), Seconds::from_integer(10));
    let Effect::Crop { keys, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    let head = keys
        .iter()
        .find(|key| key.at == Seconds::from_integer(0))
        .expect("the cut value becomes the head key");
    assert_eq!(head.x, rendered.x, "the rebase samples the pass plan");
    assert_eq!(head.y, rendered.y);
    assert_eq!(head.w, rendered.w);
    assert_eq!(head.h, rendered.h);
}

#[test]
fn a_right_rebase_keeps_the_cut_window_and_the_authored_line() {
    // Base x 0 → key x 42.5 over 2 s; split at frame 38 of 24 fps. The head
    // sample is 1615/48 % — not what `42.5 * (19/12 / 2)` rounds to in f64 —
    // so an f64 sample puts the re-based head one ulp off the authored line.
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
        "the sample is the exact rational rounded once"
    );

    let mut clip = Clip::new(1, 1, Seconds::from_integer(0), duration);
    clip.effects = vec![effect.clone()];
    clip.rebase_crop_keys(cut, duration);
    let Effect::Crop { keys, .. } = &clip.effects[0] else {
        panic!("crop");
    };
    let head = keys
        .iter()
        .find(|key| key.at == Seconds::from_integer(0))
        .expect("the cut value becomes the head key");
    assert_eq!(
        (head.x, head.y, head.w, head.h),
        (at_cut.x, at_cut.y, at_cut.w, at_cut.h),
        "the re-based head is the un-cut window at the cut"
    );

    // The first frame after the cut is the one an f64 sample rounds down:
    // the re-based right window must still equal the un-cut window there.
    assert_eq!(
        clip.effects[0].crop_window_at(Seconds::new(1, 24), duration - cut),
        effect.crop_window_at(Seconds::new(39, 24), duration),
        "the right half samples the same line as the un-cut clip"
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
    assert_eq!(pass.render_end, Seconds::from_integer(2));
    assert!((pass.window_at(Seconds::from_integer(1)).x - 20.0).abs() < 1e-9);
    assert!((pass.window_at(Seconds::from_integer(2)).x - 40.0).abs() < 1e-9);
}
