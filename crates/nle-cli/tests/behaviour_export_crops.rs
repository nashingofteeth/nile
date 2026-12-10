//! Behaviour: keyed crops, splits and cuts match the uncut render.

mod common;

use common::*;

#[test]
fn a_keyed_crop_fills_the_output() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    // A same-size head ramp: the window starts at the left edge and reaches
    // the key's position exactly when the key's pass starts. A full-width
    // base (w=100) has no travel and would stay pinned at 0.
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "50", "--w", "50",
    ]);

    s.export("keyed.mp4");
    assert_eq!(s.frame_count("keyed.mp4"), 60, "2 s at 30 fps");
    // The lead-in keeps the authored window from frame 0.
    let first = s.px_at("keyed.mp4", 0.0, 2, 120);
    assert!(
        first[0] > 200 && first[1] < 20 && first[2] < 20,
        "frame 0 keeps the authored window: {first:?}"
    );
    // The moving window is the output, so the frame is filled at every
    // position; the old source-canvas overlay left black beside a pan.
    s.assert_px_at("keyed.mp4", 0.5, 20, 120, RED, "the moving head fills");
    let kept = s.px_at("keyed.mp4", 0.5, 200, 120);
    assert!(
        kept[0] > 200 && kept[1] < 20 && kept[2] < 20,
        "the kept side stays red: {kept:?}"
    );
    // After the key, the window is half width at the centre line and still
    // fills the output.
    s.assert_px_at("keyed.mp4", 1.5, 40, 120, RED, "the keyed window fills");
    let kept = s.px_at("keyed.mp4", 1.5, 280, 120);
    assert!(
        kept[0] > 200 && kept[1] < 20 && kept[2] < 20,
        "the keyed window keeps picture: {kept:?}"
    );
}

#[test]
fn a_split_matches_the_uncut_render_at_30fps() {
    let s = Sandbox::new();
    testsrc_ramp(&s, "ramp30.mp4", 30);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "ramp30.mp4"]);
    s.ok(&["add", "ramp30.mp4", "--in", "0", "--out", "2.2"]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "2", "--x", "42.5", "--w", "50",
    ]);

    // Lossless so the PSNR measures the crop window, not x264's prediction
    // difference between one pass and two concatenated ones.
    s.ok(&["export", "-o", "whole30.mp4", "--crf", "0"]);
    s.ok(&["split", "--at", "1.6"]);
    s.ok(&["export", "-o", "split30.mp4", "--crf", "0"]);
    assert_split_frames_match(&s, "whole30.mp4", "split30.mp4", 48);
}

#[test]
fn a_split_matches_the_uncut_render_at_24fps() {
    let s = Sandbox::new();
    testsrc_ramp(&s, "ramp24.mp4", 24);
    s.ok(&["init", "--force"]);
    let mut project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    project["sequences"][0]["fps"] = serde_json::json!("24/1");
    s.write(P, &serde_json::to_string_pretty(&project).unwrap());
    s.ok(&["import", "ramp24.mp4"]);
    s.ok(&["add", "ramp24.mp4", "--in", "0", "--out", "2.2"]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "2", "--x", "42.5", "--w", "50",
    ]);

    s.ok(&["export", "-o", "whole24.mp4", "--crf", "0"]);
    s.ok(&["split", "--at", "1.6"]);
    s.ok(&["export", "-o", "split24.mp4", "--crf", "0"]);
    // 1.6 s snaps to frame 38 at 24 fps; the right half starts there.
    assert_split_frames_match(&s, "whole24.mp4", "split24.mp4", 38);
}

/// The re-based head used to be a lossy f64 sample, so a cut whose authored
/// x landed exactly on a half pixel (frame 21 or 39 after a frame-7 cut)
/// rounded one pixel off. Frame 20 is the harder case: its exact sample is
/// already below the nearest f64, so no key sample can reproduce the un-cut
/// line. Moving the origin fixes both because the renderer never sees a sample.
#[test]
fn a_second_arbitrary_cut_matches_the_uncut_render() {
    let s = Sandbox::new();
    testsrc_ramp(&s, "ramp24c.mp4", 24);
    for (tag, at, cut_frame, origin) in [
        ("seven", "0.291666667", 7, "7/24"),
        ("twenty", "0.833333333", 20, "5/6"),
    ] {
        s.ok(&["init", "--force"]);
        let mut project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
        project["sequences"][0]["fps"] = serde_json::json!("24/1");
        s.write(P, &serde_json::to_string_pretty(&project).unwrap());
        s.ok(&["import", "ramp24c.mp4"]);
        s.ok(&["add", "ramp24c.mp4", "--in", "0", "--out", "2.2"]);
        s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "50"]);
        s.ok(&[
            "effect", "crop", "--clip", "1", "--at", "2", "--x", "42.5", "--w", "50",
        ]);
        let whole = format!("whole_{tag}.mp4");
        let split = format!("split_{tag}.mp4");
        s.ok(&["export", "-o", &whole, "--crf", "0"]);
        s.ok(&["split", "--at", at]);
        // A no-op split must not pass by exporting the un-cut timeline.
        let project: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
        let segments = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap();
        assert_eq!(segments.len(), 2, "the split produced two clips");
        assert_eq!(
            segments[1]["Clip"]["effects"][0]["Crop"]["origin"], origin,
            "the right half starts at the cut"
        );
        s.ok(&["export", "-o", &split, "--crf", "0"]);
        assert_split_frames_match(&s, &whole, &split, cut_frame);
    }
}

#[test]
fn a_full_width_head_ramp_has_no_travel_and_stays_pinned() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    // A w=100 pass leaves no travel, so the raw x ramp toward the 10%-wide
    // key must not slide the full-width window off the canvas.
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "100"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "50", "--w", "50",
    ]);
    s.export("pinned.mp4");
    for (x, label) in [
        (20, "the full-width head ramp stays pinned at the left edge"),
        (300, "the full-width head ramp still reaches the right edge"),
    ] {
        let got = s.px_at("pinned.mp4", 0.5, x, 120);
        assert!(
            got[0] > 200 && got[1] < 20 && got[2] < 20,
            "{label}: {got:?}"
        );
    }
}

#[test]
fn a_crop_masks_in_place_and_reveals_what_is_below() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "50", "--w", "50"]);
    s.export("solo.mp4");
    // 320×240: the left half is masked, the kept half does not zoom.
    s.assert_px_at(
        "solo.mp4",
        0.5,
        20,
        120,
        BLACK,
        "a crop with nothing below is black",
    );
    s.assert_px_at(
        "solo.mp4",
        0.5,
        300,
        120,
        RED,
        "the kept half stays where it was",
    );

    // A scale-down is transparent too: black on its own.
    s.ok(&["effect", "clear", "--clip", "1"]);
    s.ok(&["effect", "scale", "--clip", "1", "--w", "50", "--h", "50"]);
    s.export("small.mp4");
    s.assert_px_at(
        "small.mp4",
        0.5,
        20,
        120,
        BLACK,
        "a scale-down with nothing below is black",
    );
    s.assert_px_at(
        "small.mp4",
        0.5,
        160,
        120,
        RED,
        "the shrunk picture is centred",
    );

    // The same effects on an overlay: the masked area shows the track below.
    s.ok(&["effect", "clear", "--clip", "1"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&["effect", "crop", "--clip", "2", "--x", "50", "--w", "50"]);
    s.export("over.mp4");
    s.assert_px_at(
        "over.mp4",
        0.5,
        20,
        120,
        RED,
        "the cropped overlay reveals the base",
    );
    s.assert_px_at(
        "over.mp4",
        0.5,
        300,
        120,
        GREEN,
        "the overlay keeps its right half",
    );

    s.ok(&["effect", "clear", "--clip", "2"]);
    s.ok(&["effect", "scale", "--clip", "2", "--w", "50", "--h", "50"]);
    s.export("scaled.mp4");
    s.assert_px_at(
        "scaled.mp4",
        0.5,
        20,
        120,
        RED,
        "the scale pad reveals the base",
    );
    s.assert_px_at(
        "scaled.mp4",
        0.5,
        160,
        120,
        GREEN,
        "the shrunk overlay is centred",
    );

    s.ok(&["effect", "clear", "--clip", "2"]);
    s.ok(&["effect", "offset", "--clip", "2", "--x", "50"]);
    s.export("offset.mp4");
    s.assert_px_at(
        "offset.mp4",
        0.5,
        20,
        120,
        RED,
        "the offset vacates the base",
    );
    s.assert_px_at(
        "offset.mp4",
        0.5,
        300,
        120,
        GREEN,
        "the moved overlay is still visible",
    );

    // ±100% of the canvas is fully off screen: the base shows everywhere.
    for x in ["100", "-100"] {
        s.ok(&["effect", "offset", "--clip", "2", "--x", x]);
        let out = format!("off{}.mp4", x.replace('-', "l"));
        s.export(&out);
        s.assert_px_at(
            &out,
            0.5,
            20,
            120,
            RED,
            &format!("offset {x}% leaves the base at the left"),
        );
        s.assert_px_at(
            &out,
            0.5,
            300,
            120,
            RED,
            &format!("offset {x}% leaves the base at the right"),
        );
    }
}
