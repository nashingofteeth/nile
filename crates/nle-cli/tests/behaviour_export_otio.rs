//! `nile export-otio`: Resolve-compatible OTIO export through the CLI.

use nle_store::prelude::*;
mod common;

use common::{P, Sandbox};
use nle_core::{Project, Seconds};
use serde_json::{Value, json};

fn show_timeline(s: &Sandbox, project: &str) -> Value {
    let shown: Value =
        serde_json::from_str(&s.ok_on(project, &["show", "--json"])).expect("show JSON");
    shown["sequences"][0]["timeline"].clone()
}

#[test]
fn export_otio_writes_file_and_stdout_without_mutating_project() {
    let s = Sandbox::new();
    s.base();
    let before = std::fs::read(s.file(P)).expect("project bytes");
    let out = s.ok(&["export-otio", "out.otio"]);
    assert!(out.contains("exported out.otio"), "{out}");
    assert!(out.contains("1 track(s), 3 clip(s), 0 warning(s)"), "{out}");
    let doc: Value = serde_json::from_str(&s.read("out.otio")).expect("exported OTIO is JSON");
    assert_eq!(doc["OTIO_SCHEMA"], "Timeline.1");
    assert_eq!(doc["tracks"]["children"][0]["kind"], "Video");
    assert_eq!(
        doc["tracks"]["children"][0]["children"][0]["OTIO_SCHEMA"],
        "Clip.2"
    );
    assert_eq!(
        std::fs::read(s.file(P)).expect("project bytes after export"),
        before,
        "export does not touch nile.json"
    );

    let stdout = s.ok(&["export-otio", "-"]);
    let from_stdout: Value = serde_json::from_str(&stdout).expect("stdout OTIO JSON");
    assert_eq!(from_stdout, doc, "stdout matches the file payload");
}

#[test]
fn export_otio_selects_a_sequence_without_switching_active() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["sequence", "derive", "--from", "1", "--name", "Vertical"]);
    let out = s.ok(&["export-otio", "vertical.otio", "--sequence", "2"]);
    assert!(out.contains("exported vertical.otio"), "{out}");
    let doc: Value = serde_json::from_str(&s.read("vertical.otio")).expect("exported OTIO is JSON");
    assert_eq!(doc["name"], "Vertical");
    let listed = s.ok(&["sequence", "ls"]);
    assert!(
        listed
            .lines()
            .any(|line| line.contains("*") && line.contains("1")),
        "active sequence stays 1: {listed}"
    );
    assert!(!listed.contains("expanded"), "{listed}");
}

fn normalized_tracks(timeline: &Value) -> Value {
    let mut tracks = Vec::new();
    for track in timeline["tracks"].as_array().unwrap() {
        let mut segments = Vec::new();
        for segment in track["segments"].as_array().unwrap() {
            if let Some(gap) = segment.get("Gap") {
                segments.push(json!({"kind": "gap", "duration": gap["duration"]}));
            } else if let Some(clip) = segment.get("Clip") {
                segments.push(json!({
                    "kind": "clip",
                    "asset_in": clip["asset_in"],
                    "asset_out": clip["asset_out"],
                    "speed": clip["speed"],
                    "effects": clip["effects"],
                }));
            } else if let Some(tr) = segment.get("Transition") {
                let side = |side: &Value| {
                    side.get("Clip").map_or_else(
                        || side.clone(),
                        |c| {
                            json!({"Clip": {
                                "asset": c["asset"],
                                "src_in": c["src_in"],
                                "src_out": c["src_out"],
                                "effects": c["effects"],
                            }})
                        },
                    )
                };
                segments.push(json!({
                    "kind": "transition",
                    "dur": tr["dur"],
                    "blend": tr["kind"],
                    "a": side(&tr["a"]),
                    "b": side(&tr["b"]),
                }));
            } else {
                segments.push(segment.clone());
            }
        }
        tracks.push(json!({
            "kind": track["kind"],
            "muted": track["muted"],
            "segments": segments,
        }));
    }
    Value::Array(tracks)
}

#[test]
fn export_otio_round_trips_through_import_otio() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["gap", "--at", "1", "--frames", "15"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&[
        "add", "red.mp4", "--track", "3", "--at", "0", "--in", "0", "--out", "1",
    ]);
    s.ok(&["track", "mute", "3"]);
    s.ok(&["speed", "2", "50"]);
    let before = show_timeline(&s, P);
    s.ok(&["export-otio", "out.otio"]);
    let exported: Value = serde_json::from_str(&s.read("out.otio")).unwrap();
    let tracks = exported["tracks"]["children"].as_array().unwrap();
    let kinds: Vec<&str> = tracks.iter().map(|t| t["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["Video", "Video", "Audio"]);
    assert_eq!(tracks[2]["enabled"], false, "muted audio track");
    s.ok_on("round.json", &["import-otio", "out.otio"]);
    let after = show_timeline(&s, "round.json");
    assert_eq!(
        normalized_tracks(&after),
        normalized_tracks(&before),
        "cuts, gaps, track order/kinds and mute state round-trip through export-otio -> import-otio"
    );
}

#[test]
fn export_otio_round_trips_an_audio_only_timeline() {
    let s = Sandbox::new();
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (asset, _) = p
        .add_asset(
            s.file("audio_only.m4a"),
            nle_core::testing::Probe::new()
                .audio_only()
                .duration("2")
                .build(),
        )
        .expect("audio asset");
    let audio = p.timeline.add_track(nle_core::timeline::TrackKind::Audio);
    p.timeline.tracks[audio].segments = vec![nle_core::timeline::Segment::Clip(
        nle_core::Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1)),
    )];
    p.save(&s.file(P)).expect("save audio-only project");
    let before = show_timeline(&s, P);

    s.ok(&["export-otio", "out.otio"]);
    let doc: Value = serde_json::from_str(&s.read("out.otio")).unwrap();
    let tracks = doc["tracks"]["children"].as_array().unwrap();
    assert_eq!(tracks[0]["kind"], "Video");
    assert!(tracks[0]["children"].as_array().unwrap().is_empty());
    assert_eq!(tracks[1]["kind"], "Audio");

    s.ok_on(
        "round.json",
        &["import-otio", "out.otio", "--size", "320x240"],
    );
    let after = show_timeline(&s, "round.json");
    assert_eq!(
        normalized_tracks(&after),
        normalized_tracks(&before),
        "an audio-only timeline round-trips export-otio -> import-otio with its empty base video track"
    );
}

#[test]
fn export_otio_warns_on_lossy_mappings_and_strict_refuses_without_writing() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.2"]);
    let project_before = std::fs::read(s.file(P)).expect("project bytes");
    s.write("keep.otio", "keep me");

    let refused = s.err(&["export-otio", "keep.otio", "--strict"]);
    assert!(
        refused.contains("lossy: track #1: clip #1 effect eq"),
        "{refused}"
    );
    assert!(refused.contains("OTIO export refused"), "{refused}");
    assert_eq!(s.read("keep.otio"), "keep me", "strict wrote nothing");
    assert_eq!(
        std::fs::read(s.file(P)).expect("project bytes"),
        project_before,
        "strict did not touch the project"
    );

    let out = s.run(&["export-otio", "keep.otio"]);
    assert!(out.status.success(), "default lossy export succeeds");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("warning: track #1: clip #1 effect eq not exported"),
        "{stderr}"
    );
    let doc: Value = serde_json::from_str(&s.read("keep.otio")).expect("lossy OTIO JSON");
    assert_eq!(doc["OTIO_SCHEMA"], "Timeline.1");
    assert!(doc["tracks"]["children"][0]["children"][0].is_object());
}

#[test]
fn export_otio_bake_effects_renders_a_top_track_and_clears_effect_warnings() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["effect", "scale", "--clip", "1", "--w", "80", "--h", "80"]);
    let out = s.ok(&["export-otio", "baked.otio", "--bake-effects", "--strict"]);
    assert!(out.contains("2 track(s), 4 clip(s), 0 warning(s)"), "{out}");
    let doc: Value = serde_json::from_str(&s.read("baked.otio")).expect("OTIO JSON");
    let tracks = doc["tracks"]["children"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0]["name"], "V1");
    assert_eq!(tracks[0]["children"].as_array().unwrap().len(), 3);
    assert_eq!(tracks[1]["name"], "V2");
    let baked = &tracks[1]["children"][0];
    assert_eq!(baked["OTIO_SCHEMA"], "Clip.2");
    assert_eq!(baked["source_range"]["duration"]["value"], 60);
    assert_eq!(baked["source_range"]["start_time"]["value"], 0);
    let url = baked["media_references"]["DEFAULT_MEDIA"]["target_url"]
        .as_str()
        .expect("baked url");
    assert!(url.ends_with("/.baked.otio-media/span-000.mp4"), "{url}");
    let path = url.strip_prefix("file://").expect("file url");
    assert!(std::path::Path::new(path).is_file(), "baked media exists");
    assert!(
        !doc.to_string().contains("\"effects\": [{"), // effects cleared from export clone
        "{doc}"
    );
}

#[test]
fn export_otio_bake_widens_spans_to_contain_transitions() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["transition", "dissolve", "--at", "2", "--frames", "30"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "0.5",
        "--in",
        "0",
        "--out",
        "1",
    ]);
    let shown: Value = serde_json::from_str(&s.ok(&["show", "--json"])).unwrap();
    let clip_id = shown["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|segment| segment.get("Clip").map(|c| c["id"].as_u64().unwrap()))
        .unwrap();
    s.ok(&[
        "effect",
        "scale",
        "--clip",
        &clip_id.to_string(),
        "--w",
        "80",
        "--h",
        "80",
    ]);
    s.ok(&["export-otio", "out.otio", "--bake-effects", "--strict"]);
    let doc: Value = serde_json::from_str(&s.read("out.otio")).unwrap();
    let tracks = doc["tracks"]["children"].as_array().unwrap();
    let baked_track = tracks.last().unwrap();
    assert_eq!(baked_track["kind"], "Video");
    let baked = baked_track["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|child| child["OTIO_SCHEMA"] == "Clip.2")
        .expect("baked clip");
    // Effect clip 0.5..1.5 straddles the dissolve 1..2; the baked span must
    // contain the whole transition, not cut through it.
    assert_eq!(baked["source_range"]["duration"]["value"], 45);
    assert_eq!(baked["source_range"]["start_time"]["value"], 0);
}

#[test]
fn export_otio_bake_strict_failure_leaves_no_media_and_rebake_sweeps_stale() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "scale", "--clip", "1", "--w", "80", "--h", "80"]);
    s.ok(&["text", "add", "Card", "--at", "1", "--frames", "15"]);
    let refused = s.err(&["export-otio", "out.otio", "--bake-effects", "--strict"]);
    assert!(refused.contains("OTIO export refused"), "{refused}");
    assert!(
        !s.file(".out.otio-media").exists(),
        "strict refusal must not leave rendered media"
    );

    // Default bake succeeds and writes only the span files it needs; a smaller
    // second bake must sweep the stale extra span file and its old backup.
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "scale", "--clip", "1", "--w", "80", "--h", "80"]);
    s.ok(&["effect", "scale", "--clip", "3", "--w", "80", "--h", "80"]);
    s.ok(&["export-otio", "out.otio", "--bake-effects"]);
    assert!(s.file(".out.otio-media/span-000.mp4").exists());
    assert!(s.file(".out.otio-media/span-001.mp4").exists());
    let old_span = std::fs::read(s.file(".out.otio-media/span-000.mp4")).unwrap();
    s.ok(&["effect", "scale", "--clip", "1", "--w", "50", "--h", "50"]);
    s.ok(&["effect", "rm", "--clip", "3", "--index", "0"]);
    s.ok(&["export-otio", "out.otio", "--bake-effects"]);
    assert!(s.file(".out.otio-media/span-000.mp4").exists());
    assert_ne!(
        std::fs::read(s.file(".out.otio-media/span-000.mp4")).unwrap(),
        old_span,
        "successful re-bake replaces old media"
    );
    assert!(
        !s.file(".out.otio-media/span-001.mp4").exists(),
        "stale span media swept"
    );
    let media_entries = |s: &Sandbox| -> Vec<String> {
        std::fs::read_dir(s.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".out.otio-media"))
            .collect()
    };
    assert_eq!(
        media_entries(&s),
        vec![".out.otio-media".to_string()],
        "successful publish removes its backup and any temp media"
    );
    s.ok(&["effect", "rm", "--clip", "1", "--index", "0"]);
    s.ok(&["export-otio", "out.otio", "--bake-effects"]);
    assert!(
        !s.file(".out.otio-media").exists(),
        "a re-bake with no effect spans removes the stale media directory"
    );
    assert!(
        media_entries(&s).is_empty(),
        "an effect-less re-bake leaves no media backup or temp directory"
    );
}

#[test]
fn export_otio_bake_render_failure_sweeps_the_temp_directory() {
    let s = Sandbox::new();
    s.local_base();
    s.ok(&["effect", "scale", "--clip", "1", "--w", "80", "--h", "80"]);
    std::fs::remove_file(s.file("red.mp4")).expect("remove source");
    let out = s.run(&["export-otio", "broken.otio", "--bake-effects"]);
    assert!(!out.status.success(), "baking a missing source fails");
    let leftovers: Vec<String> = std::fs::read_dir(s.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".broken.otio-media"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "failed bake leaves neither final nor temp media: {leftovers:?}"
    );
}

#[cfg(unix)]
#[test]
fn export_otio_bake_uses_deliverable_keyed_quality() {
    use std::os::unix::fs::PermissionsExt;

    let s = Sandbox::new();
    s.base();
    // Keyed effects force the frame-pass stack where preview quality is 1x
    // and deliverable quality supersamples at 2x (640x480 for 320x240 media).
    s.ok(&["effect", "crop", "--clip", "1", "--x", "0", "--w", "100"]);
    s.ok(&[
        "effect", "crop", "--clip", "1", "--at", "1", "--x", "50", "--w", "50", "--ease", "linear",
    ]);

    // Wrap ffmpeg to capture the exact filter graph the baker compiles while
    // still executing the real binary for the render.
    let real_ffmpeg = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|dir| dir.join("ffmpeg"))
        .find(|path| path.is_file())
        .expect("ffmpeg on PATH");
    let bin = s.file("fake-bin");
    std::fs::create_dir(&bin).unwrap();
    let wrapper = bin.join("ffmpeg");
    std::fs::write(
        &wrapper,
        "#!/bin/sh\nprev=\nfor arg in \"$@\"; do\n\
         if [ \"$prev\" = \"-/filter_complex\" ]; then cp \"$arg\" \"$NILE_BAKE_GRAPH\"; fi\n\
         prev=\"$arg\"\ndone\nexec \"$NILE_REAL_FFMPEG\" \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    let capture = s.file("bake-graph.txt");
    let out = s.run_with_env(
        &[
            ("PATH", &format!("{}:{old_path}", bin.display())),
            ("NILE_REAL_FFMPEG", real_ffmpeg.to_str().unwrap()),
            ("NILE_BAKE_GRAPH", capture.to_str().unwrap()),
        ],
        &["export-otio", "out.otio", "--bake-effects"],
    );
    assert!(
        out.status.success(),
        "bake failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let graph = std::fs::read_to_string(&capture).expect("captured bake graph");
    assert!(
        graph.contains("scale=640:480"),
        "bake compiles deliverable 2x keyed passes, not preview 1x: {graph}"
    );
}

#[test]
fn export_otio_bake_write_failure_preserves_previous_media() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "scale", "--clip", "1", "--w", "80", "--h", "80"]);
    s.ok(&["effect", "scale", "--clip", "3", "--w", "80", "--h", "80"]);
    s.ok(&["export-otio", "out.otio", "--bake-effects"]);
    let old_span = s.file(".out.otio-media/span-000.mp4");
    let old_bytes = std::fs::read(&old_span).expect("previous span media");
    assert!(s.file(".out.otio-media/span-001.mp4").exists());

    // The next bake would publish only span-000; make the OTIO write fail by
    // replacing the output file with a directory.
    s.ok(&["effect", "rm", "--clip", "3", "--index", "0"]);
    std::fs::remove_file(s.file("out.otio")).unwrap();
    std::fs::create_dir(s.file("out.otio")).unwrap();
    let out = s.run(&["export-otio", "out.otio", "--bake-effects"]);
    assert!(!out.status.success(), "the OTIO write must fail");

    assert_eq!(
        std::fs::read(&old_span).expect("restored span media"),
        old_bytes,
        "the previous span-000 media is restored byte-for-byte"
    );
    assert!(
        s.file(".out.otio-media/span-001.mp4").exists(),
        "the previous media directory is restored whole"
    );
    let leftovers: Vec<String> = std::fs::read_dir(s.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".out.otio-media"))
        .collect();
    assert_eq!(
        leftovers,
        vec![".out.otio-media".to_string()],
        "no temp or backup media directories remain: {leftovers:?}"
    );
}

#[test]
fn export_otio_round_trips_a_literal_percent_hex_filename() {
    let s = Sandbox::new();
    std::fs::copy(s.file("red.mp4"), s.file("clip%20name.mp4")).expect("copy media");
    s.ok(&["init", "--force"]);
    s.ok(&["import", "clip%20name.mp4"]);
    s.ok(&["add", "clip%20name.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["export-otio", "raw.otio", "--strict"]);
    let doc: Value = serde_json::from_str(&s.read("raw.otio")).unwrap();
    let url = doc["tracks"]["children"][0]["children"][0]["media_references"]["DEFAULT_MEDIA"]
        ["target_url"]
        .as_str()
        .unwrap();
    assert!(url.ends_with("/clip%20name.mp4"), "raw URL kept: {url}");
    s.ok_on("round.json", &["import-otio", "raw.otio"]);
    let round = show_timeline(&s, "round.json");
    let clips = round["tracks"][0]["segments"].as_array().unwrap();
    assert_eq!(clips.len(), 1, "raw %XX filename re-imports: {round}");
}

#[test]
fn export_otio_bake_track_stays_above_later_video_tracks() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "audio"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add", "blue.mp4", "--track", "3", "--at", "0", "--in", "0", "--out", "1",
    ]);
    s.ok(&["effect", "scale", "--clip", "4", "--w", "50", "--h", "50"]);
    s.ok(&["export-otio", "out.otio", "--bake-effects", "--strict"]);
    let doc: Value = serde_json::from_str(&s.read("out.otio")).unwrap();
    let tracks = doc["tracks"]["children"].as_array().unwrap();
    let kinds: Vec<&str> = tracks.iter().map(|t| t["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, vec!["Video", "Video", "Video", "Audio"]);
    let top_video = tracks
        .iter()
        .rev()
        .find(|track| track["kind"] == "Video")
        .unwrap();
    let url = top_video["children"][0]["media_references"]["DEFAULT_MEDIA"]["target_url"]
        .as_str()
        .unwrap();
    assert!(url.ends_with("/.out.otio-media/span-000.mp4"), "{url}");
}

#[test]
fn export_otio_strict_accepts_a_mapped_dissolve_and_sequence_markers() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["transition", "dissolve", "--at", "2", "--frames", "15"]);
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "Intro",
        "--timeline",
        "--at",
        "0.5",
    ]);
    s.ok(&["annotation", "add", "--marker", "--timeline", "--at", "3.5"]);
    let out = s.ok(&["export-otio", "mapped.otio", "--strict"]);
    assert!(out.contains("0 warning(s)"), "{out}");
    let doc: Value = serde_json::from_str(&s.read("mapped.otio")).expect("OTIO JSON");
    let children = doc["tracks"]["children"][0]["children"]
        .as_array()
        .expect("track children");
    assert_eq!(children.len(), 4, "clip, transition, clip, clip");
    assert_eq!(children[1]["OTIO_SCHEMA"], "Transition.1");
    assert_eq!(children[1]["transition_type"], "SMPTE_Dissolve");
    assert_eq!(children[1]["in_offset"]["value"], 7);
    assert_eq!(children[1]["out_offset"]["value"], 8);
    assert_eq!(children[0]["source_range"]["duration"]["value"], 52);
    assert_eq!(children[2]["source_range"]["duration"]["value"], 53);
    assert_eq!(children[3]["source_range"]["duration"]["value"], 60);
    let markers = doc["tracks"]["markers"].as_array().expect("stack markers");
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0]["name"], "Intro");
    assert_eq!(markers[0]["marked_range"]["start_time"]["value"], 15);
    assert_eq!(markers[0]["marked_range"]["duration"]["value"], 0);
    assert_eq!(markers[1]["name"], "");
    assert_eq!(markers[1]["marked_range"]["start_time"]["value"], 105);
}

#[test]
fn export_otio_dissolve_and_markers_round_trip_through_import_otio() {
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6
    s.ok(&["transition", "dissolve", "--at", "2", "--frames", "15"]);
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "Intro",
        "--timeline",
        "--at",
        "0.5",
    ]);
    s.ok(&["annotation", "add", "--marker", "--timeline", "--at", "3.5"]);
    let before = show_timeline(&s, P);
    s.ok(&["export-otio", "mapped.otio", "--strict"]);
    s.ok_on("round.json", &["import-otio", "mapped.otio"]);
    let after = show_timeline(&s, "round.json");
    assert_eq!(
        normalized_tracks(&after),
        normalized_tracks(&before),
        "dissolve sides/rates and timeline round-trip through export-otio -> import-otio"
    );
    let shown: Value = serde_json::from_str(&s.ok_on("round.json", &["show", "--json"])).unwrap();
    let annotations = shown["annotations"].as_array().expect("annotations");
    assert_eq!(annotations.len(), 2, "{annotations:?}");
    assert_eq!(
        annotations[0]["kind"],
        json!({"kind": "marker", "text": "Intro"})
    );
    assert_eq!(
        annotations[0]["anchor"],
        json!({"on": "sequence", "time": "1/2"})
    );
    assert_eq!(annotations[1]["kind"], json!({"kind": "marker"}));
    assert_eq!(
        annotations[1]["anchor"],
        json!({"on": "sequence", "time": "7/2"})
    );
}

#[test]
fn import_otio_append_shifts_markers_and_keeps_existing_annotations() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "annotation",
        "add",
        "--marker",
        "Existing",
        "--timeline",
        "--at",
        "1",
    ]);
    let doc = Sandbox::new();
    doc.base();
    doc.ok(&[
        "annotation",
        "add",
        "--marker",
        "Appended",
        "--timeline",
        "--at",
        "0.5",
    ]);
    doc.ok(&["export-otio", "incoming.otio", "--strict"]);
    std::fs::write(
        s.file("incoming.otio"),
        std::fs::read(doc.file("incoming.otio")).unwrap(),
    )
    .unwrap();
    s.ok(&["import-otio", "incoming.otio", "--append"]);
    let shown: Value = serde_json::from_str(&s.ok(&["show", "--json"])).unwrap();
    let annotations = shown["annotations"].as_array().expect("annotations");
    assert_eq!(annotations.len(), 2, "{annotations:?}");
    assert_eq!(
        annotations[0]["anchor"],
        json!({"on": "sequence", "time": "1/1"})
    );
    assert_eq!(
        annotations[1]["anchor"],
        json!({"on": "sequence", "time": "13/2"}),
        "appended document marker shifts by the old 6 s end"
    );
}

#[test]
fn import_otio_percent_url_prefers_decoded_file_over_pooled_raw_name() {
    let s = Sandbox::new();
    std::fs::create_dir_all(s.file("media dir")).unwrap();
    std::fs::create_dir_all(s.file("other")).unwrap();
    std::fs::copy(s.file("red.mp4"), s.file("media dir/clip name.mp4")).unwrap();
    std::fs::copy(s.file("green.mp4"), s.file("other/clip%20name.mp4")).unwrap();
    let target = format!(
        "file://{}",
        s.file("media dir/clip name.mp4")
            .to_string_lossy()
            .replace(' ', "%20")
    );
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": "encoded",
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "children": [{
                "OTIO_SCHEMA": "Track.1",
                "name": "V1",
                "kind": "Video",
                "children": [{
                    "OTIO_SCHEMA": "Clip.1",
                    "name": "clip",
                    "media_reference": {
                        "OTIO_SCHEMA": "ExternalReference.1",
                        "target_url": target
                    },
                    "source_range": {
                        "OTIO_SCHEMA": "TimeRange.1",
                        "start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30},
                        "duration": {"OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30}
                    }
                }]
            }]
        }
    });
    s.write("encoded.otio", &serde_json::to_string_pretty(&doc).unwrap());
    s.ok(&[
        "import-otio",
        "encoded.otio",
        "--media",
        "other",
        "--fps",
        "30",
    ]);
    let project: Value = serde_json::from_str(&s.ok(&["show", "--json"])).unwrap();
    let paths: Vec<&str> = project["media"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|asset| asset["path"].as_str())
        .collect();
    assert!(
        paths
            .iter()
            .any(|path| path.ends_with("media dir/clip name.mp4")),
        "the existing decoded file wins over a pooled %XX decoy: {paths:?}"
    );
    let clip_asset =
        project["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["asset"]
            .as_u64()
            .unwrap() as usize;
    assert!(
        project["media"][clip_asset - 1]["path"]
            .as_str()
            .unwrap()
            .ends_with("media dir/clip name.mp4"),
        "the clip references the decoded file"
    );
}

#[test]
fn export_otio_keeps_nested_segments_as_typed_lossy_gaps_and_strict_refuses() {
    let s = Sandbox::new();
    s.base();
    let path = s.file(P);
    let mut project = Project::load(&path).expect("load base");
    let fps = project.fps;
    let video = project.video.clone();
    let child = project
        .add_sequence("Child", fps, video)
        .expect("child sequence");
    project.sequence_mut(child).unwrap().timeline.tracks = project.timeline.tracks.clone();
    project.timeline.video_track_mut().unwrap().segments =
        vec![nle_core::timeline::Segment::Sequence(
            nle_core::timeline::NestedSequence::new(
                1,
                child,
                Seconds::from_integer(0),
                Seconds::from_integer(2),
            ),
        )];
    project.save(&path).expect("save nested project");

    let refused = s.err(&["export-otio", "strict.otio", "--strict"]);
    assert!(
        refused.contains("lossy: track #1: nested sequence #1 not exported (left as gap)"),
        "{refused}"
    );
    assert!(refused.contains("OTIO export refused"), "{refused}");
    assert!(!s.file("strict.otio").exists(), "strict wrote nothing");

    let out = s.run(&["export-otio", "lossy.otio"]);
    assert!(out.status.success(), "non-strict export succeeds");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("warning: track #1: nested sequence #1 not exported (left as gap)"),
        "{stderr}"
    );
    let doc: Value = serde_json::from_str(&s.read("lossy.otio")).expect("OTIO JSON");
    let gap = &doc["tracks"]["children"][0]["children"][0];
    assert_eq!(gap["OTIO_SCHEMA"], "Gap.1");
    assert_eq!(gap["source_range"]["duration"]["value"], 60);
}
