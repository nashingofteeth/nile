//! Angle-plan cleanup shared by single and composite clips: speaker-side
//! fallback and composite splice camera continuity.

use nle_core::{Project, secs_f64};

use crate::angles::AngleSpan;
use crate::candidate::{Candidate, SelectOptions};
use crate::error::Error;
use crate::frames::FrameSet;
use crate::plan::read_frames;
use crate::visual::{PerCam, read_per_cam};

/// Choose another covering camera when a non-contiguous composite splice
/// holds the same camera on both sides; the shorter adjacent span changes so
/// the splice reads as a cut, not a jumpcut on the same shot.
pub(crate) fn reconcile_splice(
    project: &Project,
    candidate: &Candidate,
    out: &mut [AngleSpan],
    boundary: usize,
    options: &SelectOptions,
    frames: &FrameSet,
    per_cam: &PerCam,
) {
    let previous = &out[boundary - 1];
    let next = &out[boundary];
    if previous.asset != next.asset {
        return;
    }
    let prev_len = secs_f64(&previous.end) - secs_f64(&previous.start);
    let next_len = secs_f64(&next.end) - secs_f64(&next.start);
    let index = if prev_len < next_len {
        boundary - 1
    } else {
        boundary
    };
    let span = out[index].clone();
    let mut span_candidate = candidate.clone();
    span_candidate.moments.clear();
    span_candidate.start = span.start;
    span_candidate.end = span.end;
    span_candidate.asset = span.asset;
    span_candidate.asset_name = span.asset_name.clone();
    let origin = crate::angles::session_part(project, &span_candidate).map(|(origin, _)| origin);
    let covering: std::collections::BTreeMap<u32, u32> =
        crate::judge::camera_assets(project, origin, &span_candidate, false)
            .into_iter()
            .filter(|(cam, asset)| {
                (options.judge_cams.is_empty() || options.judge_cams.contains(cam))
                    && (per_cam.is_empty()
                        || (per_cam.contains_key(cam) && crate::variety::cam_usable(per_cam, *cam)))
                    && project
                        .media
                        .iter()
                        .find(|media| media.id == *asset)
                        .and_then(|media| media.duration())
                        .is_some_and(|duration| duration >= span.end)
            })
            .collect();
    let mut candidates: Vec<(u32, u32)> = covering
        .iter()
        .filter(|(_, asset)| **asset != span.asset)
        .map(|(cam, asset)| (*cam, *asset))
        .collect();
    if candidates.is_empty() {
        return;
    }
    let visibility = |asset: u32| -> f64 {
        let Some(cam) = covering
            .iter()
            .find_map(|(cam, candidate)| (*candidate == asset).then_some(*cam))
        else {
            return 0.0;
        };
        let Some(rows) = frames.get(&cam) else {
            return 0.0;
        };
        let mut total = 0usize;
        let mut visible = 0usize;
        for row in rows {
            let Some(t) = row.t else { continue };
            if t < secs_f64(&span.start) || t > secs_f64(&span.end) {
                continue;
            }
            total += 1;
            let seen =
                row.vivid.as_ref().and_then(|point| point.x).is_some()
                    || row.subject.as_ref().and_then(|point| point.x).is_some()
                    || row.material.as_ref().is_some_and(|point| {
                        point.x.is_some() && point.frac.unwrap_or(0.0) >= 0.0015
                    })
                    || row.pale.as_ref().is_some_and(|point| {
                        point.x.is_some() && point.frac.unwrap_or(0.0) >= 0.006
                    });
            if seen {
                visible += 1;
            }
        }
        if total == 0 {
            0.0
        } else {
            visible as f64 / total as f64
        }
    };
    candidates.sort_by(|left, right| {
        let score = |(cam, asset): &(u32, u32)| {
            (
                visibility(*asset),
                u8::from(options.work_cams.contains(cam)),
            )
        };
        let a = score(left);
        let b = score(right);
        b.0.total_cmp(&a.0)
            .then(b.1.cmp(&a.1))
            .then(left.0.cmp(&right.0))
    });
    let (_, asset) = candidates[0];
    let name = project
        .media
        .iter()
        .find(|media| media.id == asset)
        .and_then(|media| media.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("asset {asset}"));
    out[index].asset = asset;
    out[index].asset_name = name;
}

/// Reconcile non-contiguous moment boundaries in an already-built composite
/// angle list using preloaded frames/scores.
pub(crate) fn reconcile_composite_splices_with(
    project: &Project,
    candidate: &Candidate,
    mut angles: Vec<AngleSpan>,
    options: &SelectOptions,
    frames: &FrameSet,
    per_cam: &PerCam,
) -> Vec<AngleSpan> {
    for pair in candidate.moments.windows(2) {
        let (previous_moment, next_moment) = (&pair[0], &pair[1]);
        if next_moment.start <= previous_moment.end {
            continue;
        }
        let boundary = angles
            .windows(2)
            .position(|pair| {
                pair[0].end == previous_moment.end && pair[1].start == next_moment.start
            })
            .map(|index| index + 1);
        if let Some(boundary) = boundary {
            reconcile_splice(
                project,
                candidate,
                &mut angles,
                boundary,
                options,
                frames,
                per_cam,
            );
        }
    }
    angles
}

/// Read the optional frames/scores and reconcile a composite's splices.
pub(crate) fn reconcile_composite_splices(
    project: &Project,
    candidate: &Candidate,
    angles: Vec<AngleSpan>,
    options: &SelectOptions,
) -> Result<Vec<AngleSpan>, Error> {
    let frames = match &options.frames {
        Some(path) => read_frames(path)?,
        None => FrameSet::new(),
    };
    let per_cam = match &options.per_cam {
        Some(path) => read_per_cam(path)?,
        None => PerCam::new(),
    };
    Ok(reconcile_composite_splices_with(
        project, candidate, angles, options, &frames, &per_cam,
    ))
}

/// Re-angle face-camera spans to visible work when the speaker-side map is
/// not confident: a 9:16 crop cannot show both hosts, and centering the wrong
/// seat is worse than showing the work camera.
pub(crate) fn reangle_face_without_seat(
    project: &Project,
    candidate: &Candidate,
    angles: Vec<AngleSpan>,
    options: &SelectOptions,
) -> Result<Vec<AngleSpan>, Error> {
    let frames = match &options.frames {
        Some(path) => read_frames(path)?,
        None => return Ok(angles),
    };
    if frames.is_empty() {
        return Ok(angles);
    }
    let mut out = angles;
    for span in &mut out {
        let mut span_candidate = candidate.clone();
        span_candidate.moments.clear();
        span_candidate.asset = span.asset;
        span_candidate.asset_name = span.asset_name.clone();
        span_candidate.start = span.start;
        span_candidate.end = span.end;
        let origin =
            crate::angles::session_part(project, &span_candidate).map(|(origin, _)| origin);
        let cams: std::collections::BTreeMap<u32, u32> =
            crate::judge::camera_assets(project, origin, &span_candidate, false)
                .into_iter()
                .filter(|(_, asset)| {
                    project
                        .media
                        .iter()
                        .find(|media| media.id == *asset)
                        .and_then(|media| media.duration())
                        .is_some_and(|duration| duration >= span.end)
                })
                .collect();
        let Some(cam) = cams
            .iter()
            .find_map(|(cam, asset)| (*asset == span.asset).then_some(*cam))
        else {
            continue;
        };
        if cam != options.face_cam {
            continue;
        }
        let Some(work_asset) = crate::judge::backstops::work_alternate(
            &frames,
            &cams,
            options.face_cam,
            options.work_cams,
            secs_f64(&span.start),
            secs_f64(&span.end),
        ) else {
            continue;
        };
        if work_asset == span.asset {
            continue;
        }
        let name = project
            .media
            .iter()
            .find(|media| media.id == work_asset)
            .and_then(|media| media.path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("asset {work_asset}"));
        span.asset = work_asset;
        span.asset_name = name;
    }
    let mut merged: Vec<AngleSpan> = Vec::with_capacity(out.len());
    for span in out {
        if let Some(last) = merged.last_mut()
            && last.asset == span.asset
            && last.end == span.start
        {
            last.end = span.end;
        } else {
            merged.push(span);
        }
    }
    Ok(merged)
}
