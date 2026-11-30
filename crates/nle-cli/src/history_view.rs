//! Shared presentation of a history log: the relative age, the actor label
//! and the divider between applied edits and redo entries. The CLI and the
//! TUI use one spelling so the two views cannot drift.

use std::time::{SystemTime, UNIX_EPOCH};

use nle_core::Actor;

/// The divider printed before redo entries in both the CLI and the TUI.
pub(crate) const REDO_DIVIDER: &str = "── now ──";

/// Wall-clock milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A coarse relative age: `12s`, `3m`, `2h`, `4d`. A future timestamp (a
/// hand-edited sidecar or a clock step) reads as `0s`, never a negative age.
pub(crate) fn relative_age(now_ms: u64, at_ms: u64) -> String {
    let secs = now_ms.saturating_sub(at_ms) / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3_600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// The actor label a review row shows: `human`, the agent name
/// (`nile-serve`, `nile-mcp`), or `analysis:<name>`.
pub(crate) fn actor_label(actor: &Actor) -> String {
    match actor {
        Actor::Human => "human".to_string(),
        Actor::Agent(name) => name.clone(),
        Actor::Analysis(name) => format!("analysis:{name}"),
    }
}
