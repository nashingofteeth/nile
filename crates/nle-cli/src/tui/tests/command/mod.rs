//! `:cmd` tests, split by command family.
//!
//! Fixtures come from `tui/tests/mod.rs`; each child reaches them through
//! `use super::*`.

use super::super::actions::{persist_and_refresh, select_sequence};
use super::super::jobs::start_job;
use super::super::keys::command::{import_command, parse_defaults, run_command, split_paths};
use super::super::keys::handle_key;
use super::super::open_import_fallback;
use super::*;
use nle_core::expect::CheckResult;
use nle_core::time::Seconds;
use nle_core::{Action, Target};

mod annotation;
mod audio;
mod edit;
mod filmstrip;
mod grammar;
mod import;
mod io;
mod sequence;
mod track;
