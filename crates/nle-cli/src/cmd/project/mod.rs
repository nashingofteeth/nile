//! Commands that read or write the project itself: init, add, show, seek,
//! the listings, the cache controls and the TUI launcher.

#[cfg(feature = "tui")]
use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result, bail};

use nle_core::edit;
use nle_core::project::wrong_kind;
use nle_core::time::{parse_signed_time, parse_time};
use nle_core::timeline::{Clip, Segment, TrackKind};
use nle_core::{
    Action, AudioSource, Document, Project, Seconds, TimeMap, VideoSettings, format_seconds,
    frame_of, track_label,
};
use nle_ffmpeg::probe;
use nle_store::state;

use super::asset_summary;
use super::import::{parse_size_arg, validate_import_path};
use super::{cli_index, run_cli_action};
#[cfg(feature = "tui")]
use crate::mpv;
use crate::preview;
use crate::proxy;
#[cfg(feature = "tui")]
use crate::tui;
use crate::{CacheCmd, GroupCmd, SequenceCmd, parse_fps_arg};
use crate::{log, say};

pub(crate) fn secs_f64(t: &Seconds) -> f64 {
    *t.numer() as f64 / *t.denom() as f64
}

mod add;
mod init;
#[cfg(feature = "tui")]
mod launcher;
mod list;
mod migrate;
mod migrate_tx;
mod sequence;
mod show;

#[allow(unused_imports)] // `stage_clip`/preflight are the TUI `:add` path
pub(crate) use add::{cmd_add, paste_would_apply, stage_clip};
pub(crate) use init::{cmd_default, cmd_init, resolve_default_project, save_and_reset_history};
#[cfg(feature = "tui")]
pub(crate) use launcher::cmd_edit;
pub(crate) use list::{cmd_cache, cmd_edl, cmd_media_ls, cmd_track_ls};
pub(crate) use migrate::cmd_project;
#[allow(unused_imports)] // `annotation_anchor_label` is the TUI listing
pub(crate) use sequence::{
    annotation_anchor_label, cmd_annotation_ls, cmd_group, cmd_report, cmd_sequence,
};
#[allow(unused_imports)] // `show_report` is the TUI `:show`
pub(crate) use show::{cmd_seek, cmd_show, show_report};
