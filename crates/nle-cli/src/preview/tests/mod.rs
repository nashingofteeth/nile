use super::*;
use nle_core::VideoSettings;
use nle_core::media::{RawFormat, RawProbe, RawStream};
use nle_core::timeline::{Clip as TimelineClip, Gap as TimelineGap, Segment as TimelineSegment};

use super::audio::{AUDIO_PREVIEW_VERSION, audio_hash, audio_hash_for};
use super::composite::{
    Window, WindowKind, composite_spans, composite_steps, composite_windows, step_needs_proxy,
};

mod audio;
mod black;
mod composite;
mod edl;
mod extend;
mod windows;

fn seg_clip(id: u32, ain: i64, aout: i64) -> TimelineSegment {
    TimelineSegment::Clip(TimelineClip {
        id,
        asset: 1,
        asset_in: Seconds::from_integer(ain),
        asset_out: Seconds::from_integer(aout),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })
}
fn probe_report(duration: &str) -> nle_core::RawProbe {
    RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("video".into()),
            codec_name: Some("h264".into()),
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
fn project_with_gap() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let (_a, _) = p
        .add_asset("/media/red.mp4".into(), probe_report("5"))
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        seg_clip(1, 1, 3), // [0..2) src 1..3
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(3),
        }),
        seg_clip(2, 0, 3), // [5..8) src 0..3
    ];
    p
}
// Two video tracks: low holds a 4 s clip; high is gap / 1 s clip / gap.
fn composite_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    let (low, _) = p
        .add_asset("/media/low.mp4".into(), probe_report("10"))
        .expect("asset");
    let (high, _) = p
        .add_asset("/media/high.mp4".into(), probe_report("10"))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![TimelineSegment::Clip(TimelineClip {
        id: 1,
        asset: low,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(4),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
    })];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
        TimelineSegment::Clip(TimelineClip {
            id: 2,
            asset: high,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(1),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    ];
    p
}
