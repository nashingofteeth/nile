//! `:cache prune` — delete old proxy renders and caches.

use std::time::Duration;

use nle_core::action;

use super::super::super::App;

/// `:cache prune [--days N] [--dry-run]` — delete old proxy renders. Not an
/// edit: it touches no project state and has no undo.
pub(crate) fn cache_command(app: &App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :cache prune [--days N] [--dry-run]";
    let Some(verb) = f.positional() else {
        return Some(USAGE.to_string());
    };
    if verb != "prune" {
        return Some(format!("unknown cache command: {verb} — {USAGE}"));
    }
    let days = match f.take("days") {
        Some(v) => match v.parse::<u64>() {
            Ok(d) if d > 0 => d,
            _ => return Some("--days expects a whole number of days (1 or more)".to_string()),
        },
        None => 30,
    };
    let dry_run = f.take_bool("dry-run");
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    let age = Duration::from_secs(days.saturating_mul(86_400));
    let proxy = match crate::proxy::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let audio = match crate::preview::prune_audio(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let still = match crate::cache_prune::prune_stills(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let wave = match crate::cache_prune::prune_waveforms(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let keyframes = match crate::cache_prune::prune_keyframes(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let thumbs = match crate::cache_prune::prune_thumbnails(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let filmstrip = match crate::cache_prune::prune_filmstrips(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let perception = match crate::cache_prune::prune_perception(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let export = match crate::cmd::schedule::prune_export(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let analysis = match crate::analysis::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let transcribe = match crate::cmd::transcribe::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    Some(format!(
        "{}; audio: {}; still: {}; perception: {}; wave: {}; keyframes: {}; thumbs: {}; filmstrip: {}; export: {}; analysis: {}; transcribe: {}",
        proxy.summary_named(dry_run, "proxy render"),
        audio.summary_named(dry_run, "preview audio"),
        still.summary_named(dry_run, "preview still"),
        perception.summary_named(dry_run, "perception sheet"),
        wave.summary_named(dry_run, "waveform"),
        keyframes.summary_named(dry_run, "keyframe list"),
        thumbs.summary_named(dry_run, "thumbnail"),
        filmstrip.summary_named(dry_run, "filmstrip"),
        export.summary_named(dry_run, "export chunk"),
        analysis.summary_named(dry_run, "analysis entry"),
        transcribe.summary_named(dry_run, "transcribe work")
    ))
}
