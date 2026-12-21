use super::*;

#[test]
fn asset_dedup_by_path() {
    let mut p = Project::new();
    let (id1, added1) = p
        .add_asset(
            "/x/a.mp4".into(),
            probe_report("10", 1920, 1080, "30/1", true),
        )
        .expect("asset");
    let (id2, added2) = p
        .add_asset(
            "/x/a.mp4".into(),
            probe_report("10", 1920, 1080, "30/1", true),
        )
        .expect("asset");
    assert!(added1 && !added2);
    assert_eq!(id1, id2);
    assert_eq!(p.media.len(), 1);
}

#[test]
fn asset_usage_and_guarded_removal() {
    let mut p = sample_project(); // two assets, both used by a clip
    assert_eq!(p.asset_usage(1), vec![1]);
    assert_eq!(p.asset_usage(2), vec![2]);
    // In use: refuses, naming the clips.
    assert!(matches!(p.remove_asset(1), Err(ProjectError::AssetInUse(1, ref v)) if v == &vec![1]));
    assert_eq!(p.media.len(), 2);
    // Unused: an imported-but-unplaced asset removes cleanly.
    let (id, _) = p
        .add_asset(
            "/x/spare.mp4".into(),
            probe_report("5", 320, 240, "30/1", false),
        )
        .expect("asset");
    assert!(p.asset_usage(id).is_empty());
    assert!(p.remove_asset(id).is_ok());
    assert!(p.remove_asset(id).is_err(), "already gone");
}

#[test]
fn asset_usage_spans_sequences() {
    let mut p = sample_project();
    let before = p.asset_usage(1).len();
    let second = p.add_sequence("Second", None, None).unwrap();
    p.select_sequence(second).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        10,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(1),
    ))];
    assert_eq!(p.asset_usage(1).len(), before + 1);
}

#[test]
fn remove_asset_refuses_a_group_only_reference() {
    let mut p = sample_project();
    let (spare, _) = p
        .add_asset(
            "/media/spare.mp4".into(),
            probe_report("5", 320, 240, "30/1", true),
        )
        .expect("asset");
    let group = p
        .add_group(
            "MIC 1",
            vec![MediaPart {
                asset: spare,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(2),
            }],
        )
        .unwrap();
    assert_eq!(p.asset_group_usage(spare), vec![group]);
    assert!(matches!(
        p.remove_asset(spare),
        Err(ProjectError::AssetInGroup(id, ref groups)) if id == spare && groups == &vec![group]
    ));
    assert!(p.asset(spare).is_some(), "the asset survives the refusal");
}

#[test]
fn asset_usage_counts_transition_sources() {
    // A transition owns its source spans, so an asset used only by a
    // transition is still in use — `remove_asset` must refuse it. (The
    // integration trap: `asset_usage` used to walk only clips.)
    let mut p = sample_project();
    let (spare, _) = p
        .add_asset(
            "/x/spare.mp4".into(),
            probe_report("5", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Transition(Transition {
            id: 99,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: spare,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Black,
        }));
    assert_eq!(p.asset_usage(spare), vec![99]);
    assert_eq!(p.asset_usage_scoped(spare), vec![(1, 99)]);
    assert!(
        matches!(p.remove_asset(spare), Err(ProjectError::AssetInUse(id, ref v)) if id == spare && v == &vec![99])
    );
}

#[test]
fn an_image_probe_is_a_still() {
    let still = |name: &str, duration: Option<&str>| {
        let mut probe = probe_report(duration.unwrap_or("0"), 1000, 1000, "25/1", false);
        probe.format.format_name = name.into();
        probe.format.duration = duration.map(str::to_owned);
        Asset {
            id: 1,
            path: "/x/a".into(),
            probe,
        }
    };
    assert!(still("image2", Some("0.04")).is_image());
    assert!(still("png_pipe", None).is_image());
    assert!(!still("mp4", Some("10")).is_image());
    assert!(
        !still("gif", Some("3")).is_image(),
        "an animated gif is video"
    );
}
