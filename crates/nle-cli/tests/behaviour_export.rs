//! Behaviour: export reports, crops/effects and the audio mix.
//!

use nle_store::prelude::*;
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
fn a_relative_metachar_asset_path_exports_and_proxies() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    // Repoint just the red asset at a relative name that crosses the argv
    // quote/option/URL parsers (`:` protocol, `'`/`[`/`,`/`\` shell+graph
    // metacharacters), as a hand-authored file can (normal import
    // canonicalizes). Both the export graph and the monitor's proxy render
    // pass this asset to `-i`.
    let name = "a:b'c[d],e\\f.mp4";
    fs::copy(s.file("red.mp4"), s.file(name)).expect("copy to a metachar name");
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
        .path = std::path::PathBuf::from(name);
    project
        .save(&project_path)
        .expect("save the metachar asset");

    s.export("colon.mp4");
    s.assert_dur("colon.mp4", 6.0, "the metachar asset exports");

    // An effect makes the clip unexpressible as `edl://`, so `nile edl`
    // renders it through the same `-i` loop as the export.
    s.ok(&["effect", "eq", "--clip", "1"]);
    let edl = s.edl();
    assert!(
        edl.contains("/proxy/"),
        "the metachar asset proxies:\n{edl}"
    );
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

/// B1: a gap inserted at a dissolve's far edge moves with the incoming clip;
/// the old order left a black frame between the blend and that clip.
#[test]
fn a_gap_at_a_blend_far_edge_never_exports_black_between_the_blend_and_its_clip() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["import", "red.mp4", "blue.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4"]);
    s.ok(&["add", "blue.mp4", "--at", "5"]);
    s.ok(&["add", "green.mp4", "--at", "10"]);
    s.ok(&["transition", "--at", "5", "--frames", "12"]);
    s.ok(&["gap", "--at", "5", "--frames", "30"]);
    s.export("blend-gap.mp4");

    s.assert_dur(
        "blend-gap.mp4",
        15.6,
        "the inserted second grows the timeline",
    );
    s.assert_px("blend-gap.mp4", 5.0, BLACK, "the gap before the blend");
    s.assert_px_ne(
        "blend-gap.mp4",
        5.99,
        BLACK,
        "the blend's last frame is its incoming clip, not black",
    );
    s.assert_px("blend-gap.mp4", 6.2, BLUE, "blue follows the moved blend");
}

/// B2: an overwrite starting and ending inside a dissolve reclaims the
/// neighbours' handles instead of injecting black at the cut.
#[test]
fn an_overwrite_inside_a_blend_never_exports_black() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["import", "red.mp4", "blue.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4"]);
    s.ok(&["add", "blue.mp4", "--at", "5"]);
    s.ok(&["add", "green.mp4", "--at", "10"]);
    s.ok(&["transition", "--at", "5", "--frames", "30"]);
    s.ok(&["yank", "--clip", "1"]);
    s.ok(&["paste", "--at", "4.8"]);
    s.export("blend-overwrite.mp4");

    s.assert_px(
        "blend-overwrite.mp4",
        4.7,
        RED,
        "the left clip's reclaimed handle, not black",
    );
    s.assert_px(
        "blend-overwrite.mp4",
        8.9,
        BLUE,
        "the blue tail still follows",
    );
    s.assert_px("blend-overwrite.mp4", 9.5, GREEN, "green still follows");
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
