use super::*;
use nle_core::Asset;
use nle_core::media::{RawFormat, RawProbe, RawStream};

#[test]
fn motion_keys_follow_the_changed_pixels_and_stay_in_frame() {
    use crate::candidate::{Candidate, CandidateSource};
    use crate::frames::{Frame, FrameSet, Point};

    let rows = (0..=10)
        .map(|index| Frame {
            cam: Some(2),
            t: Some(index as f64),
            motion: Some(Point {
                x: Some(if index < 5 { 0.05 } else { 0.95 }),
                y: Some(0.5),
                frac: None,
            }),
            ..Frame::default()
        })
        .collect();
    let mut frames = FrameSet::new();
    frames.insert(2, rows);
    let candidate = Candidate {
        asset: 4,
        asset_name: "cam.mp4".into(),
        start: Seconds::from_integer(0),
        end: Seconds::from_integer(10),
        moments: Vec::new(),
        words: Vec::new(),
        score: 1,
        rationale: String::new(),
        source: CandidateSource::Selection,
    };
    let keys = motion_keys(&frames, &candidate, 1920, 1080);
    assert!(keys.len() >= 2, "{keys:?}");
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert_eq!(keys[0].at, Seconds::from_integer(0));
    assert!(
        keys.iter()
            .all(|key| key.x >= 0.0 && key.x <= 100.0 - base.w + 1e-9),
        "{keys:?}"
    );
    assert!(
        keys.last().expect("a tail key").x > keys[0].x,
        "the window follows the motion: {keys:?}"
    );
}

#[test]
fn the_static_seat_fallback_defers_to_a_crop_nudge() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let hint = CropHint {
        side: Some(Side::Left),
        seat: Some(0.3),
        segments: Vec::new(),
        timeline: Vec::new(),
    };
    let key = seat_keys(base, None, hint.clone()).expect("a seat key")[0].clone();
    assert!((key.x - (30.0 - base.w / 2.0)).abs() < 1e-9, "{key:?}");
    assert!(
        seat_keys(base, Some((1.0, 0.0)), hint).is_none(),
        "a crop nudge wins"
    );
    assert!(
        seat_keys(
            base,
            None,
            CropHint {
                side: None,
                seat: Some(0.3),
                segments: Vec::new(),
                timeline: Vec::new(),
            }
        )
        .is_none()
    );
    assert!(
        seat_keys(
            base,
            None,
            CropHint {
                side: Some(Side::Right),
                seat: None,
                segments: Vec::new(),
                timeline: Vec::new(),
            }
        )
        .is_none()
    );
}

#[test]
fn a_turn_timeline_moves_the_window_between_seats() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let hint = CropHint {
        side: Some(Side::Left),
        seat: Some(0.3),
        segments: Vec::new(),
        timeline: vec![
            (Seconds::from_integer(0), 0.3),
            (Seconds::from_integer(10), 0.7),
        ],
    };
    let keys = seat_keys(base, None, hint).expect("turn keys");
    assert_eq!(keys.len(), 2);
    assert!((keys[0].x - (30.0 - base.w / 2.0)).abs() < 1e-9);
    assert!((keys[1].x - (70.0 - base.w / 2.0)).abs() < 1e-9);
    assert_eq!(keys[1].at, Seconds::from_integer(10));
}

#[test]
fn a_frame_tie_keeps_the_later_destination_key() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let key = |at: Seconds, x: f64| CropKey {
        at,
        x,
        y: base.y,
        w: base.w,
        h: base.h,
        ease: Ease::Linear,
    };
    let aligned = align_crop_keys(
        vec![
            key(Seconds::new(1, 100), 10.0),
            key(Seconds::new(14, 1000), 50.0),
        ],
        Some(Seconds::from_integer(30)),
    );
    assert_eq!(aligned.len(), 1, "both authored times are frame zero");
    assert_eq!(aligned[0].at, Seconds::from_integer(0));
    assert_eq!(
        aligned[0].x, 50.0,
        "the later key is the move's destination; the hold key must not win"
    );
}

#[test]
fn a_face_pan_is_turned_into_holds_and_cuts() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let key = |at: Seconds, x: f64| CropKey {
        at,
        x,
        y: base.y,
        w: base.w,
        h: base.h,
        ease: Ease::Smoothstep,
    };
    let keys = vec![
        key(Seconds::from_integer(0), 20.0),
        key(Seconds::new(1, 2), 30.0),
        key(Seconds::from_integer(1), 40.0),
        key(Seconds::new(3, 2), 50.0),
        key(Seconds::from_integer(2), 60.0),
        key(Seconds::new(5, 2), 60.0),
        key(Seconds::from_integer(3), 60.0),
    ];
    let out = hard_cut_keys(keys, Seconds::new(1, 25));
    assert!(out.len() >= 2, "the subject really moved: {out:?}");
    for pair in out.windows(2) {
        let gap = secs_f64(&pair[1].at) - secs_f64(&pair[0].at);
        assert!(
            (pair[0].x - pair[1].x).abs() < 1e-9 || gap <= 1.0 / 24.0 + 1e-9,
            "every face move is a cut, not a slide: {out:?}"
        );
    }
    assert!(
        (out.last().expect("tail").x - 60.0).abs() < 0.5,
        "the window ends on the new position: {out:?}"
    );
    assert!(
        out.iter().all(|key| key.ease == Ease::Linear),
        "cuts do not use an eased ramp: {out:?}"
    );
}

#[test]
fn face_tracking_jitter_smaller_than_the_deadband_does_not_cut() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let key = |at: Seconds, x: f64| CropKey {
        at,
        x,
        y: base.y,
        w: base.w,
        h: base.h,
        ease: Ease::Linear,
    };
    let keys = (0..10)
        .map(|index| {
            let x = [20.0, 20.6, 21.2, 20.4, 19.8][index % 5];
            key(Seconds::new(index as i64, 2), x)
        })
        .collect();
    let out = hard_cut_keys(keys, Seconds::new(1, 25));
    assert_eq!(
        out.len(),
        1,
        "sub-threshold face drift is not a cut: {out:?}"
    );
}

#[test]
fn a_seat_centres_the_static_window() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let right = window_at_seat(base, 0.75);
    assert!((right.x - (75.0 - base.w / 2.0)).abs() < 1e-9, "{right:?}");
    let edge = window_at_seat(base, 1.0);
    assert!((edge.x - (100.0 - base.w)).abs() < 1e-9, "{edge:?}");
}

#[test]
fn an_anchor_pins_the_nearest_measured_window() {
    let mut keys = vec![
        CropKey {
            at: Seconds::from_integer(0),
            x: 20.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
            ease: Ease::Linear,
        },
        CropKey {
            at: Seconds::from_integer(10),
            x: 60.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
            ease: Ease::Linear,
        },
    ];
    let base = CropWindow {
        x: 0.0,
        y: 0.0,
        w: 31.0,
        h: 100.0,
    };
    apply_anchors(
        &mut keys,
        &[1.0],
        Seconds::from_integer(0),
        Seconds::from_integer(20),
        base,
    );
    assert_eq!(keys.len(), 3);
    let anchored = keys
        .iter()
        .find(|key| secs_f64(&key.at) == 1.0)
        .expect("anchor");
    assert_eq!(anchored.x, 20.0, "nearest measured x");
}

#[test]
fn anchors_use_measured_keys_and_respect_reach_and_duplicates() {
    let mut keys = vec![
        CropKey {
            at: Seconds::from_integer(0),
            x: 20.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
            ease: Ease::Linear,
        },
        CropKey {
            at: Seconds::from_integer(3),
            x: 60.0,
            y: 0.0,
            w: 31.0,
            h: 100.0,
            ease: Ease::Linear,
        },
    ];
    let base = CropWindow {
        x: 0.0,
        y: 0.0,
        w: 31.0,
        h: 100.0,
    };
    apply_anchors(
        &mut keys,
        &[1.2, 1.6],
        Seconds::from_integer(0),
        Seconds::from_integer(10),
        base,
    );
    let x_at = |at: f64| {
        keys.iter()
            .find(|key| (secs_f64(&key.at) - at).abs() < 1e-9)
            .map(|key| key.x)
    };
    assert_eq!(x_at(1.2), Some(20.0));
    assert_eq!(x_at(1.6), Some(60.0), "nearest measured, not the anchor");

    let mut keys = vec![CropKey {
        at: Seconds::from_integer(0),
        x: 20.0,
        y: 0.0,
        w: 31.0,
        h: 100.0,
        ease: Ease::Linear,
    }];
    apply_anchors(
        &mut keys,
        &[5.0],
        Seconds::from_integer(0),
        Seconds::from_integer(10),
        base,
    );
    assert_eq!(keys.len(), 1, "beyond the 2 s reach");

    apply_anchors(
        &mut keys,
        &[0.0],
        Seconds::from_integer(0),
        Seconds::from_integer(10),
        base,
    );
    assert_eq!(keys.len(), 1, "the head is replaced, not duplicated");
    assert_eq!(keys[0].x, 20.0);
}

#[test]
fn a_crop_note_shift_moves_and_clamps_keys() {
    let mut keys = vec![CropKey {
        at: Seconds::from_integer(0),
        x: 34.0,
        y: 0.0,
        w: 31.0,
        h: 100.0,
        ease: Ease::Linear,
    }];
    shift_keys(&mut keys, 0.05);
    assert!((keys[0].x - 39.0).abs() < 1e-9);
    shift_keys(&mut keys, 1.0);
    assert!((keys[0].x - 69.0).abs() < 1e-9, "clamped to 100 - w");
}

#[test]
fn adjusted_window_scales_a_1080p_source() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let tighter = adjusted_window(base, 0.9, 0.0);
    assert!((tighter.w - 28.4765625).abs() < 1e-9);
    assert!((tighter.h - 90.0).abs() < 1e-9);
}

#[test]
fn a_crop_product_must_be_fresh_and_for_this_asset() {
    let dir = tempfile::tempdir().expect("temp dir");
    let media = dir.path().join("cam_a.mp4");
    std::fs::write(&media, b"media").expect("write media");
    let metadata = std::fs::metadata(&media).expect("metadata");
    let modified = metadata.modified().expect("mtime");
    let elapsed = modified
        .duration_since(std::time::UNIX_EPOCH)
        .expect("post-epoch");
    let asset = Asset {
        id: 1,
        path: "cam_a.mp4".into(),
        probe: RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("video".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..RawStream::default()
            }],
            format: RawFormat {
                duration: Some("6".into()),
                ..RawFormat::default()
            },
        },
    };
    let mut product = crate::crop::test_product(&[(0.2, 0.1)]);
    product.sample.source.source = media.to_string_lossy().into_owned();
    product.sample.source.source_arg = media.to_string_lossy().into_owned();
    product.sample.source.source_size = metadata.len();
    product.sample.source.source_mtime_secs = elapsed.as_secs();
    product.sample.source.source_mtime_nanos = elapsed.subsec_nanos();
    assert!(check_crop_product(&product, &asset, dir.path()).is_ok());

    std::fs::create_dir(dir.path().join("other")).expect("other dir");
    std::fs::write(dir.path().join("other/cam_a.mp4"), b"media").expect("other media");
    let mut other_asset = asset.clone();
    other_asset.path = "other/cam_a.mp4".into();
    assert!(
        check_crop_product(&product, &other_asset, dir.path()).is_err(),
        "the same basename in another directory is not the same asset"
    );

    product.sample.source.source_size += 1;
    assert!(check_crop_product(&product, &asset, dir.path()).is_err());
    product.sample.source.source_size = metadata.len();
    product.sample.source.source = "other.mp4".into();
    product.sample.source.source_arg = "other.mp4".into();
    assert!(check_crop_product(&product, &asset, dir.path()).is_err());
    product.sample.source.source = media.to_string_lossy().into_owned();
    product.sample.source.source_arg = media.to_string_lossy().into_owned();
    product.result = ProductResult::MeanLuma {
        luma_milli: vec![1],
    };
    assert!(check_crop_product(&product, &asset, dir.path()).is_err());
    product.result = ProductResult::SubjectBoxes {
        grid: nle_core::analysis::SampleGrid {
            start: Seconds::from_integer(0),
            fps: Seconds::from_integer(10),
            width: 640,
            height: 360,
        },
        labels: vec!["person".into()],
        floor_milli: 500,
        frames: vec![nle_core::analysis::FrameBoxes {
            index: 0,
            boxes: Vec::new(),
        }],
    };
    assert!(check_crop_product(&product, &asset, dir.path()).is_err());
}

#[test]
fn crop_9x16_centres_a_4x3_source() {
    let Effect::Crop { x, y, w, h, .. } = crop_9x16(320, 240) else {
        panic!("a crop effect");
    };
    assert!((x - 28.906_25).abs() < 1e-9, "x was {x}");
    assert_eq!(y, 0.0);
    assert!((w - 42.187_5).abs() < 1e-9, "w was {w}");
    assert_eq!(h, 100.0);
}

#[test]
fn crop_9x16_centres_a_1080p_source() {
    let Effect::Crop { x, y, w, h, .. } = crop_9x16(1920, 1080) else {
        panic!("a crop effect");
    };
    assert!((x - 34.179_687_5).abs() < 1e-9, "x was {x}");
    assert_eq!(y, 0.0);
    assert!((w - 31.640_625).abs() < 1e-9, "w was {w}");
    assert_eq!(h, 100.0);
}
