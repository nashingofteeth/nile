//! The Rex split-pane launcher: a thin wrapper over `rex split` / `rex block`.
//!
//! nile keeps the mpv IPC socket and all playback control. Rex only supplies a
//! terminal pane for mpv's kitty-graphics output, so this module knows nothing
//! about the model, the TUI or mpv commands.

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use thiserror::Error;

/// The pane takes this share of the split.
pub(crate) const PANE_RATIO: u8 = 40;
/// The label Rex shows for the monitor pane.
pub(crate) const PANE_LABEL: &str = "nile monitor";

#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum RexError {
    #[error(
        "`--monitor-pane` needs macOS: the monitor renders in the terminal with the kitty graphics protocol"
    )]
    Unsupported,
    #[error(
        "`--monitor-pane` must run inside a Rex pane (REX_BLOCK is not set); run `nile edit` in Rex or omit the flag"
    )]
    NoAnchor,
    #[error("`--monitor-pane` needs the `rex` CLI on PATH")]
    NotFound,
    #[error("could not open the monitor pane: {0}")]
    Split(String),
    #[error("could not read the pane's creation JSON: {0}")]
    Output(String),
    #[error("the monitor pane did not report a block within 10 s; pane output:\n{0}")]
    Timeout(String),
}

/// The monitor transport selected by `--monitor-pane`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MonitorMode {
    Window,
    RexPane { anchor: String },
}

/// Decide the mode without running Rex. `requested` false always wins; the
/// platform and `REX_BLOCK` checks are the runtime gate.
pub(crate) fn resolve(requested: bool) -> Result<MonitorMode, RexError> {
    mode_for(
        requested,
        cfg!(target_os = "macos"),
        std::env::var("REX_BLOCK").ok().as_deref(),
    )
}

fn mode_for(requested: bool, macos: bool, anchor: Option<&str>) -> Result<MonitorMode, RexError> {
    if !requested {
        return Ok(MonitorMode::Window);
    }
    if !macos {
        return Err(RexError::Unsupported);
    }
    let Some(anchor) = anchor.filter(|anchor| !anchor.is_empty()) else {
        return Err(RexError::NoAnchor);
    };
    Ok(MonitorMode::RexPane {
        anchor: anchor.to_string(),
    })
}

/// The box the split above `anchor` will get, in both pixels and cells. Rex
/// starts the pane's PTY at 80x24 and reports no pixel size, so mpv would draw
/// a 320x240 image in the corner. Ask the anchor for the window metrics
/// *before* splitting and hand mpv the computed pane box. The kitty relay also
/// needs the cell grid so it can scale a reduced image back over the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneBox {
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
}

pub(crate) fn pane_pixels(anchor: &str) -> Option<PaneBox> {
    let output = Command::new("rex")
        .args(["block", "call", "size", "-b", anchor])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: Value = serde_json::from_slice(&output.stdout).ok()?;
    let columns = u32::try_from(value.get("columns")?.as_u64()?).ok()?;
    let rows = u32::try_from(value.get("rows")?.as_u64()?).ok()?;
    let cell_width = u32::try_from(value.get("cell_width_px")?.as_u64()?).ok()?;
    let cell_height = u32::try_from(value.get("cell_height_px")?.as_u64()?).ok()?;
    Some(pane_box_for(
        columns,
        rows,
        cell_width,
        cell_height,
        PANE_RATIO,
    ))
}

/// Split `rows` by the pane ratio. Floor, then reserve two rows: the divider
/// and the Retina cell rounding mean the new pane is at least a row shorter
/// than the naive split, and the relay's 2x placement doubles any overestimate.
/// Without the margin the frame is clipped at the bottom.
fn pane_box_for(columns: u32, rows: u32, cell_width: u32, cell_height: u32, ratio: u8) -> PaneBox {
    let pane_rows = ((rows * u32::from(ratio)) / 100).saturating_sub(2).max(1);
    PaneBox {
        width: columns * cell_width,
        height: pane_rows * cell_height,
        columns,
        rows: pane_rows,
    }
}

/// A successfully split pane plus the `rex split --wait` client.
#[derive(Debug)]
pub(crate) struct RexPane {
    pub block_id: String,
    pub client: Child,
    /// The pane client's stderr tail, kept for a startup error.
    pub stderr: Arc<Mutex<String>>,
}

/// The default wait for the pane's creation JSON.
const SPLIT_TIMEOUT: Duration = Duration::from_secs(10);

/// Split `anchor` above the current pane and run `command` there.
pub(crate) fn split_above(
    anchor: &str,
    cwd: &Path,
    command: &[String],
) -> Result<RexPane, RexError> {
    split_with(Path::new("rex"), anchor, cwd, command)
}

fn split_with(
    rex_bin: &Path,
    anchor: &str,
    cwd: &Path,
    command: &[String],
) -> Result<RexPane, RexError> {
    split_with_timeout(rex_bin, anchor, cwd, command, SPLIT_TIMEOUT)
}

fn split_with_timeout(
    rex_bin: &Path,
    anchor: &str,
    cwd: &Path,
    command: &[String],
    timeout: Duration,
) -> Result<RexPane, RexError> {
    let argv = split_argv(anchor, cwd, command);
    let mut child = Command::new(rex_bin)
        .args(&argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => RexError::NotFound,
            _ => RexError::Split(e.to_string()),
        })?;

    let stderr = Arc::new(Mutex::new(String::new()));
    let mut child_stderr = child.stderr.take().expect("stderr was piped");
    let captured = Arc::clone(&stderr);
    std::thread::spawn(move || {
        let text = drain_tail(&mut child_stderr, 4096);
        if let Ok(mut tail) = captured.lock() {
            *tail = text;
        }
    });

    let mut stdout = child.stdout.take().expect("stdout was piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = parse_block_id(&mut stdout);
        let _ = tx.send(result);
        // `--wait` keeps stdout open until mpv exits; keep draining even
        // after a parse failure so a future Rex write cannot block.
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    });

    let block_id = match rx.recv_timeout(timeout) {
        Ok(Ok(block_id)) => block_id,
        Ok(Err(e)) => {
            let _ = child.kill();
            let _ = child.wait();
            std::thread::sleep(Duration::from_millis(30));
            return Err(RexError::Split(with_tail(
                e.to_string(),
                stderr
                    .lock()
                    .ok()
                    .map(|tail| tail.clone())
                    .unwrap_or_default(),
            )));
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            std::thread::sleep(Duration::from_millis(30));
            let tail = stderr
                .lock()
                .ok()
                .map(|tail| tail.clone())
                .unwrap_or_default();
            return Err(RexError::Timeout(tail));
        }
    };
    Ok(RexPane {
        block_id,
        client: child,
        stderr,
    })
}

fn with_tail(message: String, tail: String) -> String {
    let tail = tail.trim();
    if tail.is_empty() {
        message
    } else {
        format!("{message}; rex: {tail}")
    }
}

/// Drain a pipe but keep only its last `max` bytes; a chatty child cannot
/// grow nile's memory without bound.
fn drain_tail(reader: &mut impl Read, max: usize) -> String {
    let mut kept: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                kept.extend_from_slice(&chunk[..n]);
                if kept.len() > max {
                    let excess = kept.len() - max;
                    kept.drain(..excess);
                }
            }
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

fn parse_block_id(stdout: &mut impl Read) -> Result<String, RexError> {
    let mut stream =
        serde_json::Deserializer::from_reader(BufReader::new(stdout)).into_iter::<Value>();
    let value = stream
        .next()
        .and_then(|value| value.ok())
        .ok_or_else(|| RexError::Output("no creation object".to_string()))?;
    value
        .get("block_ids")
        .and_then(Value::as_array)
        .and_then(|ids| ids.first())
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| RexError::Output("creation object has no block_ids[0]".to_string()))
}

fn split_argv(anchor: &str, cwd: &Path, command: &[String]) -> Vec<String> {
    let mut argv = vec![
        "split".to_string(),
        "-b".to_string(),
        anchor.to_string(),
        "--split=above".to_string(),
        "--ratio".to_string(),
        PANE_RATIO.to_string(),
        "--focus=false".to_string(),
        "--keep-open".to_string(),
        "--shell=none".to_string(),
        "--wait".to_string(),
        "--json".to_string(),
        "--label".to_string(),
        PANE_LABEL.to_string(),
        "-c".to_string(),
        cwd.display().to_string(),
        "--".to_string(),
    ];
    argv.extend(command.iter().cloned());
    argv
}

/// Close a pane. A pane the user already closed is success.
pub(crate) fn close(block_id: &str) -> Result<(), RexError> {
    let output = Command::new("rex")
        .args(["block", "close", block_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => RexError::NotFound,
            _ => RexError::Split(e.to_string()),
        })?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    close_status(output.status.success(), &stderr)
}

fn close_status(success: bool, stderr: &str) -> Result<(), RexError> {
    if success {
        return Ok(());
    }
    let lower = stderr.to_lowercase();
    if lower.contains("not found")
        || lower.contains("unknown block")
        || lower.contains("no such block")
    {
        return Ok(());
    }
    Err(RexError::Split(with_tail(
        "could not close the monitor pane".to_string(),
        stderr.to_string(),
    )))
}

/// The last `lines` lines of the pane's screen text, best effort.
pub(crate) fn screen_tail(block_id: &str, lines: usize) -> Option<String> {
    let output = Command::new("rex")
        .args([
            "block",
            "call",
            "format",
            "-b",
            block_id,
            r#"{"format":"text","trim":true}"#,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value: Value = serde_json::from_slice(&output.stdout).ok()?;
    let content = value.get("content")?.as_str()?;
    Some(tail_of(content, usize::MAX, lines))
}

fn tail_of(text: &str, max_bytes: usize, count: usize) -> String {
    let text = if text.len() > max_bytes {
        let mut start = text.len() - max_bytes;
        while start < text.len() && !text.is_char_boundary(start) {
            start += 1;
        }
        &text[start..]
    } else {
        text
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(count.max(1));
    lines[start..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_argv_places_the_pane_above_without_focus() {
        let command = vec!["mpv".into(), "--vo=kitty".into()];
        let argv = split_argv("abc", Path::new("/work"), &command);
        assert_eq!(
            argv,
            vec![
                "split",
                "-b",
                "abc",
                "--split=above",
                "--ratio",
                "40",
                "--focus=false",
                "--keep-open",
                "--shell=none",
                "--wait",
                "--json",
                "--label",
                "nile monitor",
                "-c",
                "/work",
                "--",
                "mpv",
                "--vo=kitty",
            ]
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
        );
    }

    #[test]
    fn parses_the_block_id_from_pretty_multiline_json() {
        let json = b"{\n  \"block_ids\": [\"b7\"]\n}\n{\"later\":true}\n";
        assert_eq!(parse_block_id(&mut &json[..]).unwrap(), "b7");
        assert!(matches!(
            parse_block_id(&mut &b"{}"[..]),
            Err(RexError::Output(_))
        ));
        assert!(matches!(
            parse_block_id(&mut &br#"{"block_ids":[]}"#[..]),
            Err(RexError::Output(_))
        ));
    }

    #[test]
    fn mode_for_applies_the_runtime_gate() {
        assert_eq!(
            mode_for(true, true, Some("a")),
            Ok(MonitorMode::RexPane { anchor: "a".into() })
        );
        assert_eq!(mode_for(false, true, Some("a")), Ok(MonitorMode::Window));
        assert!(matches!(
            mode_for(true, false, Some("a")),
            Err(RexError::Unsupported)
        ));
        assert!(matches!(
            mode_for(true, true, None),
            Err(RexError::NoAnchor)
        ));
        assert!(matches!(
            mode_for(true, true, Some("")),
            Err(RexError::NoAnchor)
        ));
    }

    #[test]
    fn pane_pixels_scale_the_anchor_by_the_ratio() {
        // A 134x77 window at 17x36 cells; the pane takes 40%, less the two
        // rows reserved so the 2x placement cannot clip at the bottom.
        assert_eq!(
            pane_box_for(134, 77, 17, 36, 40),
            PaneBox {
                width: 2278,
                height: 28 * 36,
                columns: 134,
                rows: 28,
            }
        );
        assert_eq!(
            pane_box_for(100, 55, 10, 20, 40),
            PaneBox {
                width: 1000,
                height: 20 * 20,
                columns: 100,
                rows: 20,
            }
        );
        // Degenerate input still yields a drawable row.
        assert_eq!(
            pane_box_for(10, 1, 8, 16, 40),
            PaneBox {
                width: 80,
                height: 16,
                columns: 10,
                rows: 1,
            }
        );
    }

    #[test]
    fn screen_tail_takes_the_last_lines() {
        assert_eq!(tail_of("a\nb\nc\n", usize::MAX, 1), "c");
        assert_eq!(tail_of("a\nb\nc\n", usize::MAX, 2), "b\nc");
    }

    #[test]
    fn a_long_stderr_tail_is_capped() {
        let text = "x".repeat(20);
        assert_eq!(tail_of(&text, 10, 1).chars().count(), 10);
    }
}

#[test]
fn close_classifies_not_found_as_success() {
    assert!(close_status(true, "").is_ok());
    assert!(close_status(false, "error: block not found").is_ok());
    assert!(close_status(false, "unknown block b7").is_ok());
    assert!(matches!(
        close_status(false, "permission denied"),
        Err(RexError::Split(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_split_returns_the_block_while_rex_stays_open() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let rex = dir.path().join("rex");
    // `--wait` keeps the child (and its stdout) open after the JSON; parsing
    // the first document must return without waiting for mpv to exit.
    std::fs::write(
        &rex,
        "#!/bin/sh\nprintf '{\"block_ids\":[\"b7\"]}\\n'\nexec sleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&rex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut pane = split_with(&rex, "a", Path::new("."), &[]).expect("split");
    assert_eq!(pane.block_id, "b7");
    assert!(
        pane.client.try_wait().unwrap().is_none(),
        "rex is still open"
    );
    let _ = pane.client.kill();
    let _ = pane.client.wait();
}

#[cfg(unix)]
#[test]
fn a_silent_split_times_out_and_kills_the_client() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let rex = dir.path().join("rex");
    std::fs::write(&rex, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&rex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let started = std::time::Instant::now();
    let err = split_with_timeout(
        &rex,
        "a",
        Path::new("."),
        &[],
        std::time::Duration::from_millis(50),
    )
    .unwrap_err();
    assert!(matches!(err, RexError::Timeout(_)), "{err}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "the timeout must not wait for the child"
    );
}

#[cfg(unix)]
#[test]
fn a_failed_split_reports_stderr() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let rex = dir.path().join("rex");
    std::fs::write(&rex, "#!/bin/sh\necho boom >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&rex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = split_with(&rex, "a", Path::new("."), &[]).unwrap_err();
    assert!(format!("{err}").contains("boom"), "{err}");
}
