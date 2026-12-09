//! `nile edit`: the interactive TUI launcher and its `--dump` path.

use super::*;

pub(crate) fn cmd_edit(
    project_path: &Path,
    dump: bool,
    dump_size: &str,
    dump_keys: &str,
    monitor_pane: bool,
    no_monitor_pane: bool,
    no_stream: bool,
) -> Result<()> {
    // `--dump`: render once and print the state + grid, no monitor needed —
    // the diagnostic path (a rendering or placement question needs no mpv).
    if dump {
        let project = Project::load(project_path)?;
        let (w, h) = dump_size
            .split_once(['x', 'X'])
            .map_or((100, 30), |(w, h)| {
                (
                    w.trim().parse().unwrap_or(100),
                    h.trim().parse().unwrap_or(30),
                )
            });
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
    // The monitor plays the composite, so any video track with a clip counts.
    let has_clip = session
        .project()
        .timeline
        .video_tracks()
        .any(|t| t.segments.iter().any(|s| matches!(s, Segment::Clip(_))));
    if !has_clip {
        bail!("timeline is empty — add clips first (the monitor needs content)");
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
    let mode = crate::rex::resolve(monitor_pane, no_monitor_pane)
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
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
