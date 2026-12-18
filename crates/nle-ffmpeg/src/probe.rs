//! ffprobe wrapper: ask ffmpeg's probe tool what's inside a file,
//! parse the JSON answer into typed structs.
//!
//! The types (RawProbe etc.) live in nle-core::media — pure data shared
//! with the project file. This module only owns the *process* side.

use std::path::Path;
use std::process::Command;

use nle_core::media::RawProbe;
use nle_core::time::{Seconds, frames_to_seconds, parse_rate, parse_timecode, timecode_to_frames};
use thiserror::Error;

use crate::paths::local_path_arg_os;

/// Why a probe could not read a media file.
#[derive(Debug, Error)]
pub enum ProbeError {
    /// The input path is not an existing file.
    #[error("no such file: {0}")]
    MissingFile(String),
    /// The ffprobe process could not be spawned.
    #[error("could not run ffprobe: {0}")]
    Spawn(#[from] std::io::Error),
    /// ffprobe ran but exited non-zero; `message` is its whole stderr,
    /// trimmed.
    #[error("ffprobe failed ({status}): {message}")]
    Failed {
        /// The process's exit status.
        status: std::process::ExitStatus,
        /// ffprobe's entire stderr output, trimmed.
        message: String,
    },
    /// ffprobe's JSON output did not match the expected probe shape.
    #[error("could not parse ffprobe output: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Count the actual video frames in `path`, without decoding unless the
/// container has no `nb_frames` metadata. `None` means ffprobe could not answer;
/// callers can fall back to the plan's frame count.
pub fn frame_count(path: &Path) -> Option<i64> {
    if !path.is_file() {
        return None;
    }
    let probe_int = |args: &[&str]| {
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0"])
            .args(args)
            .arg("--")
            .arg(local_path_arg_os(path))
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|line| line.trim().parse::<i64>().ok())
            .filter(|n| *n >= 0)
    };
    probe_int(&[
        "-show_entries",
        "stream=nb_frames",
        "-of",
        "default=nw=1:nk=1",
    ])
    .or_else(|| {
        probe_int(&[
            "-count_frames",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "default=nw=1:nk=1",
        ])
    })
}

/// Video keyframe timestamps in the first video stream, in seconds and
/// sorted. Packets are read first (no decode); a container that doesn't flag
/// keyframe packets falls back to a keyframe-only frame scan. Audio-only
/// files return an empty list.
pub fn keyframes(path: &Path) -> Result<Vec<f64>, ProbeError> {
    if !path.is_file() {
        return Err(ProbeError::MissingFile(path.display().to_string()));
    }
    let packet_scan = run_probe(
        path,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time,flags",
            "-of",
            "csv=p=0",
        ],
    )?;
    let mut times = parse_packet_keyframes(&packet_scan);
    if times.is_empty() {
        let frame_scan = run_probe(
            path,
            &[
                "-select_streams",
                "v:0",
                "-skip_frame",
                "nokey",
                "-show_entries",
                "frame=pts_time",
                "-of",
                "csv=p=0",
            ],
        )?;
        times = parse_frame_keyframes(&frame_scan);
    }
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    Ok(times)
}

fn run_probe(path: &Path, args: &[&str]) -> Result<Vec<u8>, ProbeError> {
    let out = Command::new("ffprobe")
        .args(["-v", "error"])
        .args(args)
        .arg("--")
        .arg(local_path_arg_os(path))
        .output()?;
    if !out.status.success() {
        return Err(ProbeError::Failed {
            status: out.status,
            message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(out.stdout)
}

/// Parse ffprobe's `pts_time,flags` CSV. Only packets whose flags contain
/// `K` are keyframes.
fn parse_packet_keyframes(bytes: &[u8]) -> Vec<f64> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let (time, flags) = line.split_once(',')?;
            if !flags.trim().contains('K') {
                return None;
            }
            finite_time(time)
        })
        .collect()
}

/// The largest gap between consecutive video packet timestamps. A rendered
/// CFR file should stay near `1/fps`; a larger gap means a broken concat or
/// a missing span. `None` when the probe cannot answer.
pub fn max_pts_gap(path: &Path) -> Option<f64> {
    if !path.is_file() {
        return None;
    }
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg("--")
        .arg(local_path_arg_os(path))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut times: Vec<f64> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(finite_time)
        .collect();
    if times.len() < 2 {
        return Some(0.0);
    }
    times.sort_by(f64::total_cmp);
    Some(
        times
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .fold(0.0, f64::max),
    )
}

/// Parse ffprobe's keyframe-only frame timestamps (one per line).
fn parse_frame_keyframes(bytes: &[u8]) -> Vec<f64> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(finite_time)
        .collect()
}

fn finite_time(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|t| t.is_finite() && *t >= 0.0)
}

/// Run ffprobe on `path` and return the raw format/streams JSON.
fn probe_json(path: &Path) -> Result<Vec<u8>, ProbeError> {
    if !path.is_file() {
        return Err(ProbeError::MissingFile(path.display().to_string()));
    }
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg("--")
        .arg(local_path_arg_os(path))
        .output()?;
    if !out.status.success() {
        return Err(ProbeError::Failed {
            status: out.status,
            message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(out.stdout)
}

/// Run ffprobe on `path` and return the parsed report.
pub fn probe(path: &Path) -> Result<RawProbe, ProbeError> {
    let bytes = probe_json(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// The file's embedded start timecode as exact seconds from 00:00:00:00.
///
/// A video `timecode` tag is parsed at the video frame rate (drop-frame when
/// the tag uses `;`); a BWF/WAV `time_reference` tag is sample count at the
/// audio sample rate. `Ok(None)` when the media carries neither.
pub fn start_timecode(path: &Path) -> Result<Option<Seconds>, ProbeError> {
    let bytes = probe_json(path)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    Ok(parse_start_timecode(&value))
}

fn i64_field(value: Option<&serde_json::Value>) -> Option<i64> {
    let value = value?;
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse::<i64>().ok())
}

fn tag<'a>(tags: Option<&'a serde_json::Value>, key: &str) -> Option<&'a str> {
    tags?
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn parse_timecode_seconds(text: &str, fps: Seconds) -> Option<Seconds> {
    if fps <= Seconds::from_integer(0) {
        return None;
    }
    let tc = parse_timecode(text).ok()?;
    let drop_frame = text.contains(';');
    let frames = timecode_to_frames(tc, fps, drop_frame)?;
    frames_to_seconds(frames, fps)
}

/// The stream's real frame rate: prefer `avg_frame_rate` (raw H.264 can report
/// a doubled `r_frame_rate`, and either field may be `"0/0"`), falling back to
/// `r_frame_rate` when the average is missing or zero.
fn stream_frame_rate(stream: &serde_json::Value) -> Option<Seconds> {
    ["avg_frame_rate", "r_frame_rate"]
        .into_iter()
        .find_map(|key| {
            stream
                .get(key)
                .and_then(serde_json::Value::as_str)
                .and_then(parse_rate)
                .filter(|fps| *fps > Seconds::from_integer(0))
        })
}

fn parse_start_timecode(value: &serde_json::Value) -> Option<Seconds> {
    let streams = value.get("streams").and_then(serde_json::Value::as_array);
    let format_tags = value.pointer("/format/tags");
    let video = streams.and_then(|list| {
        list.iter()
            .find(|s| s.get("codec_type").and_then(serde_json::Value::as_str) == Some("video"))
    });
    let fps = video
        .and_then(stream_frame_rate)
        .or_else(|| streams.and_then(|list| list.iter().find_map(stream_frame_rate)));
    let timecode = streams
        .and_then(|list| list.iter().find_map(|s| tag(s.get("tags"), "timecode")))
        .or_else(|| tag(format_tags, "timecode"));
    if let (Some(text), Some(fps)) = (timecode, fps)
        && let Some(seconds) = parse_timecode_seconds(text, fps)
    {
        return Some(seconds);
    }
    let samples = tag(format_tags, "time_reference").and_then(|s| s.parse::<i64>().ok())?;
    if samples < 0 {
        return None;
    }
    let sample_rate = streams.and_then(|list| {
        list.iter()
            .find(|s| {
                s.get("codec_type").and_then(serde_json::Value::as_str) == Some("audio")
                    && s.get("sample_rate").is_some()
            })
            .and_then(|s| i64_field(s.get("sample_rate")))
    })?;
    if sample_rate <= 0 {
        return None;
    }
    Some(Seconds::new(samples, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_flagged_keyframe_packets() {
        let csv = b"0.000000,K__\n0.033333,___\n1.500000,K__\n2.000000,__K\nnonsense\n";
        let times = parse_packet_keyframes(csv);
        assert_eq!(times, vec![0.0, 1.5, 2.0]);
    }

    #[test]
    fn parses_keyframe_frame_times_and_rejects_junk() {
        let csv = b"0.000000\n1.250000\nN/A\n-1.0\n3.5\n";
        let times = parse_frame_keyframes(csv);
        assert_eq!(times, vec![0.0, 1.25, 3.5]);
    }

    #[test]
    fn real_video_keyframes_are_sorted_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("kf.mp4");
        // A short GOP so there are several keyframes to find.
        let out = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=30:duration=2",
                "-g",
                "15",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&media)
            .status()
            .unwrap();
        assert!(out.success(), "generate video");
        let times = keyframes(&media).unwrap();
        assert!(times.len() >= 3, "expected several keyframes: {times:?}");
        assert!(times.windows(2).all(|w| w[0] <= w[1]), "{times:?}");
        assert!(times[0] >= 0.0);
        assert!(times.last().is_some_and(|t| *t < 2.1), "{times:?}");
    }

    #[test]
    fn parses_video_and_bwf_start_timecodes() {
        let cam: serde_json::Value = serde_json::from_str(
            r#"{"streams":[
                {"codec_type":"video","r_frame_rate":"24/1","tags":{"timecode":"11:26:19:20"}},
                {"codec_type":"data","r_frame_rate":"0/0","tags":{"timecode":"11:26:19:20"}}
            ],"format":{"tags":{}}}"#,
        )
        .unwrap();
        assert_eq!(
            parse_start_timecode(&cam),
            Some(Seconds::new(988_316, 24)),
            "11:26:19:20 at 24 fps is frame 988316"
        );
        let df: serde_json::Value = serde_json::from_str(
            r#"{"streams":[{"codec_type":"video","r_frame_rate":"30000/1001",
                "tags":{"timecode":"00:10:00;00"}}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_start_timecode(&df),
            Some(Seconds::new(17_982 * 1001, 30_000)),
            "drop-frame skips frame labels"
        );
        let avg_only: serde_json::Value = serde_json::from_str(
            r#"{"streams":[{"codec_type":"video","r_frame_rate":"0/0",
                "avg_frame_rate":"24/1","tags":{"timecode":"11:26:19:20"}}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_start_timecode(&avg_only),
            Some(Seconds::new(988_316, 24)),
            "a zero r_frame_rate falls back to avg_frame_rate"
        );
        let raw_h264: serde_json::Value = serde_json::from_str(
            r#"{"streams":[{"codec_type":"video","r_frame_rate":"48/1",
                "avg_frame_rate":"25/1","tags":{"timecode":"00:00:01:00"}}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_start_timecode(&raw_h264),
            Some(Seconds::from_integer(1)),
            "timecode follows avg_frame_rate, not a doubled r_frame_rate"
        );
        let wav: serde_json::Value = serde_json::from_str(
            r#"{"streams":[{"codec_type":"audio","sample_rate":"48000"}],
                "format":{"tags":{"time_reference":"1976632000"}}}"#,
        )
        .unwrap();
        assert_eq!(
            parse_start_timecode(&wav),
            Some(Seconds::new(1_976_632_000, 48_000)),
            "WAV time_reference is samples at the audio sample rate"
        );
        let plain: serde_json::Value =
            serde_json::from_str(r#"{"streams":[{"codec_type":"video"}]}"#).unwrap();
        assert_eq!(parse_start_timecode(&plain), None);
    }

    #[test]
    fn reads_an_embedded_video_start_timecode() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("tc.mp4");
        let out = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=24:duration=1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-timecode",
                "11:26:19:20",
            ])
            .arg(&media)
            .status()
            .unwrap();
        assert!(out.success(), "generate video");
        assert_eq!(
            start_timecode(&media).unwrap(),
            Some(Seconds::new(988_316, 24))
        );
    }
}
