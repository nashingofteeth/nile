//! `subject_in_frame`: map each output frame through the report to
//! `(clip, source)`, then judge the stored box grid against the clip's
//! visible window.

use crate::analysis::{ProductResult, SAMPLE_VERSION};
use crate::project::Fit;
use crate::report::FrameLocation;
use crate::time::format_seconds;
use crate::timeline::{
    CropWindow, Effect, clamp_crop_window, crop_passes_at, window_size_pixels, window_start_pixels,
};

use super::run::clip_start;
use super::{CheckOutcome, Ctx, failed, passed};

pub(super) struct SubjectCheck<'a> {
    pub(super) product: &'a str,
    pub(super) asset: u32,
    pub(super) label: &'a str,
    pub(super) subject_id: Option<&'a str>,
    pub(super) margin: f64,
    pub(super) min_confidence: f64,
}

pub(super) fn check_subject_in_frame(
    ctx: &Ctx<'_>,
    mut out: CheckOutcome,
    check: &SubjectCheck<'_>,
) -> CheckOutcome {
    let product = check.product;
    let asset = check.asset;
    let label = check.label;
    let subject_id = check.subject_id;
    let margin = check.margin;
    let min_confidence = check.min_confidence;
    let Some(sequence) = ctx.project.sequence(ctx.sequence) else {
        out.detail = Some(format!("sequence #{} not found", ctx.sequence));
        return out;
    };
    // The report says how the render fitted; the project may have been
    // hand-edited since. Exhaustive on purpose: a future fit must decide
    // whether the source map still describes the delivered picture instead of
    // falling through.
    match ctx.report.fit {
        // These show the whole source, so the source map is still the picture.
        Fit::Stretch | Fit::Contain => {}
        // `cover` centre-crops the rendered layer after this check has mapped
        // the source, so a box outside the crop still looks visible here. The
        // fit is not part of the source tracker (`Effect::geometry` is effects
        // only), so answer "unverifiable" rather than a verdict the render can
        // contradict.
        Fit::Cover => {
            out.detail =
                Some("sequence fit cover is not modeled in the CV source mapping".to_string());
            return out;
        }
    }
    if !margin.is_finite() || !(0.0..=50.0).contains(&margin) {
        out.detail = Some("margin_pct must be between 0 and 50".to_string());
        return out;
    }
    if !min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence) {
        out.detail = Some("min_confidence must be between 0 and 1".to_string());
        return out;
    }
    let stored = match ctx.analysis.products.load(product) {
        Ok(product) => product,
        Err(error) => {
            out.detail = Some(format!("product {product}: {error}"));
            return out;
        }
    };
    if !stored.is_compatible(SAMPLE_VERSION) {
        out.detail = Some(format!(
            "product schema v{} / sample v{} is incompatible with this build (product v{}, sample v{SAMPLE_VERSION})",
            stored.version,
            stored.sample.version,
            crate::analysis::PRODUCT_VERSION,
        ));
        return out;
    }
    let ProductResult::SubjectBoxes {
        grid,
        labels,
        floor_milli,
        frames,
    } = &stored.result
    else {
        out.detail = Some(format!(
            "product {product} is not subject boxes (kind {})",
            result_kind(&stored.result)
        ));
        return out;
    };
    if !labels.iter().any(|declared| declared == label) {
        out.detail = Some(format!(
            "product {product} detected [{}], not {label:?}",
            labels.join(", ")
        ));
        return out;
    }
    let min_milli = (min_confidence * 1000.0).round() as u32;
    if min_milli < *floor_milli {
        out.detail = Some(format!(
            "the product retained confidence {floor_milli} but the check asks for {min_milli}; re-run with a lower floor"
        ));
        return out;
    }
    let offline = match stored.freshness() {
        crate::analysis::Freshness::Stale => {
            out.detail = Some(
                "source changed since the product was made; re-run `nile analysis detect`"
                    .to_string(),
            );
            return out;
        }
        crate::analysis::Freshness::Offline => true,
        crate::analysis::Freshness::Fresh => false,
    };
    let Some(media) = ctx.project.asset(asset) else {
        out.detail = Some(format!("asset #{asset} not found"));
        return out;
    };
    // The product names the source it sampled; a product for another file
    // must not be used just because a box happens to fit.
    let expected = std::path::absolute(&media.path)
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok());
    let recorded = &stored.sample.source;
    let source_matches = expected
        .as_deref()
        .is_some_and(|path| path == recorded.source_arg || path == recorded.source);
    if !source_matches {
        out.detail = Some(format!(
            "product {product} sampled {}, not this asset's source",
            recorded.source_arg
        ));
        return out;
    }

    let mut checked = 0_i64;
    for frame in ctx.f0..ctx.f1 {
        let Some(location) = ctx.report.locate(frame) else {
            out.detail = Some(format!("no frame map entry covers frame {frame}"));
            return out;
        };
        let (clip_id, visible_asset, source) = match location {
            FrameLocation::Clip {
                clip,
                asset,
                source,
                ..
            } => (clip, asset, source),
            FrameLocation::Blend { .. } => {
                out.detail = Some(format!(
                    "frame {frame} is a blend; subject-in-frame has no single source picture"
                ));
                return out;
            }
            FrameLocation::Black { .. } => {
                return failed(out, format!("frame {frame} is black"));
            }
        };
        if visible_asset != asset {
            return failed(
                out,
                format!("frame {frame} shows asset #{visible_asset}, not #{asset}"),
            );
        }
        let Some((clip, _)) = clip_start(sequence, clip_id) else {
            out.detail = Some(format!(
                "clip #{clip_id} is not in sequence #{}",
                ctx.sequence
            ));
            return out;
        };
        let has_geometry = clip.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
            )
        });
        let keyed_crop = clip.effects.iter().find(|effect| effect.is_keyed_crop());
        // A keyed crop is the only effect its pass graph can carry, so mixing
        // it with another effect has no single code path to judge.
        if keyed_crop.is_some() && clip.effects.len() > 1 {
            out.detail = Some(format!(
                "frame {frame}: keyed crop shares clip #{clip_id} with another effect"
            ));
            return out;
        }
        // Static crop/scale/offset compose through the export's own geometry
        // tracker, so the box is judged against the picture actually left on
        // the canvas. A keyed crop and an effect-free clip keep the percentage
        // window below.
        let static_geometry = if keyed_crop.is_some() || !has_geometry {
            None
        } else {
            let Some(canvas) = ctx
                .project
                .asset(clip.asset)
                .and_then(|asset| asset.video_size())
            else {
                out.detail = Some(format!(
                    "frame {frame}: clip #{clip_id} has geometry effects but asset #{} has no frame size",
                    clip.asset
                ));
                return out;
            };
            let geometry = Effect::geometry(&clip.effects, canvas);
            if geometry.is_empty() {
                return failed(
                    out,
                    format!("frame {frame}: clip #{clip_id} leaves no picture on the canvas"),
                );
            }
            Some(geometry)
        };
        let at = clip.timeline_offset_of(source);
        // A keyed crop's window is the picture; keep the pass so the check can
        // use the even-pixel size the renderer actually crops.
        let (window, keyed_pass) = match keyed_crop {
            None => (
                CropWindow {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                },
                None,
            ),
            Some(crop) => {
                let passes = crop_passes_at(crop, clip.duration(), ctx.report.fps);
                match passes.iter().rev().find(|pass| pass.render_start <= at) {
                    Some(pass) => {
                        let window = clamp_crop_window(pass.window_at(at));
                        if window.w <= 0.0 || window.h <= 0.0 {
                            out.detail = Some(format!(
                                "frame {frame}: the crop window is empty at the clip's {} s",
                                format_seconds(&at)
                            ));
                            return out;
                        }
                        (window, Some((pass.x0, pass.y0, pass.w, pass.h)))
                    }
                    None => {
                        out.detail = Some(format!(
                            "frame {frame}: the crop window is empty at the clip's {} s",
                            format_seconds(&at)
                        ));
                        return out;
                    }
                }
            }
        };
        // The renderer crops `px:py:pw:ph` (an even source-pixel window), not
        // the authored float; judge the box against the picture it actually
        // keeps. The pass fixes the even size, the sampled frame fixes the
        // chroma-aligned start. Half a source pixel of frame-lattice slack is
        // reserved, so a box within it of the margin fails rather than a box
        // the render clearly keeps.
        let (window_x, window_y, window_w, window_h, tol_x, tol_y) = match keyed_pass {
            Some((x0, y0, w, h)) => {
                let Some((sw, sh)) = media.video_size() else {
                    out.detail = Some(format!(
                        "frame {frame}: clip #{clip_id} has a keyed crop but asset #{} has no frame size",
                        clip.asset
                    ));
                    return out;
                };
                let (px, py) = window_start_pixels((sw, sh), window.x, window.y);
                let (pw, ph) = window_size_pixels((sw, sh), x0, y0, w, h);
                (
                    px as f64 * 100.0 / f64::from(sw),
                    py as f64 * 100.0 / f64::from(sh),
                    pw as f64 * 100.0 / f64::from(sw),
                    ph as f64 * 100.0 / f64::from(sh),
                    50.0 / pw as f64,
                    50.0 / ph as f64,
                )
            }
            None => (window.x, window.y, window.w, window.h, 0.0, 0.0),
        };
        let Some(index) = grid.index_at(source) else {
            out.detail = Some(format!(
                "frame {frame} is source {} s, before the product grid",
                format_seconds(&source)
            ));
            return out;
        };
        let Some(sample) = frames.get(usize::try_from(index).unwrap_or(usize::MAX)) else {
            out.detail = Some(format!(
                "frame {frame} is source {} s, outside the product grid's {} frames",
                format_seconds(&source),
                frames.len()
            ));
            return out;
        };
        let mut selected = 0;
        let mut matched = 0;
        let mut highest = 0;
        for detected in sample.boxes.iter().filter(|detected| {
            detected.subject.label == label
                && subject_id.is_none_or(|id| detected.subject.id.as_deref() == Some(id))
        }) {
            matched += 1;
            highest = highest.max(detected.confidence_milli);
            if detected.confidence_milli < min_milli {
                continue;
            }
            selected += 1;
            let (bx, by, bw, bh) = match static_geometry {
                Some(geometry) => {
                    let (x, y, w, h) = geometry.project(
                        f64::from(detected.rect.x) / 1_000_000.0,
                        f64::from(detected.rect.y) / 1_000_000.0,
                        f64::from(detected.rect.w) / 1_000_000.0,
                        f64::from(detected.rect.h) / 1_000_000.0,
                    );
                    let (vx, vy, vw, vh) = geometry.visible();
                    let (vw, vh) = (vw as f64, vh as f64);
                    (
                        (x - vx as f64) * 100.0 / vw,
                        (y - vy as f64) * 100.0 / vh,
                        w * 100.0 / vw,
                        h * 100.0 / vh,
                    )
                }
                None => (
                    (f64::from(detected.rect.x) / 10_000.0 - window_x) * 100.0 / window_w,
                    (f64::from(detected.rect.y) / 10_000.0 - window_y) * 100.0 / window_h,
                    f64::from(detected.rect.w) / 10_000.0 * 100.0 / window_w,
                    f64::from(detected.rect.h) / 10_000.0 * 100.0 / window_h,
                ),
            };
            let limit = 100.0 - margin;
            if bx - tol_x < margin
                || by - tol_y < margin
                || bx + bw + tol_x > limit
                || by + bh + tol_y > limit
            {
                return failed(
                    out,
                    format!(
                        "frame {frame} (source {}): {} box leaves the {margin}% margin — x {:.1}, y {:.1}, w {:.1}, h {:.1} in the visible window",
                        format_seconds(&source),
                        detected.subject.label,
                        bx,
                        by,
                        bw,
                        bh
                    ),
                );
            }
        }
        if selected == 0 {
            let suffix = subject_id.map(|id| format!(" #{id}")).unwrap_or_default();
            if matched > 0 {
                return failed(
                    out,
                    format!(
                        "no {label}{suffix} at or above min_confidence {min_confidence:.2} at frame {frame} (source {}); the highest box is {:.2}",
                        format_seconds(&source),
                        f64::from(highest) / 1000.0
                    ),
                );
            }
            return failed(
                out,
                format!(
                    "no {label}{suffix} at frame {frame} (source {})",
                    format_seconds(&source)
                ),
            );
        }
        checked += 1;
    }
    out.detail = Some(format!(
        "{checked}/{checked} frame(s) kept {label}{}{}",
        subject_id.map(|id| format!(" #{id}")).unwrap_or_default(),
        if offline {
            "; source is offline, product checked as recorded"
        } else {
            ""
        }
    ));
    passed(out)
}

fn result_kind(result: &ProductResult) -> &'static str {
    match result {
        ProductResult::MeanLuma { .. } => "mean_luma",
        ProductResult::SubjectBoxes { .. } => "subject_boxes",
        ProductResult::AudioLevels { .. } => "audio_levels",
        ProductResult::External { .. } => "external",
    }
}
