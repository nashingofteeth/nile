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

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nle_core::timeline::{Effect, Segment as TimelineSegment, Track, TransitionSource};
use nle_core::{Project, Seconds, format_seconds};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("timeline is empty — add clips first")]
    Empty,
    #[error("no video track in timeline")]
    NoVideoTrack,
    #[error("asset #{0} is referenced but missing from the media pool")]
    MissingAsset(u32),
    #[error("timeline has gaps but no output size set — add a clip first")]
    NoSize,
    #[error("no frame rate set — add a clip first")]
    NoFps,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Proxy(#[from] crate::proxy::ProxyError),
}

/// A monitor build: the video EDL plus an optional continuous audio master.
/// The audio master is played as an external file so mpv does not rebuild its
/// audio chain at every EDL source switch. It lives under `cache/audio`.
#[derive(Debug, Clone)]
pub struct PreviewBuild {
    pub url: String,
    pub audio: Option<PathBuf>,
}

impl From<String> for PreviewBuild {
    fn from(url: String) -> Self {
        Self { url, audio: None }
    }
}

impl From<&str> for PreviewBuild {
    fn from(url: &str) -> Self {
        Self {
            url: url.to_string(),
            audio: None,
        }
    }
}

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
/// whole timeline instead of stopping at the track's own end.
pub fn segments(
    project: &Project,
    ti: usize,
    project_path: &Path,
) -> Result<Vec<Segment>, PreviewError> {
    let track = project
        .timeline
        .track(ti)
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
            // `needs_proxy` covers transitions; keep a safe fallback.
            TimelineSegment::Transition(tr) => segs.push(Segment::Gap { length: tr.dur }),
        }
    }
    let tail = total - track.end();
    if tail > Seconds::from_integer(0) {
        segs.push(Segment::Gap { length: tail });
    }
    Ok(segs)
}

/// One interval of the composite: `[start, end)` and what plays there.
#[derive(Debug)]
struct Window<'a> {
    start: Seconds,
    end: Seconds,
    kind: WindowKind<'a>,
}

#[derive(Debug)]
enum WindowKind<'a> {
    /// One track's material: `edl://` plays the segment (or its proxy),
    /// offset into it.
    Segment(&'a TimelineSegment, Seconds),
    /// More than one track contributes audio, **or** the top layer is masked
    /// (a crop) with picture below it — both need the rendered composite
    /// rather than one source's EDL entry.
    Mix,
    /// Every track is a gap: black.
    Gap,
}

/// The composite plan: the union of every unmuted track's cut points, with the
/// topmost segment picked per interval. A clip **or a transition** wins over
/// the layers below it — a transition is rendered material (its proxy), not a
/// hole; a gap falls through.
fn composite_windows(project: &Project) -> Result<Vec<Window<'_>>, PreviewError> {
    let total = project.timeline.end();
    if total <= Seconds::from_integer(0) {
        return Err(PreviewError::Empty);
    }
    // Stacking order is bottom→top, so the last video track is on top.
    let video: Vec<&Track> = project
        .timeline
        .video_tracks()
        .filter(|t| !t.muted)
        .collect();
    let audio: Vec<&Track> = project
        .timeline
        .audio_tracks()
        .filter(|t| !t.muted)
        .collect();
    // Union of every unmuted track's segment boundaries. Audio tracks are in
    // the cut set too: a composite span starts and ends where their material
    // does. A fully-muted video timeline is not an error — it plays black, as
    // a traditional editor shows.
    let mut cuts = vec![Seconds::from_integer(0), total];
    for t in video.iter().chain(audio.iter()) {
        let mut acc = Seconds::from_integer(0);
        for seg in &t.segments {
            cuts.push(acc);
            acc += seg.duration();
            cuts.push(acc);
        }
    }
    cuts.sort();
    cuts.dedup();

    let mut windows = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if b <= a {
            continue;
        }
        // The topmost track with material (a clip or a transition) covering
        // `[a, b)`; a gap falls through to the layer below.
        let picked = video.iter().enumerate().rev().find_map(|(vi, t)| {
            let si = t.index_at(a)?;
            match &t.segments[si] {
                TimelineSegment::Clip(_) | TimelineSegment::Transition(_) => {
                    Some((vi, &t.segments[si], t.start_of(si)))
                }
                TimelineSegment::Gap(_) => None,
            }
        });
        // The monitor's sound for a window is the picked source's own audio;
        // the export sums every track's. A window where any *other* track is
        // audible needs the rendered composite (or the mix is wrong — or, with
        // an audio track, silent).
        let mixed = other_track_has_audio(
            project,
            &video,
            &audio,
            a,
            picked.as_ref().map(|(vi, ..)| *vi),
        );
        // A cropped or scaled-down layer is transparent at its edges, so a
        // lower picture must show through: only the export's overlay can do it.
        let masked = match &picked {
            Some((vi, seg, _)) => {
                masks_edges(project, seg) && lower_track_has_video(&video, *vi, a)
            }
            None => false,
        };
        let kind = match picked {
            _ if mixed || masked => WindowKind::Mix,
            Some((_, seg, seg_start)) => WindowKind::Segment(seg, a - seg_start),
            None => WindowKind::Gap,
        };
        windows.push(Window {
            start: a,
            end: b,
            kind,
        });
    }
    Ok(windows)
}

/// Does this segment carry sound? (A transition carries its sides'.)
fn audible(project: &Project, seg: &TimelineSegment) -> bool {
    let heard = |id: u32| project.asset(id).is_some_and(|a| a.probe.has_audio());
    match seg {
        TimelineSegment::Clip(c) => heard(c.asset),
        TimelineSegment::Transition(t) => {
            t.a.asset().is_some_and(heard) || t.b.asset().is_some_and(heard)
        }
        TimelineSegment::Gap(_) => false,
    }
}

/// Is any track other than the picked video track audible at `at`? The picked
/// one is what the cheap path already plays.
fn other_track_has_audio(
    project: &Project,
    video: &[&Track],
    audio: &[&Track],
    at: Seconds,
    picked: Option<usize>,
) -> bool {
    let audible_at = |t: &Track| {
        t.index_at(at)
            .is_some_and(|si| audible(project, &t.segments[si]))
    };
    video
        .iter()
        .enumerate()
        .any(|(vi, t)| Some(vi) != picked && audible_at(t))
        || audio.iter().any(|t| audible_at(t))
}

/// Does this segment leave transparent canvas (a crop, or a scale-down)? The
/// monitor then needs the layers below composited, not the clip's own proxy.
fn masks_edges(project: &Project, seg: &TimelineSegment) -> bool {
    match seg {
        TimelineSegment::Clip(c) => project
            .asset(c.asset)
            .and_then(|a| a.video_size())
            .is_some_and(|size| Effect::masks(&c.effects, size)),
        // A transition side can carry its neighbour's effects; the blend is
        // rendered material, so ask the same question of both sides.
        TimelineSegment::Transition(t) => [&t.a, &t.b].into_iter().any(|side| match side {
            TransitionSource::Clip { asset, effects, .. } => project
                .asset(*asset)
                .and_then(|a| a.video_size())
                .is_some_and(|size| Effect::masks(effects, size)),
            TransitionSource::Black => false,
        }),
        TimelineSegment::Gap(_) => false,
    }
}

/// Is any track *below* `picked` showing picture at `at`? `video` is in
/// stacking order (bottom first), so everything before `picked` is underneath.
fn lower_track_has_video(video: &[&Track], picked: usize, at: Seconds) -> bool {
    video[..picked].iter().any(|t| {
        t.index_at(at).is_some_and(|si| {
            matches!(
                t.segments[si],
                TimelineSegment::Clip(_) | TimelineSegment::Transition(_)
            )
        })
    })
}

/// Spans that must be rendered as a composite: runs of `Mix` windows, widened
/// to contain any transition they straddle — a partial crossfade isn't
/// expressible (`xfade` always blends 0→1) — then merged.
///
/// Widening only moves a bound to a transition's edge, which is itself a cut
/// point, so every span still starts and ends on a window boundary.
fn composite_spans(
    windows: &[Window<'_>],
    transitions: &[(Seconds, Seconds)],
) -> Vec<(Seconds, Seconds)> {
    let mut spans: Vec<(Seconds, Seconds)> = Vec::new();
    for w in windows {
        if !matches!(w.kind, WindowKind::Mix) {
            continue;
        }
        match spans.last_mut() {
            Some(last) if last.1 == w.start => last.1 = w.end,
            _ => spans.push((w.start, w.end)),
        }
    }
    loop {
        let mut grew = false;
        for span in spans.iter_mut() {
            for &(ts, te) in transitions {
                if ts < span.1 && te > span.0 && (ts < span.0 || te > span.1) {
                    span.0 = span.0.min(ts);
                    span.1 = span.1.max(te);
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    spans.sort_by_key(|s| s.0);
    let mut merged: Vec<(Seconds, Seconds)> = Vec::new();
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.0 <= last.1 => last.1 = last.1.max(span.1),
            _ => merged.push(span),
        }
    }
    merged
}

/// Every transition's `[start, end)` on an unmuted video track.
fn transition_spans(project: &Project) -> Vec<(Seconds, Seconds)> {
    let mut out = Vec::new();
    for track in project.timeline.video_tracks().filter(|t| !t.muted) {
        let mut pos = Seconds::from_integer(0);
        for seg in &track.segments {
            let end = pos + seg.duration();
            if matches!(seg, TimelineSegment::Transition(_)) {
                out.push((pos, end));
            }
            pos = end;
        }
    }
    out
}

/// Flatten the video tracks into one preview sequence, topmost first: at
/// each instant the highest unmuted video track with material wins, and only
/// where every track is a gap does the preview show black. This is what the
/// monitor plays, so a gap in an upper layer reveals the layer below rather
/// than stopping playback.
///
/// Two things `edl://` can't express go through the proxy cache:
/// - a segment with effects, a non-1× retime, a transition, or an
///   off-sequence picture size — that window plays the rendered segment,
///   offset into it like any source;
/// - a window where another track is audible — that span plays the rendered
///   *composite* (video `overlay`ed, audio `amix`ed), merged with its
///   neighbours so one render covers the run.
///
/// Render progress: `(finished, total, fraction of the render in flight)`.
pub type ProgressFn<'a> = &'a mut dyn FnMut(usize, usize, f64);

pub fn composite_segments(
    project: &Project,
    project_path: &Path,
) -> Result<Vec<Segment>, PreviewError> {
    composite_segments_with(project, project_path, &mut |_, _, _| {})
}

/// One proxy plan step. `Window` may or may not need a proxy; `Span` always
/// renders a composite. Kept as a list so the caller can count the renders
/// before starting (the status row needs "2/5").
enum Step<'a> {
    Window(Window<'a>),
    Span(Seconds, Seconds),
}

/// [`composite_segments`] with render progress: `(finished, total, fraction of
/// the one in flight)`.
pub fn composite_segments_with(
    project: &Project,
    project_path: &Path,
    progress: ProgressFn<'_>,
) -> Result<Vec<Segment>, PreviewError> {
    let steps = composite_steps(project)?;
    let total = steps
        .iter()
        .filter(|s| step_needs_proxy(project, s))
        .count();
    // Announce the plan before the first render, so a fully cached build still
    // shows "0/2" instead of "building…" until it finishes.
    progress(0, total, 0.0);
    let mut done = 0;
    let mut segs: Vec<Segment> = Vec::new();
    for step in steps {
        match step {
            Step::Window(window) => {
                push_window(
                    project,
                    project_path,
                    &window,
                    &mut segs,
                    &mut *progress,
                    &mut done,
                    total,
                )?;
            }
            Step::Span(start, end) => {
                let mut report = |f: f64| progress(done, total, f);
                let path = crate::proxy::composite_proxy_with(
                    project,
                    start,
                    end,
                    &mut report,
                    project_path,
                )?;
                done += 1;
                segs.push(Segment::Clip {
                    path,
                    start: Seconds::from_integer(0),
                    length: end - start,
                });
            }
        }
    }
    Ok(segs)
}

/// Build the ordered plan without rendering anything: windows outside a mix
/// span, and the spans themselves.
fn composite_steps(project: &Project) -> Result<Vec<Step<'_>>, PreviewError> {
    let windows = composite_windows(project)?;
    let spans = composite_spans(&windows, &transition_spans(project));
    let mut it = windows.into_iter().peekable();
    let mut steps = Vec::new();
    for (start, end) in spans {
        while it.peek().is_some_and(|w| w.start < start) {
            if let Some(w) = it.next() {
                steps.push(Step::Window(w));
            }
        }
        steps.push(Step::Span(start, end));
        while it.peek().is_some_and(|w| w.end <= end) {
            it.next();
        }
    }
    for w in it {
        steps.push(Step::Window(w));
    }
    Ok(steps)
}

fn step_needs_proxy(project: &Project, step: &Step<'_>) -> bool {
    match step {
        Step::Span(..) => true,
        Step::Window(w) => window_needs_proxy(project, w),
    }
}

fn window_needs_proxy(project: &Project, window: &Window<'_>) -> bool {
    match &window.kind {
        WindowKind::Segment(seg, _) => crate::proxy::needs_proxy(project, seg),
        WindowKind::Mix | WindowKind::Gap => false,
    }
}

/// One non-composite window: its own source, its proxy, or black.
fn push_window(
    project: &Project,
    project_path: &Path,
    window: &Window<'_>,
    segs: &mut Vec<Segment>,
    progress: ProgressFn<'_>,
    done: &mut usize,
    total: usize,
) -> Result<(), PreviewError> {
    let len = window.end - window.start;
    match &window.kind {
        WindowKind::Gap => push_gap(segs, len),
        WindowKind::Segment(seg, offset) => {
            if crate::proxy::needs_proxy(project, seg) {
                let mut report = |f: f64| progress(*done, total, f);
                let path = crate::proxy::proxy_for_with(project, seg, &mut report, project_path)?;
                *done += 1;
                segs.push(Segment::Clip {
                    path,
                    start: *offset,
                    length: len,
                });
            } else if let TimelineSegment::Clip(c) = seg {
                let asset = project
                    .asset(c.asset)
                    .ok_or(PreviewError::MissingAsset(c.asset))?;
                segs.push(Segment::Clip {
                    path: asset.path.clone(),
                    // `offset` is inside the clip: offset into its source.
                    start: c.asset_in + *offset,
                    length: len,
                });
            }
            // Nothing else reaches here: only a clip gets through without a
            // proxy, since every transition needs one.
        }
        WindowKind::Mix => {
            debug_assert!(false, "a mix window is always inside a composite span");
            push_gap(segs, len);
        }
    }
    Ok(())
}

/// Append a gap, fusing it with a preceding gap so a black span is one
/// entry.
fn push_gap(segs: &mut Vec<Segment>, length: Seconds) {
    if let Some(Segment::Gap { length: last }) = segs.last_mut() {
        *last += length;
    } else {
        segs.push(Segment::Gap { length });
    }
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
/// to `origin` in timeline coordinates, so seeks translate by
/// subtracting it (`mpv = playhead - origin`). Clip previews show the
/// armed asset's real frames across the whole workable range; black
/// previews (gap work, which has no material) show blank.
pub struct ExtendPreview {
    pub url: String,
    /// Timeline position of mpv position 0.
    pub origin: f64,
}

/// Material preview for a clip-armed edge: the asset trimmed to the
/// source span covering the workable range. `origin` is the timeline
/// position mpv 0 maps to; `src_start`/`length` are asset-relative.
pub fn build_clip_preview(
    path: &Path,
    src_start: Seconds,
    length: Seconds,
    origin: f64,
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
pub fn build_black_preview(
    project: &Project,
    project_path: &Path,
    origin: f64,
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
pub fn build_composite_preview_with(
    project: &Project,
    project_path: &Path,
    progress: ProgressFn<'_>,
) -> Result<PreviewBuild, PreviewError> {
    let segs = composite_segments_with(project, project_path, progress)?;
    // A gap or proxy span is a seam mpv would restart its audio chain over;
    // audio post also needs the continuous master because its filters shape
    // the whole programme (a clean-cut timeline otherwise plays the EDL's own
    // audio). `ensure_audio_master` still no-ops when nothing has audio.
    let needs_audio = project.audio.is_active()
        || segs.iter().any(|s| match s {
            Segment::Gap { .. } => true,
            Segment::Clip { path, .. } => !project.media.iter().any(|a| &a.path == path),
        });
    let url = edl_from_segments(project, project_path, &segs)?;
    let audio = if needs_audio {
        ensure_audio_master(project, project_path)
    } else {
        None
    };
    Ok(PreviewBuild { url, audio })
}

/// The cache directory for continuous preview audio masters.
pub fn preview_audio_cache_dir(project_path: &Path) -> PathBuf {
    nle_core::state::cache_dir(project_path).join("audio")
}

/// Prune this project's continuous preview audio masters.
pub fn prune_audio(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<crate::proxy::PruneReport, crate::proxy::ProxyError> {
    crate::proxy::prune_at(
        &preview_audio_cache_dir(project_path),
        max_age,
        SystemTime::now(),
        dry_run,
    )
}

/// The monitor's continuous audio master for the whole timeline. It is
/// keyed by the audio-relevant timeline content (ignoring clip ids and raw
/// split boundaries), rendered once into the audio cache, and reused across
/// preview reloads.
fn ensure_audio_master(project: &Project, project_path: &Path) -> Option<PathBuf> {
    if !project.media.iter().any(|a| a.probe.has_audio()) {
        return None;
    }
    let dir = preview_audio_cache_dir(project_path);
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    let hash = audio_hash(project);
    let path = dir.join(format!("{hash:016x}.m4a"));
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
        return Some(path);
    }
    let temp = tempfile::Builder::new()
        .prefix(&format!("{hash:016x}.tmp-"))
        .suffix(".m4a")
        .tempfile_in(&dir)
        .ok()?;
    if let Err(e) = nle_ffmpeg::export_audio_quiet(project, temp.path()) {
        crate::log::line(&format!("preview audio master failed: {e}"));
        return None;
    }
    std::fs::rename(temp.path(), &path).ok()?;
    Some(path)
}

/// Bump whenever the audio-post filter graph or any key input changes: the
/// version is hashed, so old masters get orphaned instead of played stale.
///
/// A graph rewrite still needs this human bump: the test pins this constant
/// into the key, but it cannot see that the graph changed under it. A stale
/// master is only detectable as "not this version's".
const AUDIO_PREVIEW_VERSION: u64 = 4;

#[derive(Hash)]
struct AudioKeySide {
    path: Option<PathBuf>,
    src_in: (i64, i64),
    src_out: (i64, i64),
}

#[derive(Hash)]
enum AudioKeySeg {
    Clip {
        path: PathBuf,
        start: (i64, i64),
        end: (i64, i64),
        speed: (i64, i64),
    },
    Gap((i64, i64)),
    Transition {
        kind: u8,
        dur: (i64, i64),
        a: AudioKeySide,
        b: AudioKeySide,
    },
}

fn pair(t: &Seconds) -> (i64, i64) {
    (*t.numer(), *t.denom())
}

fn audio_key_side(project: &Project, side: &TransitionSource) -> AudioKeySide {
    match side {
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } => AudioKeySide {
            path: project.asset(*asset).map(|a| a.path.clone()),
            src_in: pair(src_in),
            src_out: pair(src_out),
        },
        TransitionSource::Black => AudioKeySide {
            path: None,
            src_in: (0, 1),
            src_out: (0, 1),
        },
    }
}

fn audio_hash(project: &Project) -> u64 {
    audio_hash_for(project, AUDIO_PREVIEW_VERSION)
}

/// The version is a parameter only so a test can prove that bumping it moves
/// the key; production always passes `AUDIO_PREVIEW_VERSION`.
fn audio_hash_for(project: &Project, version: u64) -> u64 {
    let mut h = DefaultHasher::new();
    version.hash(&mut h);
    project.fps.map(|f| pair(&f)).hash(&mut h);
    project.audio.normalize.hash(&mut h);
    pair(&project.audio.fade_in).hash(&mut h);
    pair(&project.audio.fade_out).hash(&mut h);
    for track in &project.timeline.tracks {
        format!("{:?}", track.kind).hash(&mut h);
        track.muted.hash(&mut h);
        let mut segs: Vec<AudioKeySeg> = Vec::new();
        for seg in &track.segments {
            match seg {
                TimelineSegment::Clip(c) => {
                    let path = project
                        .asset(c.asset)
                        .map(|a| a.path.clone())
                        .unwrap_or_default();
                    let start = pair(&c.asset_in);
                    let end = pair(&c.asset_out);
                    let speed = pair(&c.speed);
                    // A split of an unchanged-speed clip is just two adjacent
                    // source spans; the mixed audio is identical. Leave
                    // retimes unmerged because an atempo chain may not be
                    // byte-identical across an artificial seam.
                    if c.speed == Seconds::from_integer(1)
                        && let Some(AudioKeySeg::Clip {
                            path: last_path,
                            end: last_end,
                            speed: last_speed,
                            ..
                        }) = segs.last_mut()
                        && *last_path == path
                        && *last_end == start
                        && *last_speed == speed
                    {
                        *last_end = end;
                        continue;
                    }
                    segs.push(AudioKeySeg::Clip {
                        path,
                        start,
                        end,
                        speed,
                    });
                }
                TimelineSegment::Gap(g) => {
                    if let Some(AudioKeySeg::Gap((n, d))) = segs.last_mut() {
                        let total = Seconds::new(*n, *d) + g.duration;
                        *n = *total.numer();
                        *d = *total.denom();
                    } else {
                        segs.push(AudioKeySeg::Gap(pair(&g.duration)));
                    }
                }
                TimelineSegment::Transition(t) => {
                    segs.push(AudioKeySeg::Transition {
                        kind: match t.kind {
                            nle_core::TransitionKind::Dissolve => 0,
                            nle_core::TransitionKind::FadeBlack => 1,
                        },
                        dur: pair(&t.dur),
                        a: audio_key_side(project, &t.a),
                        b: audio_key_side(project, &t.b),
                    });
                }
            }
        }
        segs.hash(&mut h);
    }
    for asset in &project.media {
        asset.path.hash(&mut h);
        if let Ok(meta) = std::fs::metadata(&asset.path) {
            meta.len().hash(&mut h);
            if let Ok(modified) = meta.modified()
                && let Ok(since) = modified.duration_since(UNIX_EPOCH)
            {
                since.as_secs().hash(&mut h);
                since.subsec_nanos().hash(&mut h);
            }
        }
    }
    h.finish()
}

/// Render preview segments to an `edl://` URL, generating the cached black
/// filler file when a gap is present.
fn edl_from_segments(
    project: &Project,
    project_path: &Path,
    segs: &[Segment],
) -> Result<String, PreviewError> {
    let has_gap = segs.iter().any(|s| matches!(s, Segment::Gap { .. }));
    let black = if has_gap {
        let size = project.video.as_ref().ok_or(PreviewError::NoSize)?;
        let fps = project.fps.ok_or(PreviewError::NoFps)?;
        Some(ensure_black_file(
            size.width,
            size.height,
            &fps,
            project_path,
        )?)
    } else {
        None
    };
    Ok(format!("edl://{}", assemble_edl(segs, black.as_deref())?))
}

/// Black-gap cache inside the project's state folder.
pub fn black_cache_dir(project_path: &Path) -> PathBuf {
    nle_core::state::cache_dir(project_path).join("black")
}

/// Ensure a silent black clip of `BLACK_FILE_SECS` exists for this
/// geometry and return its path. EDL entries reference it in chunks of at
/// most that length, so one file per WxH+fps serves all projects on this
/// machine.
pub fn ensure_black_file(
    width: u32,
    height: u32,
    fps: &Seconds,
    project_path: &Path,
) -> Result<PathBuf, std::io::Error> {
    let dir = black_cache_dir(project_path);
    fs::create_dir_all(&dir)?;
    let name = format!("{width}x{height}_{}_{}.mp4", fps.numer(), fps.denom());
    let path = dir.join(name.clone());
    // A cache hit must be a *complete* file (see the proxy cache): a
    // zero-length one would be served forever.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
        return Ok(path);
    }
    // Write to a temp name (still ending in .mp4 so ffmpeg can infer the
    // muxer), then rename — a crash mid-generate can't leave a half-written
    // file that later loads "successfully".
    let tmp = dir.join(crate::proxy::tmp_file(&name));
    let fps_s = format!("{}/{}", fps.numer(), fps.denom());
    let len_s = BLACK_FILE_SECS.to_string();
    // Captured, not inherited: this runs from the monitor's reload too, and
    // ffmpeg must not paint over the TUI. The reason rides in the error.
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=black:s={width}x{height}:r={fps_s}"),
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            &len_s,
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "40",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
        ])
        .arg("--")
        .arg(&tmp)
        .output()?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(std::io::Error::other(format!(
            "ffmpeg failed to generate the black gap file: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    fs::rename(&tmp, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests;
