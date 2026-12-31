//! Shared stdio-process helpers for serve protocol tests.

use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use nle_store::ProjectStore;

use super::{P, Sandbox};

/// Wait up to `timeout` for a child to exit without blocking forever.
pub fn wait_for_child(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Seed a project whose `project.show` reply is larger than a pipe buffer.
pub fn large_project(sandbox: &Sandbox, assets: u32) {
    let mut project = nle_core::Project::new();
    project.fps = Some(nle_core::Seconds::from_integer(30));
    let probe = nle_core::testing::Probe::new().duration("4.0").build();
    for i in 0..assets {
        let path = format!("/media/{i:04}-{}.mp4", "x".repeat(160)).into();
        project.add_asset(path, probe.clone()).expect("pool asset");
    }
    project.save(&sandbox.file(P)).expect("save large project");
}

/// Spawn `nile serve --stdio` in `sandbox`, with piped stdin and optionally
/// piped stdout (null otherwise).
pub fn spawn_stdio(sandbox: &Sandbox, stdout_piped: bool) -> Child {
    Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "serve", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(if stdout_piped {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve --stdio")
}
