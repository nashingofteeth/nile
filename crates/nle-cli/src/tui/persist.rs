//! Session-file persistence and the foreign-change handshake: the stored
//! playhead, the shared-file stamps, and the reload that adopts what a shell
//! wrote. Split from `mod.rs` so the event loop reads as loop, not I/O.

use nle_core::{Histories, Project, frame_of};
use nle_store::prelude::*;

use crate::mpv::Mpv;
use crate::session::Session;

use super::jobs::start_preview;
use super::motion::secs;
use super::{App, Mode};

/// Whether the live playhead has moved off the stored one — compared in
/// **frames**, because the two floats are computed by different paths and
/// can differ in the last ulp (a float compare would re-trigger the flush
/// forever).
pub(crate) fn playhead_moved(app: &App) -> bool {
    let fps = app.project.fps.as_ref();
    frame_of(fps, app.playhead) != frame_of(fps, secs(&app.project.playhead))
}

/// Write the session playhead into the project and save it — the stored
/// cursor `nile seek` reads. Called after edits, by `:seek`, and by the
/// transport's idle flush.
///
/// `Ok(true)` = written; `Ok(false)` = a shell got there first, so nothing
/// was written (the caller adopts the file instead — we never clobber).
/// A register-only change does not block the stored playhead.
pub(crate) fn persist_playhead(app: &mut App) -> anyhow::Result<bool> {
    if app.project_changed() {
        return Ok(false);
    }
    // Remote set_playhead returns the server's cursor on failure, so adopting
    // the return value stops a poisoned cursor from retrying every flush.
    app.playhead = app.project.set_playhead(app.playhead);
    app.project.save_project()?;
    app.note_project();
    app.note_history();
    Ok(true)
}

/// Save the session playhead with the project and its undo sidecar, checking
/// both shared files before writing either. The single guarded path for edits:
/// a stale history sidecar must not leave a project-only half-transaction.
pub(crate) fn persist_project_and_history(app: &mut App) -> anyhow::Result<bool> {
    if app.project_changed() {
        return Ok(false);
    }
    app.playhead = app.project.set_playhead(app.playhead);
    app.project.save_project_and_history()?;
    app.note_project();
    app.note_history();
    Ok(true)
}

/// Drop cache entries for assets no longer in the pool. A new asset takes the
/// id one past the highest (`next_asset_id`), so without this a newly imported
/// asset draws the removed one's waveform / thumbnail, and `J`/`K` walk its
/// keyframes.
/// `reload_project` clears the maps outright (the media may have changed on
/// disk); an in-app edit only needs the dead ids gone.
pub(crate) fn forget_missing_assets(app: &mut App) {
    let ids: std::collections::BTreeSet<u32> = app.project.media.iter().map(|a| a.id).collect();
    app.waveforms.retain(|id, _| ids.contains(id));
    app.waveform_failed.retain(|id| ids.contains(id));
    app.keyframes.retain(|id, _| ids.contains(id));
    app.thumbnails.retain(|id, _| ids.contains(id));
    app.filmstrips.retain(|key, _| ids.contains(&key.asset));
    app.filmstrip_failed.retain(|key| ids.contains(&key.asset));
    app.pool_marks.retain(|id, _| ids.contains(id));
}

/// Decide what to do about a foreign write to the shared files: adopt it
/// now (Normal mode), or hold it until the mode ends — modes hold indices
/// into the current state. Returns whether a reload should run now.
pub(crate) fn watch_foreign(app: &mut App) -> bool {
    let foreign = app.external_change();
    if foreign && !matches!(app.mode, Mode::Normal) {
        app.reload_pending = true;
        return false;
    }
    if !foreign && !app.reload_pending {
        return false;
    }
    // Normal mode with something to adopt (just arrived, or held earlier).
    app.reload_pending = false;
    true
}

/// Adopt a server project change: the server owns the cursor, so take its
/// playhead (a sequence switch or a shorter timeline makes the old one
/// stale), clamp the active track and rebuild the monitor.
pub(crate) fn adopt_remote_change(app: &mut App) {
    app.active_track = app
        .active_track
        .min(app.project.timeline.tracks.len().saturating_sub(1));
    app.playhead = secs(&app.project.playhead);
    app.follow_timeline();
    reset_render_caches(app);
    start_preview(app);
}

pub(crate) fn reset_render_caches(app: &mut App) {
    app.waveforms.clear();
    app.waveform_failed.clear();
    app.wave_job = None;
    app.keyframes.clear();
    app.keyframe_job = None;
    app.thumbnails.clear();
    app.thumb_job = None;
    app.filmstrips.clear();
    app.filmstrip_failed.clear();
    app.filmstrip_job = None;
    forget_missing_assets(app);
    // Every report was evaluated against the project we just replaced.
    app.checks.clear();
}

/// Reload the project (and its undo history) from disk and rebuild the
/// preview. A **user** reload (`R`) keeps the live playhead; adopting a
/// foreign write (`nile seek`, an edit in another window) also adopts that
/// file's playhead.
pub(crate) fn reload_project(
    app: &mut App,
    _player: &dyn Mpv,
    adopt_playhead: bool,
) -> anyhow::Result<()> {
    if app.project.is_remote() {
        app.project.refresh()?;
        app.active_track = app
            .active_track
            .min(app.project.timeline.tracks.len().saturating_sub(1));
        if adopt_playhead {
            app.playhead = secs(&app.project.playhead);
        } else {
            app.playhead = app.playhead.clamp(0.0, app.last_frame().max(0.0));
        }
        app.reload_pending = false;
        app.follow_timeline();
        reset_render_caches(app);
        start_preview(app);
        return Ok(());
    }
    let path = app.project.path().to_path_buf();
    let project = Project::load(&path)?;
    let histories = Histories::load_project_or_empty(&path)?;
    app.project = Session::from_histories(project, histories, path);
    app.active_track = app
        .active_track
        .min(app.project.timeline.tracks.len().saturating_sub(1));
    if adopt_playhead {
        // A shell may have moved it (`nile seek`); adopt that cursor.
        app.playhead = secs(&app.project.playhead);
    } else {
        // A manual reload keeps the cursor; just clamp it into the new
        // timeline if an edit shortened it.
        app.playhead = app.playhead.clamp(0.0, app.last_frame().max(0.0));
    }
    // Everything on disk is ours again.
    app.note_seen();
    app.reload_pending = false;
    app.follow_timeline();
    // Re-key both caches against the reloaded timeline; a dropped receiver
    // simply discards a stale worker's results.
    reset_render_caches(app);
    // The monitor rebuilds off-thread (a cold proxy could take seconds).
    start_preview(app);
    Ok(())
}
