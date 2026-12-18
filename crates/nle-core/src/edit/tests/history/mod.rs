//! History tests, split by topic: the sidecar, the stacks themselves,
//! media-pool changes, and annotation changes.
//!
//! `save`/`load` and `SEQ` are shared by more than one file, so they live
//! here; each child reaches them through `use super::*`.

use std::path::Path;

use super::*;
use crate::time::Seconds;
use crate::timeline::{Clip, Rgb, Segment, TransitionKind};

/// The fixture project's single sequence.
const SEQ: u32 = 1;

fn save(history: &History, path: &Path) {
    Histories::from_history(SEQ, history.clone())
        .save(path)
        .unwrap();
}

fn load(path: &Path) -> History {
    Histories::load(path)
        .unwrap()
        .get(SEQ)
        .expect("sequence stack")
        .clone()
}

mod annotations;
mod assets;
mod edits;
mod log;
mod sequence_markers;
mod sidecar;
