//! The watch panel: sequence switching, the note form and annotation output.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use nle_core::AnnotationKind;
use nle_core::annotation::Anchor;
use nle_core::timeline::Segment as TimelineSegment;
use nle_core::{Clip, Seconds};

use super::super::keys::handle_key;
use super::super::panels::hints_for;
use super::super::panels::watch::render_watch;
use super::super::{App, Mode};
use super::Call;
use super::*;

fn watch_app() -> App {
    let mut project = asset_project();
    project
        .add_sequence("clip: second", None, None)
        .expect("second sequence");
    let mut app = App::new(project, temp_project_path("watch-panel"));
    app.playhead = 1.0;
    app
}

fn grid(app: &App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| render_watch(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(app: &mut App, player: &FakeMpv, code: KeyCode) {
    handle_key(app, player, KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn the_panel_lists_every_sequence_and_opens_on_the_active_one() {
    let mut app = watch_app();
    let notice = cmd(&mut app, "watch");
    assert!(notice.contains("watch"), "{notice}");
    assert!(matches!(app.mode, Mode::Watch(_)), "{:?}", app.mode);
    // The notice names the mode; the key help lives only in `hints_for`.
    assert_eq!(app.message, "watch", "{:?}", app.message);
    assert!(!app.message.contains('·'), "{}", app.message);
    assert!(
        !app.message.contains("space play") && !app.message.contains("q close"),
        "no key cheat-sheet in the message: {}",
        app.message
    );

    let text = grid(&app, 80, 10);
    assert!(text.contains("watch"), "{text}");
    assert!(text.contains("#1"), "{text}");
    assert!(text.contains("#2"), "{text}");
    assert!(text.contains("clip: second"), "{text}");
    assert!(text.contains("no notes yet"), "{text}");
    assert!(
        !text.contains("a adds one"),
        "no key hint in the list: {text}"
    );
    let hints = hints_for(&app).join("\n");
    assert!(
        hints.contains("]") && hints.contains("space play") && hints.contains("a note"),
        "keys still come from hints_for: {hints}"
    );
}

#[test]
fn a_note_pauses_and_lands_as_a_timeline_annotation() {
    let mut app = watch_app();
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    let before = app.project.annotations_for(app.project.active_id()).count();

    press(&mut app, &player, KeyCode::Char('a'));
    assert!(
        matches!(&app.mode, Mode::Watch(state) if state.note.is_some()),
        "{:?}",
        app.mode
    );
    assert_eq!(app.message, "watch: note", "{:?}", app.message);
    assert!(!app.message.contains('·'), "{}", app.message);
    for character in "too tight".chars() {
        press(&mut app, &player, KeyCode::Char(character));
    }
    press(&mut app, &player, KeyCode::Enter);

    let annotations: Vec<_> = app
        .project
        .annotations_for(app.project.active_id())
        .collect();
    assert_eq!(annotations.len(), before + 1);
    let note = annotations.last().expect("the note");
    assert!(
        matches!(&note.kind, AnnotationKind::Note { text } if text == "too tight"),
        "{:?}",
        note.kind
    );
    assert_eq!(
        app.project
            .annotation_span(note)
            .map(|(start, _)| nle_core::secs_f64(&start)),
        Some(1.0)
    );
    assert!(
        player
            .calls()
            .iter()
            .any(|call| matches!(call, Call::SetPause(true))),
        "a pauses before the timestamp"
    );
}

#[test]
fn brackets_switch_sequences_and_q_or_colon_leaves_watch() {
    let mut app = watch_app();
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    let first = app.project.active_id();

    press(&mut app, &player, KeyCode::Char(']'));
    assert_ne!(app.project.active_id(), first);
    assert!(
        player
            .calls()
            .iter()
            .any(|call| matches!(call, Call::SetPause(false))),
        "] autoplays"
    );
    press(&mut app, &player, KeyCode::Char('['));
    assert_eq!(app.project.active_id(), first);

    press(&mut app, &player, KeyCode::Char('q'));
    assert!(matches!(app.mode, Mode::Normal));
    cmd(&mut app, "watch");
    press(&mut app, &player, KeyCode::Char(':'));
    assert!(matches!(app.mode, Mode::Command(_)));
}

#[test]
fn opens_watch_through_the_command_line() {
    let mut app = watch_app();
    let player = FakeMpv::new();
    press(&mut app, &player, KeyCode::Char(':'));
    for character in "watch".chars() {
        press(&mut app, &player, KeyCode::Char(character));
    }
    press(&mut app, &player, KeyCode::Enter);
    assert!(
        matches!(app.mode, Mode::Watch(_)),
        "the command line must keep the watch panel open: {:?}",
        app.mode
    );
}

#[test]
fn a_seek_while_paused_moves_the_playhead_and_note() {
    let mut app = watch_app();
    app.loaded = true;
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    assert_eq!(app.playhead, 1.0);
    press(&mut app, &player, KeyCode::Char('l'));
    assert_eq!(app.playhead, 6.0, "paused seek updates the model");
    press(&mut app, &player, KeyCode::Char('a'));
    press(&mut app, &player, KeyCode::Char('x'));
    press(&mut app, &player, KeyCode::Enter);
    let note = app
        .project
        .annotations_for(app.project.active_id())
        .last()
        .expect("the note");
    assert_eq!(
        app.project
            .annotation_span(note)
            .map(|(start, _)| nle_core::secs_f64(&start)),
        Some(6.0)
    );
}

#[test]
fn space_restarts_at_eof() {
    let mut app = watch_app();
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    app.eof = true;
    press(&mut app, &player, KeyCode::Char(' '));
    assert!(
        player
            .calls()
            .iter()
            .any(|call| matches!(call, Call::SeekAbs(0.0))),
        "{:?}",
        player.calls()
    );
    assert!(
        player
            .calls()
            .iter()
            .any(|call| matches!(call, Call::SetPause(false))),
        "{:?}",
        player.calls()
    );
}

#[test]
fn the_sequence_list_scrolls_to_the_selection() {
    let mut project = asset_project();
    for index in 0..19 {
        project
            .add_sequence(format!("clip {index}"), None, None)
            .expect("sequence");
    }
    let mut app = App::new(project, temp_project_path("watch-scroll"));
    cmd(&mut app, "watch");
    let player = FakeMpv::new();
    press(&mut app, &player, KeyCode::Char('G'));
    let text = grid(&app, 50, 8);
    assert!(text.contains("#20"), "the last row is visible: {text}");
}

#[test]
fn an_active_audio_track_does_not_swallow_the_note() {
    let mut project = asset_project();
    let probe = RawProbe {
        streams: vec![RawStream {
            index: 0,
            codec_type: Some("audio".into()),
            codec_name: Some("aac".into()),
            ..RawStream::default()
        }],
        format: RawFormat {
            duration: Some("10".into()),
            ..RawFormat::default()
        },
    };
    let (audio_asset, _) = project
        .add_asset("/media/audio.m4a".into(), probe)
        .expect("audio asset");
    project.timeline.tracks.push(Track {
        kind: TrackKind::Audio,
        muted: false,
        segments: vec![TimelineSegment::Clip(Clip {
            id: 99,
            asset: audio_asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(3),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        })],
    });
    let mut app = App::new(project, temp_project_path("watch-audio"));
    app.playhead = 1.0;
    app.active_track = 1;
    app.loaded = true;
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    press(&mut app, &player, KeyCode::Char('a'));
    press(&mut app, &player, KeyCode::Char('x'));
    press(&mut app, &player, KeyCode::Enter);
    assert!(
        matches!(&app.mode, Mode::Watch(state) if state.note.is_none()),
        "the note was submitted: {:?} ({})",
        app.mode,
        app.message
    );
    let note = app
        .project
        .annotations_for(app.project.active_id())
        .last()
        .expect("the note");
    assert!(matches!(note.kind, AnnotationKind::Note { .. }));
    let Anchor::Timeline { start, .. } = &note.anchor else {
        panic!("timeline anchor");
    };
    assert_eq!(
        start.clip, 1,
        "the note anchors to the video clip, not the audio clip"
    );
}

#[test]
fn a_failed_note_keeps_its_text() {
    let mut project = asset_project();
    project.timeline.tracks = vec![Track {
        kind: TrackKind::Audio,
        muted: false,
        segments: Vec::new(),
    }];
    let mut app = App::new(project, temp_project_path("watch-no-video"));
    app.loaded = true;
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    press(&mut app, &player, KeyCode::Char('a'));
    for character in "keep me".chars() {
        press(&mut app, &player, KeyCode::Char(character));
    }
    press(&mut app, &player, KeyCode::Enter);
    assert!(
        matches!(&app.mode, Mode::Watch(state) if state.note.as_deref() == Some("keep me")),
        "a failed note is restored, not lost: {:?}",
        app.mode
    );
}

#[test]
fn a_note_on_a_video_gap_is_restored() {
    let mut app = watch_app();
    app.loaded = true;
    app.playhead = 3.5; // the fixture's gap on the video track
    let player = FakeMpv::new();
    cmd(&mut app, "watch");
    press(&mut app, &player, KeyCode::Char('a'));
    for character in "gap".chars() {
        press(&mut app, &player, KeyCode::Char(character));
    }
    press(&mut app, &player, KeyCode::Enter);
    assert!(
        matches!(&app.mode, Mode::Watch(state) if state.note.as_deref() == Some("gap")),
        "a failed anchor restores the text: {:?}",
        app.mode
    );
}
