//! The ffmpeg-generated media: one shared encode reused by every worktree.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use super::{
    FIXTURE_REV, clean_stale_temps, fnv1a, now_secs, publish_path, touch_root, unique_temp,
};

/// The recipe itself, hashed into the media key: any edit to this file
/// invalidates every encode built by an older copy of it.
const MEDIA_RECIPE: &str = include_str!("media.rs");

/// The base media every `Sandbox::new` copy carries.
pub const BASE_MEDIA: &[&str] = &[
    "red.mp4",
    "green.mp4",
    "blue.mp4",
    "wide169.mp4",
    "video_only.mp4",
    "silent.mp4",
    "audio_only.m4a",
    "subframe.m4a",
    "subvid.mp4",
    "tiny.mp4",
    "seven.mp4",
    "empty.mp4",
    "notmedia.txt",
];

/// The 2-cam fixture show's sources.
pub const CAM_MEDIA: &[&str] = &["cam_a.mp4", "cam_b.mp4", "mic.m4a"];

/// The two parts of one rolling camera.
pub const MULTIPART_MEDIA: &[&str] = &["cam3_a.mp4", "cam3_b.mp4"];

/// The shared media cache root, created on first use.
///
/// Precedence: `$NILE_FIXTURE_MEDIA_CACHE`, `$XDG_CACHE_HOME/nile/fixtures-media`,
/// `$HOME/.cache/nile/fixtures-media`, then
/// `$CARGO_TARGET_TMPDIR/nile-fixtures-media` as a test-only fallback.
pub fn media_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let home = std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from);
        let root = media_root_from(
            |name| std::env::var_os(name),
            home.as_deref(),
            Path::new(env!("CARGO_TARGET_TMPDIR")),
        );
        fs::create_dir_all(&root)
            .unwrap_or_else(|e| panic!("create fixture media root {}: {e}", root.display()));
        root.canonicalize().unwrap_or(root)
    })
}

/// [`media_root`] from explicit environment values, so the precedence is
/// testable without mutating the process environment (unsafe in edition 2024).
pub fn media_root_from(
    var: impl Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
    target_tmp: &Path,
) -> PathBuf {
    if let Some(root) = var("NILE_FIXTURE_MEDIA_CACHE").filter(|value| !value.is_empty()) {
        return PathBuf::from(root);
    }
    if let Some(cache) = var("XDG_CACHE_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(cache).join("nile").join("fixtures-media");
    }
    if let Some(home) = home {
        return home.join(".cache").join("nile").join("fixtures-media");
    }
    target_tmp.join("nile-fixtures-media")
}

/// The base media's directory inside the shared cache.
pub fn media_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| ensure_media_at(media_root(), &media_key()).join("media"))
}

/// The 2-cam show's sources inside the shared cache.
pub fn fixture_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| ensure_media_at(media_root(), &media_key()).join("fixtures"))
}

/// The rolling-camera parts inside the shared cache.
pub fn multipart_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| ensure_media_at(media_root(), &media_key()).join("multipart"))
}

/// The shared media key (built once per process).
pub fn media_key() -> String {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| media_key_with(&ffmpeg_version(), &ffprobe_version()))
        .clone()
}

/// The media key for explicit ffmpeg/ffprobe stamps.
pub fn media_key_with(ffmpeg: &str, ffprobe: &str) -> String {
    media_key_with_recipe(ffmpeg, ffprobe, MEDIA_RECIPE)
}

/// The media key for an explicit recipe; [`media_key_with`] supplies the real
/// one. No `nile` binary or model version enters it: the encode is pure ffmpeg.
pub fn media_key_with_recipe(ffmpeg: &str, ffprobe: &str, recipe: &str) -> String {
    let text = format!("rev={FIXTURE_REV}\nffmpeg={ffmpeg}\nffprobe={ffprobe}\n{recipe}");
    let digest = fnv1a(text.as_bytes());
    format!("m{FIXTURE_REV}-{ffmpeg}-{ffprobe}-{digest:016x}")
}

/// Ensure `root/<key>.complete` holds every media file, building it once under
/// a single-flight lock.
///
/// `<root>/<key>.lock` serializes builders across threads *and* worktrees: a
/// second process blocks until the first publishes, then finds the complete
/// directory and does no ffmpeg work. The build lands in a unique `.tmp-*`
/// directory and is published with one `rename`, so a half-built key is never
/// visible. The lock file is deliberately left behind; removing it would race
/// with another opener.
pub fn ensure_media_at(root: &Path, key: &str) -> PathBuf {
    fs::create_dir_all(root)
        .unwrap_or_else(|e| panic!("create fixture media root {}: {e}", root.display()));
    let now = now_secs();
    clean_stale_temps(root, now);

    let target = root.join(format!("{key}.complete"));
    if target.is_dir() {
        return publish_path(target);
    }

    let lock_path = root.join(format!("{key}.lock"));
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap_or_else(|e| panic!("open fixture media lock {}: {e}", lock_path.display()));
    lock.lock()
        .unwrap_or_else(|e| panic!("lock fixture media {}: {e}", lock_path.display()));
    if target.is_dir() {
        return publish_path(target);
    }

    let temp = unique_temp(root, key, now);
    build_media(&temp);
    match fs::rename(&temp, &target) {
        Ok(()) => publish_path(target),
        // Only reachable if something bypassed the lock; the published copy is
        // complete, so discard ours.
        Err(_) if target.is_dir() => {
            let _ = fs::remove_dir_all(&temp);
            publish_path(target)
        }
        Err(e) => panic!("publish fixture media {}: {e}", target.display()),
    }
}

/// Generate every media artifact under a not-yet-published directory.
fn build_media(dir: &Path) {
    let media = dir.join("media");
    fs::create_dir_all(&media).expect("the media dir");
    base_media(&media);
    touch_root(dir);

    let fixtures = dir.join("fixtures");
    fs::create_dir_all(&fixtures).expect("the fixture dir");
    gen_av(&fixtures, "cam_a.mp4", "red", "320x240", "30", "6", "440");
    gen_av(&fixtures, "cam_b.mp4", "green", "320x240", "30", "6", "660");
    gen_a(&fixtures, "mic.m4a", "6");
    touch_root(dir);

    let multipart = dir.join("multipart");
    fs::create_dir_all(&multipart).expect("the multipart dir");
    gen_av(
        &multipart,
        "cam3_a.mp4",
        "blue",
        "320x240",
        "30",
        "3",
        "440",
    );
    gen_av(
        &multipart,
        "cam3_b.mp4",
        "yellow",
        "320x240",
        "30",
        "3",
        "660",
    );
    touch_root(dir);
}

/// red/green at 30 fps, blue at 59.94 (the rate-mismatch case), a 16:9 source
/// (the off-sequence case), and the odd files the hostile battery hands the CLI.
fn base_media(d: &Path) {
    gen_av(d, "red.mp4", "red", "320x240", "30", "5", "440");
    gen_av(d, "green.mp4", "green", "320x240", "30", "5", "660");
    gen_av(d, "blue.mp4", "blue", "320x240", "60000/1001", "5", "880");
    gen_av(d, "wide169.mp4", "blue", "640x360", "30", "5", "880");
    gen_v(d, "video_only.mp4", "orange", "2");
    gen_av_silent(d, "silent.mp4", "purple", "2");
    gen_a(d, "audio_only.m4a", "2");
    // Below one frame at every fixture rate (0.005 s is 0.15 frames at 30 fps):
    // the clamp's whole-frame test must drop it, not keep a sliver that no
    // export can render.
    gen_a(d, "subframe.m4a", "0.005");
    // One frame at 240 fps (~0.004167 s): the same sub-frame clamp on the
    // video side, below a 30 fps sequence's 1/30 s frame.
    gen_v_rate(d, "subvid.mp4", "gray", "240", "0.004167");
    gen_v(d, "tiny.mp4", "gray", "0.1");
    // 7 s is coprime with 86400, so a 7 * i64::MAX rational product does not
    // reduce: the extreme-rate tests need a duration that exposes the overflow
    // (5 s reduces and passes by coincidence).
    gen_v(d, "seven.mp4", "teal", "7");
    fs::write(d.join("empty.mp4"), b"").expect("empty.mp4");
    fs::write(d.join("notmedia.txt"), b"not media").expect("notmedia.txt");
}

fn ffmpeg(args: &[&str]) {
    let out = Command::new("ffmpeg")
        .args(args)
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg {args:?}:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn gen_av(dir: &Path, name: &str, color: &str, size: &str, rate: &str, dur: &str, freq: &str) {
    let path = dir.join(name);
    let picture = format!("color=c={color}:s={size}:d={dur}:r={rate}");
    let tone = format!("sine=frequency={freq}:duration={dur}");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &picture,
        "-f",
        "lavfi",
        "-i",
        &tone,
        "-c:v",
        "libx264",
        "-preset",
        "fast",
        "-crf",
        "23",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        path.to_str().expect("a UTF-8 path"),
    ]);
}

fn gen_v(dir: &Path, name: &str, color: &str, dur: &str) {
    gen_v_rate(dir, name, color, "30", dur);
}

/// Picture-only at an explicit `rate`; [`gen_v`] is the 30 fps default. The
/// sub-frame fixture needs 240 fps so its whole duration is under one frame.
fn gen_v_rate(dir: &Path, name: &str, color: &str, rate: &str, dur: &str) {
    let path = dir.join(name);
    let picture = format!("color=c={color}:s=320x240:d={dur}:r={rate}");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &picture,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-an",
        path.to_str().expect("a UTF-8 path"),
    ]);
}

fn gen_a(dir: &Path, name: &str, dur: &str) {
    let path = dir.join(name);
    let tone = format!("sine=frequency=300:duration={dur}");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &tone,
        "-c:a",
        "aac",
        path.to_str().expect("a UTF-8 path"),
    ]);
}

/// Picture plus a *present but digital-silent* audio stream: the structural
/// "has audio" probe cannot tell it from a tone, so audio post reaches
/// `loudnorm` (and its NaN problem) unless the chain guards itself.
fn gen_av_silent(dir: &Path, name: &str, color: &str, dur: &str) {
    let path = dir.join(name);
    let picture = format!("color=c={color}:s=320x240:d={dur}:r=30");
    let silence = format!("anullsrc=r=48000:cl=stereo:d={dur}");
    ffmpeg(&[
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        &picture,
        "-f",
        "lavfi",
        "-i",
        &silence,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        path.to_str().expect("a UTF-8 path"),
    ]);
}

/// The ffmpeg stamp: its version plus a hash of `ffmpeg -buildconf`, restricted
/// to path-safe characters.
pub fn ffmpeg_version() -> String {
    tool_stamp("ffmpeg")
}

/// The ffprobe stamp: its version plus a hash of `ffprobe -buildconf`. Templates
/// probe through `nile`, but the media key tracks the pair so a split install
/// invalidates the encode.
pub fn ffprobe_version() -> String {
    tool_stamp("ffprobe")
}

/// A tool stamp from explicit version/buildconf inputs; the real
/// [`ffmpeg_version`]/[`ffprobe_version`] read them from the binaries. The
/// buildconf hash catches a same-version rebuild with different encoders or
/// libraries.
pub fn tool_stamp_from(version: &str, buildconf: &str) -> String {
    let safe = sanitize_version(version);
    format!("{safe}-{:016x}", fnv1a(buildconf.as_bytes()))
}

fn tool_stamp(tool: &str) -> String {
    tool_stamp_from(&tool_version(tool), &tool_buildconf(tool))
}

fn tool_version(tool: &str) -> String {
    let out = Command::new(tool).arg("-version").output();
    let text = out
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    text.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(2))
        .unwrap_or("unknown")
        .to_string()
}

fn tool_buildconf(tool: &str) -> String {
    let out = Command::new(tool).arg("-buildconf").output();
    out.ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn sanitize_version(version: &str) -> String {
    let safe: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(24)
        .collect();
    if safe.is_empty() {
        "unknown".to_string()
    } else {
        safe
    }
}
