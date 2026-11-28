use std::path::{Path, PathBuf};

use nle_core::Project;
use nle_core::Seconds;
use nle_core::time::secs_f64;
use nle_core::timeline::{Clip, Gap, Segment, Track, TrackKind};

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
    let tracks = slice_tracks(project, start, end);
    let hash = span_hash(project, &tracks, w, h);
    let duration = secs_f64(&(end - start));
    let mut p = project.clone();
    p.timeline.tracks = tracks;
    render_cached(&p, hash, duration, progress, project_path)
}

/// Every unmuted track's segments covering `[start, end)`, trimmed at the edges
/// and padded to the span. A span's bounds are window boundaries, so no
/// segment is cut *inside* — but a boundary from one track can fall inside
/// another track's clip, so edge segments are trimmed to fit. Transitions are
/// never cut: `composite_spans` widens a span to contain any it straddles.
pub(super) fn slice_tracks(project: &Project, start: Seconds, end: Seconds) -> Vec<Track> {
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
                    let piece = trim_segment(
                        seg,
                        lo - pos,
                        hi - lo,
                        project.fps.unwrap_or(Seconds::from_integer(30)),
                    );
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
            Track {
                kind: track.kind,
                muted: false,
                segments,
            }
        })
        .collect();
    // A fully-muted video timeline still renders: the export needs a video
    // layer, so give it one of black (a gap) rather than failing.
    if !sliced.iter().any(|t| t.kind == TrackKind::Video) {
        sliced.push(Track {
            kind: TrackKind::Video,
            muted: false,
            segments: vec![Segment::Gap(Gap { duration: span })],
        });
    }
    sliced
}

/// The `[offset, offset + len)` part of `seg`, in span-relative time. Clips and
/// gaps only: a span is widened to contain a transition whole, because a
/// partial crossfade isn't expressible.
pub(super) fn trim_segment(seg: &Segment, offset: Seconds, len: Seconds, fps: Seconds) -> Segment {
    match seg {
        Segment::Gap(_) => Segment::Gap(Gap { duration: len }),
        Segment::Clip(c) => {
            let mut piece = Clip {
                asset_in: c.source_at(offset),
                asset_out: c.source_at(offset + len),
                ..c.clone()
            };
            // The slice's head is clip-relative timeline `offset`, so re-base
            // crop keys onto it exactly like a trim-in; otherwise the proxy
            // animates from the old head. Pass the *pre-slice* duration:
            // `piece` has already lost both the head and the tail, so
            // `piece.duration()` would compress the pass that ended at the
            // original clip end.
            piece.rebase_crop_keys(offset, c.duration());
            // Only a slice that ends before the clip's tail cuts the crop:
            // then end the pass at the sampled value instead of stretching the
            // next key's window to the slice end. Sample against the piece's
            // own pre-tail-cut duration (`head removed, tail not yet`), not
            // the whole source clip. A slice that reaches the clip end keeps
            // the normal stretched-tail semantics.
            if offset + len < c.duration() {
                piece.truncate_crop_keys(len, c.duration() - offset, fps);
            }
            Segment::Clip(piece)
        }
        Segment::Transition(t) => {
            // `composite_spans` widens a span to contain any transition whole,
            // so it arrives uncut (`offset == 0`, `len == dur`); keep it as-is
            // and let the export graph render the crossfade.
            debug_assert_eq!(offset, Seconds::from_integer(0));
            debug_assert_eq!(len, t.dur);
            seg.clone()
        }
    }
}


