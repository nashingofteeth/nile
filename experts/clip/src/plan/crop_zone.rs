//! Balanced work-zone target for work-camera crop pans.
//!
//! Warm `material` clusters are hands/forearms, not the subject: a near hand
//! can cover far more pixels than the workpiece and drag a crop onto itself.
//! Each active hand cluster therefore gets one vote regardless of area, a
//! substantial saturated work object (`vivid`) also votes once, and pale
//! material is only a fallback when no hand or vivid work is visible. The
//! mean of those centres keeps the framing on the work between the hands
//! instead of snapping onto the biggest moving cluster.

use crate::frames::{Frame, Point};

/// A hand cluster must cover this share of the frame to vote.
const WORK_SIDE_MIN_FRAC: f64 = 0.005;
/// A saturated work object must cover this share to vote (a speck is noise).
const WORK_VIVID_MIN_FRAC: f64 = 0.03;
/// Pale material is a fallback only when it covers this share.
const WORK_PALE_MIN_FRAC: f64 = 0.006;
/// Aggregate material fallback when side clusters are unavailable.
const WORK_MATERIAL_MIN_FRAC: f64 = 0.006;

fn point_x(point: Option<&Point>, min_frac: f64) -> Option<f64> {
    let point = point?;
    let x = point.x.filter(|value| value.is_finite())?;
    let frac = point.frac.unwrap_or(1.0);
    (frac.is_finite() && frac >= min_frac).then_some(x.clamp(0.0, 1.0))
}

/// The balanced work-zone centre for one sampled frame, 0..1.
pub(crate) fn work_zone_x(row: &Frame) -> Option<f64> {
    let left = point_x(row.material_left.as_ref(), WORK_SIDE_MIN_FRAC);
    let right = point_x(row.material_right.as_ref(), WORK_SIDE_MIN_FRAC);
    let mut centres = Vec::with_capacity(3);
    if let Some(x) = left {
        centres.push(x);
    }
    if let Some(x) = right {
        centres.push(x);
    }
    if centres.is_empty()
        && let Some(x) = point_x(row.material.as_ref(), WORK_MATERIAL_MIN_FRAC)
    {
        centres.push(x);
    }
    if let Some(x) = point_x(row.vivid.as_ref(), WORK_VIVID_MIN_FRAC) {
        centres.push(x);
    }
    if centres.is_empty() {
        return point_x(row.pale.as_ref(), WORK_PALE_MIN_FRAC);
    }
    Some(centres.iter().sum::<f64>() / centres.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f64, frac: f64) -> Point {
        Point {
            x: Some(x),
            y: Some(0.5),
            frac: Some(frac),
        }
    }

    #[test]
    fn two_hand_clusters_share_one_vote_each() {
        let row = Frame {
            material_left: Some(point(0.2, 0.02)),
            material_right: Some(point(0.8, 0.20)),
            material: Some(point(0.8, 0.22)),
            ..Frame::default()
        };
        let x = work_zone_x(&row).expect("zone");
        assert!((x - 0.5).abs() < 1e-9, "large hand must not outvote: {x}");
    }

    #[test]
    fn vivid_work_and_hands_form_a_balanced_zone() {
        let row = Frame {
            material_left: Some(point(0.45, 0.02)),
            material_right: Some(point(0.75, 0.10)),
            vivid: Some(point(0.15, 0.15)),
            pale: Some(point(0.6, 0.02)),
            ..Frame::default()
        };
        let x = work_zone_x(&row).expect("zone");
        assert!((x - 0.45).abs() < 1e-9, "work zone: {x}");
    }

    #[test]
    fn hand_material_outranks_pale_but_pale_is_a_fallback() {
        let mixed = Frame {
            material: Some(point(0.2, 0.2)),
            pale: Some(point(0.8, 0.05)),
            ..Frame::default()
        };
        assert_eq!(work_zone_x(&mixed), Some(0.2));
        let pale_only = Frame {
            pale: Some(point(0.8, 0.05)),
            ..Frame::default()
        };
        assert_eq!(work_zone_x(&pale_only), Some(0.8));
    }

    #[test]
    fn vivid_specks_and_tiny_side_clusters_are_ignored() {
        let row = Frame {
            material_left: Some(point(0.2, 0.001)),
            material_right: Some(point(0.7, 0.02)),
            vivid: Some(point(0.95, 0.02)),
            ..Frame::default()
        };
        assert_eq!(work_zone_x(&row), Some(0.7));
    }
}
