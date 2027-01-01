//! Pure motion and formatting helpers: frame snapping, cut/gap navigation,
//! timecode, and the column quantizer the playhead and cut marks share.
//!
//! Nothing here touches `App` or mpv — these are the functions the dump and
//! the render tests exercise without a terminal.

use super::actions::{clip_under, grid_time};
use nle_core::project::Project;
use nle_core::time::Seconds;
use nle_core::timeline::Segment as TimelineSegment;
use ratatui::buffer::CellWidth;
use ratatui::style::Style;
use ratatui::text::Span;

/// Seconds → f64 for display/playhead math. The model stays rational;
/// only rendering and mpv IPC touch floats.
pub(super) fn secs(t: &Seconds) -> f64 {
    *t.numer() as f64 / *t.denom() as f64
}

/// Snap a float position to the nearest frame of `fps` — the single
/// quantization for playhead position (display, marker, edits agree).
pub(super) fn snap_to_frame(t: f64, fps: Option<&Seconds>) -> f64 {
    match fps {
        Some(f) => {
            let n = (t * secs(f)).round();
            n / secs(f)
        }
        None => t,
    }
}

/// Magnetic snap: within ~1.5 frames of a cut, the playhead lands exactly
/// on it. EDL drift makes seeks to cut times settle a frame past them;
/// this keeps the playhead (and with it the white indicator, `k`/`b`
/// targets, and edit points) canonical.
pub(super) fn snap_to_cut(t: f64, project: &Project, track: usize) -> f64 {
    let Some(fps) = project.fps.as_ref() else {
        return t;
    };
    let radius = 1.5 / secs(fps);
    let mut best = t;
    let mut best_d = radius;
    for c in cut_points(project, track) {
        let d = (t - c).abs();
        if d <= best_d {
            best_d = d;
            best = c;
        }
    }
    best
}

/// The bounds of the gap containing `t` — between the last clip ending
/// at-or-before `t` and the first clip starting after it (the trailing
/// bound is the sequence tail when one exists). None when `t` is inside
/// a clip, or when there's no actual gap (no tail past the last clip).
pub(super) fn gap_under(project: &Project, t: f64, ti: usize) -> Option<(Seconds, Seconds)> {
    let track = project.timeline.track(ti)?;
    if clip_under(project, t, ti).is_some() {
        return None; // inside a clip
    }
    let gt = grid_time(project, t);
    let si = track.index_at(gt)?;
    // merge adjacent gaps around si into one region
    let mut first = si;
    while first > 0 && matches!(track.segments[first - 1], TimelineSegment::Gap(_)) {
        first -= 1;
    }
    let mut last = si;
    while last + 1 < track.segments.len()
        && matches!(track.segments[last + 1], TimelineSegment::Gap(_))
    {
        last += 1;
    }
    let start = track.start_of(first);
    let end = track.start_of(last) + track.segments[last].duration();
    if end <= start {
        return None; // no materialized gap (no tail past the last clip)
    }
    Some((start, end))
}

/// "62.25 s" → "01:02:08" — MM:SS:FF, the last field being the frame
/// within the second at the project's frame rate (SMPTE style). Falls
/// back to tenths ("01:02.2") when no fps is known. The frame index is
/// ROUNDED (t is frame-snapped anyway) so the timecode always agrees
/// with the f{n} counter — no float fuzz in the fields.
pub(super) fn fmt_timecode(t: f64, fps: Option<&Seconds>) -> String {
    let t = t.max(0.0);
    match fps {
        Some(f) => {
            let f = secs(f);
            let fps_n = f.round() as u64;
            let frames = (t * f).round() as u64;
            let (ff, whole) = if fps_n > 0 {
                (frames % fps_n, frames / fps_n)
            } else {
                (0, 0)
            };
            let (h, m, s) = (whole / 3600, (whole % 3600) / 60, whole % 60);
            if h > 0 {
                format!("{h}:{m:02}:{s:02}:{ff:02}")
            } else {
                format!("{m:02}:{s:02}:{ff:02}")
            }
        }
        None => {
            let h = (t / 3600.0).floor() as u64;
            let m = ((t % 3600.0) / 60.0).floor() as u64;
            let s = t % 60.0;
            if h > 0 {
                format!("{h}:{m:02}:{s:04.1}")
            } else {
                format!("{m:02}:{s:04.1}")
            }
        }
    }
}

/// Half a frame at the project's frame rate — the tolerance within which
/// a playhead counts as "standing on" a cut. mpv's EDL positions drift by
/// up to a frame (source frame-boundary rounding), so motions must be
/// drift-tolerant, not exact.
pub(super) fn half_frame(project: &Project) -> f64 {
    project.fps.as_ref().map(|f| 0.5 / secs(f)).unwrap_or(1e-6)
}

/// All clip boundaries in seconds: 0, every clip start, every clip end.
pub(super) fn cut_points(project: &Project, ti: usize) -> Vec<f64> {
    let Some(track) = project.timeline.track(ti) else {
        return vec![0.0];
    };
    let mut pts = vec![0.0];
    let mut acc = Seconds::from_integer(0);
    for s in &track.segments {
        acc += s.duration();
        pts.push(secs(&acc));
    }
    pts
}

pub(super) fn next_cut(points: &[f64], t: f64, eps: f64) -> Option<f64> {
    points.iter().copied().find(|&p| p > t + eps)
}

pub(super) fn prev_cut(points: &[f64], t: f64, eps: f64) -> Option<f64> {
    points.iter().rev().copied().find(|&p| p < t - eps)
}

pub(super) fn next_clip_start(project: &Project, t: f64, eps: f64, ti: usize) -> Option<f64> {
    let track = project.timeline.track(ti)?;
    let mut acc = Seconds::from_integer(0);
    for s in &track.segments {
        if matches!(s, TimelineSegment::Gap(_)) {
            acc += s.duration();
            continue;
        }
        let start = secs(&acc);
        if start > t + eps {
            return Some(start);
        }
        acc += s.duration();
    }
    None
}

pub(super) fn prev_clip_start(project: &Project, t: f64, eps: f64, ti: usize) -> Option<f64> {
    let track = project.timeline.track(ti)?;
    let mut acc = Seconds::from_integer(0);
    let mut last_start = None;
    for s in &track.segments {
        if matches!(s, TimelineSegment::Gap(_)) {
            acc += s.duration();
            continue;
        }
        let start = secs(&acc);
        if start >= t - eps {
            break;
        }
        last_start = Some(start);
        acc += s.duration();
    }
    last_start
}

/// Start of the next gap after the playhead — like `j`, but it skips over
/// clip boundaries and lands only where a gap begins.
pub(super) fn next_gap_start(project: &Project, t: f64, eps: f64, ti: usize) -> Option<f64> {
    let track = project.timeline.track(ti)?;
    let mut acc = Seconds::from_integer(0);
    for s in &track.segments {
        let start = secs(&acc);
        if matches!(s, TimelineSegment::Gap(_)) && start > t + eps {
            return Some(start);
        }
        acc += s.duration();
    }
    None
}

/// Start of the previous gap before the playhead (skips clip boundaries).
pub(super) fn prev_gap_start(project: &Project, t: f64, eps: f64, ti: usize) -> Option<f64> {
    let track = project.timeline.track(ti)?;
    let mut acc = Seconds::from_integer(0);
    let mut last = None;
    for s in &track.segments {
        let start = secs(&acc);
        if matches!(s, TimelineSegment::Gap(_)) && start < t - eps {
            last = Some(start);
        }
        acc += s.duration();
    }
    last
}

/// True when the (frame-snapped) playhead sits exactly on an edit
/// boundary: an interior cut, the timeline's start, or its end (a clip
/// end / trailing-gap start counts; the timeline's own edges count too).
/// Both sides come from the same rational→f64 conversions, so exact
/// comparison is meaningful; the epsilon only guards against drift.
pub(super) fn on_boundary(project: &Project, t: f64, ti: usize) -> bool {
    // The cut list already includes the timeline's start (0) and end —
    // every boundary instant in one place.
    cut_points(project, ti)
        .iter()
        .any(|&c| (c - t).abs() < 1e-9)
}

/// The timeline's horizontal viewport. `zoom` is relative to the whole
/// timeline: 1.0 fits it, larger values show less. `start` is the left edge in
/// timeline seconds. Session-only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TimelineView {
    pub zoom: f64,
    pub start: f64,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            start: 0.0,
        }
    }
}

impl TimelineView {
    /// Fit the whole timeline.
    pub(crate) fn fit(&mut self) {
        *self = Self::default();
    }

    /// Visible time span for this zoom, clamped so the closest zoom is one
    /// frame per column (or the whole timeline when it is shorter).
    fn span(&self, total: f64, width: u16, fps: Option<&Seconds>) -> f64 {
        let total = total.max(1e-9);
        let zoom = self.zoom.clamp(1.0, Self::max_zoom(total, width, fps));
        total / zoom
    }

    /// Zoom factor at which one video frame occupies one column.
    pub(crate) fn max_zoom(total: f64, width: u16, fps: Option<&Seconds>) -> f64 {
        let total = total.max(1e-9);
        let frame = fps.map(|f| 1.0 / secs(f)).unwrap_or(1.0);
        let min_span = (frame * width.max(1) as f64).min(total);
        (total / min_span.max(1e-9)).max(1.0)
    }

    /// The concrete mapping for one render pass.
    pub(crate) fn viewport(&self, total: f64, width: u16, fps: Option<&Seconds>) -> Viewport {
        let total = total.max(1e-9);
        let span = self.span(total, width, fps);
        let max_start = (total - span).max(0.0);
        Viewport {
            start: self.start.clamp(0.0, max_start),
            span,
        }
    }

    /// Zoom by `factor` while keeping `playhead` at the same relative screen
    /// position.
    pub(crate) fn zoom_by(
        &mut self,
        factor: f64,
        playhead: f64,
        total: f64,
        width: u16,
        fps: Option<&Seconds>,
    ) {
        let total = total.max(1e-9);
        let before = self.viewport(total, width, fps);
        let max_zoom = Self::max_zoom(total, width, fps);
        let zoom = (self.zoom * factor).clamp(1.0, max_zoom);
        if (zoom - self.zoom).abs() < 1e-9 {
            return;
        }
        let relative = ((playhead - before.start) / before.span.max(1e-9)).clamp(0.0, 1.0);
        self.zoom = zoom;
        let span = total / zoom;
        let max_start = (total - span).max(0.0);
        self.start = (playhead - relative * span).clamp(0.0, max_start);
    }

    /// Pan by a fraction of the visible span.
    pub(crate) fn pan_by(&mut self, fraction: f64, total: f64, width: u16, fps: Option<&Seconds>) {
        let total = total.max(1e-9);
        let view = self.viewport(total, width, fps);
        if view.span >= total - 1e-9 {
            self.start = 0.0;
            return;
        }
        let max_start = (total - view.span).max(0.0);
        self.start = (self.start + view.span * fraction).clamp(0.0, max_start);
    }

    /// Toggle between the two extremes: fit the whole timeline and the
    /// closest zoom (one frame per column). Calls from an intermediate zoom
    /// go to the close-up.
    pub(crate) fn toggle(&mut self, playhead: f64, total: f64, width: u16, fps: Option<&Seconds>) {
        let total = total.max(1e-9);
        let max_zoom = Self::max_zoom(total, width, fps);
        if self.zoom >= max_zoom - 1e-9 {
            self.fit();
        } else {
            self.zoom_by(max_zoom / self.zoom.max(1.0), playhead, total, width, fps);
        }
    }

    /// Scroll the minimum amount that keeps `playhead` inside the view.
    pub(crate) fn follow(&mut self, playhead: f64, total: f64, width: u16, fps: Option<&Seconds>) {
        let total = total.max(1e-9);
        let view = self.viewport(total, width, fps);
        if view.span >= total - 1e-9 {
            self.start = 0.0;
            return;
        }
        let margin = (view.span / width.max(1) as f64).max(1e-9);
        let max_start = (total - view.span).max(0.0);
        if playhead < view.start + margin {
            self.start = (playhead - margin).clamp(0.0, max_start);
        } else if playhead > view.start + view.span - margin {
            self.start = (playhead - view.span + margin).clamp(0.0, max_start);
        }
    }
}

/// A resolved viewport: the left edge and visible span in timeline seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Viewport {
    pub start: f64,
    pub span: f64,
}

impl Viewport {
    pub(crate) fn fit(total: f64) -> Self {
        Self {
            start: 0.0,
            span: total.max(1e-9),
        }
    }

    /// Column of `t`, clamped into the row. Same rounding as `marker_col`.
    pub(crate) fn col(self, t: f64, width: u16) -> u16 {
        if width == 0 {
            return 0;
        }
        let rel = (t - self.start) / self.span.max(1e-9);
        ((rel * width as f64).round() as i64).clamp(0, width as i64 - 1) as u16
    }
}

/// Column of a time position on the timeline row. Used for BOTH the
/// playhead marker and the boundary ticks — one scale, or they drift
/// apart (the playhead used (w-1) once and sat a column off the end).
pub(super) fn marker_col(t: f64, total: f64, width: u16) -> u16 {
    Viewport::fit(total).col(t, width)
}

/// Display width of `text` in terminal cells, measured the same way
/// ratatui's buffer renders it: graphemes filtered for controls, with
/// halfwidth sound marks counted as independent cells.
pub(super) fn display_width(text: &str) -> usize {
    Span::raw(text)
        .styled_graphemes(Style::default())
        .map(|g| g.symbol.cell_width() as usize)
        .sum()
}

/// Pad or truncate `label` to exactly `width` display cells. Wide glyphs
/// are never cut in half: a glyph that would cross the right edge is
/// dropped and the remaining cells become spaces, so the returned string
/// always occupies `width` terminal columns.
pub(super) fn truncate_label(label: &str, width: u16) -> String {
    let w = width as usize;
    if w == 0 {
        return String::new();
    }
    let span = Span::raw(label);
    let label_w = display_width(label);
    let mut out = String::new();
    if label_w > w {
        let mut used = 0usize;
        for g in span.styled_graphemes(Style::default()) {
            let gw = g.symbol.cell_width() as usize;
            if used + gw > w {
                break;
            }
            out.push_str(g.symbol);
            used += gw;
        }
        out.extend(std::iter::repeat_n(' ', w - used));
    } else {
        let pad = w - label_w;
        let left = pad / 2;
        let right = pad - left;
        out.extend(std::iter::repeat_n(' ', left));
        for g in span.styled_graphemes(Style::default()) {
            out.push_str(g.symbol);
        }
        out.extend(std::iter::repeat_n(' ', right));
    }
    out
}

/// Split a row of `text` (already padded to its cell width) around display
/// column `off`, returning the cells left and right of the marker column.
/// A wide glyph overlapping the marker is replaced by spaces on its other
/// cells, keeping both sides at their original cell counts.
pub(super) fn split_at_col(text: &str, off: usize) -> (String, String) {
    let mut before = String::new();
    let mut after = String::new();
    let mut col = 0usize;
    for g in Span::raw(text).styled_graphemes(Style::default()) {
        let gw = g.symbol.cell_width() as usize;
        let end = col + gw;
        if end <= off {
            before.push_str(g.symbol);
        } else if col >= off + 1 {
            after.push_str(g.symbol);
        } else {
            before.extend(std::iter::repeat_n(' ', off.saturating_sub(col)));
            after.extend(std::iter::repeat_n(' ', end.saturating_sub(off + 1)));
        }
        col = end;
    }
    (before, after)
}
