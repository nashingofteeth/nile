use super::*;
use nle_core::VideoSettings;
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
        link: None,
    })
}
fn probe_report(duration: &str) -> nle_core::RawProbe {
    nle_core::testing::probe_video(duration)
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
        link: None,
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
            link: None,
        }),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(2),
        }),
    ];
    p
}

#[test]
fn has_material_counts_clips_and_text_but_not_gaps() {
    let mut p = Project::new();
    assert!(!has_material(&p), "a fresh project has nothing to preview");
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    p.timeline.video_track_mut().unwrap().segments = vec![TimelineSegment::Gap(TimelineGap {
        duration: Seconds::from_integer(1),
    })];
    assert!(!has_material(&p), "only gaps is not picture material");
    p.timeline.video_track_mut().unwrap().segments =
        vec![TimelineSegment::Text(nle_core::timeline::TextSegment {
            id: 1,
            duration: Seconds::from_integer(1),
            text: "Title".into(),
            style: Default::default(),
        })];
    assert!(has_material(&p), "a rendered text is picture material");
    p.timeline.video_track_mut().unwrap().segments = vec![TimelineSegment::Transition(
        nle_core::timeline::Transition {
            id: 1,
            dur: Seconds::from_integer(1),
            kind: nle_core::timeline::TransitionKind::Dissolve,
            a: nle_core::timeline::TransitionSource::Black,
            b: nle_core::timeline::TransitionSource::Black,
        },
    )];
    assert!(
        has_material(&p),
        "a transition renders material even alone on the track"
    );
    p.timeline.video_track_mut().unwrap().segments = vec![seg_clip(1, 0, 1)];
    assert!(has_material(&p), "a clip is picture material");

    // Audio-only material still builds a monitor preview (black + sound) once
    // a canvas/fps exists; without settings the preview worker would fail.
    p.timeline.video_track_mut().unwrap().segments = vec![TimelineSegment::Gap(TimelineGap {
        duration: Seconds::from_integer(1),
    })];
    let audio = p.timeline.add_track(nle_core::timeline::TrackKind::Audio);
    p.timeline.tracks[audio].segments = vec![seg_clip(2, 0, 1)];
    p.fps = None;
    p.video = None;
    assert!(
        !has_material(&p),
        "audio-only material without fps/canvas cannot build a preview"
    );
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    assert!(
        has_material(&p),
        "an unmuted audio clip is playable material with settings"
    );
    p.timeline.tracks[audio].muted = true;
    assert!(!has_material(&p), "muted audio only is not material");
}

#[test]
fn nested_sequence_refuses_preview_and_composite_plans() {
    let mut p = project_with_gap();
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![TimelineSegment::Sequence(
        nle_core::timeline::NestedSequence::new(
            1,
            child,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        ),
    )];
    let path = std::path::Path::new("/tmp/nile-nested-preview-test");
    assert!(matches!(
        segments(&p, 0, path),
        Err(PreviewError::NestedSequence(1))
    ));
    assert!(matches!(
        composite_windows(&p),
        Err(PreviewError::NestedSequence(1))
    ));
}
