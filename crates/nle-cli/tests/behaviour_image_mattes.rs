//! Behaviour: image/bitmap matte masks render as luma or alpha coverage with
//! optional invert while keeping YUV colour, multiply prior alpha, take the
//! proxy path, carry options on transition sides, and switch keyed options.

mod common;

use std::process::Command;

use common::*;

fn box_mask(s: &Sandbox, name: &str, box_: (u32, u32, u32, u32)) {
    let (x, y, w, h) = box_;
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x240:d=0.1:r=10",
            "-vf",
            &format!("drawbox=x={x}:y={y}:w={w}:h={h}:color=white:t=fill"),
            "-frames:v",
            "1",
            name,
        ])
        .output()
        .expect("spawn ffmpeg mask");
    assert!(
        out.status.success(),
        "mask encode {name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn alpha_box_mask(s: &Sandbox, name: &str, box_: (u32, u32, u32, u32)) {
    let (x, y, w, h) = box_;
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x240:d=0.1:r=10",
            "-vf",
            &format!(
                "format=rgba,geq=r='0':g='0':b='0':a='if(between(X,{x},{xend})*between(Y,{y},{yend}),255,0)'",
                xend = x + w - 1,
                yend = y + h - 1
            ),
            "-frames:v",
            "1",
            name,
        ])
        .output()
        .expect("spawn ffmpeg alpha mask");
    assert!(
        out.status.success(),
        "alpha mask encode {name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn left_white_mask(s: &Sandbox, name: &str) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x240:d=0.1:r=10",
            "-vf",
            "drawbox=x=0:y=0:w=160:h=240:color=white:t=fill",
            "-frames:v",
            "1",
            name,
        ])
        .output()
        .expect("spawn ffmpeg mask");
    assert!(out.status.success());
}

fn right_white_mask(s: &Sandbox, name: &str) {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x240:d=0.1:r=10",
            "-vf",
            "drawbox=x=160:y=0:w=160:h=240:color=white:t=fill",
            "-frames:v",
            "1",
            name,
        ])
        .output()
        .expect("spawn ffmpeg mask");
    assert!(out.status.success());
}

fn assert_near(s: &Sandbox, file: &str, t: f64, x: u32, y: u32, want: [u8; 3], label: &str) {
    let got = s.px_at(file, t, x, y);
    assert!(
        got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 6),
        "{label} ({file} @ {t} s, {x},{y}): got {got:?}, want ~{want:?}"
    );
}

fn proxy_files(edl: &str) -> Vec<String> {
    edl_paths(edl)
        .into_iter()
        .filter(|path| path.to_string_lossy().contains("/proxy/"))
        .map(|path| path.display().to_string())
        .collect()
}

#[test]
fn image_matte_exports_and_proxies_through_its_mask_luma() {
    let s = Sandbox::new();
    box_mask(&s, "mask.png", (80, 60, 160, 120));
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
    s.ok(&["effect", "image-matte", "--clip", "2", "--path", "mask.png"]);

    let json = s.ok(&["show", "--json"]);
    assert!(json.contains("\"ImageMatte\""), "serialized: {json}");
    assert!(
        json.contains("\"path\": \"mask.png\""),
        "path serialized: {json}"
    );
    let show = s.ok(&["show"]);
    assert!(show.contains("image-matte"), "show lists kind: {show}");

    s.export("image-matte.mp4");
    assert_near(
        &s,
        "image-matte.mp4",
        0.5,
        160,
        120,
        GREEN,
        "mask keeps centre",
    );
    s.assert_px_at("image-matte.mp4", 0.5, 10, 10, RED, "mask hides corner");
    assert_near(
        &s,
        "image-matte.mp4",
        0.5,
        100,
        80,
        GREEN,
        "mask keeps box corner",
    );

    let edl = s.edl();
    let proxies = proxy_files(&edl);
    assert_eq!(
        proxies.len(),
        1,
        "one image-matte composite proxy: {proxies:?}"
    );
    assert_near(&s, &proxies[0], 0.5, 160, 120, GREEN, "proxy keeps centre");
    assert_near(&s, &proxies[0], 0.5, 10, 10, RED, "proxy hides corner");

    let base = Sandbox::new();
    box_mask(&base, "mask.png", (80, 60, 160, 120));
    base.ok(&["init", "--force"]);
    base.ok(&["import", "red.mp4"]);
    base.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    base.ok(&["effect", "image-matte", "--clip", "1", "--path", "mask.png"]);
    base.export("base-image-matte.mp4");
    base.assert_px_at(
        "base-image-matte.mp4",
        0.5,
        160,
        120,
        RED,
        "base keeps centre",
    );
    base.assert_px_at(
        "base-image-matte.mp4",
        0.5,
        10,
        10,
        BLACK,
        "base is black outside",
    );
    let edl = base.edl_track(1);
    let proxies = proxy_files(&edl);
    assert_eq!(
        proxies.len(),
        1,
        "one single-track image-matte proxy: {proxies:?}"
    );
    assert_near(
        &base,
        &proxies[0],
        0.5,
        160,
        120,
        RED,
        "base proxy keeps centre",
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
fn image_matte_multiplies_prior_alpha() {
    let s = Sandbox::new();
    box_mask(&s, "mask.png", (80, 60, 160, 120));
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
    s.ok(&["effect", "crop", "--clip", "2", "--x", "50", "--w", "50"]);
    s.ok(&["effect", "image-matte", "--clip", "2", "--path", "mask.png"]);
    s.export("compose.mp4");
    // Crop keeps x>=160; the mask keeps x 80..240. Their intersection is
    // x 160..240, and a white mask pixel outside the crop stays transparent.
    s.assert_px_at(
        "compose.mp4",
        0.5,
        120,
        120,
        RED,
        "white mask cannot unmask a cropped-out pixel",
    );
    assert_near(
        &s,
        "compose.mp4",
        0.5,
        200,
        120,
        GREEN,
        "mask intersects the cropped picture",
    );
    s.assert_px_at(
        "compose.mp4",
        0.5,
        280,
        120,
        RED,
        "black mask hides the cropped picture",
    );
}

#[test]
fn keyed_image_matte_switches_masks() {
    let s = Sandbox::new();
    left_white_mask(&s, "left.png");
    right_white_mask(&s, "right.png");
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
    s.ok(&["effect", "image-matte", "--clip", "2", "--path", "left.png"]);
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "2",
        "--at",
        "0.5",
        "--path",
        "right.png",
    ]);
    s.export("keyed-image-matte.mp4");
    assert_eq!(s.frame_count("keyed-image-matte.mp4"), 30);
    assert_near(
        &s,
        "keyed-image-matte.mp4",
        0.1,
        60,
        120,
        GREEN,
        "early left mask keeps left",
    );
    s.assert_px_at(
        "keyed-image-matte.mp4",
        0.1,
        260,
        120,
        RED,
        "early right is hidden",
    );
    s.assert_px_at(
        "keyed-image-matte.mp4",
        0.9,
        60,
        120,
        RED,
        "late left is hidden",
    );
    assert_near(
        &s,
        "keyed-image-matte.mp4",
        0.9,
        260,
        120,
        GREEN,
        "late right keeps right",
    );

    let edl = s.edl();
    let proxies = proxy_files(&edl);
    assert_eq!(proxies.len(), 1, "one keyed image-matte proxy: {proxies:?}");
    assert_near(
        &s,
        &proxies[0],
        0.1,
        260,
        120,
        RED,
        "proxy follows early mask",
    );
    assert_near(
        &s,
        &proxies[0],
        0.9,
        260,
        120,
        GREEN,
        "proxy follows late mask",
    );
}

#[test]
fn a_missing_image_matte_file_refuses_export() {
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "1",
        "--path",
        "missing-mask.png",
    ]);
    let err = s.err(&["export", "-o", "bad.mp4"]);
    assert!(
        err.to_ascii_lowercase().contains("missing-mask")
            || err.to_ascii_lowercase().contains("no such file"),
        "the export error names the missing mask: {err}"
    );
}

#[test]
fn an_image_matte_relative_colon_path_exports() {
    let s = Sandbox::new();
    box_mask(&s, "./m:a.png", (80, 60, 160, 120));
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "1"]);
    s.ok(&["effect", "image-matte", "--clip", "1", "--path", "m:a.png"]);
    s.ok(&["export", "-o", "out.mp4"]);
    assert!(s.path().join("out.mp4").is_file());
    assert_near(
        &s,
        "out.mp4",
        0.2,
        160,
        120,
        RED,
        "the colon mask keeps the centre",
    );
}

#[test]
fn image_matte_channel_and_invert_options_render_and_show() {
    let s = Sandbox::new();
    alpha_box_mask(&s, "alpha.png", (80, 60, 160, 120));
    box_mask(&s, "luma.png", (80, 60, 160, 120));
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

    let bad = s.err(&[
        "effect",
        "image-matte",
        "--clip",
        "2",
        "--path",
        "alpha.png",
        "--channel",
        "rgb",
    ]);
    assert!(bad.contains("luma or alpha"), "{bad}");

    // Alpha channel reads the opaque box even though the mask RGB is black
    // (its luma would hide everything).
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "2",
        "--path",
        "alpha.png",
        "--channel",
        "alpha",
    ]);
    let json: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("project json");
    let matte = &json["sequences"][0]["timeline"]["tracks"][1]["segments"][0]["Clip"]["effects"][0]
        ["ImageMatte"];
    assert_eq!(matte["channel"], "alpha", "{matte}");
    assert_eq!(matte["invert"], false, "{matte}");
    s.export("alpha-chan.mp4");
    assert_near(
        &s,
        "alpha-chan.mp4",
        0.5,
        160,
        120,
        GREEN,
        "alpha keeps box",
    );
    s.assert_px_at("alpha-chan.mp4", 0.5, 10, 10, RED, "alpha hides outside");

    // Invert swaps keep/hide on the same alpha mask.
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "2",
        "--path",
        "alpha.png",
        "--channel",
        "alpha",
        "--invert",
    ]);
    let json = s.ok(&["show", "--json"]);
    assert!(json.contains("\"invert\": true"), "{json}");
    s.export("alpha-inv.mp4");
    s.assert_px_at(
        "alpha-inv.mp4",
        0.5,
        160,
        120,
        RED,
        "inverted alpha hides box",
    );
    assert_near(
        &s,
        "alpha-inv.mp4",
        0.5,
        10,
        10,
        GREEN,
        "inverted alpha keeps outside",
    );
    let edl = s.edl();
    let proxies = proxy_files(&edl);
    assert_eq!(proxies.len(), 1, "one alpha/invert proxy: {proxies:?}");
    assert_near(&s, &proxies[0], 0.5, 10, 10, GREEN, "proxy follows invert");

    // Invert also works on the default luma channel.
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "2",
        "--path",
        "luma.png",
        "--invert",
    ]);
    s.export("luma-inv.mp4");
    s.assert_px_at(
        "luma-inv.mp4",
        0.5,
        160,
        120,
        RED,
        "inverted luma hides box",
    );
    assert_near(
        &s,
        "luma-inv.mp4",
        0.5,
        10,
        10,
        GREEN,
        "inverted luma keeps outside",
    );
}

#[test]
fn keyed_image_matte_switches_channel_and_invert() {
    let s = Sandbox::new();
    alpha_box_mask(&s, "alpha.png", (80, 60, 160, 120));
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
        "image-matte",
        "--clip",
        "2",
        "--path",
        "alpha.png",
        "--channel",
        "alpha",
    ]);
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "2",
        "--at",
        "0.5",
        "--path",
        "alpha.png",
        "--channel",
        "alpha",
        "--invert",
    ]);
    s.export("keyed-options.mp4");
    assert_near(
        &s,
        "keyed-options.mp4",
        0.1,
        160,
        120,
        GREEN,
        "early alpha keeps box",
    );
    s.assert_px_at(
        "keyed-options.mp4",
        0.1,
        10,
        10,
        RED,
        "early alpha hides outside",
    );
    s.assert_px_at(
        "keyed-options.mp4",
        0.9,
        160,
        120,
        RED,
        "late inverted hides box",
    );
    assert_near(
        &s,
        "keyed-options.mp4",
        0.9,
        10,
        10,
        GREEN,
        "late inverted keeps outside",
    );
}

#[test]
fn transition_side_carries_image_matte_channel_and_invert() {
    let s = Sandbox::new();
    alpha_box_mask(&s, "alpha.png", (80, 60, 160, 120));
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4", "green.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["add", "green.mp4", "--at", "2", "--in", "0", "--out", "2"]);
    s.ok(&[
        "effect",
        "image-matte",
        "--clip",
        "1",
        "--path",
        "alpha.png",
        "--channel",
        "alpha",
        "--invert",
    ]);
    s.ok(&["transition", "dissolve", "--at", "2", "--frames", "30"]);
    s.export("dissolve-opts.mp4");
    // During the dissolve the red side keeps the inverted alpha mask:
    // outside the box keeps more red than the masked centre.
    let check = |file: &str, label: &str| {
        let outside = s.px_at(file, 1.4, 10, 10);
        let centre = s.px_at(file, 1.4, 160, 120);
        assert!(
            outside[0] > 100 && outside[0] > centre[0] + 50,
            "{label}: transition side keeps inverted-alpha outside ({outside:?}) vs centre ({centre:?})"
        );
        assert!(
            centre[0] < 90,
            "{label}: transition side hides inverted-alpha centre ({centre:?})"
        );
    };
    check("dissolve-opts.mp4", "export");

    let edl = s.edl();
    let proxies = proxy_files(&edl);
    assert!(!proxies.is_empty(), "dissolve/options proxies: {proxies:?}");
    // The transition-span proxy is local 0.4 s at timeline 1.4 s; identify it
    // by the red+green dissolve blend and check the mask on its red side.
    let found = proxies.iter().any(|file| {
        let outside = s.px_at(file, 0.4, 10, 10);
        let centre = s.px_at(file, 0.4, 160, 120);
        outside[1] > 20 && outside[0] > 100 && outside[0] > centre[0] + 50 && centre[0] < 90
    });
    assert!(
        found,
        "transition proxy keeps alpha/invert mask: {proxies:?}"
    );
}
