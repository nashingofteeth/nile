//! The monitor's one-frame still and the loopback playback stream.
//!
//! Both are polled from the event loop beside the preview build. Kept out of
//! `jobs.rs` so the job catalogue and the monitor's fallbacks stay inside the
//! file budget.

use std::time::Duration;

use crate::mpv::Mpv;
use crate::tui::App;

use super::preview_time;

/// A one-frame still rendering for the current playhead.
pub(crate) struct StillJob {
    pub(crate) rx: std::sync::mpsc::Receiver<Option<std::path::PathBuf>>,
    /// The playhead this still belongs to.
    pub(crate) at: f64,
}

/// Wait this long for a cold build to finish before rendering a still: a
/// no-proxy project's EDL lands in a few frames, and a still would flash over
/// it. A proxy build runs longer, so the still fills the gap.
const STILL_AFTER: Duration = Duration::from_millis(150);

/// The playhead that wants a still, if any: paused, streaming available, a
/// proxy was needed, no still in flight or already showing here, and the
/// playhead outside every window this build has rendered. Pure, so the
/// decision is testable without spawning ffmpeg.
pub(crate) fn still_target(app: &App) -> Option<f64> {
    if !app.paused || !app.stream_enabled || app.still.is_some() || app.stream.is_some() {
        return None;
    }
    // A cold build's first window is a second or two; show a still now. But
    // give a no-proxy project's EDL a moment first, or a still would flash
    // over the picture that already landed.
    // A build in flight always gets the grace period, even when the previous
    // build already reported that the timeline needs a proxy; with no build,
    // a timeline that needs no proxy has its EDL picture already.
    if let Some(job) = &app.preview {
        if job.started.elapsed() < STILL_AFTER {
            return None;
        }
    } else if !app.preview_needs_proxy {
        return None;
    }
    // A one-frame slice cannot cut a crossfade; the window proxy owns it.
    if crate::preview::in_transition(&app.project, preview_time(app.playhead)) {
        return None;
    }
    if app
        .still_tried
        .is_some_and(|at| (app.playhead - at).abs() <= 0.5)
    {
        return None;
    }
    if app.still_on_monitor
        && app
            .still_at
            .is_some_and(|at| (app.playhead - at).abs() <= 0.5)
    {
        return None;
    }
    if app
        .preview_ready
        .iter()
        .any(|(start, end)| app.playhead >= *start && app.playhead < *end)
    {
        return None;
    }
    Some(app.playhead)
}

/// Start a one-frame still when the playhead sits outside every rendered
/// window: the window proxy is seconds of ffmpeg, the still is one frame.
pub(crate) fn maybe_still(app: &mut App) {
    let Some(target) = still_target(app) else {
        return;
    };
    let at = preview_time(target);
    app.still_tried = Some(target);
    let project = app.project.clone();
    let project_path = app.project.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let still = crate::preview::still::ensure_still(&project, &project_path, at);
        let _ = tx.send(still);
    });
    app.still = Some(StillJob {
        rx,
        at: app.playhead,
    });
}

/// Load a finished still when the playhead is still where it was rendered.
pub(crate) fn poll_still(app: &mut App, player: &dyn Mpv) {
    let Some(job) = &app.still else {
        return;
    };
    match job.rx.try_recv() {
        Ok(Some(path)) => {
            let at = job.at;
            app.still = None;
            let covered = app
                .preview_ready
                .iter()
                .any(|(start, end)| app.playhead >= *start && app.playhead < *end);
            let wanted = app.preview.is_some() || app.preview_needs_proxy;
            if (app.playhead - at).abs() <= 0.5
                && !covered
                && wanted
                && app.paused
                && let Some(url) = path.to_str()
            {
                player.load(url, None);
                player.set_pause(true);
                app.still_on_monitor = true;
                app.still_at = Some(at);
            }
        }
        Ok(None) => app.still = None,
        Err(std::sync::mpsc::TryRecvError::Empty) => {}
        Err(std::sync::mpsc::TryRecvError::Disconnected) => app.still = None,
    }
}

/// A stream worker that failed must give the monitor back to the cached EDL;
/// otherwise mpv keeps a dead TCP source and every key is gated on "loading".
pub(crate) fn poll_stream(app: &mut App, player: &dyn Mpv) {
    if !app.stream_loaded && app.stream.as_ref().is_some_and(|job| job.ready()) {
        if let Some(job) = &app.stream {
            let url = job.url.clone();
            player.load(&url, None);
        }
        player.set_pause(false);
        app.stream_loaded = true;
        app.still_on_monitor = false;
        app.still_at = None;
    } else if !app.stream_loaded && app.stream.as_ref().is_some_and(|job| job.timed_out()) {
        let why = app
            .stream
            .as_ref()
            .and_then(|job| job.failure())
            .unwrap_or_else(|| {
                format!(
                    "ffmpeg did not open its loopback listener within {} s; it is still running",
                    crate::preview::stream::wait_secs().as_secs()
                )
            });
        let at = app.playhead;
        app.stop_stream(player, at, false);
        app.fail(&format!("preview stream: {why}"));
        return;
    }
    let failure = app.stream.as_ref().and_then(|job| job.failure());
    if let Some(why) = failure {
        let at = app.playhead;
        app.stop_stream(player, at, false);
        app.fail(&format!("preview stream: {why}"));
    }
}
