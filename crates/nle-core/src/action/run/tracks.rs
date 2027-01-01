//! Track-level actions: purge stumps and remove a track, plus the gutter
//! label both front-ends and the notices share.
//!
//! These are whole-list edits. They are recorded through `History::edit_tracks`
//! so undo restores the exact track list (indices included), which is why they
//! live together rather than mixing into the segment-edit dispatch.

use crate::edit::{self, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, frame_of};
use crate::timeline::{Segment, TrackKind};

use super::super::Outcome;

/// Drop sub-frame stumps, clamp every clip to its media, and snap the
/// tracks onto the frame grid. Recorded as a whole-track-list change, so
/// undo restores exactly what the repair changed.
pub(super) fn purge_stumps(
    project: &mut Project,
    history: &mut History,
    track: Option<usize>,
    from: f64,
) -> Result<Outcome, EditError> {
    let fps = project.fps.ok_or(EditError::NoFps)?;
    let indices: Vec<usize> = match track {
        Some(n) => {
            if project.timeline.track(n).is_none() {
                return Err(EditError::TrackNotFound(n));
            }
            vec![n]
        }
        None => (0..project.timeline.tracks.len()).collect(),
    };
    let durations: std::collections::HashMap<u32, Seconds> = project
        .media
        .iter()
        .filter_map(|a| a.duration().map(|d| (a.id, d)))
        .collect();
    let playhead = frame_of(project.fps.as_ref(), from);
    // Repair each target track on a copy first: a clean project must not
    // record a `Change::Tracks` whose sides are identical. Compare the
    // repaired segments (not just the counts) so a bare grid snap, which no
    // counter reports, still records.
    let media = |id: u32| durations.get(&id).copied();
    let mut repairs: Vec<(usize, Vec<Segment>, usize, usize)> = Vec::new();
    for ti in &indices {
        let t = project
            .timeline
            .track(*ti)
            .ok_or(EditError::TrackNotFound(*ti))?;
        let mut clamped = t.clone();
        let adjusted = edit::clamp_to_media(&mut clamped, &media, fps).len();
        let (cleaned, dropped) = edit::purge_stumps(&clamped, fps);
        if cleaned != t.segments {
            repairs.push((*ti, cleaned, adjusted, dropped));
        }
    }
    if repairs.is_empty() {
        // Same backstop as `History::apply`'s empty batch: a no-op still
        // refuses a project that does not validate, but an open batch may
        // have a deferred annotation for a later retarget.
        edit::check_nested_target_bounds(project, project.active_id())?;
        if history.defers_annotations() {
            project.validate_without_annotations()?;
        } else {
            project.validate()?;
        }
        return Ok(Outcome {
            desc: "purged 0 sub-frame segment(s), adjusted 0 clip(s)".to_string(),
            changed: false,
            playhead: None,
        });
    }
    let (mut adjusted, mut dropped) = (0usize, 0usize);
    let desc = history.edit_tracks(project, playhead, |p| {
        for (ti, segments, a, d) in &repairs {
            p.timeline
                .track_mut(*ti)
                .ok_or(EditError::TrackNotFound(*ti))?
                .segments = segments.clone();
            adjusted += *a;
            dropped += *d;
        }
        Ok(format!(
            "purged {dropped} sub-frame segment(s), adjusted {adjusted} clip(s)"
        ))
    })?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Toggle one track's mute flag. A whole-list edit, so undo restores the
/// exact track list.
pub(super) fn track_mute(
    project: &mut Project,
    history: &mut History,
    track: usize,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let desc = history.edit_tracks(project, playhead, |p| {
        let label = track_label(p, track);
        let t = p
            .timeline
            .track_mut(track)
            .ok_or(EditError::TrackNotFound(track))?;
        t.muted = !t.muted;
        let muted = t.muted;
        Ok(format!(
            "{label} {}",
            if muted { "muted" } else { "unmuted" }
        ))
    })?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Set one track's base-ripple sync flag. A whole-list edit like mute; the
/// base video track's `off` is refused by `Project::validate`.
pub(super) fn track_sync(
    project: &mut Project,
    history: &mut History,
    track: usize,
    sync: bool,
    from: f64,
) -> Result<Outcome, EditError> {
    let current = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    if current.sync == sync {
        return Ok(Outcome {
            desc: format!(
                "{} already {}",
                track_label(project, track),
                if sync { "synced" } else { "sync off" }
            ),
            changed: false,
            playhead: None,
        });
    }
    let playhead = frame_of(project.fps.as_ref(), from);
    let desc = history.edit_tracks(project, playhead, |p| {
        let label = track_label(p, track);
        let t = p
            .timeline
            .track_mut(track)
            .ok_or(EditError::TrackNotFound(track))?;
        t.sync = sync;
        Ok(format!(
            "{label} {}",
            if sync { "synced" } else { "sync off" }
        ))
    })?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Remove a track and its clips. The whole track list is recorded, so the
/// shifted indices are what undo restores — `nile undo` brings the track
/// (and its clips) back.
pub(super) fn track_rm(
    project: &mut Project,
    history: &mut History,
    track: usize,
    from: f64,
) -> Result<Outcome, EditError> {
    let playhead = frame_of(project.fps.as_ref(), from);
    let desc = history.edit_tracks(project, playhead, |p| {
        let n = p.timeline.tracks.len();
        if track >= n {
            return Err(EditError::TrackNotFound(track));
        }
        let label = track_label(p, track);
        if p.timeline.tracks[track].kind == TrackKind::Video
            && p.timeline.video_tracks().count() <= 1
        {
            return Err(EditError::LastVideoTrack);
        }
        let removed = p.timeline.tracks.remove(track);
        let clips = removed
            .segments
            .iter()
            .filter(|s| matches!(s, Segment::Clip(_)))
            .count();
        Ok(if clips > 0 {
            format!("removed track {label} ({clips} clip(s) deleted)")
        } else {
            format!("removed track {label}")
        })
    })?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}

/// Short label for a track: `v1..` for video, `a1..` for audio, numbered
/// within their kind by stacking order (matches the TUI gutter).
pub fn track_label(project: &Project, ti: usize) -> String {
    let (mut v, mut a) = (0, 0);
    for (i, t) in project.timeline.tracks.iter().enumerate() {
        match t.kind {
            TrackKind::Video => v += 1,
            TrackKind::Audio => a += 1,
        }
        if i == ti {
            return match t.kind {
                TrackKind::Video => format!("v{v}"),
                TrackKind::Audio => format!("a{a}"),
            };
        }
    }
    "—".to_string()
}
