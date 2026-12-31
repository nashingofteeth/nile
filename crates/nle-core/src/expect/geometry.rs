//! Time-aware geometry for the CV checks: resolve a clip's effect stack at a
//! sampled clip-local time and lower it to the static chain the export's own
//! `Effect::geometry` tracker models.
//!
//! Every geometry/matte effect resolves through the same static tracker: the
//! per-frame stack is lowered with [`Effect::resolved_stack`] and fed to
//! [`Effect::geometry`], so keyed crop/scale/offset and matte windows compose
//! in list order. Active adjustment layers are applied after the sequence fit
//! on the output canvas, matching the export composite. The opaque box stays
//! separate from the tracked matte mask; image mattes mark the geometry
//! unmodeled so checks answer unverifiable.

use crate::project::{Fit, Sequence};
use crate::time::{Seconds, checked_sub};
use crate::timeline::{Effect, EffectGeometry, Segment, TrackKind};

/// The supersample factor the export uses for this clip's resolved stack:
/// keyed clips compile through the 2× deliverable stack, static clips at 1×.
pub(super) fn geometry_scale(effects: &[Effect]) -> u32 {
    if effects.iter().any(Effect::is_keyed) {
        2
    } else {
        1
    }
}

fn has_geometry_effects(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Crop { .. }
                | Effect::Scale { .. }
                | Effect::Offset { .. }
                | Effect::Matte { .. }
                | Effect::ImageMatte { .. }
        )
    })
}

/// Resolve `effects` at clip-local `local` into a static chain for
/// `Effect::geometry`. `None` means the stack has no geometry effect at all,
/// so the picture fills the source frame and no canvas probe is needed.
pub(super) fn geometry_chain_at(effects: &[Effect], local: Seconds) -> Option<Vec<Effect>> {
    if !has_geometry_effects(effects) {
        return None;
    }
    Some(
        Effect::resolved_stack(effects, local)
            .into_iter()
            .map(|resolved| resolved.to_effect())
            .collect(),
    )
}

/// Resolved adjustment stacks active at `timeline`, in export order: tracks
/// at or above the clip's track (bottom→top), unmuted video only, each
/// adjustment sampled at its segment-local time.
pub(super) fn adjustment_chains_at(
    sequence: &Sequence,
    clip_track: usize,
    timeline: Seconds,
) -> Vec<Vec<Effect>> {
    let zero = Seconds::from_integer(0);
    let mut chains = Vec::new();
    for track in sequence.timeline.tracks.iter().skip(clip_track) {
        if track.muted || track.kind != TrackKind::Video {
            continue;
        }
        let mut start = zero;
        for segment in &track.segments {
            let end = start + segment.duration();
            if let Segment::Adjustment(adjustment) = segment
                && start <= timeline
                && timeline < end
            {
                let local = checked_sub(&timeline, &start).unwrap_or(zero);
                chains.push(
                    Effect::resolved_stack(&adjustment.effects, local)
                        .into_iter()
                        .map(|resolved| resolved.to_effect())
                        .collect(),
                );
            }
            start = end;
        }
    }
    chains
}

/// Does any active adjustment stack carry a geometry/matte effect?
pub(super) fn adjustments_have_geometry(chains: &[Vec<Effect>]) -> bool {
    chains.iter().any(|chain| has_geometry_effects(chain))
}

/// The clip's geometry after the report fit and every active adjustment
/// stack, in output-canvas pixels. The clip resolves in source pixels (with
/// the keyed 2× supersample) and is fitted onto `canvas`; each adjustment
/// resolves as a full-canvas operator through the export's picture tracker
/// and composes with the clip box/map/mask.
pub(super) fn output_geometry_at(
    clip_effects: &[Effect],
    clip_local: Seconds,
    source: (u32, u32),
    fit: Fit,
    canvas: (u32, u32),
    adjustments: &[Vec<Effect>],
) -> EffectGeometry {
    let chain = geometry_chain_at(clip_effects, clip_local).unwrap_or_default();
    let scale = geometry_scale(clip_effects);
    let mut geometry =
        EffectGeometry::scaled(&chain, source, scale).fitted(source, fit, canvas, scale);
    for chain in adjustments {
        let adjustment = EffectGeometry::scaled(chain, canvas, 1);
        geometry = geometry.adjusted(adjustment, canvas);
    }
    geometry
}
