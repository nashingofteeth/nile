//! Instant preview: translate the timeline into an mpv `edl://` URL.
//!
//! mpv's EDL protocol concatenates trimmed segments of real files into one
//! virtual timeline — so cuts preview instantly, with no rendering, and the
//! playhead mpv reports back is already in *timeline* coordinates.
//!
//! Gaps become segments of a cached black file: mpv refuses protocol URLs
//! (like `av://lavfi:...`) inside EDL entries for security reasons, but
//! plain files are always allowed. Long gaps are split into chunks no
//! longer than the black file (mpv can't address past a segment's source
//! length), so one black file per geometry serves every gap length.

use std::path::{Path, PathBuf};

use nle_core::timeline::Segment as TimelineSegment;
use nle_core::{Project, Seconds, format_seconds};
use thiserror::Error;

mod audio;
mod black;
mod composite;
pub(crate) mod kitty_relay;
// Stills and the streamed trail only exist for the interactive monitor; the
// headless build reads `build_edl` and prunes caches (`cache_prune`).
#[cfg(feature = "tui")]
pub(crate) mod still;
// Its unit tests are the only headless caller; the module is otherwise the
// interactive Play path.
#[cfg(any(test, feature = "tui"))]
pub(crate) mod stream;
// The window plan also backs `composite_segments`, so bare `nile edl` builds
// the same EDL the monitor does; it stays compiled headless.
mod windows;

use audio::{edl_from_segments, ensure_audio_master};

pub use audio::prune_audio;
pub use black::ensure_black_file;
pub use composite::{ProgressFn, composite_segments};
#[cfg(feature = "tui")]
pub(crate) use stream::StreamJob;
// The tests are the only in-crate caller of the window length; the TUI names
// the production function instead. Docs quote it.
#[cfg(test)]
pub use windows::PROXY_WINDOW_SECS;

// Kept as public paths; the tests are the only in-crate callers, so a plain
// binary build would otherwise flag the re-export as unused.
#[allow(unused_imports)]
pub use audio::preview_audio_cache_dir;
#[allow(unused_imports)]
pub use black::black_cache_dir;

#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("timeline is empty — add clips first")]
    Empty,
    #[error("no video track in timeline")]
    NoVideoTrack,
    #[error("asset #{0} is referenced but missing from the media pool")]
    MissingAsset(u32),
    #[error(transparent)]
    Flatten(#[from] nle_core::FlattenError),
    #[error("timeline has gaps but no output size set — add a clip first")]
    NoSize,
    #[error("no frame rate set — add a clip first")]
    NoFps,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Proxy(#[from] crate::proxy::ProxyError),
    #[cfg(any(test, feature = "tui"))]
    #[error("preview stream: {0}")]
    Stream(String),
    /// The TUI replaced this build with a newer scope.
    #[error("preview build cancelled")]
    Cancelled,
}

/// Whether any unmuted track holds playable material (picture or audio):
/// the monitor has something to build. An empty timeline, or one with only
/// gaps, has nothing to load yet.
#[cfg(any(test, feature = "tui"))]
pub fn has_material(project: &Project) -> bool {
    // Audio-only timelines still need a canvas/fps to build the composite
    // black+audio preview; without a video format there is nothing to render.
    if project.fps.is_none() || project.video.is_none() {
        return false;
    }
    project
        .timeline
        .tracks
        .iter()
        .filter(|track| !track.muted)
        .any(|track| {
            track.segments.iter().any(|segment| {
                matches!(
                    segment,
                    TimelineSegment::Clip(_)
                        | TimelineSegment::Transition(_)
                        | TimelineSegment::Text(_)
                        | TimelineSegment::Adjustment(_)
                        | TimelineSegment::Sequence(_)
                )
            })
        })
}

/// Is `at` inside a blend? A one-frame slice cannot express a partial
/// crossfade (`slice_tracks` keeps the whole blend), so the still skips it and
/// the window proxy handles the transition.
#[cfg(any(test, feature = "tui"))]
pub(crate) fn in_transition(project: &Project, at: Seconds) -> bool {
    composite::transition_spans(project)
        .iter()
        .any(|(start, end)| at >= *start && at < *end)
}

/// A monitor build: the video EDL plus an optional continuous audio master.
/// The audio master is played as an external file so mpv does not rebuild its
/// audio chain at every EDL source switch. It lives under `cache/audio`.
// The shared window plan constructs this on the headless `nile edl` path as
// well (it ignores the ready callback); only the monitor reads the fields.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PreviewBuild {
    pub url: String,
    pub audio: Option<PathBuf>,
    /// The **whole** plan has a unit that needs a proxy render, even if this
    /// scoped build rendered none. Keeps the warm scope alive so playback
    /// rebuilds when it reaches an unrendered effect.
    pub needs_proxy: bool,
}

#[cfg(any(test, feature = "tui"))]
impl From<String> for PreviewBuild {
    fn from(url: String) -> Self {
        Self {
            url,
            audio: None,
            needs_proxy: false,
        }
    }
}

#[cfg(any(test, feature = "tui"))]
impl From<&str> for PreviewBuild {
    fn from(url: &str) -> Self {
        Self {
            url: url.to_string(),
            audio: None,
            needs_proxy: false,
        }
    }
}

/// Called after each proxy window finishes rendering: the built-so-far EDL
/// (pending windows are black gaps) and the timeline range that just became
/// ready. The TUI uses the range to decide whether switching now would
/// interrupt playback.
pub type ReadyFn<'a> = &'a mut dyn FnMut(PreviewBuild, (Seconds, Seconds));

/// Quote an EDL value with the `%len%` scheme. Allowed (and required) when
/// the value contains `,` or `;` — we always quote, so nothing is special.
pub fn edl_quote(value: &str) -> String {
    format!("%{}%{}", value.len(), value)
}

/// One preview segment in timeline order.
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    Clip {
        path: PathBuf,
        /// Source in-point (seconds).
        start: Seconds,
        /// Segment duration (seconds).
        length: Seconds,
    },
    Gap {
        length: Seconds,
    },
}

/// Flatten track `ti` into ordered preview segments. A track shorter than
/// the timeline is padded with a trailing gap, so the monitor spans the
/// whole timeline instead of stopping at the track's own end. `ti` is the
/// original root track index; nested child extras are not addressable by
/// root track number.
pub fn segments(
    project: &Project,
    ti: usize,
    project_path: &Path,
) -> Result<Vec<Segment>, PreviewError> {
    // Flatten before picking the track so nested base/extra tracks are laid
    // out like a flat timeline and child raw leaves can still use `edl://`.
    // Root track numbers keep addressing the original root track's base
    // track; child extra tracks stay in the flattened timeline for composite
    // planning but never shift `--track N`.
    let flat = crate::proxy::flatten_active_mapped(project)?;
    let flat_ti = *flat.root_tracks.get(ti).ok_or(PreviewError::NoVideoTrack)?;
    let project = flat.project.as_ref();
    let track = project
        .timeline
        .track(flat_ti)
        .ok_or(PreviewError::NoVideoTrack)?;
    let total = project.timeline.end();
    if track.segments.is_empty() {
        // An empty track is all gap — preview the whole timeline as black
        // (unless the timeline itself is empty).
        return if total > Seconds::from_integer(0) {
            Ok(vec![Segment::Gap { length: total }])
        } else {
            Err(PreviewError::Empty)
        };
    }

    let mut segs = Vec::new();
    for seg in &track.segments {
        // Effects, a retime, a transition and an off-sequence size can't be
        // expressed by `edl://`: play the rendered proxy instead of the raw
        // source.
        if crate::proxy::needs_proxy(project, seg) {
            let p = crate::proxy::proxy_for(project, seg, project_path)?;
            segs.push(Segment::Clip {
                path: p,
                start: Seconds::from_integer(0),
                length: seg.duration(),
            });
            continue;
        }
        match seg {
            TimelineSegment::Clip(c) => {
                let asset = project
                    .asset(c.asset)
                    .ok_or(PreviewError::MissingAsset(c.asset))?;
                segs.push(Segment::Clip {
                    path: asset.path.clone(),
                    start: c.asset_in,
                    length: c.duration(),
                });
            }
            TimelineSegment::Gap(g) => segs.push(Segment::Gap { length: g.duration }),
            // `needs_proxy` covers transitions and text; keep a safe fallback.
            TimelineSegment::Transition(tr) => segs.push(Segment::Gap { length: tr.dur }),
            TimelineSegment::Text(t) => segs.push(Segment::Gap { length: t.duration }),
            TimelineSegment::Adjustment(a) => segs.push(Segment::Gap { length: a.duration }),
            TimelineSegment::Sequence(nested) => {
                return Err(nle_core::FlattenError::Slice {
                    sequence: project.active_id(),
                    detail: format!("nested segment #{} was not flattened", nested.id),
                }
                .into());
            }
        }
    }
    let tail = total - track.end();
    if tail > Seconds::from_integer(0) {
        segs.push(Segment::Gap { length: tail });
    }
    Ok(segs)
}

/// Length of the cached black filler file in seconds. Gaps longer than
/// this are emitted as multiple EDL entries (mpv can't seek past a
/// segment's source length).
pub const BLACK_FILE_SECS: i64 = 10;
/// Render segments to EDL entries (the part after `edl://`).
/// `black` is required only when a gap exists. Gaps longer than the
/// black file are split into `BLACK_FILE_SECS`-sized chunks.
pub fn assemble_edl(segments: &[Segment], black: Option<&Path>) -> Result<String, PreviewError> {
    let mut entries = Vec::new();
    for seg in segments {
        match seg {
            Segment::Clip {
                path,
                start,
                length,
            } => entries.push(format!(
                "{},{}",
                edl_quote(&path.display().to_string()),
                fmt_entry(*start, *length)
            )),
            Segment::Gap { length } => {
                let black = black.ok_or(PreviewError::NoSize)?;
                let quoted = edl_quote(&black.display().to_string());
                let chunk = Seconds::from_integer(BLACK_FILE_SECS);
                let mut remaining = *length;
                while remaining > chunk {
                    entries.push(format!("{quoted},0,{}", format_seconds(&chunk)));
                    remaining -= chunk;
                }
                entries.push(format!("{quoted},0,{}", format_seconds(&remaining)));
            }
        }
    }
    Ok(entries.join(";"))
}

fn fmt_entry(start: Seconds, length: Seconds) -> String {
    format!("{},{}", format_seconds(&start), format_seconds(&length))
}

/// A single-source preview for extend mode: mpv position 0 corresponds
/// to `origin` in timeline coordinates, so clip previews seek by
/// `(playhead - origin) × rate` (black previews use rate 1). Clip previews
/// show the armed asset's real frames across the whole workable range; black
/// previews (gap work, which has no material) show blank.
#[cfg(any(test, feature = "tui"))]
pub struct ExtendPreview {
    pub url: String,
    /// Exact timeline position of mpv position 0.
    pub origin: Seconds,
}

/// Material preview for a clip-armed edge: the asset trimmed to the
/// source span covering the workable range. `origin` is the exact timeline
/// position mpv 0 maps to; `src_start`/`length` are asset-relative.
#[cfg(any(test, feature = "tui"))]
pub fn build_clip_preview(
    path: &Path,
    src_start: Seconds,
    length: Seconds,
    origin: Seconds,
) -> ExtendPreview {
    ExtendPreview {
        url: format!(
            "edl://{},{}",
            edl_quote(&path.display().to_string()),
            fmt_entry(src_start, length)
        ),
        origin,
    }
}

/// Blank preview for gap-armed edges: the cached black file, repeated
/// in `BLACK_FILE_SECS` chunks to cover `length` (mpv can't address
/// past a segment's source length, so — like timeline gaps — long spans
/// become multiple entries). No loop flag needed: seeks stay valid
/// across the whole span.
#[cfg(any(test, feature = "tui"))]
pub fn build_black_preview(
    project: &Project,
    project_path: &Path,
    origin: Seconds,
    length: Seconds,
) -> Result<ExtendPreview, PreviewError> {
    let size = project.video.as_ref().ok_or(PreviewError::NoSize)?;
    let fps = project.fps.ok_or(PreviewError::NoFps)?;
    let black = ensure_black_file(size.width, size.height, &fps, project_path)?;
    let url = format!(
        "edl://{}",
        assemble_edl(&[Segment::Gap { length }], Some(&black))?
    );
    Ok(ExtendPreview { url, origin })
}

/// How far past the timeline end a gap-armed preview reaches. Repeating
/// the 10s black file costs ~40 bytes per chunk in the URL, so an hour
/// of navigable black is cheap; the terminal row projects beyond it
/// anyway (mpv simply holds black past the last chunk).
#[cfg(feature = "tui")]
pub const EXTEND_PREVIEW_SECS: i64 = 3600;

/// Build the full `edl://` URL for track `ti`, generating the black gap
/// file if the timeline has gaps. A single track is the debugging view
/// (`nile edl --track N`); the monitor — and bare `nile edl` — plays the
/// composite (see `build_composite_edl`).
pub fn build_edl(
    project: &Project,
    project_path: &Path,
    ti: usize,
) -> Result<String, PreviewError> {
    edl_from_segments(project, project_path, &segments(project, ti, project_path)?)
}

/// Build the `edl://` URL for the whole timeline — the composite of every
/// unmuted video track, topmost clip winning. This is what the monitor
/// plays, so a gap falls through to the layer below.
pub fn build_composite_edl(project: &Project, project_path: &Path) -> Result<String, PreviewError> {
    edl_from_segments(
        project,
        project_path,
        &composite_segments(project, project_path)?,
    )
}

/// Build the monitor's EDL and render its continuous audio master. The audio
/// master is optional: if it fails, the EDL still plays its own per-segment
/// audio (with the known seam hiccups).
///
/// The TUI uses `build_composite_preview_windowed_cancel` (playhead-first ready
/// builds); this is the non-progressive form, kept for tests and callers that
/// do not need partial EDLs.
#[cfg(test)]
pub fn build_composite_preview_with(
    project: &Project,
    project_path: &Path,
    progress: ProgressFn<'_>,
) -> Result<PreviewBuild, PreviewError> {
    build_composite_preview_windowed(
        project,
        project_path,
        Seconds::from_integer(0),
        None,
        progress,
        &mut |_, _| {},
    )
}

/// Longest timeline that still pays the continuous audio master on a scoped
/// monitor build. Each proxy carries its own AAC stream (`initial_padding`
/// per file), so hard cuts between proxies leave a ~50 ms near-silent seam;
/// the continuous master removes it. A short show can afford the render; an
/// 84-minute one cannot, so it keeps the per-segment audio fallback.
#[cfg(any(test, feature = "tui"))]
const PREVIEW_AUDIO_MASTER_MAX_SECS: i64 = 600;

/// Whether a build attaches the continuous audio master. An unscoped build
/// (the non-progressive `build_composite_preview_with`, tests and callers
/// that want one EDL) always does; a scoped monitor build only when the
/// timeline is short enough that the master render does not dominate startup.
/// (`nile edl` uses `build_composite_edl`, which prints no audio master.)
#[cfg(any(test, feature = "tui"))]
pub(crate) fn use_audio_master(scope: Option<(Seconds, Seconds)>, end: Seconds) -> bool {
    scope.is_none() || end <= Seconds::from_integer(PREVIEW_AUDIO_MASTER_MAX_SECS)
}

/// The monitor's progressive build: render proxy windows in playhead-first
/// order, calling `ready` with a playable partial EDL after each window, and
/// return the completed build. `focus` is the timeline position to serve first
/// (the TUI passes its playhead; `nile edl` passes 0 and renders everything).
#[cfg(test)]
pub fn build_composite_preview_windowed(
    project: &Project,
    project_path: &Path,
    focus: Seconds,
    scope: Option<(Seconds, Seconds)>,
    progress: ProgressFn<'_>,
    ready: ReadyFn<'_>,
) -> Result<PreviewBuild, PreviewError> {
    build_composite_preview_windowed_cancel(
        project,
        project_path,
        focus,
        scope,
        None,
        progress,
        ready,
    )
}

/// `build_composite_preview_windowed` with a cancel flag: the TUI sets it
/// when a far seek replaces the scope, so the old worker stops between windows
/// instead of rendering the whole stale plan.
#[cfg(any(test, feature = "tui"))]
pub fn build_composite_preview_windowed_cancel(
    project: &Project,
    project_path: &Path,
    focus: Seconds,
    scope: Option<(Seconds, Seconds)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    progress: ProgressFn<'_>,
    ready: ReadyFn<'_>,
) -> Result<PreviewBuild, PreviewError> {
    build_composite_preview_windowed_len(
        project,
        project_path,
        focus,
        windows::proxy_window(),
        scope,
        cancel,
        progress,
        ready,
    )
}

/// `build_composite_preview_windowed` with an explicit window length: the
/// production constant is 6 s, but a test can shrink it to prove the ready
/// callback's shape without rendering six seconds per window.
// The internal seam carries the plan, scope, cancel and both callbacks; the
// public wrappers keep the surface small.
#[cfg(any(test, feature = "tui"))]
#[allow(clippy::too_many_arguments)]
pub(super) fn build_composite_preview_windowed_len(
    project: &Project,
    project_path: &Path,
    focus: Seconds,
    window: Seconds,
    scope: Option<(Seconds, Seconds)>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    progress: ProgressFn<'_>,
    ready: ReadyFn<'_>,
) -> Result<PreviewBuild, PreviewError> {
    // The focus unit is cut shorter than the rest: the first picture lands
    // sooner while the surrounding windows amortise ffmpeg's startup.
    let focus_window = Seconds::new(1, 1);
    let units = windows::plan_focus(project, window, scope.map(|_| focus), focus_window)?;
    // A scoped build on a short timeline keeps the continuous master, so a
    // hard cut between proxies has no AAC-priming seam; a long show skips it
    // because the master render would dominate startup. The full build always
    // keeps it.
    let (segs, audio) = windows::run(
        project,
        project_path,
        &units,
        focus,
        scope,
        use_audio_master(scope, project.timeline.end()),
        cancel,
        progress,
        ready,
    )?;
    let url = edl_from_segments(project, project_path, &segs)?;
    Ok(PreviewBuild {
        url,
        audio,
        needs_proxy: units.iter().any(windows::Unit::needs_render),
    })
}
#[cfg(test)]
mod tests;
