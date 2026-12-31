//! `nile-mcp`: a separate thin MCP bridge over a running nile server.
//!
//! Unlike the in-process `nile mcp` editor adapter, this binary is a client of
//! the wire protocol: it connects to the live `nile serve` Unix socket, takes
//! no project lock, and never opens or writes `nile.json`/`.nile/`. It exposes
//! nile's review model read-only on MCP stdio so an agent can inspect the
//! timeline, proposals/evidence, bounded perception and deterministic checks
//! without becoming another writer.

mod bridge;
mod stdio;
mod tools;

use std::io::{self, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use nle_protocol::Client;

/// Default read deadline for one server call. `NILE_MCP_READ_TIMEOUT_MS`
/// shortens it for tests and unusual harnesses.
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Default write deadline for sending one call to the server. A server or
/// proxy that stops draining the socket must fail the write, not wedge the
/// bridge forever; `NILE_MCP_WRITE_TIMEOUT_MS` overrides it.
const DEFAULT_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

const USAGE: &str = "\
nile-mcp — a thin read-only MCP bridge over a running `nile serve`

Usage:
  nile-mcp [--project FILE]

Options:
  -p, --project <FILE>  Project file used to locate the live server socket
                        (default: nile.json)
  -h, --help            Print this help
  -V, --version         Print the version

Start a server first (`nile serve --project FILE` in the project directory);
nile-mcp attaches to its socket and exposes review/perception tools on stdio.
It never takes serve.lock, edits the project, applies intents or starts jobs.
";

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let project = parse_args(std::env::args().skip(1))?;
    let Some(project) = project else {
        return Ok(());
    };
    let socket = nle_store::state::session_socket_path(&project);
    let stream = UnixStream::connect(&socket).with_context(|| {
        format!(
            "cannot reach a running nile server for {} at {} (start `nile serve --project {}`)",
            project.display(),
            socket.display(),
            project.display()
        )
    })?;
    let reader = stream.try_clone().context("clone the nile socket")?;
    reader
        .set_read_timeout(Some(read_timeout()))
        .context("set the nile socket read timeout")?;
    stream
        .set_write_timeout(Some(write_timeout()))
        .context("set the nile socket write timeout")?;
    let mut client = Client::new(BufReader::new(reader), stream);
    let hello = client.hello().map_err(anyhow::Error::msg)?;
    let _ = client.drain_buffered_events();
    bridge::check_server(&hello)?;
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdio::FrameDeadline::new(
        stdio::StdinPump::spawn()?,
        stdio::PARTIAL_FRAME_DEADLINE,
        stdio::FRAME_POLL,
    ));
    let mut bridge = bridge::Bridge::new(client, stdout.lock());
    bridge.serve(&mut reader).context("serve MCP on stdio")
}

fn read_timeout() -> Duration {
    timeout_from_env("NILE_MCP_READ_TIMEOUT_MS", DEFAULT_READ_TIMEOUT)
}

fn write_timeout() -> Duration {
    timeout_from_env("NILE_MCP_WRITE_TIMEOUT_MS", DEFAULT_WRITE_TIMEOUT)
}

fn timeout_from_env(name: &str, default: Duration) -> Duration {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|millis| *millis > 0)
        .map(Duration::from_millis)
        .unwrap_or(default)
}

/// Return `Ok(None)` after printing `--help`/`--version`.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<PathBuf>> {
    let mut project = PathBuf::from("nile.json");
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("nile-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-p" | "--project" => {
                let value = args
                    .next()
                    .with_context(|| format!("{arg} needs a project file"))?;
                project = PathBuf::from(value);
            }
            other => bail!("unknown argument {other:?} (see --help)"),
        }
    }
    Ok(Some(project))
}
