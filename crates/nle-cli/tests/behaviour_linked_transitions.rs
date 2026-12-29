//! Behaviour: linked transition add/edit maps across linked video members,
//! gap-compensates audio members, refuses full-clip fades, fans effects out
//! to video members and keeps delete/range/trim around blends valid.

mod common;

use common::{GREEN, RED, Sandbox};
use serde_json::Value;

fn project(s: &Sandbox) -> Value {
    serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json")
}

fn segments(project: &Value, track: usize) -> Vec<Value> {
    project["sequences"][0]["timeline"]["tracks"][track]["segments"]
        .as_array()
        .expect("segments")
        .clone()
}

fn clip_ids(s: &Sandbox, track: usize) -> Vec<String> {
    segments(&project(s), track)
        .iter()
        .filter_map(|seg| seg.get("Clip"))
        .map(|clip| clip["id"].as_u64().expect("clip id").to_string())
        .collect()
}

/// Two cuts (A 0..4, B 4..8) linked across two video tracks and one audio
/// track: links A1+A2+AudioA and B1+B2+AudioB.
fn linked_trio() -> (Sandbox, Vec<String>, Vec<String>) {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&["track", "add", "audio"]);
    for track in 1..=3 {
        s.ok(&[
            "add",
            "red.mp4",
            "--track",
            &track.to_string(),
            "--at",
            "0",
            "--in",
            "0",
            "--out",
            "4",
        ]);
        s.ok(&[
            "add",
            "green.mp4",
            "--track",
            &track.to_string(),
            "--at",
            "4",
            "--in",
            "0",
            "--out",
            "4",
        ]);
    }
    let mut a = Vec::new();
    let mut b = Vec::new();
    for track in 0..3 {
        let ids = clip_ids(&s, track);
        assert_eq!(ids.len(), 2, "two clips on track {track}");
        a.push(ids[0].clone());
        b.push(ids[1].clone());
    }
    s.ok(&["link", &a[0], &a[1], &a[2]]);
    s.ok(&["link", &b[0], &b[1], &b[2]]);
    (s, a, b)
}

#[test]
fn linked_transition_maps_video_members_and_gap_compensates_audio() {
    let (s, _, _) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    let p = project(&s);
    for track in 0..2 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 3, "track {track}: {segs:?}");
        assert_eq!(segs[1]["Transition"]["dur"], "1/1");
        assert_eq!(segs[0]["Clip"]["asset_out"], "3/1");
        assert_eq!(segs[2]["Clip"]["asset_in"], "1/1");
    }
    let audio = segments(&p, 2);
    assert_eq!(audio.len(), 3, "{audio:?}");
    assert_eq!(audio[1]["Gap"]["duration"], "1/1");
    assert_eq!(audio[0]["Clip"]["asset_out"], "3/1");
    assert_eq!(audio[2]["Clip"]["asset_in"], "1/1");

    // Retime maps to both video blends and widens the audio compensation gap.
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "60"]);
    let p = project(&s);
    for track in 0..2 {
        assert_eq!(segments(&p, track)[1]["Transition"]["dur"], "2/1");
    }
    let audio = segments(&p, 2);
    assert_eq!(audio[1]["Gap"]["duration"], "2/1");
    assert_eq!(audio[0]["Clip"]["asset_out"], "2/1");
    assert_eq!(audio[2]["Clip"]["asset_in"], "2/1");
    s.ok(&["undo"]);
    let p = project(&s);
    for track in 0..2 {
        assert_eq!(segments(&p, track)[1]["Transition"]["dur"], "1/1");
    }
    s.ok(&["undo"]);
    let p = project(&s);
    for track in 0..2 {
        assert!(
            segments(&p, track)
                .iter()
                .all(|seg| seg.get("Transition").is_none())
        );
    }
    assert!(segments(&p, 2).iter().all(|seg| seg.get("Gap").is_none()));
}

#[test]
fn linked_fade_refuses_to_consume_a_clip_whole() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "audio"]);
    s.ok(&["add", "red.mp4", "--track", "1", "--in", "0", "--out", "4"]);
    s.ok(&["add", "red.mp4", "--track", "2", "--in", "0", "--out", "4"]);
    s.ok(&["link", "1", "2"]);
    let err = s.err(&[
        "transition",
        "fade",
        "--track",
        "1",
        "--at",
        "4",
        "--frames",
        "120",
    ]);
    assert!(err.contains("consume linked clip"), "{err}");
    let p = project(&s);
    assert!(
        segments(&p, 0)
            .iter()
            .all(|seg| seg.get("Transition").is_none())
    );
    assert_eq!(segments(&p, 0).len(), 1);
}

#[test]
fn linked_effects_fan_out_and_blend_edits_stay_valid() {
    let (s, a, b) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&[
        "effect", "crop", "--clip", &a[0], "--x", "10", "--y", "10", "--w", "80", "--h", "80",
    ]);
    let p = project(&s);
    for track in 0..2 {
        let left = &segments(&p, track)[0]["Clip"];
        assert_eq!(
            left["effects"].as_array().unwrap().len(),
            1,
            "track {track}"
        );
        let side = &segments(&p, track)[1]["Transition"]["a"]["Clip"]["effects"];
        assert_eq!(side, &left["effects"], "transition side on track {track}");
    }
    assert!(
        segments(&p, 2)
            .iter()
            .filter_map(|seg| seg.get("Clip"))
            .all(|clip| clip["effects"].as_array().is_some_and(|e| e.is_empty()))
    );

    // Extract the first segment (A + its blend): linked peers remove the blend
    // and restore the surviving B handles, including the audio side.
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--track", "1"]);
    let p = project(&s);
    for track in 0..3 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 1, "track {track}: {segs:?}");
        assert_eq!(segs[0]["Clip"]["asset_in"], "0/1", "track {track}");
        assert_eq!(segs[0]["Clip"]["asset_out"], "4/1", "track {track}");
    }
    assert_eq!(clip_ids(&s, 0), vec![b[0].clone()]);

    // Undo restores the blend; ripple-deleting B removes it and restores A.
    s.ok(&["undo"]);
    let before = project(&s);
    assert_eq!(segments(&before, 0)[1]["Transition"]["dur"], "1/1");
    s.ok(&["delete", "--clip", &b[0], "--ripple"]);
    let p = project(&s);
    for track in 0..3 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 1, "track {track}: {segs:?}");
        assert_eq!(segs[0]["Clip"]["asset_in"], "0/1", "track {track}");
        assert_eq!(segs[0]["Clip"]["asset_out"], "4/1", "track {track}");
    }
}

fn assert_full_pair(s: &Sandbox, label: &str) {
    let p = project(s);
    for track in 0..3 {
        let segs = segments(&p, track);
        let clips: Vec<&Value> = segs.iter().filter_map(|seg| seg.get("Clip")).collect();
        assert_eq!(clips.len(), 2, "{label} track {track}: {segs:?}");
        assert_eq!(clips[0]["asset_in"], "0/1", "{label} A in track {track}");
        assert_eq!(clips[0]["asset_out"], "4/1", "{label} A out track {track}");
        assert_eq!(clips[1]["asset_in"], "0/1", "{label} B in track {track}");
        assert_eq!(clips[1]["asset_out"], "4/1", "{label} B out track {track}");
        assert!(
            segs.iter()
                .all(|seg| seg.get("Gap").is_none() && seg.get("Transition").is_none()),
            "{label} track {track}: {segs:?}"
        );
    }
}

#[test]
fn linked_range_from_audio_member_around_blend_matches_video() {
    let (s, _, _) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "0", "--track", "3"]);
    let p = project(&s);
    for track in 0..3 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 1, "track {track}: {segs:?}");
        assert_eq!(segs[0]["Clip"]["asset_in"], "0/1", "track {track}");
        assert_eq!(segs[0]["Clip"]["asset_out"], "4/1", "track {track}");
    }
}

#[test]
fn linked_transition_delete_maps_blends_and_audio_gap() {
    let (s, _, _) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&["delete", "--from-seg", "1", "--to-seg", "1", "--track", "1"]);
    assert_full_pair(&s, "extract transition");

    s.ok(&["undo"]);
    s.ok(&[
        "delete",
        "--from-seg",
        "1",
        "--to-seg",
        "1",
        "--track",
        "1",
        "--lift",
    ]);
    let p = project(&s);
    for track in 0..3 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 3, "track {track}: {segs:?}");
        assert_eq!(segs[0]["Clip"]["asset_out"], "3/1", "track {track}");
        assert_eq!(segs[1]["Gap"]["duration"], "1/1", "track {track}");
        assert_eq!(segs[2]["Clip"]["asset_in"], "1/1", "track {track}");
    }
}

#[test]
fn linked_transition_delete_restores_shared_audio_gap_once() {
    let (s, _, _) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&["delete", "--from-seg", "1", "--to-seg", "1", "--track", "1"]);
    assert_full_pair(&s, "shared gap restored once");
}

#[test]
fn linked_range_extract_spanning_both_blend_sides_removes_audio_gap() {
    let (s, _, _) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&["delete", "--from-seg", "0", "--to-seg", "2", "--track", "1"]);
    let p = project(&s);
    for track in 0..3 {
        assert!(
            segments(&p, track).is_empty(),
            "track {track}: {:?}",
            segments(&p, track)
        );
    }
}

#[test]
fn delete_unlinked_clip_beside_linked_transition_restores_peer_blends_and_audio() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&["track", "add", "audio"]);
    for track in 1..=3 {
        s.ok(&[
            "add",
            "red.mp4",
            "--track",
            &track.to_string(),
            "--at",
            "0",
            "--in",
            "0",
            "--out",
            "4",
        ]);
    }
    let a: Vec<String> = (0..3).map(|track| clip_ids(&s, track)[0].clone()).collect();
    s.ok(&["link", &a[0], &a[1], &a[2]]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "4",
        "--in",
        "0",
        "--out",
        "4",
    ]);
    let green_id = clip_ids(&s, 0)[1].clone();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&["delete", "--clip", &green_id, "--ripple"]);
    let p = project(&s);
    for track in 0..3 {
        let segs = segments(&p, track);
        assert_eq!(segs.len(), 1, "track {track}: {segs:?}");
        assert_eq!(segs[0]["Clip"]["asset_in"], "0/1", "track {track}");
        assert_eq!(segs[0]["Clip"]["asset_out"], "4/1", "track {track}");
    }
}

#[test]
fn linked_speed_reconciles_transition_audio_gap_and_exports() {
    let (s, a, _) = linked_trio();
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    s.ok(&["speed", &a[0], "200"]);
    let p = project(&s);
    let audio = segments(&p, 2);
    assert_eq!(audio.len(), 3, "{audio:?}");
    assert_eq!(audio[0]["Clip"]["speed"], "2/1");
    assert_eq!(audio[0]["Clip"]["asset_out"], "2/1");
    assert_eq!(audio[1]["Gap"]["duration"], "1/1");
    assert_eq!(audio[2]["Clip"]["asset_in"], "1/1");
    for track in 0..2 {
        let segs = segments(&p, track);
        assert_eq!(segs[0]["Clip"]["asset_out"], "2/1", "track {track}");
        assert_eq!(segs[1]["Transition"]["dur"], "1/1", "track {track}");
        assert_eq!(segs[2]["Clip"]["asset_in"], "1/1", "track {track}");
    }

    let before = project(&s);
    let history: Value = serde_json::from_str(&s.ok(&["history", "--json"])).unwrap();
    let depth = history["depth"].as_u64().expect("history depth");
    let noop = s.ok(&["speed", &a[0], "200"]);
    assert!(noop.contains("unchanged"), "{noop}");
    let history: Value = serde_json::from_str(&s.ok(&["history", "--json"])).unwrap();
    assert_eq!(
        history["depth"].as_u64(),
        Some(depth),
        "no-op adds no history"
    );
    assert_eq!(
        project(&s),
        before,
        "current linked rate leaves the project alone"
    );

    s.export("speed-gap.mp4");
    s.assert_dur("speed-gap.mp4", 5.0, "video and audio ends stay aligned");
    s.assert_px("speed-gap.mp4", 0.5, RED, "early A red");
    s.assert_px("speed-gap.mp4", 3.5, GREEN, "late B green");
    let edl = s.edl();
    assert!(edl.contains("/proxy/"), "transition proxy remains: {edl}");

    s.ok(&["undo"]);
    let p = project(&s);
    let audio = segments(&p, 2);
    assert_eq!(audio[0]["Clip"]["speed"], "1/1");
    assert_eq!(audio[0]["Clip"]["asset_out"], "3/1");
    assert_eq!(audio[1]["Gap"]["duration"], "1/1");
}

#[test]
fn right_only_linked_transition_aligns_audio_across_add_retime_speed_and_export() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "audio"]);
    for clip in [("red.mp4", "0", "4"), ("green.mp4", "4", "4")] {
        s.ok(&[
            "add", clip.0, "--track", "1", "--at", clip.1, "--in", "0", "--out", clip.2,
        ]);
    }
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "2",
    ]);
    s.ok(&["gap", "--track", "2", "--at", "2", "--frames", "60"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "4",
        "--in",
        "0",
        "--out",
        "4",
    ]);
    let video_green = clip_ids(&s, 0)[1].clone();
    let audio_green = clip_ids(&s, 1)[1].clone();
    s.ok(&["link", &video_green, &audio_green]);

    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "30"]);
    let p = project(&s);
    let video = segments(&p, 0);
    let audio = segments(&p, 1);
    assert_eq!(video[0]["Clip"]["asset_out"], "3/1");
    assert_eq!(video[1]["Transition"]["dur"], "1/1");
    assert_eq!(video[2]["Clip"]["asset_in"], "1/1");
    assert_eq!(audio[0]["Clip"]["asset_out"], "2/1");
    assert_eq!(audio[1]["Gap"]["duration"], "2/1", "pre-existing gap stays");
    assert_eq!(audio[2]["Clip"]["asset_in"], "1/1", "right audio aligns");

    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "60"]);
    let p = project(&s);
    assert_eq!(segments(&p, 0)[1]["Transition"]["dur"], "2/1");
    assert_eq!(segments(&p, 1)[1]["Gap"]["duration"], "2/1");
    assert_eq!(segments(&p, 1)[2]["Clip"]["asset_in"], "2/1");

    s.ok(&["speed", &video_green, "200"]);
    let p = project(&s);
    assert_eq!(segments(&p, 0)[2]["Clip"]["asset_in"], "1/15");
    assert_eq!(segments(&p, 1)[2]["Clip"]["asset_in"], "1/15");
    assert_eq!(segments(&p, 1)[2]["Clip"]["speed"], "2/1");
    assert_eq!(segments(&p, 1)[1]["Gap"]["duration"], "2/1");
    s.export("right-gap.mp4");
    s.assert_dur("right-gap.mp4", 179.0 / 30.0, "video and audio ends align");
    s.assert_px("right-gap.mp4", 0.5, RED, "early red video");
    s.assert_px("right-gap.mp4", 5.5, GREEN, "late green video");
}

#[test]
fn right_only_linked_transition_refuses_a_missing_or_short_audio_gap() {
    for (audio_left, gap_frames, frames) in [("4", None, "30"), ("3", Some("30"), "60")] {
        let s = Sandbox::new();
        s.ok(&["init"]);
        s.ok(&["track", "add", "audio"]);
        for clip in [("red.mp4", "0", "4"), ("green.mp4", "4", "4")] {
            s.ok(&[
                "add", clip.0, "--track", "1", "--at", clip.1, "--in", "0", "--out", clip.2,
            ]);
        }
        s.ok(&[
            "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", audio_left,
        ]);
        if let Some(gap_frames) = gap_frames {
            s.ok(&[
                "gap", "--track", "2", "--at", audio_left, "--frames", gap_frames,
            ]);
        }
        s.ok(&[
            "add",
            "green.mp4",
            "--track",
            "2",
            "--at",
            "4",
            "--in",
            "0",
            "--out",
            "4",
        ]);
        let video_green = clip_ids(&s, 0)[1].clone();
        let audio_green = clip_ids(&s, 1)[1].clone();
        s.ok(&["link", &video_green, &audio_green]);
        let before = project(&s);
        let err = s.err(&[
            "transition",
            "--track",
            "1",
            "--at",
            "4",
            "--frames",
            frames,
        ]);
        assert!(err.contains("linked audio blend gap"), "{err}");
        assert_eq!(project(&s), before);
    }
}

#[test]
fn unlinked_speed_reconciles_linked_transition_audio_gap_and_exports() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "audio"]);
    for clip in [("red.mp4", "0", "4"), ("green.mp4", "4", "4")] {
        s.ok(&[
            "add", clip.0, "--track", "1", "--at", clip.1, "--in", "0", "--out", clip.2,
        ]);
    }
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "0", "--in", "0", "--out", "1",
    ]);
    s.ok(&["gap", "--track", "2", "--at", "1", "--frames", "90"]);
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "2",
        "--at",
        "4",
        "--in",
        "0",
        "--out",
        "4",
    ]);
    let video_red = clip_ids(&s, 0)[0].clone();
    let video_green = clip_ids(&s, 0)[1].clone();
    let audio_green = clip_ids(&s, 1)[1].clone();
    s.ok(&["link", &video_green, &audio_green]);
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "60"]);

    s.ok(&["speed", &video_red, "200"]);
    let p = project(&s);
    let video = segments(&p, 0);
    let audio = segments(&p, 1);
    assert_eq!(video[0]["Clip"]["speed"], "2/1");
    assert_eq!(video[0]["Clip"]["asset_out"], "59/15");
    assert_eq!(video[1]["Transition"]["dur"], "1/30");
    assert_eq!(video[2]["Clip"]["asset_in"], "1/30");
    assert_eq!(audio[0]["Clip"]["asset_out"], "1/1");
    assert_eq!(
        audio[1]["Gap"]["duration"], "1/1",
        "gap follows transition end"
    );
    assert_eq!(
        audio[2]["Clip"]["asset_in"], "1/30",
        "linked audio follows video"
    );
    assert_eq!(audio[2]["Clip"]["speed"], "1/1");

    s.export("unlinked-speed-gap.mp4");
    s.assert_dur(
        "unlinked-speed-gap.mp4",
        179.0 / 30.0,
        "video/audio ends align",
    );
    s.assert_px("unlinked-speed-gap.mp4", 0.5, RED, "early red video");
    s.assert_px("unlinked-speed-gap.mp4", 5.0, GREEN, "late green video");

    s.ok(&["undo"]);
    let p = project(&s);
    let audio = segments(&p, 1);
    assert_eq!(audio[1]["Gap"]["duration"], "3/1");
    assert_eq!(audio[2]["Clip"]["asset_in"], "2/1");
    assert_eq!(segments(&p, 0)[0]["Clip"]["speed"], "1/1");
}

#[test]
fn unlinked_speed_reconciles_multicam_linked_transition_and_exports() {
    let s = Sandbox::new();
    s.ok(&["init"]);
    s.ok(&["track", "add", "video"]);
    s.ok(&["track", "add", "audio"]);
    for track in 1..=3 {
        s.ok(&[
            "add",
            "red.mp4",
            "--track",
            &track.to_string(),
            "--at",
            "0",
            "--in",
            "0",
            "--out",
            "4",
        ]);
    }
    s.ok(&[
        "add",
        "green.mp4",
        "--track",
        "1",
        "--at",
        "4",
        "--in",
        "0",
        "--out",
        "4",
    ]);
    let video_red = clip_ids(&s, 0)[0].clone();
    let video_second = clip_ids(&s, 1)[0].clone();
    let audio_red = clip_ids(&s, 2)[0].clone();
    let video_green = clip_ids(&s, 0)[1].clone();
    s.ok(&["link", &video_red, &video_second, &audio_red]);
    s.ok(&["transition", "--track", "1", "--at", "4", "--frames", "60"]);

    s.ok(&["speed", &video_green, "200"]);
    let p = project(&s);
    let first = segments(&p, 0);
    let second = segments(&p, 1);
    let audio = segments(&p, 2);
    assert_eq!(first[0]["Clip"]["asset_out"], "119/30");
    assert_eq!(first[1]["Transition"]["dur"], "1/30");
    assert_eq!(first[2]["Clip"]["asset_in"], "1/15");
    assert_eq!(first[2]["Clip"]["speed"], "2/1");
    assert_eq!(second[0]["Clip"]["asset_out"], "119/30");
    assert_eq!(second[1]["Transition"]["dur"], "1/30");
    assert_eq!(audio[0]["Clip"]["asset_out"], "119/30");
    assert_eq!(audio[1]["Gap"]["duration"], "1/30");

    s.export("multicam-unlinked-speed.mp4");
    s.assert_dur(
        "multicam-unlinked-speed.mp4",
        179.0 / 30.0,
        "multi-cam tracks keep the video end",
    );
    s.assert_px("multicam-unlinked-speed.mp4", 0.5, RED, "early red");
    s.assert_px("multicam-unlinked-speed.mp4", 5.0, GREEN, "late green");

    s.ok(&["undo"]);
    let p = project(&s);
    assert_eq!(segments(&p, 0)[1]["Transition"]["dur"], "2/1");
    assert_eq!(segments(&p, 1)[1]["Transition"]["dur"], "2/1");
    assert_eq!(segments(&p, 2)[1]["Gap"]["duration"], "2/1");
}
