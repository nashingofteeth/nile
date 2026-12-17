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
fn a_close_up_follows_the_cluster_nearest_the_action() {
    let mut frames = FrameSet::new();
    frames.insert(
        3,
        (0..8)
            .map(|index| Frame {
                cam: Some(3),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(0.5),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                material_left: Some(Point {
                    x: Some(0.2),
                    y: Some(0.5),
                    frac: Some(0.15),
                }),
                material_right: Some(Point {
                    x: Some(0.8),
                    y: Some(0.5),
                    frac: Some(0.15),
                }),
                vivid: Some(Point {
                    x: Some(0.95),
                    y: Some(0.5),
                    frac: Some(0.025),
                }),
                motion: Some(Point {
                    x: Some(0.25),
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
        "the cluster nearest the action wins over the seat lock and a vivid speck: {keys:?}"
    );
}

#[test]
fn a_measured_subject_outranks_the_hands_on_a_work_camera() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..8)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                subject: Some(Point {
                    x: Some(0.35),
                    y: Some(0.5),
                    frac: Some(0.3),
                }),
                material: Some(Point {
                    x: Some(0.9),
                    y: Some(0.5),
                    frac: Some(0.2),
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
        (keys.last().expect("tail").x - (35.0 - base.w / 2.0)).abs() < 0.5,
        "the subject, not the gesturing hands, drives the crop: {keys:?}"
    );
}

#[test]
fn a_face_camera_holds_the_speaker_and_cuts_at_the_turn() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..21)
            .map(|index| {
                let t = index as f64 * 0.5;
                Frame {
                    cam: Some(1),
                    t: Some(t),
                    faces: vec![
                        crate::frames::Face {
                            x: Some(0.25),
                            w: Some(0.1),
                            ..Default::default()
                        },
                        crate::frames::Face {
                            x: Some(0.75),
                            w: Some(0.1),
                            ..Default::default()
                        },
                    ],
                    material: Some(Point {
                        // A hand crossing the shot must not drag the crop.
                        x: Some(if index % 2 == 0 { 0.05 } else { 0.95 }),
                        y: Some(0.5),
                        frac: Some(0.2),
                    }),
                    ..Frame::default()
                }
            })
            .collect(),
    );
    let segments = vec![
        (
            Seconds::from_integer(0),
            Seconds::from_integer(5),
            Side::Left,
        ),
        (
            Seconds::from_integer(5),
            Seconds::from_integer(10),
            Side::Right,
        ),
    ];
    let keys = face_keys_for(
        &frames,
        Some(1),
        Some(Side::Left),
        &segments,
        Seconds::from_integer(0),
        Seconds::from_integer(10),
        1920,
        1080,
        Seconds::new(1, 25),
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert_eq!(keys[0].at, Seconds::from_integer(0));
    assert!(
        (keys[0].x - (25.0 - base.w / 2.0)).abs() < 0.5,
        "the left speaker holds the head: {keys:?}"
    );
    assert_eq!(keys.len(), 3, "one hold key plus one cut key: {keys:?}");
    let cut = keys
        .iter()
        .find(|key| secs_f64(&key.at) >= 5.0)
        .expect("the right speaker's key");
    assert!(
        (cut.x - (75.0 - base.w / 2.0)).abs() < 0.5,
        "the window arrives on the right speaker: {keys:?}"
    );
    assert!(
        secs_f64(&keys[1].at) >= 5.0 - 1.0 / 24.0 - 1e-9,
        "the outgoing window holds until one frame before the cut: {keys:?}"
    );
}

#[test]
fn a_face_cut_stays_one_frame_after_grid_alignment() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..21)
            .map(|index| Frame {
                cam: Some(1),
                t: Some(index as f64 * 0.5),
                faces: vec![
                    crate::frames::Face {
                        x: Some(0.25),
                        w: Some(0.1),
                        ..Default::default()
                    },
                    crate::frames::Face {
                        x: Some(0.75),
                        w: Some(0.1),
                        ..Default::default()
                    },
                ],
                ..Frame::default()
            })
            .collect(),
    );
    let segments = vec![
        (
            Seconds::from_integer(0),
            Seconds::from_integer(5),
            Side::Left,
        ),
        (
            Seconds::from_integer(5),
            Seconds::from_integer(10),
            Side::Right,
        ),
    ];
    let keys = face_keys_for(
        &frames,
        Some(1),
        Some(Side::Left),
        &segments,
        Seconds::from_integer(0),
        Seconds::from_integer(10),
        1920,
        1080,
        Seconds::new(1, 24),
    );
    let aligned = align_crop_keys(keys, Some(Seconds::from_integer(24)));
    assert_eq!(aligned.len(), 3);
    let gap = secs_f64(&aligned[2].at) - secs_f64(&aligned[1].at);
    assert!(
        (gap - 1.0 / 24.0).abs() < 1e-9,
        "the cut is exactly one frame after alignment: {aligned:?}"
    );
    assert!(aligned[1].x != aligned[2].x, "the cut changes the window");
    assert!(
        crop_effect_for(1920, 1080, aligned, Some(Seconds::from_integer(24))).is_ok(),
        "the aligned cut is a valid delivery effect"
    );
}

#[test]
fn a_face_camera_is_static_without_turns() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..10)
            .map(|index| Frame {
                cam: Some(1),
                t: Some(index as f64),
                faces: vec![crate::frames::Face {
                    x: Some(0.5),
                    w: Some(0.12),
                    ..Default::default()
                }],
                material: Some(Point {
                    x: Some(if index % 2 == 0 { 0.1 } else { 0.9 }),
                    y: Some(0.5),
                    frac: Some(0.2),
                }),
                motion: Some(Point {
                    x: Some(0.9),
                    y: Some(0.5),
                    frac: None,
                }),
                ..Frame::default()
            })
            .collect(),
    );
    let keys = face_keys_for(
        &frames,
        Some(1),
        None,
        &[],
        Seconds::from_integer(0),
        Seconds::from_integer(9),
        1920,
        1080,
        Seconds::new(1, 25),
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert_eq!(keys.len(), 1, "no pan without a speaker change: {keys:?}");
    assert!((keys[0].x - (50.0 - base.w / 2.0)).abs() < 0.5);
}

#[test]
fn a_single_hand_wave_does_not_move_a_work_camera() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..10)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(if index == 4 { 0.85 } else { 0.5 }),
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
        Seconds::from_integer(5),
        1920,
        1080,
    );
    assert_eq!(
        keys.len(),
        1,
        "a one-sample wave is filtered, not followed: {keys:?}"
    );
}

#[test]
fn a_work_camera_slides_on_a_sustained_move_but_not_every_sample() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..20)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(if index < 5 { 0.3 } else { 0.7 }),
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
    assert!(
        keys.len() <= 3,
        "one hold and one slide, not one key per sample: {keys:?}"
    );
    assert!(
        keys.last().expect("tail").x > keys[0].x + 10.0,
        "a sustained move still reaches the subject: {keys:?}"
    );
    assert!(
        crop_effect_for(1920, 1080, keys, Some(Seconds::from_integer(24))).is_ok(),
        "the damped slide is a valid delivery effect"
    );
}

#[test]
fn an_explicit_motion_target_still_follows_the_changed_pixels() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..8)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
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
        Some(2),
        None,
        &[],
        crate::candidate::CropTarget::Motion,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!(
        (keys.last().expect("tail").x - (20.0 - base.w / 2.0)).abs() < 0.5,
        "--crop-target motion follows the changed pixels: {keys:?}"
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
fn a_work_lock_follows_the_action_when_the_locked_cluster_fades() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..12)
            .map(|index| {
                let right_phase = index < 6;
                Frame {
                    cam: Some(2),
                    t: Some(index as f64 * 0.5),
                    material_left: Some(Point {
                        x: Some(0.2),
                        y: Some(0.5),
                        frac: Some(if right_phase { 0.02 } else { 0.10 }),
                    }),
                    material_right: Some(Point {
                        x: Some(0.8),
                        y: Some(0.5),
                        frac: Some(if right_phase { 0.10 } else { 0.008 }),
                    }),
                    motion: Some(Point {
                        x: Some(if right_phase { 0.8 } else { 0.22 }),
                        y: Some(0.5),
                        frac: Some(if right_phase { 0.6 } else { 0.2 }),
                    }),
                    ..Frame::default()
                }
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
        Seconds::from_integer(6),
        1920,
        1080,
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!(
        keys.last().expect("tail").x < 20.0,
        "locked right while visible, then left when its material fades: {keys:?}"
    );
    assert!(
        (keys.last().expect("tail").x - (20.0 - base.w / 2.0)).abs() < 0.5,
        "the window follows the cluster nearest the action: {keys:?}"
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

#[test]
fn a_work_camera_holds_while_the_subject_stays_in_its_safe_zone() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..20)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(if index < 4 { 0.50 } else { 0.56 }),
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
        "drift inside the safe band does not pan: {keys:?}"
    );
    assert!((keys[0].x - (50.0 - base.w / 2.0)).abs() < 0.5);
}

#[test]
fn a_sustained_move_outside_the_safe_zone_still_follows() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..20)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(if index < 4 { 0.50 } else { 0.70 }),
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
    assert!(
        keys.len() <= 3,
        "one move, not one key per sample: {keys:?}"
    );
    assert!(keys.last().expect("tail").x > keys[0].x + 10.0);
}

#[test]
fn short_work_camera_oscillations_do_not_flap_the_crop() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..24)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(if (index / 4) % 2 == 0 { 0.25 } else { 0.75 }),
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
        Seconds::from_integer(12),
        1920,
        1080,
    );
    assert!(
        keys.len() <= 3,
        "one move despite the 2 s oscillation: {keys:?}"
    );
    let base = CropWindow::portrait_9x16(1920, 1080);
    assert!(
        (keys.last().expect("tail").x - (75.0 - base.w / 2.0)).abs() < 0.5,
        "the crop holds the first sustained side instead of flapping: {keys:?}"
    );
}

#[test]
fn a_sustained_reversal_still_follows_after_the_reversal_hold() {
    let mut frames = FrameSet::new();
    frames.insert(
        2,
        (0..28)
            .map(|index| Frame {
                cam: Some(2),
                t: Some(index as f64 * 0.5),
                material: Some(Point {
                    x: Some(match index {
                        0..=3 => 0.25,
                        4..=11 => 0.75,
                        _ => 0.25,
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
    assert!(keys.len() <= 5, "two sustained moves: {keys:?}");
    assert!(
        (keys.last().expect("tail").x - (25.0 - base.w / 2.0)).abs() < 0.5,
        "the reversal eventually reaches the left subject: {keys:?}"
    );
}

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
