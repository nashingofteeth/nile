//! `nile edit`: the interactive TUI launcher and its `--dump` path.

use super::*;

/// The largest dump grid we will allocate: generous for any terminal-sized
/// diagnostic, while refusing argv like `--dump-size 65535x65535` before
/// ratatui's `TestBackend` requests hundreds of gigabytes.
const MAX_DUMP_CELLS: u64 = 1_000_000;

fn parse_dump_size(s: &str) -> Result<(u16, u16)> {
    let bad = || anyhow::anyhow!("invalid --dump-size {s:?} (expected WxH, e.g. 100x30)");
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let w: u16 = w.trim().parse().map_err(|_| bad())?;
    let h: u16 = h.trim().parse().map_err(|_| bad())?;
    if w == 0 || h == 0 {
        bail!("--dump-size needs non-zero width and height (got {w}x{h})");
    }
    let cells = u64::from(w) * u64::from(h);
    if cells > MAX_DUMP_CELLS {
        bail!(
            "--dump-size {w}x{h} is too large ({} cells, limit {MAX_DUMP_CELLS})",
            cells
        );
    }
    Ok((w, h))
}

pub(crate) fn cmd_edit(
    project_path: &Path,
    dump: bool,
    dump_size: &str,
    dump_keys: &str,
    monitor_pane: bool,
    no_stream: bool,
) -> Result<()> {
    // `--dump`: render once and print the state + grid, no monitor needed —
    // the diagnostic path (a rendering or placement question needs no mpv).
    if dump {
        let project = Project::load(project_path)?;
        let (w, h) = parse_dump_size(dump_size)?;
        print!(
            "{}",
            tui::dump(project, project_path.to_path_buf(), (w, h), dump_keys)?
        );
        return Ok(());
    }
    // ratatui panics when it cannot take the terminal (`nile edit > log`,
    // ssh without -t); refuse first so the CLI keeps its 0/1/2 exit contract.
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!(
            "nile edit needs a terminal (stdin/stdout is not a TTY); \
             `nile edit --dump` works without one"
        );
    }
    // Attach to `nile serve` when its socket is live; otherwise load the file.
    let session = crate::session::Session::open(project_path)?;
    // The monitor plays the composite, so any video track with picture
    // material — a clip or a rendered text — counts.
    if !has_timeline_material(session.project()) {
        bail!("timeline is empty — add clips or text first (the monitor needs content)");
    }
    let media_title = format!(
        "nile — {}",
        project_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| project_path.display().to_string())
    );
    // Take the session lock before opening the pane: a refused second TUI
    // must not flash a monitor pane it is about to abandon.
    let lock = tui::lock_live_tui(&session)?;
    let title = format!("nile monitor — {}", project_path.display());
    let mode = crate::rex::resolve(monitor_pane).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let player = match mode {
        crate::rex::MonitorMode::Window => mpv::MpvPlayer::spawn(&title, &media_title)?,
        crate::rex::MonitorMode::RexPane { anchor } => {
            let cwd = std::env::current_dir().context("current directory")?;
            mpv::MpvPlayer::spawn_in_rex_pane(&anchor, &title, &media_title, &cwd)?
        }
    };
    player.observe()?;
    // The TUI builds the monitor's EDL off-thread (proxy renders can be
    // seconds), so it appears immediately with progress instead of hanging
    // here before the terminal is initialized.
    tui::run(session, player, lock, !no_stream)?;
    Ok(())
}

/// Does any unmuted-or-not video track hold picture material (a clip or a
/// rendered text)? A text-only timeline is valid content for the monitor.
pub(crate) fn has_timeline_material(project: &nle_core::Project) -> bool {
    project.timeline.video_tracks().any(|t| {
        t.segments
            .iter()
            .any(|s| matches!(s, Segment::Clip(_) | Segment::Text(_)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::time::Seconds;
    use nle_core::timeline::{TextSegment, TextStyle};

    fn text_project() -> nle_core::Project {
        let mut p = nle_core::Project::new();
        p.fps = Some(Seconds::from_integer(30));
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Text(TextSegment {
            id: 1,
            duration: Seconds::from_integer(1),
            text: "Title".into(),
            style: TextStyle::default(),
        })];
        p
    }

    #[test]
    fn edit_launcher_accepts_a_text_only_timeline() {
        assert!(!has_timeline_material(&nle_core::Project::new()));
        assert!(has_timeline_material(&text_project()));
    }
}
