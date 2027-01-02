//! Proxy render cache for the monitor.
//!
//! `edl://` can neither apply effects nor blend a transition, so those
//! segments are rendered once into the project's
//! `.nile/<project-id>/cache/proxy/<hash>.mp4` and the monitor plays the proxy
//! instead of the raw source. The hash covers everything the render reads, so
//! a change (or a replaced file) re-renders.
//!
//! An entry's mtime is when it was rendered (a cache hit does not touch it).
//! Nothing sweeps on its own: `nile cache prune` / `:cache prune` deletes
//! entries older than a chosen age, explicitly. A pruned proxy simply
//! re-renders on the next play.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use nle_core::Project;
use nle_core::Seconds;
use nle_core::timeline::Segment;
use nle_core::{FlattenError, flatten_sequence};
use nle_ffmpeg::ExportError;
use thiserror::Error;

mod cache;
mod graph;
mod key;
mod render;

pub use cache::{PruneReport, prune, prune_at, tmp_file};
pub use graph::composite_proxy_with;
pub(crate) use graph::{slice_tracks, trim_segment};
pub(crate) use key::hash_nested_dependencies;
#[cfg(feature = "tui")]
pub(crate) use key::still_hash;
#[cfg(any(test, feature = "tui"))]
pub(crate) use render::proxy_canvas;
pub use render::{proxy_for, proxy_for_with};

/// Bump when the *meaning* of a segment changes — a filter rewrite, a new
/// normalize — not only its JSON fields. The hash moves, old renders are
/// abandoned, and a stale proxy can't be served by the new compiler.
///
/// 7→8: a keyed crop's pass graph started honouring the sequence fit.
/// 8→9: it now scales/pads the crop window directly onto the output instead
/// of placing the window on the source canvas, so an off-centre pan no longer
/// goes black under `cover`.
/// 9→10: proxies now render at a capped 1280-px long edge; a full-canvas entry
/// from before must not be served (the key alone would still match).
/// 10→11: keyed crops supersample the source at 2x and downscale with lanczos.
/// 11→12: a keyed zoom's size changes are densified into one-frame passes, so
/// the same crop JSON renders differently.
/// 12→13: an upper-track transition with a black side fades into the lower
/// composite instead of painting black over it.
/// 13→14: preview keyed crops render at 1x the source (proxies, the stream and
/// stills); a deliverable keeps the 2x supersample.
/// 14→15: the general keyed-effect stack compiler replaces the keyed-crop
/// reframe path (crop is a canvas-space stack effect; every kind can key).
/// 15→16: post-15 graph changes for the same segment JSON — keyed stacks use
/// `exact=1` and a source picture box, fit scales pin `threads=1`, and an
/// upper-track Dip through black uses the corrected overlay alpha.
/// 16→17: static crops render `exact=1` to match geometry/CV tracking, and
/// matte filters preserve YUV planes through the `geq=lum/cb/cr/a` rewrite.
pub(crate) const RENDER_VERSION: u64 = 17;

#[derive(Debug, Error)]
pub enum ProxyError {
    #[error("no output size or frame rate set — add a clip first")]
    NoSettings,
    #[error(transparent)]
    Flatten(#[from] FlattenError),
    #[error(transparent)]
    Edit(#[from] nle_core::edit::EditError),
    #[error(transparent)]
    Export(#[from] ExportError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Does this segment need a proxy (something `edl://` can't express)?
///
/// An EDL entry plays a file the way mpv finds it: no filter, no rate, no
/// scale. So a proxy is needed for
/// - an effect, or a non-1× retime (the raw source would play unfiltered);
/// - a transition (it is a blend of two sides);
/// - a text segment (drawtext is not an `edl://` entry; always proxied);
/// - a non-stretch sequence **fit**, which `edl://` cannot express;
/// - a clip whose picture **size** differs from the sequence's. The export
///   scales every clip to the sequence geometry (`scale=w:h,setsar=1`), while
///   mpv re-frames a raw file to *its* aspect (bars) — and the transition
///   beside such a clip *is* scaled, so the framing would jump at the seam;
/// - a video clip whose embedded sound the sequence silences
///   (`audio_source = tracks`). `edl://` would play that sound.
pub fn needs_proxy(project: &Project, seg: &Segment) -> bool {
    match seg {
        Segment::Clip(c) => {
            // `edl://` cannot hold a still for a clip's length, so an image is
            // always proxied (the render loops it into a real video).
            project.asset(c.asset).is_some_and(|a| a.is_image())
                || !c.effects.is_empty()
                || c.speed != Seconds::from_integer(1)
                || project.fit != nle_core::Fit::Stretch
                || off_geometry(project, c.asset)
                || silenced_embedded_audio(project, c)
        }
        Segment::Transition(_) => true,
        // Text always renders through the export graph (drawtext is not an
        // `edl://` entry), so it is always proxied.
        Segment::Text(_) => true,
        // An adjustment layer has no `edl://` picture; its effect stack
        // renders through the export graph.
        Segment::Adjustment(_) => true,
        // An unresolved nested reference is never an `edl://` entry. Preview
        // planning flattens first so raw child leaves still play directly;
        // a bare nested segment takes the proxy/render path instead.
        Segment::Sequence(_) => true,
        Segment::Gap(_) => false,
    }
}

/// The flattened active view plus the original-root-track → flattened-base
/// mapping. Extras stay in `project.timeline` for composite planning, while
/// root-addressed views (`nile edl --track N`) use `root_tracks`.
pub(crate) struct FlattenedActive<'a> {
    pub(crate) project: Cow<'a, Project>,
    pub(crate) root_tracks: Vec<usize>,
}

/// The active sequence resolved through the pure flatten resolver, or the
/// borrowed project untouched when it has no nested segments. Keeping the
/// flat path borrowed is what keeps flat EDL/proxy/render behavior identical;
/// callers fallible on nested input map the typed `FlattenError`.
pub(crate) fn flatten_active(project: &Project) -> Result<Cow<'_, Project>, FlattenError> {
    Ok(flatten_active_mapped(project)?.project)
}

/// [`flatten_active`] preserving the original root track index mapping (flat
/// projects map each root track to itself).
pub(crate) fn flatten_active_mapped(
    project: &Project,
) -> Result<FlattenedActive<'_>, FlattenError> {
    let nested = project.timeline.tracks.iter().any(|track| {
        track
            .segments
            .iter()
            .any(|segment| matches!(segment, Segment::Sequence(_)))
    });
    if !nested {
        return Ok(FlattenedActive {
            project: Cow::Borrowed(project),
            root_tracks: (0..project.timeline.tracks.len()).collect(),
        });
    }
    let flat = flatten_sequence(project, project.active_id(), None)?;
    Ok(FlattenedActive {
        project: Cow::Owned(project.with_active_timeline(flat.timeline)),
        root_tracks: flat.root_tracks,
    })
}

/// A proxy carries the picture and the clip's plain audio; the sequence's
/// audio post (normalize/fades) belongs to the one continuous master. Baking
/// it per window would fade/loudnorm every boundary of a long scoped build.
/// Callers flatten first so child settings still match the parent's post.
pub(crate) fn without_post(project: &Project) -> Project {
    let mut p = project.clone();
    p.audio = nle_core::AudioSettings::default();
    p
}

/// A tracks-only sequence drops a video clip's embedded sound; the monitor
/// must render it rather than let `edl://` play the camera audio.
fn silenced_embedded_audio(project: &Project, clip: &nle_core::Clip) -> bool {
    project.audio_source == nle_core::AudioSource::Tracks
        && project
            .timeline
            .tracks
            .iter()
            .filter(|track| track.kind == nle_core::TrackKind::Video)
            .flat_map(|track| track.segments.iter())
            .any(|segment| matches!(segment, Segment::Clip(c) if c.id == clip.id))
        && project
            .asset(clip.asset)
            .is_some_and(|asset| asset.probe.has_audio())
}

/// Whether the asset's picture size differs from the sequence's, so `edl://`
/// would preview it at another size/aspect than the export renders.
fn off_geometry(project: &Project, asset: u32) -> bool {
    let Some(v) = &project.video else {
        return false;
    };
    match project.asset(asset).and_then(|a| a.video_size()) {
        Some((w, h)) => (w, h) != (v.width, v.height),
        None => false,
    }
}

/// The proxy directory inside a project's state folder.
pub fn proxy_cache_dir(project_path: &Path) -> PathBuf {
    nle_store::state::cache_dir(project_path).join("proxy")
}

#[cfg(test)]
mod tests;
