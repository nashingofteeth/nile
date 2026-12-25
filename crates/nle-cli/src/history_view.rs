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
/// (`nile-serve`, `nile-mcp-editor`), or `analysis:<name>`.
pub(crate) fn actor_label(actor: &Actor) -> String {
    match actor {
        Actor::Human => "human".to_string(),
        Actor::Agent(name) => name.clone(),
        Actor::Analysis(name) => format!("analysis:{name}"),
        Actor::Policy(name) => format!("policy:{name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_age_rounds_down_at_each_unit_boundary() {
        let now = 1_000_000_000_000;
        assert_eq!(relative_age(now, now), "0s");
        assert_eq!(relative_age(now, now - 59_999), "59s");
        assert_eq!(relative_age(now, now - 60_000), "1m");
        assert_eq!(relative_age(now, now - 3_599_999), "59m");
        assert_eq!(relative_age(now, now - 3_600_000), "1h");
        assert_eq!(relative_age(now, now - 86_399_999), "23h");
        assert_eq!(relative_age(now, now - 86_400_000), "1d");
        assert_eq!(relative_age(now, now - 4 * 86_400_000), "4d");
    }

    #[test]
    fn a_future_timestamp_reads_as_zero() {
        assert_eq!(relative_age(1_000, 2_000), "0s");
    }

    #[test]
    fn actor_labels_are_stable() {
        assert_eq!(actor_label(&Actor::Human), "human");
        assert_eq!(
            actor_label(&Actor::Agent("nile-serve".into())),
            "nile-serve"
        );
        assert_eq!(
            actor_label(&Actor::Analysis("detector".into())),
            "analysis:detector"
        );
    }
}
