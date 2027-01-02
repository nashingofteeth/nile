//! The sequence switcher: a snapshot of the project's sequences, one row per
//! timeline, and the selected row's compact details.
//!
//! Opening and `r` rebuild the snapshot from the project; the panel never
//! holds a `&Sequence`, so the render and input paths cannot disagree about
//! which sequence is still there. The row text comes from the same formatter
//! `:sequence ls` uses, so the printed list and the panel cannot drift.

use nle_core::timeline::Segment as TimelineSegment;
use nle_core::{Sequence, SequenceOrigin};

use super::motion::{fmt_timecode, secs};
use super::state::{SequenceRow, SequencesState};
use super::{App, Mode};

/// Snapshot every sequence as a row, preselecting the active one.
pub(crate) fn open_sequences(app: &mut App) {
    let rows = rows(app);
    let active = app.project.active_id();
    let sel = rows
        .iter()
        .position(|row| row.id == active)
        .unwrap_or_default();
    let count = rows.len();
    app.mode = Mode::Sequences(SequencesState {
        rows,
        sel,
        query: None,
        goto: None,
    });
    app.set_message(&format!("sequences: {count}"));
}

/// Re-read the project and keep the selected sequence, clamped (`r`).
pub(crate) fn refresh_sequences(app: &mut App) {
    let rows = rows(app);
    let selected = selected_id(app);
    if let Mode::Sequences(state) = &mut app.mode {
        state.rows = rows;
        state.goto = None;
        let (pos, len) = {
            let visible = visible_rows(state);
            (
                selected.and_then(|id| visible.iter().position(|row| row.id == id)),
                visible.len(),
            )
        };
        state.sel = pos.unwrap_or(0).min(len.saturating_sub(1));
    }
}

/// The rows after the active `/` filter, in sorted order.
pub(crate) fn visible_rows(state: &SequencesState) -> Vec<&SequenceRow> {
    match &state.query {
        Some(query) => {
            let needle = query.to_lowercase();
            let id_needle = needle.trim_start_matches('#');
            state
                .rows
                .iter()
                .filter(|row| {
                    row.name.to_lowercase().contains(&needle)
                        || (!id_needle.is_empty() && row.id.to_string().contains(id_needle))
                })
                .collect()
        }
        None => state.rows.iter().collect(),
    }
}

/// Sorted by display name (case-insensitive, id tie-break); the id stays the
/// stable identity.
fn rows(app: &App) -> Vec<SequenceRow> {
    let active = app.project.active_id();
    app.project
        .sequences_by_name()
        .into_iter()
        .map(|sequence| SequenceRow {
            id: sequence.id,
            name: sequence.name.clone(),
            line: sequence_line(sequence, active),
            details: sequence_details(sequence),
        })
        .collect()
}

/// The row shared by `:sequence ls` and the switcher panel. `active` is the
/// project's active id, so the `*` marker stays in one place.
pub(crate) fn sequence_line(sequence: &Sequence, active: u32) -> String {
    let mark = if sequence.id == active { "*" } else { " " };
    let origin = match &sequence.origin {
        SequenceOrigin::Root => String::new(),
        SequenceOrigin::Derived { from, .. } => format!(" · from #{from}"),
    };
    let edits = if sequence.manual_edits > 0 {
        format!(" · {} manual edit(s)", sequence.manual_edits)
    } else {
        String::new()
    };
    let fit = if sequence.fit == nle_core::Fit::Stretch {
        String::new()
    } else {
        format!(" · fit {}", sequence.fit.label())
    };
    let sound = if sequence.audio_source == nle_core::AudioSource::Tracks {
        " · sound tracks".to_string()
    } else {
        String::new()
    };
    format!(
        "{mark}#{} {} · {}{origin}{edits}{fit}{sound}",
        sequence.id,
        sequence.name,
        sequence.export_preset.label()
    )
}

/// Two compact lines: origin/rate/canvas/sound, then material/duration/edits
/// and the sequence's stored playhead.
pub(crate) fn sequence_details(sequence: &Sequence) -> String {
    let origin = match &sequence.origin {
        SequenceOrigin::Root => "root".to_string(),
        SequenceOrigin::Derived { from, .. } => format!("derived from #{from}"),
    };
    let fps = sequence
        .fps
        .map(|fps| format!("{}/{} fps", fps.numer(), fps.denom()))
        .unwrap_or_else(|| "no fps".into());
    let video = sequence
        .video
        .as_ref()
        .map(|video| format!("{}×{}", video.width, video.height))
        .unwrap_or_else(|| "no size".into());
    let (mut clips, mut texts, mut adjustments) = (0usize, 0usize, 0usize);
    for segment in sequence
        .timeline
        .tracks
        .iter()
        .flat_map(|track| &track.segments)
    {
        match segment {
            TimelineSegment::Clip(_) => clips += 1,
            TimelineSegment::Text(_) => texts += 1,
            TimelineSegment::Adjustment(_) => adjustments += 1,
            _ => {}
        }
    }
    let mut material = format!("{clips} clip(s)");
    if texts > 0 {
        material += &format!(" + {texts} text");
    }
    if adjustments > 0 {
        material += &format!(" + {adjustments} adjustment");
    }
    let (nested, _) = crate::cmd::project::nested_spans(sequence);
    if nested > 0 {
        material += &format!(" + {nested} nested");
    }
    let duration = fmt_timecode(secs(&sequence.timeline.end()), sequence.fps.as_ref());
    let playhead = fmt_timecode(secs(&sequence.playhead), sequence.fps.as_ref());
    format!(
        "{origin} · {fps} · {video} · audio {}\n{material} · {duration} · {} manual edit(s) · playhead {playhead}",
        sequence.audio_source.label(),
        sequence.manual_edits
    )
}

/// The selected row, clamped to the snapshot.
pub(crate) fn sequences_sel(app: &App) -> Option<usize> {
    match &app.mode {
        Mode::Sequences(state) => {
            let len = visible_rows(state).len();
            Some(state.sel.min(len.saturating_sub(1)))
        }
        _ => None,
    }
}

/// The selected sequence id, if the visible snapshot has a row.
pub(crate) fn selected_id(app: &App) -> Option<u32> {
    let sel = sequences_sel(app)?;
    match &app.mode {
        Mode::Sequences(state) => visible_rows(state).get(sel).map(|row| row.id),
        _ => None,
    }
}

pub(crate) fn move_sel(app: &mut App, delta: isize) {
    let Some(sel) = sequences_sel(app) else {
        return;
    };
    let len = match &app.mode {
        Mode::Sequences(state) => visible_rows(state).len(),
        _ => return,
    };
    let next = (sel as isize + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
    set_sel(app, next);
}

pub(crate) fn set_sel(app: &mut App, sel: usize) {
    if let Mode::Sequences(state) = &mut app.mode {
        let len = visible_rows(state).len();
        state.sel = sel.min(len.saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::time::Seconds;
    use nle_core::timeline::{TextSegment, TextStyle};

    #[test]
    fn sequence_details_names_text_when_present() {
        let mut p = nle_core::Project::new();
        p.fps = Some(Seconds::from_integer(30));
        p.timeline.video_track_mut().unwrap().segments = vec![TimelineSegment::Text(TextSegment {
            id: 1,
            duration: Seconds::from_integer(1),
            text: "T".into(),
            style: TextStyle::default(),
        })];
        let details = sequence_details(p.active_sequence());
        assert!(details.contains("0 clip(s) + 1 text"), "{details}");
    }
}
