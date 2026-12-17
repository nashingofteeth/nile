use super::*;
use crate::crop::CropWindow;
use nle_core::Seconds;
use nle_core::timeline::{CropKey, Ease};

#[test]
fn a_windowed_crop_nudge_changes_only_its_source_span() {
    use crate::pins::CropAdjust;
    let base = CropWindow::portrait_9x16(1920, 1080);
    let mut keys = vec![
        CropKey::of(
            Seconds::from_integer(0),
            base.x,
            base.y,
            base.w,
            base.h,
            Ease::Linear,
        ),
        CropKey::of(
            Seconds::from_integer(10),
            base.x,
            base.y,
            base.w,
            base.h,
            Ease::Linear,
        ),
    ];
    let adjust = CropAdjust {
        scale: 1.0,
        shift_x: 0.1,
        asset: Some(1),
        start: Some(102.0),
        end: Some(105.0),
        sequence: None,
        sources: Vec::new(),
    };
    apply_crop_adjusts(
        &mut keys,
        &[adjust],
        1,
        Seconds::from_integer(100),
        Seconds::from_integer(110),
        1920,
        1080,
        Seconds::new(1, 24),
    );
    let at = |seconds: f64| {
        crop_window_at(
            &keys,
            Seconds::new((seconds * 1_000_000.0) as i64, 1_000_000),
        )
        .expect("window")
        .x
    };
    assert!((at(1.0) - base.x).abs() < 1e-6, "before the note: {keys:?}");
    assert!(
        (at(3.0) - (base.x + 10.0)).abs() < 1e-6,
        "inside the shot: {keys:?}"
    );
    assert!((at(6.0) - base.x).abs() < 1e-6, "after the note: {keys:?}");
}

#[test]
fn a_crop_window_for_another_asset_or_outside_the_clip_is_ignored() {
    use crate::pins::CropAdjust;
    let base = CropWindow::portrait_9x16(1920, 1080);
    let initial = vec![CropKey::of(
        Seconds::from_integer(0),
        base.x,
        base.y,
        base.w,
        base.h,
        Ease::Linear,
    )];
    let wrong_asset = CropAdjust {
        scale: 0.9,
        shift_x: 0.1,
        asset: Some(2),
        start: Some(102.0),
        end: Some(105.0),
        sequence: None,
        sources: Vec::new(),
    };
    let outside = CropAdjust {
        scale: 0.9,
        shift_x: 0.1,
        asset: Some(1),
        start: Some(10.0),
        end: Some(20.0),
        sequence: None,
        sources: Vec::new(),
    };
    let mut keys = initial.clone();
    apply_crop_adjusts(
        &mut keys,
        &[wrong_asset, outside],
        1,
        Seconds::from_integer(100),
        Seconds::from_integer(110),
        1920,
        1080,
        Seconds::new(1, 24),
    );
    assert_eq!(keys, initial);
}

#[test]
fn a_windowless_adjustment_applies_to_the_whole_candidate() {
    use crate::pins::CropAdjust;
    let base = CropWindow::portrait_9x16(1920, 1080);
    let mut keys = Vec::new();
    let adjust = CropAdjust {
        scale: 1.0,
        shift_x: 0.1,
        asset: None,
        start: None,
        end: None,
        sequence: None,
        sources: Vec::new(),
    };
    apply_crop_adjusts(
        &mut keys,
        &[adjust],
        1,
        Seconds::from_integer(100),
        Seconds::from_integer(110),
        1920,
        1080,
        Seconds::new(1, 24),
    );
    let window = crop_window_at(&keys, Seconds::from_integer(5)).expect("window");
    assert!((window.x - (base.x + 10.0)).abs() < 1e-6, "{keys:?}");
}

#[test]
fn a_crop_adjustment_seeds_a_static_window_when_no_crop_plan_exists() {
    use crate::pins::CropAdjust;
    let mut keys = Vec::new();
    let adjust = CropAdjust {
        scale: 1.0,
        shift_x: -0.05,
        asset: Some(1),
        start: Some(100.0),
        end: Some(110.0),
        sequence: None,
        sources: Vec::new(),
    };
    apply_crop_adjusts(
        &mut keys,
        &[adjust],
        1,
        Seconds::from_integer(100),
        Seconds::from_integer(110),
        1920,
        1080,
        Seconds::new(1, 24),
    );
    assert_eq!(keys.len(), 1);
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!((keys[0].x - (base.x - 5.0)).abs() < 1e-6, "{keys:?}");
}
