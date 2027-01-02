use super::*;

#[test]
fn slice_tracks_refuses_keyed_origin_overflow() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let mut c = Clip::new(1, a, secs(0), secs(3));
    c.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![CropKey::of(secs(1), 0.0, 0.0, 50.0, 50.0, Ease::Linear)],
        origin: Seconds::new(1, i64::MAX),
    }];
    p.timeline.tracks[0].segments = vec![Segment::Clip(c)];
    assert!(matches!(
        slice_tracks(&p, secs(1), secs(2)),
        Err(crate::proxy::ProxyError::Edit(
            nle_core::edit::EditError::TooLong(_)
        ))
    ));
}

#[test]
fn slice_tracks_refuses_extreme_speed_source_overflow() {
    let secs = Seconds::from_integer;
    let tiny = Seconds::new(1, i64::MAX);
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let mut c = Clip::new(1, a, secs(0), tiny);
    c.asset_in = secs(0);
    c.asset_out = tiny;
    c.speed = tiny;
    p.timeline.tracks[0].segments = vec![Segment::Clip(c)];
    assert!(matches!(
        slice_tracks(&p, secs(0), Seconds::new(1, 2)),
        Err(crate::proxy::ProxyError::Edit(
            nle_core::edit::EditError::TooLong(_)
        ))
    ));
}

#[test]
fn nested_segment_needs_proxy_and_slicing_refuses_typed() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let child = p.add_sequence("Child", p.fps, p.video.clone()).unwrap();
    let nested = Segment::Sequence(nle_core::timeline::NestedSequence::new(
        1,
        child,
        secs(0),
        secs(2),
    ));
    assert!(needs_proxy(&p, &nested));
    assert!(matches!(
        trim_segment(&nested, secs(0), secs(1)),
        Err(crate::proxy::ProxyError::NestedSequence(1))
    ));
    p.timeline.tracks[0].segments = vec![Segment::Gap(Gap { duration: secs(1) }), nested];
    assert!(matches!(
        slice_tracks(&p, secs(1), secs(2)),
        Err(crate::proxy::ProxyError::NestedSequence(1))
    ));
}
#[test]
fn proxy_for_with_refuses_nested_or_hashes_child_content() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let child = p.add_sequence("Child", p.fps, p.video.clone()).unwrap();
    p.sequence_mut(child).unwrap().timeline.tracks[0].segments =
        vec![Segment::Clip(Clip::new(1, asset, secs(0), secs(2)))];
    let nested = Segment::Sequence(nle_core::timeline::NestedSequence::new(
        4,
        child,
        secs(0),
        secs(2),
    ));
    let dir = tempfile::tempdir().unwrap();
    let project_path = dir.path().join("nile.json");
    let err = proxy_for_with(&p, &nested, &mut |_| {}, &project_path)
        .expect_err("nested proxy must refuse until slice 3");
    assert!(
        matches!(err, crate::proxy::ProxyError::NestedSequence(4)),
        "{err:?}"
    );
    assert!(
        crate::proxy::proxy_cache_dir(&project_path)
            .read_dir()
            .is_err(),
        "a refused nested proxy writes no cache entry"
    );
}
