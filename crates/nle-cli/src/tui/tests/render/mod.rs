//! Render tests, split by the panel or concern under test.
//!
//! Fixtures come from `tui/tests/mod.rs`; each child reaches them and the
//! modules under test through `use super::*`.

use super::super::keys::extend::plan_for_armed;
use super::super::keys::fx::form_for_effect;
use super::super::keys::handle_key;
use super::super::motion::marker_col;
use super::super::panels::fx::render_transition_form;
use super::super::panels::info::render_info;
use super::super::panels::pool::{asset_metadata, render_pool, render_pool_strip};
use super::super::panels::timeline::{render_timeline, track_parts, track_window_rows};
use super::super::panels::{hints_for, panel_heights, render};
use super::*;
use crate::filmstrip::{FILMSTRIP_COLS, FILMSTRIP_ROWS, Filmstrip, FilmstripKey};
use crate::thumbnails::Thumbnail;
use crate::waveform::Waveform;
use nle_core::edit;
use nle_core::time::Seconds;
use nle_core::timeline::Effect;
use nle_core::{Armed, Document, Project, track_label};
use ratatui::layout::Rect;
use ratatui::style::Color;

/// The full captured grid of a TestBackend buffer, for AGENTS.48 failures.
fn grid(buf: &ratatui::buffer::Buffer) -> String {
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' '))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

mod dump;
mod filmstrip;
mod fx;
mod hints;
mod info;
mod layout;
mod pool;
mod timeline;
mod timeline_modes;
mod waveform;
