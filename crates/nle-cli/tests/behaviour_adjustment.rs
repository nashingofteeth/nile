//! Behaviour: rendered adjustment layers over lower composites and black,
//! stacked order, keyed passes, span/track/above/mute isolation, CLI lifecycle
//! (split/trim/yank/paste/delete/undo/redo), show and OTIO/report behavior.

mod common;

use common::*;

fn adjustments(s: &Sandbox) -> Vec<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    v["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .expect("tracks")
        .iter()
        .flat_map(|t| t["segments"].as_array().expect("segments"))
        .filter_map(|seg| seg.get("Adjustment").cloned())
        .collect()
}

fn adjustment_id(s: &Sandbox, nth: usize) -> u32 {
    adjustments(s)[nth]["id"].as_u64().expect("adjustment id") as u32
}

#[test]
fn adjustment_grades_lower_composite_only_over_span_and_not_tracks_above() {
    let s = Sandbox::new();
    s.base(); // v1: red 0–2, green 2–4, blue 4–6
    s.ok(&["track", "add", "video"]); // v2
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "1",
        "--dur",
        "2",
        "--track",
        "2",
    ]);
    let id = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--saturation",
        "0",
    ]);
    // v3: a blue clip over 0.5–1.5 (the tail overlaps the adjustment span).
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add", "blue.mp4", "--at", "0.5", "--track", "3", "--in", "0", "--out", "1",
    ]);
    s.export("graded.mp4");

    // Before the span the lower red clip is untouched.
    s.assert_px("graded.mp4", 0.25, RED, "before the adjustment span");
    // A track above the adjustment is unaffected while the span is active.
    s.assert_px(
        "graded.mp4",
        1.2,
        BLUE,
        "upper track unaffected by adjustment",
    );
    // Between 1 and 3 the lower green composite is desaturated to grey.
    s.assert_look("graded.mp4", 2.5, Look::Grey, "lower composite desaturated");
    let grey = s.px("graded.mp4", 2.5);
    assert!(
        grey[0] > 20,
        "grey is the graded green, not black: {grey:?}"
    );
    // After the span the lower clips are back to normal (green at 3.5, blue
    // at 4.5).
    s.assert_px("graded.mp4", 3.5, GREEN, "after the adjustment span");
    s.assert_px("graded.mp4", 4.5, BLUE, "later lower clip untouched");
    assert_eq!(s.frame_count("graded.mp4"), 180, "timeline length held");
}

#[test]
fn stacked_adjustments_apply_bottom_to_top() {
    let s = Sandbox::new();
    s.base(); // v1 red 0–2
    s.ok(&["track", "add", "video"]); // v2
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "0",
        "--dur",
        "1",
        "--track",
        "2",
    ]);
    let lower = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "scale",
        "--clip",
        &lower.to_string(),
        "--w",
        "50",
        "--h",
        "50",
    ]);
    s.ok(&["track", "add", "video"]); // v3
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "0",
        "--dur",
        "1",
        "--track",
        "3",
    ]);
    let upper = adjustment_id(&s, 1);
    s.ok(&[
        "effect",
        "offset",
        "--clip",
        &upper.to_string(),
        "--x",
        "50",
        "--y",
        "0",
    ]);
    s.export("stacked.mp4");

    // Lower scales the composite to the centre (x 80..240); the upper then
    // shifts the whole canvas 50% right (160 px), so the visible red lands at
    // x 240..320. With the layers reversed the scaled picture would land at
    // x 160..240 and 260 would be black.
    s.assert_px_at("stacked.mp4", 0.5, 20, 120, BLACK, "left edge masked");
    s.assert_px_at(
        "stacked.mp4",
        0.5,
        260,
        120,
        RED,
        "upper layer shifts scaled picture",
    );
    s.assert_px_at(
        "stacked.mp4",
        0.5,
        300,
        120,
        RED,
        "shifted picture stays red",
    );
    s.assert_px_at("stacked.mp4", 0.5, 160, 120, BLACK, "vacated area is black");
    // Outside the span both adjustments are inactive: plain base clips.
    s.assert_px_at(
        "stacked.mp4",
        1.5,
        20,
        120,
        RED,
        "after span base red normal",
    );
    s.assert_px_at(
        "stacked.mp4",
        2.5,
        20,
        120,
        GREEN,
        "after span base green normal",
    );
    s.assert_px_at("stacked.mp4", 2.5, 300, 120, GREEN, "after span normal");
}

#[test]
fn keyed_adjustment_geometry_ramps_on_the_output_canvas() {
    let s = Sandbox::new();
    s.base(); // v1 red 0–2
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "0",
        "--dur",
        "2",
        "--track",
        "2",
    ]);
    let id = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "crop",
        "--clip",
        &id.to_string(),
        "--x",
        "0",
        "--w",
        "100",
    ]);
    s.ok(&[
        "effect",
        "crop",
        "--clip",
        &id.to_string(),
        "--at",
        "1",
        "--x",
        "50",
        "--w",
        "50",
    ]);
    // An upper video track must not add a frame to the keyed adjustment pass.
    s.ok(&["track", "add", "video"]);
    s.export("keyed-adj.mp4");
    assert_eq!(
        s.frame_count("keyed-adj.mp4"),
        180,
        "base timeline stays 6 s"
    );
    // Frame 0 keeps the full canvas.
    s.assert_px_at("keyed-adj.mp4", 0.0, 20, 120, RED, "head full canvas");
    // At 0.5 s the ramp has moved the window to x 25..100: left is transparent
    // (black), the right stays red.
    let left = s.px_at("keyed-adj.mp4", 0.5, 20, 120);
    assert!(left[0] < 30 && left[1] < 30 && left[2] < 30, "{left:?}");
    s.assert_px_at("keyed-adj.mp4", 0.5, 160, 120, RED, "mid ramp band");
    // After the key the window is the right half (x 50..100).
    let left = s.px_at("keyed-adj.mp4", 1.5, 40, 120);
    assert!(left[0] < 30 && left[1] < 30 && left[2] < 30, "{left:?}");
    s.assert_px_at("keyed-adj.mp4", 1.5, 280, 120, RED, "keyed right band");
}

#[test]
fn adjustment_on_base_grades_black_and_muted_adjustment_is_ignored() {
    let s = Sandbox::new();
    s.base();
    for id in ["1", "2", "3"] {
        s.ok(&["delete", "--clip", id]);
    }
    // The base track is now one 6 s gap (black canvas).
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "1",
        "--dur",
        "2",
        "--track",
        "1",
    ]);
    let id = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--brightness",
        "0.3",
    ]);
    s.export("base-black.mp4");
    s.assert_px("base-black.mp4", 0.5, BLACK, "black before the span");
    let graded = s.px("base-black.mp4", 2.5);
    assert!(
        graded[0].max(graded[1]).max(graded[2]) > 20,
        "eq on the base black canvas lifts it: {graded:?}"
    );
    s.assert_px("base-black.mp4", 3.5, BLACK, "black after the span");

    // A muted adjustment track contributes nothing: lower red is ungraded.
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "0",
        "--dur",
        "2",
        "--track",
        "2",
    ]);
    let id = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--saturation",
        "0",
    ]);
    s.ok(&["track", "mute", "2"]);
    s.export("muted-adj.mp4");
    s.assert_px("muted-adj.mp4", 0.5, RED, "muted adjustment is a no-op");
}

#[test]
fn adjustment_monitor_edl_proxies_the_graded_composite_and_still_renders() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "0",
        "--dur",
        "2",
        "--track",
        "2",
    ]);
    let id = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--saturation",
        "0",
    ]);
    let edl = s.edl();
    assert!(
        edl.contains("/cache/proxy/") || edl.contains("/proxy/"),
        "the adjustment window renders a composite proxy: {edl}"
    );
    s.ok(&["still", "--at", "1", "--out", "grade.png"]);
    assert!(
        s.file("grade.png").is_file(),
        "still renders through the graph"
    );
}

#[test]
fn adjustment_cli_lifecycle_show_effects_and_typed_refusals() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "video"]);
    let out = s.ok(&[
        "adjustment",
        "add",
        "--at",
        "1",
        "--dur",
        "2",
        "--track",
        "2",
    ]);
    assert!(out.contains("add adjustment"), "{out}");
    let id = adjustment_id(&s, 0);
    assert!(id >= 4, "fresh id in the shared sequence space");
    let adj = &adjustments(&s)[0];
    assert_eq!(adj["duration"], "2/1");
    assert_eq!(adj["effects"].as_array().unwrap().len(), 0, "empty stack");
    let show = s.ok(&["show"]);
    assert!(show.contains(&format!("adjustment #{id}")), "{show}");
    assert!(show.contains("fx: none"), "{show}");

    // Effects and keyframes address the adjustment by the shared wire field.
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--brightness",
        "-0.25",
    ]);
    let show = s.ok(&["show"]);
    assert!(show.contains("fx: eq"), "{show}");
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--at",
        "2",
        "--brightness",
        "-0.5",
    ]);
    let adj = &adjustments(&s)[0];
    assert_eq!(adj["effects"][0]["Eq"]["brightness"], -0.25);
    assert_eq!(adj["effects"][0]["Eq"]["keys"][0]["at"], "1/1");
    assert_eq!(adj["effects"][0]["Eq"]["keys"][0]["brightness"], -0.5);
    let outside = s.err(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--at",
        "4",
        "--brightness",
        "0.1",
    ]);
    assert!(outside.contains("key must be inside"), "{outside}");
    s.ok(&["effect", "clear", "--clip", &id.to_string()]);
    assert!(adjustments(&s)[0]["effects"].as_array().unwrap().is_empty());

    // Typed refusals: speed, extend, same-track transition and audio tracks.
    let speed = s.err(&["speed", &id.to_string(), "200"]);
    assert!(speed.contains("adjustment layer has no speed"), "{speed}");
    let extend = s.err(&[
        "extend",
        "--clip",
        &id.to_string(),
        "--edge",
        "out",
        "--to",
        "5",
    ]);
    assert!(
        extend.contains("adjustment layer can't be extended"),
        "{extend}"
    );
    let transition = s.err(&["transition", "--at", "3", "--track", "2", "--frames", "6"]);
    assert!(
        transition.contains("transitions can't touch an adjustment layer"),
        "{transition}"
    );
    s.ok(&["track", "add", "audio"]);
    let audio = s.err(&[
        "adjustment",
        "add",
        "--at",
        "0",
        "--dur",
        "1",
        "--track",
        "3",
    ]);
    assert!(
        audio.contains("adjustment layers apply to video tracks"),
        "{audio}"
    );
    let no_len = s.err(&["adjustment", "add", "--at", "0"]);
    assert!(no_len.contains("needs a length"), "{no_len}");
    let zero = s.err(&["adjustment", "add", "--at", "0", "--frames", "0"]);
    assert!(zero.contains("at least one frame"), "{zero}");
}

#[test]
fn adjustment_split_trim_yank_paste_delete_and_undo_redo_through_cli() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "adjustment",
        "add",
        "--at",
        "1",
        "--dur",
        "2",
        "--track",
        "2",
    ]);
    let id = adjustment_id(&s, 0);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--brightness",
        "-0.2",
    ]);
    s.ok(&[
        "effect",
        "eq",
        "--clip",
        &id.to_string(),
        "--at",
        "2",
        "--brightness",
        "-0.4",
    ]);

    // Split: both halves keep the keyed effects time-aligned, right half fresh.
    s.ok(&["split", "--at", "2", "--track", "2"]);
    let after_split = adjustments(&s);
    assert_eq!(after_split.len(), 2, "two halves");
    assert_eq!(after_split[0]["id"], id);
    assert_eq!(after_split[1]["id"], id + 1, "fresh right-half id");
    assert_eq!(after_split[0]["duration"], "1/1");
    assert_eq!(after_split[1]["duration"], "1/1");
    assert!(after_split[0]["effects"][0]["Eq"]["origin"].is_null());
    assert_eq!(after_split[1]["effects"][0]["Eq"]["origin"], "1/1");
    assert_eq!(
        after_split[0]["effects"][0]["Eq"]["keys"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        after_split[1]["effects"][0]["Eq"]["keys"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    s.ok(&["undo"]);
    assert_eq!(adjustments(&s).len(), 1);
    s.ok(&["redo"]);
    assert_eq!(adjustments(&s).len(), 2);
    s.ok(&["undo"]); // back to one adjustment 1..3

    // Trim-in (ripple) advances the key origin; trim-out shortens the tail.
    s.ok(&["trim-in", "--at", "1.5", "--ripple", "--track", "2"]);
    let adj = &adjustments(&s)[0];
    assert_eq!(adj["duration"], "3/2");
    assert_eq!(adj["effects"][0]["Eq"]["origin"], "1/2");
    s.ok(&["trim-out", "--at", "2", "--track", "2"]);
    assert_eq!(adjustments(&s)[0]["duration"], "1/1");

    // Yank/paste gives the copy a fresh id and carries the effect stack.
    s.ok(&["yank", "--clip", &id.to_string()]);
    s.ok(&["paste", "--at", "4", "--ripple", "--track", "2"]);
    let after_paste = adjustments(&s);
    assert_eq!(after_paste.len(), 2);
    let pasted_id = after_paste[1]["id"].as_u64().unwrap() as u32;
    assert_ne!(pasted_id, id);
    assert_eq!(
        after_paste[1]["effects"][0]["Eq"]["brightness"], -0.2,
        "effects copied"
    );

    // Delete (ripple) removes the pasted layer; undo restores it.
    s.ok(&["delete", "--at", "4.5", "--ripple", "--track", "2"]);
    assert_eq!(adjustments(&s).len(), 1);
    s.ok(&["undo"]);
    assert_eq!(adjustments(&s).len(), 2);
    // The saved file always validates (load via show).
    let json = s.ok(&["show", "--json"]);
    assert!(json.contains("\"Adjustment\""), "{json}");
}
