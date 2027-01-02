use std::path::Path;

use nle_core::timeline::{
    Effect, Segment as TimelineSegment, Track, TransitionKind, TransitionSource,
};
use nle_core::{Project, Seconds};

use super::{PreviewError, Segment};

/// One interval of the composite: `[start, end)` and what plays there.
#[derive(Debug)]
pub(super) struct Window {
    pub(super) start: Seconds,
    pub(super) end: Seconds,
    pub(super) kind: WindowKind,
}

#[derive(Debug)]
pub(super) enum WindowKind {
    /// One track's material: `edl://` plays the segment (or its proxy),
    /// offset into it.
    Segment(TimelineSegment, Seconds),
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
/// hole; a gap falls through. Nested sequences are resolved through the
/// flatten resolver first, so their child base/overlay/audio tracks plan like
/// a flat timeline; plain raw child leaves keep the EDL path.
#[cfg(test)]
pub(super) fn composite_windows(project: &Project) -> Result<Vec<Window>, PreviewError> {
    let flat = crate::proxy::flatten_active(project)?;
    composite_windows_on(&flat)
}

fn composite_windows_on(project: &Project) -> Result<Vec<Window>, PreviewError> {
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
                TimelineSegment::Clip(_)
                | TimelineSegment::Transition(_)
                | TimelineSegment::Text(_) => Some((vi, t.segments[si].clone(), t.start_of(si))),
                TimelineSegment::Gap(_)
                | TimelineSegment::Adjustment(_)
                | TimelineSegment::Sequence(_) => None,
            }
        });
        // An adjustment layer is transparent when picking the topmost picture,
        // but its graded composite is rendered: force a mix window over any
        // adjustment span on an unmuted video track.
        let adjusted = video.iter().any(|t| {
            t.index_at(a)
                .is_some_and(|si| matches!(t.segments[si], TimelineSegment::Adjustment(_)))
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
            _ if mixed || masked || adjusted => WindowKind::Mix,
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
/// With `audio_source = Tracks` the export drops a video track's embedded
/// sound, so a video-track clip is not an audible mix even when the file has
/// an audio stream.
fn audible(project: &Project, kind: nle_core::timeline::TrackKind, seg: &TimelineSegment) -> bool {
    if project.audio_source == nle_core::AudioSource::Tracks
        && kind == nle_core::timeline::TrackKind::Video
    {
        return false;
    }
    let heard = |id: u32| project.asset(id).is_some_and(|a| a.probe.has_audio());
    match seg {
        TimelineSegment::Clip(c) => heard(c.asset),
        TimelineSegment::Transition(t) => {
            t.a.asset().is_some_and(heard) || t.b.asset().is_some_and(heard)
        }
        TimelineSegment::Gap(_)
        | TimelineSegment::Text(_)
        | TimelineSegment::Adjustment(_)
        | TimelineSegment::Sequence(_) => false,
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
    let audible_at = |t: &Track, kind: nle_core::timeline::TrackKind| {
        t.index_at(at)
            .is_some_and(|si| audible(project, kind, &t.segments[si]))
    };
    use nle_core::timeline::TrackKind;
    video
        .iter()
        .enumerate()
        .any(|(vi, t)| Some(vi) != picked && audible_at(t, TrackKind::Video))
        || audio.iter().any(|t| audible_at(t, TrackKind::Audio))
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
        // rendered material, so ask the same question of both sides. One
        // black side on an upper track is an alpha fade to the lower
        // composite when picture is below (the export does the same), so it
        // is masked even without an effect; a dip stays opaque instead.
        TimelineSegment::Transition(t) => {
            let one_black = !matches!(t.kind, TransitionKind::Dip { .. })
                && (matches!(t.a, TransitionSource::Black)
                    ^ matches!(t.b, TransitionSource::Black));
            one_black
                || [&t.a, &t.b].into_iter().any(|side| match side {
                    TransitionSource::Clip { asset, effects, .. } => {
                        contain
                            || project
                                .asset(*asset)
                                .and_then(|a| a.video_size())
                                .is_some_and(|size| Effect::masks(effects, size))
                    }
                    TransitionSource::Black => false,
                })
        }
        // A transparent text lets lower tracks show through; an opaque title
        // card is a full-frame picture of its own.
        TimelineSegment::Text(t) => t.style.is_transparent(),
        // Adjustment spans are forced into Mix windows before masking is
        // consulted; the layer itself has no picture.
        TimelineSegment::Adjustment(_) | TimelineSegment::Gap(_) | TimelineSegment::Sequence(_) => {
            false
        }
    }
}

/// Is any track *below* `picked` showing picture at `at`? `video` is in
/// stacking order (bottom first), so everything before `picked` is underneath.
fn lower_track_has_video(video: &[&Track], picked: usize, at: Seconds) -> bool {
    video[..picked].iter().any(|t| {
        t.index_at(at).is_some_and(|si| {
            matches!(
                t.segments[si],
                TimelineSegment::Clip(_)
                    | TimelineSegment::Transition(_)
                    | TimelineSegment::Text(_)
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
    windows: &[Window],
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

/// Every transition's `[start, end)` on an unmuted video track, with nested
/// windows flattened so a child transition is atomic like a flat one.
pub(super) fn transition_spans(project: &Project) -> Vec<(Seconds, Seconds)> {
    match crate::proxy::flatten_active(project) {
        Ok(flat) => transition_spans_on(&flat),
        // Callers that can fail flatten and report the typed error separately;
        // this infallible view is only used for still/stream safety checks.
        Err(_) => Vec::new(),
    }
}

fn transition_spans_on(project: &Project) -> Vec<(Seconds, Seconds)> {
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
pub(super) enum Step {
    Window(Window),
    Span(Seconds, Seconds),
}

/// [`composite_segments`] with render progress: `(finished, total, fraction of
/// the one in flight)`. Every proxy-needed segment/span is cut into windows
/// (see [`super::windows`]); this synchronous path renders all of them, in the
/// same order the monitor warms them, so bare `nile edl` plays the same
/// content the monitor's composite plays (the TUI cuts its focus chunk into
/// 1 s files, so the path lists differ). (`nile edl --track N` stays
/// unwindowed.)
pub fn composite_segments_with(
    project: &Project,
    project_path: &Path,
    progress: ProgressFn<'_>,
) -> Result<Vec<Segment>, PreviewError> {
    let units = super::windows::plan(project, super::windows::proxy_window())?;
    let (segs, _) = super::windows::run(
        project,
        project_path,
        &units,
        Seconds::from_integer(0),
        None,
        false,
        None,
        progress,
        &mut |_, _| {},
    )?;
    Ok(segs)
}

/// Build the ordered plan without rendering anything: windows outside a mix
/// span, and the spans themselves.
pub(super) fn composite_steps(project: &Project) -> Result<Vec<Step>, PreviewError> {
    let flat = crate::proxy::flatten_active(project)?;
    composite_steps_on(&flat)
}

fn composite_steps_on(project: &Project) -> Result<Vec<Step>, PreviewError> {
    let windows = composite_windows_on(project)?;
    let spans = composite_spans(&windows, &transition_spans_on(project));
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

/// Does this plan step need an ffmpeg render? Used by the plan tests; the
/// windowed render counts `windows::Unit`s instead.
#[cfg(test)]
pub(super) fn step_needs_proxy(project: &Project, step: &Step) -> bool {
    match step {
        Step::Span(..) => true,
        Step::Window(w) => window_needs_proxy(project, w),
    }
}

pub(super) fn window_needs_proxy(project: &Project, window: &Window) -> bool {
    match &window.kind {
        WindowKind::Segment(seg, _) => crate::proxy::needs_proxy(project, seg),
        WindowKind::Mix | WindowKind::Gap => false,
    }
}
