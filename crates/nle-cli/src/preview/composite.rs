use std::path::Path;

use nle_core::timeline::{Effect, Segment as TimelineSegment, Track, TransitionSource};
use nle_core::{Project, Seconds};

use super::{PreviewError, Segment};

/// One interval of the composite: `[start, end)` and what plays there.
#[derive(Debug)]
pub(super) struct Window<'a> {
    pub(super) start: Seconds,
    pub(super) end: Seconds,
    pub(super) kind: WindowKind<'a>,
}

#[derive(Debug)]
pub(super) enum WindowKind<'a> {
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
pub(super) fn composite_windows(project: &Project) -> Result<Vec<Window<'_>>, PreviewError> {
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

/// Does this segment leave transparent canvas (a crop, a scale-down, or a
/// letterboxing `contain` fit)? The monitor then needs the layers below
/// composited, not the clip's own proxy.
fn masks_edges(project: &Project, seg: &TimelineSegment) -> bool {
    let contain = project.fit == nle_core::Fit::Contain;
    match seg {
        TimelineSegment::Clip(c) => {
            contain
                || project
                    .asset(c.asset)
                    .and_then(|a| a.video_size())
                    .is_some_and(|size| Effect::masks(&c.effects, size))
        }
        // A transition side can carry its neighbour's effects; the blend is
        // rendered material, so ask the same question of both sides.
        TimelineSegment::Transition(t) => [&t.a, &t.b].into_iter().any(|side| match side {
            TransitionSource::Clip { asset, effects, .. } => {
                contain
                    || project
                        .asset(*asset)
                        .and_then(|a| a.video_size())
                        .is_some_and(|size| Effect::masks(effects, size))
            }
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
pub(super) fn composite_spans(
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
/// - a segment with effects, a non-1× retime, a transition, a non-stretch
///   fit, or an off-sequence picture size — that window plays the rendered
///   segment, offset into it like any source;
/// - a window where another track is audible, or an upper layer masks the
///   canvas (an effect or a letterboxing `contain` fit) — that span plays the
///   rendered *composite* (video `overlay`ed, audio `amix`ed), merged with its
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
pub(super) enum Step<'a> {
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
pub(super) fn composite_steps(project: &Project) -> Result<Vec<Step<'_>>, PreviewError> {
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

pub(super) fn step_needs_proxy(project: &Project, step: &Step<'_>) -> bool {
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
