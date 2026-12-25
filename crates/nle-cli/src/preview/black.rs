use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use nle_core::Seconds;

use super::BLACK_FILE_SECS;

/// Black-gap cache inside the project's state folder.
pub fn black_cache_dir(project_path: &Path) -> PathBuf {
    nle_store::state::cache_dir(project_path).join("black")
}

/// Ensure a silent black clip of `BLACK_FILE_SECS` exists for this
/// geometry and return its path. EDL entries reference it in chunks of at
/// most that length, so one file per WxH+fps serves every sequence in this
/// project's state directory.
pub fn ensure_black_file(
    width: u32,
    height: u32,
    fps: &Seconds,
    project_path: &Path,
) -> Result<PathBuf, std::io::Error> {
    let dir = black_cache_dir(project_path);
    fs::create_dir_all(&dir)?;
    let name = format!(
        "{width}x{height}_{}_{}_{BLACK_FILE_SECS}.mp4",
        fps.numer(),
        fps.denom()
    );
    let path = dir.join(name.clone());
    // A cache hit must be a *complete* file (see the proxy cache): a
    // zero-length one would be served forever.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
        return Ok(path);
    }
    // Write to a temp name (still ending in .mp4 so ffmpeg can infer the
    // muxer), then rename — a crash mid-generate can't leave a half-written
    // file that later loads "successfully".
    let tmp = dir.join(crate::proxy::tmp_file(&name));
    let fps_s = format!("{}/{}", fps.numer(), fps.denom());
    let len_s = BLACK_FILE_SECS.to_string();
    // Captured, not inherited: this runs from the monitor's reload too, and
    // ffmpeg must not paint over the TUI. The reason rides in the error.
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=black:s={width}x{height}:r={fps_s}"),
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            &len_s,
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "40",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
        ])
        .arg("--")
        .arg(nle_ffmpeg::local_path_arg_os(&tmp))
        .output()?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(std::io::Error::other(format!(
            "ffmpeg failed to generate the black gap file: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    fs::rename(&tmp, &path)?;
    Ok(path)
}
