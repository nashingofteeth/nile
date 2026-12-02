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
//! centre. Vertical reframing is not ported yet; the full-height window keeps
//! native 1080p.

use std::collections::BTreeMap;

use nle_core::analysis::{AnalysisProduct, ProductResult};
use nle_core::timeline::{CropKey, Ease};
use nle_core::{Seconds, secs_f64};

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
    /// The centre window for a source of `width`×`height`.
    pub fn portrait_9x16(width: u32, height: u32) -> Self {
        let source = width as f64 / height as f64;
        let target = 9.0 / 16.0;
        if source > target {
            let kept = target / source * 100.0;
            Self {
                x: (100.0 - kept) / 2.0,
                y: 0.0,
                w: kept,
                h: 100.0,
            }
        } else {
            let kept = source / target * 100.0;
            Self {
                x: 0.0,
                y: (100.0 - kept) / 2.0,
                w: 100.0,
                h: kept,
            }
        }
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
    let centre = (100.0 - window_w) / 2.0;
    let faces: Vec<Face> = faces
        .iter()
        .copied()
        .filter(|face| face.x.is_finite() && face.w >= MIN_FACE_W)
        .collect();
    if faces.is_empty() {
        return CropChoice {
            x: round_tenth(centre),
            basis: "no faces detected -> center".into(),
        };
    }
    if faces.len() < MIN_SAMPLES {
        return CropChoice {
            x: round_tenth(centre),
            basis: format!(
                "only {} valid face sample(s) (need {MIN_SAMPLES}) -> center",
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
        x: round_tenth(x),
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
    let ProductResult::SubjectBoxes { grid, frames, .. } = &product.result else {
        return Vec::new();
    };
    if end <= start || base.w <= 0.0 {
        return Vec::new();
    }
    let mut buckets: BTreeMap<i64, Vec<Face>> = BTreeMap::new();
    for frame in frames {
        let Ok(index) = i64::try_from(frame.index) else {
            continue;
        };
        let at = grid.start + Seconds::new(index, 1) / grid.fps;
        if at < start || at >= end {
            continue;
        }
        let bucket = ((secs_f64(&(at - start)) / secs_f64(&key_step())).floor()) as i64;
        for detected in &frame.boxes {
            if detected.subject.label != "face" {
                continue;
            }
            let rect = detected.rect;
            let x = (f64::from(rect.x) + f64::from(rect.w) / 2.0) / 1_000_000.0;
            let w = f64::from(rect.w) / 1_000_000.0;
            buckets.entry(bucket).or_default().push(Face { x, w });
        }
    }
    let duration = end - start;
    let mut keys: Vec<CropKey> = Vec::new();
    for (bucket, faces) in buckets {
        let at = key_step() * Seconds::from_integer(bucket);
        if at >= duration {
            break;
        }
        let choice = pick_crop_x(&faces, None, base.w);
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

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::analysis::{
        AnalyzerInfo, BoxRect, DetectedBox, FrameBoxes, PRODUCT_VERSION, ProductSample, SampleGrid,
        SourceSignature, SubjectKey,
    };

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
        assert_eq!(
            pick_crop_x(&faces, None, window.w).x,
            round_tenth(100.0 - window.w)
        );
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
                    source: "cam_a.mp4".into(),
                    source_arg: "cam_a.mp4".into(),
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
