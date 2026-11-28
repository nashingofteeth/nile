use super::*;
use crate::time::secs_f64;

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

        c.truncate_crop_keys(
            Seconds::new(1, 8),
            Seconds::from_integer(2),
            Seconds::from_integer(30),
        );
        let Effect::Crop { keys, .. } = &c.effects[0] else {
            panic!("crop");
        };
        assert_eq!(keys.len(), 2, "the old tail key became the cut endpoint");
        assert_eq!(keys[1].at, Seconds::new(1, 8));
        assert_eq!(keys[1].x, 37.5, "the endpoint samples the pass at the cut");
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
        CropPass {
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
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
                "a lone past-end key leaves the base held",
                crop_effect(
                    (0.0, 0.0, 100.0, 100.0),
                    vec![crop_key(3, 25.0, 25.0, 50.0, 50.0)],
                ),
                2,
                vec![crop_pass((0, 2), (0.0, 0.0, 0.0, 0.0), (100.0, 100.0))],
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
                    crop_pass((1, 10), (0.0, 25.0, 70.0, 25.0), (20.0, 20.0)),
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

    fn assert_at(key: &CropKey, want: f64) {
        let got = secs_f64(&key.at);
        assert!((got - want).abs() < 1e-9, "key at {got} s, want {want} s");
    }

    #[test]
    fn cap_crossings_pin_x_and_y_caps() {
        // x: [0, 4] moves 0→100 at w=50, so 50 is reached at 2 s.
        let fps = Seconds::from_integer(30);
        let x_pass = crop_pass((0, 4), (0.0, 10.0, 100.0, 10.0), (50.0, 50.0));
        let keys = cap_crossings(&x_pass, Seconds::from_integer(4), fps);
        assert_eq!(keys.len(), 1, "the crossing is already on the frame grid");
        assert_at(&keys[0], 2.0);
        assert_eq!(
            (keys[0].x, keys[0].y, keys[0].w, keys[0].h),
            (50.0, 10.0, 50.0, 50.0)
        );

        // y: same span, 0→100 at h=50.
        let y_pass = crop_pass((0, 4), (10.0, 0.0, 10.0, 100.0), (50.0, 50.0));
        let keys = cap_crossings(&y_pass, Seconds::from_integer(4), fps);
        assert_eq!(keys.len(), 1);
        assert_at(&keys[0], 2.0);
        assert_eq!(
            (keys[0].x, keys[0].y, keys[0].w, keys[0].h),
            (10.0, 50.0, 50.0, 50.0)
        );
    }

    #[test]
    fn cap_crossings_insert_both_axes_at_their_own_times() {
        // x crosses 50 at 2 s, y crosses 20 at 0.8 s (h=80); both are on the
        // 30 fps grid.
        let fps = Seconds::from_integer(30);
        let pass = crop_pass((0, 4), (0.0, 0.0, 100.0, 100.0), (50.0, 80.0));
        let keys = cap_crossings(&pass, Seconds::from_integer(4), fps);
        assert_eq!(keys.len(), 2, "one key per crossing: {keys:?}");
        assert_at(&keys[0], 0.8);
        assert_eq!(
            (keys[0].x, keys[0].y, keys[0].w, keys[0].h),
            (20.0, 20.0, 50.0, 80.0)
        );
        assert_at(&keys[1], 2.0);
        assert_eq!(
            (keys[1].x, keys[1].y, keys[1].w, keys[1].h),
            (50.0, 20.0, 50.0, 80.0),
            "the later key caps x and clamps the already-overflowing y"
        );
    }

    #[test]
    fn cap_crossings_merge_one_key_when_both_axes_cross_together() {
        let fps = Seconds::from_integer(30);
        let pass = crop_pass((0, 4), (0.0, 0.0, 100.0, 100.0), (50.0, 50.0));
        let keys = cap_crossings(&pass, Seconds::from_integer(4), fps);
        assert_eq!(keys.len(), 1);
        assert_at(&keys[0], 2.0);
        assert_eq!(
            (keys[0].x, keys[0].y, keys[0].w, keys[0].h),
            (50.0, 50.0, 50.0, 50.0)
        );
    }

    #[test]
    fn cap_crossings_snap_between_frames_and_keep_the_raw_last_frame() {
        // [0, 0.5] moves x 0→90 at w=50: the exact crossing is 5/18 s. At
        // 30 fps that is frame 8⅓, so the last raw frame is 4/15 s (x=48) and
        // the first capped frame is 3/10 s (x=50).
        let pass = CropPass {
            start: Seconds::from_integer(0),
            end: Seconds::new(1, 2),
            x0: 0.0,
            y0: 0.0,
            x1: 90.0,
            y1: 0.0,
            w: 50.0,
            h: 100.0,
        };
        let keys = cap_crossings(&pass, Seconds::from_integer(1), Seconds::from_integer(30));
        assert_eq!(
            keys.len(),
            2,
            "raw last frame plus the capped frame: {keys:?}"
        );
        assert_eq!(keys[0].at, Seconds::new(4, 15));
        assert!((keys[0].x - 48.0).abs() < 1e-9);
        assert_eq!(keys[0].w, 50.0);
        assert_eq!(keys[1].at, Seconds::new(3, 10));
        assert_eq!((keys[1].x, keys[1].w), (50.0, 50.0));
    }

    #[test]
    fn cap_crossings_dedup_axes_that_share_a_snapped_frame() {
        // x crosses at 0.5 (on the grid); y crosses just after it. The y
        // floor key lands on the same frame and must not duplicate the x key.
        let pass = crop_pass((0, 1), (0.0, 0.0, 100.0, 98.0), (50.0, 50.0));
        let keys = cap_crossings(&pass, Seconds::from_integer(1), Seconds::from_integer(30));
        assert_eq!(keys.len(), 2, "0.5 s floor, then the y cap: {keys:?}");
        assert_eq!(keys[0].at, Seconds::new(1, 2));
        assert_eq!((keys[0].x, keys[0].y), (50.0, 49.0));
        assert_eq!(keys[1].at, Seconds::new(8, 15));
        assert_eq!((keys[1].x, keys[1].y), (50.0, 50.0));
    }

    #[test]
    fn cap_crossings_skip_the_cut_the_start_and_a_full_width_window() {
        let fps = Seconds::from_integer(30);
        let pass = crop_pass((0, 2), (0.0, 0.0, 100.0, 0.0), (50.0, 100.0));
        assert!(
            cap_crossings(&pass, Seconds::from_integer(1), fps).is_empty(),
            "a crossing exactly at the cut is the endpoint, not an extra key"
        );
        assert!(
            cap_crossings(&pass, Seconds::new(1, 2), fps).is_empty(),
            "a crossing after the cut is not inserted"
        );

        let at_cap = crop_pass((0, 2), (50.0, 0.0, 100.0, 0.0), (50.0, 100.0));
        assert!(
            cap_crossings(&at_cap, Seconds::from_integer(2), fps).is_empty(),
            "a pass that starts at the cap has nothing to pin"
        );

        let full = crop_pass((0, 2), (0.0, 0.0, 0.0, 0.0), (100.0, 100.0));
        assert!(
            cap_crossings(&full, Seconds::from_integer(2), fps).is_empty(),
            "w=100 has cap 0 and no travel to cross"
        );
    }

    #[test]
    fn a_tail_cut_pins_the_two_frame_aligned_crossing_keys() {
        // Base 0→90 over [0, 2) at w=50 crosses x=50 at 10/9 s: frame 33
        // (1.1 s) is raw, frame 34 (17/15 s) is capped. The cut at 1.6 s used
        // to ramp 0→50 over the shortened span instead.
        let mut clip = Clip::new(1, 1, Seconds::from_integer(0), Seconds::from_integer(2));
        clip.effects = vec![crop_effect(
            (0.0, 0.0, 50.0, 100.0),
            vec![crop_key(2, 90.0, 0.0, 10.0, 100.0)],
        )];
        clip.truncate_crop_keys(
            Seconds::new(8, 5),
            Seconds::from_integer(2),
            Seconds::from_integer(30),
        );
        let Effect::Crop { keys, .. } = &clip.effects[0] else {
            panic!("crop");
        };
        assert_eq!(
            keys.len(),
            3,
            "two crossings plus the cut endpoint: {keys:?}"
        );
        assert_eq!(keys[0].at, Seconds::new(11, 10));
        assert!((keys[0].x - 49.5).abs() < 1e-9);
        assert_eq!(keys[0].w, 50.0);
        assert_eq!(keys[1].at, Seconds::new(17, 15));
        assert_eq!((keys[1].x, keys[1].w), (50.0, 50.0));
        assert_eq!(keys[2].at, Seconds::new(8, 5));
        assert_eq!((keys[2].x, keys[2].w), (50.0, 50.0));

        let at = Seconds::new(6, 5);
        let window = crop_passes(&clip.effects[0], Seconds::new(8, 5))
            .iter()
            .rev()
            .find(|pass| pass.start <= at)
            .expect("a pass covers 1.2 s")
            .window_at(at);
        assert_eq!(window.x, 50.0, "the shortened ramp stays clamped at 1.2 s");
    }

    #[test]
    fn a_tail_cut_leaves_an_unshortened_pass_alone() {
        // 1.5 s clip, key at 0.5 s: the crossing (5/18 s) is in the *head*
        // pass, which ended before the cut at 1 s and is not shortened, so the
        // cut only appends its endpoint.
        let mut clip = Clip::new(1, 1, Seconds::from_integer(0), Seconds::new(3, 2));
        clip.effects = vec![crop_effect(
            (0.0, 0.0, 50.0, 100.0),
            vec![CropKey {
                at: Seconds::new(1, 2),
                x: 90.0,
                y: 0.0,
                w: 10.0,
                h: 100.0,
            }],
        )];
        clip.truncate_crop_keys(
            Seconds::from_integer(1),
            Seconds::new(3, 2),
            Seconds::from_integer(30),
        );
        let Effect::Crop { keys, .. } = &clip.effects[0] else {
            panic!("crop");
        };
        assert!(
            !keys
                .iter()
                .any(|key| key.at > Seconds::from_integer(0) && key.at < Seconds::new(1, 2)),
            "no crossing keys in the unshortened head pass: {keys:?}"
        );
        assert_eq!(
            keys.len(),
            2,
            "authored key plus the cut endpoint: {keys:?}"
        );
        assert_eq!(keys[0].at, Seconds::new(1, 2));
        assert_eq!(keys[1].at, Seconds::from_integer(1));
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
    fn truncating_at_zero_keeps_a_head_ramp() {
        let effect = crop_effect(
            (0.0, 0.0, 100.0, 100.0),
            vec![
                crop_key(1, 10.0, 20.0, 50.0, 40.0),
                crop_key(2, 30.0, 20.0, 40.0, 40.0),
            ],
        );
        let mut clip = Clip::new(1, 1, Seconds::from_integer(0), Seconds::from_integer(3));
        clip.effects = vec![effect.clone()];
        clip.truncate_crop_keys(
            Seconds::from_integer(0),
            Seconds::from_integer(3),
            Seconds::from_integer(30),
        );
        assert_eq!(
            clip.effects,
            vec![effect],
            "a zero cut has no left half: the head ramp survives"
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
            (rendered.x - 280.0 / 9.0).abs() < 1e-9,
            "the renderer interpolates key 1→20 over [1, 10]: {rendered:?}"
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
