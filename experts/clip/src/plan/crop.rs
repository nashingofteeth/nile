//! Crop planning: subject-aware horizontal windows and keyed pans.
//!
//! The 9:16 window is fixed by the source aspect: a 16:9 source keeps a 31.6%
//! wide full-height window. What the planner chooses is where that window
//! sits. A subject-box analysis product gives per-frame face centres; each
//! half-second bucket votes for a window, and the resulting keys form a
//! smooth, frame-exact pan. No product (or no usable face) keeps the centre
//! crop, so this is additive rather than a new requirement.
//!
//! The port keeps clipgen's conservative rules: a face narrower than 4% of the
//! frame is an edge sliver, fewer than three samples is not evidence, and a
//! wide horizontal spread means several people, where no side hint means
//! centre. [`CropWindow::for_aspect`] is the one window rule: a target
//! narrower than the source keeps the full height and crops width (the 9:16
//! portrait window); a target wider than the source keeps the full width and
//! crops height (a 4:3 source reframed to 16:9, including a vertical source).
//! Only the pan is horizontal; a height window is still placed by `y`.

use std::collections::BTreeMap;

use nle_core::Seconds;
use nle_core::analysis::{AnalysisProduct, ProductResult};
#[cfg(test)]
use nle_core::analysis::{
    AnalyzerInfo, BoxRect, DetectedBox, FrameBoxes, PRODUCT_VERSION, ProductSample, SampleGrid,
    SourceSignature, SubjectKey,
};
use nle_core::timeline::{CropKey, Ease};

use crate::speakers::Side;

/// A face smaller than this fraction of the frame width is a sliver.
pub const MIN_FACE_W: f64 = 0.04;
/// Fewer samples than this is not evidence for a crop move.
pub const MIN_SAMPLES: usize = 3;
/// A horizontal spread wider than this means several people.
pub const MULTI_SPREAD: f64 = 0.12;
/// One crop vote per half second.
fn key_step() -> Seconds {
    Seconds::new(1, 2)
}

/// The fixed 9:16 window, in percentages of the source picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropWindow {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl CropWindow {
    /// The centre window for a source of `width`×`height` whose picture has
    /// the target aspect. Cropping one axis keeps the other at full size, so
    /// a wide source keeps its native height and a vertical source keeps its
    /// native width (the vertical reframe).
    pub fn for_aspect(width: u32, height: u32, target: f64) -> Self {
        let source = f64::from(width) / f64::from(height);
        let (kept, dimension) = if source > target {
            ((target / source * 100.0).clamp(0.0, 100.0), width)
        } else {
            ((source / target * 100.0).clamp(0.0, 100.0), height)
        };
        // A centred window leaves `offset` on each side. Below half a source
        // pixel the difference cannot be seen: keep the whole picture and do
        // not make the clip keyed for a rounding-level aspect match.
        let offset = (100.0 - kept) / 2.0;
        if offset <= 50.0 / f64::from(dimension.max(1)) {
            return Self {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            };
        }
        if source > target {
            Self {
                x: offset,
                y: 0.0,
                w: kept,
                h: 100.0,
            }
        } else {
            Self {
                x: 0.0,
                y: offset,
                w: 100.0,
                h: kept,
            }
        }
    }

    /// The centre 9:16 window for a source of `width`×`height`.
    pub fn portrait_9x16(width: u32, height: u32) -> Self {
        Self::for_aspect(width, height, 9.0 / 16.0)
    }

    /// The window already is the whole picture, so a crop would be a no-op.
    pub fn is_full(&self) -> bool {
        self.x == 0.0 && self.y == 0.0 && self.w == 100.0 && self.h == 100.0
    }
}

/// One detected face, normalized to the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    /// Centre x, 0..1.
    pub x: f64,
    /// Box width, 0..1.
    pub w: f64,
}

/// Why a crop x was chosen, for the intent/report audit trail.
#[derive(Debug, Clone, PartialEq)]
pub struct CropChoice {
    /// Left edge, percent of source width.
    pub x: f64,
    /// Human-facing reason.
    pub basis: String,
}

/// Choose the window's left edge from face samples, clamped in-frame.
pub fn pick_crop_x(faces: &[Face], side: Option<&str>, window_w: f64) -> CropChoice {
    choose_crop_x(faces, side, window_w, MIN_SAMPLES)
}

fn choose_crop_x(
    faces: &[Face],
    side: Option<&str>,
    window_w: f64,
    min_samples: usize,
) -> CropChoice {
    let centre = (100.0 - window_w) / 2.0;
    let faces: Vec<Face> = faces
        .iter()
        .copied()
        .filter(|face| face.x.is_finite() && face.w >= MIN_FACE_W)
        .collect();
    if faces.is_empty() {
        return CropChoice {
            x: window_x(centre, window_w),
            basis: "no faces detected -> center".into(),
        };
    }
    if faces.len() < min_samples {
        return CropChoice {
            x: window_x(centre, window_w),
            basis: format!(
                "only {} valid face sample(s) (need {min_samples}) -> center",
                faces.len()
            ),
        };
    }
    let mut xs: Vec<f64> = faces.iter().map(|face| face.x).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    let spread = xs[xs.len() - 1] - xs[0];
    let multi = spread > MULTI_SPREAD;
    let side = side.map(str::to_ascii_lowercase);
    if multi && side.as_deref().is_none_or(|side| side == "center") {
        return CropChoice {
            x: round_tenth(centre),
            basis: format!("multiple people (spread {spread:.2}), no side hint -> center"),
        };
    }
    let k = if multi {
        ((xs.len() as f64 * 0.25).round() as usize).max(1)
    } else {
        xs.len()
    };
    let chosen = if multi && side.as_deref() == Some("left") {
        &xs[..k]
    } else {
        &xs[xs.len() - k..]
    };
    let mean = chosen.iter().sum::<f64>() / chosen.len() as f64;
    let x = (mean * 100.0 - window_w / 2.0).clamp(0.0, 100.0 - window_w);
    CropChoice {
        x: window_x(x, window_w),
        basis: format!(
            "face x={mean:.2} (side: {})",
            side.as_deref().unwrap_or("n/a")
        ),
    }
}

/// Build the keyed crop for `[start,end)` from a subject-box product.
///
/// Returns an empty list when the product is not subject boxes or no usable
/// face falls inside the window; the caller then keeps the static crop.
pub fn crop_keys(
    product: &AnalysisProduct,
    start: Seconds,
    end: Seconds,
    base: CropWindow,
) -> Vec<CropKey> {
    crop_keys_with_side(product, start, end, base, None)
}

/// Build the keyed crop, steering a multi-person frame to `side`.
pub fn crop_keys_with_side(
    product: &AnalysisProduct,
    start: Seconds,
    end: Seconds,
    base: CropWindow,
    side: Option<Side>,
) -> Vec<CropKey> {
    if product.validate().is_err() {
        return Vec::new();
    }
    let ProductResult::SubjectBoxes { grid, frames, .. } = &product.result else {
        return Vec::new();
    };
    if end <= start || base.w <= 0.0 || grid.fps <= Seconds::from_integer(0) {
        return Vec::new();
    }
    let duration = end - start;
    let mut buckets: BTreeMap<i64, (usize, Vec<Face>)> = BTreeMap::new();
    for frame in frames {
        let Ok(index) = i64::try_from(frame.index) else {
            continue;
        };
        let Some(offset) = nle_core::time::checked_div(&Seconds::new(index, 1), &grid.fps) else {
            continue;
        };
        let Some(at) = checked_add(grid.start, offset) else {
            continue;
        };
        if at < start || at >= end {
            continue;
        }
        let Some(bucket) = bucket_of(at - start) else {
            continue;
        };
        let mut faces = Vec::new();
        for detected in &frame.boxes {
            if detected.subject.label != "face" {
                continue;
            }
            let rect = detected.rect;
            let x = (f64::from(rect.x) + f64::from(rect.w) / 2.0) / 1_000_000.0;
            let w = f64::from(rect.w) / 1_000_000.0;
            if w >= MIN_FACE_W {
                faces.push(Face { x, w });
            }
        }
        if !faces.is_empty() {
            let entry = buckets.entry(bucket).or_insert((0, Vec::new()));
            entry.0 += 1;
            entry.1.extend(faces);
        }
    }
    // The sample floor is frames, not boxes: one frame with three detections
    // is not three samples, and a low-rate product must not silently centre.
    let frames_with_faces: usize = buckets.values().map(|(frames, _)| *frames).sum();
    if frames_with_faces < MIN_SAMPLES {
        return Vec::new();
    }
    let mut keys: Vec<CropKey> = Vec::new();
    for (bucket, (_, faces)) in buckets {
        let at = key_step() * Seconds::from_integer(bucket);
        if at < Seconds::from_integer(0) || at >= duration {
            continue;
        }
        let hint = side
            .filter(|side| matches!(side, Side::Left | Side::Right))
            .map(Side::as_str);
        let choice = choose_crop_x(&faces, hint, base.w, 1);
        keys.push(CropKey {
            at,
            x: choice.x,
            y: base.y,
            w: base.w,
            h: base.h,
            ease: Ease::Smoothstep,
        });
    }
    if let Some(first) = keys.first()
        && first.at > Seconds::from_integer(0)
    {
        let mut head = first.clone();
        head.at = Seconds::from_integer(0);
        keys.insert(0, head);
    }
    // Drop consecutive samples that do not move enough to be visible; this is
    // the same jitter guard `mergeCropJitter` applies before rendering.
    let mut merged: Vec<CropKey> = Vec::new();
    for key in keys {
        if let Some(previous) = merged.last()
            && (key.x - previous.x).abs() < 1.0
        {
            continue;
        }
        merged.push(key);
    }
    merged
}

fn round_tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn window_x(value: f64, window_w: f64) -> f64 {
    round_tenth(value).clamp(0.0, (100.0 - window_w).max(0.0))
}

fn checked_add(a: Seconds, b: Seconds) -> Option<Seconds> {
    let n = i128::from(*a.numer()) * i128::from(*b.denom())
        + i128::from(*b.numer()) * i128::from(*a.denom());
    let d = i128::from(*a.denom()) * i128::from(*b.denom());
    if d == 0 {
        return None;
    }
    let g = gcd(n.abs(), d.abs());
    let n = i64::try_from(n / g).ok()?;
    let d = i64::try_from(d / g).ok()?;
    Some(Seconds::new(n, d))
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// Floor `t / step` in exact rationals; `None` when the ratio overflows.
fn bucket_of(t: Seconds) -> Option<i64> {
    let num = i128::from(*t.numer()) * i128::from(*key_step().denom());
    let den = i128::from(*t.denom()) * i128::from(*key_step().numer());
    if den == 0 {
        return None;
    }
    i64::try_from(num.div_euclid(den)).ok()
}

#[cfg(test)]
pub(crate) fn test_product(faces: &[(f64, f64)]) -> AnalysisProduct {
    product(faces)
}

#[cfg(test)]
fn product(faces: &[(f64, f64)]) -> AnalysisProduct {
    let grid = SampleGrid {
        start: Seconds::from_integer(0),
        fps: Seconds::from_integer(10),
        width: 640,
        height: 360,
    };
    let frames = (0..10)
        .map(|index| FrameBoxes {
            index,
            boxes: faces
                .iter()
                .map(|(x, w)| DetectedBox {
                    subject: SubjectKey {
                        label: "face".into(),
                        id: None,
                    },
                    rect: BoxRect {
                        x: ((x - w / 2.0) * 1_000_000.0) as u32,
                        y: 100_000,
                        w: (w * 1_000_000.0) as u32,
                        h: 100_000,
                    },
                    confidence_milli: 900,
                })
                .collect(),
        })
        .collect();
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "fixture".into(),
            version: 1,
        },
        sample: ProductSample {
            version: nle_core::analysis::SAMPLE_VERSION,
            key: "0".repeat(16),
            params: "0".repeat(16),
            source: SourceSignature {
                source: "/tmp/cam_a.mp4".into(),
                source_arg: "/tmp/cam_a.mp4".into(),
                source_size: 1,
                source_mtime_secs: 0,
                source_mtime_nanos: 0,
            },
        },
        result: ProductResult::SubjectBoxes {
            grid,
            labels: vec!["face".into()],
            floor_milli: 500,
            frames,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f64, w: f64) -> Face {
        Face { x, w }
    }

    #[test]
    fn the_portrait_window_matches_the_source_aspect() {
        let wide = CropWindow::portrait_9x16(1920, 1080);
        assert!((wide.w - 31.640_625).abs() < 0.001, "{wide:?}");
        assert!((wide.x - 34.179_687_5).abs() < 0.001);
        let tall = CropWindow::portrait_9x16(1080, 1920);
        assert!((tall.h - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a_vertical_source_keeps_its_width_and_crops_height() {
        let landscape = 16.0 / 9.0;
        let vertical = CropWindow::for_aspect(1080, 1920, landscape);
        assert!((vertical.w - 100.0).abs() < f64::EPSILON, "{vertical:?}");
        assert!((vertical.h - 31.640_625).abs() < 0.001, "{vertical:?}");
        assert!((vertical.y - 34.179_687_5).abs() < 0.001, "{vertical:?}");
        assert!(!vertical.is_full());

        // A source already at the target aspect is the whole picture.
        let same = CropWindow::for_aspect(1920, 1080, landscape);
        assert!(same.is_full(), "{same:?}");

        // A wide source into a portrait target keeps its height.
        let portrait = CropWindow::for_aspect(1920, 1080, 9.0 / 16.0);
        assert_eq!(portrait, CropWindow::portrait_9x16(1920, 1080));
        assert!((portrait.h - 100.0).abs() < f64::EPSILON, "{portrait:?}");
    }

    #[test]
    fn a_sub_pixel_aspect_match_stays_full() {
        // 1366x768 into 1280x720 loses 0.67 px of width, 0.33 px per side:
        // below half a source pixel, so it is the same picture.
        let sub_pixel = CropWindow::for_aspect(1366, 768, 1280.0 / 720.0);
        assert!(sub_pixel.is_full(), "{sub_pixel:?}");
        assert!(
            crate::crop_plan::reframe_effect(1366, 768, 1280.0 / 720.0).is_none(),
            "a sub-pixel match must not make the clip keyed"
        );

        // A 2 px height crop is 1 px per side, over the half-pixel line: it
        // stays a real window (the boundary the tolerance is chosen for).
        let two_px = CropWindow::for_aspect(1920, 1082, 16.0 / 9.0);
        assert!(!two_px.is_full(), "{two_px:?}");
        assert!((two_px.h - 99.815_2).abs() < 0.001, "{two_px:?}");

        // A genuinely different aspect is cropped.
        let four_by_three = CropWindow::for_aspect(640, 480, 16.0 / 9.0);
        assert!(!four_by_three.is_full(), "{four_by_three:?}");
        assert!((four_by_three.h - 75.0).abs() < 0.001, "{four_by_three:?}");
    }

    #[test]
    fn no_or_too_few_faces_stay_centered() {
        let window = CropWindow::portrait_9x16(1920, 1080);
        let center = (100.0 - window.w) / 2.0;
        assert!((pick_crop_x(&[], None, window.w).x - round_tenth(center)).abs() < 0.01);
        let few = [face(0.1, 0.1), face(0.1, 0.1)];
        assert!((pick_crop_x(&few, Some("left"), window.w).x - round_tenth(center)).abs() < 0.01);
    }

    #[test]
    fn a_single_face_moves_the_window_and_clamps_at_the_edge() {
        let window = CropWindow::portrait_9x16(1920, 1080);
        let faces = [face(0.02, 0.1), face(0.02, 0.1), face(0.02, 0.1)];
        let left = pick_crop_x(&faces, None, window.w);
        assert_eq!(left.x, 0.0);
        assert!(left.basis.contains("face x=0.02"));
        let faces = [face(0.98, 0.1), face(0.98, 0.1), face(0.98, 0.1)];
        assert_eq!(pick_crop_x(&faces, None, window.w).x, 100.0 - window.w);
    }

    #[test]
    fn a_wide_spread_needs_a_side_hint() {
        let window = CropWindow::portrait_9x16(1920, 1080);
        let faces = [
            face(0.2, 0.1),
            face(0.2, 0.1),
            face(0.8, 0.1),
            face(0.8, 0.1),
        ];
        let center = pick_crop_x(&faces, None, window.w);
        assert!(center.basis.contains("multiple people"));
        let left = pick_crop_x(&faces, Some("left"), window.w);
        assert!(left.x < center.x, "{left:?} vs {center:?}");
        let right = pick_crop_x(&faces, Some("right"), window.w);
        assert!(right.x > center.x, "{right:?} vs {center:?}");
    }

    #[test]
    fn subject_boxes_become_half_second_keys() {
        let keys = crop_keys(
            &product(&[(0.2, 0.1)]),
            Seconds::from_integer(0),
            Seconds::from_integer(5),
            CropWindow::portrait_9x16(1920, 1080),
        );
        assert!(!keys.is_empty());
        assert_eq!(keys[0].at, Seconds::from_integer(0));
        assert!(keys.windows(2).all(|pair| pair[0].at < pair[1].at));
        assert!(keys.iter().all(|key| key.at < Seconds::from_integer(5)));
        assert!(keys[0].x < 34.2, "a left face moves the window left");
    }

    #[test]
    fn a_speaker_side_steers_the_window_between_two_people() {
        let window = CropWindow::portrait_9x16(1920, 1080);
        let product = product(&[(0.2, 0.08), (0.8, 0.08)]);
        let start = Seconds::from_integer(0);
        let end = Seconds::from_integer(5);
        let centre = crop_keys(&product, start, end, window);
        let left = crop_keys_with_side(&product, start, end, window, Some(Side::Left));
        let right = crop_keys_with_side(&product, start, end, window, Some(Side::Right));
        assert!(centre[0].x > 34.0 && centre[0].x < 35.0, "{centre:?}");
        assert!(left[0].x < centre[0].x, "{left:?} vs {centre:?}");
        assert!(right[0].x > centre[0].x, "{right:?} vs {centre:?}");
    }

    #[test]
    fn a_right_edge_face_stays_inside_the_window() {
        let window = CropWindow::portrait_9x16(1920, 1080);
        let keys = crop_keys(
            &product(&[(0.94, 0.08)]),
            Seconds::from_integer(0),
            Seconds::from_integer(5),
            window,
        );
        assert!(!keys.is_empty());
        for key in &keys {
            assert!(
                key.x + key.w <= 100.0 + f64::EPSILON,
                "key leaves the frame: {key:?}"
            );
            let effect = nle_core::timeline::Effect::Crop {
                x: key.x,
                y: key.y,
                w: key.w,
                h: key.h,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            };
            assert_eq!(effect.validation_error(), None, "{key:?}");
        }
    }

    #[test]
    fn a_low_rate_product_still_pans_but_one_frame_is_not_enough() {
        let mut slow = product(&[(0.2, 0.1)]);
        if let ProductResult::SubjectBoxes { grid, .. } = &mut slow.result {
            grid.fps = Seconds::from_integer(2);
        }
        assert!(
            !crop_keys(
                &slow,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty(),
            "ten 2 fps frames cover the floor even with one per half-second"
        );

        let mut one_frame = product(&[(0.2, 0.1)]);
        if let ProductResult::SubjectBoxes { frames, .. } = &mut one_frame.result {
            frames.truncate(1);
            frames[0].boxes = vec![frames[0].boxes[0].clone(); 3];
        }
        assert!(
            crop_keys(
                &one_frame,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty(),
            "three boxes in one frame are one sample"
        );

        let mut invalid = product(&[(0.2, 0.1)]);
        if let ProductResult::SubjectBoxes { grid, .. } = &mut invalid.result {
            grid.fps = Seconds::from_integer(0);
        }
        assert!(
            crop_keys(
                &invalid,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty(),
            "an invalid product must not panic or produce keys"
        );
    }

    #[test]
    fn sliver_frames_do_not_satisfy_the_sample_floor() {
        let mut product = product(&[(0.5, 0.01)]);
        assert!(
            crop_keys(
                &product,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty(),
            "three 1%-wide boxes are not usable face samples"
        );
        product.result = ProductResult::MeanLuma {
            luma_milli: vec![1],
        };
        assert!(
            crop_keys(
                &product,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty()
        );
    }

    #[test]
    fn a_product_without_faces_keeps_the_static_crop() {
        let mut product = product(&[]);
        assert!(
            crop_keys(
                &product,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty()
        );
        product.result = ProductResult::MeanLuma {
            luma_milli: vec![1],
        };
        assert!(
            crop_keys(
                &product,
                Seconds::from_integer(0),
                Seconds::from_integer(5),
                CropWindow::portrait_9x16(1920, 1080)
            )
            .is_empty()
        );
    }
}
