use std::path::{Path, PathBuf};

use nle_core::FlattenError;
use nle_core::Project;
use nle_core::Seconds;
use nle_core::edit::EditError;
use nle_core::time::{checked_add, secs_f64};
use nle_core::timeline::{
    Clip, Gap, MAX_TIMELINE_SECONDS, Segment, Track, TrackKind, checked_source_time,
};

use super::ProxyError;
use super::key::span_hash;
use super::render::render_cached;

/// The cached composite of `[start, end)` — the span rendered the way the
/// export renders it: every unmuted track's slice, video `overlay`ed and audio
/// `amix`ed. The monitor plays this where `edl://` (one source per span) can't
/// express the window: another track is audible, or the top layer is masked
/// (a crop/scale) with picture below it, so both layers must be composited.
/// Reports this render's fraction (0–1).
pub fn composite_proxy_with(
    project: &Project,
    start: Seconds,
    end: Seconds,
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
    let duration = secs_f64(&(end - start));
    let (pw, ph) = super::render::proxy_canvas((w, h), secs_f64(&project.timeline.end()));
    let flat = super::flatten_active(project)?;
    let tracks = slice_tracks_on(&flat, start, end)?;
    // Hash the original project view so its nested dependency digest covers
    // referenced child edits; the sliced tracks carry flattened content.
    let hash = span_hash(&super::without_post(project), &tracks, pw, ph);
    let mut p = super::without_post(&flat);
    p.timeline.tracks = tracks;
    render_cached(&p, hash, duration, (pw, ph), progress, project_path)
}

/// Every unmuted track's segments covering `[start, end)`, trimmed at the edges
/// and padded to the span. A span's bounds are window boundaries, so no
/// segment is cut *inside* — but a boundary from one track can fall inside
/// another track's clip, so edge segments are trimmed to fit. Transitions are
/// never cut: `composite_spans` widens a span to contain any it straddles.
pub(crate) fn slice_tracks(
    project: &Project,
    start: Seconds,
    end: Seconds,
) -> Result<Vec<Track>, ProxyError> {
    let flat = super::flatten_active(project)?;
    slice_tracks_on(&flat, start, end)
}

/// [`slice_tracks`] for an already-flattened project view.
pub(super) fn slice_tracks_on(
    project: &Project,
    start: Seconds,
    end: Seconds,
) -> Result<Vec<Track>, ProxyError> {
    let span = end - start;
    let mut sliced: Vec<Track> = project
        .timeline
        .tracks
        .iter()
        .filter(|t| !t.muted)
        .map(|track| {
            let mut segments: Vec<Segment> = Vec::new();
            let mut filled = Seconds::from_integer(0);
            let mut pos = Seconds::from_integer(0);
            for seg in &track.segments {
                let seg_end = pos + seg.duration();
                let (lo, hi) = (pos.max(start), seg_end.min(end));
                if hi > lo {
                    let at = lo - start;
                    if at > filled {
                        segments.push(Segment::Gap(Gap {
                            duration: at - filled,
                        }));
                        filled = at;
                    }
                    let piece = trim_segment(project, seg, lo - pos, hi - lo)?;
                    filled += piece.duration();
                    segments.push(piece);
                }
                pos = seg_end;
            }
            // The export pads a short track out to the timeline length; do the
            // same so the slice spans exactly `[start, end)` (a track with
            // nothing in the span becomes one gap).
            if filled < span {
                segments.push(Segment::Gap(Gap {
                    duration: span - filled,
                }));
            }
            Ok(Track {
                kind: track.kind,
                muted: false,
                sync: true,
                segments,
            })
        })
        .collect::<Result<Vec<Track>, ProxyError>>()?;
    // A fully-muted video timeline still renders: the export needs a video
    // layer, so give it one of black (a gap) rather than failing.
    if !sliced.iter().any(|t| t.kind == TrackKind::Video) {
        sliced.push(Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments: vec![Segment::Gap(Gap { duration: span })],
        });
    }
    Ok(sliced)
}

/// The `[offset, offset + len)` part of `seg`, in span-relative time. Clips,
/// text and adjustments are sliced; a span is widened to contain a transition
/// whole, because a partial crossfade isn't expressible.
pub(crate) fn trim_segment(
    project: &Project,
    seg: &Segment,
    offset: Seconds,
    len: Seconds,
) -> Result<Segment, ProxyError> {
    Ok(match seg {
        Segment::Gap(_) => Segment::Gap(Gap { duration: len }),
        Segment::Clip(c) => {
            let too_long = || EditError::TooLong(MAX_TIMELINE_SECONDS);
            let end = checked_add(&offset, &len).ok_or_else(too_long)?;
            let mut piece = Clip {
                asset_in: checked_source_time(c.asset_in, c.speed, offset).ok_or_else(too_long)?,
                asset_out: checked_source_time(c.asset_in, c.speed, end).ok_or_else(too_long)?,
                ..c.clone()
            };
            // The slice's head is clip-relative timeline `offset`, so advance
            // the crop origin exactly like a trim-in; otherwise the proxy
            // animates from the head. Keys are never truncated: the pass plan
            // keeps its authored interpolation range and only renders the
            // visible slice, so both ends stay on the full clip's line.
            piece.rebase_crop_keys(offset)?;
            Segment::Clip(piece)
        }
        Segment::Text(t) => {
            // A text slice is its own duration window; its render reads no
            // source time, only the requested length.
            let mut piece = t.clone();
            piece.duration = len;
            Segment::Text(piece)
        }
        Segment::Adjustment(a) => Segment::Adjustment(a.trimmed(offset, len)?),
        Segment::Sequence(nested) => {
            return Err(ProxyError::Flatten(FlattenError::Slice {
                sequence: project.active_id(),
                detail: format!(
                    "nested segment #{} must be flattened before trimming",
                    nested.id
                ),
            }));
        }
        Segment::Transition(t) => {
            // `composite_spans` widens a span to contain any transition whole,
            // so it arrives uncut (`offset == 0`, `len == dur`); keep it as-is
            // and let the export graph render the crossfade.
            debug_assert_eq!(offset, Seconds::from_integer(0));
            debug_assert_eq!(len, t.dur);
            seg.clone()
        }
    })
}
