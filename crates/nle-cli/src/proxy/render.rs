use std::path::{Path, PathBuf};

use nle_core::Project;
use nle_core::time::secs_f64;
use nle_core::timeline::{Segment, Track, TrackKind};
use nle_ffmpeg::graph::ExportSpec;
use nle_ffmpeg::{Encoder, export_quiet_progress};

use super::cache::{complete, tmp_file};
use super::key::proxy_hash;
use super::{ProxyError, proxy_cache_dir};


/// Render `project` into the cache under `hash` (if it isn't there yet) and
/// return the path. The render goes to a temp name (still ending in `.mp4` so
/// ffmpeg can infer the muxer) and is renamed into place, so a crash mid-render
/// can't leave a half-written file that a later run would serve.
pub(super) fn render_cached(
    project: &Project,
    hash: u64,
    duration: f64,
    progress: &mut dyn FnMut(f64),
    project_path: &Path,
) -> Result<PathBuf, ProxyError> {
    let dir = proxy_cache_dir(project_path);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{hash:x}.mp4"));
    if complete(&path) {
        return Ok(path);
    }
    let tmp = dir.join(tmp_file(&format!("{hash:x}")));
    let spec = ExportSpec {
        output: tmp.clone(),
        encoder: Encoder::Cpu,
        crf: 18,
        preset: "ultrafast".into(),
        bitrate: "8M".into(),
        audio: nle_ffmpeg::AudioCodec::Aac,
    };
    // Quiet: this runs from the monitor's reload, so ffmpeg's chatter would
    // paint over the TUI. A failure still carries the reason. The render's
    // `-progress` stream becomes the fraction of `duration` this proxy has
    // finished.
    let mut report = |seconds: f64| {
        if duration > 0.0 {
            progress((seconds / duration).clamp(0.0, 1.0));
        }
    };
    if let Err(e) = export_quiet_progress(project, &spec, &mut report) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// The cached proxy for `seg`, rendering it on demand. The segment is put
/// on a track of its own and handed to the export graph compiler — which
/// already applies effects and blends transitions — so the proxy is the
/// one source of truth for "what this segment looks like".
pub fn proxy_for(
    project: &Project,
    seg: &Segment,
    project_path: &Path,
) -> Result<PathBuf, ProxyError> {
    proxy_for_with(project, seg, &mut |_| {}, project_path)
}

/// [`proxy_for`] reporting this render's fraction (0–1).
pub fn proxy_for_with(
    project: &Project,
    seg: &Segment,
    progress: &mut dyn FnMut(f64),
    project_path: &Path,
) -> Result<PathBuf, ProxyError> {
    let (w, h) = match &project.video {
        Some(v) => (v.width, v.height),
        None => return Err(ProxyError::NoSettings),
    };
    if project.fps.is_none() {
        return Err(ProxyError::NoSettings);
    }
    let hash = proxy_hash(project, seg, w, h);
    let duration = secs_f64(&seg.duration());

    let mut p = project.clone();
    p.timeline.tracks = vec![Track {
        kind: TrackKind::Video,
        muted: false,
        segments: vec![seg.clone()],
    }];
    render_cached(&p, hash, duration, progress, project_path)
}
