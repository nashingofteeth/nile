use super::*;

#[test]
fn hashes_cover_render_version_tracks_and_asset_path_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mp4");
    let b = dir.path().join("b.mp4");
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(&b, b"b").unwrap();
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 1280,
        height: 720,
    });
    let (asset, _) = p.add_asset(a.clone(), probe_size(320, 240)).unwrap();
    let seg = Segment::Clip(Clip::new(1, asset, secs(0), secs(2)));
    p.timeline.tracks[0].segments = vec![seg.clone()];
    let base = proxy_hash(&p, &seg, 320, 240);
    assert_ne!(
        proxy_hash_for(&p, &seg, 320, 240, RENDER_VERSION + 1),
        base,
        "render version is part of the proxy key"
    );
    let file = std::fs::File::options().write(true).open(&a).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    let touched = proxy_hash(&p, &seg, 320, 240);
    assert_ne!(touched, base, "asset mtime invalidates the proxy");
    p.media[0].path = b.clone();
    let moved = proxy_hash(&p, &seg, 320, 240);
    assert_ne!(moved, touched, "asset path invalidates the proxy");

    let tracks = slice_tracks(&p, secs(0), secs(2));
    let span = span_hash(&without_post(&p), &tracks, 1280, 720);
    assert_ne!(
        span_hash_for(&without_post(&p), &tracks, 1280, 720, RENDER_VERSION + 1),
        span,
        "render version is part of the span key"
    );
    let mut changed = tracks.clone();
    changed[0].muted = !changed[0].muted;
    assert_ne!(
        span_hash(&without_post(&p), &changed, 1280, 720),
        span,
        "track JSON is part of the span key"
    );
    let file = std::fs::File::options().write(true).open(&b).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    assert_ne!(
        span_hash(&without_post(&p), &tracks, 1280, 720),
        span,
        "asset mtime is part of the span key"
    );
}

#[test]
fn proxy_hash_tracks_eq_colour_controls() {
    let p = Project::new();
    let with_effect = |effect: Effect| {
        let mut seg = clip();
        if let Segment::Clip(c) = &mut seg {
            c.effects = vec![effect];
        }
        seg
    };
    let base = with_effect(Effect::eq(0.1, 1.0, 1.0));
    let hash = proxy_hash(&p, &base, 320, 240);
    for effect in [
        Effect::Eq {
            brightness: 0.1,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 4000.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.1,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.4,
            highlights: 0.0,
            shadows: 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.1,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.0,
            highlights: -0.3,
            shadows: 0.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::Eq {
            brightness: 0.1,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 6500.0,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.4,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
    ] {
        assert_ne!(
            proxy_hash(&p, &with_effect(effect.clone()), 320, 240),
            hash,
            "{effect:?} must invalidate the proxy"
        );
    }
}
