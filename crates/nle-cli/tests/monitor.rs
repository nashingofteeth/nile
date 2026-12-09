//! The monitor plays the composite, not the active track. `edl://` plays one
//! source per span and cannot apply an effect, so a masked overlay is only
//! expressible as a rendered proxy: this target pins the exact file bare
//! `nile edl` hands mpv and compares its pixels with the export.

mod common;

use common::*;

/// ffmpeg's `orange`, the base `video_only.mp4` (the source has no audio).
const ORANGE: [u8; 3] = [0xff, 0xa5, 0x00];

/// A 50%-scaled green over a full-frame base leaves transparent edges, which
/// `edl://` can't express: bare `nile edl` therefore names one rendered proxy,
/// the export graph's composite of both layers — never either raw source.
///
/// The base is `video_only.mp4`, so no other track is audible: masking alone
/// makes the window a `Mix` (`other_track_has_audio` stays false; the picked
/// green is the top layer, and its own audio is not "another track"). The
/// proxy must still carry both pictures.
///
/// Route: `cmd_edl` → `build_composite_edl` → `composite_segments` →
/// `composite_proxy_with`. It needs no mpv: the CLI materializes the proxy,
/// which is exactly the file the monitor is handed.
#[test]
fn the_monitor_source_is_the_composite_proxy() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["init", "--force"]);
    sandbox.ok(&["import", "video_only.mp4", "green.mp4"]);
    sandbox.ok(&["add", "video_only.mp4", "--in", "0", "--out", "2"]);
    sandbox.ok(&["track", "add", "video"]);
    sandbox.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    sandbox.ok(&[
        "effect", "scale", "--clip", "2", "--track", "2", "--w", "50", "--h", "50",
    ]);

    // The raw track EDL is one source; the composite cannot be one of them.
    let track = sandbox.edl_track(1);
    assert!(
        track.contains("video_only.mp4"),
        "track 1 plays its source: {track}"
    );
    let edl = sandbox.edl();
    assert!(
        !edl.contains("video_only.mp4") && !edl.contains("green.mp4"),
        "the monitor must not play a raw source: {edl}"
    );

    let paths = edl_paths(&edl);
    assert_eq!(paths.len(), 1, "one composite span: {edl}");
    let proxy = paths[0]
        .to_str()
        .expect("the proxy path is UTF-8")
        .to_string();
    assert_eq!(paths[0].extension().and_then(|e| e.to_str()), Some("mp4"));
    // The EDL path is canonical; macOS temp dirs live behind a `/var` symlink.
    let cache = sandbox
        .cache_dir()
        .canonicalize()
        .expect("the sandbox cache exists");
    assert!(
        paths[0].starts_with(cache.join("proxy")),
        "the monitor source is the render cache: {proxy}"
    );

    // The file is a 2 s, 30 fps, 320×240 render like the export's, so
    // identical stills can't hide a rate or time drift.
    assert_eq!(sandbox.size(&proxy), (320, 240), "the proxy's canvas");
    assert_eq!(sandbox.frame_count(&proxy), 60, "the proxy's frames");

    // Both layers are in the one file: orange at the corner, the scaled green
    // at the centre — a per-segment proxy of green alone would be black there.
    sandbox.assert_px_at(&proxy, 0.5, 2, 2, ORANGE, "the composite proxy's base");
    sandbox.assert_px_at(
        &proxy,
        0.5,
        160,
        120,
        GREEN,
        "the composite proxy's overlay",
    );

    sandbox.export("composite.mp4");
    assert_eq!(sandbox.frame_count("composite.mp4"), 60, "the 2 s span");
    for (frame, at) in [(15, "0.5"), (36, "1.2"), (54, "1.8")] {
        let psnr = frame_psnr(&sandbox, "composite.mp4", &proxy, frame);
        assert!(
            psnr >= 40.0,
            "monitor proxy vs export at {at} s (frame {frame}) is {psnr:.2} dB"
        );
    }
}

/// A black-side transition on an upper track over a **silent** lower picture
/// is still a composite: the monitor must not serve the single-track
/// xfade-to-black proxy while the export reveals the lower segment.
#[test]
fn a_silent_lower_track_shows_through_an_upper_black_fade() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["init", "--force"]);
    sandbox.ok(&["import", "video_only.mp4", "red.mp4"]);
    sandbox.ok(&["add", "video_only.mp4", "--in", "0", "--out", "2"]);
    sandbox.ok(&["track", "add", "video"]);
    sandbox.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "1",
    ]);
    sandbox.ok(&[
        "transition",
        "dissolve",
        "--at",
        "1",
        "--track",
        "2",
        "--frames",
        "15",
    ]);

    let edl = sandbox.edl();
    let cache = sandbox.cache_dir().join("proxy");
    let paths = edl_paths(&edl);
    let proxy = paths
        .iter()
        .find(|path| path.starts_with(&cache))
        .and_then(|path| path.to_str())
        .unwrap_or_else(|| panic!("the blend is rendered as a composite span: {edl}"));
    let mid = sandbox.px(proxy, 0.25);
    assert!(
        mid[1] > 20,
        "the lower orange must show through the fade, got {mid:?}"
    );
}
