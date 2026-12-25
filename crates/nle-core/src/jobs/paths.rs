//! Shared render-temp path spellings and the epoch clock.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The hidden temp path the renderer writes before publishing.
///
/// It keeps the output's extension (ffmpeg picks the muxer from it) and lives
/// beside the output so the publish stays on one filesystem. This spelling and
/// [`copy_path`] (derived from it) are the two the executor and the startup
/// sweep share; a different shape here would make a crash leftover invisible to
/// the sweep.
pub fn partial_path(output: &Path, id: u64) -> PathBuf {
    let name = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out.mp4".to_string());
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, ext),
        _ => (name.as_str(), "mp4"),
    };
    output.with_file_name(format!(".{stem}.job{id}.{ext}"))
}

/// The staging path the link-less publish copies into before its final rename.
///
/// Deriving it from [`partial_path`] keeps both names in the same directory and
/// hidden, so a crash mid-copy leaves a file the startup sweep knows to remove
/// and never a truncated deliverable. The executor and the sweep share this
/// function; a different shape here would strand the staged copy.
pub fn copy_path(output: &Path, id: u64) -> PathBuf {
    let temp = partial_path(output, id);
    let mut name = temp
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".copy");
    temp.with_file_name(name)
}

/// Seconds since the epoch; 0 if the clock is before it (never panics).
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
