//! Behaviour: rendered text titles — add/edit via `nile text`, export pixels
//! (transparent over picture, text over black, opaque card), proxy/EDL,
//! trim/delete/yank/paste, undo and reload.

mod common;

use std::path::Path;
use std::process::Command;

use common::*;

/// A PATH that reaches a drawtext-capable ffmpeg. CI's downloaded ffmpeg 9
/// (gpl) has it; a slim host build (brew's `ffmpeg` without libfreetype) does
/// not, so on macOS we fall back to the keg-only `ffmpeg-full` bin dir when
/// it exists. A host with neither fails loudly instead of skipping the
/// pixel proof.
fn drawtext_path() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    let has = Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "filter=drawtext"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("Filter drawtext"))
        .unwrap_or(false);
    if has {
        return current;
    }
    let full = Path::new("/opt/homebrew/opt/ffmpeg-full/bin");
    if full.join("ffmpeg").is_file() {
        return format!("{}:{current}", full.display());
    }
    panic!("the text behaviour test needs an ffmpeg build with the drawtext filter (libfreetype)");
}

fn ok_path(s: &Sandbox, path: &str, args: &[&str]) -> String {
    let out = s.run_with_env(&[("PATH", path)], args);
    assert!(
        out.status.success(),
        "nile {args:?} should have succeeded:\n{}",
        merged(&out)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Decode one full frame at `t` seconds as packed RGB24.
fn frame_rgb(s: &Sandbox, file: &str, t: f64) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .current_dir(s.path())
        .args([
            "-v",
            "error",
            "-y",
            "-ss",
            &format!("{t}"),
            "-i",
            file,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .output()
        .expect("spawn ffmpeg decode");
    assert!(
        out.status.success(),
        "decode {file} at {t}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.is_empty(), "no frame at {t} s in {file}");
    out.stdout
}

/// Decode one image or one indexed video frame as full-frame packed RGB24.
fn raw_rgb(s: &Sandbox, file: &str, frame: Option<i64>) -> Vec<u8> {
    let mut cmd = Command::new("ffmpeg");
    cmd.current_dir(s.path())
        .args(["-v", "error", "-y", "-i", file]);
    if let Some(frame) = frame {
        cmd.args(["-vf", &format!("select=eq(n\\,{frame})")]);
    }
    let out = cmd
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("spawn ffmpeg decode");
    assert!(
        out.status.success(),
        "decode {file} frame {frame:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.is_empty(), "no frame in {file}");
    out.stdout
}

fn white_pixels(rgb: &[u8]) -> usize {
    rgb.as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p[0] > 180 && p[1] > 180 && p[2] > 180)
        .count()
}

fn rgb_psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len(), "matching decoded frame sizes");
    let mse = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum::<f64>()
        / a.len() as f64;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0f64 * 255.0 / mse).log10()
    }
}

/// Count pixels in a 320×240 frame close to white (glyph ink) and read the
/// corner pixel (background).
fn ink_and_corner(s: &Sandbox, file: &str, t: f64) -> (usize, [u8; 3]) {
    let rgb = frame_rgb(s, file, t);
    let mut white = 0usize;
    for chunk in rgb.as_chunks::<3>().0 {
        if chunk[0] > 180 && chunk[1] > 180 && chunk[2] > 180 {
            white += 1;
        }
    }
    let corner = [rgb[0], rgb[1], rgb[2]];
    (white, corner)
}

fn text_in(s: &Sandbox) -> Option<(u32, String)> {
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    for track in v["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .expect("tracks")
    {
        for seg in track["segments"].as_array().expect("segments") {
            if let Some(text) = seg.get("Text") {
                return Some((
                    text["id"].as_u64().expect("text id") as u32,
                    text["text"].as_str().expect("text").to_string(),
                ));
            }
        }
    }
    None
}

fn text_count(s: &Sandbox) -> usize {
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    v["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .expect("tracks")
        .iter()
        .flat_map(|t| t["segments"].as_array().expect("segments"))
        .filter(|seg| seg.get("Text").is_some())
        .count()
}

#[test]
fn text_add_renders_over_picture_exports_proxies_and_undoes() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base(); // red 0–2, green 2–4, blue 4–6 on video track 1
    ok_path(&s, &path, &["track", "add", "video"]);
    let out = ok_path(
        &s,
        &path,
        &[
            "text",
            "add",
            "HELLO",
            "--at",
            "0",
            "--dur",
            "2",
            "--track",
            "2",
            "--size-pct",
            "20",
            "--color",
            "#ffffff",
        ],
    );
    assert!(out.contains("add text") || out.contains("added"), "{out}");
    let (id, text) = text_in(&s).expect("a text segment on the track");
    assert_eq!(text, "HELLO");
    assert!(id >= 1);
    assert!(s.ok(&["show"]).contains("text #"), "show lists text");

    // Export: at 0.5 s the base red clip shows through with white glyphs on
    // top; after the text ends (2.5 s) the frame is plain green.
    let report = s.export_report_on_env(&path, "out.mp4");
    assert!(
        report.contains("exported") || report.contains("out.mp4"),
        "{report}"
    );
    let (white, corner) = ink_and_corner(&s, "out.mp4", 0.5);
    assert!(white > 40, "white glyph ink over the red clip: {white}");
    assert!(
        corner[0] > 180 && corner[1] < 60 && corner[2] < 60,
        "the transparent text leaves the red background visible: {corner:?}"
    );
    let (later_white, later_corner) = ink_and_corner(&s, "out.mp4", 2.5);
    assert_eq!(later_white, 0, "no text after 2 s");
    assert!(
        later_corner[1] > 90 && later_corner[0] < 50,
        "green clip after the text: {later_corner:?}"
    );
    assert_eq!(
        s.frame_count("out.mp4"),
        180,
        "the timeline is unchanged: 6 s @ 30 fps"
    );

    // The composite EDL renders a proxy window for the transparent text over
    // picture (Mix), so the monitor plays the text through the export graph.
    let edl = ok_path(&s, &path, &["edl"]);
    assert!(edl.starts_with("edl://"), "{edl}");
    assert!(
        edl.contains("cache") || edl.contains("proxy"),
        "the text window is proxied: {edl}"
    );
    let still = ok_path(&s, &path, &["still", "--at", "0.5", "--out", "frame.png"]);
    assert!(still.contains("frame.png") || !still.is_empty());
    let png = s.file("frame.png");
    assert!(png.exists(), "the still rendered");

    // Undo removes the text as one entry and restores the 6 s timeline.
    ok_path(&s, &path, &["undo"]);
    assert!(text_in(&s).is_none());
    assert_eq!(text_count(&s), 0);

    // Redo restores it; the saved project reloads and a fresh command sees it.
    ok_path(&s, &path, &["redo"]);
    assert_eq!(text_in(&s).map(|(_, t)| t), Some("HELLO".to_string()));
    let show = ok_path(&s, &path, &["show"]);
    assert!(show.contains("HELLO"), "{show}");
}

#[test]
fn an_opaque_background_is_a_card_and_set_edits_content_and_style() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base();
    // On the base track, a 1 s title card with an opaque black background
    // ripples the red clip to start at 1 s.
    ok_path(
        &s,
        &path,
        &[
            "text",
            "add",
            "Title",
            "--at",
            "0",
            "--dur",
            "1",
            "--background",
            "#000000",
        ],
    );
    let (id, _) = text_in(&s).expect("text");
    let report = s.export_report_on_env(&path, "card.mp4");
    assert!(!report.is_empty());
    let (white, corner) = ink_and_corner(&s, "card.mp4", 0.5);
    assert!(white > 20, "glyph ink on the card: {white}");
    assert!(
        corner[0] < 30 && corner[1] < 30 && corner[2] < 30,
        "the opaque card covers the red clip: {corner:?}"
    );
    let (_, after) = ink_and_corner(&s, "card.mp4", 1.5);
    assert!(
        after[0] > 180 && after[1] < 60,
        "the rippled red clip starts after the card: {after:?}"
    );

    // Edit the title and give it a green glyph; undo restores the old text in
    // one entry and the saved project still validates on reload.
    ok_path(
        &s,
        &path,
        &[
            "text",
            "set",
            "New",
            "--clip",
            &id.to_string(),
            "--size-pct",
            "30",
            "--color",
            "#00ff00",
            "--background",
            "#000000",
        ],
    );
    assert_eq!(text_in(&s).map(|(_, t)| t), Some("New".to_string()));
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("json");
    assert_eq!(v["version"], 38);
    assert_eq!(
        v["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Text"]["style"]["size_pct"],
        30
    );
    ok_path(&s, &path, &["undo"]);
    assert_eq!(text_in(&s).map(|(_, t)| t), Some("Title".to_string()));
    ok_path(&s, &path, &["redo"]);
    assert_eq!(text_in(&s).map(|(_, t)| t), Some("New".to_string()));
    // Reload (a fresh CLI invocation loads and validates the saved file).
    assert!(ok_path(&s, &path, &["show"]).contains("New"));
}

#[test]
fn a_text_trims_yanks_pastes_and_deletes_like_a_clip() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base();
    ok_path(
        &s,
        &path,
        &["text", "add", "Clip", "--at", "0", "--dur", "2"],
    );
    let (id, _) = text_in(&s).expect("text");
    let id_s = id.to_string();
    // Trim out (leave-gap): 2 s -> 1.5 s; the track gains a gap tail.
    ok_path(&s, &path, &["trim-out", "--clip", &id_s, "--at", "1.5"]);
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("json");
    let dur = v["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Text"]["duration"]
        .as_str()
        .expect("duration");
    assert_eq!(dur, "3/2", "trimmed to 1.5 s");

    // Yank the text and paste it later: the register round-trips the segment
    // with a fresh id and the same text.
    ok_path(&s, &path, &["yank", "--clip", &id_s]);
    ok_path(&s, &path, &["paste", "--at", "4"]);
    assert_eq!(text_count(&s), 2, "the pasted copy is a segment too");
    let (second_id, second_text) = text_in_from(&s, 4.0).expect("pasted text");
    assert_eq!(second_text, "Clip");
    assert_ne!(second_id, id, "a fresh id");

    // Delete (ripple) removes a text and joins its neighbours.
    ok_path(
        &s,
        &path,
        &["delete", "--clip", &second_id.to_string(), "--ripple"],
    );
    assert_eq!(text_count(&s), 1);
    // Undo restores the deleted text in one entry.
    ok_path(&s, &path, &["undo"]);
    assert_eq!(text_count(&s), 2);
}

/// A rational serialized as `"n/d"` or `"n"` as f64.
fn rat(v: &serde_json::Value) -> f64 {
    let s = v.as_str().unwrap_or("0");
    match s.split_once('/') {
        Some((n, d)) => n.parse::<f64>().unwrap_or(0.0) / d.parse::<f64>().unwrap_or(1.0),
        None => s.parse().unwrap_or(0.0),
    }
}

/// The text segment covering `at` seconds (by walking durations in the JSON).
fn text_in_from(s: &Sandbox, at: f64) -> Option<(u32, String)> {
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    for track in v["sequences"][0]["timeline"]["tracks"]
        .as_array()
        .expect("tracks")
    {
        let mut cursor = 0.0f64;
        for seg in track["segments"].as_array().expect("segments") {
            if let Some(clip) = seg.get("Clip") {
                let speed = rat(&clip["speed"]);
                let dur = (rat(&clip["asset_out"]) - rat(&clip["asset_in"])) / speed;
                if cursor <= at && at < cursor + dur {
                    return None;
                }
                cursor += dur;
            } else if let Some(text) = seg.get("Text") {
                let dur = rat(&text["duration"]);
                if cursor <= at && at < cursor + dur {
                    return Some((
                        text["id"].as_u64()? as u32,
                        text["text"].as_str()?.to_string(),
                    ));
                }
                cursor += dur;
            } else if let Some(gap) = seg.get("Gap") {
                cursor += rat(&gap["duration"]);
            }
        }
    }
    None
}

trait SandboxExt {
    fn export_report_on_env(&self, path: &str, name: &str) -> String;
}

impl SandboxExt for Sandbox {
    fn export_report_on_env(&self, path: &str, name: &str) -> String {
        let out = self.run_with_env(&[("PATH", path)], &["export", "-o", name]);
        assert!(
            out.status.success(),
            "export {name} failed:\n{}",
            merged(&out)
        );
        merged(&out)
    }
}

#[test]
fn text_add_records_its_own_position_for_undo() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base();
    s.ok(&["seek", "0"]);
    ok_path(&s, &path, &["text", "add", "Hi", "--at", "5", "--dur", "1"]);
    ok_path(&s, &path, &["undo"]);
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    assert_eq!(text_count(&s), 0, "undo removed the text");
    assert_eq!(
        v["sequences"][0]["playhead"], "5/1",
        "undo returns to the --at the text edit was made from"
    );
}

#[test]
fn unicode_quotes_and_newlines_match_between_still_proxy_and_export() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.ok(&["init", "--force"]);
    s.ok(&["import", "red.mp4"]);
    s.ok(&["add", "red.mp4", "--in", "0", "--out", "2"]);
    s.ok(&["track", "add", "video"]);
    let payload = "Ünïcode \"quote\" 'apos'\nsecond — café";
    let out = ok_path(
        &s,
        &path,
        &[
            "text",
            "add",
            payload,
            "--at",
            "0",
            "--dur",
            "1",
            "--track",
            "2",
            "--size-pct",
            "16",
        ],
    );
    assert!(out.contains("add text") || out.contains("added"), "{out}");
    let (id, text) = text_in(&s).expect("text segment");
    assert_eq!(
        text, payload,
        "the unicode/quote/newline payload round-trips"
    );
    assert!(
        s.ok(&["show"]).contains(&format!("text #{id}")),
        "show lists the unicode title"
    );

    // TUI smoke: render the loaded project, including the multiline payload.
    #[cfg(feature = "tui")]
    {
        let dump = s.ok(&["edit", "--dump", "--dump-size", "80x24"]);
        assert!(dump.contains("text #"), "TUI dump lists the title: {dump}");
        assert!(!dump.contains("panicked"), "{dump}");
    }

    let still = ok_path(&s, &path, &["still", "--at", "0.5", "--out", "frame.png"]);
    assert!(still.contains("frame.png") || !still.is_empty());
    assert!(s.file("frame.png").exists(), "the still rendered");
    let report = s.export_report_on_env(&path, "out.mp4");
    assert!(
        report.contains("exported") || report.contains("out.mp4"),
        "{report}"
    );
    let edl = ok_path(&s, &path, &["edl"]);
    assert!(edl.starts_with("edl://"), "{edl}");
    let proxies: Vec<String> = edl_paths(&edl)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("/proxy/"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        proxies.len(),
        1,
        "one text-window proxy in the monitor EDL: {proxies:?} {edl}"
    );
    let proxy = &proxies[0];
    assert_eq!(s.frame_count(proxy), 30, "one-second window at 30 fps");

    let still_rgb = raw_rgb(&s, "frame.png", None);
    let export_rgb = raw_rgb(&s, "out.mp4", Some(15));
    let proxy_rgb = raw_rgb(&s, proxy, Some(15));
    for (label, rgb) in [
        ("still", &still_rgb),
        ("export", &export_rgb),
        ("proxy", &proxy_rgb),
    ] {
        assert!(
            white_pixels(rgb) > 20,
            "{label} renders the unicode glyph ink"
        );
        assert!(
            rgb[0] > 180 && rgb[1] < 60 && rgb[2] < 60,
            "{label} keeps the transparent red background: {:?}",
            [rgb[0], rgb[1], rgb[2]]
        );
    }
    let still_export = rgb_psnr(&still_rgb, &export_rgb);
    let proxy_export = rgb_psnr(&proxy_rgb, &export_rgb);
    let still_proxy = rgb_psnr(&still_rgb, &proxy_rgb);
    assert!(
        still_export >= 25.0,
        "still vs export frame 15: {still_export:.2} dB"
    );
    assert!(
        proxy_export >= 25.0,
        "monitor proxy vs export frame 15: {proxy_export:.2} dB"
    );
    assert!(
        still_proxy >= 25.0,
        "still vs monitor proxy frame 15: {still_proxy:.2} dB"
    );
}
