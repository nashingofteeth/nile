//! Segment-parallel export for the local machine.
//!
//! The timeline is split at cut points and transition midpoints. A chunk that
//! touches a transition renders the whole transition (the graph needs both
//! sides), then trims its output to the chunk's half-open time range. Chunks
//! are encoded independently and cached. The video streams concatenate with a
//! stream copy; chunk audio is PCM and is encoded AAC once in the final mux,
//! which keeps sample boundaries exact.
//!
//! This is deliberately not a portable scheduler: it targets the local CPU
//! and VAAPI setup and reuses the same graph compiler as the single export.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};

use nle_core::state;
use nle_core::time::secs_f64;
use nle_core::timeline::{Segment, Track, Transition};
use nle_core::{AudioSettings, Project, Seconds, Sequence};

use nle_ffmpeg::local_path_arg;
use nle_ffmpeg::trim::run_ffmpeg_opt;
use nle_ffmpeg::{Encoder, ExportSpec, export_range_quiet};

use crate::cmd::export::{ExportOptions, write_report};
use crate::cmd::media::parse_f64;
use crate::log;
use crate::proxy::{self, PruneReport};


mod cache;
mod planner;
mod run;
#[cfg(test)]
mod tests;

pub(crate) use cache::prune_export;
pub(crate) use run::run;
