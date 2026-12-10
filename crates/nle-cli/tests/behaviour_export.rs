//! Behaviour: export reports, crops/effects and the audio mix.
//!

mod common;

use std::fs;
use std::process::Command;

use common::*;

#[test]
fn baseline_export() {
    let s = Sandbox::new();
    s.base();
    s.export("b.mp4");
    s.assert_px("b.mp4", 1.0, RED, "red 0–2");
    s.assert_px("b.mp4", 3.0, GREEN, "green 2–4");
    s.assert_px("b.mp4", 5.0, BLUE, "blue 4–6");
    s.assert_dur("b.mp4", 6.0, "6 s");
}

#[test]
fn a_relative_export_name_with_a_colon_renders() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6

    // `--` stops option parsing, not ffmpeg's URL parser: a relative name
    // whose first component has `:` (`a:b.mp4`) reads as protocol `a`. The
    // argv helper renders it `./a:b.mp4`, so the file lands where asked.
    s.ok(&["export", "-o", "a:b.mp4"]);
    let exported = s.file("a:b.mp4").display().to_string();
    s.assert_dur(&exported, 6.0, "6 s");

    // `nile trim` builds its argv through the same helper, on both sides:
    // the probe and `-i` read `a:b.mp4` as a file, and `-o` writes one.
    fs::copy(s.file("red.mp4"), s.file("a:b.mp4")).expect("copy to a colon name");
    s.ok(&[
        "trim", "a:b.mp4", "--in", "0", "--out", "1", "-o", "t:c.mp4",
    ]);
    let trimmed = s.file("t:c.mp4").display().to_string();
    s.assert_dur(&trimmed, 1.0, "1 s");
}

#[test]
fn a_relative_colon_asset_path_exports_and_proxies() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    // Repoint just the red asset at a relative colon name, as a
    // hand-authored file can (normal import canonicalizes). Both the
    // export graph and the monitor's proxy render pass this asset to `-i`.
    fs::copy(s.file("red.mp4"), s.file("a:b.mp4")).expect("copy to a colon name");
    let project_path = s.file(P);
    let mut project = nle_core::Project::load(&project_path).expect("load the base");
    let red = match &project.timeline.video_track().unwrap().segments[0] {
        nle_core::timeline::Segment::Clip(c) => c.asset,
        other => panic!("expected the first clip, got {other:?}"),
    };
    project
        .media
        .iter_mut()
        .find(|asset| asset.id == red)
        .expect("the red asset")
        .path = std::path::PathBuf::from("a:b.mp4");
    project.save(&project_path).expect("save the colon asset");

    s.export("colon.mp4");
    s.assert_dur("colon.mp4", 6.0, "the colon asset exports");

    // An effect makes the clip unexpressible as `edl://`, so `nile edl`
    // renders it through the same `-i` loop as the export.
    s.ok(&["effect", "eq", "--clip", "1"]);
    let edl = s.edl();
    assert!(edl.contains("/proxy/"), "the colon asset proxies:\n{edl}");
}

#[test]
fn a_chunked_export_writes_a_report_too() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&["add", "red.mp4", "--at", "4", "--in", "2", "--out", "4"]);
    let out = s.run(&["export", "-o", "chunked.mp4", "--parallel", "2"]);
    let text = merged(&out);
    assert!(out.status.success(), "chunked export failed:\n{text}");
    let sidecar = nle_core::RenderReport::sidecar_path(&s.file("chunked.mp4"));
    let report = nle_core::RenderReport::load(&sidecar)
        .unwrap_or_else(|e| panic!("report missing after chunked export: {e}\n{text}"));
    assert_eq!(report.frame_count, s.frame_count("chunked.mp4"));
    assert!(!report.windows.is_empty(), "{text}");
    assert!(
        text.contains("2-way"),
        "the scheduler split the export: {text}"
    );
    assert!(
        report.windows.len() >= 2,
        "chunked export records its windows: {text}"
    );
}

#[test]
fn a_chunked_hevc_export_is_tagged_hvc1() {
    // Chunks are Matroska, so their `-tag:v hvc1` cannot survive the stream
    // copy; the final mux has to set it or Apple players reject the file.
    let s = Sandbox::new();
    s.base();
    s.ok(&["delete", "--at", "5", "--ripple"]);
    s.ok(&["add", "red.mp4", "--at", "4", "--in", "0", "--out", "2"]);
    s.ok(&["split", "--at", "3"]);
    let out = s.ok(&[
        "export",
        "-o",
        "hevc.mp4",
        "--preset",
        "max",
        "--encoder-preset",
        "ultrafast",
        "--parallel",
        "2",
    ]);
    assert!(out.contains("2-way"), "scheduler was not used: {out}");
    assert_eq!(s.video_tag("hevc.mp4"), "hvc1");
}

#[test]
fn export_writes_a_frame_map_beside_the_output() {
    let s = Sandbox::new();
    s.base();
    let summary = s.export_report("mapped.mp4");
    assert!(
        summary.contains("report mapped.mp4.report.json"),
        "{summary}"
    );

    let sidecar = nle_core::RenderReport::sidecar_path(&s.file("mapped.mp4"));
    let report = nle_core::RenderReport::load(&sidecar).expect("report sidecar");
    assert_eq!(report.sequence, 1);
    assert_eq!(report.frame_count, s.frame_count("mapped.mp4"));
    assert_eq!(
        report
            .frame_map
            .last()
            .map(|span| span.start_frame + span.frames),
        Some(report.frame_count),
        "the map covers the output"
    );

    let frame = report.locate(15).expect("frame 15");
    assert!(
        matches!(
            frame,
            nle_core::FrameLocation::Clip { asset: 1, source, .. }
                if source == nle_core::Seconds::new(1, 2)
        ),
        "{frame:?}"
    );

    let run_report = |args: &[&str]| -> String {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(s.path())
            .arg("report")
            .args(args)
            .output()
            .expect("run nile report");
        assert!(out.status.success(), "{}", merged(&out));
        merged(&out)
    };
    let listing = run_report(&["mapped.mp4"]);
    assert!(listing.contains("180 frames @ 30/1"), "{listing}");
    assert!(listing.contains("6 s"), "{listing}");
    let json = run_report(&["mapped.mp4", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&json).expect("report JSON");
    assert_eq!(value["frame_count"], report.frame_count);
    assert!(
        value["frame_map"]
            .as_array()
            .is_some_and(|spans| !spans.is_empty())
    );

    // The report belongs to the output, not the project: remove the project
    // and it still reads.
    std::fs::remove_file(s.file(P)).unwrap();
    assert!(run_report(&["mapped.mp4"]).contains("180 frames"));

    // The report is output-relative: a stray --project is refused, like
    // `nile default`.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(s.path())
        .args(["--project", "typo.json", "report", "mapped.mp4"])
        .output()
        .expect("run nile report");
    assert!(!out.status.success());
    assert!(
        merged(&out).contains("--project is not used"),
        "{}",
        merged(&out)
    );
}

#[test]
fn export_summary_reports_actual_frames() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "blue.mp4", "red.mp4"]);
    s.ok(&["add", "blue.mp4", "--at", "0", "--in", "0", "--out", "2.5"]);
    s.ok(&["add", "red.mp4", "--at", "2.5", "--in", "0", "--out", "1.5"]);
    s.ok(&["add", "blue.mp4", "--at", "4", "--in", "0", "--out", "2.5"]);
    s.ok(&["split", "--at", "5.013"]);
    s.ok(&["split", "--at", "3.795"]);
    s.ok(&["split", "--at", "5.031"]);
    s.ok(&["gap", "--at", "0.635", "--frames", "15"]);
    let report = s.export_report("actual.mp4");
    let actual = s.frame_count("actual.mp4");
    assert!(
        report.contains(&format!("{actual} frames")),
        "summary should report {actual} actual frames:\n{report}"
    );
}

#[test]
fn parallel_export_reports_when_it_must_stay_single() {
    let s = Sandbox::new();
    s.base();
    let out = s.ok(&["export", "-o", "single.mp4", "--parallel", "2"]);
    assert!(
        out.contains("single (chunks need frame-aligned cuts)"),
        "the fallback must be visible:\n{out}"
    );
    assert!(!out.contains("2-way"), "scheduler should not run:\n{out}");
}

#[test]
fn parallel_export_splits_at_a_transition_midpoint() {
    let s = Sandbox::new();
    s.base();
    // Keep the scheduler's frame-alignment precondition: replace the 59.94
    // blue source with 30 fps red, then split green at 3. Red 0-2, green
    // 2-4 split at 3, red 4-6; a 15f dissolve at 3 makes the timeline 5.5 s
    // and puts its midpoint at 2.75 s, exactly the two-way target.
    s.ok(&["delete", "--at", "5", "--ripple"]);
    s.ok(&["add", "red.mp4", "--at", "4", "--in", "0", "--out", "2"]);
    s.ok(&["split", "--at", "3"]);
    s.ok(&["transition", "--at", "3", "--frames", "15"]);
    let out = s.ok(&["export", "-o", "parallel.mp4", "--parallel", "2"]);
    assert!(out.contains("2-way"), "scheduler was not used: {out}");
    s.assert_dur(
        "parallel.mp4",
        5.5,
        "parallel chunks concatenate to the timeline length",
    );
    s.assert_px("parallel.mp4", 1.0, RED, "before the split");
    s.assert_px("parallel.mp4", 4.5, RED, "after the split");
    assert!(
        s.has_audio("parallel.mp4"),
        "the final mux must keep the mix"
    );
    s.assert_px_ne(
        "parallel.mp4",
        2.6,
        RED,
        "inside the first half of the blend",
    );
    s.assert_px_ne(
        "parallel.mp4",
        2.9,
        BLUE,
        "inside the second half of the blend",
    );
}

#[test]
fn sixty_fps_source_follows_the_timeline_rate() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "blue.mp4"]);
    s.ok(&["add", "blue.mp4", "--in", "0", "--out", "2"]);
    let report = s.export_report("f.mp4");
    assert!(
        report.contains("120 frames @ 60000/1001"),
        "2 s of 59.94 = 120 frames:\n{report}"
    );
}

#[test]
fn multi_track_overlay_mute_base_promotion() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "1",
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.export("m.mp4");
    s.assert_px("m.mp4", 2.0, GREEN, "the overlay is on top");
    s.assert_px(
        "m.mp4",
        0.5,
        RED,
        "the base shows through the overlay's gap",
    );

    s.ok(&["track", "mute", "2"]);
    s.export("m2.mp4");
    s.assert_px("m2.mp4", 2.0, RED, "a muted overlay reveals the base");

    s.ok(&["track", "mute", "2"]); // unmute the overlay again
    s.ok(&["track", "mute", "1"]);
    s.export("m3.mp4");
    s.assert_px("m3.mp4", 2.0, GREEN, "muting the base promotes the overlay");
    s.assert_px(
        "m3.mp4",
        0.5,
        BLACK,
        "…and it is black where the overlay is a gap",
    );
}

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

#[test]
fn a_muted_sole_video_track_has_nothing_to_export() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["track", "mute", "1"]);
    let out = s.err(&["export", "-o", "mm.mp4"]);
    assert!(
        out.contains("every video track is muted"),
        "the export refuses instead of ignoring the mute:\n{out}"
    );
}

#[test]
fn an_empty_upper_video_track_is_transparent() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["track", "add", "video"]);
    s.export("e.mp4");
    s.assert_px("e.mp4", 1.0, RED, "the base still shows");
}

#[test]
fn audio_track_mixes_in() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    s.export("a.mp4");
    s.assert_dur("a.mp4", 2.0, "2 s");
    assert!(s.has_audio("a.mp4"), "audio stream present");
}

#[test]
fn audio_post_exports_one_aac_stream_and_keeps_the_duration() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["sequence", "audio", "--normalize"]);

    // Audio post is a whole-programme stage, so the chunk scheduler renders
    // plain PCM chunks and the final mux applies loudnorm/fades once over the
    // joined programme. One final AAC encode, not one per chunk.
    let summary = s.ok(&["export", "--parallel", "2", "-o", "post.mp4"]);
    assert!(
        summary.contains("2-way"),
        "scheduler was not used: {summary}"
    );
    assert!(
        !summary.contains("single ("),
        "audio post must not force one graph any more: {summary}"
    );
    s.assert_dur(
        "post.mp4",
        4.0,
        "the requested duration survives audio post",
    );
    assert_eq!(
        s.audio_streams("post.mp4"),
        ["aac"],
        "one mixed AAC stream, encoded once"
    );
    assert_eq!(
        s.audio_sample_rate("post.mp4"),
        48_000,
        "loudnorm's 192 kHz output is resampled back to the graph rate"
    );
}

#[test]
fn chunked_audio_post_matches_the_single_graph() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--in", "0", "--out", "2"]);
    s.ok(&[
        "sequence",
        "audio",
        "--normalize",
        "--fade-in",
        "0.5",
        "--fade-out",
        "0.5",
    ]);
    s.ok(&["export", "-o", "single.mp4"]);
    let out = s.ok(&["export", "-o", "chunked.mp4", "--parallel", "2"]);
    assert!(out.contains("2-way"), "scheduler was not used: {out}");

    for file in ["single.mp4", "chunked.mp4"] {
        s.assert_dur(file, 4.0, "audio post keeps the programme length");
        assert_eq!(s.audio_streams(file), ["aac"], "{file}: one encode");
        assert_eq!(s.audio_sample_rate(file), 48_000, "{file}: 48 kHz");
    }
    // The fade/loudnorm must be shaped over the joined programme, not once
    // per chunk: both paths fade in at the head and out at the tail.
    for file in ["single.mp4", "chunked.mp4"] {
        let head = s.audio_mean_volume(file, 0.0, 0.1);
        let middle = s.audio_mean_volume(file, 2.0, 0.2);
        let tail = s.audio_mean_volume(file, 3.9, 0.1);
        assert!(
            head < middle - 3.0,
            "{file}: fade-in head {head:.1} dB vs middle {middle:.1} dB"
        );
        assert!(
            tail < middle - 3.0,
            "{file}: fade-out tail {tail:.1} dB vs middle {middle:.1} dB"
        );
    }
    let single = s.audio_mean_volume("single.mp4", 2.0, 0.2);
    let chunked = s.audio_mean_volume("chunked.mp4", 2.0, 0.2);
    assert!(
        (single - chunked).abs() < 1.5,
        "single {single:.1} dB vs chunked {chunked:.1} dB at programme level"
    );
}

#[test]
fn chunked_audio_post_on_a_video_only_programme_writes_silence() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "video_only.mp4"]);
    s.ok(&["add", "video_only.mp4", "--in", "0", "--out", "1"]);
    s.ok(&[
        "add",
        "video_only.mp4",
        "--at",
        "1",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    s.ok(&[
        "sequence",
        "audio",
        "--normalize",
        "--fade-in",
        "0.5",
        "--fade-out",
        "0.5",
    ]);
    let out = s.ok(&["export", "-o", "silent.mp4", "--parallel", "2"]);
    assert!(out.contains("2-way"), "scheduler was not used: {out}");
    s.assert_dur("silent.mp4", 2.0, "the video-only length");
    assert_eq!(s.audio_streams("silent.mp4"), ["aac"]);
    assert_eq!(s.audio_sample_rate("silent.mp4"), 48_000);
    let level = s.audio_mean_volume("silent.mp4", 0.5, 0.5);
    assert!(
        level < -60.0,
        "a video-only programme has no audio material to shape: {level:.1} dB"
    );
}

#[test]
fn normalizing_a_video_only_programme_exports_silence() {
    // There is no audio stream to measure; emitting `loudnorm` over the
    // padded silence makes ffmpeg fail ("Conversion failed"), so the stage is
    // skipped and the AAC silence track still comes out.
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "video_only.mp4"]);
    s.ok(&["add", "video_only.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["sequence", "audio", "--normalize", "--fade-in", "0.5"]);
    s.export("silent.mp4");
    s.assert_dur("silent.mp4", 1.0, "the video-only length");
    assert_eq!(s.audio_streams("silent.mp4"), ["aac"]);
}

#[test]
fn normalizing_a_present_but_silent_stream_exports_silence() {
    // The stream exists, so `has_audio_material` lets the chain through and
    // `loudnorm` measures -inf: its output is NaN, which the AAC encoder
    // rejects. The chain scrubs non-finite samples back to zero, so both the
    // single graph and the chunked final mux succeed with silence.
    let s = Sandbox::new();
    assert!(
        s.has_audio("silent.mp4"),
        "the fixture must carry an audio stream"
    );
    s.ok(&["init", "--force"]);
    s.ok(&["import", "silent.mp4"]);
    s.ok(&["add", "silent.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "silent.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&[
        "sequence",
        "audio",
        "--normalize",
        "--fade-in",
        "0.5",
        "--fade-out",
        "0.5",
    ]);
    s.ok(&["export", "-o", "single.mp4"]);
    let out = s.ok(&["export", "-o", "chunked.mp4", "--parallel", "2"]);
    assert!(out.contains("2-way"), "scheduler was not used: {out}");
    for file in ["single.mp4", "chunked.mp4"] {
        s.assert_dur(file, 4.0, "the silent programme length");
        assert_eq!(s.audio_streams(file), ["aac"], "{file}: one encode");
        assert_eq!(s.audio_sample_rate(file), 48_000, "{file}: 48 kHz");
        let level = s.audio_mean_volume(file, 1.0, 0.5);
        assert!(
            level < -60.0,
            "{file}: a silent stream must stay silent: {level:.1} dB"
        );
    }
}

#[test]
fn speech_fades_shape_the_head_and_tail() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "4"]);
    s.ok(&["sequence", "audio", "--fade-in", "1", "--fade-out", "1"]);
    s.export("fade.mp4");
    s.assert_dur("fade.mp4", 4.0, "fades do not change the length");
    assert_eq!(
        s.audio_sample_rate("fade.mp4"),
        48_000,
        "a fades-only chain stays at the graph rate"
    );
    let head = s.audio_mean_volume("fade.mp4", 0.0, 0.1);
    let middle = s.audio_mean_volume("fade.mp4", 2.0, 0.2);
    let tail = s.audio_mean_volume("fade.mp4", 3.9, 0.1);
    assert!(
        head < middle - 8.0,
        "fade-in: head {head:.1} dB vs middle {middle:.1} dB"
    );
    assert!(
        tail < middle - 8.0,
        "fade-out: tail {tail:.1} dB vs middle {middle:.1} dB"
    );
}

#[test]
fn normalize_and_fades_compose_in_one_chain() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--in", "0", "--out", "2"]);
    s.ok(&[
        "sequence",
        "audio",
        "--normalize",
        "--fade-in",
        "0.5",
        "--fade-out",
        "0.5",
    ]);
    s.export("post-fade.mp4");
    s.assert_dur("post-fade.mp4", 4.0, "the full chain keeps the length");
    assert_eq!(s.audio_streams("post-fade.mp4"), ["aac"]);
    assert_eq!(s.audio_sample_rate("post-fade.mp4"), 48_000);
    let head = s.audio_mean_volume("post-fade.mp4", 0.0, 0.1);
    let middle = s.audio_mean_volume("post-fade.mp4", 2.0, 0.2);
    let tail = s.audio_mean_volume("post-fade.mp4", 3.9, 0.1);
    assert!(
        head < middle - 4.0,
        "normalize + fade-in: head {head:.1} dB vs middle {middle:.1} dB"
    );
    assert!(
        tail < middle - 4.0,
        "normalize + fade-out: tail {tail:.1} dB vs middle {middle:.1} dB"
    );
}

/// Normalize measures once and applies one static gain: a quiet source and a
/// loud source keep their relative level. Dynamic loudnorm would pump the
/// quiet one up toward the loud one, shrinking the difference.
#[test]
fn static_normalize_keeps_the_relative_levels() {
    let s = Sandbox::new();
    for (name, volume) in [("quiet.mp4", "0.05"), ("loud.mp4", "8.0")] {
        let status = Command::new("ffmpeg")
            .current_dir(s.path())
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=gray:s=320x240:d=2:r=30",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency=1000:duration=2,volume={volume}"),
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                name,
            ])
            .status()
            .expect("spawn ffmpeg");
        assert!(status.success(), "generate {name}");
    }
    s.ok(&["init", "--force"]);
    s.ok(&["import", "quiet.mp4", "loud.mp4"]);
    s.ok(&["add", "quiet.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "loud.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["sequence", "audio", "--normalize"]);
    s.export("static.mp4");

    let quiet = s.audio_mean_volume("static.mp4", 0.8, 0.4);
    let loud = s.audio_mean_volume("static.mp4", 2.8, 0.4);
    assert!(
        loud - quiet > 15.0,
        "one static gain keeps the source difference: quiet {quiet:.1} dB, loud {loud:.1} dB"
    );
}
