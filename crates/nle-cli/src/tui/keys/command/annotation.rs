//! `:note` and `:annotation ls|check` — notes are actions, the queries are
//! front-end commands.

use std::path::PathBuf;

use nle_core::action::{self, Action};
use nle_core::timeline::Segment;

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::{App, CheckMark, persist_playhead, secs};

/// `:note TEXT` — a note on the clip under the playhead, anchored to its
/// source time (so later edits cannot move it).
pub(super) fn note_command(app: &mut App, player: &dyn Mpv, cmd: &str) -> Option<String> {
    let text = cmd
        .split_once(char::is_whitespace)
        .map(|(_, rest)| rest.trim())
        .unwrap_or("");
    if text.is_empty() {
        return Some("usage: :note TEXT (anchors the clip under the playhead)".to_string());
    }
    let track = match app.project.timeline.track(app.active_track) {
        Some(track) => track,
        None => return Some("no active track".to_string()),
    };
    let at = nle_core::grid_time(app.project.fps.as_ref(), app.playhead);
    let Some(index) = track.index_at(at) else {
        return Some("the timeline is empty — move onto a clip".to_string());
    };
    let clip = match &track.segments[index] {
        Segment::Clip(clip) => clip,
        Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
            return Some("the playhead is on a gap or text — move it onto a clip".to_string());
        }
        Segment::Transition(_) => {
            return Some("the playhead is on a blend — move it onto a clip".to_string());
        }
    };
    let source = clip.source_at(at - track.start_of(index));
    let action = Action::AnnotationAdd {
        anchor: nle_core::Anchor::Source {
            source: nle_core::SourceRef::Asset { id: clip.asset },
            time: source,
        },
        kind: nle_core::AnnotationKind::Note {
            text: text.to_string(),
        },
    };
    run_action(app, player, &action);
    None
}

/// `:marker [TEXT]` — a chapter marker at the playhead on the active track;
/// `:marker ls` lists the active sequence's markers; `:marker next|prev`
/// seeks between them. The add goes through the catalog action, so the CLI's
/// `annotation add --marker` and this command cannot drift.
pub(super) fn marker_command(
    app: &mut App,
    player: &dyn Mpv,
    f: &mut action::Flags,
) -> Option<String> {
    const USAGE: &str = "usage: :marker [TEXT] | :marker ls | :marker next|prev";
    let words = f.positionals();
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    match words.as_slice() {
        [] => {
            add_marker(app, player, "");
            None
        }
        [verb] if verb == "ls" => Some(list_markers(app)),
        [verb] if verb == "next" => Some(step_marker(app, player, true)),
        [verb] if verb == "prev" => Some(step_marker(app, player, false)),
        // The verbs are reserved: a stray argument is a usage error, not a
        // chapter titled "next 2".
        [verb, _, ..] if matches!(verb.as_str(), "ls" | "next" | "prev") => Some(USAGE.to_string()),
        words => {
            add_marker(app, player, &words.join(" "));
            None
        }
    }
}

/// Add a `Marker` (a chapter when it carries a title) at the playhead.
///
/// The add path returns no notice: `run_action` already set (and logged) the
/// outcome, and returning it again would make `command_key` set it twice.
fn add_marker(app: &mut App, player: &dyn Mpv, title: &str) {
    let action = Action::AnnotationAddSequence {
        at: app.playhead,
        kind: nle_core::AnnotationKind::marker(title),
    };
    run_action(app, player, &action);
}

/// `:marker ls` — every marker on the active sequence in timeline order, with
/// its resolved time and title.
fn list_markers(app: &App) -> String {
    let sequence = app.project.active_id();
    let mut markers: Vec<&nle_core::Annotation> = app
        .project
        .annotations_for(sequence)
        .filter(|a| matches!(a.kind, nle_core::AnnotationKind::Marker { .. }))
        .collect();
    if markers.is_empty() {
        return format!("no markers on sequence #{sequence}");
    }
    // A chapter list reads in playback order; a source anchor has no
    // timeline position (and is not "unresolved"), so it sorts last.
    let start = |a: &&nle_core::Annotation| {
        app.project
            .annotation_span(a)
            .map(|(start, _)| secs(&start))
            .unwrap_or(f64::INFINITY)
    };
    markers.sort_by(|a, b| start(a).total_cmp(&start(b)));
    for marker in &markers {
        crate::log::line(&marker_line(&app.project, marker));
    }
    format!(
        "{} marker(s) on sequence #{sequence} — details in the log",
        markers.len()
    )
}

/// One `:marker ls` line: the same anchor label `:annotation ls` prints (so a
/// source anchor reads as a media time, not as a vanished clip), plus the
/// title.
pub(crate) fn marker_line(project: &nle_core::Project, marker: &nle_core::Annotation) -> String {
    format!(
        "◆ {}  {}",
        crate::cmd::project::annotation_anchor_label(project, marker),
        marker.text().unwrap_or("(untitled)")
    )
}

/// `]` / `[` in Normal mode — the same strict step as `:marker next|prev`.
/// A key has no command-result slot, so the notice returned by the shared
/// path is written here; doing it in one place is what keeps the keybinding
/// from growing a laxer rule than the `:` line.
pub(crate) fn step_marker_key(app: &mut App, player: &dyn Mpv, forward: bool) {
    let notice = step_marker(app, player, forward);
    app.set_message(&notice);
}

/// Seek to the next (`forward`) or previous marker on the active sequence.
fn step_marker(app: &mut App, player: &dyn Mpv, forward: bool) -> String {
    let sequence = app.project.active_id();
    let total = secs(&app.project.timeline.end());
    let mut starts: Vec<f64> = app
        .project
        .annotations_for(sequence)
        .filter(|a| matches!(a.kind, nle_core::AnnotationKind::Marker { .. }))
        .filter_map(|a| app.project.annotation_span(a))
        .map(|(start, _)| secs(&start))
        .filter(|start| *start < total)
        .collect();
    starts.sort_by(f64::total_cmp);
    let here = app.playhead;
    let target = if forward {
        starts.into_iter().find(|t| *t > here + 1e-9)
    } else {
        starts.into_iter().rev().find(|t| *t < here - 1e-9)
    };
    let Some(target) = target else {
        return format!(
            "no {} marker on sequence #{sequence}",
            if forward { "next" } else { "previous" }
        );
    };
    app.seek_to(player, target);
    match persist_playhead(app) {
        Ok(true) => format!(
            "marker → {}",
            crate::tui::motion::fmt_timecode(app.playhead, app.project.fps.as_ref())
        ),
        Ok(false) => {
            app.reload_pending = true;
            let file = app
                .foreign_file()
                .unwrap_or_else(|| "the project file".to_string());
            format!("not saved: {file} changed on disk — reloading")
        }
        Err(e) => format!("save failed: {e}"),
    }
}

pub(super) fn annotation_command(app: &mut App, f: &mut action::Flags) -> String {
    // `action::parse` owns add/rm/resolve; `ls` and `check` fall through here.
    if f.positional().as_deref() == Some("check") {
        return annotation_check_command(app, f);
    }
    let sequence = match f.take("sequence") {
        Some(value) => match value.parse::<u32>() {
            Ok(id) => id,
            Err(_) => return format!("--sequence expects a number, got {value:?}"),
        },
        None => app.project.active_id(),
    };
    if let Err(e) = f.finish(":annotation ls [--sequence N]") {
        return e.to_string();
    }
    if app.project.sequence(sequence).is_none() {
        return format!("sequence #{sequence} not found");
    }
    let annotations: Vec<&nle_core::Annotation> = app
        .project
        .annotations
        .iter()
        .filter(|a| a.sequence == sequence)
        .collect();
    if annotations.is_empty() {
        return format!("no annotations on sequence #{sequence}");
    }
    for annotation in &annotations {
        crate::log::line(&format!(
            "#{} [{}] {} {} {:?}",
            annotation.id,
            match annotation.status {
                nle_core::AnnotationStatus::Open => "open",
                nle_core::AnnotationStatus::Resolved => "resolved",
            },
            annotation.label(),
            crate::cmd::project::annotation_anchor_label(&app.project, annotation),
            annotation.text().unwrap_or(""),
        ));
    }
    format!(
        "{} annotation(s) on sequence #{sequence} — details in the log",
        annotations.len()
    )
}

/// `:annotation check --report FILE [--sequence N] [--id N]` — evaluate the
/// expectations on the report's sequence against a finished render.
///
/// A query, not an edit: nothing is written and there is no undo entry or
/// keybinding. The seam ([`crate::cmd::check::check_with`]) owns the rules;
/// this only decides how the TUI shows them — every `format_human` line in
/// the log, its summary in the message line, and the verdicts kept in
/// [`App::checks`] under the **report's** sequence for the marker row.
fn annotation_check_command(app: &mut App, f: &mut action::Flags) -> String {
    const USAGE: &str = "usage: :annotation check --report FILE [--sequence N] [--id N]";
    let report = match f.take("report") {
        Some(path) => PathBuf::from(path),
        None => return USAGE.to_string(),
    };
    let sequence = match f.take("sequence") {
        Some(value) => match value.parse::<u32>() {
            Ok(id) => Some(id),
            Err(_) => return format!("--sequence expects a number, got {value:?}"),
        },
        None => None,
    };
    // Repeatable, like the CLI's ids: `--id 3 --id 5` narrows to those two.
    let mut ids = Vec::new();
    for value in f.take_all("id") {
        match value.parse::<u32>() {
            Ok(id) => ids.push(id),
            Err(_) => return format!("--id expects a number, got {value:?}"),
        }
    }
    if let Err(e) = f.finish(USAGE) {
        return e.to_string();
    }
    // A missing/corrupt report or a mismatched sequence is a message, never a
    // panic: the previous verdicts stay, so a typo does not wipe the marks.
    let report = match crate::cmd::check::check_with(
        &app.project,
        app.project.path(),
        &report,
        sequence,
        &ids,
    ) {
        Ok(report) => report,
        Err(e) => return format!("check failed: {e}"),
    };
    let lines = crate::cmd::check::format_human(&report);
    for line in &lines {
        crate::log::line(line);
    }
    // Keep only what the marker row can place: a verdict whose anchor still
    // resolves. The row joins these ids against the annotations of whichever
    // sequence is active, and the key is the report's sequence, so a check
    // made for another sequence survives a switch and shows when it returns.
    app.checks.insert(
        report.sequence(),
        report
            .checks()
            .iter()
            .filter_map(|check| {
                let span = check.span?;
                Some((
                    check.id,
                    CheckMark {
                        result: check.result,
                        start: secs(&span.start),
                    },
                ))
            })
            .collect(),
    );
    // The last `format_human` line is the summary: reusing it keeps the log
    // and the message from wording the same counts two different ways.
    lines.last().cloned().unwrap_or_default()
}
