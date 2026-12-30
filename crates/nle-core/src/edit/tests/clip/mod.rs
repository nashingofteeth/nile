//! Clip-operation tests, split by op family. Each child reaches the shared
//! fixtures in `edit/tests/mod.rs` through `use super::*`.

use super::*;
use crate::time::Seconds;
use crate::timeline::{Clip, Gap, Segment, TransitionKind};

fn set_first_clip_id(project: &mut Project, id: u32) {
    if let Segment::Clip(clip) = &mut project.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = id;
    } else {
        panic!("the fixture starts with a clip");
    }
}

mod blend_edge;
mod delete;
mod insert;
mod lift;
mod paste;
mod split;
