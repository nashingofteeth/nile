//! Keyed-crop formatting: one or more crop passes, each padded onto the
//! canvas and overlaid back at its own x/y.
//!
//! The pass plan is nle-core's `crop_passes`, the same one the CV checks
//! sample, so a head ramp or size step cannot drift between render and
//! verification. x/y ramps keep fractional pixels and round before crop
//! truncates; the pass's own size caps its travel so a shrinking next key
//! cannot slide the window off the canvas.

use nle_core::Seconds;
use nle_core::format_seconds;
use nle_core::timeline::{Clip, Effect, crop_passes};

use super::CompileError;
use super::filter::video_setpts;

pub(super) fn keyed_crop(clip: &Clip) -> Option<&Effect> {
    clip.effects.iter().find(|effect| {
        matches!(
            effect,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    })
}

pub(super) fn even(value: i64, max: i64) -> i64 {
    let value = value.clamp(2, max.max(2));
    let even = value & !1;
    even.max(2).min(max & !1).max(2)
}

pub(super) fn window_pixels(
    canvas: (u32, u32),
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> (i64, i64, i64, i64) {
    let (cw, ch) = (canvas.0 as i64, canvas.1 as i64);
    let px = ((cw as f64 * x / 100.0).round() as i64).clamp(0, cw - 2) & !1;
    let py = ((ch as f64 * y / 100.0).round() as i64).clamp(0, ch - 2) & !1;
    let pw = even((cw as f64 * w / 100.0).round() as i64, cw - px);
    let ph = even((ch as f64 * h / 100.0).round() as i64, ch - py);
    (pw, ph, px, py)
}

/// A pass's x/y expression, clamped to the travel its (constant) size leaves.
/// A pass keeps the starting key's `w`/`h` while x/y move toward a differently
/// sized next key, so the raw interpolation can run past `100 - w`/`100 - h`;
/// the crop filter would clamp its own source rect but `overlay` places the
/// padded layer at the raw x/y, sliding it off the canvas. Clamp here so the
/// rendered frame is pinned exactly like the window the model writes back and
/// the CV checks sample (both run `clamp_crop_window`; a raw `crop_passes`
/// window is *not* the rendered one).
pub(super) fn move_expr(a: f64, b: f64, dur: Seconds, cap: f64) -> String {
    let linear = if a == b {
        a.to_string()
    } else if *dur.denom() == 1 {
        format!("{a}+({b}-{a})*t/{}", dur.numer())
    } else {
        // Multiply by the exact rational duration. Formatting `11/10` as
        // `1.1` and dividing loses the last bit on frames whose x lands on an
        // integer pixel, and the crop filter truncates that to ±1 px; `*10/11`
        // keeps the division integral where the cross product is.
        format!("{a}+({b}-{a})*t*{}/{}", dur.denom(), dur.numer())
    };
    // An f64 endpoint sampled from a key can be one ulp below the integer
    // pixel the whole pass evaluates to (e.g. 7.999999999999998); crop then
    // truncates it to the previous pixel. Round to nearest *before* the crop
    // filter truncates, for both the raw ramp and the clamped cap. The
    // planner's `window_at` samples a re-based head in exact rationals, so a
    // right half's key is already on the authored line; the ramp below is
    // still f64, so an arbitrary cut can still straddle a pixel boundary.
    let raw = format!("round({linear})");
    if b <= cap {
        raw
    } else {
        // The comma is a filter separator inside a filter-graph value, so it
        // needs its own backslash; the graph quote is not enough.
        format!("min({raw}\\,round({cap}))")
    }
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
    alpha: bool,
    fps: &str,
    label: &str,
) -> Result<String, CompileError> {
    // The pass plan is nle-core's: the CV checks sample the same ranges and
    // windows, so a head ramp or size step cannot drift between render and
    // verification.
    let passes = crop_passes(effect, duration);
    if passes.is_empty() {
        return Err(CompileError::KeyedCropEffects);
    }
    let base = format!("{label}_b");
    let mut graph = format!(
        "[{input}:v]trim=start={src_start}:duration={src_dur},{},format=yuva420p[{base}];\n",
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
        let dur = pass.end - pass.start;
        let render_dur = pass.render_end - pass.start;
        let dur_s = format_seconds(&render_dur);
        let (pw, ph, _, _) = window_pixels(canvas, pass.x0, pass.y0, pass.w, pass.h);
        // Keep the moving x/y in fractional pixels: rounding the pass endpoint
        // to an even pixel would change the ramp slope, and a truncated split
        // pass would then differ from the whole one by ±1 px between frames.
        // The expression spans the authored `start..end` even when the pass
        // stops rendering at `render_end` (a cut keeps its key list), so the
        // left half of a split uses the same slope as the un-cut clip.
        let px0 = canvas.0 as f64 * pass.x0 / 100.0;
        let py0 = canvas.1 as f64 * pass.y0 / 100.0;
        let px1 = canvas.0 as f64 * pass.x1 / 100.0;
        let py1 = canvas.1 as f64 * pass.y1 / 100.0;
        // The pass's own size fixes the travel; a shrinking next key must not
        // push the visible window off the canvas between here and there.
        let cap_x = (canvas.0 as f64 * (100.0 - pass.w) / 100.0).max(0.0);
        let cap_y = (canvas.1 as f64 * (100.0 - pass.h) / 100.0).max(0.0);
        let xexpr = move_expr(px0, px1, dur, cap_x);
        let yexpr = move_expr(py0, py1, dur, cap_y);
        let c = format!("{label}_c{i}");
        let bg = format!("{label}_g{i}");
        let q = if n == 1 {
            label.to_string()
        } else {
            format!("{label}_q{i}")
        };
        graph.push_str(&format!(
            "{source}trim=start={}:end={},setpts=PTS-STARTPTS,\
             format=yuva420p,crop={pw}:{ph}:{xexpr}:{yexpr},fps={fps}[{c}];\n",
            format_seconds(&pass.start),
            format_seconds(&pass.render_end)
        ));
        graph.push_str(&format!(
            "color=c=black:s={}x{}:r={fps}:d={dur_s},format=yuva420p,\
             colorchannelmixer=rr=0:gg=0:bb=0:aa=0[{bg}];\n",
            canvas.0, canvas.1
        ));
        let fmt = if alpha { "yuva420p" } else { "yuv420p" };
        graph.push_str(&format!(
            "[{bg}][{c}]overlay=x='{xexpr}':y='{yexpr}':format=auto,\
             scale={}:{},setsar=1,format={fmt}[{q}];\n",
            out.0, out.1
        ));
        q_labels.push(format!("[{q}]"));
    }
    if n > 1 {
        graph.push_str(&format!(
            "{}concat=n={n}:v=1:a=0[{label}];\n",
            q_labels.concat()
        ));
    }
    Ok(graph)
}
