//! Background work: the ffmpeg render/import job and the off-thread preview
//! build. Both are polled from the event loop; neither blocks a keystroke.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use nle_core::Seconds;
use nle_core::media::RawProbe;
use nle_core::time::secs_f64;
use nle_core::timeline::{Segment as TimelineSegment, TrackKind};

use crate::filmstrip::{self, Filmstrip, FilmstripKey};
use crate::keyframes::{self, Keyframes};
use crate::mpv::Mpv;
use crate::preview;
use crate::thumbnails::{self, Thumbnail};
use crate::waveform::{self, Waveform};

use super::keys::extend::extend_state;
use super::keys::jobs::jobs_sel;
use super::keys::pool::pool_select;
use super::{App, Mode, is_pool, pool_sel, reload_project};
/// A background job (an ffmpeg render, a heavy import): its label for
/// notices, whether the project file changed underneath us (reload after),
/// and the channel its worker reports on. One at a time — the monitor
/// keeps playing while it runs.
pub(crate) struct Job {
    pub(crate) label: &'static str,
    pub(crate) reload: bool,
    pub(crate) rx: std::sync::mpsc::Receiver<Result<String, String>>,
}

/// A monitor preview rebuild in flight. Proxy renders are seconds of ffmpeg,
/// so the EDL is built on a worker while the status row shows progress.
pub(crate) struct WaveJob {
    pub(crate) rx: std::sync::mpsc::Receiver<(u32, Result<Waveform, String>)>,
}

/// A keyframe probe for the pooled asset. One at a time; the result is
/// keyed by asset id so a stale selection can't seek the wrong file.
pub(crate) struct KeyframeJob {
    pub(crate) asset: u32,
    pub(crate) rx: std::sync::mpsc::Receiver<(u32, Result<Keyframes, String>)>,
}

/// A thumbnail extraction for the pooled asset.
pub(crate) struct ThumbnailJob {
    pub(crate) asset: u32,
    pub(crate) rx: std::sync::mpsc::Receiver<(u32, Result<Thumbnail, String>)>,
}

/// A timeline filmstrip extraction for one clip source span.
pub(crate) struct FilmstripJob {
    pub(crate) key: FilmstripKey,
    pub(crate) rx: Receiver<(FilmstripKey, Result<Filmstrip, String>)>,
}

pub(crate) struct PreviewJob {
    pub(crate) rx: std::sync::mpsc::Receiver<PreviewMsg>,
    /// Set when a newer scope replaces this build; the worker stops between
    /// windows instead of rendering the whole stale plan.
    pub(crate) cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// When the build started — the status row waits a moment before
    /// announcing it, so a cached/no-proxy rebuild doesn't flash.
    pub(crate) started: Instant,
}

/// A one-frame still rendering for the current playhead.
pub(crate) struct StillJob {
    pub(crate) rx: std::sync::mpsc::Receiver<Option<std::path::PathBuf>>,
    /// The playhead this still belongs to.
    pub(crate) at: f64,
}

/// A media import probing batch. Separate from `Job` because it reports
/// per-file progress and carries the probed reports the main thread needs to
/// add assets (the worker must not mutate the project).
pub(crate) struct ImportJob {
    pub(crate) rx: Receiver<ImportMsg>,
}

pub(crate) enum ImportMsg {
    /// How many probeable files the path/directory expansion produced.
    Total(usize),
    Progress {
        done: usize,
        total: usize,
        path: PathBuf,
    },
    /// The expanded batch cannot be stored in `nile.json` (a non-UTF-8 path).
    /// Refused before probing, so no asset ever reaches the main thread.
    Refused(String),
    Done {
        outcomes: Vec<ImportOutcome>,
        errors: Vec<String>,
    },
}

pub(crate) struct ImportOutcome {
    pub(crate) path: PathBuf,
    pub(crate) probe: Result<RawProbe, String>,
}

pub(crate) enum PreviewMsg {
    /// `(finished renders, total renders, fraction of the one in flight)`.
    Progress {
        done: usize,
        total: usize,
        frac: f64,
    },
    /// A playable partial EDL: `range` is the timeline window that just
    /// finished rendering (the rest of the EDL is black placeholders). The
    /// monitor may switch to it when the playhead is inside `range`, so the
    /// focus window shows before the whole build lands.
    Ready {
        build: preview::PreviewBuild,
        range: (f64, f64),
    },
    Done(Result<preview::PreviewBuild, String>),
}

/// What the status row shows while a preview renders.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PreviewProgress {
    pub done: usize,
    pub total: usize,
    pub frac: f64,
}

/// Arm a background job (one at a time) and hand back its sender.
pub(crate) fn start_job(
    app: &mut App,
    label: &'static str,
    reload: bool,
) -> Option<std::sync::mpsc::Sender<Result<String, String>>> {
    if app.job.is_some() || app.import_job.is_some() {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    app.job = Some(Job { label, reload, rx });
    Some(tx)
}

/// Let a finished worker report in: swap its result into the message
/// line, and reload the project when the job rewrote it.
pub(crate) fn poll_job(app: &mut App, player: &dyn Mpv) {
    use std::sync::mpsc::TryRecvError;
    let Some((label, reload, res)) = app
        .job
        .as_ref()
        .map(|j| (j.label, j.reload, j.rx.try_recv()))
    else {
        return;
    };
    match res {
        Ok(Ok(msg)) => {
            app.job = None;
            if reload && let Err(e) = reload_project(app, player, true) {
                app.fail(&format!("{msg} — reload failed: {e}"));
            } else {
                app.set_message(&msg);
            }
        }
        Ok(Err(e)) => {
            app.job = None;
            app.fail(&format!("{label} failed: {e}"));
        }
        Err(TryRecvError::Disconnected) => {
            app.job = None;
            app.fail(&format!("{label} failed: worker died"));
        }
        Err(TryRecvError::Empty) => {}
    }
}

/// Start probing an import batch off-thread. The worker expands directories
/// and canonicalizes paths (both can hit a slow mount), then probes each file;
/// the main thread applies the reports so the project is only mutated in one
/// place.
pub(crate) fn start_import(app: &mut App, paths: Vec<PathBuf>) -> Result<String, String> {
    if app.job.is_some() || app.import_job.is_some() {
        return Err("a job is already running — wait for it".to_string());
    }
    if paths.is_empty() {
        return Err("usage: :import PATH|DIR …".to_string());
    }
    let (tx, rx) = mpsc::channel();
    app.import_job = Some(ImportJob { rx });
    std::thread::spawn(move || {
        let (files, errors) = crate::cmd::import::expand_import_paths(&paths);
        // `nile.json` stores paths as UTF-8: fail the whole batch before any
        // probe, so the main thread never adds an asset that cannot be saved.
        if let Err(e) = crate::cmd::import::validate_import_paths(&files) {
            let _ = tx.send(ImportMsg::Refused(e.to_string()));
            return;
        }
        let total = files.len();
        if tx.send(ImportMsg::Total(total)).is_err() {
            return;
        }
        let mut outcomes = Vec::with_capacity(total);
        for (i, file) in files.into_iter().enumerate() {
            let probe = nle_ffmpeg::probe(&file).map_err(|e| e.to_string());
            outcomes.push(ImportOutcome {
                path: file.clone(),
                probe,
            });
            if tx
                .send(ImportMsg::Progress {
                    done: i + 1,
                    total,
                    path: file,
                })
                .is_err()
            {
                return;
            }
        }
        let _ = tx.send(ImportMsg::Done { outcomes, errors });
    });
    Ok("importing…".to_string())
}

/// Drain the import worker. Progress updates the message line; a finished
/// batch is added to the pool as one undo step, saved, and selected.
pub(crate) fn poll_import(app: &mut App, player: &dyn Mpv) {
    loop {
        let Some(msg) = app.import_job.as_ref().map(|j| j.rx.try_recv()) else {
            return;
        };
        match msg {
            Ok(ImportMsg::Total(total)) => {
                if total > 0 {
                    app.set_message(&format!("importing 0/{total}…"));
                }
            }
            Ok(ImportMsg::Progress { done, total, path }) => {
                app.set_message(&format!("importing {done}/{total} · {}", short_name(&path)));
            }
            Ok(ImportMsg::Refused(e)) => {
                app.import_job = None;
                app.fail(&e);
                return;
            }
            Ok(ImportMsg::Done { outcomes, errors }) => {
                app.import_job = None;
                finish_import(app, player, outcomes, errors);
                return;
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                app.import_job = None;
                app.fail("import failed: worker died");
                return;
            }
        }
    }
}

fn short_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let mut short: String = name.chars().take(48).collect();
    if name.chars().count() > 48 {
        short.push('…');
    }
    short
}

fn finish_import(
    app: &mut App,
    player: &dyn Mpv,
    outcomes: Vec<ImportOutcome>,
    mut errors: Vec<String>,
) {
    // A shell may have written the project while we probed — an import is
    // seconds long and pool mode holds foreign adoption. Saving over it would
    // silently drop that edit, so adopt first (the import then re-dedups
    // against the reloaded pool).
    if app.external_change()
        && let Err(e) = reload_project(app, player, true)
    {
        let mut msg = format!("import failed: reload failed: {e}");
        append_errors(&mut msg, &errors);
        app.fail(&msg);
        return;
    }
    let playhead = nle_core::frame_of(app.project.fps.as_ref(), app.playhead);
    let mut fresh = Vec::new();
    let mut existing = 0usize;
    for outcome in outcomes {
        match outcome.probe {
            Ok(report) => {
                if app.project.asset_by_path(&outcome.path).is_some() {
                    existing += 1;
                } else {
                    fresh.push((outcome.path, report));
                }
            }
            Err(e) => errors.push(format!("{}: {e}", outcome.path.display())),
        }
    }
    if fresh.is_empty() {
        let mut msg = if existing > 0 {
            format!("no new assets — {existing} already pooled")
        } else {
            "no media files imported".to_string()
        };
        append_errors(&mut msg, &errors);
        if errors.is_empty() {
            app.set_message(&msg);
        } else {
            app.fail(&msg);
        }
        return;
    }

    let ids = match app.project.add_assets(fresh, playhead) {
        Ok(ids) => ids,
        Err(e) => {
            app.fail(&format!("import failed: {e}"));
            return;
        }
    };
    if ids.is_empty() {
        let mut msg = "no new assets imported".to_string();
        append_errors(&mut msg, &errors);
        app.set_message(&msg);
        return;
    }
    let mut msg = format!("imported {} new", ids.len());
    if existing > 0 {
        msg.push_str(&format!(", {existing} already pooled"));
    }
    if let Err(e) = app.project.save_project() {
        let mut msg = format!("imported {} — save failed: {e}", ids.len());
        append_errors(&mut msg, &errors);
        app.fail(&msg);
        return;
    }
    if let Err(e) = app.project.save_history() {
        let mut msg = format!("imported {} — history save failed: {e}", ids.len());
        append_errors(&mut msg, &errors);
        app.fail(&msg);
        return;
    }
    // The worker only wrote the project and its history; leave the register
    // stamp alone so a concurrent `nile yank` is still seen as foreign.
    app.note_project();
    app.note_history();
    start_waveforms(app);

    if let Some(last) = ids.last().copied()
        && let Some(idx) = app.project.media.iter().position(|a| a.id == last)
    {
        app.last_pool_sel = idx;
        app.last_pool_asset = Some(last);
        if is_pool(app) {
            pool_select(app, player, idx);
        }
    }
    append_errors(&mut msg, &errors);
    app.set_message(&msg);
}

fn append_errors(msg: &mut String, errors: &[String]) {
    if errors.is_empty() {
        return;
    }
    msg.push_str(" — failed: ");
    msg.push_str(&errors.join("; "));
}

/// Load any audio-master peaks the timeline needs, off-thread. Cached files
/// finish almost immediately; a cold decode must not stall a keystroke.
pub(crate) fn start_waveforms(app: &mut App) {
    if !app.preview_enabled || app.wave_job.is_some() {
        return;
    }
    let missing: Vec<_> = app
        .project
        .media
        .iter()
        .filter(|a| {
            a.probe.has_audio()
                && !app.waveforms.contains_key(&a.id)
                && !app.waveform_failed.contains(&a.id)
        })
        .cloned()
        .collect();
    if missing.is_empty() {
        return;
    }
    let project_path = app.project.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    app.wave_job = Some(WaveJob { rx });
    std::thread::spawn(move || {
        for asset in missing {
            let id = asset.id;
            let result = waveform::load(&project_path, &asset).map_err(|e| e.to_string());
            if tx.send((id, result)).is_err() {
                break;
            }
        }
    });
}

pub(crate) fn poll_waveforms(app: &mut App) {
    loop {
        let Some(job) = app.wave_job.as_ref() else {
            return;
        };
        match job.rx.try_recv() {
            Ok((id, Ok(wave))) => {
                app.waveforms.insert(id, wave);
            }
            Ok((id, Err(e))) => {
                // A deterministic failure (corrupt/unsupported audio): don't
                // respawn ffmpeg on every preview rebuild. A reload or a
                // re-import clears the mark.
                app.waveform_failed.insert(id);
                crate::log::line(&format!("waveform load failed: {e}"));
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                app.wave_job = None;
                return;
            }
        }
    }
}

/// Start probing the pooled asset's keyframes, off-thread. The pool preview
/// still works while it runs; `J`/`K` say the probe is in flight.
pub(crate) fn start_keyframes(app: &mut App) {
    if !is_pool(app) || app.keyframe_job.is_some() {
        return;
    }
    let Some(sel) = pool_sel(app) else { return };
    let Some(asset) = app.project.media.get(sel).cloned() else {
        return;
    };
    if !asset.probe.has_video() || app.keyframes.contains_key(&asset.id) {
        return;
    }
    let id = asset.id;
    let project_path = app.project.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    app.keyframe_job = Some(KeyframeJob { asset: id, rx });
    std::thread::spawn(move || {
        let result = keyframes::load(&project_path, &asset).map_err(|e| e.to_string());
        let _ = tx.send((id, result));
    });
}

/// Start extracting the pooled asset's thumbnail, off-thread.
pub(crate) fn start_thumbnail(app: &mut App) {
    if !app.preview_enabled || !is_pool(app) || app.thumb_job.is_some() {
        return;
    }
    let Some(sel) = pool_sel(app) else { return };
    let Some(asset) = app.project.media.get(sel).cloned() else {
        return;
    };
    if !asset.probe.has_video() || app.thumbnails.contains_key(&asset.id) {
        return;
    }
    let id = asset.id;
    let project_path = app.project.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    app.thumb_job = Some(ThumbnailJob { asset: id, rx });
    std::thread::spawn(move || {
        let result = thumbnails::load(&project_path, &asset).map_err(|e| e.to_string());
        let _ = tx.send((id, result));
    });
}

pub(crate) fn poll_thumbnails(app: &mut App) {
    let Some(job) = app.thumb_job.as_ref() else {
        return;
    };
    match job.rx.try_recv() {
        Ok((id, Ok(thumbnail))) => {
            app.thumbnails.insert(id, thumbnail);
        }
        Ok((_, Err(e))) => {
            crate::log::line(&format!("thumbnail load failed: {e}"));
            app.thumb_job = None;
            return;
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            app.thumb_job = None;
            return;
        }
    }
    app.thumb_job = None;
    start_thumbnail(app);
}

/// Start extracting the next missing timeline filmstrip. Only video tracks
/// contribute strips; one worker runs at a time and failed spans are not
/// retried until a project reload.
pub(crate) fn start_filmstrips(app: &mut App) {
    if !app.preview_enabled || !app.filmstrip_enabled || app.filmstrip_job.is_some() {
        return;
    }
    let mut next = None;
    for track in &app.project.timeline.tracks {
        if track.kind != TrackKind::Video {
            continue;
        }
        for seg in &track.segments {
            let TimelineSegment::Clip(c) = seg else {
                continue;
            };
            if c.asset_out <= c.asset_in {
                continue;
            }
            let Some(asset) = app.project.asset(c.asset) else {
                continue;
            };
            if !asset.probe.has_video() {
                continue;
            }
            let key = FilmstripKey::new(c.asset, &c.asset_in, &c.asset_out);
            if app.filmstrips.contains_key(&key)
                || app.filmstrip_failed.contains(&key)
                || app.filmstrip_job.as_ref().is_some_and(|job| job.key == key)
            {
                continue;
            }
            next = Some((key, asset.clone(), c.asset_in, c.asset_out));
            break;
        }
        if next.is_some() {
            break;
        }
    }
    let Some((key, asset, src_in, src_out)) = next else {
        return;
    };
    let project_path = app.project.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    app.filmstrip_job = Some(FilmstripJob { key, rx });
    std::thread::spawn(move || {
        let result =
            filmstrip::load(&project_path, &asset, src_in, src_out).map_err(|e| e.to_string());
        let _ = tx.send((key, result));
    });
}

pub(crate) fn poll_filmstrips(app: &mut App) {
    let Some(job) = app.filmstrip_job.as_ref() else {
        return;
    };
    match job.rx.try_recv() {
        Ok((key, Ok(strip))) => {
            app.filmstrips.insert(key, strip);
        }
        Ok((key, Err(e))) => {
            crate::log::line(&format!("filmstrip load failed: {e}"));
            app.filmstrip_failed.insert(key);
        }
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            app.filmstrip_job = None;
            return;
        }
    }
    app.filmstrip_job = None;
    start_filmstrips(app);
}

pub(crate) fn poll_keyframes(app: &mut App) {
    let Some(job) = app.keyframe_job.as_ref() else {
        return;
    };
    match job.rx.try_recv() {
        Ok((id, Ok(keyframes))) => {
            app.keyframes.insert(id, keyframes.times);
        }
        Ok((_, Err(e))) => {
            crate::log::line(&format!("keyframe probe failed: {e}"));
            // Don't immediately respawn the same failing probe; a press of
            // `J`/`K` retries, and selecting another asset starts its own.
            app.keyframe_job = None;
            return;
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            app.keyframe_job = None;
            return;
        }
    }
    app.keyframe_job = None;
    // The selection may have moved while this probe ran; catch up.
    start_keyframes(app);
}

/// Rebuild the monitor's EDL at the current playhead, off-thread: a proxy
/// render is seconds of ffmpeg, and blocking the key handler froze the UI.
/// A second edit while one runs just marks it dirty — the finished render
/// still warms the cache — and the newest build follows.
/// How much timeline around the playhead the monitor warms, in seconds.
const PREVIEW_BEHIND: f64 = 2.0;
const PREVIEW_AHEAD: f64 = 9.0;
/// Rebuild before the playhead reaches the warmed edge, so playback does not
/// run into the black gap while ffmpeg starts.
const PREVIEW_REBUILD_MARGIN: f64 = 3.0;

/// Wait this long for a cold build to finish before rendering a still: a
/// no-proxy project's EDL lands in a few frames, and a still would flash over
/// it. A proxy build runs longer, so the still fills the gap.
const STILL_AFTER: Duration = Duration::from_millis(150);

fn preview_time(seconds: f64) -> Seconds {
    Seconds::new((seconds.max(0.0) * 1e6).round() as i64, 1_000_000)
}

/// Start a focused rebuild when playback leaves the warmed range. The old
/// EDL keeps playing until the new focus window is ready (`poll_preview`
/// swaps only inside its range), so seeking stays instant.
pub(crate) fn ensure_preview_scope(app: &mut App) {
    if !app.preview_enabled
        || app.preview.is_some()
        || is_pool(app)
        || extend_state(app).is_some()
        || app.stream.is_some()
    {
        return;
    }
    if app
        .preview_scope
        .is_some_and(|scope| scope_needs_rebuild(scope, app.playhead))
    {
        start_preview(app);
    }
}

/// Whether the playhead has left the warmed range (or is close enough to its
/// end that the next window should start rendering).
pub(crate) fn scope_needs_rebuild(scope: (f64, f64), playhead: f64) -> bool {
    playhead < scope.0 || playhead > scope.1 - PREVIEW_REBUILD_MARGIN
}

pub(crate) fn start_preview(app: &mut App) {
    if !app.preview_enabled {
        return;
    }
    // An edit/load invalidates the stream's content; let the new preview
    // replace it. The TCP ffmpeg dies when the job is dropped.
    if app.stream.take().is_some() {
        app.stream_offset = None;
    }
    start_waveforms(app);
    if let Some(old) = app.preview.take() {
        old.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let project = app.project.clone();
    let project_path = app.project.path().to_path_buf();
    // The playhead is the focus: its window renders first, so the monitor can
    // show that picture while the rest still renders.
    let focus = preview_time(app.playhead);
    let scope = (
        preview_time((app.playhead - PREVIEW_BEHIND).max(0.0)),
        preview_time(app.playhead + PREVIEW_AHEAD),
    );
    app.preview_scope = Some((secs_f64(&scope.0), secs_f64(&scope.1)));
    app.preview_ready.clear();
    app.preview_had_render = false;
    // The first ready EDL fills its pending windows with the black file;
    // generating it here, off-thread, keeps its ffmpeg out of the first
    // picture's wait. A cache hit is just a stat.
    if let (Some(video), Some(fps)) = (app.project.video.as_ref(), app.project.fps.as_ref()) {
        let (w, h, fps, path) = (
            video.width,
            video.height,
            *fps,
            app.project.path().to_path_buf(),
        );
        std::thread::spawn(move || {
            let _ = crate::preview::ensure_black_file(w, h, &fps, &path);
        });
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    app.preview = Some(PreviewJob {
        rx,
        cancel: std::sync::Arc::clone(&cancel),
        started: Instant::now(),
    });
    app.preview_progress = Some(PreviewProgress::default());
    std::thread::spawn(move || {
        let progress_tx = tx.clone();
        let mut report = move |done, total, frac| {
            let _ = progress_tx.send(PreviewMsg::Progress { done, total, frac });
        };
        let ready_tx = tx.clone();
        let mut ready = move |build: preview::PreviewBuild, range: (Seconds, Seconds)| {
            let _ = ready_tx.send(PreviewMsg::Ready {
                build,
                range: (secs_f64(&range.0), secs_f64(&range.1)),
            });
        };
        let result = preview::build_composite_preview_windowed_cancel(
            &project,
            &project_path,
            focus,
            Some(scope),
            Some(&cancel),
            &mut report,
            &mut ready,
        )
        .map_err(|e| e.to_string());
        let _ = tx.send(PreviewMsg::Done(result));
    });
}

/// Drain the preview worker: progress feeds the status row, and a completed
/// (non-stale) build loads the monitor at wherever the playhead is now. While
/// the pool is open its asset keeps the monitor — `close_pool` rebuilds.
pub(crate) fn poll_preview(app: &mut App, player: &dyn Mpv) {
    use std::sync::mpsc::TryRecvError;
    loop {
        let Some(res) = app.preview.as_ref().map(|j| j.rx.try_recv()) else {
            return;
        };
        match res {
            Ok(PreviewMsg::Progress { done, total, frac }) => {
                if total > 0 {
                    app.preview_had_render = true;
                }
                app.preview_progress = Some(PreviewProgress { done, total, frac });
            }
            Ok(PreviewMsg::Ready { build, range }) => {
                app.preview_ready.push(range);
                app.last_preview = Some(build.clone());
                // While a playback stream owns the monitor, keep the new EDL
                // ready for the next seek/pause but do not replace the stream.
                if app.stream.is_some() {
                    continue;
                }
                // The pool/extend preview owns the monitor: this partial EDL
                // is not its picture.
                if is_pool(app) || extend_state(app).is_some() {
                    continue;
                }
                let inside = app.playhead >= range.0 && app.playhead < range.1;
                // Only the window the playhead is in may swap the EDL. A
                // paused monitor still ignores windows elsewhere: loading each
                // one would restart the file repeatedly (and show black).
                if !inside {
                    continue;
                }
                // Same hand-off rule as `Done`: until the new EDL's own file
                // reports the landing, `sync` must ignore the pooled clock.
                if app.pool_on_monitor {
                    app.pool_handoff = Some(app.playhead);
                }
                player.load_with_audio(&build.url, Some(app.playhead), build.audio.as_deref());
                app.still_on_monitor = false;
                app.still_at = None;
                // Do not consume `pending_pause`: `Done` still owns it, so
                // the full build keeps the pool/extend hand-off's pause even
                // if mpv resets it across the second load.
                if let Some(paused) = app.pending_pause {
                    player.set_pause(paused);
                }
            }
            Ok(PreviewMsg::Done(result)) => {
                let pool = is_pool(app);
                let extending = extend_state(app).is_some();
                app.preview = None;
                app.preview_progress = None;
                if !app.preview_had_render {
                    // No proxy was needed: the EDL plays the whole timeline,
                    // so a scope would only cause pointless rebuilds.
                    app.preview_scope = None;
                }
                if !pool && !extending {
                    // Extend mode owns the monitor like the pool does: over
                    // the material preview it handed to mpv, whose clock is
                    // translated through `preview_off`. A timeline build
                    // finishing mid-session must not replace that picture
                    // (`exit_extend` reloads when extend leaves).
                    match result {
                        Ok(build) => {
                            app.last_preview = Some(build.clone());
                            if app.stream.is_some() {
                                return;
                            }
                            // Keep ignoring the pooled clock until the EDL's
                            // own file reports the landing (see `sync`).
                            if app.pool_on_monitor {
                                app.pool_handoff = Some(app.playhead);
                            }
                            player.load_with_audio(
                                &build.url,
                                Some(app.playhead),
                                build.audio.as_deref(),
                            );
                            app.still_on_monitor = false;
                            app.still_at = None;
                            if let Some(paused) = app.pending_pause.take() {
                                player.set_pause(paused);
                            }
                        }
                        Err(e) if e == preview::PreviewError::Cancelled.to_string() => return,
                        Err(e) => preview_failed(app, &e.to_string()),
                    }
                }
                return;
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                app.preview = None;
                app.preview_progress = None;
                preview_failed(app, "worker died");
                return;
            }
        }
    }
}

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
    let building = app
        .preview
        .as_ref()
        .is_some_and(|job| job.started.elapsed() >= STILL_AFTER);
    if !building && !app.preview_had_render {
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
            let wanted = app.preview.is_some() || app.preview_had_render;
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

/// Keep the timeline's notice: a monitor problem must not erase what
/// happened to the model (the same rule as the old inline rebuild).
/// A failed rebuild during a hand-off (pool close, extend exit/commit)
/// also gives the hand-off up: the timeline EDL will never land, and
/// `sync` gates on `pool_on_monitor`, so the playhead would ignore mpv
/// forever. The monitor keeps the old (paused) file; the next action's
/// rebuild fixes the picture — and this notice says what didn't.
/// In the pool the pooled asset legitimately owns the monitor: there the
/// flag stands.
pub(crate) fn preview_failed(app: &mut App, why: &str) {
    if !is_pool(app) {
        app.pool_on_monitor = false;
        app.pool_handoff = None;
    }
    let msg = if app.message.is_empty() {
        format!("preview failed: {why}")
    } else {
        format!("{} — preview failed: {why}", app.message)
    };
    app.fail(&msg);
}

// ------------------------------------------------------- server job queue
//
// These are the durable jobs owned by `nile serve` — not `Job` above, which is
// a local import/export worker inside this process.

/// Re-read the server queue now and clamp the panel cursor. Opening `:jobs`
/// calls this once so the panel never shows a stale empty list.
pub(crate) fn refresh_jobs(app: &mut App) -> Result<(), String> {
    // Stamp every attempt: a failed poll must wait the same throttle window,
    // or a down server is retried on every 50 ms tick.
    app.jobs_polled = Some(Instant::now());
    match app.project.jobs() {
        Ok(jobs) => {
            app.jobs = jobs;
            app.jobs_error = None;
            if let Mode::Jobs(state) = &mut app.mode {
                state.sel = state.sel.min(app.jobs.len().saturating_sub(1));
            }
            Ok(())
        }
        Err(e) => {
            let message = e.to_string();
            app.jobs_error = Some(message.clone());
            Err(message)
        }
    }
}

/// Poll while the panel is open; 500 ms is enough for a progress row and
/// keeps `job.list` off the protocol hot path.
pub(crate) fn poll_jobs(app: &mut App) {
    if !matches!(app.mode, Mode::Jobs(_)) {
        return;
    }
    if app
        .jobs_polled
        .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500))
    {
        return;
    }
    let _ = refresh_jobs(app);
}

/// Cancel the row under the cursor. A queued job is dropped immediately; a
/// running one is killed by the server's worker (the panel shows `running`
/// until the child has been reaped).
pub(crate) fn cancel_selected(app: &mut App) {
    let Some(sel) = jobs_sel(app) else { return };
    let Some(job) = app.jobs.get(sel).cloned() else {
        app.set_message("no jobs");
        return;
    };
    match app.project.cancel_job(job.id) {
        Ok(job) => {
            // Report the state the server sent back, not an assumed
            // "cancelled": a running job answers `running` until its child is
            // reaped.
            app.set_message(&format!("job #{} — {}", job.id, job.state.label()));
            let _ = refresh_jobs(app);
        }
        Err(e) => app.fail(&e.to_string()),
    }
}

/// Open the panel and load it once. `:jobs` is an IO command, so it sets the
/// mode itself; `command_key` preserves it.
pub(crate) fn open_jobs(app: &mut App) {
    app.mode = Mode::Jobs(super::JobsState { sel: 0 });
    app.jobs_polled = None;
    match refresh_jobs(app) {
        Ok(()) => {
            let n = app.jobs.len();
            // The keys live in `hints_for`; the message only reports the list.
            app.set_message(&format!("jobs: {n}"));
        }
        Err(e) => app.fail(&e),
    }
}
