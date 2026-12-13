//! Small query and view commands: `:show`, `:media ls`, `:track ls`,
//! `:filmstrip`.

use nle_core::action;
use nle_core::track_label;

use super::super::super::App;

/// `:show` — the summary line; the full segment dump goes to the log.
pub(crate) fn show_command(app: &App) -> String {
    let report = crate::cmd::project::show_report(&app.project);
    crate::log::line(&report);
    report.lines().next().unwrap_or_default().to_string()
}

/// `:media ls` — pool summary; the per-asset listing goes to the log.
pub(crate) fn media_ls_command(app: &App) -> String {
    let used = app
        .project
        .media
        .iter()
        .filter(|a| !app.project.asset_usage(a.id).is_empty())
        .count();
    for a in &app.project.media {
        crate::log::line(&format!("asset #{} {}", a.id, a.path.display()));
    }
    format!("{} asset(s) · {used} in use", app.project.media.len())
}

/// `:track ls` — one line per track (the label carries the number).
pub(crate) fn track_ls_command(app: &App) -> String {
    app.project
        .timeline
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mute = if t.muted { " (muted)" } else { "" };
            let sync = if t.sync { "" } else { " (sync off)" };
            format!(
                "{} {} seg{mute}{sync}",
                track_label(&app.project, i),
                t.segments.len()
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `:filmstrip [on|off]` — toggle the two-row timeline strips. Session-only;
/// `--dump` and tests start compact.
pub(crate) fn filmstrip_command(app: &mut App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :filmstrip [on|off]";
    let on = match f.positional().as_deref() {
        None => !app.filmstrip_enabled,
        Some("on") => true,
        Some("off") => false,
        Some(other) => return Some(format!(":filmstrip expects on|off, got {other:?}")),
    };
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    app.set_filmstrips(on);
    None
}
