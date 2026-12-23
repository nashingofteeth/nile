//! `subject_in_frame`: map each output frame through the report to
//! `(clip, source)`, then judge the stored box grid against the clip's
//! visible window.

use crate::analysis::{ProductResult, SAMPLE_VERSION};
use crate::project::Fit;
use crate::report::FrameLocation;
use crate::time::format_seconds;
use crate::timeline::Effect;

use super::geometry::{geometry_chain_at, geometry_scale};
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
    // hand-edited since. Stretch and contain keep the window-relative rule;
    // cover intersects the clip's visible picture with the centred viewport
    // before sizing the subject box against it.
    if ctx.report.fit == Fit::Cover && ctx.report.canvas.is_none() {
        out.detail = Some("sequence fit cover needs the report canvas; re-export".to_string());
        return out;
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
        let at = clip.timeline_offset_of(source);
        let supersample = geometry_scale(&clip.effects);
        // Resolve the time-varying stack at this frame. Crop/scale/offset
        // compose through the export's own geometry tracker in list order, so
        // any resolved effect kind is judged against the picture actually left
        // on the canvas.
        let static_geometry = match geometry_chain_at(&clip.effects, at) {
            None => None,
            Some(chain) => {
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
                let geometry = Effect::geometry_scaled(&chain, canvas, supersample);
                if geometry.is_empty() {
                    return failed(
                        out,
                        format!("frame {frame}: clip #{clip_id} leaves no picture on the canvas"),
                    );
                }
                Some(geometry)
            }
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
            let rect = (
                f64::from(detected.rect.x) / 1_000_000.0,
                f64::from(detected.rect.y) / 1_000_000.0,
                f64::from(detected.rect.w) / 1_000_000.0,
                f64::from(detected.rect.h) / 1_000_000.0,
            );
            let (bx, by, bw, bh) = if ctx.report.fit == Fit::Cover {
                let Some(canvas) = ctx.report.canvas.as_ref() else {
                    unreachable!("cover canvas checked before the loop");
                };
                let Some((sw, sh)) = ctx
                    .project
                    .asset(clip.asset)
                    .and_then(|asset| asset.video_size())
                else {
                    out.detail = Some(format!(
                        "frame {frame}: fit cover needs asset #{} frame size for clip #{clip_id}",
                        clip.asset
                    ));
                    return out;
                };
                let (sw, sh) = (f64::from(sw), f64::from(sh));
                let (cw, ch) = (f64::from(canvas.width), f64::from(canvas.height));
                let scale = (cw / sw).max(ch / sh);
                let (vw, vh) = (cw / scale, ch / scale);
                let viewport = ((sw - vw) / 2.0, (sh - vh) / 2.0, vw, vh);
                let (projected, content) = match static_geometry {
                    Some(geometry) => {
                        let pixels =
                            geometry.project_scaled(rect.0, rect.1, rect.2, rect.3, supersample);
                        let content = geometry.visible_scaled(supersample);
                        (pixels, content)
                    }
                    None => (
                        (rect.0 * sw, rect.1 * sh, rect.2 * sw, rect.3 * sh),
                        (0.0, 0.0, sw, sh),
                    ),
                };
                let rx = content.0.max(viewport.0);
                let ry = content.1.max(viewport.1);
                let rr = (content.0 + content.2).min(viewport.0 + viewport.2);
                let rb = (content.1 + content.3).min(viewport.1 + viewport.3);
                if rr <= rx || rb <= ry {
                    return failed(
                        out,
                        format!(
                            "frame {frame}: clip #{clip_id} leaves no picture on the cover canvas"
                        ),
                    );
                }
                let (rw, rh) = (rr - rx, rb - ry);
                (
                    (projected.0 - rx) * 100.0 / rw,
                    (projected.1 - ry) * 100.0 / rh,
                    projected.2 * 100.0 / rw,
                    projected.3 * 100.0 / rh,
                )
            } else {
                match static_geometry {
                    Some(geometry) => {
                        let (x, y, w, h) =
                            geometry.project_scaled(rect.0, rect.1, rect.2, rect.3, supersample);
                        let (vx, vy, vw, vh) = geometry.visible_scaled(supersample);
                        (
                            (x - vx) * 100.0 / vw,
                            (y - vy) * 100.0 / vh,
                            w * 100.0 / vw,
                            h * 100.0 / vh,
                        )
                    }
                    None => (
                        rect.0 * 100.0,
                        rect.1 * 100.0,
                        rect.2 * 100.0,
                        rect.3 * 100.0,
                    ),
                }
            };
            let limit = 100.0 - margin;
            if bx < margin || by < margin || bx + bw > limit || by + bh > limit {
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
