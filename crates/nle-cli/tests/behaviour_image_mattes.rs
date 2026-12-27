//! Behaviour: image/bitmap matte masks render as luma alpha while keeping YUV
//! colour, multiply prior alpha, take the proxy path, and switch keyed paths.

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
