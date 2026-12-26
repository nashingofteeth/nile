//! Transcript panel: selection maps through the track's time map, cut/keep
//! run as one undoable action batch, and Enter seeks to the mapped start.

use nle_store::TranscriptStore;

use super::super::keys::handle_key;
use super::super::panels::transcript::render_transcript;
use super::super::{App, Mode};
use super::*;

fn transcript_state() -> (App, String) {
    let path = temp_project_path("transcript");
    let transcript = nle_core::Transcript::new(
        1,
        vec![
            nle_core::Word {
                text: "one".into(),
                start: Seconds::from_integer(1),
                end: Seconds::from_integer(2),
            },
            nle_core::Word {
                text: "two".into(),
                start: Seconds::from_integer(2),
                end: Seconds::from_integer(3),
            },
            nle_core::Word {
                text: "three".into(),
                start: Seconds::from_integer(3),
                end: Seconds::from_integer(4),
            },
        ],
    );
    let hash = TranscriptStore::at(&path)
        .import(&transcript)
        .expect("store transcript");
    let mut app = App::new(asset_project(), path);
    app.loaded = true;
    app.playhead = 1.0; // inside clip #1, asset 1
    (app, hash)
}

fn rendered(app: &App) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 10)).unwrap();
    term.draw(|f| render_transcript(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..10)
        .map(|y| {
            (0..70)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn transcript_command_loads_the_active_clip_transcript_and_renders_mapped_words() {
    let (mut app, hash) = transcript_state();
    let notice = cmd(&mut app, "transcript");
    assert!(notice.contains(&hash), "{notice}");
    assert!(matches!(app.mode, Mode::Transcript(_)), "{:?}", app.mode);
    let grid = rendered(&app);
    assert!(grid.contains("#1") && grid.contains("one"), "{grid}");
    assert!(grid.contains("two") && grid.contains("1..2"), "{grid}");
    assert!(grid.contains("three") && grid.contains("2..3"), "{grid}");
}

#[test]
fn colon_transcript_through_command_key_keeps_the_panel_open() {
    let (mut app, hash) = transcript_state();
    let fake = FakeMpv::new();
    handle_key(&mut app, &fake, key(':'));
    assert!(matches!(app.mode, Mode::Command(_)), "{:?}", app.mode);
    for character in format!("transcript {hash}").chars() {
        handle_key(&mut app, &fake, key(character));
    }
    handle_key(
        &mut app,
        &fake,
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ),
    );
    assert!(
        matches!(app.mode, Mode::Transcript(_)),
        "command_key must preserve the transcript panel: {:?}",
        app.mode
    );
}

#[test]
fn empty_transcript_g_and_enter_keys_do_not_panic() {
    let path = temp_project_path("empty-transcript");
    let transcript = nle_core::Transcript::new(1, Vec::new());
    let hash = TranscriptStore::at(&path)
        .import(&transcript)
        .expect("store empty transcript");
    let mut app = App::new(asset_project(), path);
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    let notice = cmd(&mut app, &format!("transcript {hash}"));
    assert!(notice.contains(&hash), "{notice}");
    assert!(matches!(app.mode, Mode::Transcript(_)));
    handle_key(&mut app, &fake, key('g'));
    handle_key(&mut app, &fake, key('G'));
    handle_key(&mut app, &fake, key('v'));
    handle_key(
        &mut app,
        &fake,
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ),
    );
    assert!(matches!(app.mode, Mode::Transcript(_)));
}

#[test]
fn tui_refusal_uses_one_based_track_labels() {
    let path = temp_project_path("off-timeline");
    let transcript = nle_core::Transcript::new(
        1,
        vec![nle_core::Word {
            text: "gone".into(),
            start: Seconds::from_integer(9),
            end: Seconds::from_integer(10),
        }],
    );
    let hash = TranscriptStore::at(&path)
        .import(&transcript)
        .expect("store transcript");
    let mut app = App::new(asset_project(), path);
    app.loaded = true;
    app.playhead = 1.0;
    let fake = FakeMpv::new();
    cmd(&mut app, &format!("transcript {hash}"));
    handle_key(&mut app, &fake, key('d'));
    assert!(
        app.message.contains("on track 1 for asset #1"),
        "{}",
        app.message
    );
    assert!(!app.message.contains("track 0"), "{}", app.message);
}

#[test]
fn d_cuts_the_selected_word_range_as_one_undo_and_lands_the_playhead() {
    let (mut app, _) = transcript_state();
    let fake = FakeMpv::new();
    cmd(&mut app, "transcript");
    handle_key(&mut app, &fake, key('j')); // word 2, source 2..3 -> timeline 1..2
    handle_key(&mut app, &fake, key('d'));
    assert!(matches!(app.mode, Mode::Transcript(_)), "{:?}", app.mode);
    assert_eq!(app.playhead, 1.0, "playhead lands on the mapped start");
    assert!(
        app.message.contains("cut words 2..=2 → 1..2"),
        "{}",
        app.message
    );
    let segs = &app.project.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 4, "{segs:?}");
    assert!(
        matches!(&segs[0], TimelineSegment::Clip(c) if c.asset_in == Seconds::from_integer(1) && c.asset_out == Seconds::from_integer(2))
    );
    assert!(
        matches!(&segs[1], TimelineSegment::Clip(c) if c.asset_in == Seconds::from_integer(3) && c.asset_out == Seconds::from_integer(4))
    );

    cmd(&mut app, "undo");
    let segs = &app.project.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert!(
        matches!(&segs[0], TimelineSegment::Clip(c) if c.asset_in == Seconds::from_integer(1) && c.asset_out == Seconds::from_integer(4))
    );
}

#[test]
fn v_anchor_and_k_keep_only_the_selected_words() {
    let (mut app, _) = transcript_state();
    let fake = FakeMpv::new();
    cmd(&mut app, "transcript");
    handle_key(&mut app, &fake, key('j')); // cursor word 2
    handle_key(&mut app, &fake, key('v')); // anchor at word 2
    handle_key(&mut app, &fake, key('j')); // extend to word 3: source 2..4 -> timeline 1..3
    handle_key(&mut app, &fake, key('K'));
    assert_eq!(
        app.playhead, 0.0,
        "the removed 0..1 prefix compacts the kept start to 0"
    );
    assert!(
        app.message.contains("keep words 2..=3 → 0..1"),
        "{}",
        app.message
    );
    let segs = &app.project.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 3, "{segs:?}");
    assert!(
        matches!(&segs[0], TimelineSegment::Clip(c) if c.asset_in == Seconds::from_integer(2) && c.asset_out == Seconds::from_integer(4))
    );
    assert!(matches!(app.mode, Mode::Transcript(st) if st.anchor.is_none()));
}

#[test]
fn enter_seeks_the_playhead_to_the_mapped_selection_start() {
    let (mut app, _) = transcript_state();
    let fake = FakeMpv::new();
    cmd(&mut app, "transcript");
    handle_key(&mut app, &fake, key('j')); // word 2 maps to timeline 1..2
    app.playhead = 2.5;
    handle_key(
        &mut app,
        &fake,
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Enter,
            crossterm::event::KeyModifiers::NONE,
        ),
    );
    assert_eq!(app.playhead, 1.0, "seek lands on the selected mapped start");
    assert!(app.message.contains("transcript →"), "{}", app.message);
}

#[test]
fn transcript_command_refuses_when_the_asset_has_no_stored_transcript() {
    let path = temp_project_path("no-transcript");
    let mut app = App::new(asset_project(), path);
    app.loaded = true;
    app.playhead = 1.0;
    let notice = cmd(&mut app, "transcript");
    assert!(notice.contains("no stored transcript"), "{notice}");
    assert!(matches!(app.mode, Mode::Normal), "{:?}", app.mode);
}
