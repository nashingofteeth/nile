//! CLI unit tests, split by the command family under test.
//!
//! Shared fixtures and the argv helpers live here; each child reaches them,
//! the crate-root re-exports and `catalog_action` through `use super::*`.

use super::*;

use crate::cmd::detect::{append_spans, snap_fps_for};
use crate::cmd::import::match_asset;
use crate::cmd::project::show_report;
use std::path::Path;

use nle_core::timeline::{Clip, Gap, Segment, TrackKind};
use nle_core::{Action, GapLen, Project, Target};

mod actions;
mod annotation;
mod docs_grammar;
mod grammar;
mod import;
mod project;
mod session_boundary;
mod skill;

/// Parse one argv through clap into the catalog, exactly as `main` does.
///
/// The derived `Cli` enum is large and debug builds put it on the stack; the
/// harness's default test-thread stack is only 2 MiB, while `main` gets the
/// process stack (8 MiB on these targets). Parse on a named thread with the
/// process-sized stack so a growing command does not turn a parser test into
/// a stack overflow.
fn clap_action(argv: &[&str]) -> Action {
    let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_string()).collect();
    std::thread::Builder::new()
        .name("clap-action".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let mut full: Vec<std::ffi::OsString> = vec![std::ffi::OsString::from("nile")];
            full.extend(argv.iter().map(std::ffi::OsString::from));
            let cli =
                Cli::try_parse_from(full.clone()).unwrap_or_else(|e| panic!("clap {argv:?}: {e}"));
            catalog_action(&cli, &full).unwrap_or_else(|e| panic!("{argv:?}: {e}"))
        })
        .expect("spawn clap parse thread")
        .join()
        .expect("clap parse thread panicked")
}
