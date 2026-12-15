//! Keyed-crop formatting: one or more crop passes, each window scaled/padded
//! directly onto the output with the sequence fit.
//!
//! The pass plan is nle-core's `crop_passes`, and `subject-in-frame` samples
//! the same one, so a head ramp or size step cannot drift between render and
//! verification. x/y ramps keep fractional pixels and round before crop
//! truncates; the pass's own size caps its travel so a shrinking next key
//! cannot slide the window off the source frame.

use nle_core::Seconds;
use nle_core::format_seconds;
use nle_core::project::Fit;
use nle_core::timeline::{Clip, Ease, Effect, checked_crop_passes_at, window_size_pixels};

use super::CompileError;
use super::filter::{fit_chain_flags, video_setpts};

pub(super) fn keyed_crop(clip: &Clip) -> Option<&Effect> {
    clip.effects.iter().find(|effect| {
        matches!(
            effect,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    })
}

/// A pass's x/y expression on the integer frame lattice.
///
/// The authored line is identical for both halves of a cut: `span` is the
/// authored pass duration and `offset` is the authored frame at the pass's
/// local zero (zero unless a cut lands inside the pass). Evaluating by frame
/// `n` instead of floating `t` keeps every cut on the same lattice as the
/// un-cut render, including x/y that land exactly on a half pixel.
///
/// A pass keeps the starting key's `w`/`h` while x/y move toward a differently
/// sized next key, so the raw interpolation can run past `100 - w`/`100 - h`;
/// the crop filter would clamp its own source rect, but the model must agree
/// with what was rendered. Clamp here so the frame is pinned exactly like the
/// window the model writes back and `subject-in-frame` samples (both run
/// `clamp_crop_window`; a raw `crop_passes` window is *not* the rendered one).
#[allow(clippy::too_many_arguments)]
pub(super) fn move_expr(
    a: f64,
    b: f64,
    span: Seconds,
    offset: Seconds,
    fps: Seconds,
    cap: f64,
    frame: &str,
    ease: Ease,
) -> String {
    let expression = if a == b {
        a.to_string()
    } else if let Some((per_frame, constant, denominator)) = frame_ratio(span, offset, fps) {
        eased_move(
            a,
            b,
            per_frame,
            constant,
            denominator,
            frame,
            span,
            offset,
            ease,
        )
    } else {
        // An in-memory effect with an extreme rational time: keep the exact
        // time-domain spelling as a last resort.
        time_move(a, b, span, offset, ease)
    };
    // Round to nearest before the crop filter truncates, for both the raw
    // ramp and the clamped cap.
    let raw = format!("round({expression})");
    if b <= cap {
        raw
    } else {
        // The comma is a filter separator inside a filter-graph value, so it
        // needs its own backslash; the graph quote is not enough.
        format!("min({raw}\\,round({cap}))")
    }
}

/// The convex frame-lattice expression: `t = (n*P + C) / D`.
///
/// Linear keeps the historical spelling byte-identical. Smoothstep expands
/// `t*t*(3-2t)` into the same integer coefficients, so a cut pass evaluates
/// the authored line at the same frame; it falls back to the time-domain form
/// if cubing the denominator would overflow the exact rational helper.
#[allow(clippy::too_many_arguments)]
fn eased_move(
    a: f64,
    b: f64,
    per_frame: i128,
    constant: i128,
    denominator: i128,
    frame: &str,
    span: Seconds,
    offset: Seconds,
    ease: Ease,
) -> String {
    match ease {
        Ease::Linear => linear_move(a, b, per_frame, constant, denominator, frame),
        Ease::Smoothstep => smoothstep_move(a, b, per_frame, constant, denominator, frame)
            .unwrap_or_else(|| time_move(a, b, span, offset, ease)),
    }
}

/// The historical linear expression. Keep this formatting byte-identical: the
/// simple export and its pinned graph tests depend on it.
fn linear_move(
    a: f64,
    b: f64,
    per_frame: i128,
    constant: i128,
    denominator: i128,
    frame: &str,
) -> String {
    // Convex form: `((D - (n*P + C))*a + (n*P + C)*b) / D`.
    // Multiplying before dividing keeps exact half-pixel authors on the
    // correct side of `round`, unlike `a + (b - a)*t/span`.
    if per_frame == 1 && constant == 0 {
        format!("(({denominator}-{frame})*{a}+{frame}*{b})/{denominator}")
    } else if per_frame == 1 {
        format!(
            "(({denominator}-({frame}+{constant}))*{a}\
             +({frame}+{constant})*{b})/{denominator}"
        )
    } else if constant == 0 {
        format!(
            "(({denominator}-{frame}*{per_frame})*{a}\
             +{frame}*{per_frame}*{b})/{denominator}"
        )
    } else {
        format!(
            "(({denominator}-({frame}*{per_frame}+{constant}))*{a}\
             +({frame}*{per_frame}+{constant})*{b})/{denominator}"
        )
    }
}

/// The smoothstep expression in the same convex frame-lattice form:
/// `t*(t)*(3 - 2*t)` over `t = num/denominator` is
/// `num*num*(3*denominator - 2*num) / denominator^3`.
fn smoothstep_move(
    a: f64,
    b: f64,
    per_frame: i128,
    constant: i128,
    denominator: i128,
    frame: &str,
) -> Option<String> {
    let denominator3 = denominator.checked_pow(3)?;
    let three_d = denominator.checked_mul(3)?;
    let num = if per_frame == 1 && constant == 0 {
        frame.to_string()
    } else if per_frame == 1 {
        format!("({frame}+{constant})")
    } else if constant == 0 {
        format!("{frame}*{per_frame}")
    } else {
        format!("({frame}*{per_frame}+{constant})")
    };
    let eased = format!("{num}*{num}*({three_d}-2*{num})");
    Some(format!(
        "(({denominator3}-{eased})*{a}+{eased}*{b})/{denominator3}"
    ))
}

/// The exact time-domain spelling, used when the lattice coefficients would
/// overflow. Smoothstep expands the same `t*t*(3-2t)` here too.
fn time_move(a: f64, b: f64, span: Seconds, offset: Seconds, ease: Ease) -> String {
    let span = format_seconds(&span);
    // `t` counts from the pass's render start; the authored line starts
    // `offset` seconds before it when a cut straddles the pass. Without this
    // term the fallback restarts the ramp at a cut.
    let offset = format_seconds(&offset);
    let t = if offset == "0" {
        "t".to_string()
    } else {
        format!("(t+{offset})")
    };
    match ease {
        Ease::Linear => format!("{a}+({b}-{a})*{t}/{span}"),
        Ease::Smoothstep => {
            format!("{a}+({b}-{a})*({t}/{span})*({t}/{span})*(3-2*({t}/{span}))")
        }
    }
}

/// Reduce `(n + offset) / span` at `fps` to integer coefficients:
/// `(per_frame*n + constant) / denominator`. `None` if the products overflow
/// the exact rational helper (an extreme in-memory effect only).
fn frame_ratio(span: Seconds, offset: Seconds, fps: Seconds) -> Option<(i128, i128, i128)> {
    let tn = i128::from(*span.numer()).checked_mul(i128::from(*fps.numer()))?;
    let td = i128::from(*span.denom()).checked_mul(i128::from(*fps.denom()))?;
    let on = i128::from(*offset.numer()).checked_mul(i128::from(*fps.numer()))?;
    let od = i128::from(*offset.denom()).checked_mul(i128::from(*fps.denom()))?;
    let mut denominator = od.checked_mul(tn)?;
    let mut per_frame = od.checked_mul(td)?;
    let mut constant = on.checked_mul(td)?;
    let gcd = gcd(gcd(denominator.abs(), per_frame.abs()), constant.abs());
    if gcd > 1 {
        denominator /= gcd;
        per_frame /= gcd;
        constant /= gcd;
    }
    Some((per_frame, constant, denominator))
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        let rest = a % b;
        a = b;
        b = rest;
    }
    a
}

#[allow(clippy::too_many_arguments)]
pub(super) fn keyed_crop_video(
    input: usize,
    src_start: &str,
    src_dur: &str,
    duration: Seconds,
    speed: &Seconds,
    effect: &Effect,
    canvas: (u32, u32),
    out: (u32, u32),
    fit: Fit,
    // The layer is not the bottom video layer, so a `contain` pad must be
    // transparent instead of black.
    transparent: bool,
    // The pass has to be alpha-capable; the base video layer also keeps
    // alpha in the multi-track overlay chain.
    alpha: bool,
    // Preview quality renders at 1x the source; a deliverable supersamples 2x
    // so a slow push-in has sub-source-pixel crop resolution.
    preview: bool,
    fps_s: &str,
    fps: Seconds,
    label: &str,
) -> Result<String, CompileError> {
    // The pass plan is nle-core's: the CV checks sample the same ranges and
    // windows, so a head ramp or size step cannot drift between render and
    // verification.
    let passes = checked_crop_passes_at(effect, duration, fps).ok_or(CompileError::CropSpan)?;
    if passes.is_empty() {
        return Err(CompileError::KeyedCropEffects);
    }
    let base = format!("{label}_b");
    // Render the source at 2x canvas and crop there: the crop x/y has half a
    // source pixel of resolution, so a slow push-in no longer steps between
    // integer source pixels. The window is then downscaled with lanczos.
    // A preview proxy has no such requirement: 1x is 4x less pixel work.
    let factor: i64 = if preview { 1 } else { 2 };
    let (cw, ch) = (
        canvas.0.saturating_mul(factor as u32),
        canvas.1.saturating_mul(factor as u32),
    );
    let mut graph = format!(
        "[{input}:v]trim=start={src_start}:duration={src_dur},{},\
         format=yuva420p,scale={cw}:{ch}[{base}];\n",
        video_setpts(speed)
    );
    let n = passes.len();
    if n > 1 {
        let outputs: String = (0..n).map(|i| format!("[{label}_p{i}]")).collect();
        graph.push_str(&format!("[{base}]split={n}{outputs};\n"));
    }
    let mut q_labels = Vec::with_capacity(n);
    for (i, pass) in passes.iter().enumerate() {
        let source = if n > 1 {
            format!("[{label}_p{i}]")
        } else {
            format!("[{base}]")
        };
        let span =
            nle_core::time::checked_sub(&pass.end, &pass.start).ok_or(CompileError::CropSpan)?;
        // The authored frame at this pass's local zero. It is zero for a
        // pass wholly after the cut, and the cut's frame offset for the pass
        // straddling it; the expression then evaluates the same authored line
        // as the un-cut clip.
        let offset = nle_core::time::checked_add(&pass.render_start, &pass.origin)
            .and_then(|at| nle_core::time::checked_sub(&at, &pass.start))
            .map(|offset| offset.max(Seconds::from_integer(0)))
            .ok_or(CompileError::CropSpan)?;
        let (pw, ph) = window_size_pixels(canvas, pass.x0, pass.y0, pass.w, pass.h);
        let (pw, ph) = (pw.saturating_mul(factor), ph.saturating_mul(factor));
        // Keep the moving x/y in fractional pixels: rounding the pass endpoint
        // to an even pixel would change the ramp slope, and a truncated split
        // pass would then differ from the whole one by ±1 px between frames.
        // The expression spans the authored `start..end` even when the pass
        // stops rendering at `render_end` (a cut keeps its key list), so the
        // left half of a split uses the same slope as the un-cut clip.
        let px0 = cw as f64 * pass.x0 / 100.0;
        let py0 = ch as f64 * pass.y0 / 100.0;
        let px1 = cw as f64 * pass.x1 / 100.0;
        let py1 = ch as f64 * pass.y1 / 100.0;
        // The pass's own size fixes the travel; a shrinking next key must not
        // push the visible window off the canvas between here and there.
        let cap_x = (cw as f64 * (100.0 - pass.w) / 100.0).max(0.0);
        let cap_y = (ch as f64 * (100.0 - pass.h) / 100.0).max(0.0);
        let xexpr = move_expr(px0, px1, span, offset, fps, cap_x, "n", pass.ease);
        let yexpr = move_expr(py0, py1, span, offset, fps, cap_y, "n", pass.ease);
        let q = if n == 1 {
            format!("{label}_c")
        } else {
            format!("{label}_q{i}")
        };
        let fmt = if alpha { "yuva420p" } else { "yuv420p" };
        // `fps` runs before `crop` so expression frame `n` counts project
        // frames (the same lattice as the un-cut render), not source frames.
        // The cropped window *is* the output picture: scale/pad it directly,
        // never place it back on the source canvas (a `cover` sequence then
        // centre-crops that canvas and turns an off-centre pan to black).
        //
        // Every pass starts at its clip-local position. Resetting a one-frame
        // pass to zero made `concat` treat identical start times as one frame
        // (a keyed zoom exported 16 frames instead of 30), while keeping the
        // source PTS opened a gap on any clip whose source-start was not zero
        // (the Kumquat 9:16 composite). A relative offset keeps both honest.
        let reset = if pass.render_start == Seconds::from_integer(0) {
            "setpts=PTS-STARTPTS,".to_string()
        } else {
            format!(
                "setpts=PTS-STARTPTS+{}/TB,",
                format_seconds(&pass.render_start)
            )
        };
        graph.push_str(&format!(
            "{source}trim=start={}:end={},{reset}fps={fps_s},\
             format=yuva420p,crop={pw}:{ph}:{xexpr}:{yexpr},\
             {},setsar=1,format={fmt}[{q}];\n",
            format_seconds(&pass.render_start),
            format_seconds(&pass.render_end),
            fit_chain_flags(out.0, out.1, fit, transparent, Some("lanczos"))
        ));
        q_labels.push(format!("[{q}]"));
    }
    if n > 1 {
        graph.push_str(&format!(
            "{}concat=n={n}:v=1:a=0[{label}_c];\n",
            q_labels.concat()
        ));
    }
    // The passes carry clip-local PTS, but `concat` adds each segment's
    // duration on top; renumber the joined stream to the project frame
    // lattice. That removes both the source-start gap and the out-of-order
    // timestamps a cut could leave, without dropping one-frame passes.
    graph.push_str(&format!("[{label}_c]setpts=N/({fps_s}*TB)[{label}];\n"));
    Ok(graph)
}
