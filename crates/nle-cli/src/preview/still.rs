//! One-frame stills for a playhead whose window proxy is not ready yet.
//!
//! A window proxy is seconds of ffmpeg; the still is one frame through the
//! preview graph, so a seek shows the right picture almost immediately while
//! the window renders behind it. Cached under `cache/still`, keyed by the same
//! sliced composite as the window proxy.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use nle_core::{Project, Seconds, VideoSettings, time::secs_f64};

/// The project's still cache directory.
pub(crate) fn still_cache_dir(project_path: &Path) -> PathBuf {
    nle_core::state::cache_dir(project_path).join("still")
}

/// Render (or reuse) the still at `at`, returning its path.
pub(crate) fn ensure_still(project: &Project, project_path: &Path, at: Seconds) -> Option<PathBuf> {
    let fps = project.fps?;
    let frame = Seconds::new(*fps.denom(), *fps.numer());
    // Render at the proxy canvas, not the sequence canvas: the monitor shows
    // a small pane, and a 720p still is a couple of times cheaper than a 4K
    // one. The window proxy it stands in for is the same size.
    let (cw, ch) = project.video.as_ref().map(|v| (v.width, v.height))?;
    let (w, h) = crate::proxy::proxy_canvas((cw, ch), secs_f64(&project.timeline.end()));
    let mut p = project.clone();
    p.video = Some(VideoSettings {
        width: w,
        height: h,
    });
    let hash = crate::proxy::still_hash(&p, at, frame, w, h);
    // Render only the clips at this frame: `still_quiet` trims after the whole
    // graph, so a still 25 min into a source used from 0 would decode from 0.
    // Slicing makes it one composite frame, like a window proxy.
    p.timeline.tracks = crate::proxy::slice_tracks(project, at, at + frame);
    let dir = still_cache_dir(project_path);
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{hash:016x}.png"));
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 0) {
        return Some(path);
    }
    let temp = tempfile::Builder::new()
        .prefix(&format!("{hash:016x}.tmp-"))
        .suffix(".png")
        .tempfile_in(&dir)
        .ok()?;
    nle_ffmpeg::still_quiet(&p, Seconds::from_integer(0), temp.path()).ok()?;
    std::fs::rename(temp.path(), &path).ok()?;
    Some(path)
}

/// Prune this project's cached stills.
pub(crate) fn prune_still(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<crate::proxy::PruneReport, crate::proxy::ProxyError> {
    crate::proxy::prune_at(
        &still_cache_dir(project_path),
        max_age,
        SystemTime::now(),
        dry_run,
    )
}
