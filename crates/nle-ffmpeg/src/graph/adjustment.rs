//! Adjustment layers on the multi-track composite: apply an effect stack to
//! the accumulated lower composite during an adjustment span. Geometry
//! resolves against the output canvas because the input is the composite, not
//! an asset. Static stacks splice one trimmed span; keyed stacks compile
//! frame-aligned passes over the span.

use nle_core::Seconds;
use nle_core::format_seconds;
use nle_core::time::secs_f64;
use nle_core::timeline::{Effect, Segment, Track};

use super::CompileError;
use super::track::{Geometry, push_audio_silence, push_video_gap};

/// Seed the black canvas that adjustment spans grade and return its label.
pub(super) fn seed_adjustment_canvas(
    graph: &mut String,
    (w, h): (u32, u32),
    fps_s: &str,
    total: Seconds,
) -> String {
    graph.push_str(&format!(
        "color=c=black:s={w}x{h}:r={fps_s}:d={dur},format=yuva420p[vbase_adj];\n",
        dur = format_seconds(&total)
    ));
    "[vbase_adj]".into()
}

/// Emit one adjustment layer's transparent video stand-in and silence audio.
#[allow(clippy::too_many_arguments)]
pub(super) fn push_adjustment_layer(
    graph: &mut String,
    v_labels: &mut Vec<String>,
    a_labels: &mut Vec<String>,
    geo: &Geometry<'_>,
    a: &nle_core::timeline::AdjustmentSegment,
    is_video: bool,
    ti: usize,
    idx: usize,
) -> Result<(), CompileError> {
    if !is_video {
        return Err(CompileError::AdjustmentOnAudioTrack);
    }
    let dur = format_seconds(&a.duration);
    push_video_gap(graph, v_labels, geo, true, &dur, ti, idx);
    push_audio_silence(graph, a_labels, &dur, ti, idx);
    Ok(())
}

/// Overlay one video track onto the adjustment-mode composite and apply the
/// track's adjustment spans to the accumulated lower picture.
#[allow(clippy::too_many_arguments)]
pub(super) fn composite_adjustment_track(
    graph: &mut String,
    video_labels: &mut Vec<String>,
    composite: &mut Option<String>,
    track: &Track,
    geo: &Geometry<'_>,
    total: Seconds,
    fps: Seconds,
    audio_only: bool,
    ti: usize,
) -> Result<(), CompileError> {
    let track_label = video_labels
        .pop()
        .expect("finish_layer pushes a video label");
    let current = composite
        .take()
        .expect("adjustment mode seeds the black canvas");
    let out = format!("adj_ov{ti}");
    graph.push_str(&format!(
        "{current}{track_label}overlay=format=auto[{out}];\n"
    ));
    let mut next = format!("[{out}]");
    if !audio_only {
        apply_track_adjustments(graph, &mut next, track, geo, total, fps)?;
    }
    *composite = Some(next);
    Ok(())
}

/// Final video composite: adjustment mode already built the accumulated
/// label; the classic multi-track path overlays every collected layer now.
pub(super) fn composite_video_output(
    graph: &mut String,
    adjustment_mode: bool,
    adjustment_composite: Option<String>,
    video_labels: &[String],
) -> Result<String, CompileError> {
    if adjustment_mode {
        return Ok(adjustment_composite.unwrap_or_else(|| "[vbase_adj]".into()));
    }
    if video_labels.is_empty() {
        return Err(CompileError::NoVideoTrack);
    }
    let mut vcomp = video_labels[0].clone();
    for (k, top) in video_labels[1..].iter().enumerate() {
        let out = format!("ov{k}");
        graph.push_str(&format!("{vcomp}{top}overlay=format=auto[{out}];\n"));
        vcomp = format!("[{out}]");
    }
    Ok(vcomp)
}

/// Apply each adjustment segment on one video track to the accumulated lower
/// composite, in track-segment order.
pub(super) fn apply_track_adjustments(
    graph: &mut String,
    composite: &mut String,
    track: &Track,
    geo: &Geometry<'_>,
    total: Seconds,
    fps: Seconds,
) -> Result<(), CompileError> {
    let mut at = Seconds::from_integer(0);
    for segment in &track.segments {
        let end = at + segment.duration();
        if let Segment::Adjustment(adjustment) = segment {
            apply_adjustment_span(
                graph,
                composite,
                &adjustment.effects,
                at,
                end,
                total,
                (geo.w, geo.h),
                fps,
                geo.fps_s,
                &format!("adj{}", adjustment.id),
            )?;
        }
        at = end;
    }
    Ok(())
}

/// Apply `effects` to `composite` (a full-timeline label at the output frame
/// lattice) during `[start, end)`, replacing `composite` with the new label.
/// `tag` makes graph labels unique; `geometry` is the output canvas.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_adjustment_span(
    graph: &mut String,
    composite: &mut String,
    effects: &[Effect],
    start: Seconds,
    end: Seconds,
    total: Seconds,
    geometry: (u32, u32),
    fps: Seconds,
    fps_s: &str,
    tag: &str,
) -> Result<(), CompileError> {
    if effects.is_empty() || end <= start {
        return Ok(());
    }
    let duration = end - start;
    let keyed = effects.iter().any(Effect::is_keyed);
    if keyed
        && effects
            .iter()
            .any(|effect| effect.is_keyed() && !effect.key_times_representable(duration))
    {
        return Err(CompileError::CropSpan);
    }

    // Split the incoming composite into the non-span before, the span, and
    // the non-span after (skipping empty parts at the timeline edges).
    let zero = Seconds::from_integer(0);
    let mut parts: Vec<(Seconds, Seconds, bool)> = Vec::new();
    if start > zero {
        parts.push((zero, start, false));
    }
    parts.push((start, duration, true));
    if end < total {
        parts.push((end, total - end, false));
    }
    let n = parts.len();
    let input = composite.trim_matches(|c| c == '[' || c == ']').to_string();
    let mut labels = Vec::with_capacity(n);
    if n > 1 {
        let split_out: String = (0..n).map(|i| format!("[{tag}_s{i}]")).collect();
        graph.push_str(&format!("[{input}]split={n}{split_out};\n"));
    }
    for (i, (at, len, in_span)) in parts.iter().enumerate() {
        let part_label = if n > 1 {
            format!("{tag}_s{i}")
        } else {
            input.clone()
        };
        let out_label = format!("{tag}_p{i}");
        let trim = format!(
            "[{part_label}]trim=start={}:duration={},setpts=PTS-STARTPTS",
            format_seconds(at),
            format_seconds(len)
        );
        if !*in_span {
            graph.push_str(&format!("{trim}[{out_label}];\n"));
            labels.push(format!("[{out_label}]"));
            continue;
        }
        if keyed {
            graph.push_str(&format!("{trim}[{out_label}_base];\n"));
            let processed = keyed_span(
                graph,
                &format!("{out_label}_base"),
                effects,
                *len,
                geometry,
                fps,
                fps_s,
                tag,
            )?;
            labels.push(processed);
        } else {
            let chain = Effect::chain_tagged(effects, geometry, &format!("{tag}_p{i}"));
            let extra = if chain.is_empty() {
                String::new()
            } else {
                format!(",{chain}")
            };
            graph.push_str(&format!("{trim}{extra},format=yuva420p[{out_label}];\n"));
            labels.push(format!("[{out_label}]"));
        }
    }
    let joined = format!("{tag}_out");
    if n > 1 {
        graph.push_str(&format!(
            "{}concat=n={n}:v=1:a=0[{joined}];\n",
            labels.concat()
        ));
        *composite = format!("[{joined}]");
    } else {
        *composite = labels.remove(0);
    }
    // `fps` is only needed by the keyed pass; keep the parameter used even
    // if a future static-only path drops it.
    let _ = fps;
    Ok(())
}

/// Frame-aligned passes over a trimmed adjustment span; resolves the full
/// stack at each output frame's segment-local time and applies the exact
/// canvas-space chain.
#[allow(clippy::too_many_arguments)]
fn keyed_span(
    graph: &mut String,
    input: &str,
    effects: &[Effect],
    span: Seconds,
    geometry: (u32, u32),
    fps: Seconds,
    fps_s: &str,
    tag: &str,
) -> Result<String, CompileError> {
    let frames = (secs_f64(&span) * secs_f64(&fps)).round() as i64;
    if frames <= 0 {
        return Err(CompileError::CropSpan);
    }
    let n = frames as usize;
    let base = format!("{tag}_kbase");
    graph.push_str(&format!("[{input}]format=yuva420p[{base}];\n"));
    if n > 1 {
        let split_out: String = (0..n).map(|i| format!("[{tag}_kp{i}]")).collect();
        graph.push_str(&format!("[{base}]split={n}{split_out};\n"));
    }
    let mut pass_labels = Vec::with_capacity(n);
    for k in 0..n {
        let source = if n > 1 {
            format!("[{tag}_kp{k}]")
        } else {
            format!("[{base}]")
        };
        let local = Seconds::from_integer(k as i64) / fps;
        let resolved: Vec<Effect> = Effect::resolved_stack(effects, local)
            .into_iter()
            .map(|effect| effect.to_effect())
            .collect();
        let out = format!("{tag}_kq{k}");
        let chain = Effect::chain_exact_tagged(&resolved, geometry, &out);
        let extra = if chain.is_empty() {
            String::new()
        } else {
            format!("{chain},")
        };
        graph.push_str(&format!(
            "{source}select=eq(n\\,{k}),setpts=PTS-STARTPTS+{k}/({fps_s}*TB),\
             {extra}format=yuva420p[{out}];\n"
        ));
        pass_labels.push(format!("[{out}]"));
    }
    let joined = format!("{tag}_kjoined");
    if n > 1 {
        graph.push_str(&format!(
            "{}concat=n={n}:v=1:a=0[{joined}];\n",
            pass_labels.concat()
        ));
    } else {
        graph.push_str(&format!("{}null[{joined}];\n", pass_labels[0]));
    }
    let out = format!("{tag}_kout");
    // Pin the frame rate after the pass concat: an upper-track overlay would
    // otherwise inherit the tiny timestamp drift of the joined passes and
    // emit one extra frame at the end of the timeline.
    graph.push_str(&format!(
        "[{joined}]setpts=N/({fps_s}*TB),fps={fps_s}[{out}];\n"
    ));
    Ok(format!("[{out}]"))
}
