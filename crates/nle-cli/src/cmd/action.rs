//! `nile action preview|apply|catalog`: the CLI front door to the same
//! protocol batch payload and `Session` path used by `nile serve` and MCP.
//!
//! Preview/apply parse one `{base_revision?, actions, from?}` request, open
//! the live server when its socket accepts (so co-work stays on one writer),
//! and otherwise use the guarded file-backed session. Nothing here reaches
//! around `Session`.

use std::io::Read as _;
use std::path::Path;

use anyhow::{Context, Result, bail};
use nle_core::time::rational_ser;
use nle_core::{Action, Seconds, format_seconds, parse_time};
use nle_protocol::Outcome;
use serde::Deserialize;

use crate::cli::ActionCmd;
use crate::session::{Session, SessionError, WriteGuard};
use crate::{say, say_err};

/// The protocol `action.preview` / `action.apply` params shape. `base_revision`
/// is optional here so `--revision` or the live revision can supply it; unknown
/// keys and unknown action fields are decode errors.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchFile {
    #[serde(default)]
    base_revision: Option<u64>,
    actions: Vec<Action>,
    #[serde(
        default,
        with = "rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    from: Option<Seconds>,
}

struct Request {
    base_revision: Option<u64>,
    actions: Vec<Action>,
    from: Option<Seconds>,
}

pub(crate) fn cmd_catalog(json: bool) -> Result<()> {
    let actions = nle_core::action::sample_actions();
    if json {
        say!("{}", serde_json::to_string_pretty(&actions)?);
        return Ok(());
    }
    for (slot, action) in actions.iter().enumerate() {
        say!(
            "{slot:>2}: {}",
            serde_json::to_string(action).context("encoding a catalog sample")?
        );
    }
    Ok(())
}

pub(crate) fn cmd_action(project_path: &Path, action: &ActionCmd) -> Result<()> {
    match action {
        ActionCmd::Catalog { json } => cmd_catalog(*json),
        ActionCmd::Preview {
            file,
            json,
            from,
            revision,
        } => run(project_path, file, *json, from.as_deref(), *revision, false),
        ActionCmd::Apply {
            file,
            json,
            from,
            revision,
        } => run(project_path, file, *json, from.as_deref(), *revision, true),
    }
}

fn run(
    project_path: &Path,
    file: &Path,
    json: bool,
    from_override: Option<&str>,
    revision_override: Option<u64>,
    apply: bool,
) -> Result<()> {
    let request = read_request(file, from_override)?;
    // Capture the shared files before opening: a foreign writer that lands
    // between this snapshot and our save makes the local path refuse instead
    // of clobbering it. A live socket owns the project and ignores the guard.
    let mut guard = WriteGuard::capture(project_path);
    let mut session = if apply {
        let session = Session::open(project_path).map_err(session_error)?;
        if !session.is_remote() {
            guard.accept_history_migration(project_path);
        }
        session
    } else {
        Session::open_readonly(project_path).map_err(session_error)?
    };
    let base_revision = revision_override
        .or(request.base_revision)
        .unwrap_or_else(|| session.revision());
    let outcome = if apply {
        let outcome = session
            .apply_batch(base_revision, &request.actions, request.from)
            .map_err(session_error)?;
        if !session.is_remote() {
            guard.check(project_path).map_err(session_error)?;
        }
        session
            .save_if(outcome.changed, outcome.playhead.is_some())
            .map_err(session_error)?;
        outcome
    } else {
        session
            .preview_batch(base_revision, &request.actions, request.from)
            .map_err(session_error)?
    };
    if json {
        say!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        print_readable(&outcome);
    }
    Ok(())
}

fn read_request(file: &Path, from_override: Option<&str>) -> Result<Request> {
    let text = if file == Path::new("-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .context("reading the batch JSON from stdin")?;
        text
    } else {
        std::fs::read_to_string(file)
            .with_context(|| format!("reading batch JSON from {}", file.display()))?
    };
    let parsed: BatchFile =
        serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("invalid batch JSON: {e}"))?;
    let from = match from_override {
        Some(raw) => {
            Some(parse_time(raw).map_err(|e| anyhow::anyhow!("invalid --from {raw:?}: {e}"))?)
        }
        None => parsed.from,
    };
    if parsed.actions.is_empty() {
        bail!("invalid batch: a batch needs at least one action");
    }
    Ok(Request {
        base_revision: parsed.base_revision,
        actions: parsed.actions,
        from,
    })
}

fn session_error(error: SessionError) -> anyhow::Error {
    match error {
        SessionError::Rpc(rpc) => {
            let detail = rpc
                .data
                .as_ref()
                .map(|data| format!(" data={data}"))
                .unwrap_or_default();
            anyhow::anyhow!("{} (code {}){}", rpc.message, rpc.code, detail)
        }
        other => anyhow::Error::new(other),
    }
}

fn print_readable(outcome: &Outcome) {
    say!("{}", outcome.desc);
    say!(
        "revision {} · depth {} · changed {}",
        outcome.revision,
        outcome.depth,
        outcome.changed
    );
    if let Some(playhead) = &outcome.playhead {
        say!("playhead {}", format_seconds(playhead));
    }
    if !outcome.created.is_empty() {
        let ids: Vec<String> = outcome.created.iter().map(u32::to_string).collect();
        say!("created {}", ids.join(", "));
    }
    for warning in &outcome.warnings {
        say_err!("{warning}");
    }
    let Some(diff) = &outcome.diff else {
        return;
    };
    if diff.is_empty() {
        say!("diff: (none)");
        return;
    }
    for sequence in &diff.sequences {
        say!("sequence #{}", sequence.id);
        if sequence.settings_changed {
            say!("  settings changed");
        }
        if !sequence.tracks_added.is_empty() {
            say!("  tracks added: {:?}", sequence.tracks_added);
        }
        if !sequence.tracks_removed.is_empty() {
            say!("  tracks removed: {:?}", sequence.tracks_removed);
        }
        for track in &sequence.tracks {
            say!(
                "  track {}: {} -> {} segment(s){}",
                track.index,
                track.before_segments,
                track.after_segments,
                if track.segments_changed {
                    " (changed)"
                } else {
                    ""
                }
            );
        }
    }
    for (label, ids) in [
        ("sequences added", &diff.sequences_added),
        ("sequences removed", &diff.sequences_removed),
        ("assets added", &diff.assets_added),
        ("assets removed", &diff.assets_removed),
        ("assets changed", &diff.assets_changed),
        ("annotations added", &diff.annotations_added),
        ("annotations removed", &diff.annotations_removed),
        ("annotations changed", &diff.annotations_changed),
    ] {
        if !ids.is_empty() {
            say!("{label}: {ids:?}");
        }
    }
}
