//! Overlay camera pins and avoid-cam rules on a finished angle plan.

use std::collections::BTreeMap;

use nle_core::{Project, secs_f64};

use crate::angles::AngleSpan;
use crate::candidate::Candidate;
use crate::judge::camera_assets;
use crate::pins::{Corrections, Pin};

fn grid(project: &Project, value: f64) -> f64 {
    match project.fps {
        Some(fps) => secs_f64(&nle_core::grid_time(Some(&fps), value)),
        None => value,
    }
}

fn asset_name(project: &Project, asset: u32) -> String {
    project
        .media
        .iter()
        .find(|media| media.id == asset)
        .and_then(|media| media.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("asset {asset}"))
}

pub(crate) fn apply(
    project: &Project,
    candidate: &Candidate,
    spans: &[AngleSpan],
    corrections: &Corrections,
) -> Vec<AngleSpan> {
    if spans.is_empty() {
        return spans.to_vec();
    }
    let start = secs_f64(&candidate.start);
    let end = secs_f64(&candidate.end);
    let origin = crate::angles::session_part(project, candidate).map(|(origin, _)| origin);
    let cams = camera_assets(project, origin, candidate, true);
    let cam_of: BTreeMap<u32, u32> = cams.iter().map(|(cam, asset)| (*asset, *cam)).collect();
    let active = (!project.sequences.is_empty()).then(|| project.active_id());
    let pins: Vec<&Pin> = corrections
        .pins
        .iter()
        .filter(|pin| crate::pins::sequence_applies(project, active, pin.sequence))
        .collect();
    let avoid: Vec<u32> = corrections
        .avoid
        .iter()
        .filter(|rule| crate::pins::sequence_applies(project, active, rule.sequence))
        .map(|rule| rule.cam)
        .collect();
    if pins.is_empty() && avoid.is_empty() {
        return spans.to_vec();
    }

    // Boundaries: the plan's own edges plus every pin start inside the clip.
    let mut times: Vec<f64> = spans
        .iter()
        .flat_map(|span| [secs_f64(&span.start), secs_f64(&span.end)])
        .chain(pins.iter().flat_map(|pin| [pin.start, pin.end]))
        .filter(|time| *time > start && *time < end)
        .collect();
    times.push(start);
    times.push(end);
    times.sort_by(f64::total_cmp);
    times.dedup_by(|left, right| grid(project, *left) == grid(project, *right));

    let mut out: Vec<(f64, f64, u32)> = Vec::new();
    for pair in times.windows(2) {
        let a = grid(project, pair[0]);
        let b = grid(project, pair[1]);
        if b <= a {
            continue;
        }
        let mid = (a + b) / 2.0;
        let Some(base) = spans
            .iter()
            .find(|span| mid >= secs_f64(&span.start) && mid < secs_f64(&span.end))
        else {
            continue;
        };
        let mut asset = base.asset;
        let pinned = pins
            .iter()
            .rev()
            .find(|pin| mid >= pin.start && mid < pin.end);
        if let Some(pin) = pinned {
            if let Some(id) = cams.get(&pin.cam) {
                asset = *id;
            }
        } else if cam_of
            .get(&base.asset)
            .is_some_and(|cam| avoid.contains(cam))
        {
            // A note asked to stay off this camera: take the first covering
            // camera that is not excluded.
            if let Some((_, id)) = cams.iter().find(|(cam, _)| !avoid.contains(cam)) {
                asset = *id;
            }
        }
        match out.last_mut() {
            Some(last) if last.2 == asset && (last.1 - a).abs() < 1e-9 => last.1 = b,
            _ => out.push((a, b, asset)),
        }
    }

    out.into_iter()
        .filter_map(|(a, b, asset)| {
            let start = nle_core::grid_time(project.fps.as_ref(), a);
            let end = nle_core::grid_time(project.fps.as_ref(), b);
            (end > start).then_some(AngleSpan {
                asset,
                asset_name: asset_name(project, asset),
                start,
                end,
            })
        })
        .collect()
}
