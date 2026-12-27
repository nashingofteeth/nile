//! Unit tests for the action catalog, split by job: parsing, running,
//! and the register sidecar.

use std::path::{Path, PathBuf};

use super::*;
use crate::edit::{self, EditError, History};
use crate::project::{Project, ProjectError};
use crate::testing::probe_report;
use crate::timeline::{Clip, Gap, MAX_TIMELINE_SECONDS, Track};

mod parse;
mod parse_adjustment;
mod parse_colour;
mod parse_defaults;
mod parse_dip;
mod parse_ease;
mod parse_flags;
mod parse_image_matte;
mod parse_lift;
mod parse_matte;
mod parse_speed;
mod parse_track;
mod parse_trim;
mod register;
mod run;
mod time_ranges;
mod wire;

fn defaults() -> ParseDefaults {
    ParseDefaults {
        at: Some(7.5),
        track: 5,
        clip: Some(42),
    }
}

/// [Gap 1 @0..1] [Clip #1 1..4] [Gap 2 @4..6] [Clip #2 6..8]
fn fixture() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let a = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.video_track_mut().unwrap().segments = vec![
        crate::testing::gap(1),
        crate::testing::clip(1, a, 0, 3),
        crate::testing::gap(2),
        crate::testing::clip(2, a, 0, 2),
    ];
    p
}

fn run(p: &mut Project, reg: &mut Option<Register>, a: &Action) -> Result<Outcome, EditError> {
    let mut h = History::default();
    run_action(p, &mut h, reg, a, 0.0)
}
