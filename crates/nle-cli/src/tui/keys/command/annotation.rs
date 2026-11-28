//! `:note` and `:annotation ls|check` — notes are actions, the queries are
//! front-end commands.

use std::path::PathBuf;

use nle_core::action::{self, Action};
use nle_core::timeline::Segment;

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::{App, CheckMark, secs};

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
        Segment::Gap(_) => {
            return Some("the playhead is on a gap — move it onto a clip".to_string());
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

/// `:annotation ls` — a short count in the message line, one line per
/// annotation in the log. Mutations are catalog actions (`:annotation add`,
/// `rm`, `resolve`) parsed by `action::parse`; `check` evaluates them.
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
