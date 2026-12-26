//! Adjustment layers in the project model: version gate, validation, unique
//! id space and save/load persistence.

use super::*;
use crate::timeline::AdjustmentSegment;

fn adjustment(id: u32, secs: i64) -> Segment {
    Segment::Adjustment(AdjustmentSegment {
        id,
        duration: Seconds::from_integer(secs),
        effects: Vec::new(),
    })
}

#[test]
fn validate_refuses_bad_adjustment_layers() {
    let mut p = sample_project();
    let track = p.timeline.video_track_mut().unwrap();
    track.segments.push(Segment::Adjustment(AdjustmentSegment {
        id: 3,
        duration: Seconds::from_integer(0),
        effects: Vec::new(),
    }));
    assert!(matches!(p.validate(), Err(ProjectError::Timeline(_))));

    let mut p = sample_project();
    let track = p.timeline.video_track_mut().unwrap();
    track.segments.push(Segment::Adjustment(AdjustmentSegment {
        id: 3,
        duration: Seconds::from_integer(1),
        effects: vec![
            Effect::crop(0.0, 0.0, 100.0, 100.0),
            Effect::eq(f64::NAN, 1.0, 1.0),
        ],
    }));
    assert!(matches!(p.validate(), Err(ProjectError::Timeline(_))));

    // Duplicate with a clip id is refused as a segment duplicate.
    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(adjustment(1, 1));
    assert!(matches!(
        p.validate(),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));

    // Audio track refusal.
    let mut p = sample_project();
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ai].segments = vec![adjustment(3, 1)];
    assert!(matches!(p.validate(), Err(ProjectError::Timeline(_))));

    // Id zero / reserved are refused.
    for bad in [0, u32::MAX] {
        let mut p = sample_project();
        p.timeline
            .video_track_mut()
            .unwrap()
            .segments
            .push(adjustment(bad, 1));
        assert!(p.validate().is_err(), "id {bad} must be refused");
    }
}

#[test]
fn an_adjustment_does_not_adopt_sequence_format() {
    // It has no media/rate of its own; inserting one into a rate-less
    // sequence leaves fps/canvas unset.
    let mut p = Project::new();
    let mut track = Track::new(TrackKind::Video);
    track.segments.push(adjustment(1, 1));
    p.timeline.tracks = vec![track];
    assert!(!p.adopt_inserted_format(0, &[adjustment(2, 1)]).unwrap());
    assert!(p.fps.is_none() && p.video.is_none());
}

#[test]
fn adopt_inserted_format_refuses_zero_and_oversized_probe_fps() {
    for rate in ["0/1", "9223372036854775807/1"] {
        let mut p = Project::new();
        let mut probe = crate::testing::probe_video("1");
        probe.streams[0].r_frame_rate = Some(rate.into());
        let (asset, _) = p.add_asset("/media/clip.mp4".into(), probe).unwrap();
        let seg = Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(1),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        });
        let err = p
            .adopt_inserted_format(0, std::slice::from_ref(&seg))
            .expect_err("a hostile probed rate must be refused");
        if rate == "0/1" {
            assert!(
                matches!(err, ProjectError::NonPositiveFps(1)),
                "unexpected error: {err}"
            );
        } else {
            assert!(
                matches!(err, ProjectError::FpsTooLarge(1)),
                "unexpected error: {err}"
            );
        }
        assert!(p.fps.is_none(), "refused adoption left fps unset");
    }
}
