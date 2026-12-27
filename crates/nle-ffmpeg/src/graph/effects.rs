//! Per-clip effect chains: crop/scale/offset/matte/image-matte/eq/lut in the
//! order the user stacked them.
//!
//! The chain runs before the normalize scale, so an effect that measures the
//! frame (crop, scale, matte, the distance an offset moves) resolves against
//! asset's own picture. \`Effect::chain\` in nle-core threads the picture box
//! through the stack; this module only supplies the box and the keyed-crop
//! guards.

use nle_core::project::Asset;
use nle_core::timeline::{Clip, Effect};

use super::CompileError;

/// The per-clip effect filters, joined for the chain — empty when there
/// are none, otherwise `f1,f2,` (the trailing comma is the separator before
/// the normalize `scale`). The chain runs before the normalize `scale`, so
/// any effect that measures the frame — crop, scale, matte, and the distance
/// an offset moves — resolves against the asset's own frame, not the output.
pub(super) fn clip_effects(
    c: &Clip,
    asset: &Asset,
    fallback: (u32, u32),
    tag: &str,
) -> Result<String, CompileError> {
    effect_chain(&c.effects, asset, fallback, tag)
}

/// Does any effect in the chain carry an alpha matte?
pub(super) fn effects_have_matte(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Matte { .. } | Effect::ImageMatte { .. }))
}

/// Does the chain include a geometry effect (`crop`, `scale`, `offset`) whose
/// percentages need the source picture size?
pub(super) fn effects_need_geometry(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::Crop { .. }
                | Effect::Scale { .. }
                | Effect::Offset { .. }
                | Effect::Matte { .. }
                | Effect::ImageMatte { .. }
        )
    })
}

/// The effect filters for a chain, joined and comma-terminated (empty when
/// nothing renders). `Effect::chain` threads the picture box through the
/// effects, so a crop resolves against a prior scale (and vice versa).
pub(super) fn effect_chain(
    effects: &[Effect],
    asset: &Asset,
    fallback: (u32, u32),
    tag: &str,
) -> Result<String, CompileError> {
    // Transition sides render their neighbours' material statically; a keyed
    // effect cannot be blended (the edit paths refuse this first).
    if effects.iter().any(Effect::is_keyed) {
        return Err(CompileError::KeyedEffectTransition);
    }
    if effects.is_empty() {
        return Ok(String::new());
    }
    let canvas = if effects_need_geometry(effects) {
        asset
            .video_size()
            .ok_or(CompileError::MissingGeometry(asset.id))?
    } else {
        fallback
    };
    let chain = Effect::chain_tagged(effects, canvas, tag);
    if chain.is_empty() {
        Ok(chain)
    } else {
        Ok(format!("{chain},"))
    }
}
