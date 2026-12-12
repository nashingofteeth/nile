//! Unit tests for the project module, split by the area under test.
//!
//! Fixtures live here; each child file reaches them and the module under
//! test through `use super::*`.

use super::*;
use crate::Clip;
use crate::annotation::ClipPoint;
use crate::annotation::{Anchor, AnnotationKind, SourceRef};
use crate::edit::{self, EditError, History};
use crate::expect::Expectation;
use crate::group::MediaPart;
use crate::jobs::ExportPreset;
use crate::media::{RawFormat, RawStream};
use crate::provenance::Provenance;
use crate::time::{Seconds, secs_f64};
use crate::timeline::{
    Effect, Gap, Segment, Track, TrackKind, Transition, TransitionKind, TransitionSource,
};

fn probe_report(duration: &str, w: u32, h: u32, rate: &str, audio: bool) -> RawProbe {
    let mut streams = vec![RawStream {
        index: 0,
        codec_type: Some("video".into()),
        codec_name: Some("h264".into()),
        width: Some(w),
        height: Some(h),
        r_frame_rate: Some(rate.into()),
        pix_fmt: Some("yuv420p".into()),
        ..Default::default()
    }];
    if audio {
        streams.push(RawStream {
            index: 1,
            codec_type: Some("audio".into()),
            codec_name: Some("aac".into()),
            sample_rate: Some("48000".into()),
            channels: Some(2),
            channel_layout: Some("stereo".into()),
            ..Default::default()
        });
    }
    RawProbe {
        streams,
        format: RawFormat {
            format_name: "mp4".into(),
            duration: Some(duration.into()),
            ..Default::default()
        },
    }
}

fn sample_project() -> Project {
    let mut p = Project::new();
    let (a0, _) = p
        .add_asset("a.mp4".into(), probe_report("10", 1920, 1080, "30/1", true))
        .expect("asset");
    let (a1, _) = p
        .add_asset(
            "b.mp4".into(),
            probe_report("8", 1280, 720, "30000/1001", false),
        )
        .expect("asset");
    // [0..2) a.mp4 src 0..2 · [2..5) b.mp4 src 2..5
    let mut h = History::default();
    let batch = edit::paste_ripple(
        &p,
        &Segment::Clip(Clip {
            id: 0,
            asset: a0,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        0.0,
    )
    .unwrap();
    h.apply(&mut p, batch, 0).unwrap();
    let batch = edit::paste_ripple(
        &p,
        &Segment::Clip(Clip {
            id: 0,
            asset: a1,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(5),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        2.0,
    )
    .unwrap();
    println!("second batch: {batch:?}");
    h.apply(&mut p, batch, 0).unwrap();
    p
}

/// An audio track holding one clip of `asset` under `id`. `sample_project`
/// pools a/v asset #1, so it can sit on either track kind.
fn audio_track_clip(id: u32) -> Track {
    Track {
        kind: TrackKind::Audio,
        muted: false,
        segments: vec![Segment::Clip(Clip {
            id,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })],
    }
}

fn provenance() -> Provenance {
    Provenance {
        actor: crate::Actor::Human,
        at: 0,
    }
}

mod annotation;
mod asset;
mod audio_source;
mod diff;
mod group;
mod id;
mod io;
mod preset;
mod sequence;
mod validate;
