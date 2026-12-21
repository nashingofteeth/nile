use super::*;

#[test]
fn a_drift_between_fifty_and_sixty_percent_holds() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..20)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(if index < 4 { 0.50 } else { 0.58 }),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                ..Frame::default()
            })
            .collect(),
    );
    let keys = motion_keys_for(
        &frames,
        Some(2),
        None,
        &[],
        crate::candidate::CropTarget::Material,
        Seconds::from_integer(0),
        Seconds::from_integer(10),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert_eq!(
        keys.len(),
        1,
        "58% stays inside the middle 60% hold band: {keys:?}"
    );
    assert!((keys[0].x - (50.0 - base.w / 2.0)).abs() < 0.5);
}

#[test]
fn a_reversal_waits_two_and_a_half_seconds() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..28)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(match index {
                        0..=7 => 0.25,
                        8..=15 => 0.75,
                        16..=20 => 0.25,
                        _ => 0.75,
                    }),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                ..Frame::default()
            })
            .collect(),
    );
    let keys = motion_keys_for(
        &frames,
        Some(2),
        None,
        &[],
        crate::candidate::CropTarget::Material,
        Seconds::from_integer(0),
        Seconds::from_integer(14),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert_eq!(
        keys.len(),
        3,
        "a two-second reverse attempt must not move; only the right move and its ramp: {keys:?}"
    );
    assert!(
        (keys.last().expect("tail").x - (75.0 - base.w / 2.0)).abs() < 0.5,
        "the crop holds the right work target until the reversal persists 2.5 s: {keys:?}"
    );
}

#[test]
fn a_work_move_waits_seven_tenths_of_a_second() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let samples = [(0.0, 0.25), (1.0, 0.75), (1.65, 0.75)];
    let smoothed: Vec<f64> = samples.iter().map(|(_, x)| *x).collect();
    let keys = crate::plan::crop_path::work_path_keys(&samples, &smoothed, base, 0.0);
    assert_eq!(keys.len(), 1, "a 0.65 s move is not settled yet: {keys:?}");
    assert!((keys[0].x - (25.0 - base.w / 2.0)).abs() < 0.5);
}

#[test]
fn a_second_same_direction_move_waits_one_and_a_half_seconds() {
    let base = CropWindow::portrait_9x16(1920, 1080);
    let samples = [
        (0.0, 0.25),
        (1.0, 0.75),
        (1.7, 0.75),
        (2.0, 0.95),
        (2.9, 0.95),
    ];
    let smoothed: Vec<f64> = samples.iter().map(|(_, x)| *x).collect();
    let keys = crate::plan::crop_path::work_path_keys(&samples, &smoothed, base, 0.0);
    assert_eq!(
        keys.len(),
        3,
        "the second move is blocked by the 1.5 s hold: {keys:?}"
    );
    assert!(
        (keys.last().expect("tail").x - (75.0 - base.w / 2.0)).abs() < 0.5,
        "the crop stays on the right target instead of moving again after 1.2 s: {keys:?}"
    );
}
