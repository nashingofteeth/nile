//! Panel layout and dispatch: the whole frame, the hint lines, the message
//! line, and the height budget that decides how many track rows fit.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use self::crop_keys::render_effect_keys;
use self::fx::{form_hint, render_fx, render_transition_form};
use self::history::render_history;
use self::info::render_info;
use self::intent::render_intents;
use self::jobs::render_jobs;
use self::markers::render_markers;
use self::pool::render_pool;
use self::sequences::render_sequences;
use self::settings::render_settings;
use self::status::render_status;
use self::timeline::{filmstrip_rows, render_timeline, track_has_audio};
use self::transcript::render_transcript;
use super::state::IntentComposerKind;
use super::{
    App, Mode, fx_state, is_effect_keys, is_fx, is_history, is_intents, is_jobs, is_markers,
    is_pool, is_sequences, is_settings, is_transcript, pool_strip_active,
};

pub(super) mod crop_keys;
pub(super) mod fx;
pub(super) mod history;
pub(super) mod info;
pub(super) mod intent;
pub(super) mod jobs;
pub(super) mod markers;
pub(super) mod pool;
pub(super) mod sequences;
pub(super) mod settings;
pub(super) mod status;
pub(super) mod timeline;
pub(super) mod transcript;

/// Inner rows the keys panel reserves for the hint sheet (two borders make
/// the panel eight rows tall). A sheet that wraps past this is dropped whole
/// rather than clipped — keys go before the tracks or the message.
const KEYS_INNER_ROWS: u16 = 6;

/// The five vertical bands of the dashboard. `render` draws into them, and
/// mouse hit-testing reads the same timeline rect so click columns and drawn
/// rows cannot drift.
pub(crate) struct FrameAreas {
    pub(crate) status: Rect,
    pub(crate) timeline: Rect,
    pub(crate) info: Rect,
    pub(crate) keys: Rect,
    pub(crate) msg: Rect,
    pub(crate) hints: Vec<&'static str>,
}

pub(crate) fn frame_areas(area: Rect, app: &App) -> FrameAreas {
    // Size the timeline to show every track, then give what's left to the
    // info panel and the bottom panels. The bottom panels are dropped before
    // the timeline is allowed to hide a track. While the pool is open the
    // panel is that asset's one-clip strip, so one row + marker is enough and
    // the freed rows go to the pool list below.
    let track_count = if pool_strip_active(app) {
        1
    } else {
        app.project.timeline.tracks.len()
    };
    let wave_rows = if pool_strip_active(app) {
        0
    } else {
        app.project
            .timeline
            .tracks
            .iter()
            .filter(|t| track_has_audio(&app.project, t))
            .count()
    };
    let film_rows = if pool_strip_active(app) {
        0
    } else {
        app.project
            .timeline
            .tracks
            .iter()
            .map(|t| filmstrip_rows(app, t))
            .sum()
    };
    let hints = hints_for(app);
    // The open fx form renders its fields and the only copy of its hints
    // inside the info area, which has no scroll. Form wins: keep fields +
    // hints while a three-row timeline still fits, otherwise keep the fields
    // and let the form hints drop (never clip a field for its hints).
    let info_min = if is_fx(app) && fx_state(app).is_some_and(|st| st.form.is_some()) {
        let fields = fx_state(app)
            .and_then(|st| st.form.as_ref())
            .map_or(0, |form| form.fields.len());
        let fields = u16::try_from(fields).unwrap_or(u16::MAX);
        let fields_min = fields.saturating_add(2);
        let full_min = fields_min
            .saturating_add(1)
            .saturating_add(wrapped_hint_rows(&hints, area.width));
        let height = area.height;
        if height > full_min.saturating_add(3) {
            full_min
        } else if height > fields_min {
            fields_min
        } else {
            full_min.min(height.saturating_sub(1))
        }
    } else if matches!(app.mode, Mode::Transition(_)) {
        6
    } else {
        3
    };
    let (timeline_h, keys_h, msg_h) = panel_heights_with_info(
        track_count,
        film_rows,
        wave_rows,
        area.width,
        area.height,
        &hints,
        info_min,
    );
    // The add form carries its own key hints (rendered from `hints_for`) and
    // needs the rows for its fields; drop the bottom cheat-sheet while open.
    let keys_h = if is_fx(app) && fx_state(app).is_some_and(|st| st.form.is_some()) {
        0
    } else {
        keys_h
    };
    let [status, timeline, info, keys, msg] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(timeline_h),
        Constraint::Min(0),
        Constraint::Length(keys_h),
        Constraint::Length(msg_h),
    ])
    .areas(area);
    FrameAreas {
        status,
        timeline,
        info,
        keys,
        msg,
        hints,
    }
}

pub(crate) fn render(f: &mut Frame, app: &App) {
    let areas = frame_areas(f.area(), app);

    render_status(f, areas.status, app);
    render_timeline(f, areas.timeline, app);
    if is_pool(app) {
        render_pool(f, areas.info, app);
    } else if is_fx(app) {
        render_fx(f, areas.info, app);
    } else if matches!(app.mode, Mode::Transition(_)) {
        render_transition_form(f, areas.info, app);
    } else if is_jobs(app) {
        render_jobs(f, areas.info, app);
    } else if is_history(app) {
        render_history(f, areas.info, app);
    } else if is_intents(app) {
        render_intents(f, areas.info, app);
    } else if is_sequences(app) {
        render_sequences(f, areas.info, app);
    } else if is_settings(app) {
        render_settings(f, areas.info, app);
    } else if is_effect_keys(app) {
        render_effect_keys(f, areas.info, app);
    } else if is_markers(app) {
        render_markers(f, areas.info, app);
    } else if is_transcript(app) {
        render_transcript(f, areas.info, app);
    } else {
        render_info(f, areas.info, app);
    }
    if areas.keys.height > 0 {
        render_hints(f, areas.keys, &areas.hints);
    }
    if areas.msg.height > 0 {
        render_message(f, areas.msg, app);
    }
}

/// Rows for the timeline panel and the two bottom panels: the timeline gets
/// one row per track, optional filmstrip/waveform rows, the marker row and two
/// borders; the keys/message panels are dropped before a track has to be
/// hidden. The keys panel needs the terminal width too: `render_hints` wraps
/// at the real inner width, so a sheet that would wrap past its reserved rows
/// is dropped whole. Returns `(timeline_h, keys_h, msg_h)`. Pure so sizing is
/// testable.
#[cfg(test)]
pub(crate) fn panel_heights(
    track_count: usize,
    film_rows: usize,
    wave_rows: usize,
    width: u16,
    height: u16,
    hints: &[&str],
) -> (u16, u16, u16) {
    panel_heights_with_info(track_count, film_rows, wave_rows, width, height, hints, 3)
}

/// `panel_heights` with an info-area floor: a panel that renders fields (the
/// open fx form) reserves its rows here, or the timeline would take them.
pub(crate) fn panel_heights_with_info(
    track_count: usize,
    film_rows: usize,
    wave_rows: usize,
    width: u16,
    height: u16,
    hints: &[&str],
    info_min: u16,
) -> (u16, u16, u16) {
    let track_rows = track_count.max(1) as u16;
    // Two borders + one row per track + filmstrip/waveform rows + marker.
    let want_tl = track_rows
        .saturating_add(film_rows as u16)
        .saturating_add(wave_rows as u16)
        .saturating_add(3);
    // The status row is always present; keep the info panel's floor.
    let min_info = info_min.max(3);
    // The info floor wins over the timeline's usual four-row minimum: an
    // open form has no scroll, so shrink the timeline rather than clip it.
    // Without a form floor, keep the timeline's old three-row minimum when
    // height allows, but never overflow a shorter terminal.
    let max_tl = height.saturating_sub(1 + min_info);
    let timeline_h = if info_min > 3 {
        want_tl.min(max_tl)
    } else {
        want_tl.min(max_tl).max(3.min(max_tl))
    };
    // Bottom panels only when they fit without squeezing the tracks.
    let leftover = height.saturating_sub(1 + timeline_h + min_info);
    let msg_h = if leftover >= 3 { 3 } else { 0 };
    let hint_rows = wrapped_hint_rows(hints, width);
    let keys_h = if hint_rows > 0 && hint_rows <= KEYS_INNER_ROWS && leftover >= 3 + 8 {
        8
    } else {
        0
    };
    (timeline_h, keys_h, msg_h)
}

/// Rows the hint sheet needs once wrapped at a terminal `width` (the panel
/// border costs two columns).
pub(crate) fn wrapped_hint_rows(hints: &[&str], width: u16) -> u16 {
    let inner = width.saturating_sub(2).max(1) as usize;
    hints
        .iter()
        .map(|line| wrapped_rows(line, inner))
        .sum::<usize>()
        .min(u16::MAX as usize) as u16
}

/// Greedy word-wrap row count, mirroring `Paragraph::wrap(trim: false)`: a
/// word starts a new row when it does not fit after the current one, and an
/// over-long word is split across rows.
fn wrapped_rows(line: &str, width: usize) -> usize {
    let width = width.max(1);
    let mut rows = 1usize;
    let mut col = 0usize;
    let mut empty = true;
    for word in line.split(' ') {
        let mut remaining = word.chars().count();
        if empty {
            // First word of the row: start at column zero.
        } else if col < width && col + 1 + remaining <= width {
            col += 1 + remaining;
            continue;
        } else {
            rows += 1;
            col = 0;
        }
        while remaining > 0 {
            let take = remaining.min(width - col);
            col += take;
            remaining -= take;
            if remaining > 0 {
                rows += 1;
                col = 0;
            }
        }
        empty = false;
    }
    rows
}

/// The keys cheat-sheet (mode-specific; see `hints_for`).
pub(crate) fn render_hints(f: &mut Frame, area: Rect, hints: &[&str]) {
    let block = Block::bordered().title(" keys ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let lines: Vec<Line> = hints
        .iter()
        .map(|h| Line::from(Span::styled(*h, Style::default().fg(Color::DarkGray))))
        .collect();
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// The latest message/feedback line, in its own panel.
pub(crate) fn render_message(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::bordered().title(" message ");
    let inner = block.inner(area);
    f.render_widget(block, area);
    let (msg, style) = if !app.message.is_empty() {
        (app.message.clone(), Style::default().fg(Color::Yellow))
    } else {
        ("—".to_string(), Style::default().fg(Color::DarkGray))
    };
    // One inner row: mark a truncation instead of silently stopping
    // mid-sentence, so a narrow notice still reads as cut.
    let msg = elide_to_width(&msg, inner.width as usize);
    f.render_widget(
        Paragraph::new(Line::from(Span::styled(msg, style))).wrap(Wrap { trim: false }),
        inner,
    );
}

/// Fit one line to `width` characters, ending with `…` when it was longer.
fn elide_to_width(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let keep = width.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

/// Intent-panel hints: composer mode first, else the review-queue keys.
fn intent_hints(app: &App) -> Vec<&'static str> {
    if let Mode::Intents(state) = &app.mode
        && let Some(composer) = &state.composer
    {
        let first = match composer.kind {
            IntentComposerKind::Note => "intents — review note: type · enter save · esc cancel",
            IntentComposerKind::Reject => "intents — reject reason: type · enter save · esc cancel",
        };
        return vec![first, "backend store only; the project is untouched"];
    }
    vec![
        "intents — review proposals; enter applies one undo step",
        "j/k or ↑↓ select · tab/shift-tab base alternates · enter accept/apply",
        "a approve · s skip · x reject · n note · r reload · q close",
    ]
}

/// The mode-specific key cheat-sheet (single source of truth for hints).
pub(crate) fn hints_for(app: &App) -> Vec<&'static str> {
    if let Mode::Command(_) = app.mode {
        return vec![
            "type a command · enter run · esc cancel · tab completes paths",
            "edits   :split :split-all :trim-in|out :delete :yank :paste :gap",
            "edits   :extend :speed :text :adjustment · :undo :redo · :track add|rm",
            "more    :sequence|:seq use|preset · :media ls · :media rm N",
            "media   :import PATH|DIR · :add FILE · :show :seek :purge :detect",
            "more    :edl-import|otio-import :export :jobs :history :intent",
        ];
    }
    if is_markers(app) {
        if matches!(&app.mode, Mode::Markers(state) if state.composer.is_some()) {
            return vec!["marker title — type · enter save · esc cancel"];
        }
        return vec![
            "markers — ↑/↓ select · enter jump · e edit · a add",
            "x delete · c resolve · ]/[ next/prev · m/q close",
            "space play · h/l ±1s · j/k cuts · w/b clips · n/N gaps",
        ];
    }
    if is_transcript(app) {
        return vec![
            "transcript — j/k or ↑↓ word · g/G ends · v anchor/extend selection",
            "enter seek to mapped start · d cut selected · K keep only selected · q/esc close",
        ];
    }
    if matches!(app.mode, Mode::Visual(_)) {
        return vec![
            "visual — whole segments; motions or mouse drag build the selection",
            "h/l ±1s · H/L ±5s · f/F frame · j/k cuts · w/b clips · gg/G/0/$ ends",
            "d extract · D lift · y yank · p paste · V one segment · v/esc cancel",
            "+=/- zoom · z min/max · Ctrl-b/f pan",
        ];
    }
    if matches!(app.mode, Mode::Extend(_)) {
        return vec![
            "extend mode — move the armed edge, then commit",
            "h/l ±1s · H/L ±5s · f/F frame · j/k cuts · w/b clips · n/N gaps · gg/G/0/$",
            "e commit · E ripple on/off · [ ] side · < > (, .) end · Esc cancel",
            "space play · +=/- zoom · z min/max · Ctrl-b/f pan",
        ];
    }
    if is_pool(app) {
        return vec![
            "media pool — the monitor previews the selected file",
            "j/k assets · { } ends · J/K keyframe · gg/0 start · G/$ end",
            "h/l ±1s · H/L ±5s · f/F frame · space play",
            "i/o source in/out · I/O jump · x clear · enter inserts the range",
            "a import · : cmd · d rm · u undo · t/T track · Ctrl-t strips · M/esc close",
        ];
    }
    if matches!(app.mode, Mode::Transition(_)) {
        return vec![
            "transition — type, dip color, frames or rate %, then enter",
            "tab/↑↓ row · ←/→ or t type · digits/hex edit · ctrl-u clears · esc cancels",
        ];
    }
    if is_fx(app) {
        if let Some(form) = fx_state(app).and_then(|st| st.form.as_ref()) {
            let mut hints = form_hint(form.kind).to_vec();
            if form.keyframe.is_some() {
                hints.push("letters jump · tab/↑↓ field · enter applies");
                hints.push("←/→ nudge · shift/ctrl coarse · ctrl-u clears · esc closes");
            } else {
                hints.push("letters jump · tab/↑↓ field · space toggles lock · enter applies");
                hints.push("←/→ nudge · shift/ctrl coarse · ctrl-u clears · esc closes");
            }
            return hints;
        }
        return vec![
            "effects — rows apply in order at export; the monitor re-renders",
            "j/k select · 1-9 edit · d drop · D clear all · u undo · Ctrl-r redo",
            "c/s/e/o add/edit crop/scale/eq/offset · K keyframes · x transition · q close",
        ];
    }
    if is_jobs(app) {
        return vec![
            "jobs — durable renders owned by nile serve",
            "j/k or ↑↓ select · x cancel · o/enter report path · r reload · q close",
            "submit: nile job submit -o FILE [--preset …] [--sequence N]",
        ];
    }
    if is_history(app) {
        return vec![
            "history — this sequence's undo/redo log (read-only)",
            "j/k or ↑↓ select · g/G ends · r refresh · q close",
        ];
    }
    if is_intents(app) {
        return intent_hints(app);
    }
    if is_sequences(app) {
        return vec![
            "j/k move · enter switch · / search · <N>enter switch #N",
            "a add · D derive · R regenerate · r refresh · s/q close",
        ];
    }
    if is_settings(app) {
        return vec![
            "settings — the active sequence (fps/canvas are read-only)",
            "j/k move · enter/space cycle or edit fades · S/q close",
        ];
    }
    if is_effect_keys(app) {
        return vec![
            "effect keys — Normal motions work · ↑/↓ select · ←/→ ±1 frame",
            "shift+←/→ ±1s · m to playhead · enter edit · a add · e ease",
            "x delete · esc/q back",
        ];
    }
    vec![
        "transport  space · h/l ±1s · H/L ±5s · f/F frame · +=/- zoom · z min/max",
        "motion     j/k cuts · w/b clips · n/N gaps · ]/[ markers · Ctrl-b/f pan",
        "edit       i/o trim · c split · C all · s seq · _ gap · dd/D del · yy/p/P",
        "           r speed · X transition · e/E extend · {} side · M pool · v visual",
        "effects    x panel · c/s/e/o form · d/D drop · u undo · Ctrl-r redo · q quit",
        "tracks     t/T cycle · <N>t jump · a sync · Ctrl-t strips · R reload · : cmd",
    ]
}
