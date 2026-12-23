use super::*;
use std::path::Path;

use nle_core::VideoSettings;

#[test]
fn extend_clip_preview_maps_origin_to_zero() {
    let pv = build_clip_preview(
        Path::new("/media/red.mp4"),
        Seconds::from_integer(1),
        Seconds::from_integer(4),
        Seconds::from_integer(2),
    );
    // asset trimmed to the material span; mpv 0 == timeline 2.0
    assert_eq!(pv.url, "edl://%14%/media/red.mp4,1,4");
    assert_eq!(pv.origin, Seconds::from_integer(2));
}
#[test]
fn extend_black_preview_needs_geometry() {
    // geometry errors surface without touching the cache
    let mut bare = Project::new();
    assert!(matches!(
        build_black_preview(
            &bare,
            Path::new("t.json"),
            Seconds::from_integer(5),
            Seconds::from_integer(25)
        ),
        Err(PreviewError::NoSize)
    ));
    bare.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    assert!(matches!(
        build_black_preview(
            &bare,
            Path::new("t.json"),
            Seconds::from_integer(5),
            Seconds::from_integer(25)
        ),
        Err(PreviewError::NoFps)
    ));
}
