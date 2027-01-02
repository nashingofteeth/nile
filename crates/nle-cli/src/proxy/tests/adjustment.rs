use super::*;

#[test]
fn an_adjustment_segment_is_proxied_and_slices_keep_key_origins() {
    use nle_core::timeline::{AdjustmentSegment, CropKey, Ease, Effect};
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let seg = Segment::Adjustment(AdjustmentSegment {
        id: 9,
        duration: secs(3),
        effects: vec![Effect::Crop {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            keys: vec![CropKey::of(secs(2), 50.0, 0.0, 50.0, 100.0, Ease::Linear)],
            origin: secs(0),
        }],
    });
    assert!(
        needs_proxy(&p, &seg),
        "adjustment renders through export graph"
    );
    let sliced = trim_segment(&p, &seg, secs(1), secs(1)).unwrap();
    let Segment::Adjustment(a) = sliced else {
        panic!("expected adjustment, got {sliced:?}");
    };
    assert_eq!(a.id, 9);
    assert_eq!(a.duration, secs(1));
    assert_eq!(a.effects[0].origin(), secs(1), "slice re-bases key origin");

    // The span hash includes the adjustment JSON/effects.
    let mut tracks = vec![nle_core::timeline::Track {
        kind: nle_core::timeline::TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![seg.clone()],
    }];
    let h1 = span_hash(&without_post(&p), &tracks, 320, 240);
    if let Segment::Adjustment(a) = &mut tracks[0].segments[0] {
        a.effects[0] = Effect::eq(0.1, 1.0, 1.0);
    }
    let h2 = span_hash(&without_post(&p), &tracks, 320, 240);
    assert_ne!(h1, h2, "adjustment effect changes the span key");
    // The per-segment proxy key also changes with the effect stack.
    let mut other = seg.clone();
    if let Segment::Adjustment(a) = &mut other {
        a.effects = vec![Effect::eq(0.1, 1.0, 1.0)];
    }
    assert_ne!(
        proxy_hash(&p, &seg, 320, 240),
        proxy_hash(&p, &other, 320, 240)
    );
}
