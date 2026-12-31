//! Shared process helpers for `nile-mcp` integration tests.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::Value;

/// A spawned `nile-mcp` process with piped stdio.
pub struct Mcp {
    pub child: Child,
    pub stdin: Option<ChildStdin>,
    pub stdout: BufReader<ChildStdout>,
}

impl Mcp {
    pub fn spawn(dir: &Path, project: &Path) -> Self {
        Self::spawn_with_timeouts(dir, project, None, None)
    }

    pub fn spawn_with_timeouts(
        dir: &Path,
        project: &Path,
        read_ms: Option<u64>,
        write_ms: Option<u64>,
    ) -> Self {
        let mut child = command(dir, project, read_ms, write_ms)
            .spawn()
            .expect("spawn nile-mcp");
        Self {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().expect("piped stdout")),
            child,
        }
    }

    /// Spawn with stdin from a prepared file (used to deliver a large request
    /// without racing a parent pipe writer against the partial-frame deadline).
    pub fn spawn_with_input(
        dir: &Path,
        project: &Path,
        read_ms: Option<u64>,
        write_ms: Option<u64>,
        input: &Path,
    ) -> Self {
        let file = std::fs::File::open(input).expect("open stdin input");
        let mut child = command(dir, project, read_ms, write_ms)
            .stdin(Stdio::from(file))
            .spawn()
            .expect("spawn nile-mcp");
        Self {
            stdin: None,
            stdout: BufReader::new(child.stdout.take().expect("piped stdout")),
            child,
        }
    }

    pub fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{line}").expect("write");
        stdin.flush().expect("flush");
    }

    pub fn read(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read nile-mcp");
        assert!(n > 0, "nile-mcp closed stdout");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("non-JSON {line:?}: {e}"))
    }

    pub fn request(&mut self, value: Value) -> Value {
        self.send_raw(&value.to_string());
        self.read()
    }

    pub fn finish(mut self) -> std::process::ExitStatus {
        drop(self.stdin.take());
        self.child.wait().expect("wait nile-mcp")
    }
}

fn command(dir: &Path, project: &Path, read_ms: Option<u64>, write_ms: Option<u64>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nile-mcp"));
    command
        .current_dir(dir)
        .arg("--project")
        .arg(project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if let Some(read_ms) = read_ms {
        command.env("NILE_MCP_READ_TIMEOUT_MS", read_ms.to_string());
    }
    if let Some(write_ms) = write_ms {
        command.env("NILE_MCP_WRITE_TIMEOUT_MS", write_ms.to_string());
    }
    command
}
