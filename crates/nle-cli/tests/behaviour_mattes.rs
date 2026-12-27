//! Behaviour: a soft elliptical matte serializes with its clip, clamps its
//! bounds, reveals the lower track through its alpha in export, and takes the
//! composite proxy path in the monitor.

mod common;

use common::*;

fn proxy_files(edl: &str) -> Vec<String> {
    edl_paths(edl)
        .into_iter()
        .filter(|path| path.to_string_lossy().contains("/proxy/"))
        .map(|path| path.display().to_string())
        .collect()
}

#[test]
fn matte_exports_and_proxies_through_its_alpha_composite() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["track", "add", "video"]);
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
    s.ok(&[
        "effect",
        "matte",
        "--clip",
        "2",
        "--x",
        "25",
        "--y",
        "25",
        "--w",
        "50",
        "--h",
        "50",
        "--feather",
        "0",
    ]);

    // The clip carries the matte through the project schema, and invalid
    // bounds are refused before anything lands.
    let json = s.ok(&["show", "--json"]);
    assert!(
        json.contains("\"Matte\""),
        "matte serialized in clip: {json}"
    );
    assert!(
        json.contains("\"feather\": 0.0"),
        "matte params serialized: {json}"
    );
    let show = s.ok(&["show"]);
    assert!(show.contains("matte"), "show lists the matte: {show}");
    for (argv, needle) in [
        (
            &["effect", "matte", "--clip", "2", "--x", "60", "--w", "50"][..],
            "at most 100%",
        ),
        (
            &["effect", "matte", "--clip", "2", "--feather", "101"][..],
            "matte feather must be 0–100",
        ),
    ] {
        let err = s.err(argv);
        assert!(err.contains(needle), "{argv:?}: {err}");
    }

    // Export renders the matte as alpha over the lower track: green inside
    // the ellipse, red revealed outside it.
    s.export("matte.mp4");
    assert_eq!(s.frame_count("matte.mp4"), 30, "1 s at 30 fps");
    s.assert_px_at(
        "matte.mp4",
        0.5,
        160,
        120,
        GREEN,
        "matte keeps the overlay centre",
    );
    s.assert_px_at(
        "matte.mp4",
        0.5,
        10,
        10,
        RED,
        "matte reveals the lower track",
    );

    // The monitor cannot express the masked overlay through `edl://`: it
    // renders the composite proxy and serves those same pixels.
    let edl = s.edl();
    let proxies = proxy_files(&edl);
    assert_eq!(proxies.len(), 1, "one matte composite proxy: {proxies:?}");
    let proxy = &proxies[0];
    s.assert_px_at(
        proxy,
        0.5,
        160,
        120,
        GREEN,
        "proxy keeps the overlay centre",
    );
    s.assert_px_at(proxy, 0.5, 10, 10, RED, "proxy reveals the lower track");

    // A matte on the only video track still renders its own clip proxy
    // (transparent outside the ellipse becomes black, not the raw picture).
    let base = Sandbox::new();
    base.ok(&["init", "--force"]);
    base.ok(&["import", "red.mp4"]);
    base.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    base.ok(&[
        "effect",
        "matte",
        "--clip",
        "1",
        "--x",
        "25",
        "--y",
        "25",
        "--w",
        "50",
        "--h",
        "50",
        "--feather",
        "0",
    ]);
    base.export("base-matte.mp4");
    base.assert_px_at(
        "base-matte.mp4",
        0.5,
        160,
        120,
        RED,
        "matte keeps the base centre",
    );
    base.assert_px_at(
        "base-matte.mp4",
        0.5,
        10,
        10,
        BLACK,
        "matte is black outside alone",
    );
    let edl = base.edl_track(1);
    let proxies = proxy_files(&edl);
    assert_eq!(
        proxies.len(),
        1,
        "one single-track matte proxy: {proxies:?}"
    );
    base.assert_px_at(
        &proxies[0],
        0.5,
        160,
        120,
        RED,
        "base proxy keeps the centre",
    );
    base.assert_px_at(
        &proxies[0],
        0.5,
        10,
        10,
        BLACK,
        "base proxy is black outside",
    );
}

#[test]
fn a_keyed_matte_animates_its_window_in_export_and_proxy() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["track", "add", "video"]);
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
    s.ok(&[
        "effect",
        "matte",
        "--clip",
        "2",
        "--x",
        "0",
        "--y",
        "0",
        "--w",
        "100",
        "--h",
        "100",
        "--feather",
        "0",
    ]);
    s.ok(&[
        "effect",
        "matte",
        "--clip",
        "2",
        "--at",
        "0.5",
        "--x",
        "0",
        "--y",
        "0",
        "--w",
        "25",
        "--h",
        "100",
        "--feather",
        "0",
    ]);
    s.export("keyed-matte.mp4");
    assert_eq!(s.frame_count("keyed-matte.mp4"), 30, "1 s at 30 fps");
    s.assert_px_at(
        "keyed-matte.mp4",
        0.0,
        280,
        120,
        GREEN,
        "early keyed matte covers the right",
    );
    s.assert_px_at(
        "keyed-matte.mp4",
        0.9,
        280,
        120,
        RED,
        "late keyed matte reveals the base",
    );
    s.assert_px_at(
        "keyed-matte.mp4",
        0.9,
        20,
        120,
        GREEN,
        "late matte keeps the left",
    );
    let edl = s.edl();
    let proxies = proxy_files(&edl);
    assert_eq!(
        proxies.len(),
        1,
        "one keyed matte composite proxy: {proxies:?}"
    );
    s.assert_px_at(
        &proxies[0],
        0.0,
        280,
        120,
        GREEN,
        "proxy follows the early key",
    );
    s.assert_px_at(
        &proxies[0],
        0.9,
        280,
        120,
        RED,
        "proxy follows the late key",
    );
}

#[test]
fn soft_feather_renders_an_intermediate_edge() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&[
        "effect",
        "matte",
        "--clip",
        "1",
        "--x",
        "0",
        "--y",
        "0",
        "--w",
        "100",
        "--h",
        "100",
        "--feather",
        "50",
    ]);
    s.export("soft-matte.mp4");
    let centre = s.px_at("soft-matte.mp4", 0.5, 160, 120);
    let edge = s.px_at("soft-matte.mp4", 0.5, 20, 120);
    let corner = s.px_at("soft-matte.mp4", 0.5, 4, 4);
    assert!(centre[0] > 200, "centre is opaque red: {centre:?}");
    assert!(
        (25..=160).contains(&edge[0]),
        "soft feather is intermediate at d=0.875: {edge:?}"
    );
    assert!(corner[0] < 20, "outside the ellipse is black: {corner:?}");
}

#[test]
fn transition_side_carries_the_neighbours_matte() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4", "blue.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["track", "add", "video"]);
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
    s.ok(&[
        "add", "blue.mp4", "--track", "2", "--at", "1", "--in", "0", "--out", "1",
    ]);
    s.ok(&[
        "effect",
        "matte",
        "--clip",
        "2",
        "--x",
        "25",
        "--y",
        "25",
        "--w",
        "50",
        "--h",
        "50",
        "--feather",
        "0",
    ]);
    s.ok(&[
        "transition",
        "dissolve",
        "--track",
        "2",
        "--at",
        "1",
        "--frames",
        "15",
    ]);
    s.export("transition-matte.mp4");

    // Before the blend the top clip's matte reveals the red base outside the
    // ellipse. Early in the blend the transition side still carries that
    // matte, so the corner remains red rather than turning opaque top colour.
    s.assert_px_at(
        "transition-matte.mp4",
        0.2,
        160,
        120,
        GREEN,
        "top matte centre",
    );
    s.assert_px_at(
        "transition-matte.mp4",
        0.2,
        10,
        10,
        RED,
        "top matte reveals the base",
    );
    let centre = s.px_at("transition-matte.mp4", 0.55, 160, 120);
    let corner = s.px_at("transition-matte.mp4", 0.55, 10, 10);
    assert!(
        centre[1] > 80 && centre[2] > 10,
        "the blend is active (blue is mixing into the green centre): {centre:?}"
    );
    assert!(
        corner[0] > 150 && corner[0] < 245 && corner[2] < 80,
        "the transition side's matte reveals the red base at the corner while the blend mixes: {corner:?}"
    );
}

#[test]
fn matte_preserves_textured_colour() {
    let s = Sandbox::new();
    testsrc_ramp(&s, "ramp.mp4", 30);
    s.ok(&["init", "--force"]);
    s.ok(&["import", "ramp.mp4"]);
    s.ok(&["add", "ramp.mp4", "--in", "0", "--out", "1"]);
    s.export("plain.mp4");
    s.ok(&[
        "effect",
        "matte",
        "--clip",
        "1",
        "--x",
        "0",
        "--y",
        "0",
        "--w",
        "100",
        "--h",
        "100",
        "--feather",
        "0",
    ]);
    s.export("matte-ramp.mp4");
    for (x, y) in [(160, 120), (110, 120), (210, 120), (160, 90), (160, 150)] {
        let plain = s.px_at("plain.mp4", 0.5, x, y);
        let matte = s.px_at("matte-ramp.mp4", 0.5, x, y);
        assert!(
            plain.iter().zip(matte).all(|(a, b)| a.abs_diff(b) <= 6),
            "matte must preserve textured YUV colour at ({x},{y}): {matte:?} vs {plain:?}"
        );
    }
    let corner = s.px_at("matte-ramp.mp4", 0.5, 4, 4);
    assert!(
        corner.iter().all(|c| *c < 30),
        "outside the ellipse is black: {corner:?}"
    );
}
