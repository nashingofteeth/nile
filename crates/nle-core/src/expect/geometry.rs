//! Time-aware geometry for the CV checks: resolve a clip's effect stack at a
//! sampled clip-local time and lower it to the static chain the export's own
//! `Effect::geometry` tracker models.
//!
//! A keyed crop and any keyed colour effect resolve exactly like their static
//! counterparts; keyed `scale`/`offset` are still marked unverifiable rather
//! than silently read from their static base fields.

use crate::time::Seconds;
use crate::timeline::Effect;

/// Resolve `effects` at clip-local `local` into a static chain for
/// `Effect::geometry`, or name a keyed geometry kind this checker does not
/// model yet. `Ok(None)` means the stack has no geometry effect at all, so the
/// picture fills the source frame and no canvas probe is needed.
pub(super) fn geometry_chain_at(
    effects: &[Effect],
    local: Seconds,
) -> Result<Option<Vec<Effect>>, &'static str> {
    let has_geometry = effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
        )
    });
    if !has_geometry {
        return Ok(None);
    }
    for effect in effects {
        if effect.is_keyed() {
            match effect {
                Effect::Scale { .. } => return Err("keyed scale"),
                Effect::Offset { .. } => return Err("keyed offset"),
                _ => {}
            }
        }
    }
    let chain = Effect::resolved_stack(effects, local)
        .into_iter()
        .map(|resolved| resolved.to_effect())
        .collect();
    Ok(Some(chain))
}
