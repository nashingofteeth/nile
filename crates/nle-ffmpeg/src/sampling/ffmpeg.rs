//! ffmpeg invocation: the exact argv for a frame/audio sample and the
//! payload validation around it.
//!
//! Every argv is built as `OsString`s (never a shell string) and the
//! positional output follows `--`. Frame/index and audio windows are exact
//! rationals; a conversion that does not fit is refused or clamped rather
//! than panicking inside `Ratio`.

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

use nle_core::Seconds;
use nle_core::frame_to_seconds_nearest;
use nle_core::time::{checked_sub, format_seconds, half_frame};

use super::SampleError;
use super::packed::{AudioSample, FrameSample};
use super::spec::{AudioSpec, FrameMode, FrameSpec};
use crate::paths::local_path_arg_os;

/// ffmpeg's output argument is positional (`-` for the pipe), so it follows
/// `--`: a source path can never be mistaken for an option.
fn run_ffmpeg(args: &[OsString]) -> Result<Vec<u8>, SampleError> {
    let out = Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let lines: Vec<String> = String::from_utf8_lossy(&out.stderr)
            .lines()
            .map(str::to_string)
            .collect();
        return Err(SampleError::Ffmpeg {
            status: out.status,
            message: crate::trim::error_lines(&lines),
        });
    }
    Ok(out.stdout)
}

pub(super) fn sample_frames(spec: &FrameSpec) -> Result<FrameSample, SampleError> {
    frames_from_raw(run_ffmpeg(&frame_args(spec))?, spec)
}

/// Validate the packed bytes independently of the ffmpeg process so the
/// ragged/empty/short-shape refusals can be tested without a fake decoder.
pub(super) fn frames_from_raw(
    mut raw: Vec<u8>,
    spec: &FrameSpec,
) -> Result<FrameSample, SampleError> {
    let stride = (spec.width as usize)
        .checked_mul(spec.height as usize)
        .and_then(|n| n.checked_mul(3))
        .filter(|n| *n > 0)
        .ok_or_else(|| SampleError::InvalidSpec("frame size overflows".into()))?;
    if !raw.len().is_multiple_of(stride) {
        return Err(SampleError::Ragged {
            bytes: raw.len(),
            unit: stride,
        });
    }
    // `-frames:v` caps the count, but never trust the process for the shape:
    // a filter rounding up must not hand the caller more than it asked for.
    let wanted = spec.frame_count() as usize;
    let frames = (raw.len() / stride).min(wanted);
    // A grid may legitimately run past the media's end and pack fewer frames.
    // An index request names exact frames, so a short payload cannot be the
    // sample the caller asked for; refuse it instead of caching a prefix the
    // analyzer would then read as corruption.
    if let Some(indices) = spec.mode.indices()
        && frames < indices.len()
    {
        return Err(SampleError::ShortIndex {
            requested: indices.len() as u64,
            packed: frames as u64,
            path: spec.source.display().to_string(),
        });
    }
    if raw.is_empty() {
        return Err(SampleError::Empty {
            what: "frames",
            path: spec.source.display().to_string(),
        });
    }
    // `truncate` is the no-copy path when the count is already exact.
    raw.truncate(frames * stride);
    let times = spec
        .mode
        .times(frames)
        .ok_or_else(|| SampleError::InvalidSpec("frame times overflow".into()))?;
    let indices = spec.mode.indices().map(<[u64]>::to_vec);
    Ok(FrameSample::new(
        spec.width,
        spec.height,
        raw,
        times,
        indices,
    ))
}

pub(super) fn sample_audio(spec: &AudioSpec) -> Result<AudioSample, SampleError> {
    audio_from_raw(run_ffmpeg(&audio_args(spec))?, spec)
}

/// Validate packed s16le bytes independently of the ffmpeg process.
pub(super) fn audio_from_raw(
    mut raw: Vec<u8>,
    spec: &AudioSpec,
) -> Result<AudioSample, SampleError> {
    let unit = spec.bytes_per_sample();
    if !raw.len().is_multiple_of(unit) {
        return Err(SampleError::Ragged {
            bytes: raw.len(),
            unit,
        });
    }
    if raw.is_empty() {
        return Err(SampleError::Empty {
            what: "audio samples",
            path: spec.source.display().to_string(),
        });
    }
    let wanted = spec.sample_count() as usize;
    let samples = (raw.len() / unit).min(wanted);
    raw.truncate(samples * unit);
    Ok(AudioSample::new(spec.sample_rate, spec.channels, raw))
}

/// ffmpeg's rational spelling: `30` for a whole rate, `30000/1001` otherwise.
pub(super) fn rate_arg(fps: &Seconds) -> String {
    if *fps.denom() == 1 {
        fps.numer().to_string()
    } else {
        format!("{}/{}", fps.numer(), fps.denom())
    }
}

/// The exact argv for a frame sample, so the command can be inspected without
/// running it.
///
/// A grid resamples with `fps=`. An index request selects source frames with
/// `select=eq(n,…)` **before** the scale, and seeks half a frame early so the
/// boundary frame is never dropped by seek rounding; `n` is relative to the
/// first requested frame (the first frame the seek emits).
pub(super) fn frame_args(spec: &FrameSpec) -> Vec<OsString> {
    let scale = format!("scale={}:{}:flags=area,setsar=1", spec.width, spec.height);
    let (mut args, filter) = match &spec.mode {
        FrameMode::Grid {
            start,
            duration,
            fps,
        } => (
            common_args(spec.source.as_path(), *start, *duration),
            format!("fps={},{}", rate_arg(fps), scale),
        ),
        FrameMode::Indices { rate, indices } => {
            let (start, duration) = index_window(rate, indices);
            let first = indices[0];
            let select = indices
                .iter()
                .map(|index| format!("eq(n\\,{})", index - first))
                .collect::<Vec<_>>()
                .join("+");
            (
                common_args(spec.source.as_path(), start, duration),
                format!("select={select},{scale}"),
            )
        }
    };
    args.extend([
        "-map".into(),
        "0:v:0".into(),
        "-an".into(),
        "-sn".into(),
        "-dn".into(),
        "-vf".into(),
        filter.into(),
        // Never let the muxer duplicate/drop a selected frame to hit a rate.
        "-fps_mode".into(),
        "passthrough".into(),
        "-frames:v".into(),
        spec.frame_count().to_string().into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgb24".into(),
        "--".into(),
        "-".into(),
    ]);
    args
}

/// The decode window for exact source frames: from half a frame before the
/// first index through the frame after the last. The half-frame margin keeps
/// `-ss` (printed exactly enough by [`format_seconds`], never rounded to zero
/// for a positive value) strictly before the
/// first wanted frame, so accurate seek keeps it.
///
/// Every conversion is checked: `frame / rate` can overflow `i64` at a
/// hostile rate, so an unrepresentable bound falls back to the nearest whole
/// second (the same bound `grid_time` uses) instead of panicking in `Ratio`.
pub(super) fn index_window(rate: &Seconds, indices: &[u64]) -> (Seconds, Seconds) {
    let first = *indices.first().expect("an index request names frames") as i64;
    let last = *indices.last().expect("an index request names frames") as i64;
    let zero = Seconds::from_integer(0);
    let first_at = frame_to_seconds_nearest(first, *rate);
    let start = checked_sub(&first_at, &half_frame(*rate).unwrap_or(zero))
        .unwrap_or(first_at)
        .max(zero);
    let end = frame_to_seconds_nearest(last.saturating_add(1), *rate);
    (start, checked_sub(&end, &start).unwrap_or(zero))
}

/// The exact argv for an audio sample. `atrim=end_sample` makes the sample
/// count exact even when the source's rate differs from the requested one.
pub(super) fn audio_args(spec: &AudioSpec) -> Vec<OsString> {
    let mut args = common_args(spec.source.as_path(), spec.start, spec.duration);
    args.extend([
        "-map".into(),
        "0:a:0".into(),
        "-vn".into(),
        "-sn".into(),
        "-dn".into(),
        "-af".into(),
        format!(
            "aresample={},atrim=end_sample={}",
            spec.sample_rate,
            spec.sample_count()
        )
        .into(),
        "-ac".into(),
        spec.channels.to_string().into(),
        "-ar".into(),
        spec.sample_rate.to_string().into(),
        "-f".into(),
        "s16le".into(),
        "-acodec".into(),
        "pcm_s16le".into(),
        "--".into(),
        "-".into(),
    ]);
    args
}

pub(super) fn common_args(source: &Path, start: Seconds, duration: Seconds) -> Vec<OsString> {
    vec![
        "-nostdin".into(),
        "-hide_banner".into(),
        "-v".into(),
        "error".into(),
        // Seek before `-i`: fast demuxer seek, then decode forward to the
        // exact frame. Duration after `-i` bounds what is decoded.
        "-ss".into(),
        format_seconds(&start).into(),
        "-i".into(),
        // A relative name with `:` (`a:b.mp4`) is an ffmpeg protocol unless
        // the helper prefixes `./`; `-i` takes the value literally (a leading
        // `-` is safe), and `--` below guards the positional output. The
        // `OsString` helper keeps non-UTF-8 bytes intact.
        local_path_arg_os(source),
        "-t".into(),
        format_seconds(&duration).into(),
    ]
}
