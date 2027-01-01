//! The chunk planner: frame-aligned cut points, chunk windows and widening
//! over whole transitions.

use super::*;

pub(super) struct Chunk {
    pub(super) a: Seconds,
    pub(super) b: Seconds,
    pub(super) pre: Seconds,
    pub(super) post: Seconds,
}

/// Is `span * rate` a whole number the frame grid can represent?
///
/// `Seconds` is `Ratio<i64>`, so a plain `*` panics in debug and wraps in
/// release when a user `--fps` or an ffprobe rate is extreme. Cross-multiply
/// in `i128` (each `i64 × i64` fits) and require the reduced integer to fit
/// `i64` — the same test `Ratio::is_integer` makes, without the overflowing
/// product. A non-representable rate refuses the frame-aligned path.
fn on_frame_grid(span: Seconds, rate: Seconds) -> bool {
    let num = i128::from(*span.numer()) * i128::from(*rate.numer());
    let den = i128::from(*span.denom()) * i128::from(*rate.denom());
    den != 0 && num % den == 0 && i64::try_from(num / den).is_ok()
}

pub(super) fn frame_aligned(project: &Project) -> bool {
    let Some(fps) = project.fps else {
        return false;
    };
    if fps <= Seconds::from_integer(0) {
        return false;
    }
    project.timeline.tracks.iter().all(|track| {
        track.segments.iter().all(|seg| {
            if !on_frame_grid(seg.duration(), fps) {
                return false;
            }
            match seg {
                Segment::Clip(c) => {
                    if track.kind == nle_core::TrackKind::Video {
                        let Some(asset) = project.asset(c.asset) else {
                            return false;
                        };
                        let Some(source_fps) = asset.probe.fps() else {
                            return false;
                        };
                        if !on_frame_grid(c.asset_in, source_fps)
                            || !on_frame_grid(c.asset_out, source_fps)
                        {
                            return false;
                        }
                    }
                }
                Segment::Transition(tr) => {
                    for side in [&tr.a, &tr.b] {
                        if let nle_core::timeline::TransitionSource::Clip {
                            asset,
                            src_in,
                            src_out,
                            ..
                        } = side
                        {
                            let Some(asset) = project.asset(*asset) else {
                                return false;
                            };
                            let Some(source_fps) = asset.probe.fps() else {
                                return false;
                            };
                            if !on_frame_grid(*src_in, source_fps)
                                || !on_frame_grid(*src_out, source_fps)
                            {
                                return false;
                            }
                        }
                    }
                }
                Segment::Gap(_)
                | Segment::Text(_)
                | Segment::Adjustment(_)
                | Segment::Sequence(_) => {}
            }
            true
        })
    })
}

/// Every chunk boundary must start every video track on a source frame. The
/// per-clip check in [`frame_aligned`] covers each clip's existing in/out, but
/// a cut derived from one track can fall mid-clip on another; slicing there
/// invents a source cut that is not on the source's frame grid.
pub(super) fn boundaries_on_frames(project: &Project, chunks: &[Chunk]) -> bool {
    chunks.iter().all(|chunk| {
        [chunk.pre, chunk.post].iter().all(|at| {
            project
                .timeline
                .video_tracks()
                .all(|track| track_starts_on_a_frame(project, track, *at))
        })
    })
}

pub(super) fn track_starts_on_a_frame(project: &Project, track: &Track, at: Seconds) -> bool {
    // A boundary exactly on a segment edge is the case `frame_aligned` already
    // covers (the clip's own `asset_in`); only a cut inside a clip needs the
    // source position at that offset.
    let Some(i) = track.index_at(at) else {
        return true;
    };
    let start = track.start_of(i);
    if start == at {
        return true;
    }
    match &track.segments[i] {
        Segment::Clip(c) => {
            let Some(asset) = project.asset(c.asset) else {
                return false;
            };
            let Some(fps) = asset.probe.fps() else {
                return false;
            };
            on_frame_grid(c.source_at(at - start), fps)
        }
        Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => true,
        // `chunks` widens each chunk over every blend it touches, so a cut can
        // only land inside one if that widening did not converge.
        Segment::Transition(_) => false,
    }
}

/// All frame-aligned cut points, plus transition midpoints, in [0, total].
///
/// All-or-nothing: a point whose frame grid is not representable rejects the
/// whole planner (`None`) instead of leaving an off-grid candidate behind.
pub(super) fn candidates(project: &Project) -> Option<Vec<Seconds>> {
    let total = project.timeline.end();
    let fps = project.fps.as_ref();
    let mut points = vec![Seconds::from_integer(0), total];
    for track in &project.timeline.tracks {
        let mut acc = Seconds::from_integer(0);
        for seg in &track.segments {
            let end = acc + seg.duration();
            points.push(acc);
            points.push(end);
            if let Segment::Transition(tr) = seg {
                points.push(acc + tr.dur / Seconds::from_integer(2));
            }
            acc = end;
        }
    }
    points.retain(|p| *p > Seconds::from_integer(0) && *p < total);
    points.push(Seconds::from_integer(0));
    points.push(total);
    for p in &mut points {
        *p = snap(fps, *p)?;
    }
    points.sort();
    points.dedup();
    Some(points)
}

pub(super) fn choose_cuts(project: &Project, workers: usize) -> Option<Vec<Seconds>> {
    let total = project.timeline.end();
    let points = candidates(project)?;
    let mut chosen: Vec<Seconds> = Vec::new();
    for i in 1..workers {
        let target = total * Seconds::new(i as i64, workers as i64);
        let best = points
            .iter()
            .filter(|p| **p > Seconds::from_integer(0) && **p < total && !chosen.contains(p))
            .min_by(|a, b| {
                let da = (secs_f64(a) - secs_f64(&target)).abs();
                let db = (secs_f64(b) - secs_f64(&target)).abs();
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            });
        if let Some(best) = best {
            chosen.push(*best);
        }
    }
    chosen.sort();
    chosen.dedup();
    let mut cuts = vec![Seconds::from_integer(0)];
    cuts.extend(chosen);
    cuts.push(total);
    Some(cuts)
}

pub(super) fn chunks(project: &Project, cuts: &[Seconds]) -> Result<Vec<Chunk>> {
    let transitions = transitions(project);
    let mut out = Vec::new();
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        // Include every transition that overlaps this output range, whole:
        // the graph needs both sides and the blend itself. Widening can reach
        // a blend on another track, so repeat until the range stops growing.
        let mut pre = a;
        let mut post = b;
        loop {
            let mut grew = false;
            for (start, end) in &transitions {
                if *start < post && *end > pre {
                    if *start < pre {
                        pre = *start;
                        grew = true;
                    }
                    if *end > post {
                        post = *end;
                        grew = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        out.push(Chunk { a, b, pre, post });
    }
    Ok(out)
}

pub(super) fn transitions(project: &Project) -> Vec<(Seconds, Seconds)> {
    let mut out = Vec::new();
    for track in &project.timeline.tracks {
        let mut acc = Seconds::from_integer(0);
        for seg in &track.segments {
            if let Segment::Transition(Transition { dur, .. }) = seg {
                out.push((acc, acc + *dur));
            }
            acc += seg.duration();
        }
    }
    out
}

/// Snap `t` to `fps`'s frame grid, or `None` when that grid position is not
/// representable. The planner treats `None` as "cannot chunk this project":
/// silently keeping `t` would put a cut between source frames.
///
/// The frame is rounded in exact rational arithmetic, not `f64`: at an
/// extreme rate the float product loses the fraction and picks a frame whose
/// `frame / fps` cannot be encoded (`9 s` at `3000000000000000001/3`).
pub(super) fn snap(fps: Option<&Seconds>, t: Seconds) -> Option<Seconds> {
    let Some(fps) = fps else { return Some(t) };
    let num = i128::from(*t.numer()) * i128::from(*fps.numer());
    let den = i128::from(*t.denom()) * i128::from(*fps.denom());
    let frame = round_ratio(num, den)?;
    nle_core::frames_to_seconds(frame, *fps)
}

/// `num / den` rounded to the nearest integer, ties away from zero, or
/// `None` when the result does not fit `i64`. Both intermediates fit `i128`;
/// `r >= den - r` makes the half-up test without a doubling overflow.
fn round_ratio(mut num: i128, mut den: i128) -> Option<i64> {
    if den == 0 {
        return None;
    }
    if den < 0 {
        num = num.checked_neg()?;
        den = den.checked_neg()?;
    }
    let whole = num.div_euclid(den);
    let rest = num.rem_euclid(den);
    // `rest > half` rounds up; a negative tie keeps the floor (away from
    // zero), a non-negative tie rounds up.
    let half = den - rest;
    let rounded = if rest > half || (num >= 0 && rest == half) {
        whole.checked_add(1)?
    } else {
        whole
    };
    i64::try_from(rounded).ok()
}

pub(super) fn fmt(t: &Seconds) -> String {
    format!("{:.3}", secs_f64(t))
}
