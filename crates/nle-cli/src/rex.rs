//! The Rex split-pane launcher: a thin wrapper over `rex split` / `rex block`.
//!
//! nile keeps the mpv IPC socket and all playback control. Rex only supplies a
//! terminal pane for mpv's kitty-graphics output, so this module knows nothing
//! about the model, the TUI or mpv commands.

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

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

/// A successfully split pane plus the `rex split --wait` client.
pub(crate) struct RexPane {
    pub block_id: String,
    pub client: Child,
    /// The pane client's stderr tail, kept for a startup error.
    pub stderr: Arc<Mutex<String>>,
}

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
        let mut text = String::new();
        let _ = child_stderr.read_to_string(&mut text);
        if let Ok(mut tail) = captured.lock() {
            *tail = tail_of(&text, 4096, usize::MAX);
        }
    });

    let mut stdout = child.stdout.take().expect("stdout was piped");
    let block_id = parse_block_id(&mut stdout)?;
    // `--wait` keeps stdout open until mpv exits; drain it so a future Rex
    // write can never block on a full pipe.
    std::thread::spawn(move || {
        let mut stdout = stdout;
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    });
    Ok(RexPane {
        block_id,
        client: child,
        stderr,
    })
}

fn parse_block_id(stdout: impl Read) -> Result<String, RexError> {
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
pub(crate) fn close(block_id: &str) {
    let _ = Command::new("rex")
        .args(["block", "close", block_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
        assert_eq!(parse_block_id(&json[..]).unwrap(), "b7");
        assert!(matches!(
            parse_block_id(&b"{}"[..]),
            Err(RexError::Output(_))
        ));
        assert!(matches!(
            parse_block_id(&br#"{"block_ids":[]}"#[..]),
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
