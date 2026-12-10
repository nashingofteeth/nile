//! Unit tests for the graph compiler, split by the family under test.
//!
//! Fixtures live here; each child file reaches them and the module under
//! test through `use super::*`.

use super::*;
use nle_core::AudioSettings;
use nle_core::VideoSettings;
use nle_core::format_seconds;

use crate::trim::Encoder;
use nle_core::media::{RawFormat, RawProbe, RawStream};
use nle_core::timeline::{
    Clip, CropKey, Ease, Effect, Gap, TrackKind, Transition, TransitionKind, TransitionSource,
    crop_passes,
};

mod audio;
mod compile;
mod effects;
mod effects_audio;
mod export;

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
fn project_with_two_clips() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.video = Some(VideoSettings {
        width: 1920,
        height: 1080,
    });
    let (a0, _) = p
        .add_asset("a.mp4".into(), probe_report("10", 1920, 1080, "30/1", true))
        .expect("asset");
    let (a1, _) = p
        .add_asset(
            "b.mp4".into(),
            probe_report("8", 1280, 720, "30000/1001", false),
        )
        .expect("asset");
    let track = p.timeline.video_track_mut().unwrap();
    track.segments = vec![
        Segment::Clip(Clip {
            id: 1,
            asset: a0,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(10),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
        Segment::Clip(Clip {
            id: 2,
            asset: a1,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(5),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
    ];
    p
}
/// Two video tracks: the base is `project_with_two_clips`'s track
/// (15 s); the upper track ends at 2 s and must be padded to 15 s.
fn project_with_two_video_tracks() -> Project {
    let mut p = project_with_two_clips();
    let a = p.media[0].id; // a.mp4 (has audio)
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip {
            id: 100,
            asset: a,
            asset_in: Seconds::from_integer(1),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
    ];
    p
}
