use super::*;
use crate::action::Action;
use crate::edit::EditError;
use crate::testing::{probe_video, without_revision};
use crate::time::Seconds;
use crate::timeline::{Clip, Segment};
use std::path::Path;

mod editing;
mod evidence;
mod intent;
mod invariant_cases;
mod invariants;
mod sequence;

fn probe(duration: &str) -> crate::RawProbe {
    probe_video(duration)
}

fn document() -> Document {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe("4"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    Document::new(p)
}

fn second_sequence(doc: &mut Document) -> u32 {
    let id = doc
        .project
        .add_sequence("Second", Some(Seconds::new(30, 1)), None)
        .unwrap();
    doc.select_sequence(id).unwrap();
    doc.project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 2,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    id
}
