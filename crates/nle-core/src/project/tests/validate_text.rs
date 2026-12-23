use super::*;
use crate::timeline::{MAX_TEXT_BYTES, TextSegment, TextStyle};

fn text_project(style: TextStyle, text: &str, duration: Seconds) -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Text(TextSegment {
        id: 1,
        duration,
        text: text.into(),
        style,
    })];
    p
}

fn refused_on_load(p: &Project, needle: &str) {
    assert!(
        matches!(
            p.validate(),
            Err(ProjectError::Timeline(TimelineError::Corrupt(ref msg)))
                if msg.contains(needle)
        ),
        "validate should report {needle:?}: {:?}",
        p.validate()
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nile.json");
    std::fs::write(&path, serde_json::to_string(p).unwrap()).unwrap();
    assert!(
        matches!(
            Project::load(&path),
            Err(ProjectError::Timeline(TimelineError::Corrupt(ref msg)))
                if msg.contains(needle)
        ),
        "load should report {needle:?}: {:?}",
        Project::load(&path)
    );
}

#[test]
fn invalid_text_segments_are_refused_on_load() {
    let style = || TextStyle {
        font: Some("/fonts/a.ttf".into()),
        ..TextStyle::default()
    };
    let frame = Seconds::new(1, 30);

    refused_on_load(&text_project(style(), "", frame), "text is empty");
    refused_on_load(
        &text_project(style(), "a\u{0007}b", frame),
        "control character",
    );
    let long = "a".repeat(MAX_TEXT_BYTES + 1);
    refused_on_load(&text_project(style(), &long, frame), "4096");

    for size in [0, 101] {
        let bad = TextStyle {
            size_pct: size,
            ..style()
        };
        refused_on_load(&text_project(bad, "Hi", frame), "outside 1..=100");
    }
    for bad_font in ["   ", "a\u{0007}b"] {
        let bad = TextStyle {
            font: Some(bad_font.into()),
            ..style()
        };
        let needle = if bad_font.trim().is_empty() {
            "font path is empty"
        } else {
            "font path contains a control character"
        };
        refused_on_load(&text_project(bad, "Hi", frame), needle);
    }

    refused_on_load(
        &text_project(style(), "Hi", Seconds::new(1, 60)),
        "shorter than one frame",
    );
    assert!(
        text_project(style(), "Hi", frame).validate().is_ok(),
        "one-frame text is valid"
    );
}
