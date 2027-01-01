//! The CLI's command implementations, split by what they touch. `main.rs`
//! keeps the clap surface and the dispatch; every command body lives here so
//! the TUI can call the same work functions.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use nle_core::{
    Action, Asset, Target, TrackKind, format_seconds, frame_of, parse_signed_time, secs_f64,
};

use crate::session::{Session, playhead};
use crate::{edit_message, log, say, say_err};

pub(crate) mod action;
pub(crate) mod analysis;
pub(crate) mod check;
pub(crate) mod detect;
pub(crate) mod export;
pub(crate) mod export_otio;
pub(crate) mod frames;
pub(crate) mod history;
pub(crate) mod import;
pub(crate) mod intent;
pub(crate) mod job;
pub(crate) mod media;
pub(crate) mod project;
pub(crate) mod schedule;
pub(crate) mod sheet;
pub(crate) mod skill;
pub(crate) mod still;
pub(crate) mod transcribe;
pub(crate) mod transcript;

/// A private sibling temp directory and the image path inside it, keeping
/// `out`'s extension so ffmpeg infers the right encoder. The directory is
/// 0700 and randomly named, so a planted symlink in the parent cannot be
/// followed; dropping the directory removes a failed render. Callers rename
/// the finished image over `out` so the target itself is replaced, not
/// written through.
pub(crate) fn image_temp(out: &Path) -> Result<(tempfile::TempDir, PathBuf)> {
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let dir = tempfile::Builder::new()
        .prefix(".nile-image-")
        .tempdir_in(parent)
        .with_context(|| format!("creating a temp directory beside {}", out.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("securing a temp directory beside {}", out.display()))?;
    }
    let mut name = std::ffi::OsString::from("image");
    if let Some(extension) = out.extension() {
        name.push(".");
        name.push(extension);
    }
    let image = dir.path().join(name);
    Ok((dir, image))
}

/// A CLI time: seconds or timecode, optionally negative (an extend target
/// can reach back past time 0).
pub(crate) fn cli_time(s: &str) -> Result<f64, String> {
    parse_signed_time(s)
        .map(|t| *t.numer() as f64 / *t.denom() as f64)
        .map_err(|e| format!("invalid time {s:?} ({e})"))
}

/// A 1-based CLI index (`--track N`, `nile track rm N`) → 0-based model
/// index. Track numbers are 1-based everywhere, matching `v1`/`a1`.
pub(crate) fn cli_index(n: usize, what: &str) -> Result<usize, String> {
    nle_core::TrackNo::from_one_based(n, what).map(nle_core::TrackNo::index)
}

/// Run one catalog action against the project file: load, apply through
/// the undo history, persist project + sidecar + register. A CLI edit is
/// undoable (`nile undo`) exactly like a TUI edit — same executor, same
/// history.
pub(crate) fn run_cli_action(project_path: &Path, action: &Action) -> Result<()> {
    let mut session = Session::load(project_path)?;
    // The edit is "made from" its own position when it names one; otherwise
    // it is made from the stored cursor, so undoing it returns there (the TUI
    // passes its live playhead instead — its session state). A clip/segment
    // addressee has no time of its own, so it uses the cursor too.
    let stored = secs_f64(&session.project().playhead);
    let from = match action {
        Action::TrimIn { at, .. }
        | Action::TrimOut { at, .. }
        | Action::Split { at, .. }
        | Action::SplitAll { at }
        | Action::InsertGap { at, .. }
        | Action::Paste { at, .. }
        | Action::PasteRange { at, .. }
        | Action::Transition { at, .. } => *at,
        Action::ReplaceRange { start, .. } => *start,
        Action::AddText { at, .. } | Action::AddAdjustment { at, .. } => *at,
        Action::Delete { target, .. }
        | Action::Yank { target, .. }
        | Action::SetText { target, .. } => match target {
            Target::At(t) => *t,
            _ => stored,
        },
        _ => stored,
    };
    // One-shot CLI actions use the same base-video anchor policy as serve/TUI:
    // a normal edit follows the media frame and a ripple delete lands on the
    // seam.
    let (current, track, anchor) = {
        let project = session.project();
        let current = secs_f64(&project.playhead);
        let track = project
            .timeline
            .tracks
            .iter()
            .position(|track| track.kind == TrackKind::Video)
            .unwrap_or(0);
        (
            current,
            track,
            playhead::edit_anchor(project, current, track),
        )
    };
    let outcome = session
        .apply_action(action, from)
        .map_err(|e| anyhow::Error::msg(edit_message(&e)))?;
    // Store where the playhead landed, so the next command and the TUI open on
    // it — a length-changing edit must not leave the cursor past the new end.
    if let Some(at) = playhead::land(session.project(), current, track, anchor, action, &outcome) {
        session.set_playhead(at);
    }
    session.persist()?;
    log::line(&format!("action {}", outcome.desc));
    let landed = frame_of(
        session.project().fps.as_ref(),
        secs_f64(&session.project().playhead),
    );
    match outcome.playhead {
        Some(_) => say!("✓ {} (playhead f{landed})", outcome.desc),
        None => say!("✓ {}", outcome.desc),
    }
    Ok(())
}

/// What a work function produced: warnings for stderr (or the log) and
/// the summary line the caller shows. Keeps the TUI free of stray prints
/// — a `say!` would draw over the terminal UI.
pub(crate) struct CommandReport {
    pub(crate) warnings: Vec<String>,
    pub(crate) summary: String,
}

impl CommandReport {
    pub(crate) fn new(summary: String) -> Self {
        Self {
            warnings: Vec::new(),
            summary,
        }
    }

    pub(crate) fn warn(&mut self, msg: String) {
        self.warnings.push(msg);
    }

    /// The CLI's rendering: warnings on stderr, summary on stdout.
    pub(crate) fn print(&self) {
        for w in &self.warnings {
            say_err!("{w}");
        }
        say!("{}", self.summary);
    }
}

pub(crate) fn asset_summary(a: &Asset) -> String {
    let mut s = if a.is_image() {
        // A still has no source timeline; its clip length is chosen on insert.
        "image".to_string()
    } else {
        match a.duration() {
            Some(d) => format!("{} s", format_seconds(&d)),
            None => "? s".to_string(),
        }
    };
    if let Some((w, h)) = a.video_size() {
        s += &format!(" · {w}×{h}");
    }
    if let Some(fps) = a.fps() {
        s += &format!(" @ {}/{}", fps.numer(), fps.denom());
    }
    s += if a.probe.has_audio() {
        " · audio ✓"
    } else {
        " · no audio"
    };
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_temp_is_private_random_and_dropped() {
        let parent = tempfile::tempdir().expect("parent tempdir");
        let out = parent.path().join("frame.png");
        let (dir, image) = image_temp(&out).expect("image temp");
        let dir_path = dir.path().to_path_buf();
        assert_eq!(
            image.file_name().and_then(|n| n.to_str()),
            Some("image.png")
        );
        assert_eq!(image.parent(), Some(dir_path.as_path()));
        assert!(
            dir_path.starts_with(parent.path()) && dir_path != parent.path(),
            "the temp directory is a sibling under the output's parent"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&dir_path)
                .expect("temp dir metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700, "the temp directory is private");
        }
        let (_second, second_image) = image_temp(&out).expect("second image temp");
        assert_ne!(image, second_image, "temp directories do not share names");
        drop(dir);
        assert!(!dir_path.exists(), "dropping the temp dir removes it");
    }
}
