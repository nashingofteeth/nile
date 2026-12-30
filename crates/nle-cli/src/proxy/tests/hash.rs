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

    let tracks = slice_tracks(&p, secs(0), secs(2)).unwrap();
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
fn proxy_hash_tracks_text_font_path_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let font = dir.path().join("font.ttf");
    std::fs::write(&font, b"a").unwrap();
    let seg = Segment::Text(nle_core::timeline::TextSegment {
        id: 1,
        duration: Seconds::from_integer(2),
        text: "Hi".into(),
        style: nle_core::timeline::TextStyle {
            font: Some(font.to_string_lossy().into_owned()),
            ..Default::default()
        },
    });
    let p = Project::new();
    let base = proxy_hash(&p, &seg, 320, 240);
    std::fs::File::options()
        .write(true)
        .open(&font)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    assert_ne!(
        proxy_hash(&p, &seg, 320, 240),
        base,
        "editing an explicit font in place invalidates the proxy"
    );
}

#[test]
fn proxy_hash_tracks_the_resolved_system_font() {
    use super::super::key::hash_text_font_with;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;

    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.ttf");
    let second = dir.path().join("second.ttf");
    for path in [&first, &second] {
        std::fs::write(path, b"a").unwrap();
    }
    let mtime = SystemTime::now() - Duration::from_secs(100);
    for path in [&first, &second] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
    }
    let seg = Segment::Text(nle_core::timeline::TextSegment {
        id: 1,
        duration: Seconds::from_integer(2),
        text: "Hi".into(),
        style: nle_core::timeline::TextStyle::default(),
    });
    let hash_for = |path: &std::path::Path| {
        let mut h = DefaultHasher::new();
        hash_text_font_with(&seg, &mut h, |_| Some(path.to_path_buf()));
        h.finish()
    };
    let base = hash_for(&first);
    assert_ne!(
        hash_for(&second),
        base,
        "the resolved font path is part of the key"
    );
    std::fs::File::options()
        .write(true)
        .open(&first)
        .unwrap()
        .set_modified(mtime + Duration::from_secs(5))
        .unwrap();
    assert_ne!(
        hash_for(&first),
        base,
        "the resolved font's mtime invalidates the key"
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

#[test]
fn proxy_hash_tracks_image_matte_path_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let mask = dir.path().join("mask.png");
    std::fs::write(&mask, b"a").unwrap();
    let p = Project::new();
    let mut seg = clip();
    if let Segment::Clip(c) = &mut seg {
        c.effects = vec![Effect::image_matte(mask.to_string_lossy().into_owned())];
    }
    let base = proxy_hash(&p, &seg, 320, 240);
    std::fs::File::options()
        .write(true)
        .open(&mask)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    assert_ne!(
        proxy_hash(&p, &seg, 320, 240),
        base,
        "editing an image mask in place invalidates the proxy"
    );
}

#[test]
fn proxy_hash_tracks_keyed_image_matte_mask_mtime() {
    use nle_core::timeline::{Ease, ImageMatteKey, ImageMatteParams};
    let dir = tempfile::tempdir().unwrap();
    let base_mask = dir.path().join("left.png");
    let key_mask = dir.path().join("right.png");
    std::fs::write(&base_mask, b"a").unwrap();
    std::fs::write(&key_mask, b"b").unwrap();
    let p = Project::new();
    let mut seg = clip();
    if let Segment::Clip(c) = &mut seg {
        c.effects = vec![Effect::ImageMatte {
            path: base_mask.to_string_lossy().into_owned(),
            channel: nle_core::timeline::ImageMatteChannel::Luma,
            invert: false,
            keys: vec![ImageMatteKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                ImageMatteParams::new(key_mask.to_string_lossy().into_owned()),
            )],
            origin: Seconds::from_integer(0),
        }];
    }
    let base = proxy_hash(&p, &seg, 320, 240);
    std::fs::File::options()
        .write(true)
        .open(&key_mask)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    assert_ne!(
        proxy_hash(&p, &seg, 320, 240),
        base,
        "editing a keyed image mask invalidates the proxy"
    );
}

#[test]
fn proxy_hash_tracks_image_matte_channel_and_invert() {
    let p = Project::new();
    let mut seg = clip();
    if let Segment::Clip(c) = &mut seg {
        c.effects = vec![Effect::image_matte("/masks/mask.png".into())];
    }
    let luma = proxy_hash(&p, &seg, 320, 240);
    if let Segment::Clip(c) = &mut seg {
        c.effects = vec![Effect::image_matte_with(
            "/masks/mask.png".into(),
            nle_core::timeline::ImageMatteChannel::Alpha,
            false,
        )];
    }
    let alpha = proxy_hash(&p, &seg, 320, 240);
    assert_ne!(alpha, luma, "alpha channel changes the proxy key");
    if let Segment::Clip(c) = &mut seg {
        c.effects = vec![Effect::image_matte_with(
            "/masks/mask.png".into(),
            nle_core::timeline::ImageMatteChannel::Alpha,
            true,
        )];
    }
    let inverted = proxy_hash(&p, &seg, 320, 240);
    assert_ne!(inverted, alpha, "invert changes the proxy key");
}
