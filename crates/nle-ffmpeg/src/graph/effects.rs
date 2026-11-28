//! Per-clip effect chains: crop/scale/offset/eq/lut in the order the user
//! stacked them.
//!
//! The chain runs before the normalize scale, so an effect that measures the
//! frame (crop, scale, the distance an offset moves) resolves against the
//! asset's own picture. \`Effect::chain\` in nle-core threads the picture box
//! through the stack; this module only supplies the box and the keyed-crop
//! guards.

use nle_core::project::Asset;
use nle_core::timeline::{Clip, Effect};

use super::CompileError;
use super::keyed::keyed_crop;

/// The per-clip effect filters, joined for the chain — empty when there
/// are none, otherwise `f1,f2,` (the trailing comma is the separator before
/// the normalize `scale`). The chain runs before the normalize `scale`, so
/// any effect that measures the frame — crop, scale, and the distance an
/// offset moves — resolves against the asset's own frame, not the output.
pub(super) fn clip_effects(
    c: &Clip,
    asset: &Asset,
    fallback: (u32, u32),
) -> Result<String, CompileError> {
    if keyed_crop(c).is_some() {
        return Err(CompileError::KeyedCropEffects);
    }
    effect_chain(&c.effects, asset, fallback)
}

/// The effect filters for a chain, joined and comma-terminated (empty when
/// nothing renders). `Effect::chain` threads the picture box through the
/// effects, so a crop resolves against a prior scale (and vice versa).
pub(super) fn effect_chain(
    effects: &[Effect],
    asset: &Asset,
    fallback: (u32, u32),
) -> Result<String, CompileError> {
    if effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    }) {
        return Err(CompileError::KeyedCropTransition);
    }
    if effects.is_empty() {
        return Ok(String::new());
    }
    let needs_geometry = effects.iter().any(|e| {
        matches!(
            e,
            Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
        )
    });
    let canvas = if needs_geometry {
        asset
            .video_size()
            .ok_or(CompileError::MissingGeometry(asset.id))?
    } else {
        fallback
    };
    let chain = Effect::chain(effects, canvas);
    if chain.is_empty() {
        Ok(chain)
    } else {
        Ok(format!("{chain},"))
    }
}
