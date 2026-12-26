//! Hostile text payloads and typed refusals: filter-syntax lookalikes stay
//! literal, invalid text/fonts refuse, and non-text edits touching a text are
//! typed errors that leave the project unchanged.

mod common;

use std::path::Path;
use std::process::Command;

use common::*;
use nle_core::edit::HISTORY_VERSION;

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
    panic!("the text hostile test needs an ffmpeg build with drawtext (libfreetype)");
}

fn system_font() -> String {
    const CANDIDATES: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Supplemental/Verdana.ttf",
        "/System/Library/Fonts/Supplemental/Helvetica.ttc",
        "/Library/Fonts/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    ];
    CANDIDATES
        .iter()
        .copied()
        .find(|path| Path::new(path).is_file())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("a system font is needed for the drawtext font-path test"))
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

fn text_json(s: &Sandbox) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("project json");
    v["sequences"][0]["timeline"]["tracks"]
        .as_array()?
        .iter()
        .flat_map(|t| {
            t["segments"]
                .as_array()
                .map(|a| a.as_slice())
                .unwrap_or(&[])
        })
        .find_map(|seg| seg.get("Text").cloned())
}

fn white_count(s: &Sandbox, file: &str, t: f64) -> usize {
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
        "decode {file}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p[0] > 180 && p[1] > 180 && p[2] > 180)
        .count()
}

#[test]
fn filter_syntax_lookalikes_stay_literal_and_do_not_expand() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base();
    let payload = "a'b:c,d\\e %{n} \"q\"\nline2";
    ok_path(
        &s,
        &path,
        &[
            "text",
            "add",
            payload,
            "--at",
            "0",
            "--dur",
            "2",
            "--size-pct",
            "16",
            "--background",
            "#000000",
        ],
    );
    let text = text_json(&s).expect("text segment");
    assert_eq!(
        text["text"], payload,
        "the exact payload round-trips through JSON"
    );
    ok_path(&s, &path, &["export", "-o", "hostile.mp4"]);
    // %{n} would print the frame number and change between frames; with
    // expansion=none the glyph ink is identical at 0.1 s and 1.9 s.
    let early = white_count(&s, "hostile.mp4", 0.1);
    let late = white_count(&s, "hostile.mp4", 1.9);
    assert!(
        early > 20,
        "the hostile text still rendered: {early} ink pixels"
    );
    assert_eq!(early, late, "expansion=none kept %{{n}} literal");
}

#[test]
fn a_font_path_with_special_characters_exports() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base();
    let font_name = "font:a'b.ttf";
    let font = s.path().join(font_name);
    std::fs::copy(system_font(), &font).expect("copy a real font to the special path");
    ok_path(
        &s,
        &path,
        &[
            "text",
            "add",
            "HI",
            "--at",
            "0",
            "--dur",
            "1",
            "--size-pct",
            "20",
            "--background",
            "#000000",
            "--font",
            font_name,
        ],
    );
    ok_path(&s, &path, &["export", "-o", "special-font.mp4"]);
    let ink = white_count(&s, "special-font.mp4", 0.5);
    assert!(
        ink > 20,
        "a font path containing ':' and \"'\" still renders: {ink} ink pixels"
    );
}

#[test]
fn empty_control_and_oversized_text_are_refused() {
    let s = Sandbox::new();
    s.base();
    let empty = s.err(&["text", "add", "", "--at", "0", "--dur", "1"]);
    assert!(empty.contains("text is empty"), "{empty}");
    let control = s.err(&["text", "add", "a\u{0007}b", "--at", "0", "--dur", "1"]);
    assert!(control.contains("control character"), "{control}");
    let long = "a".repeat(4097);
    let huge = s.err(&["text", "add", &long, "--at", "0", "--dur", "1"]);
    assert!(huge.contains("4096"), "{huge}");
    assert!(
        text_json(&s).is_none(),
        "no refused text reached the project"
    );
    // Newline and tab are ordinary text, not control-character refusals.
    s.ok(&["text", "add", "a\tb\nc", "--at", "0", "--dur", "1"]);
    assert_eq!(text_json(&s).expect("text")["text"], "a\tb\nc");
}

#[test]
fn a_missing_font_is_a_clear_compile_error_at_export() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "text",
        "add",
        "Hi",
        "--at",
        "0",
        "--dur",
        "1",
        "--font",
        "/definitely/not/a/font.ttf",
    ]);
    let out = s.run(&["export", "-o", "nofont.mp4"]);
    assert!(
        !out.status.success(),
        "export with a missing font must refuse"
    );
    let text = merged(&out);
    assert!(
        text.contains("font file not found") && text.contains("/definitely/not/a/font.ttf"),
        "{text}"
    );
    assert!(!s.file("nofont.mp4").exists(), "no partial export");
}

#[test]
fn audio_track_text_and_edit_refusals_leave_the_project_unchanged() {
    let path = drawtext_path();
    let s = Sandbox::new();
    s.base();
    s.ok(&["track", "add", "audio"]);
    let audio = s.err(&[
        "text", "add", "Hi", "--at", "0", "--dur", "1", "--track", "2",
    ]);
    assert!(audio.contains("video tracks"), "{audio}");
    assert!(text_json(&s).is_none());

    // Put a text on the base track (ripples the red clip to start at 2 s).
    ok_path(&s, &path, &["text", "add", "T", "--at", "0", "--dur", "2"]);
    let id = text_json(&s).expect("text")["id"].as_u64().expect("id");
    let id_s = id.to_string();
    let before = s.read(P);

    let split = s.err(&["split", "--at", "1"]);
    assert!(split.contains("can't be split"), "{split}");
    let speed = s.err(&["speed", &id_s, "200"]);
    assert!(speed.contains("no speed"), "{speed}");
    let effect = s.err(&["effect", "eq", "--clip", &id_s]);
    assert!(effect.contains("takes no effects"), "{effect}");
    let transition = s.err(&["transition", "--at", "2", "--frames", "6"]);
    assert!(
        transition.contains("transitions can't touch a text segment"),
        "{transition}"
    );
    let gap = s.err(&["gap", "--at", "1", "--frames", "1"]);
    assert!(gap.contains("can't be split"), "{gap}");
    let extend = s.err(&["extend", "--clip", &id_s, "--edge", "out", "--to", "3"]);
    assert!(extend.contains("can't be extended"), "{extend}");
    assert_eq!(
        s.read(P),
        before,
        "every refusal left the project untouched"
    );
}

#[test]
fn old_project_and_history_versions_are_refused() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["text", "add", "Hi", "--at", "0", "--dur", "1"]);
    let mut v: serde_json::Value = serde_json::from_str(&s.read(P)).expect("json");
    assert_eq!(v["version"], 34);
    v["version"] = serde_json::json!(27);
    s.write(P, &serde_json::to_string_pretty(&v).expect("json"));
    let old_project = s.err(&["show"]);
    assert!(
        old_project.contains("project version 27 is not supported") && old_project.contains("v34"),
        "{old_project}"
    );

    // Restore a current project; an old history sidecar is refused with its
    // version.
    s.base();
    s.ok(&["text", "add", "Hi", "--at", "0", "--dur", "1"]);
    let history = s.state_dir().join("history.json");
    std::fs::create_dir_all(history.parent().expect("state dir")).expect("state dir");
    std::fs::write(
        &history,
        format!("{{\"version\":{},\"stacks\":{{}}}}", HISTORY_VERSION - 1),
    )
    .expect("write old sidecar");
    let old_history = s.err(&["history"]);
    assert!(
        old_history.contains(&format!(
            "history version {} unsupported",
            HISTORY_VERSION - 1
        )) && old_history.contains(&format!("v{HISTORY_VERSION}")),
        "{old_history}"
    );
}
