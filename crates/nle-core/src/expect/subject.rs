//! `subject_in_frame`: map each output frame through the report to
//! `(clip, source)`, then judge the stored box grid against the clip's
//! visible window.

use crate::analysis::{ProductResult, SAMPLE_VERSION};
use crate::project::Fit;
use crate::report::FrameLocation;
use crate::time::format_seconds;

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
    let Some(sequence) = ctx.project.sequence(ctx.sequence) else {
        out.detail = Some(format!("sequence #{} not found", ctx.sequence));
        return out;
    };
    let (stored, offline) = match load_subject_product(ctx, check, &mut out) {
        Ok(prepared) => prepared,
        Err(()) => return out,
    };
    let ProductResult::SubjectBoxes { grid, frames, .. } = &stored.result else {
        unreachable!("load_subject_product checked the result kind");
    };
    let label = check.label;
    let subject_id = check.subject_id;
    let mut checked = 0_i64;
    for frame in ctx.f0..ctx.f1 {
        match check_subject_frame(ctx, sequence, grid, frames, check, frame) {
            Ok(()) => checked += 1,
            Err((true, detail)) => return failed(out, detail),
            Err((false, detail)) => {
                out.detail = Some(detail);
                return out;
            }
        }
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

/// Judge every matching detected box on one sampled frame against the visible
/// window and confidence floor.
#[allow(clippy::too_many_arguments)]
fn check_subject_boxes(
    ctx: &Ctx<'_>,
    clip_asset: u32,
    clip_id: u32,
    static_geometry: Option<&crate::timeline::EffectGeometry>,
    supersample: u32,
    frame: i64,
    source: &crate::time::Seconds,
    boxes: &[crate::analysis::DetectedBox],
    label: &str,
    subject_id: Option<&str>,
    min_milli: u32,
    min_confidence: f64,
    margin: f64,
) -> Result<(), (bool, String)> {
    let mut selected = 0;
    let mut matched = 0;
    let mut highest = 0;
    for detected in boxes.iter().filter(|detected| {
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
        let (bx, by, bw, bh) = project_box(
            ctx,
            clip_asset,
            clip_id,
            rect,
            static_geometry,
            supersample,
            frame,
        )?;
        let limit = 100.0 - margin;
        if bx < margin || by < margin || bx + bw > limit || by + bh > limit {
            return Err((
                true,
                format!(
                    "frame {frame} (source {}): {} box leaves the {margin}% margin — x {:.1}, y {:.1}, w {:.1}, h {:.1} in the visible window",
                    format_seconds(source),
                    detected.subject.label,
                    bx,
                    by,
                    bw,
                    bh
                ),
            ));
        }
        if let Some(geometry) = static_geometry
            && let Some((cx, cy, rx, ry)) = geometry.ellipse_scaled(supersample)
        {
            let (sx, sy, sw, sh) =
                geometry.project_scaled(rect.0, rect.1, rect.2, rect.3, supersample);
            let inset = (1.0 - 2.0 * margin / 100.0).max(0.0);
            let corners = [(sx, sy), (sx + sw, sy), (sx + sw, sy + sh), (sx, sy + sh)];
            let outside = corners.iter().any(|(px, py)| {
                if inset <= 0.0 {
                    (*px - cx).abs() > 1e-9 || (*py - cy).abs() > 1e-9
                } else {
                    let u = (px - cx) / (rx * inset);
                    let v = (py - cy) / (ry * inset);
                    u * u + v * v > 1.0 + 1e-9
                }
            });
            if outside {
                return Err((
                    true,
                    format!(
                        "frame {frame} (source {}): {} box leaves the {margin}% matte ellipse",
                        format_seconds(source),
                        detected.subject.label
                    ),
                ));
            }
        }
    }
    if selected == 0 {
        let suffix = subject_id.map(|id| format!(" #{id}")).unwrap_or_default();
        if matched > 0 {
            return Err((
                true,
                format!(
                    "no {label}{suffix} at or above min_confidence {min_confidence:.2} at frame {frame} (source {}); the highest box is {:.2}",
                    format_seconds(source),
                    f64::from(highest) / 1000.0
                ),
            ));
        }
        return Err((
            true,
            format!(
                "no {label}{suffix} at frame {frame} (source {})",
                format_seconds(source)
            ),
        ));
    }
    Ok(())
}

/// Validate and load the stored subject product and confirm it belongs to
/// the checked asset/source.
fn load_subject_product(
    ctx: &Ctx<'_>,
    check: &SubjectCheck<'_>,
    out: &mut CheckOutcome,
) -> Result<(crate::analysis::AnalysisProduct, bool), ()> {
    let product = check.product;
    let asset = check.asset;
    let label = check.label;
    let margin = check.margin;
    let min_confidence = check.min_confidence;
    // The report says how the render fitted; the project may have been
    // hand-edited since. Stretch and contain keep the window-relative rule;
    // cover intersects the clip's visible picture with the centred viewport
    // before sizing the subject box against it.
    if ctx.report.fit == Fit::Cover && ctx.report.canvas.is_none() {
        out.detail = Some("sequence fit cover needs the report canvas; re-export".to_string());
        return Err(());
    }
    if !margin.is_finite() || !(0.0..=50.0).contains(&margin) {
        out.detail = Some("margin_pct must be between 0 and 50".to_string());
        return Err(());
    }
    if !min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence) {
        out.detail = Some("min_confidence must be between 0 and 1".to_string());
        return Err(());
    }
    let stored = match ctx.analysis.product(product, u64::MAX) {
        Ok(product) => product,
        Err(error) => {
            out.detail = Some(format!("product {product}: {error}"));
            return Err(());
        }
    };
    if !stored.is_compatible(SAMPLE_VERSION) {
        out.detail = Some(format!(
            "product schema v{} / sample v{} is incompatible with this build (product v{}, sample v{SAMPLE_VERSION})",
            stored.version,
            stored.sample.version,
            crate::analysis::PRODUCT_VERSION,
        ));
        return Err(());
    }
    let ProductResult::SubjectBoxes {
        labels,
        floor_milli,
        ..
    } = &stored.result
    else {
        out.detail = Some(format!(
            "product {product} is not subject boxes (kind {})",
            result_kind(&stored.result)
        ));
        return Err(());
    };
    if !labels.iter().any(|declared| declared == label) {
        out.detail = Some(format!(
            "product {product} detected [{}], not {label:?}",
            labels.join(", ")
        ));
        return Err(());
    }
    let min_milli = (min_confidence * 1000.0).round() as u32;
    if min_milli < *floor_milli {
        out.detail = Some(format!(
            "the product retained confidence {floor_milli} but the check asks for {min_milli}; re-run with a lower floor"
        ));
        return Err(());
    }
    let offline = match ctx.analysis.product_freshness(&stored) {
        crate::analysis::Freshness::Stale => {
            out.detail = Some(
                "source changed since the product was made; re-run `nile analysis detect`"
                    .to_string(),
            );
            return Err(());
        }
        crate::analysis::Freshness::Offline => true,
        crate::analysis::Freshness::Fresh => false,
    };
    let Some(media) = ctx.project.asset(asset) else {
        out.detail = Some(format!("asset #{asset} not found"));
        return Err(());
    };
    // The product names the source it sampled; a product for another file
    // must not be used just because a box happens to fit.
    let expected = ctx.analysis.absolute_source(&media.path);
    let recorded = &stored.sample.source;
    let source_matches = expected
        .as_deref()
        .is_some_and(|path| path == recorded.source_arg || path == recorded.source);
    if !source_matches {
        out.detail = Some(format!(
            "product {product} sampled {}, not this asset's source",
            recorded.source_arg
        ));
        return Err(());
    }
    Ok((stored, offline))
}

/// Resolve the clip's time-varying effect geometry at one frame. Errors carry
/// `(is_fail, detail)`: `true` is a failed check, `false` unverifiable.
fn frame_geometry(
    ctx: &Ctx<'_>,
    clip: &crate::timeline::Clip,
    at: crate::time::Seconds,
    supersample: u32,
    frame: i64,
) -> Result<Option<crate::timeline::EffectGeometry>, (bool, String)> {
    // Crop/scale/offset compose through the export's own geometry tracker in
    // list order, so any resolved effect kind is judged against the picture
    // actually left on the canvas.
    let Some(chain) = geometry_chain_at(&clip.effects, at) else {
        return Ok(None);
    };
    let Some(canvas) = ctx
        .project
        .asset(clip.asset)
        .and_then(|asset| asset.video_size())
    else {
        return Err((
            false,
            format!(
                "frame {frame}: clip #{} has geometry effects but asset #{} has no frame size",
                clip.id, clip.asset
            ),
        ));
    };
    let geometry = crate::timeline::EffectGeometry::scaled(&chain, canvas, supersample);
    if geometry.is_empty() {
        return Err((
            true,
            format!(
                "frame {frame}: clip #{} leaves no picture on the canvas",
                clip.id
            ),
        ));
    }
    if geometry.has_unmodeled_mask() {
        return Err((
            false,
            format!(
                "frame {frame}: clip #{} has an unmodeled matte (image matte or multiple ellipses) whose alpha coverage is unverifiable",
                clip.id
            ),
        ));
    }
    Ok(Some(geometry))
}

/// Project one detected box into percentages of the visible output window.
fn project_box(
    ctx: &Ctx<'_>,
    clip_asset: u32,
    clip_id: u32,
    rect: (f64, f64, f64, f64),
    geometry: Option<&crate::timeline::EffectGeometry>,
    supersample: u32,
    frame: i64,
) -> Result<(f64, f64, f64, f64), (bool, String)> {
    if ctx.report.fit != Fit::Cover {
        return Ok(match geometry {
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
        });
    }
    let Some(canvas) = ctx.report.canvas.as_ref() else {
        unreachable!("cover canvas checked before the loop");
    };
    let Some((sw, sh)) = ctx
        .project
        .asset(clip_asset)
        .and_then(|asset| asset.video_size())
    else {
        return Err((
            false,
            format!(
                "frame {frame}: fit cover needs asset #{clip_asset} frame size for clip #{clip_id}"
            ),
        ));
    };
    let (sw, sh) = (f64::from(sw), f64::from(sh));
    let (cw, ch) = (f64::from(canvas.width), f64::from(canvas.height));
    let scale = (cw / sw).max(ch / sh);
    let (vw, vh) = (cw / scale, ch / scale);
    let viewport = ((sw - vw) / 2.0, (sh - vh) / 2.0, vw, vh);
    let (projected, content) = match geometry {
        Some(geometry) => {
            let pixels = geometry.project_scaled(rect.0, rect.1, rect.2, rect.3, supersample);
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
        return Err((
            true,
            format!("frame {frame}: clip #{clip_id} leaves no picture on the cover canvas"),
        ));
    }
    let (rw, rh) = (rr - rx, rb - ry);
    Ok((
        (projected.0 - rx) * 100.0 / rw,
        (projected.1 - ry) * 100.0 / rh,
        projected.2 * 100.0 / rw,
        projected.3 * 100.0 / rh,
    ))
}

/// Check one output frame: locate its clip/source, index the box grid, and
/// judge every matching box against the visible window.
#[allow(clippy::too_many_arguments)]
fn check_subject_frame(
    ctx: &Ctx<'_>,
    sequence: &crate::project::Sequence,
    grid: &crate::analysis::SampleGrid,
    frames: &[crate::analysis::FrameBoxes],
    check: &SubjectCheck<'_>,
    frame: i64,
) -> Result<(), (bool, String)> {
    let asset = check.asset;
    let label = check.label;
    let subject_id = check.subject_id;
    let margin = check.margin;
    let min_confidence = check.min_confidence;
    let min_milli = (min_confidence * 1000.0).round() as u32;
    let Some(location) = ctx.report.locate(frame) else {
        return Err((false, format!("no frame map entry covers frame {frame}")));
    };
    let (clip_id, visible_asset, source) = match location {
        FrameLocation::Clip {
            clip,
            asset,
            source,
            ..
        } => (clip, asset, source),
        FrameLocation::Blend { .. } => {
            return Err((
                false,
                format!("frame {frame} is a blend; subject-in-frame has no single source picture"),
            ));
        }
        FrameLocation::Text { id, .. } => {
            return Err((true, format!("frame {frame} is text #{id}, not a clip")));
        }
        FrameLocation::Black { .. } => {
            return Err((true, format!("frame {frame} is black")));
        }
    };
    if visible_asset != asset {
        return Err((
            true,
            format!("frame {frame} shows asset #{visible_asset}, not #{asset}"),
        ));
    }
    let Some((clip, _)) = clip_start(sequence, clip_id) else {
        return Err((
            false,
            format!("clip #{clip_id} is not in sequence #{}", ctx.sequence),
        ));
    };
    let at = clip.timeline_offset_of(source);
    let supersample = geometry_scale(&clip.effects);
    let static_geometry = frame_geometry(ctx, clip, at, supersample, frame)?;
    let Some(index) = grid.index_at(source) else {
        return Err((
            false,
            format!(
                "frame {frame} is source {} s, before the product grid",
                format_seconds(&source)
            ),
        ));
    };
    let Some(sample) = frames.get(usize::try_from(index).unwrap_or(usize::MAX)) else {
        return Err((
            false,
            format!(
                "frame {frame} is source {} s, outside the product grid's {} frames",
                format_seconds(&source),
                frames.len()
            ),
        ));
    };
    check_subject_boxes(
        ctx,
        clip.asset,
        clip_id,
        static_geometry.as_ref(),
        supersample,
        frame,
        &source,
        &sample.boxes,
        label,
        subject_id,
        min_milli,
        min_confidence,
        margin,
    )?;
    Ok(())
}

fn result_kind(result: &ProductResult) -> &'static str {
    match result {
        ProductResult::MeanLuma { .. } => "mean_luma",
        ProductResult::SubjectBoxes { .. } => "subject_boxes",
        ProductResult::AudioLevels { .. } => "audio_levels",
        ProductResult::External { .. } => "external",
    }
}
