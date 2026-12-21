//! Behaviour: transitions, effects and the composite monitor.
//!

mod common;

use std::fs;

use common::*;

#[test]
fn transitions() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    s.export("t.mp4");
    // Each neighbour gives up 15 f (0.5 s) and the transition takes its own
    // 0.5 s.
    s.assert_dur(
        "t.mp4",
        5.5,
        "a clip|clip transition shortens the timeline by its length",
    );
    s.assert_px("t.mp4", 1.0, RED, "red before the seam");
    s.assert_px("t.mp4", 5.0, BLUE, "blue still follows");
    // The old cut at 2.0 is now a blend: neither side is pure there.
    s.assert_px_ne("t.mp4", 1.75, RED, "the seam is no longer a cut");
    s.assert_px_ne("t.mp4", 1.75, GREEN, "…and not the incoming side either");
    // `--dur` and the fade kind are the same code path.
    s.base();
    s.ok(&["transition", "fade", "--at", "2", "--dur", "0.5"]);
    s.export("t.mp4");
    s.assert_dur("t.mp4", 5.5, "--dur and the fade kind agree");
}

#[test]
fn a_dip_exports_its_color_at_the_midpoint() {
    let s = Sandbox::new();
    s.base(); // red 0..2, green 2..4, blue 4..6 at 30 fps
    s.ok(&["transition", "dip", "--at", "2", "--frames", "30"]);
    s.export("dip.mp4");
    s.assert_dur(
        "dip.mp4",
        5.0,
        "a 1 s clip|clip dip shortens the timeline by its duration",
    );
    // The dip occupies frames 30..59: frame 30 is still the outgoing red
    // picture, frame 45 (the first incoming half frame) is the solid color,
    // and frame 59 is the full incoming green picture.
    let start = pixel_at(&s, "dip.mp4", 30, 0, 0);
    let mid = pixel_at(&s, "dip.mp4", 45, 0, 0);
    let end = pixel_at(&s, "dip.mp4", 59, 0, 0);
    assert!(
        start[0] > 180 && start[1] < 80,
        "frame 30 is the outgoing red: {start:?}"
    );
    assert!(
        mid[0] > 230 && mid[1] > 230 && mid[2] > 230,
        "bare dip defaults to white at the midpoint: {mid:?}"
    );
    assert!(
        end[1] > 80 && end[0] < 80,
        "frame 59 is the incoming green: {end:?}"
    );

    // An explicit color: magenta at the same midpoint.
    s.base();
    s.ok(&[
        "transition",
        "dip",
        "--color",
        "#ff00ff",
        "--at",
        "2",
        "--frames",
        "30",
    ]);
    s.export("dip-magenta.mp4");
    let px = pixel_at(&s, "dip-magenta.mp4", 45, 0, 0);
    assert!(
        px[0] > 180 && px[1] < 80 && px[2] > 180,
        "the chosen #ff00ff fills the midpoint: {px:?}"
    );
}

#[test]
fn transition_defaults_to_twelve_frames() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2"]);
    let shown = s.ok(&["show"]);
    assert!(
        shown.contains("(12f)"),
        "default should be 12 frames:\n{shown}"
    );
    s.export("default-transition.mp4");
    s.assert_dur(
        "default-transition.mp4",
        5.6,
        "12 frames at 30 fps removes 0.4 s from the timeline",
    );
}

#[test]
fn a_playhead_move_keeps_the_parallel_chunks_cached() {
    use std::os::unix::fs::MetadataExt;

    // The TUI persists the playhead on every seek; it is session state, not
    // render state, so it must not invalidate the chunk cache.
    let s = Sandbox::new();
    s.base();
    s.ok(&["delete", "--at", "5", "--ripple"]);
    s.ok(&["add", "red.mp4", "--at", "4", "--in", "0", "--out", "2"]);
    s.ok(&["split", "--at", "3"]);
    s.ok(&["transition", "--at", "3", "--frames", "15"]);
    s.ok(&["export", "-o", "one.mp4", "--parallel", "2"]);

    let dir = s.cache_dir().join("export");
    // The inode changes when a chunk is re-rendered (temp file + rename), so
    // comparing it is immune to filesystem timestamp granularity.
    let chunks = || {
        let mut found: Vec<(String, u64)> = fs::read_dir(&dir)
            .expect("chunk cache")
            .map(|entry| {
                let entry = entry.expect("cache entry");
                let ino = entry.metadata().expect("chunk metadata").ino();
                (entry.file_name().to_string_lossy().into_owned(), ino)
            })
            .collect();
        found.sort();
        found
    };
    let before = chunks();
    assert_eq!(before.len(), 2, "expected two chunks: {before:?}");

    s.ok(&["seek", "1"]);
    s.ok(&["export", "-o", "two.mp4", "--parallel", "2"]);
    assert_eq!(chunks(), before, "a seek rebuilt the chunks");
}

#[test]
fn a_fade_at_a_clip_gap_seam_exports_through_black() {
    let s = Sandbox::new();
    s.base();
    // red 0–2, gap 2–3, green 3–5, blue 5–7: the blend's b side is black.
    s.ok(&["gap", "--at", "2", "--frames", "30"]);
    s.ok(&["transition", "fade", "--at", "2", "--frames", "15"]);
    s.export("t.mp4");
    // A black side has no material to give back, so the length holds.
    s.assert_dur("t.mp4", 7.0, "a black-side fade leaves the length");
    s.assert_px("t.mp4", 1.0, RED, "red before the fade");
    s.assert_px_ne("t.mp4", 1.9, RED, "the tail fades toward the black gap");
    s.assert_px("t.mp4", 2.5, BLACK, "the gap is still black");
    s.assert_px("t.mp4", 4.0, GREEN, "green follows");
    // Removing it gives red's tail back without touching the gap.
    s.ok(&["delete", "--at", "1.5"]);
    s.export("t2.mp4");
    s.assert_dur("t2.mp4", 7.0, "still 7 s");
    s.assert_px("t2.mp4", 1.9, RED, "red's whole tail is back");
}

#[test]
fn a_transition_can_be_retimed() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    s.export("t.mp4");
    s.assert_dur("t.mp4", 5.5, "0.5 s blend");

    // The original cut addresses the blend; 30 frames is one second.
    s.ok(&["transition", "--at", "2", "--frames", "30"]);
    let show = s.show();
    assert!(show.contains("(30f)"), "{show}");
    s.export("t.mp4");
    s.assert_dur("t.mp4", 5.0, "a longer blend consumes another 0.5 s");
    s.assert_frames("t.mp4", 150, "30 fps × 5 s");

    // A rate is relative to the current length: 200% halves it.
    s.ok(&["transition", "--at", "2", "--percent", "200"]);
    s.export("t.mp4");
    s.assert_dur("t.mp4", 5.5, "200% → 15 frames again");

    // One undo restores the pre-retime length.
    s.ok(&["undo"]);
    let show = s.show();
    assert!(show.contains("(30f)"), "undo restored 30 frames:\n{show}");

    // A rate with no blend at that position is refused.
    let out = s.err(&["transition", "--at", "5", "--percent", "50"]);
    assert!(out.contains("no transition"), "{out}");
}

#[test]
fn a_transition_kind_edits_in_place_and_keeps_length() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    let transition = |s: &Sandbox| {
        let doc: serde_json::Value =
            serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
        doc["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .iter()
            .find_map(|seg| seg.get("Transition"))
            .expect("transition")
            .clone()
    };
    let before = transition(&s);
    let id = before["id"].clone();

    // Kind-only keeps the 15-frame duration and the transition id.
    s.ok(&["transition", "fade", "--at", "2"]);
    let faded = transition(&s);
    assert_eq!(faded["id"], id);
    assert_eq!(faded["kind"], "FadeBlack");
    assert_eq!(faded["dur"], before["dur"]);
    assert!(s.show().contains("(15f)"), "{}", s.show());

    // Explicit dip + color changes kind without a length.
    s.ok(&["transition", "dip", "--color", "#12abff", "--at", "2"]);
    let dip = transition(&s);
    assert_eq!(dip["id"], id);
    assert_eq!(
        dip["kind"],
        serde_json::json!({"Dip": {"color": {"r": 18, "g": 171, "b": 255}}})
    );
    assert_eq!(dip["dur"], before["dur"]);

    // Omitted kind retimes only, preserving the dip color.
    s.ok(&["transition", "--at", "2", "--frames", "30"]);
    let retimed = transition(&s);
    assert_eq!(retimed["kind"], dip["kind"]);
    assert_eq!(retimed["id"], id);
    assert!(s.show().contains("(30f)"), "{}", s.show());

    // Invalid color refuses before mutation.
    let unchanged = s.ok(&["show", "--json"]);
    let err = s.err(&["transition", "dip", "--color", "red", "--at", "2"]);
    assert!(
        err.contains("--color expects white, black, or #rrggbb"),
        "{err}"
    );
    assert_eq!(
        s.ok(&["show", "--json"]),
        unchanged,
        "refusal leaves project"
    );
}

#[test]
fn removing_a_transition_gives_the_frames_back() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    s.ok(&["delete", "--at", "1.7"]);
    s.export("t.mp4");
    s.assert_dur("t.mp4", 6.0, "the timeline is whole again");
    s.assert_px("t.mp4", 1.0, RED, "red's tail is restored");
    s.assert_px("t.mp4", 3.0, GREEN, "green's head is restored");
    s.assert_px("t.mp4", 5.0, BLUE, "blue is untouched");

    // The same by segment index (`nile show` prints [1] for the transition).
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    s.ok(&["delete", "--seg", "1"]);
    s.export("t.mp4");
    s.assert_dur("t.mp4", 6.0, "delete --seg restores the neighbours too");
    s.assert_px("t.mp4", 3.0, GREEN, "…green's head is back");
}

#[test]
fn effect_index_replaces_or_refuses() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "0.1"]);
    s.ok(&["effect", "crop", "--clip", "1", "--x", "10", "--w", "90"]);
    // [eq, crop]: row 0 becomes scale, in place.
    s.ok(&[
        "effect", "scale", "--clip", "1", "--index", "0", "--w", "50", "--h", "50",
    ]);
    let show = s.show();
    assert!(show.contains("fx: scale, crop"), "{show}");

    // A kind already held by another row is refused (one per kind).
    let out = s.err(&[
        "effect", "crop", "--clip", "1", "--index", "0", "--x", "10", "--w", "90",
    ]);
    assert!(out.contains("already has a crop"), "{out}");

    // An out-of-range replacement names the row.
    let out = s.err(&["effect", "eq", "--clip", "1", "--index", "9"]);
    assert!(out.contains("has no effect #9"), "{out}");
}

#[test]
fn effects_eq_neutral_values() {
    let s = Sandbox::new();
    // No eq parameter given: contrast/saturation must stay neutral (this used
    // to come back flat and grey).
    s.base();
    s.ok(&["effect", "eq", "--clip", "1"]);
    s.export("fx.mp4");
    s.assert_px("fx.mp4", 1.0, RED, "eq with no arguments is a no-op");

    // Asking only for brightness must not desaturate either (the defaults for
    // the other two used to be 0 = flat grey).
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--brightness", "-0.2"]);
    s.export("fx.mp4");
    s.assert_look("fx.mp4", 1.0, Look::Hue, "brightness alone keeps the hue");

    // …and saturation 0 is the deliberate desaturation.
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.export("fx.mp4");
    s.assert_look("fx.mp4", 1.0, Look::Grey, "saturation 0 desaturates");

    // Effects and a retime compose: 2 s at 2x is 1 s, still grey.
    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.ok(&["speed", "1", "200"]);
    s.export("fx.mp4");
    s.assert_dur("fx.mp4", 5.0, "an effect clip retimes (1 s + 2 s + 2 s)");
    s.assert_look("fx.mp4", 0.5, Look::Grey, "…and the effect still applies");

    // An effect clip can't be expressed by `edl://`: the preview plays its
    // proxy. The first call renders it — and must render it *quietly*, since
    // the monitor runs the same code with the TUI on stderr.
    let first = s.run(&["edl", "--track", "1"]);
    let stderr = String::from_utf8_lossy(&first.stderr);
    assert!(
        !stderr.contains("ffmpeg"),
        "the proxy render is quiet:\n{stderr}"
    );
    let edl = s.edl();
    assert!(
        !edl.contains("red.mp4"),
        "an effect clip plays its proxy:\n{edl}"
    );
    assert!(edl.contains("/proxy/"), "…from the proxy cache:\n{edl}");
}

#[test]
fn an_effect_survives_the_edits_that_rebuild_a_clip() {
    // trim/split/gap/paste rebuilt the clip with `effects: Vec::new()`, so the
    // next edit silently dropped it. Each case exports and checks the pixel.
    let s = Sandbox::new();

    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.ok(&["trim-out", "--at", "1"]);
    s.export("fx.mp4");
    s.assert_look("fx.mp4", 0.5, Look::Grey, "the effect survives trim-out");

    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.ok(&["split", "--at", "1"]);
    s.export("fx.mp4");
    s.assert_look(
        "fx.mp4",
        0.5,
        Look::Grey,
        "the effect survives split (head)",
    );
    s.assert_look("fx.mp4", 1.5, Look::Grey, "…and the tail");

    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.ok(&["trim-in", "--at", "1"]);
    s.export("fx.mp4");
    s.assert_look("fx.mp4", 1.5, Look::Grey, "the effect survives trim-in");

    s.base();
    s.ok(&["effect", "eq", "--clip", "1", "--saturation", "0"]);
    s.ok(&["gap", "--at", "1", "--frames", "15"]);
    s.export("fx.mp4");
    s.assert_look(
        "fx.mp4",
        0.5,
        Look::Grey,
        "the effect survives insert-gap (head)",
    );
    s.assert_look("fx.mp4", 2.0, Look::Grey, "…and the tail");

    // The paste sweep left the remainder past it without the effect.
    s.base();
    s.ok(&["effect", "eq", "--clip", "2", "--saturation", "0"]);
    s.ok(&["yank", "--clip", "2"]);
    s.ok(&["paste", "--at", "1"]);
    s.export("fx.mp4");
    s.assert_look(
        "fx.mp4",
        3.5,
        Look::Grey,
        "the remainder past a paste keeps its effect",
    );
}

#[test]
fn a_retimed_clip_previews_from_a_proxy() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["speed", "1", "200"]);
    let edl = s.edl();
    assert!(
        !edl.contains("red.mp4"),
        "a 2x clip plays its proxy (an EDL entry can't retime):\n{edl}"
    );
    assert!(edl.contains("/proxy/"), "…from the proxy cache:\n{edl}");
    assert!(
        edl.contains("green.mp4"),
        "an untouched clip still plays its source:\n{edl}"
    );
}

/// A long proxy render is cut into windows: a 7 s effect clip is two cached
/// entries, [0,6) and [6,7). The monitor can load the first before the tail
/// renders, and `nile edl` names exactly the same two files.
#[test]
fn a_long_proxy_clip_previews_in_windows() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["add", "seven.mp4", "--in", "0", "--out", "7"]);
    s.ok(&["effect", "eq", "--clip", "1"]);
    let edl = s.edl();
    let proxies: Vec<_> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .collect();
    assert_eq!(
        proxies.len(),
        2,
        "a 7 s proxy clip is two windows, not one render:\n{edl}"
    );
    s.assert_dur(&proxies[0].display().to_string(), 6.0, "the first window");
    s.assert_dur(&proxies[1].display().to_string(), 1.0, "the tail window");
}

/// A short 1080p sequence also caps its proxy at 1280×720; the monitor is a
/// small window and 1080p proxies made the first play slow.
#[test]
fn a_short_sequence_proxy_is_capped_at_720p() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&[
        "sequence", "add", "Big", "--width", "1920", "--height", "1080", "--fps", "30/1",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);

    let edl = s.edl();
    let proxies: Vec<_> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .collect();
    assert_eq!(proxies.len(), 1, "{edl}");
    assert_eq!(
        s.size(&proxies[0].display().to_string()),
        (1280, 720),
        "even a short sequence's proxy caps the long edge"
    );
}

/// A proxy is for the small monitor window, not the deliverable: a long
/// 1920×1080 sequence renders its proxy at 1280×720, yet the monitor still
/// plays it (the export/check paths never read the proxy at all).
#[test]
fn a_long_sequence_proxy_is_capped_at_720p() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&[
        "sequence", "add", "Big", "--width", "1920", "--height", "1080", "--fps", "30/1",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["gap", "--at", "1", "--dur", "30"]);

    let edl = s.edl();
    let proxies: Vec<_> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .collect();
    assert_eq!(
        proxies.len(),
        1,
        "the 320×240 clip is scaled to the canvas: {edl}"
    );
    assert_eq!(
        s.size(&proxies[0].display().to_string()),
        (1280, 720),
        "a long 1080p sequence's proxy is capped to 720p"
    );
}

/// A hardware attempt that fails must not break the monitor: the proxy retries
/// once on CPU, still renders at the capped size, and leaves no temp behind.
/// `/dev/null` is not a VAAPI render node, so ffmpeg's device init fails.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_hardware_proxy_retries_on_cpu_without_leftovers() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&[
        "sequence", "add", "Big", "--width", "1920", "--height", "1080", "--fps", "30/1",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["gap", "--at", "1", "--dur", "30"]);

    let out = s.run_with_env(&[("NLE_VAAPI_DEVICE", "/dev/null")], &["edl"]);
    assert!(
        out.status.success(),
        "the CPU retry keeps the proxy working:\n{}",
        merged(&out)
    );
    let edl = String::from_utf8_lossy(&out.stdout).into_owned();
    let proxies: Vec<_> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .collect();
    assert_eq!(proxies.len(), 1, "{edl}");
    assert_eq!(
        s.size(&proxies[0].display().to_string()),
        (1280, 720),
        "the fallback keeps the capped canvas"
    );

    let dir = s.cache_dir().join("proxy");
    let leftovers: Vec<String> = fs::read_dir(&dir)
        .expect("the proxy cache exists")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-") || name.contains(".copy"))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn retiming_a_neighbour_retimes_the_transition_side() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "--at", "2", "--frames", "15"]);
    s.ok(&["speed", "1", "200"]);
    // red 0..2 at 2x is 1 s, and the dissolve owns the last 0.5 s of it: the
    // clip keeps 0.5 s and the transition's side plays source 1..2, also at
    // 2x. Before, the clip kept 0.75 s and the transition played its span at
    // 1x — a speed step at the seam.
    let show = s.show();
    assert!(
        show.contains("4.5 s"),
        "the retimed contribution (1 s) plus green + blue:\n{show}"
    );
    s.export("ts.mp4");
    // 15 (red) + 15 (transition) + 45 (green) + 60 (blue).
    s.assert_frames("ts.mp4", 135, "the render is the model's 135 frames");
}

#[test]
fn a_rate_that_misses_the_frame_grid_snaps_the_timeline() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["speed", "1", "70"]);
    // 2 s at 70% = 2.857 s = 85.714 frames. The clip takes 86 frames and the
    // rate is 0.7, so every boundary stays on the grid and the source
    // span — the material the user picked — is untouched.
    let show = s.show();
    assert!(
        show.contains("2.866667"),
        "the clip lands on frame 86:\n{show}"
    );
    assert!(
        show.contains("@0.697674"),
        "…at the rate that fits:\n{show}"
    );
    s.export("fr.mp4");
    // The model's frames: 86 (0.7x) + 60 + 60. A source span nudged to fit 86
    // frames would read one extra source frame and render 207.
    s.assert_frames(
        "fr.mp4",
        206,
        "the render is the model's 206 frames (86+60+60)",
    );
}

#[test]
fn an_off_sequence_clip_previews_at_the_sequence_size() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "wide169.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]); // 4:3 sets the sequence
    s.ok(&["add", "wide169.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&["transition", "--at", "2", "--frames", "30"]);
    let edl = s.edl();
    // mpv re-frames a raw file to its own aspect (bars) but plays the
    // transition's proxy already scaled to the sequence, so the wide clip must
    // be a proxy too — otherwise the framing jumps as the monitor leaves the
    // dissolve.
    assert!(
        !edl.contains("wide169.mp4"),
        "the 16:9 clip is proxied, not played raw:\n{edl}"
    );
    s.assert_edl_geometry(&edl, 320, 240, "every entry is the sequence's 320x240");
}

#[test]
fn a_multi_track_preview_renders_the_composite() {
    // Two video layers, both with sound: `edl://` can carry only one source's
    // audio per span, so the monitor plays the rendered composite (the export's
    // own overlay + amix) where they overlap.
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
    let edl = s.edl();
    assert!(
        edl.contains("red.mp4"),
        "the uncovered base plays straight from source:\n{edl}"
    );
    assert!(
        edl.contains("/proxy/"),
        "the overlap is a rendered composite:\n{edl}"
    );
    s.assert_edl_geometry(&edl, 320, 240, "every entry is the sequence's 320x240");

    // The composite is the export's: the opaque overlay wins, and the mix
    // carries both tracks' audio.
    let proxies: Vec<_> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .collect();
    assert_eq!(proxies.len(), 1, "one span, one render: {proxies:?}");
    let proxy = proxies[0].display().to_string();
    s.assert_px(&proxy, 1.0, GREEN, "the overlay is on top");
    assert!(s.has_audio(&proxy), "the composite carries the mix");
    s.assert_dur(&proxy, 2.0, "the span is [1,3)");
}

#[test]
fn a_cropped_overlay_previews_the_composite() {
    // A crop is a mask, so the monitor must render the overlay to reveal the
    // layer below — the clip's own proxy would show black margins instead.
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
        "--in",
        "0",
        "--out",
        "2",
    ]);
    s.ok(&["effect", "crop", "--clip", "2", "--x", "50", "--w", "50"]);
    let edl = s.edl();
    assert!(
        edl.contains("red.mp4"),
        "the uncovered base still plays from source:\n{edl}"
    );
    let proxies: Vec<_> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .collect();
    assert_eq!(proxies.len(), 1, "one composite span: {proxies:?}");
    let proxy = proxies[0].display().to_string();
    s.assert_px_at(&proxy, 0.5, 20, 120, RED, "the crop reveals the base");
    s.assert_px_at(
        &proxy,
        0.5,
        300,
        120,
        GREEN,
        "the overlay keeps its right half",
    );
}

#[test]
fn an_audio_track_is_mixed_into_the_preview() {
    // The monitor used to play the video layer's audio and ignore a separate
    // audio track entirely; its span is now rendered and mixed.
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
    let edl = s.edl();
    let entries = edl_paths(&edl);
    assert_eq!(entries.len(), 2, "one span + the plain tail:\n{edl}");
    assert!(
        entries[0].to_string_lossy().contains("/proxy/"),
        "the audio track's span is rendered:\n{edl}"
    );
    assert!(
        entries[1].ends_with("red.mp4"),
        "the rest still plays from source:\n{edl}"
    );
    let mixed = entries[0].display().to_string();
    assert!(s.has_audio(&mixed), "the mix carries the audio track");
    s.assert_dur(&mixed, 1.0, "the span is [0,1)");
    s.assert_edl_geometry(&edl, 320, 240, "every entry is the sequence's 320x240");
}

#[test]
fn a_muted_layer_needs_no_composite() {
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
    s.ok(&["track", "mute", "2"]);
    let edl = s.edl();
    assert!(
        !edl.contains("/proxy/"),
        "a muted layer contributes neither picture nor sound:\n{edl}"
    );
    assert!(edl.contains("red.mp4"), "the base still shows:\n{edl}");
}

/// A fade at the end of an upper-track clip reveals the lower track instead
/// of fading to opaque black. With lower picture under the blend, the upper
/// alpha fades out; the lower track's green must show at the midpoint.
#[test]
fn an_upper_clip_fades_into_the_lower_track_not_black() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add", "red.mp4", "--track", "2", "--at", "1", "--in", "0", "--out", "2",
    ]);
    s.ok(&[
        "transition",
        "dissolve",
        "--at",
        "3",
        "--track",
        "2",
        "--frames",
        "15",
    ]);
    s.export("upper-fade.mp4");
    // Before the blend the upper red covers the lower green.
    s.assert_px(
        "upper-fade.mp4",
        2.5,
        RED,
        "upper red covers the lower track",
    );
    // Mid-blend the lower green shows through; an opaque black side would
    // leave green at zero.
    let mid = s.px("upper-fade.mp4", 3.25);
    assert!(
        mid[1] > 40,
        "the lower segment must show through the upper fade: {mid:?}"
    );
    s.assert_px("upper-fade.mp4", 3.7, GREEN, "the lower track owns the gap");
}

#[test]
fn a_one_frame_dip_renders_the_solid_color_frame() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "dip", "--at", "2", "--frames", "1"]);
    s.export("dip-one.mp4");
    // The 1-frame dip occupies frame 59; frame 58 is still the red clip.
    let before = pixel_at(&s, "dip-one.mp4", 58, 0, 0);
    let mid = pixel_at(&s, "dip-one.mp4", 59, 0, 0);
    assert!(
        before[0] > 180 && before[1] < 80,
        "frame 58 is red: {before:?}"
    );
    assert!(
        mid[0] > 230 && mid[1] > 230 && mid[2] > 230,
        "a one-frame dip is the solid white frame: {mid:?}"
    );
}

#[test]
fn an_odd_three_frame_dip_hits_red_white_green() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["transition", "dip", "--at", "2", "--frames", "3"]);
    s.export("dip-three.mp4");
    // 3 frames at 30 fps = 0.1 s: frames 57, 58, 59. Outgoing gets 1 frame
    // (red), incoming gets 2 (solid color, then full green).
    let a = pixel_at(&s, "dip-three.mp4", 57, 0, 0);
    let c = pixel_at(&s, "dip-three.mp4", 58, 0, 0);
    let b = pixel_at(&s, "dip-three.mp4", 59, 0, 0);
    assert!(
        a[0] > 180 && a[1] < 80,
        "frame 57 is the outgoing red: {a:?}"
    );
    assert!(
        c[0] > 230 && c[1] > 230 && c[2] > 230,
        "frame 58 is solid white: {c:?}"
    );
    assert!(
        b[1] > 80 && b[0] < 80,
        "frame 59 is the incoming green: {b:?}"
    );
}

#[test]
fn a_dip_on_an_upper_track_covers_the_lower_picture() {
    let s = Sandbox::new();
    s.local_base();
    s.ok(&["track", "add", "video"]);
    s.ok(&[
        "add", "red.mp4", "--at", "0", "--in", "0", "--out", "2", "--track", "2",
    ]);
    s.ok(&[
        "transition",
        "dip",
        "--color",
        "#ff00ff",
        "--at",
        "2",
        "--frames",
        "15",
        "--track",
        "2",
    ]);
    // The overlay clip ends at 2.0, so the dip's incoming side is Black.
    let doc: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    let tr = doc["sequences"][0]["timeline"]["tracks"][1]["segments"]
        .as_array()
        .expect("overlay segments")
        .iter()
        .find_map(|seg| seg.get("Transition"))
        .expect("the overlay dip");
    assert_eq!(
        tr["b"], "Black",
        "the dip's black side is the one that stays opaque"
    );
    s.export("upper-dip.mp4");
    // The overlay dip occupies [1.5, 2): frame 52 is its first incoming-half
    // frame (solid color) over the base track's red picture.
    let px = pixel_at(&s, "upper-dip.mp4", 52, 0, 0);
    assert!(
        px[0] > 180 && px[1] < 80 && px[2] > 180,
        "the upper dip paints opaque magenta over the lower red: {px:?}"
    );
}
