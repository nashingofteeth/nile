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
