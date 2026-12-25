//! History tests, split by topic: the sidecar, the stacks themselves,
//! media-pool changes, and annotation changes.
//!
//! `save`/`load` and `SEQ` are shared by more than one file, so they live
//! here; each child reaches them through `use super::*`.

use super::*;
use crate::time::Seconds;
use crate::timeline::{Clip, Segment};

/// The fixture project's single sequence.
const SEQ: u32 = 1;

fn roundtrip(history: &History) -> History {
    let state = Histories::from_history(SEQ, history.clone()).state();
    let json = serde_json::to_string(&state).expect("serialize history");
    Histories::restore(serde_json::from_str(&json).expect("parse history"))
        .get(SEQ)
        .expect("sequence stack")
        .clone()
}

mod annotations;
mod assets;
mod edits;
mod log;
mod sequence_markers;
