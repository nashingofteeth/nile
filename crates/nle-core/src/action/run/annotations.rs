//! Annotation actions: add a source- or timeline-anchored note, remove one,
//! or mark one resolved.
//!
//! A timeline anchor is resolved to clip-relative source points here, while
//! the core still has the project: front-ends never need to build a
//! `ClipPoint` themselves.

use crate::annotation::{Anchor, AnnotationKind, ClipPoint};
use crate::edit::{EditError, History};
use crate::project::Project;
use crate::time::{Seconds, frame_of, grid_time};

use super::super::Outcome;

/// Add a source-anchored note or marker.
pub(super) fn add(
    project: &mut Project,
    history: &mut History,
    anchor: &Anchor,
    kind: &AnnotationKind,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let sequence = project.active_id();
    let id = history.add_annotation(project, sequence, kind.clone(), anchor.clone(), playhead)?;
    Ok(Outcome {
        desc: format!("added annotation #{id}"),
        changed: true,
        playhead: None,
    })
}

/// Add a note or marker at a timeline position (or a range ending at `to`).
#[allow(clippy::too_many_arguments)]
pub(super) fn add_at(
    project: &mut Project,
    history: &mut History,
    track: usize,
    at: f64,
    to: Option<f64>,
    kind: &AnnotationKind,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let sequence = project.active_id();
    let at = grid_time(project.fps.as_ref(), at);
    let (start, end) = match to {
        None => {
            let point = annotation_point_at(project, track, at, false)?;
            (point, point)
        }
        Some(to) => {
            let to = grid_time(project.fps.as_ref(), to);
            if to < at {
                return Err(EditError::AnnotationRange);
            }
            if to == at {
                let point = annotation_point_at(project, track, at, false)?;
                (point, point)
            } else {
                (
                    annotation_point_at(project, track, at, false)?,
                    annotation_point_at(project, track, to, true)?,
                )
            }
        }
    };
    let id = history.add_annotation(
        project,
        sequence,
        kind.clone(),
        Anchor::Timeline { start, end },
        playhead,
    )?;
    Ok(Outcome {
        desc: format!("added annotation #{id}"),
        changed: true,
        playhead: None,
    })
}

/// Add a point marker at an absolute sequence time. No clip is resolved, so
/// a marker can sit on a gap or a blend and survives the clip being deleted.
pub(super) fn add_sequence(
    project: &mut Project,
    history: &mut History,
    at: f64,
    kind: &AnnotationKind,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let sequence = project.active_id();
    let at = grid_time(project.fps.as_ref(), at);
    let id = history.add_annotation(
        project,
        sequence,
        kind.clone(),
        Anchor::Sequence { time: at },
        playhead,
    )?;
    Ok(Outcome {
        desc: format!("added annotation #{id}"),
        changed: true,
        playhead: None,
    })
}

/// Replace a note or marker's text.
pub(super) fn retitle(
    project: &mut Project,
    history: &mut History,
    id: u32,
    text: &str,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let sequence = project.active_id();
    let (desc, changed) = history.retitle_annotation(project, sequence, id, text, playhead)?;
    Ok(Outcome {
        desc,
        changed,
        playhead: None,
    })
}

/// Remove an annotation by id.
pub(super) fn remove(
    project: &mut Project,
    history: &mut History,
    id: u32,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let sequence = project.active_id();
    let desc = history.remove_annotation(project, sequence, id, playhead)?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Mark an annotation resolved.
pub(super) fn resolve(
    project: &mut Project,
    history: &mut History,
    id: u32,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let sequence = project.active_id();
    let (desc, changed) = history.resolve_annotation(project, sequence, id, playhead)?;
    Ok(Outcome {
        desc,
        changed,
        playhead: None,
    })
}

/// The clip point at `at` on `track`. `end` prefers the clip whose tail
/// sits exactly on `at` (a cut belongs to the left clip); otherwise the
/// segment under `at` must be a clip.
fn annotation_point_at(
    project: &Project,
    track: usize,
    at: Seconds,
    end: bool,
) -> Result<ClipPoint, EditError> {
    let track_ref = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    if end {
        let mut cursor = Seconds::from_integer(0);
        for segment in &track_ref.segments {
            cursor += segment.duration();
            if cursor == at
                && let crate::timeline::Segment::Clip(clip) = segment
            {
                return Ok(ClipPoint {
                    clip: clip.id,
                    source: clip.asset_out,
                });
            }
        }
    }
    let index = track_ref.index_at(at).ok_or(EditError::NoSegment)?;
    match &track_ref.segments[index] {
        crate::timeline::Segment::Clip(clip) => Ok(ClipPoint {
            clip: clip.id,
            source: clip.source_at(at - track_ref.start_of(index)),
        }),
        crate::timeline::Segment::Gap(_)
        | crate::timeline::Segment::Text(_)
        | crate::timeline::Segment::Adjustment(_)
        | crate::timeline::Segment::Sequence(_) => Err(EditError::NoClip),
        crate::timeline::Segment::Transition(_) => Err(EditError::AnnotationBlend),
    }
}
