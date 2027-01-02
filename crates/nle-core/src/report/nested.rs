//! Nested provenance attachment for render reports.
//!
//! Flattening replaces nested windows with fresh leaf ids. A report records
//! both the real leaf id (for existing readers) and the root-to-leaf nesting
//! chain, so colliding ids across root and child sequences stay unambiguous.

use std::collections::BTreeMap;

use crate::flatten::SegmentOrigin;

use super::{FrameSource, FrameSpan};

/// Rewrite fresh flatten ids to their real leaf ids and attach the nesting
/// chain to spans that came through at least one nested window.
pub(super) fn attach_origins(frame_map: &mut [FrameSpan], origins: &BTreeMap<u32, SegmentOrigin>) {
    for span in frame_map {
        let flat = source_id(&span.source);
        if let Some(origin) = flat
            .and_then(|id| origins.get(&id))
            .filter(|origin| !origin.nested.is_empty())
        {
            span.origin = Some(origin.clone());
        }
        remap_source_ids(&mut span.source, origins);
    }
}

/// Number of output spans that carry nested provenance.
pub(super) fn nested_span_count(frame_map: &[FrameSpan]) -> usize {
    frame_map
        .iter()
        .filter(|span| span.origin.as_ref().is_some_and(|o| !o.nested.is_empty()))
        .count()
}

fn source_id(source: &FrameSource) -> Option<u32> {
    match source {
        FrameSource::Clip { clip, .. } => Some(*clip),
        FrameSource::Blend { id, .. } | FrameSource::Text { id } => Some(*id),
        FrameSource::Black => None,
    }
}

/// Replace fresh flatten ids in a frame source with the real leaf segment ids
/// recorded by the resolver (clip, blend and text leaves all have id-bearing
/// origins; transparent adjustment layers never become a source).
fn remap_source_ids(source: &mut FrameSource, origins: &BTreeMap<u32, SegmentOrigin>) {
    let real = |id: u32| origins.get(&id).map_or(id, |origin| origin.segment);
    match source {
        FrameSource::Clip { clip, .. } => *clip = real(*clip),
        FrameSource::Blend { id, .. } | FrameSource::Text { id } => *id = real(*id),
        FrameSource::Black => {}
    }
}
