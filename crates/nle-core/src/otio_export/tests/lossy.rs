use super::*;

#[test]
fn track_sync_and_clip_link_are_typed_lossy_and_strict_refuses() {
    let mut p = fixture(seconds(30));
    p.timeline.tracks[1].sync = false;
    if let Segment::Clip(c) = &mut p.timeline.tracks[0].segments[1] {
        c.link = crate::project::LinkId::new(7);
    }
    let out = export(&p, 1, Path::new("/project"), &OtioExportOptions::default())
        .expect("default export keeps shape with warnings");
    assert!(
        out.lossy.iter().any(|f| {
            f.track == Some(1) && f.segment.is_none() && f.kind == LossyKind::TrackSync
        }),
        "{:?}",
        out.lossy
    );
    assert!(
        out.lossy
            .iter()
            .any(|f| { f.track == Some(0) && f.segment == Some(1) && f.kind == LossyKind::Link }),
        "{:?}",
        out.lossy
    );
    let err = export(
        &p,
        1,
        Path::new("/project"),
        &OtioExportOptions { strict: true },
    )
    .unwrap_err();
    let OtioExportError::Lossy(items) = err else {
        panic!("expected strict refusal, got {err:?}");
    };
    assert!(items.contains(&LossyFeature {
        track: Some(1),
        segment: None,
        kind: LossyKind::TrackSync,
    }));
    assert!(items.contains(&LossyFeature {
        track: Some(0),
        segment: Some(1),
        kind: LossyKind::Link,
    }));
}

#[test]
fn nested_segment_is_lossy_gap_and_strict_refuses() {
    let mut p = fixture(seconds(30));
    let asset = p.media[0].id;
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip::new(1, asset, seconds(0), seconds(3)))];
    p.timeline.tracks[0].segments[1] = Segment::Sequence(crate::timeline::NestedSequence::new(
        1,
        child,
        seconds(0),
        seconds(2),
    ));
    p.validate().expect("nested fixture validates");
    let out = export(&p, 1, Path::new("/project"), &OtioExportOptions::default())
        .expect("default export keeps shape with warnings");
    assert!(
        out.lossy.iter().any(|f| {
            f.track == Some(0) && f.segment == Some(1) && f.kind == LossyKind::NestedSequence
        }),
        "{:?}",
        out.lossy
    );
    assert!(
        out.lossy.iter().any(|f| f
            .to_string()
            .contains("nested sequence #1 not exported (left as gap)")),
        "{:?}",
        out.lossy
    );
    let doc: Value = serde_json::from_str(&out.json).unwrap();
    let gap = &doc["tracks"]["children"][0]["children"][1];
    assert_eq!(gap["OTIO_SCHEMA"], "Gap.1");
    assert_eq!(gap["source_range"]["duration"]["value"], 60, "same 2 s gap");

    let err = export(
        &p,
        1,
        Path::new("/project"),
        &OtioExportOptions { strict: true },
    )
    .unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("track #1: nested sequence #1 not exported (left as gap)"),
        "strict refusal names the nested segment: {message}"
    );
    assert!(matches!(err, OtioExportError::Lossy(_)), "{err:?}");
}
