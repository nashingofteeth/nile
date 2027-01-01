//! TUI unit tests, split by the mode or panel under test.
//!
//! Fixtures live here; each child file reaches them and the module under
//! test through `use super::*` (and `super::super` for private helpers).

use super::keys::command::run_command;
use super::panels::status::render_status;
use super::*;
use nle_core::Project;
use nle_core::edit;
use nle_core::time::Seconds;
use nle_core::timeline::{Gap as TimelineGap, Timeline, Track, TrackKind};
use std::path::PathBuf;

mod adjustment;
mod command;
mod crop_keys;
mod docs_keys;
mod extend;
mod extend_sides;
mod filmstrip;
mod fx;
mod fx_colour;
mod fx_matte;
mod fx_nudge;
mod fx_nudge_keys;
mod history_panel;
mod import;
mod intent_panel;
mod jobs_panel;
mod keys;
mod lock;
mod markers_panel;
mod motion;
mod playhead;
mod pool;
mod pool_insert;
mod preview;
mod render;
mod run_lifecycle;
mod sequences_panel;
mod settings_panel;
mod status;
mod sync;
mod sync_legacy;
mod sync_persistence;
mod transcript_panel;
mod transition_form;
mod visual;
mod visual_drag;

fn asset_project() -> Project {
    // [Clip #1 [0..3) src 1..4] [Gap 2 @3..5] [Clip #2 [5..7) src 0..2],
    // asset 1 is 10s long: headroom on both sides.
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = nle_core::testing::probe_video("10");
    let (a, _) = p.add_asset("/media/red.mp4".into(), probe).expect("asset");
    p.timeline = Timeline {
        tracks: vec![Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments: vec![
                TimelineSegment::Clip(nle_core::Clip {
                    id: 1,
                    asset: a,
                    asset_in: Seconds::from_integer(1),
                    asset_out: Seconds::from_integer(4),
                    speed: Seconds::from_integer(1),
                    effects: Vec::new(),
                    link: None,
                }),
                TimelineSegment::Gap(TimelineGap {
                    duration: Seconds::from_integer(2),
                }),
                TimelineSegment::Clip(nle_core::Clip {
                    id: 2,
                    asset: a,
                    asset_in: Seconds::from_integer(0),
                    asset_out: Seconds::from_integer(2),
                    speed: Seconds::from_integer(1),
                    effects: Vec::new(),
                    link: None,
                }),
            ],
        }],
    };
    p
}

/// [C1 0..3][C2 3..6] with a 1 s dissolve at the 3.0 cut:
/// C1' 0..2 · blend [2, 3) · C2' 3..5.
fn blend_pair() -> Project {
    let mut p = asset_project();
    let a = p.media[0].id;
    let clip = |id, out: i64| {
        TimelineSegment::Clip(nle_core::Clip {
            id,
            asset: a,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(out),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 3), clip(2, 3)];
    let batch = edit::add_transition_on(
        &p,
        0,
        3.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut h = edit::History::default();
    h.apply(&mut p, batch, 0).unwrap();
    p
}

/// Run a `:cmd` and report what the user sees (the action runner sets
/// the message itself; built-ins return a notice).
fn cmd(app: &mut App, line: &str) -> String {
    match run_command(app, &FakeMpv::new(), line) {
        Some(msg) => msg,
        None => app.message.clone(),
    }
}

/// A project the composite preview can build (gaps need a size).
fn watchable_project() -> Project {
    let mut p = asset_project();
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    p
}

/// Put the app in the pool panel with `sel` selected (no player needed).
fn open_pool_mode(app: &mut App, sel: usize) {
    app.mode = Mode::Pool(PoolState {
        sel,
        pos: 0.0,
        resume: app.playhead,
    });
    app.pool_on_monitor = true;
}

fn clip_of(p: &Project, id: u32) -> nle_core::Clip {
    p.timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|s| match s {
            TimelineSegment::Clip(c) => Some(c),
            TimelineSegment::Gap(_)
            | TimelineSegment::Transition(_)
            | TimelineSegment::Text(_)
            | TimelineSegment::Adjustment(_)
            | TimelineSegment::Sequence(_) => None,
        })
        .find(|c| c.id == id)
        .unwrap()
        .clone()
}

fn seg_clip(id: u32, dur: i64) -> TimelineSegment {
    TimelineSegment::Clip(nle_core::Clip {
        id,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(dur),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })
}

fn project() -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::new(30, 1));
    p.timeline = Timeline {
        tracks: vec![Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments: vec![
                seg_clip(1, 3),
                TimelineSegment::Gap(TimelineGap {
                    duration: Seconds::from_integer(2),
                }),
                seg_clip(2, 2),
            ],
        }],
    };
    p
}

fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

/// A project path under the system temp dir, so undo/redo's save doesn't
/// write into the repo. The counter keeps two calls with the same tag apart
/// (tests run in parallel in one process).
fn temp_project_path(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("nle-tui-test-{}-{tag}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("t.json")
}

/// One rendered status row, as text (colors are not asserted).
fn status_row(app: &App) -> String {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut term = Terminal::new(TestBackend::new(100, 1)).unwrap();
    term.draw(|f| render_status(f, f.area(), app)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..100u16).map(|x| buf[(x, 0)].symbol()).collect()
}

/// Give one clip an explicit effect list (the panel tests don't need the
/// edit path; `d`/`D`/undo are what they exercise).
fn set_effects(app: &mut App, clip: u32, effects: Vec<nle_core::timeline::Effect>) {
    // Through the public write path, then forget the entry: this is fixture
    // setup, not an edit under test.
    app.project
        .edit_tracks(0, |p| {
            for track in &mut p.timeline.tracks {
                for seg in &mut track.segments {
                    if let TimelineSegment::Clip(c) = seg
                        && c.id == clip
                    {
                        c.effects = effects.clone();
                    }
                }
            }
            Ok(format!("fixture: effects on clip #{clip}"))
        })
        .unwrap();
    app.project.reset_history();
}

// ---- input routing, against a fake monitor (no mpv process) ----

use std::cell::RefCell;

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Load(String, Option<f64>),
    LoadWithAudio(String, Option<f64>, Option<PathBuf>),
    SetPause(bool),
    TogglePause,
    SeekAbs(f64),
    SeekRel(f64),
    SetTitle(String),
}

/// Records what the TUI asks the monitor to do. Interior mutability because
/// the `Mpv` trait takes `&self`.
#[derive(Default)]
struct FakeMpv {
    state: RefCell<PlaybackState>,
    calls: RefCell<Vec<Call>>,
}

impl FakeMpv {
    fn new() -> Self {
        Self::default()
    }
    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

#[test]
fn live_monitor_defaults_keep_filmstrips_off() {
    let mut app = App::new(asset_project(), temp_project_path("live-defaults"));
    assert!(!app.preview_enabled, "App::new is the test/dump path");
    enable_live_monitor(&mut app);
    assert!(app.preview_enabled, "the live path enables the monitor");
    assert!(
        !app.filmstrip_enabled,
        "the live default stays off until Ctrl-t/:filmstrip"
    );
    assert!(
        app.message.is_empty(),
        "a timeline with material has no import hint: {}",
        app.message
    );

    let mut empty = App::new(Project::new(), temp_project_path("live-empty"));
    enable_live_monitor(&mut empty);
    assert!(
        empty.message.contains("empty timeline"),
        "an empty timeline opens with the import hint: {}",
        empty.message
    );
    assert!(empty.preview_enabled);
}

impl Mpv for FakeMpv {
    fn state(&self) -> PlaybackState {
        self.state.borrow().clone()
    }
    fn load(&self, url: &str, start: Option<f64>) {
        self.calls
            .borrow_mut()
            .push(Call::Load(url.to_string(), start));
    }
    fn load_with_audio(&self, url: &str, start: Option<f64>, audio: Option<&std::path::Path>) {
        // No master is the plain load the other routing tests already pin;
        // recording it separately would make every no-audio preview a
        // different call for no added coverage.
        match audio {
            Some(audio) => self.calls.borrow_mut().push(Call::LoadWithAudio(
                url.to_string(),
                start,
                Some(audio.to_path_buf()),
            )),
            None => self.load(url, start),
        }
    }
    fn set_pause(&self, on: bool) {
        self.calls.borrow_mut().push(Call::SetPause(on));
    }
    fn toggle_pause(&self) {
        self.calls.borrow_mut().push(Call::TogglePause);
    }
    fn seek_absolute(&self, target: f64) {
        self.calls.borrow_mut().push(Call::SeekAbs(target));
    }
    fn seek_relative(&self, delta: f64) {
        self.calls.borrow_mut().push(Call::SeekRel(delta));
    }
    fn set_media_title(&self, title: &str) {
        self.calls
            .borrow_mut()
            .push(Call::SetTitle(title.to_string()));
    }
}
