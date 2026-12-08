use super::*;
use crate::frames::{Frame, FrameSet, Point};

#[test]
fn the_moving_side_wins_on_a_work_camera() {
    use crate::frames::Point;
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..4)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64),
                material_left: Some(Point {
                    x: Some(0.2),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                material_right: Some(Point {
                    x: Some(0.8),
                    y: Some(0.5),
                    frac: Some(0.1),
                }),
                motion: Some(Point {
                    x: Some(0.7),
                    y: Some(0.5),
                    frac: None,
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
        Seconds::from_integer(4),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!(
        (keys.last().expect("tail").x - (80.0 - base.w / 2.0)).abs() < 0.5,
        "the moving right hand drives the crop: {keys:?}"
    );
}

#[test]
fn a_close_up_camera_follows_motion_not_material_clusters() {
    let mut frames = FrameSet::new();
    frames.insert(
        3,
        (0..4)
            .map(|index| Frame {
                cam: Some(3),
                t: Some(index as f64),
                material: Some(Point {
                    x: Some(0.9),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                motion: Some(Point {
                    x: Some(0.2),
                    y: Some(0.5),
                    frac: None,
                }),
                ..Frame::default()
            })
            .collect(),
    );
    let keys = motion_keys_for(
        &frames,
        Some(3),
        Some(Side::Right),
        &[],
        crate::candidate::CropTarget::Material,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!(
        (keys.last().expect("tail").x - (20.0 - base.w / 2.0)).abs() < 0.5,
        "a close-up follows motion: {keys:?}"
    );
}

#[test]
fn material_center_wins_over_motion() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..4)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64),
                material: Some(Point {
                    x: Some(0.9),
                    y: Some(0.5),
                    frac: Some(0.02),
                }),
                motion: Some(Point {
                    x: Some(0.1),
                    y: Some(0.5),
                    frac: None,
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
        Seconds::from_integer(4),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!(
        (keys.last().expect("tail").x - (100.0 - base.w)).abs() < 0.5,
        "the material centre drives the crop: {keys:?}"
    );
}

#[test]
fn motion_keys_can_pick_one_camera_from_a_merged_sheet() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..8)
            .map(|index| Frame {
                cam: Some(1),
                t: Some(index as f64),
                motion: Some(Point {
                    x: Some(0.1),
                    y: Some(0.5),
                    frac: None,
                }),
                ..Frame::default()
            })
            .collect(),
    );
    frames.insert(
        2,
        (0..4)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 2.0),
                motion: Some(Point {
                    x: Some(0.9),
                    y: Some(0.5),
                    frac: None,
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
    assert!(!keys.is_empty());
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!((keys.last().expect("tail").x - (100.0 - base.w)).abs() < 0.5);
}
