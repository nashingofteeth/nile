//! Dip-through-color graph: fade the outgoing picture to the chosen color
//! over the first half, then fade the incoming picture in from it over the
//! second. `xfade` has `fadewhite`/`fadeblack` only, not an arbitrary color,
//! so the dip compiles as two frame-exact halves joined by `concat`.
//!
//! Decide and apply are split: [`split_frames`] is the pure whole-frame
//! arithmetic and [`emit`] only writes the filter chains from the plan.

use nle_core::format_seconds;
use nle_core::time::{Seconds, frames_to_seconds, secs_f64};
use nle_core::timeline::Rgb;

use super::CompileError;

/// The two halves of a dip, on whole frames. The outgoing half gets the
/// floor and the incoming half the ceil, so a dip is never longer than its
/// duration and `in_frames >= 1` for any positive frame count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DipSplit {
    pub(super) out_frames: i64,
    pub(super) in_frames: i64,
}

/// Pure split: total frames in, outgoing/incoming frame counts out.
pub(super) fn split_frames(total: i64) -> DipSplit {
    let out_frames = total / 2;
    DipSplit {
        out_frames,
        in_frames: total - out_frames,
    }
}

/// Emit the dip's video graph from the outgoing `a` and incoming `b` side
/// labels (each already `dur` long) into `out`, appending its labels to
/// `out`.
pub(super) fn emit(
    graph: &mut String,
    (a, b): (&str, &str),
    (dur, fps): (Seconds, Seconds),
    color: Rgb,
    id: u32,
    ti: usize,
    idx: usize,
) -> Result<(), CompileError> {
    let total = (secs_f64(&dur) * secs_f64(&fps)).round() as i64;
    if total < 1 {
        return Err(CompileError::TransitionLength(id));
    }
    let DipSplit {
        out_frames,
        in_frames,
    } = split_frames(total);
    let out_dur = frames_to_seconds(out_frames, fps).ok_or(CompileError::TransitionRate(id))?;
    let out_s = format_seconds(&out_dur);
    let hex = color.ffmpeg_hex();
    let ah = format!("v{ti}_{idx}_dip_a");
    let bh = format!("v{ti}_{idx}_dip_b");
    if out_frames > 0 {
        // The outgoing half plays its first `out_frames` frames and fades
        // toward the color across them. Its discrete ramp reaches zero on the
        // seam frame (the incoming half's solid color), so every frame is
        // accounted for: full outgoing at frame 0, pure color at the midpoint.
        graph.push_str(&format!(
            "[{a}]trim=end_frame={out_frames},setpts=PTS-STARTPTS,\
             fade=t=out:st=0:d={out_s}:color={hex}[{ah}];\n"
        ));
    } else {
        // A one-frame dip has no outgoing frame; consume the rendered side
        // so the filter graph has no unconnected output.
        graph.push_str(&format!("[{a}]nullsink;\n"));
    }
    // The incoming half starts at the frame where the outgoing half ended
    // (its `out_frames..total` frames) and fades in from the color; its
    // first frame is the solid color and its last frame the full picture.
    let fade_in = if in_frames > 1 {
        let d = frames_to_seconds(in_frames - 1, fps).ok_or(CompileError::TransitionRate(id))?;
        format_seconds(&d)
    } else {
        // A one-frame incoming half is the solid color itself (`fade` with
        // `d=0` outputs the color on that frame).
        "0".to_string()
    };
    graph.push_str(&format!(
        "[{b}]trim=start_frame={out_frames}:end_frame={total},setpts=PTS-STARTPTS,\
         fade=t=in:st=0:d={fade_in}:color={hex}[{bh}];\n"
    ));
    let out = format!("v{ti}_{idx}");
    if out_frames > 0 {
        graph.push_str(&format!(
            "[{ah}][{bh}]concat=n=2:v=1:a=0,format=yuva420p[{out}];\n"
        ));
    } else {
        graph.push_str(&format!("[{bh}]null,format=yuva420p[{out}];\n"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_gives_the_extra_frame_to_the_incoming_half() {
        assert_eq!(
            split_frames(1),
            DipSplit {
                out_frames: 0,
                in_frames: 1
            }
        );
        assert_eq!(
            split_frames(2),
            DipSplit {
                out_frames: 1,
                in_frames: 1
            }
        );
        assert_eq!(
            split_frames(3),
            DipSplit {
                out_frames: 1,
                in_frames: 2
            }
        );
        assert_eq!(
            split_frames(30),
            DipSplit {
                out_frames: 15,
                in_frames: 15
            }
        );
    }
}
