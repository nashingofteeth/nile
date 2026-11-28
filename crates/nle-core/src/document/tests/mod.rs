use super::*;
use std::path::Path;
use crate::action::Action;
use crate::edit::EditError;
use crate::media::{RawFormat, RawProbe, RawStream};
use crate::time::Seconds;
use crate::timeline::{Clip, Segment};

mod editing;
mod persist;
mod sequence;

    fn probe(duration: &str) -> RawProbe {
        RawProbe {
            streams: vec![RawStream {
                index: 0,
                codec_type: Some("video".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..Default::default()
            }],
            format: RawFormat {
                format_name: "mp4".into(),
                duration: Some(duration.into()),
                ..Default::default()
            },
        }
    }

    fn without_revision(p: &Project) -> Project {
        let mut p = p.clone();
        p.revision = 0;
        for sequence in &mut p.sequences {
            sequence.manual_edits = 0;
        }
        p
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
        })];
        id
    }
