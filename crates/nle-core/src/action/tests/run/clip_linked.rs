//! Linked clip action tests (kept beside clip.rs so both stay under budget).

use super::*;

#[test]
fn add_linked_on_rate_less_sequence_adopts_format() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset("/media/pooled.mp4".into(), probe_report("10"))
        .expect("asset");
    assert!(p.fps.is_none() && p.video.is_none());
    let audio_track = p.timeline.add_track(TrackKind::Audio);
    let clip = || {
        Segment::Clip(Clip {
            id: 0,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(1),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    let mut history = History::default();
    let mut register = None;
    let out = run_action(
        &mut p,
        &mut history,
        &mut register,
        &Action::AddLinked {
            track: 0,
            audio_track,
            at: 0.0,
            video: clip(),
            audio: clip(),
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    assert_eq!(p.fps, Some(Seconds::from_integer(30)));
    assert_eq!(
        p.video.as_ref().map(|v| (v.width, v.height)),
        Some((320, 240))
    );
    assert_eq!(p.timeline.tracks[0].segments.len(), 1);
    assert_eq!(p.timeline.tracks[audio_track].segments.len(), 1);
}
