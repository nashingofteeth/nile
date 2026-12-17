use super::*;
use crate::frames::{Frame, FrameSet, Point};

#[test]
fn a_pale_work_object_outranks_hand_material() {
    let mut frames = FrameSet::new();
    frames.insert(
        3,
        (0..8)
            .map(|index| Frame {
                cam: Some(3),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(0.2),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                pale: Some(Point {
                    x: Some(0.8),
                    y: Some(0.5),
                    frac: Some(0.05),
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
        "the pale workpiece, not the hand centroid, drives the crop: {keys:?}"
    );
}

#[test]
fn a_speck_of_pale_material_does_not_override_the_hands() {
    let mut frames = FrameSet::new();
    frames.insert(
        3,
        (0..8)
            .map(|index| Frame {
                cam: Some(3),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(0.2),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                pale: Some(Point {
                    x: Some(0.8),
                    y: Some(0.5),
                    frac: Some(0.001),
                }),
                ..Frame::default()
            })
            .collect(),
    );
    let keys = motion_keys_for(
        &frames,
        Some(3),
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
        (keys.last().expect("tail").x - (20.0 - base.w / 2.0)).abs() < 0.5,
        "a tiny pale speck is ignored: {keys:?}"
    );
}
