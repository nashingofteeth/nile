//! Time-aware geometry for the CV checks: resolve a clip's effect stack at a
//! sampled clip-local time and lower it to the static chain the export's own
//! `Effect::geometry` tracker models.
//!
//! Every geometry/matte effect resolves through the same static tracker: the
//! per-frame stack is lowered with [`Effect::resolved_stack`] and fed to
//! [`Effect::geometry`], so keyed crop/scale/offset and matte windows compose
//! in list order. The opaque box stays separate from the tracked matte mask;
//! image mattes mark the geometry unmodeled so checks answer unverifiable.

use crate::time::Seconds;
use crate::timeline::Effect;

/// The supersample factor the export uses for this clip's resolved stack:
/// keyed clips compile through the 2× deliverable stack, static clips at 1×.
pub(super) fn geometry_scale(effects: &[Effect]) -> u32 {
    if effects.iter().any(Effect::is_keyed) {
        2
    } else {
        1
    }
}

/// Resolve `effects` at clip-local `local` into a static chain for
/// `Effect::geometry`. `None` means the stack has no geometry effect at all,
/// so the picture fills the source frame and no canvas probe is needed.
pub(super) fn geometry_chain_at(effects: &[Effect], local: Seconds) -> Option<Vec<Effect>> {
    let has_geometry = effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Crop { .. }
                | Effect::Scale { .. }
                | Effect::Offset { .. }
                | Effect::Matte { .. }
                | Effect::ImageMatte { .. }
        )
    });
    if !has_geometry {
        return None;
    }
    Some(
        Effect::resolved_stack(effects, local)
            .into_iter()
            .map(|resolved| resolved.to_effect())
            .collect(),
    )
}
