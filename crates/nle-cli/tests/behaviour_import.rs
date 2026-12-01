//! Behaviour: importing recordings, EDLs and OTIO timelines.
//!

mod common;

use std::fs;

use common::*;

#[test]
fn import_group_creates_one_undoable_recording() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["import", "--group", "CAM 3", "red.mp4", "green.mp4"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["groups"][0]["name"], "CAM 3");
    assert_eq!(project["groups"][0]["parts"].as_array().unwrap().len(), 2);
    assert_eq!(project["media"].as_array().unwrap().len(), 2);
    assert!(s.ok(&["group", "ls"]).contains("CAM 3"));

    // One undo removes the group and both imported assets.
    s.ok(&["undo"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(project["groups"].as_array().unwrap().is_empty());
    assert!(project["media"].as_array().unwrap().is_empty());

    // Redo restores both, and removing the group leaves the assets pooled.
    s.ok(&["redo"]);
    s.ok(&["group", "rm", "1"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert!(project["groups"].as_array().unwrap().is_empty());
    assert_eq!(project["media"].as_array().unwrap().len(), 2);
    s.ok(&["undo"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&s.ok(&["show", "--json"])).unwrap()["groups"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// One cut from each of two files, for the importer `--group` cases.
const PAIR_EDL: &str = "\
TITLE: pair
FCM: NON-DROP FRAME

001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00
* FROM CLIP NAME: red.mp4
002  AX  V  C  00:00:00:00 00:00:01:00 01:00:01:00 01:00:02:00
* FROM CLIP NAME: green.mp4
";

#[test]
fn import_edl_group_resolves_bare_part_names() {
    let s = Sandbox::new();
    s.write("pair.edl", PAIR_EDL);
    s.ok(&[
        "import-edl",
        "pair.edl",
        "--media",
        ".",
        "--group",
        "PAIR=red.mp4,green.mp4",
    ]);
    let listing = s.ok(&["group", "ls"]);
    assert!(listing.contains("PAIR"), "{listing}");
    assert!(listing.contains("2 part(s)"), "{listing}");
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["groups"][0]["name"], "PAIR");
}

#[test]
fn import_edl_group_refuses_a_missing_part() {
    let s = Sandbox::new();
    s.write("pair.edl", PAIR_EDL);
    let out = s.run(&[
        "import-edl",
        "pair.edl",
        "--media",
        ".",
        "--group",
        "PAIR=red.mp4,missing.mp4",
    ]);
    let text = merged(&out);
    assert!(!out.status.success(), "a missing part is fatal:\n{text}");
    assert!(text.contains("missing.mp4"), "the part is named:\n{text}");
    assert!(!s.file(P).exists(), "no project was written");
}

#[test]
fn import_edl_group_parts_can_fill_an_empty_media_dir() {
    let s = Sandbox::new();
    std::fs::create_dir(s.path().join("empty")).unwrap();
    s.write("pair.edl", PAIR_EDL);
    s.ok(&[
        "import-edl",
        "pair.edl",
        "--media",
        "empty",
        "--group",
        "PAIR=red.mp4,green.mp4",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["groups"][0]["name"], "PAIR");
    assert_eq!(
        project["media"].as_array().unwrap().len(),
        2,
        "the explicit parts are the pool"
    );
    assert_eq!(
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "the reels resolve from the pooled parts"
    );
}

/// The clip paths moved, but `--group` names the real files: the OTIO
/// importer pools group parts before it resolves clips, so the pooled-name
/// fallback finds them (as the EDL importer already did).
#[test]
fn import_otio_group_parts_resolve_moved_clips() {
    let s = Sandbox::new();
    s.write(
        "moved.otio",
        r#"{
  "OTIO_SCHEMA": "Timeline.1",
  "name": "moved",
  "tracks": {
    "OTIO_SCHEMA": "Stack.1",
    "children": [{
      "OTIO_SCHEMA": "Track.1",
      "name": "Program",
      "kind": "Video",
      "children": [
        {
          "OTIO_SCHEMA": "Clip.1",
          "name": "red",
          "media_reference": {
            "OTIO_SCHEMA": "ExternalReference.1",
            "target_url": "/moved/red.mp4"
          },
          "source_range": {
            "OTIO_SCHEMA": "TimeRange.1",
            "start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30},
            "duration": {"OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30}
          }
        },
        {
          "OTIO_SCHEMA": "Clip.1",
          "name": "green",
          "media_reference": {
            "OTIO_SCHEMA": "ExternalReference.1",
            "target_url": "/moved/green.mp4"
          },
          "source_range": {
            "OTIO_SCHEMA": "TimeRange.1",
            "start_time": {"OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30},
            "duration": {"OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30}
          }
        }
      ]
    }]
  }
}"#,
    );
    s.ok(&[
        "import-otio",
        "moved.otio",
        "--group",
        "PAIR=red.mp4,green.mp4",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["groups"][0]["name"], "PAIR");
    assert_eq!(
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "both moved clips resolved through the pooled parts"
    );
}

#[test]
fn head_material_reaches_back_past_time_zero() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "1", "--out", "3"]);
    s.ok(&["extend", "--clip", "1", "--edge", "in", "--to", "-1"]);
    s.export("h.mp4");
    s.assert_px("h.mp4", 0.5, RED, "the prepended source plays from 0");
    s.assert_dur("h.mp4", 3.0, "3 s");
}

const EDL: &str = "\
TITLE: e
FCM: NON-DROP FRAME

001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00
* FROM CLIP NAME: red.mp4
002  AX  V  C  00:00:00:00 00:00:01:00 01:00:02:00 01:00:03:00
* FROM CLIP NAME: blue.mp4
";

#[test]
fn edl_import_round_trip() {
    let s = Sandbox::new();
    s.write("e.edl", EDL);
    s.ok(&["import-edl", "e.edl", "--media", ".", "--force"]);
    s.export("edl.mp4");
    s.assert_px("edl.mp4", 0.5, RED, "EDL event 1");
    s.assert_px("edl.mp4", 1.5, BLACK, "the record gap");
    s.assert_px("edl.mp4", 2.5, BLUE, "EDL event 2");
}

/// An EDL whose source out-point runs past the file is clamped to the media
/// (as OTIO and detect-edits are), so the model and the export agree.
#[test]
fn edl_import_clamps_to_the_media() {
    let s = Sandbox::new();
    // red.mp4 is 5 s; this event claims a 9 s source span.
    s.write(
        "e.edl",
        "TITLE: t\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:09:00 01:00:00:00 01:00:09:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    s.ok(&["import-edl", "e.edl", "--media", ".", "--force"]);
    let show = s.show();
    assert!(
        show.contains("5 s"),
        "the model is clamped to the file: {show}"
    );
    s.export("edl-clamp.mp4");
    s.assert_dur("edl-clamp.mp4", 5.0, "the export matches the clamped model");
}

/// A conform EDL with a dissolve and a wipe imports as hard cuts (each
/// reported), rather than sinking the whole list.
#[test]
fn edl_import_degrades_transitions_to_cuts() {
    let s = Sandbox::new();
    s.write(
        "e.edl",
        "TITLE: t\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C       00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n\
         * FROM CLIP NAME: red.mp4\n\
         002  AX  V  D  030  00:00:00:00 00:00:02:00 01:00:02:00 01:00:04:00\n\
         * FROM CLIP NAME: blue.mp4\n\
         003  AX  V  W001 030  00:00:00:00 00:00:02:00 01:00:04:00 01:00:06:00\n\
         * FROM CLIP NAME: green.mp4\n",
    );
    let out = s.run(&["import-edl", "e.edl", "--media", ".", "--force"]);
    let text = merged(&out);
    assert!(out.status.success(), "the import should succeed:\n{text}");
    assert!(
        text.contains("imported as a cut"),
        "the non-cut events are reported:\n{text}"
    );
    // The record span is kept whole: three adjacent 2 s cuts.
    let show = s.show();
    assert!(show.contains("6 s"), "the timeline is 6 s: {show}");
    s.export("edl-degrade.mp4");
    s.assert_dur("edl-degrade.mp4", 6.0, "three 2 s cuts");
    s.assert_px("edl-degrade.mp4", 1.0, RED, "event 1");
    s.assert_px("edl-degrade.mp4", 3.0, BLUE, "the dissolve, now a cut");
    s.assert_px("edl-degrade.mp4", 5.0, GREEN, "the wipe, now a cut");
}

/// A black event (`BL`) is empty space, not a clip — the fuzzy reel matcher
/// used to latch it onto `blue.mp4`.
#[test]
fn edl_black_reel_becomes_a_gap() {
    let s = Sandbox::new();
    s.write(
        "e.edl",
        "TITLE: t\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n\
         * FROM CLIP NAME: red.mp4\n\
         002  BL  V  C  00:00:00:00 00:00:01:00 01:00:02:00 01:00:03:00\n",
    );
    s.ok(&["import-edl", "e.edl", "--media", ".", "--force"]);
    s.export("edl-black.mp4");
    s.assert_dur("edl-black.mp4", 3.0, "red + a 1 s black span");
    s.assert_px("edl-black.mp4", 1.0, RED, "event 1");
    s.assert_px(
        "edl-black.mp4",
        2.5,
        BLACK,
        "the BL event is black, not blue",
    );
}

const OTIO: &str = r#"{
  "OTIO_SCHEMA": "Timeline.1",
  "tracks": {
    "OTIO_SCHEMA": "Stack.1",
    "children": [
      {
        "OTIO_SCHEMA": "Track.1", "kind": "Video",
        "children": [
          { "OTIO_SCHEMA": "Clip.1",
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "red.mp4" },
            "source_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30 },
              "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 60, "rate": 30 } } },
          { "OTIO_SCHEMA": "Gap.1",
            "source_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30 },
              "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 30, "rate": 30 } } },
          { "OTIO_SCHEMA": "Clip.1",
            "media_reference": { "OTIO_SCHEMA": "ExternalReference.1", "target_url": "green.mp4" },
            "source_range": {
              "OTIO_SCHEMA": "TimeRange.1",
              "start_time": { "OTIO_SCHEMA": "RationalTime.1", "value": 0, "rate": 30 },
              "duration": { "OTIO_SCHEMA": "RationalTime.1", "value": 60, "rate": 30 } } }
        ]
      }
    ]
  }
}"#;

#[test]
fn otio_import_round_trip() {
    let s = Sandbox::new();
    s.write("e.otio", OTIO);
    s.ok(&["import-otio", "e.otio", "--force"]);
    s.export("otio.mp4");
    s.assert_px("otio.mp4", 1.0, RED, "OTIO clip 1");
    s.assert_px("otio.mp4", 2.5, BLACK, "the OTIO gap");
    s.assert_px("otio.mp4", 4.0, GREEN, "OTIO clip 2");
    s.assert_dur("otio.mp4", 5.0, "5 s");
}

/// `--append` adds after the current sequence end instead of replacing it.
/// The imported record gap (event 2 starts one second late) lands after the
/// first appended clip, so the seam and the gap are both visible.
#[test]
fn edl_import_append_after_the_timeline() {
    let s = Sandbox::new();
    s.local_base();
    s.write(
        "extra.edl",
        "TITLE: extra\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: blue.mp4\n\
         002  AX  V  C  00:00:00:00 00:00:01:00 01:00:02:00 01:00:03:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    s.ok(&["import-edl", "extra.edl", "--media", ".", "--append"]);
    // The original three clips are untouched; the import starts at 6 s, its
    // interior record gap lands at 7–8 s.
    assert!(s.show().contains("9 s"), "6 s + 3 s: {}", s.show());
    s.export("edl-append.mp4");
    s.assert_dur("edl-append.mp4", 9.0, "the timeline grew, not replaced");
    s.assert_px("edl-append.mp4", 1.0, RED, "original event 1");
    s.assert_px("edl-append.mp4", 3.0, GREEN, "original event 2");
    s.assert_px("edl-append.mp4", 5.0, BLUE, "original event 3");
    s.assert_px("edl-append.mp4", 6.5, BLUE, "appended event 1");
    s.assert_px("edl-append.mp4", 7.5, BLACK, "the appended record gap");
    s.assert_px("edl-append.mp4", 8.5, RED, "appended event 2");
}

/// `--append --track N` targets a video track other than the base one; the
/// base sequence is left alone (the target is padded to the common end).
#[test]
fn edl_import_append_can_target_an_overlay_track() {
    let s = Sandbox::new();
    s.local_base();
    s.ok(&["track", "add", "video"]);
    s.write(
        "one.edl",
        "TITLE: one\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    s.ok(&[
        "import-edl",
        "one.edl",
        "--media",
        ".",
        "--append",
        "--track",
        "2",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(
        tracks[0]["segments"].as_array().unwrap().len(),
        3,
        "the base track did not change"
    );
    let overlay = tracks[1]["segments"].as_array().unwrap();
    assert_eq!(overlay.len(), 2, "padding gap + clip: {overlay:?}");
    assert!(overlay[0].get("Gap").is_some(), "the target was padded");
    assert!(
        overlay[1].get("Clip").is_some(),
        "the clip landed on track 2"
    );
}

/// An audio-only EDL imports as the model's smallest pictureless shape: an
/// empty base video track plus the audio track. No video clip is invented,
/// and the black canvas still exports because `--size` supplies the frame
/// geometry that audio-only media cannot.
#[test]
fn edl_import_audio_only() {
    let s = Sandbox::new();
    let media = s.path().join("audio-media");
    fs::create_dir(&media).unwrap();
    fs::copy(s.file("audio_only.m4a"), media.join("audio_only.m4a")).unwrap();
    s.write(
        "audio.edl",
        "TITLE: audio\nFCM: NON-DROP FRAME\n\n\
         001  MU  A  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: audio_only.m4a\n\
         002  MU  A  C  00:00:00:00 00:00:01:00 01:00:02:00 01:00:03:00\n\
         * FROM CLIP NAME: audio_only.m4a\n",
    );

    // A pictureless pool has no size to infer, and an unexportable project is
    // not a successful import: refuse before writing anything.
    let out = s.run(&[
        "import-edl",
        "audio.edl",
        "--media",
        "audio-media",
        "--fps",
        "30",
    ]);
    let text = merged(&out);
    assert!(!out.status.success(), "a missing size must refuse:\n{text}");
    assert!(text.contains("no video size known"), "{text}");
    assert!(text.contains("--size"), "{text}");
    assert!(!s.file(P).exists(), "the refusal wrote a project");

    s.ok(&[
        "import-edl",
        "audio.edl",
        "--media",
        "audio-media",
        "--fps",
        "30",
        "--size",
        "1280x720",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "empty video + audio");
    assert_eq!(tracks[0]["kind"], "Video");
    assert!(
        tracks[0]["segments"].as_array().unwrap().is_empty(),
        "no video material was invented: {}",
        tracks[0]
    );
    assert_eq!(tracks[1]["kind"], "Audio");
    let segments = tracks[1]["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 3, "clip, record gap, clip");
    assert!(segments[0].get("Clip").is_some());
    assert!(segments[1].get("Gap").is_some());
    let asset = segments[0]["Clip"]["asset"].as_u64().expect("asset id");
    let path = project["media"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"].as_u64() == Some(asset))
        .and_then(|a| a["path"].as_str())
        .expect("the audio asset");
    assert!(path.ends_with("audio_only.m4a"), "{path}");
    assert!(
        s.show().contains("3 s"),
        "audio drives the length: {}",
        s.show()
    );

    // The empty base video track is a black canvas, not an export blocker.
    s.export("audio-only.mp4");
    s.assert_dur("audio-only.mp4", 3.0, "audio-only timeline");
    assert_eq!(s.size("audio-only.mp4"), (1280, 720), "--size wins");
    assert!(s.has_audio("audio-only.mp4"), "the audio track was mixed");
    s.assert_px("audio-only.mp4", 0.5, BLACK, "no invented picture");
}

/// `--append` uses the same flag for OTIO: clips land after the current
/// sequence end, gaps included.
#[test]
fn otio_import_append_after_the_timeline() {
    let s = Sandbox::new();
    s.local_base();
    s.write("extra.otio", OTIO);
    s.ok(&["import-otio", "extra.otio", "--append"]);
    assert!(s.show().contains("11 s"), "6 s + 5 s: {}", s.show());
    s.export("otio-append.mp4");
    s.assert_dur("otio-append.mp4", 11.0, "the timeline grew, not replaced");
    s.assert_px("otio-append.mp4", 1.0, RED, "original clip 1");
    s.assert_px("otio-append.mp4", 5.0, BLUE, "original clip 3");
    s.assert_px("otio-append.mp4", 6.5, RED, "appended clip 1");
    s.assert_px("otio-append.mp4", 8.5, BLACK, "the appended OTIO gap");
    s.assert_px("otio-append.mp4", 10.0, GREEN, "appended clip 2");
}

/// A mixed EDL (picture plus a distinct audio event) appends both tracks at
/// the same end: the base video has no leading gap, the new audio track is
/// padded with one, so the pair starts together at 6 s.
#[test]
fn edl_import_append_mixed_video_and_audio_stays_aligned() {
    let s = Sandbox::new();
    s.local_base();
    s.write(
        "mixed.edl",
        "TITLE: mixed\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n\
         * FROM CLIP NAME: red.mp4\n\
         002  MU  A  C  00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n\
         * FROM CLIP NAME: audio_only.m4a\n",
    );
    s.ok(&["import-edl", "mixed.edl", "--media", ".", "--append"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(tracks.len(), 2, "video + appended audio track");
    let video = tracks[0]["segments"].as_array().unwrap();
    assert_eq!(video.len(), 4, "three base clips + the appended video clip");
    assert!(video[3].get("Clip").is_some());
    let audio = tracks[1]["segments"].as_array().unwrap();
    assert_eq!(audio.len(), 2, "padding gap + audio clip");
    assert_eq!(audio[0]["Gap"]["duration"], "6/1", "audio starts at 6 s");
    assert!(audio[1].get("Clip").is_some());

    s.export("mixed-append.mp4");
    s.assert_dur("mixed-append.mp4", 8.0, "both tracks run 6–8 s");
    s.assert_px("mixed-append.mp4", 6.5, RED, "the appended picture");
    assert!(
        s.has_audio("mixed-append.mp4"),
        "the appended audio is mixed"
    );
}

/// A disabled OTIO track keeps its mute state on append: it lands on the
/// existing muted track, not the unmuted base, and the unmuted track is
/// untouched. The muted clip contributes no picture.
#[test]
fn otio_import_append_preserves_mute() {
    let s = Sandbox::new();
    s.local_base();
    s.ok(&["track", "add", "video"]);
    s.ok(&["track", "mute", "2"]);
    s.write(
        "muted.otio",
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "enabled": false, "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "red.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30, "value": 0 },
                "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30, "value": 30 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": "red.mp4" } }
          ] }
        ] } }"#,
    );
    s.ok(&["import-otio", "muted.otio", "--append"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .unwrap();
    assert_eq!(
        tracks[0]["segments"].as_array().unwrap().len(),
        3,
        "the unmuted base track was untouched"
    );
    assert_eq!(tracks[1]["muted"], true, "the muted target stayed muted");
    let muted = tracks[1]["segments"].as_array().unwrap();
    assert_eq!(muted.len(), 2, "padding gap + clip");
    assert!(muted[0].get("Gap").is_some());
    assert!(muted[1].get("Clip").is_some());

    // The muted track extends the timeline to 7 s but contributes no picture.
    s.export("muted-append.mp4");
    s.assert_dur("muted-append.mp4", 7.0, "the muted clip still sets length");
    s.assert_px(
        "muted-append.mp4",
        6.5,
        BLACK,
        "a muted clip is not composited",
    );
}

/// An explicit `--track` whose mute state disagrees with the imported track is
/// refused, rather than silently changing what the user hears/sees.
#[test]
fn otio_import_append_refuses_a_track_mute_mismatch() {
    let s = Sandbox::new();
    s.local_base();
    s.ok(&["track", "add", "video"]);
    let before = s.read(P);
    s.write(
        "muted.otio",
        r#"{ "OTIO_SCHEMA": "Timeline.1", "tracks": { "OTIO_SCHEMA": "Stack.1", "children": [
          { "OTIO_SCHEMA": "Track.1", "kind": "Video", "enabled": false, "children": [
            { "OTIO_SCHEMA": "Clip.1", "name": "red.mp4",
              "source_range": { "OTIO_SCHEMA": "TimeRange.1",
                "start_time": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30, "value": 0 },
                "duration": { "OTIO_SCHEMA": "RationalTime.1", "rate": 30, "value": 30 } },
              "media_reference": { "OTIO_SCHEMA": "ExternalReference.1",
                "target_url": "red.mp4" } }
          ] }
        ] } }"#,
    );
    let text = s.err(&["import-otio", "muted.otio", "--append", "--track", "2"]);
    assert!(text.contains("mute state"), "{text}");
    assert_eq!(s.read(P), before, "the refusal wrote the project");
}

/// An append keeps the sequence's canvas; asking for a different `--size` is
/// the size equivalent of a conflicting `--fps`.
#[test]
fn import_append_refuses_a_conflicting_size() {
    let s = Sandbox::new();
    s.local_base();
    let before = s.read(P);
    s.write(
        "one.edl",
        "TITLE: one\nFCM: NON-DROP FRAME\n\n\
         001  AX  V  C  00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n\
         * FROM CLIP NAME: red.mp4\n",
    );
    let text = s.err(&[
        "import-edl",
        "one.edl",
        "--media",
        ".",
        "--append",
        "--size",
        "1280x720",
    ]);
    assert!(
        text.contains("--append keeps the project's 320x240"),
        "{text}"
    );
    assert_eq!(s.read(P), before, "the refusal wrote the project");
}

const ATEM_LOG: &str = include_str!("../../../fixtures/atem.jsonl");

fn atem_media(s: &Sandbox) {
    for (from, to) in [
        ("red.mp4", "cam_a.mp4"),
        ("green.mp4", "cam_b.mp4"),
        ("red.mp4", "cam_a_02.mp4"),
        ("green.mp4", "cam_b_02.mp4"),
    ] {
        fs::copy(s.file(from), s.file(to)).expect("copy ATEM media");
    }
}

#[test]
fn import_atem_builds_parts_groups_and_cuts() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);

    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let sequence = &project["sequences"][0];
    assert_eq!(sequence["fps"], "30/1");
    let clips: Vec<&serde_json::Value> = sequence["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .collect();
    assert_eq!(clips.len(), 4, "two parts, two cuts each");
    // The part-local source in-points: 0–2, 2–4, then 0–2, 2–3.
    let spans: Vec<(&str, &str)> = clips
        .iter()
        .map(|s| {
            let clip = &s["Clip"];
            (
                clip["asset_in"].as_str().expect("in"),
                clip["asset_out"].as_str().expect("out"),
            )
        })
        .collect();
    assert_eq!(
        spans,
        vec![
            ("0/1", "2/1"),
            ("2/1", "4/1"),
            ("0/1", "2/1"),
            ("2/1", "3/1")
        ]
    );

    let groups = project["groups"].as_array().expect("groups");
    assert_eq!(groups.len(), 2, "one group per camera");
    let names: Vec<&str> = groups.iter().map(|g| g["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["CAM 1", "CAM 2"]);
    assert_eq!(groups[0]["parts"].as_array().unwrap().len(), 2);
    assert_eq!(groups[1]["parts"].as_array().unwrap().len(), 2);

    s.ok(&["export", "-o", "atem.mp4"]);
    assert_eq!(s.frame_count("atem.mp4"), 210, "7 s at 30 fps");
}

#[test]
fn import_atem_appends_and_refuses_a_bad_log() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--fps", "30"]);
    s.ok(&["import-atem", "show.jsonl", "--media", ".", "--append"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let clips = project["sequences"][0]["timeline"]["tracks"][0]["segments"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(
        clips, 8,
        "append adds the same four cuts after the first pass"
    );

    let s = Sandbox::new();
    s.write("bad.jsonl", "not a log\n");
    let out = s.run(&["import-atem", "bad.jsonl", "--media", ".", "--fps", "30"]);
    let text = merged(&out);
    assert!(!out.status.success(), "{text}");
    assert!(!s.file(P).exists(), "no project was written");
}

#[test]
fn import_atem_places_audio_and_reads_a_manifest() {
    let s = Sandbox::new();
    atem_media(&s);
    s.write("show.jsonl", ATEM_LOG);
    s.ok(&[
        "import-atem",
        "show.jsonl",
        "--media",
        ".",
        "--fps",
        "30",
        "--audio",
        "audio_only.m4a",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    let tracks = project["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .expect("tracks");
    assert_eq!(tracks.len(), 2, "audio lands on a new track");
    assert_eq!(tracks[1]["kind"], "Audio");
    let audio = &tracks[1]["segments"][0]["Clip"];
    assert_eq!(audio["asset_in"], "0/1");
    assert_eq!(
        audio["asset_out"], "2/1",
        "the 2 s mic is clamped to its length"
    );

    // No --fps: the manifest supplies the grid. The log names a missing file;
    // the manifest's ISO supplies the real one.
    let s = Sandbox::new();
    atem_media(&s);
    s.write(
        "show.jsonl",
        "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"missing_a.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"missing_b.mp4\",\"startTimecode\":\"00:00:00:00\"}]}\n\
         {\"masterTimecode\":\"00:00:04:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":false}]}\n",
    );
    fs::create_dir_all(s.path().join(".clipgen")).unwrap();
    s.write(
        ".clipgen/manifest.json",
        r#"{"timelineFps":30,"isos":[{"cam":1,"part":1,"file":"cam_a.mp4","duration":4}]}"#,
    );
    s.ok(&["import-atem", "show.jsonl", "--media", "."]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(project["sequences"][0]["fps"], "30/1");
}
