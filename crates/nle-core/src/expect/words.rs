//! `words_complete`: audio coverage, or whole-word coverage read through a
//! stored transcript.

use crate::project::Project;
use crate::report::frame_edge;
use crate::time::{Seconds, format_seconds};
use crate::timeline::{Segment, TransitionSource, offset_of_source};

use super::{CheckOutcome, Ctx, failed, passed};

/// Timeline ranges where the mix carries sound, matching the exporter: a
/// clip whose asset probe reports audio, or a transition with at least one
/// clip side carrying audio (a black side is silence, see `graph/`'s
/// `acrossfade` inputs). Blends themselves stay video-only.
fn audible_spans(project: &Project, sequence: u32) -> Vec<(Seconds, Seconds)> {
    let Some(sequence) = project.sequence(sequence) else {
        return Vec::new();
    };
    let mut spans = Vec::new();
    for track in &sequence.timeline.tracks {
        if track.muted {
            continue;
        }
        let mut at = Seconds::from_integer(0);
        for segment in &track.segments {
            let end = at + segment.duration();
            if audible(project, segment) {
                spans.push((at, end));
            }
            at = end;
        }
    }
    spans.sort_by_key(|span| span.0);
    let mut merged: Vec<(Seconds, Seconds)> = Vec::new();
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.0 <= last.1 => last.1 = last.1.max(span.1),
            _ => merged.push(span),
        }
    }
    merged
}

/// Is any of `segment`'s audio-bearing? A tapeless asset on a video track
/// still contributes sound; an audio-track clip with a video-only asset
/// contributes none, exactly like the export's per-input `has_audio`.
fn audible(project: &Project, segment: &Segment) -> bool {
    match segment {
        Segment::Clip(clip) => asset_has_audio(project, clip.asset),
        Segment::Transition(transition) => {
            side_has_audio(project, &transition.a) || side_has_audio(project, &transition.b)
        }
        Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => false,
    }
}

fn side_has_audio(project: &Project, side: &TransitionSource) -> bool {
    match side {
        TransitionSource::Clip { asset, .. } => asset_has_audio(project, *asset),
        TransitionSource::Black => false,
    }
}

fn asset_has_audio(project: &Project, asset: u32) -> bool {
    project
        .asset(asset)
        .is_some_and(|asset| asset.probe.has_audio())
}

pub(super) fn check_words_complete(
    ctx: &Ctx<'_>,
    out: CheckOutcome,
    min_coverage: f64,
    transcript: &Option<String>,
) -> CheckOutcome {
    match transcript {
        None => check_audio_coverage(ctx, out, min_coverage),
        Some(hash) => check_transcript_words(ctx, out, min_coverage, hash),
    }
}

fn check_audio_coverage(ctx: &Ctx<'_>, mut out: CheckOutcome, min_coverage: f64) -> CheckOutcome {
    let audible = audible_spans(ctx.project, ctx.sequence);
    let mut covered = 0;
    for &(from, to, span) in &ctx.sections {
        for (start, end) in &audible {
            // The audio bed's cuts are not in the frame map (it is built from
            // video cuts), so intersect in seconds and count whole frames with
            // the report's own rounding.
            let lo = frame_edge(&(*start).max(span.timeline_start), &ctx.report.fps).max(from);
            let hi = frame_edge(&(*end).min(span.timeline_end), &ctx.report.fps).min(to);
            if hi > lo {
                covered += hi - lo;
            }
        }
    }
    let total = ctx.f1 - ctx.f0;
    let coverage = covered as f64 / total as f64;
    // 1.0 must pass when every frame is covered: the division can land a
    // hair below it in binary.
    let note = "this proves audio is not cut short, not that words are present";
    if coverage + 1e-9 >= min_coverage {
        out.detail = Some(format!(
            "audio covers {:.0}% of the checked frames; {note}",
            coverage * 100.0
        ));
        return passed(out);
    }
    failed(
        out,
        format!(
            "audio covers {:.0}% of the checked frames, need {:.0}%; {note}",
            coverage * 100.0,
            min_coverage * 100.0
        ),
    )
}

/// One place the transcript's asset is shown in the checked sequence, as a
/// linear map from asset source time to timeline time.
///
/// A clip is `(asset_in, asset_out)` over `speed`; a transition side is its
/// `(src_in, src_out)` over the blend's `dur` — the exporter renders the side
/// into `dur` at `(src_out - src_in) / dur`, so the same endpoints give the
/// mapping the picture actually has. Keeping the map as `(start, speed)`
/// rather than a closure means it is `Copy`, comparable in tests, and reads
/// like the model it mirrors.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shown {
    src_start: Seconds,
    src_end: Seconds,
    tl_start: Seconds,
    speed: Seconds,
}

impl Shown {
    fn timeline_of(&self, source: Seconds) -> Seconds {
        self.tl_start + offset_of_source(self.src_start, self.speed, source)
    }
}

/// Every shown span of `asset` on the sequence's **unmuted** tracks. Muted
/// tracks are skipped entirely: their material is not in the mix and the
/// monitor/export never show it.
fn shown_ranges(project: &Project, sequence: u32, asset: u32) -> Vec<Shown> {
    let Some(sequence) = project.sequence(sequence) else {
        return Vec::new();
    };
    let zero = Seconds::from_integer(0);
    let mut shown = Vec::new();
    for track in &sequence.timeline.tracks {
        if track.muted {
            continue;
        }
        let mut at = Seconds::from_integer(0);
        for segment in &track.segments {
            match segment {
                Segment::Clip(clip) if clip.asset == asset => shown.push(Shown {
                    src_start: clip.asset_in,
                    src_end: clip.asset_out,
                    tl_start: at,
                    speed: clip.speed,
                }),
                Segment::Transition(transition) => {
                    for side in [&transition.a, &transition.b] {
                        let TransitionSource::Clip {
                            asset: side_asset,
                            src_in,
                            src_out,
                            ..
                        } = side
                        else {
                            continue;
                        };
                        // A degenerate or overflowing side has no rate to map
                        // with; the model refuses it, and skipping keeps a
                        // hand-edited project from panicking in `Ratio`.
                        let Some(span) = side.checked_span() else {
                            continue;
                        };
                        let Some(speed) = side.checked_rate(transition.dur) else {
                            continue;
                        };
                        if *side_asset != asset || transition.dur <= zero || span <= zero {
                            continue;
                        }
                        shown.push(Shown {
                            src_start: *src_in,
                            src_end: *src_out,
                            tl_start: at,
                            speed,
                        });
                    }
                }
                _ => {}
            }
            // Every segment advances the timeline, muted material included:
            // the skip above is the track, not the position.
            at += segment.duration();
        }
    }
    shown
}

/// Whole-word coverage for a stored transcript.
///
/// A word is **relevant** when the part of it inside a shown source range maps
/// into the anchor span; it is **complete** only when one shown range holds the
/// whole word *and* its mapped span lies inside the anchor. So a trim, a split
/// or the span's own edges cut a word into an incomplete one, which is the
/// point: a viewer hears a fragment.
///
/// The anchor's exact span (`ctx.span`), not its frame-trimmed range, is the
/// boundary — `WordsComplete` has no tolerance, so a word half a frame outside
/// the anchor is cut.
fn check_transcript_words(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    min_coverage: f64,
    hash: &str,
) -> CheckOutcome {
    // A point has no span a whole word could occupy, so "no words" would be a
    // vacuous pass. Refuse the shape instead of pretending the word check ran.
    if ctx.span.0 == ctx.span.1 {
        out.detail =
            Some("a transcript words check needs a timeline range, not a point".to_string());
        return out;
    }
    let transcript = match ctx.analysis.transcript(hash) {
        Ok(transcript) => transcript,
        Err(error) => {
            out.detail = Some(error.to_string());
            return out;
        }
    };
    let Some(asset) = ctx.project.asset(transcript.asset) else {
        out.detail = Some(format!(
            "transcript asset #{} is not in the project",
            transcript.asset
        ));
        return out;
    };
    if !asset.probe.has_audio() {
        out.detail = Some(format!(
            "transcript asset #{} has no audio",
            transcript.asset
        ));
        return out;
    }
    let shown = shown_ranges(ctx.project, ctx.sequence, transcript.asset);
    if shown.is_empty() {
        out.detail = Some(format!(
            "transcript asset #{} is not on the checked sequence",
            transcript.asset
        ));
        return out;
    }
    // On the sequence is not enough: the anchored span has to show it. A words
    // check over a span that shows another asset cannot describe this span, so
    // refuse the shape instead of passing "no words".
    let in_span = shown.iter().any(|range| {
        let end = range.timeline_of(range.src_end);
        range.tl_start < ctx.span.1 && end > ctx.span.0
    });
    if !in_span {
        out.detail = Some(format!(
            "transcript asset #{} is not in the anchored span",
            transcript.asset
        ));
        return out;
    }

    let mut relevant = 0usize;
    let mut complete = 0usize;
    let mut first_incomplete = None;
    for word in &transcript.words {
        let mut is_relevant = false;
        let mut is_complete = false;
        for range in &shown {
            let overlap_start = word.start.max(range.src_start);
            let overlap_end = word.end.min(range.src_end);
            if overlap_end > overlap_start {
                // The overlap, not the whole word: a word half outside the
                // clip still shows its inside half.
                let from = range.timeline_of(overlap_start);
                let to = range.timeline_of(overlap_end);
                if from < ctx.span.1 && to > ctx.span.0 {
                    is_relevant = true;
                }
            }
            // One range must hold the word whole: a split cuts it even when
            // the two halves together cover the span.
            if word.start >= range.src_start && word.end <= range.src_end {
                let from = range.timeline_of(word.start);
                let to = range.timeline_of(word.end);
                if from >= ctx.span.0 && to <= ctx.span.1 {
                    is_complete = true;
                }
            }
        }
        if is_relevant {
            relevant += 1;
            if is_complete {
                complete += 1;
            } else if first_incomplete.is_none() {
                first_incomplete = Some(word);
            }
        }
    }

    if relevant == 0 {
        out.detail = Some("no transcript words in the anchored span".to_string());
        return passed(out);
    }
    let coverage = complete as f64 / relevant as f64;
    if coverage + 1e-9 >= min_coverage {
        out.detail = Some(format!("{complete}/{relevant} words complete"));
        return passed(out);
    }
    // A shortfall always has an incomplete word when `min_coverage` is in
    // [0, 1]; a payload from outside `add_annotation` may not, so the fallback
    // reports the count instead of panicking.
    let detail = match first_incomplete {
        Some(word) => format!(
            "{complete}/{relevant} words complete; \"{}\" at source {} s is cut",
            word.text,
            format_seconds(&word.start)
        ),
        None => format!("{complete}/{relevant} words complete"),
    };
    failed(out, detail)
}
