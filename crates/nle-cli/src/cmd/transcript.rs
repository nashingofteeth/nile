//! `nile transcript`: show a stored transcript's words and apply text-based
//! cut/keep edits through the shared core planner and guarded session.
//!
//! The planner maps word labels (1-based on the CLI) to exact source seconds,
//! then through the target track's `TimeMap` to timeline ranges. The edit runs
//! the same `Action::ReplaceRange` catalog actions as every other edit, as one
//! undo batch, and saves through `Session` (live server when one owns the
//! project).

use std::path::Path;

use anyhow::{Context, Result, bail};
use nle_core::time::secs_f64;
use nle_core::transcript_edit::{
    TranscriptEditError, TranscriptEditMode, WordSelection, map_transcript_selection,
    plan_transcript_edit,
};
use nle_core::{Project, format_seconds};
use nle_store::TranscriptStore;
use nle_store::prelude::*;

use crate::cli::{TranscriptCmd, TranscriptEditArgs};
use crate::session::{Session, WriteGuard};
use crate::{cli_index, say};

pub(crate) fn cmd_transcript(project_path: &Path, action: &TranscriptCmd) -> Result<()> {
    match action {
        TranscriptCmd::Show { transcript, track } => show(project_path, transcript, *track),
        TranscriptCmd::Cut(args) => edit(project_path, args, TranscriptEditMode::Cut),
        TranscriptCmd::Keep(args) => edit(project_path, args, TranscriptEditMode::Keep),
    }
}

fn show(project_path: &Path, hash: &str, track: Option<usize>) -> Result<()> {
    let transcript = TranscriptStore::at(project_path)
        .get(hash)
        .with_context(|| format!("reading transcript {hash}"))?;
    let track = track
        .map(|number| cli_index(number, "--track").map_err(anyhow::Error::msg))
        .transpose()?;
    let project = track.map(|_| Project::load(project_path)).transpose()?;
    say!(
        "{hash} · asset #{} · {} word(s)",
        transcript.asset,
        transcript.words.len()
    );
    for (index, word) in transcript.words.iter().enumerate() {
        let label = index + 1;
        let mapped = match (&project, track) {
            (Some(project), Some(track)) => {
                let selection = WordSelection::word(index);
                match map_transcript_selection(project, track, &transcript, selection) {
                    Ok(ranges) => range_list(&ranges),
                    Err(TranscriptEditError::NoTimelineRange { .. }) => {
                        "not on timeline".to_string()
                    }
                    Err(error) => return Err(display_error(error)),
                }
            }
            _ => String::new(),
        };
        if mapped.is_empty() {
            say!(
                "#{:<4} {}..{}  {}",
                label,
                format_seconds(&word.start),
                format_seconds(&word.end),
                word.text
            );
        } else {
            say!(
                "#{:<4} {}..{}  {}  → track {} {}",
                label,
                format_seconds(&word.start),
                format_seconds(&word.end),
                word.text,
                track.unwrap_or(0) + 1,
                mapped
            );
        }
    }
    Ok(())
}

fn edit(project_path: &Path, args: &TranscriptEditArgs, mode: TranscriptEditMode) -> Result<()> {
    let track = cli_index(args.track, "--track").map_err(anyhow::Error::msg)?;
    let selection = parse_words(&args.words)?;
    let transcript = TranscriptStore::at(project_path)
        .get(&args.transcript)
        .with_context(|| format!("reading transcript {}", args.transcript))?;
    let guard = WriteGuard::capture(project_path);
    let mut session = Session::open(project_path)?;
    let plan = plan_transcript_edit(session.project(), track, &transcript, selection, mode)
        .map_err(display_error)?;
    if plan.actions.is_empty() {
        say!(
            "{} words {}..={} on track {} — nothing to cut",
            mode.label(),
            selection.first() + 1,
            selection.last() + 1,
            args.track
        );
        return Ok(());
    }
    let focus = secs_f64(&plan.focus);
    let outcome = session.apply_actions(&plan.actions, focus)?;
    if !session.is_remote() {
        guard.check(project_path)?;
    }
    session.set_playhead(focus);
    session.save_if(outcome.outcome.changed, true)?;
    say!(
        "✓ {} words {}..={} → {} (track {})",
        mode.label(),
        selection.first() + 1,
        selection.last() + 1,
        range_list(&plan.removed),
        args.track
    );
    Ok(())
}

/// Core errors carry 0-based model track indices; the CLI prints 1-based ones.
fn display_error(error: TranscriptEditError) -> anyhow::Error {
    match error {
        TranscriptEditError::TrackNotFound { track } => {
            anyhow::anyhow!("no track #{}", track + 1)
        }
        TranscriptEditError::NoTimelineRange { track, asset } => anyhow::anyhow!(
            "selected words map to no timeline range on track {} for asset #{asset}",
            track + 1
        ),
        other => anyhow::Error::new(other),
    }
}

fn parse_words(text: &str) -> Result<WordSelection> {
    let parse_one = |part: &str| -> Result<usize> {
        let trimmed = part.trim();
        let label: usize = trimmed
            .parse()
            .map_err(|_| anyhow::anyhow!("--words expects 1-based labels, got {trimmed:?}"))?;
        if label == 0 {
            bail!("--words labels are 1-based, got 0");
        }
        Ok(label - 1)
    };
    let selection = match text.split_once(':') {
        Some((first, last)) => WordSelection::new(parse_one(first)?, parse_one(last)?)?,
        None => WordSelection::word(parse_one(text)?),
    };
    Ok(selection)
}

fn range_list(ranges: &[nle_core::transcript_edit::MappedRange]) -> String {
    ranges
        .iter()
        .map(|range| {
            format!(
                "{}..{}",
                format_seconds(&range.start),
                format_seconds(&range.end)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}
