//! Unit tests for the sampling module, split by the family under test.
//!
//! Fixtures live here; each child file reaches them and the module under
//! test through `use super::*`.

use super::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use nle_core::Seconds;

mod audio;
mod cache;
mod frames;

fn ffmpeg(args: &[&str]) {
    let out = Command::new("ffmpeg").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "ffmpeg {args:?}:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
/// A 1-second solid-color clip at 30 fps.
fn video(dir: &Path, color: &str) -> PathBuf {
    let path = dir.join("source.mp4");
    ffmpeg(&[
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &format!("color=c={color}:s=160x120:r=30:d=1"),
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-an",
        path.to_str().unwrap(),
    ]);
    path
}
/// A 1-second 30 fps test pattern whose picture changes every frame, so an
/// index request can be checked against the exact source frame.
fn moving_video(dir: &Path) -> PathBuf {
    moving_video_at(dir, "moving.mp4", "30", "1")
}
/// A 2-second 29.97 fps test pattern, for exact-frame requests at a
/// rational rate.
fn moving_video_2997(dir: &Path) -> PathBuf {
    moving_video_at(dir, "moving2997.mp4", "30000/1001", "2")
}
fn moving_video_at(dir: &Path, name: &str, rate: &str, duration: &str) -> PathBuf {
    let path = dir.join(name);
    ffmpeg(&[
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &format!("testsrc=size=160x120:rate={rate}:duration={duration}"),
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-an",
        path.to_str().unwrap(),
    ]);
    path
}
/// A 1-second 300 Hz mono tone as PCM (exact sample count, unlike AAC).
fn tone(dir: &Path) -> PathBuf {
    let path = dir.join("tone.wav");
    ffmpeg(&[
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=300:duration=1",
        "-c:a",
        "pcm_s16le",
        path.to_str().unwrap(),
    ]);
    path
}
/// One file with both a picture and a tone, for the claim that the same
/// source's frame and audio samples are different cache entries.
fn av_tone(dir: &Path) -> PathBuf {
    let path = dir.join("av.mp4");
    ffmpeg(&[
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        "color=c=red:s=32x24:r=5:d=1",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=300:duration=1",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        path.to_str().unwrap(),
    ]);
    path
}
fn frame_spec(source: &Path) -> FrameSpec {
    FrameSpec {
        source: source.to_path_buf(),
        mode: FrameMode::Grid {
            start: Seconds::from_integer(0),
            duration: Seconds::from_integer(1),
            fps: Seconds::from_integer(5),
        },
        width: 32,
        height: 24,
    }
}
fn index_spec(source: &Path, rate: Seconds, indices: Vec<u64>) -> FrameSpec {
    FrameSpec {
        source: source.to_path_buf(),
        mode: FrameMode::Indices { rate, indices },
        width: 32,
        height: 24,
    }
}
fn audio_spec(source: &Path) -> AudioSpec {
    AudioSpec {
        source: source.to_path_buf(),
        start: Seconds::from_integer(0),
        duration: Seconds::from_integer(1),
        sample_rate: 48_000,
        channels: 2,
    }
}
fn args_line(args: &[OsString]) -> String {
    args.iter()
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}
/// Force a visible source change: same second, new mtime, so a filesystem
/// with coarse timestamps can't hide the edit.
fn touch_forward(path: &Path) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
}
fn entries(cache: &SampleCache) -> usize {
    std::fs::read_dir(cache.root())
        .map(|it| it.flatten().count())
        .unwrap_or(0)
}
fn cache_file(cache: &SampleCache, ext: &str) -> PathBuf {
    std::fs::read_dir(cache.root())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == ext))
        .unwrap_or_else(|| panic!("no .{ext} entry"))
}
