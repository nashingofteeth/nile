//! Windowed proxy planning: cut each proxy-needed segment/span into
//! monitor-sized chunks and decide the render order (playhead first).
//!
//! This module is the **decide** half of the windowed preview. It borrows the
//! project to build a timeline-ordered [`Unit`] plan; rendering and building
//! ready EDLs is the **apply** half, kept in [`run`] so the plan can be tested
//! without ffmpeg (see `preview/tests/windows.rs`).
//!
//! Why windows: a 40 s effect-clip proxy used to be one ffmpeg render, and the
//! monitor stayed black until all of it finished. Cut into `[start, end)`
//! windows of at most [`PROXY_WINDOW_SECS`], each window is an ordinary cache
//! entry with its own hash, so the window under the playhead can be rendered
//! first and loaded while the rest still renders.

use std::path::{Path, PathBuf};

use nle_core::timeline::Segment as TimelineSegment;
use nle_core::{Project, Seconds};

use super::composite::{
    Step, Window, WindowKind, composite_steps, transition_spans, window_needs_proxy,
};
use super::{PreviewBuild, PreviewError, ProgressFn, ReadyFn, Segment, ensure_audio_master};

/// The longest proxy the monitor waits for: proxy-needed spans are split into
/// windows of at most this many timeline seconds. The constant is public (the
/// TUI and docs name it); the plan function takes the length so a test can
/// shrink it without changing production.
pub const PROXY_WINDOW_SECS: i64 = 6;

/// The production window length.
pub(super) fn proxy_window() -> Seconds {
    Seconds::from_integer(PROXY_WINDOW_SECS)
}

/// One unit of the windowed plan, covering `[start, end)` of the timeline.
pub(super) struct Unit {
    pub(super) start: Seconds,
    pub(super) end: Seconds,
    pub(super) kind: UnitKind,
}

pub(super) enum UnitKind {
    /// Every track is a gap: black.
    Gap,
    /// A raw source slice that `edl://` can play directly (no render).
    Raw {
        seg: TimelineSegment,
        /// Offset into `seg` (timeline time).
        offset: Seconds,
    },
    /// A proxy-needed segment slice (owned: clips, text and adjustments are
    /// re-sliced per window, so their JSON is the proxy's cache key; a
    /// transition stays whole).
    Proxy {
        seg: TimelineSegment,
        /// Where this unit starts inside the rendered proxy (timeline
        /// seconds). Zero for a re-clipped window; a transition slice seeks
        /// into the shared whole-transition proxy instead of replaying its
        /// head.
        origin: Seconds,
    },
    /// A composite span `[start, end)` rendered by the export graph.
    Span,
}

impl Unit {
    pub(super) fn length(&self) -> Seconds {
        self.end - self.start
    }

    /// Does this unit need an ffmpeg render before it can play?
    pub(super) fn needs_render(&self) -> bool {
        matches!(self.kind, UnitKind::Proxy { .. } | UnitKind::Span)
    }

    /// The unit's EDL entry when it needs no render (or once rendered).
    pub(super) fn ready_segment(&self, project: &Project) -> Result<Segment, PreviewError> {
        match &self.kind {
            UnitKind::Gap => Ok(Segment::Gap {
                length: self.length(),
            }),
            UnitKind::Raw { seg, offset } => {
                let TimelineSegment::Clip(c) = seg else {
                    // Only a clip reaches here without a proxy; a transition
                    // always needs one (`needs_proxy`).
                    return Ok(Segment::Gap {
                        length: self.length(),
                    });
                };
                let asset = project
                    .asset(c.asset)
                    .ok_or(PreviewError::MissingAsset(c.asset))?;
                // A raw unit is only chosen when `needs_proxy` is false,
                // which keeps non-1× clips out (EDL has no rate): timeline and
                // source seconds coincide, so `length` stays the timeline
                // span. Cross the start through the clip anyway rather than
                // adding raw fields.
                debug_assert_eq!(
                    c.speed,
                    Seconds::from_integer(1),
                    "a raw EDL unit is only expressible at 1×"
                );
                Ok(Segment::Clip {
                    path: asset.path.clone(),
                    start: c.source_at(*offset),
                    length: self.length(),
                })
            }
            UnitKind::Proxy { .. } | UnitKind::Span => {
                unreachable!("a rendered unit is assembled from its render result")
            }
        }
    }
}

/// Build the windowed plan in **timeline order**. Every unit's range is
/// disjoint and contiguous, so the units sum to the timeline exactly.
pub(super) fn plan(project: &Project, window: Seconds) -> Result<Vec<Unit>, PreviewError> {
    plan_focus(project, window, None, window)
}

/// [`plan`] with a shorter window around `focus`: the unit containing the
/// playhead is cut into `focus_window` chunks so the first picture lands
/// sooner, while the rest of the timeline keeps the larger window.
pub(super) fn plan_focus(
    project: &Project,
    window: Seconds,
    focus: Option<Seconds>,
    focus_window: Seconds,
) -> Result<Vec<Unit>, PreviewError> {
    assert!(
        window > Seconds::from_integer(0),
        "a proxy window must be positive"
    );
    let flat = crate::proxy::flatten_active(project)?;
    let project = flat.as_ref();
    let transitions = transition_spans(project);
    let steps = composite_steps(project)?;
    let mut units = Vec::new();
    for step in steps {
        match step {
            Step::Window(w) => {
                if !window_needs_proxy(project, &w) {
                    // A raw source plays instantly: no reason to split it, and
                    // splitting would change `nile edl`'s output for a clean
                    // multi-second clip.
                    units.push(raw_unit(w));
                    continue;
                }
                // A transition is atomic: a partial crossfade isn't
                // expressible, so it stays one (possibly longer) window.
                // Text and adjustment proxies are sliced like clips.
                let bounds = match &w.kind {
                    WindowKind::Segment(TimelineSegment::Transition(_), _) => {
                        vec![(w.start, w.end)]
                    }
                    // Only spans render other tracks, so their transitions are
                    // the only ones a segment window must avoid cutting.
                    _ => split_for(w.start, w.end, window, focus, focus_window, &[]),
                };
                for (start, end) in bounds {
                    let kind = match &w.kind {
                        WindowKind::Segment(seg, offset) => {
                            let offset = *offset + (start - w.start);
                            match seg {
                                // A window can be a slice of a transition when
                                // another track cuts inside it (`composite_`
                                // `windows` splits at every track's boundaries).
                                // The proxy is the whole blend, so keep the
                                // segment and seek into it — never trim a
                                // transition (a partial crossfade can't render,
                                // and the fallback would replay the head).
                                TimelineSegment::Transition(_) => UnitKind::Proxy {
                                    seg: seg.clone(),
                                    origin: offset,
                                },
                                _ => UnitKind::Proxy {
                                    seg: crate::proxy::trim_segment(
                                        project,
                                        seg,
                                        offset,
                                        end - start,
                                    )?,
                                    origin: Seconds::from_integer(0),
                                },
                            }
                        }
                        // Only a proxy-needed segment reaches here.
                        WindowKind::Gap | WindowKind::Mix => {
                            debug_assert!(false, "a window without a proxy needs no window");
                            UnitKind::Gap
                        }
                    };
                    units.push(Unit { start, end, kind });
                }
            }
            Step::Span(start, end) => {
                // The span renderer widens each window to contain a whole
                // transition; `split` snaps a boundary that would land inside
                // one to its end.
                for (a, b) in split_for(start, end, window, focus, focus_window, &transitions) {
                    units.push(Unit {
                        start: a,
                        end: b,
                        kind: UnitKind::Span,
                    });
                }
            }
        }
    }
    Ok(units)
}

/// A window that needs no render: black, or a raw source slice.
///
/// `Mix` outside a composite span is a planning bug — `composite_steps` wraps
/// every mix run in a `Step::Span` — so catch it in debug builds instead of
/// silently painting black.
pub(super) fn raw_unit(w: Window) -> Unit {
    Unit {
        start: w.start,
        end: w.end,
        kind: match w.kind {
            WindowKind::Gap => UnitKind::Gap,
            WindowKind::Segment(seg, offset) => UnitKind::Raw { seg, offset },
            WindowKind::Mix => {
                debug_assert!(false, "a mix window is always inside a composite span");
                UnitKind::Gap
            }
        },
    }
}

fn split_for(
    start: Seconds,
    end: Seconds,
    window: Seconds,
    focus: Option<Seconds>,
    focus_window: Seconds,
    transitions: &[(Seconds, Seconds)],
) -> Vec<(Seconds, Seconds)> {
    let base = split(start, end, window, transitions);
    let Some(focus) = focus.filter(|focus| *focus >= start && *focus < end) else {
        return base;
    };
    let mut out = Vec::new();
    for (a, b) in base {
        if a <= focus && focus < b {
            out.extend(split(a, b, focus_window.min(window), transitions));
        } else {
            out.push((a, b));
        }
    }
    out
}

/// Cut `[start, end)` into chunks of at most `window`, moving a boundary that
/// falls inside a transition `[ts, te)` to `te` — a partial crossfade isn't
/// expressible in one `edl://` entry, so the window containing the transition
/// grows instead of cutting it.
pub(super) fn split(
    start: Seconds,
    end: Seconds,
    window: Seconds,
    transitions: &[(Seconds, Seconds)],
) -> Vec<(Seconds, Seconds)> {
    let mut out = Vec::new();
    let mut at = start;
    while at < end {
        let mut next = (at + window).min(end);
        // Snapping can land on another transition's start (adjacent blends),
        // so keep scanning until the boundary is clear.
        while next < end {
            let Some((_, te)) = transitions.iter().find(|(ts, te)| *ts < next && next < *te) else {
                break;
            };
            next = (*te).min(end);
        }
        out.push((at, next));
        at = next;
    }
    out
}

/// The render order: the unit containing `focus` first, then nearest by
/// distance from the focus (behind and ahead), ties in timeline order.
/// Stability is the tie-breaker.
pub(super) fn render_order(units: &[Unit], focus: Seconds) -> Vec<usize> {
    let mut order: Vec<usize> = (0..units.len())
        .filter(|&i| units[i].needs_render())
        .collect();
    order.sort_by_key(|&i| distance(&units[i], focus));
    order
}

/// A half-open unit containing `focus` sorts before a unit that merely ends
/// at the same boundary; the boolean keeps that containment rank explicit
/// instead of letting the preceding unit tie at distance zero.
fn distance(unit: &Unit, focus: Seconds) -> (u8, Seconds) {
    if unit.start <= focus && focus < unit.end {
        (0, Seconds::from_integer(0))
    } else if focus < unit.start {
        (1, unit.start - focus)
    } else {
        (1, focus - unit.end)
    }
}

/// Render every unit in [`render_order`], handing the caller a ready build
/// after each finished window. Pending windows are black gaps, so a ready
/// build spans the whole timeline and the monitor can play it immediately.
///
/// `with_audio` is false for `nile edl` (it only prints the video EDL) and
/// true for the monitor, which needs the continuous audio master.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    project: &Project,
    project_path: &Path,
    units: &[Unit],
    focus: Seconds,
    scope: Option<(Seconds, Seconds)>,
    with_audio: bool,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    progress: ProgressFn<'_>,
    ready: ReadyFn<'_>,
) -> Result<(Vec<Segment>, Option<PathBuf>), PreviewError> {
    let order: Vec<usize> = render_order(units, focus)
        .into_iter()
        .filter(|&i| scope.is_none_or(|(start, end)| units[i].end > start && units[i].start < end))
        .collect();
    let total = order.len();
    let needs_proxy = units.iter().any(Unit::needs_render);
    if !with_audio && project.audio.is_active() {
        crate::log::line("preview: this build skips the audio master (audio post is not applied)");
    }
    // Announce the plan before the first render, so a fully cached build still
    // shows "0/2" instead of "building…" until it finishes.
    progress(0, total, 0.0);
    // One master for the whole build: a gap or a rendered proxy is a seam
    // mpv's own audio chain would restart over, and audio post shapes the
    // whole programme. Computed before the first window so every ready build
    // carries it.
    let needs_audio = with_audio
        && (project.audio.is_active()
            || units
                .iter()
                .any(|u| u.needs_render() || matches!(u.kind, UnitKind::Gap)));
    let audio = if needs_audio {
        ensure_audio_master(project, project_path)?
    } else {
        None
    };
    // The master's loudness measurement is not cancellable; if the scope was
    // replaced while it ran, stop before rendering the stale plan.
    if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(PreviewError::Cancelled);
    }

    // `None` means "not rendered yet"; raw/gap units never need a render.
    let mut rendered: Vec<Option<Segment>> = vec![None; units.len()];
    // Every raw or gap unit is already playable: announce all of them before
    // any render, so Play at a raw focus uses the EDL instead of the mid-clip
    // stream, and the TUI's ready union still covers raw/gap windows after
    // Done. Merge touching units so a raw/gap run is one range.
    let mut ready_ranges: Vec<(Seconds, Seconds)> = Vec::new();
    for unit in units.iter().filter(|u| !u.needs_render()) {
        match ready_ranges.last_mut() {
            Some(last) if last.1 == unit.start => last.1 = unit.end,
            _ => ready_ranges.push((unit.start, unit.end)),
        }
    }
    if scope.is_some() && !ready_ranges.is_empty() {
        let segs = assemble(project, units, &rendered)?;
        let build = PreviewBuild {
            url: super::edl_from_segments(project, project_path, &segs)?,
            audio: audio.clone(),
            needs_proxy,
        };
        for range in ready_ranges {
            ready(build.clone(), range);
        }
    }
    for (done, i) in order.into_iter().enumerate() {
        if cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(PreviewError::Cancelled);
        }
        let mut report = |f: f64| progress(done, total, f);
        rendered[i] = Some(render_unit(project, project_path, &units[i], &mut report)?);
        let segs = assemble(project, units, &rendered)?;
        ready(
            PreviewBuild {
                url: super::edl_from_segments(project, project_path, &segs)?,
                audio: audio.clone(),
                needs_proxy,
            },
            (units[i].start, units[i].end),
        );
    }
    Ok((assemble(project, units, &rendered)?, audio))
}

/// One render: a trimmed segment's proxy, or a composite span.
fn render_unit(
    project: &Project,
    project_path: &Path,
    unit: &Unit,
    progress: &mut dyn FnMut(f64),
) -> Result<Segment, PreviewError> {
    let length = unit.length();
    let (path, start) = match &unit.kind {
        UnitKind::Proxy { seg, origin } => (
            crate::proxy::proxy_for_with(project, seg, progress, project_path)?,
            *origin,
        ),
        UnitKind::Span => (
            crate::proxy::composite_proxy_with(
                project,
                unit.start,
                unit.end,
                progress,
                project_path,
            )?,
            Seconds::from_integer(0),
        ),
        UnitKind::Gap | UnitKind::Raw { .. } => {
            unreachable!("only a proxy or span unit is rendered")
        }
    };
    Ok(Segment::Clip {
        path,
        start,
        length,
    })
}

/// Turn the plan into an EDL segment list: rendered (or render-free) units as
/// themselves, every pending render as a black gap of the same length. Called
/// after each window (a ready build) and at the end (the full build).
pub(super) fn assemble(
    project: &Project,
    units: &[Unit],
    rendered: &[Option<Segment>],
) -> Result<Vec<Segment>, PreviewError> {
    debug_assert_eq!(units.len(), rendered.len());
    let mut segs = Vec::with_capacity(units.len());
    for (unit, done) in units.iter().zip(rendered) {
        let seg = match (done, unit.needs_render()) {
            (Some(seg), _) => seg.clone(),
            (None, true) => Segment::Gap {
                length: unit.length(),
            },
            (None, false) => unit.ready_segment(project)?,
        };
        push_segment(&mut segs, seg);
    }
    Ok(segs)
}

/// Append a segment, fusing adjacent gaps so a black run (including pending
/// windows) is one EDL entry, as before windows existed.
fn push_segment(segs: &mut Vec<Segment>, seg: Segment) {
    if let Segment::Gap { length } = seg {
        if let Some(Segment::Gap { length: last }) = segs.last_mut() {
            *last += length;
            return;
        }
        segs.push(Segment::Gap { length });
    } else {
        segs.push(seg);
    }
}
