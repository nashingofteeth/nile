use std::path::{Path, PathBuf};

use nle_core::time::secs_f64;
use nle_core::timeline::{Segment, Track, TrackKind};
use nle_core::{Project, VideoSettings};
use nle_ffmpeg::graph::ExportSpec;
use nle_ffmpeg::{Encoder, export_quiet_progress};

use super::cache::{complete, tmp_file};
use super::key::proxy_hash;
use super::{ProxyError, proxy_cache_dir};

/// The proxy's longest side for a long sequence. The monitor is a small
/// window, so rendering the full sequence canvas (a 4K show) makes the first
/// play wait minutes for pixels nobody sees. A proxy is only ever scaled
/// *down* to this edge.
const PROXY_MAX_EDGE: u32 = 1280;

/// A sequence at most this long renders its proxy at the sequence canvas: a
/// short clip's first render is cheap enough, and the monitor then never
/// upscales a 1280 proxy during a slow move (the shimmer the fast lane is
/// fixing).
const PROXY_FULL_DURATION: f64 = 30.0;

fn floor_even(n: u32) -> u32 {
    (n.max(2)) & !1
}

fn round_even(n: f64) -> u32 {
    (((n / 2.0).round() as u32).max(1)) * 2
}

/// The size a proxy renders at for a sequence of `duration` seconds.
///
/// A short sequence keeps its full canvas (even axes; never upscaled). A long
/// sequence caps its long edge at [`PROXY_MAX_EDGE`], both axes by the same
/// factor, rounded to the nearest even pixel (H.264/yuv420p requires even
/// dimensions). A canvas already within the cap is never upscaled; a 1-px
/// axis becomes 2 (H.264's minimum).
///
/// Pass the whole sequence's duration, not a render window's: a 4K show cut
/// into 6 s preview windows must still cap at [`PROXY_MAX_EDGE`].
pub(crate) fn proxy_canvas(canvas: (u32, u32), duration: f64) -> (u32, u32) {
    let (w, h) = canvas;
    let long = w.max(h);
    if duration <= PROXY_FULL_DURATION || long <= PROXY_MAX_EDGE {
        return (floor_even(w), floor_even(h));
    }
    let factor = PROXY_MAX_EDGE as f64 / long as f64;
    // Round to the *nearest* even pixel, not down to the previous one: 720 px
    // scaled by 1280/1281 is 719.44, and flooring would lose 2 px of height.
    (round_even(w as f64 * factor), round_even(h as f64 * factor))
}

/// Render `project` into the cache under `hash` (if it isn't there yet) and
/// return the path. The render goes to a temp name (still ending in `.mp4` so
/// ffmpeg can infer the muxer) and is renamed into place, so a crash mid-render
/// can't leave a half-written file that a later run would serve.
pub(super) fn render_cached(
    project: &Project,
    hash: u64,
    duration: f64,
    size: (u32, u32),
    progress: &mut dyn FnMut(f64),
    project_path: &Path,
) -> Result<PathBuf, ProxyError> {
    let dir = proxy_cache_dir(project_path);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{hash:x}.mp4"));
    if complete(&path) {
        return Ok(path);
    }
    // The caller chose this size from the canvas and duration, and hashed it.
    let mut p = project.clone();
    p.video = Some(VideoSettings {
        width: size.0,
        height: size.1,
    });
    let tmp = dir.join(tmp_file(&format!("{hash:x}")));
    let mut spec = ExportSpec {
        output: tmp.clone(),
        // Try the platform encoder first — a proxy is exactly the "cheap
        // preview" case hardware exists for — and retry on CPU below.
        encoder: nle_ffmpeg::hardware_encoder(),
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
    if let Err(e) = export_quiet_progress(&p, &spec, &mut report) {
        // A hardware encoder that can't initialise (no GPU, no device node)
        // must not break the monitor: drop the half-written temp and retry
        // once in software at the same size and settings.
        let _ = std::fs::remove_file(&tmp);
        if !spec.encoder.is_hardware() {
            return Err(e.into());
        }
        spec.encoder = Encoder::Cpu;
        if let Err(e) = export_quiet_progress(&p, &spec, &mut report) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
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
    let duration = secs_f64(&seg.duration());
    let (pw, ph) = proxy_canvas((w, h), secs_f64(&project.timeline.end()));
    let hash = proxy_hash(project, seg, pw, ph);

    let mut p = project.clone();
    p.timeline.tracks = vec![Track {
        kind: TrackKind::Video,
        muted: false,
        segments: vec![seg.clone()],
    }];
    render_cached(&p, hash, duration, (pw, ph), progress, project_path)
}
