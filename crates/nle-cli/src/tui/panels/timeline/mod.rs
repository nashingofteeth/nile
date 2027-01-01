//! The timeline panel: one row per track plus the marker row, drawn from the
//! same quantizer as the playhead (`marker_col`).

use ratatui::Frame;
use ratatui::buffer::CellWidth;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::filmstrip::{FILMSTRIP_ROWS, FilmstripKey};
use nle_core::expect::CheckResult;
use nle_core::project::Project;
use nle_core::timeline::{Segment as TimelineSegment, Track, TrackKind};
use nle_core::track_label;
use nle_core::{Seconds, secs_f64};

use super::super::motion::{Viewport, display_width, on_boundary, split_at_col, truncate_label};
use super::super::{App, Mode, clip_location, pool_strip_active, secs};
use super::pool::render_pool_strip;

/// Multi-track gutter width: three-char label (`v10`), sync marker, one pad.
pub(crate) const TRACK_GUTTER_W: u16 = 5;

/// A resolved timeline cell: which track row the pointer is on and the
/// viewport-quantized bar column. Shared by render_timeline and the mouse
/// handler so the hit test cannot drift from the drawn rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TimelineHit {
    pub(crate) track: usize,
    pub(crate) column: u16,
    pub(crate) width: u16,
    pub(crate) view: Viewport,
}

fn track_row_heights(app: &App) -> Vec<usize> {
    app.project
        .timeline
        .tracks
        .iter()
        .map(|track| {
            1 + filmstrip_rows(app, track) + usize::from(track_has_audio(&app.project, track))
        })
        .collect()
}

/// Resolve a screen cell inside the timeline panel to its track and bar
/// column, using the same gutter, track window, rows and `Viewport` as
/// [`render_timeline`]. Border, gutter, marker row and the pool strip are
/// not selectable.
pub(crate) fn hit_test(area: Rect, app: &App, column: u16, row: u16) -> Option<TimelineHit> {
    if pool_strip_active(app) {
        return None;
    }
    let inner = Block::bordered().inner(area);
    if inner.width < 6 || inner.height < 2 {
        return None;
    }
    let tracks = &app.project.timeline.tracks;
    let label_w: u16 = if tracks.len() > 1 { TRACK_GUTTER_W } else { 0 };
    let bar_w = inner.width.saturating_sub(label_w);
    if bar_w == 0 {
        return None;
    }
    let bar_x = inner.x + label_w;
    if column < bar_x || column >= bar_x.saturating_add(bar_w) {
        return None;
    }
    let heights = track_row_heights(app);
    let capacity = inner.height.saturating_sub(1) as usize;
    let (start, count) = track_window_rows(&heights, app.active(), capacity.max(1));
    let view = app.timeline_viewport(bar_w);
    let marker_limit = inner.y + inner.height.saturating_sub(1);
    let mut y = inner.y;
    for (ti, track) in tracks.iter().enumerate().skip(start).take(count) {
        if y >= marker_limit {
            break;
        }
        let next_y = track_rows_end(app, track, y, marker_limit);
        if row >= y && row < next_y {
            return Some(TimelineHit {
                track: ti,
                column: column - bar_x,
                width: bar_w,
                view,
            });
        }
        y = next_y;
    }
    None
}

/// The row just after `track`, mirroring `render_timeline`'s filmstrip and
/// waveform row checks against the marker row.
fn track_rows_end(app: &App, track: &Track, top: u16, marker_limit: u16) -> u16 {
    let mut y = top + 1;
    let film_rows = filmstrip_rows(app, track);
    if film_rows > 0 && y + film_rows as u16 <= marker_limit {
        y += film_rows as u16;
    }
    if track_has_audio(&app.project, track) && y < marker_limit {
        y += 1;
    }
    y
}

pub(crate) fn render_timeline(f: &mut Frame, area: Rect, app: &App) {
    // While the pool is open the monitor is off the project, so the timeline
    // row is the selected asset's own strip — playing, paused or ended. The
    // project (and its insert point) returns on close.
    if pool_strip_active(app)
        && let Mode::Pool(st) = &app.mode
    {
        render_pool_strip(f, area, app, st);
        return;
    }
    let markers = app
        .project
        .annotations_for(app.project.active_id())
        .filter(|annotation| matches!(annotation.kind, nle_core::AnnotationKind::Marker { .. }))
        .count();
    let title = if markers == 0 {
        " timeline ".to_string()
    } else {
        format!(" timeline · {markers} marker(s) ")
    };
    let block = Block::bordered().title(title);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width < 6 || inner.height < 2 {
        return;
    }

    let tracks = &app.project.timeline.tracks;
    let n = tracks.len();
    // A label gutter only when there is more than one track to tell apart;
    // it carries the track label plus a sync-off marker (`v2-`).
    let label_w: u16 = if n > 1 { TRACK_GUTTER_W } else { 0 };
    let bar_w = inner.width.saturating_sub(label_w);
    if bar_w == 0 {
        return;
    }

    // In extend mode the row rescales past the timeline end so the
    // projected range stays visible while navigating outward (the viewport
    // uses the same `view_total`, so the padded tail is not clipped).
    let in_extend = matches!(app.mode, Mode::Extend(_));
    let total = app.view_total();

    // Each visible track gets its own row; a video track can add two
    // filmstrip rows and an audio-bearing track adds a waveform row. The
    // marker row always takes one.
    let heights = track_row_heights(app);
    let capacity = inner.height.saturating_sub(1) as usize;
    let (start, count) = track_window_rows(&heights, app.active(), capacity.max(1));
    let view = app.timeline_viewport(bar_w);
    let marker_limit = inner.y + inner.height.saturating_sub(1);
    let mut y = inner.y;
    for (ti, track) in tracks.iter().enumerate().skip(start).take(count) {
        if y >= marker_limit {
            break;
        }
        let active = ti == app.active();
        if label_w > 0 {
            render_track_gutter(
                f,
                Rect {
                    x: inner.x,
                    y,
                    width: label_w,
                    height: 1,
                },
                &track_label(&app.project, ti),
                active,
                track.sync,
            );
        }
        let bar = Rect {
            x: inner.x + label_w,
            y,
            width: bar_w,
            height: 1,
        };
        let parts = track_parts(&app.project, track, total);
        draw_track_row(f, bar, app, &parts, in_extend && active, view, ti);
        y += 1;

        let film_rows = filmstrip_rows(app, track);
        if film_rows > 0 && y + film_rows as u16 <= marker_limit {
            if label_w > 0 {
                let mut lines = vec![Line::from(Span::styled(
                    "  ▦  ",
                    Style::default().fg(Color::DarkGray),
                ))];
                lines.extend((1..film_rows).map(|_| Line::from(Span::raw("     "))));
                f.render_widget(
                    Paragraph::new(lines),
                    Rect {
                        x: inner.x,
                        y,
                        width: label_w,
                        height: film_rows as u16,
                    },
                );
            }
            let bar = Rect {
                x: inner.x + label_w,
                y,
                width: bar_w,
                height: film_rows as u16,
            };
            draw_filmstrip_rows(f, bar, app, track, view, active);
            y += film_rows as u16;
        }

        if track_has_audio(&app.project, track) && y < marker_limit {
            if label_w > 0 {
                let gutter = Rect {
                    x: inner.x,
                    y,
                    width: label_w,
                    height: 1,
                };
                f.render_widget(
                    Paragraph::new(Line::from(Span::styled(
                        "  ~  ",
                        Style::default().fg(Color::DarkGray),
                    ))),
                    gutter,
                );
            }
            let bar = Rect {
                x: inner.x + label_w,
                y,
                width: bar_w,
                height: 1,
            };
            draw_waveform_row(f, bar, app, track, view, active);
            y += 1;
        }
    }

    if y >= inner.y + inner.height {
        return;
    }
    let bar = Rect {
        x: inner.x + label_w,
        y,
        width: bar_w,
        height: 1,
    };
    draw_marker_row(f, bar, app, view, in_extend);
}

/// Draw a track's gutter label plus a yellow `-` when it has opted out of
/// the base track's ripple sync (`v2-`), leaving synced tracks blank there.
fn render_track_gutter(f: &mut Frame, area: Rect, label: &str, active: bool, sync: bool) {
    let style = if active {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let (marker, marker_style) = if sync {
        (" ", style)
    } else {
        ("-", Style::default().fg(Color::Yellow))
    };
    let line = Line::from(vec![
        Span::styled(format!("{label:>3}"), style),
        Span::styled(marker, marker_style),
        Span::raw(" "),
    ]);
    f.render_widget(Paragraph::new(line), area);
}

pub(crate) fn track_has_audio(project: &Project, track: &Track) -> bool {
    !track.muted
        && track.segments.iter().any(|seg| match seg {
            TimelineSegment::Clip(c) => project.asset(c.asset).is_some_and(|a| a.probe.has_audio()),
            TimelineSegment::Transition(t) => [&t.a, &t.b].into_iter().any(|side| {
                side.asset()
                    .and_then(|id| project.asset(id))
                    .is_some_and(|a| a.probe.has_audio())
            }),
            TimelineSegment::Gap(_)
            | TimelineSegment::Text(_)
            | TimelineSegment::Adjustment(_)
            | TimelineSegment::Sequence(_) => false,
        })
}

/// Whether a video track has picture to show in a filmstrip row. Muted video
/// tracks still count; only the audio waveform row respects mute.
pub(crate) fn track_has_video(project: &Project, track: &Track) -> bool {
    track.kind == TrackKind::Video
        && track.segments.iter().any(|seg| match seg {
            TimelineSegment::Clip(c) => project.asset(c.asset).is_some_and(|a| a.probe.has_video()),
            TimelineSegment::Transition(t) => [&t.a, &t.b].into_iter().any(|side| {
                side.asset()
                    .and_then(|id| project.asset(id))
                    .is_some_and(|a| a.probe.has_video())
            }),
            TimelineSegment::Gap(_) | TimelineSegment::Adjustment(_) => false,
            TimelineSegment::Text(_) | TimelineSegment::Sequence(_) => true,
        })
}

pub(crate) fn filmstrip_rows(app: &App, track: &Track) -> usize {
    // Rows wait for the preview: without an extractor they would only show
    // placeholders forever (`--dump`), so the setting is remembered but the
    // layout stays compact until the live monitor can fill them.
    if app.filmstrip_enabled && app.preview_enabled && track_has_video(&app.project, track) {
        FILMSTRIP_ROWS as usize
    } else {
        0
    }
}

/// Draw the two-row truecolor filmstrip under a video track's clip row. The
/// strip is sampled from the clip's source span; gaps and transitions keep
/// the same bands as the label row. A strip that has not loaded yet falls
/// back to a dark cyan placeholder.
fn draw_filmstrip_rows(
    f: &mut Frame,
    bar: Rect,
    app: &App,
    track: &Track,
    view: Viewport,
    active: bool,
) {
    if bar.width == 0 || bar.height == 0 {
        return;
    }
    let rows = usize::from(bar.height.min(FILMSTRIP_ROWS as u16));
    let cell = view.span / f64::from(bar.width);
    let view_end = view.start + view.span;
    let gap_style = Style::default().fg(Color::Black).bg(Color::DarkGray);
    let trans_style = Style::default().fg(Color::Black).bg(Color::Magenta);
    let text_style = Style::default().fg(Color::Black).bg(Color::Green);
    let adj_style = Style::default().fg(Color::Black).bg(Color::Yellow);
    let nested_style = Style::default().fg(Color::Black).bg(Color::Blue);
    let placeholder = Style::default().bg(Color::Rgb(0, 64, 64));
    let mut lines: Vec<Vec<FilmCell>> = (0..rows)
        .map(|_| vec![Some((" ".into(), gap_style)); bar.width as usize])
        .collect();

    let mut cum = 0.0;
    for (i, seg) in track.segments.iter().enumerate() {
        let start = cum;
        cum += secs(&seg.duration());
        if start >= view_end - 1e-9 {
            continue;
        }
        let x0 = view.col(start, bar.width);
        let x1 = if cum >= view_end - 1e-9 {
            bar.width
        } else {
            view.col(cum, bar.width)
        };
        // A visible hard divider overwrites the segment's first cell; leave
        // it free so a wide band glyph cannot start there and lose its
        // continuation. A segment already under way at the left edge has no
        // divider, so its band keeps column zero.
        let reserve = has_hard_left_divider(track, i, start, view, view_end);
        let band = if reserve {
            x0.saturating_add(1).min(x1)..x1
        } else {
            x0..x1
        };
        match seg {
            TimelineSegment::Gap(_) => {
                for x in x0..x1 {
                    for line in &mut lines {
                        line[x as usize] = Some((" ".into(), gap_style));
                    }
                }
            }
            TimelineSegment::Transition(_) => {
                for x in x0..x1 {
                    for line in &mut lines {
                        line[x as usize] = Some((" ".into(), trans_style));
                    }
                }
            }
            TimelineSegment::Text(t) => {
                draw_text_band(&mut lines, band, &t.text, text_style);
            }
            TimelineSegment::Adjustment(a) => {
                draw_text_band(&mut lines, band, &format!("adj #{}", a.id), adj_style);
            }
            TimelineSegment::Sequence(n) => {
                draw_text_band(&mut lines, band, &format!("nested #{}", n.id), nested_style);
            }
            TimelineSegment::Clip(c) => {
                let key = FilmstripKey::new(c.asset, &c.asset_in, &c.asset_out);
                let src_in = secs(&c.asset_in);
                let span = secs(&c.asset_out) - src_in;
                for x in x0..x1 {
                    let Some(strip) = app.filmstrips.get(&key) else {
                        for line in &mut lines {
                            line[x as usize] = Some((" ".into(), placeholder));
                        }
                        continue;
                    };
                    if span <= 0.0 {
                        for line in &mut lines {
                            line[x as usize] = Some((" ".into(), placeholder));
                        }
                        continue;
                    }
                    let t = view.start + (f64::from(x) + 0.5) * cell;
                    let offset = (t - start).max(0.0);
                    let source =
                        c.source_at(Seconds::new((offset * 1_000_000.0) as i64, 1_000_000));
                    let pos = ((secs_f64(&source) - src_in) / span).clamp(0.0, 0.999_999);
                    let col = (pos * strip.cols as f64).floor() as u32;
                    for (r, line) in lines.iter_mut().enumerate() {
                        let top = strip.pixel(col, (r * 2) as u32);
                        let bottom = strip.pixel(col, (r * 2 + 1) as u32);
                        let (fg, bg) = if active {
                            (rgb_color(top), rgb_color(bottom))
                        } else {
                            (dim_color(top), dim_color(bottom))
                        };
                        line[x as usize] = Some(("▀".into(), Style::default().fg(fg).bg(bg)));
                    }
                }
            }
        }
    }

    draw_filmstrip_dividers(&mut lines, track, view, bar);

    let lines: Vec<Line> = lines
        .into_iter()
        .map(|cells| {
            Line::from(
                cells
                    .into_iter()
                    .flatten()
                    .map(|(symbol, style)| Span::styled(symbol, style))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    f.render_widget(Paragraph::new(lines), bar);
}

/// Mirror the label row's hard cut dividers on the filmstrip rows; a
/// transition boundary stays soft because the blend band carries its colour.
/// One filmstrip cell. `None` is the continuation cell of the preceding
/// wide glyph; building spans skips it so the glyph keeps its cells without
/// shifting later dividers.
type FilmCell = Option<(String, Style)>;

/// Whether the segment at `i` starts inside the viewport with a hard left
/// boundary — the one place the filmstrip draws a divider (and the band must
/// keep that first cell free for it).
fn has_hard_left_divider(
    track: &Track,
    i: usize,
    start: f64,
    view: Viewport,
    view_end: f64,
) -> bool {
    if i == 0 || start < view.start - 1e-9 || start >= view_end - 1e-9 {
        return false;
    }
    let soft = matches!(track.segments[i], TimelineSegment::Transition(_))
        || track
            .segments
            .get(i - 1)
            .is_some_and(|s| matches!(s, TimelineSegment::Transition(_)));
    !soft
}

fn draw_filmstrip_dividers(lines: &mut [Vec<FilmCell>], track: &Track, view: Viewport, bar: Rect) {
    let view_end = view.start + view.span;
    let mut cum = 0.0;
    for (i, seg) in track.segments.iter().enumerate() {
        let start = cum;
        cum += secs(&seg.duration());
        if has_hard_left_divider(track, i, start, view, view_end) {
            let x = view.col(start, bar.width) as usize;
            for line in lines.iter_mut() {
                line[x] = Some((
                    "▏".into(),
                    Style::default().fg(Color::DarkGray).bg(Color::Black),
                ));
            }
        }
    }
}

/// A text segment draws its first line as a label band on the filmstrip row;
/// the monitor shows the rendered title. Graphemes are placed by display
/// width, with continuation cells skipped so wide glyphs never shift the
/// row's cut dividers.
fn draw_text_band(
    lines: &mut [Vec<FilmCell>],
    columns: std::ops::Range<u16>,
    text: &str,
    style: Style,
) {
    let start = columns.start as usize;
    let end = columns.end as usize;
    for x in start..end {
        for line in lines.iter_mut() {
            line[x] = Some((" ".into(), style));
        }
    }
    let Some(line) = lines.first_mut() else {
        return;
    };
    let mut col = start;
    for g in Span::raw(text.lines().next().unwrap_or("")).styled_graphemes(Style::default()) {
        let gw = g.symbol.cell_width() as usize;
        if gw == 0 {
            continue;
        }
        if col + gw > end {
            break;
        }
        line[col] = Some((g.symbol.to_string(), style));
        for offset in 1..gw {
            line[col + offset] = None;
        }
        col += gw;
    }
}

fn rgb_color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}

fn dim_color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r / 2, g / 2, b / 2)
}

/// Which tracks to show: all of them when their rows fit, else the largest
/// window centred on the active track. `heights` holds each track's row count
/// (a track plus its waveform row, when it has audio), so waveform rows are
/// never counted as free space.
pub(crate) fn track_window_rows(
    heights: &[usize],
    active: usize,
    capacity: usize,
) -> (usize, usize) {
    let n = heights.len();
    if n == 0 {
        return (0, 0);
    }
    let active = active.min(n - 1);
    if heights.iter().sum::<usize>() <= capacity {
        return (0, n);
    }
    // Largest window that fits; prefer the centred one, then any other
    // valid start (uneven row counts can make the centre too wide).
    for count in (1..=n).rev() {
        let lo = active.saturating_sub(count - 1).min(n - count);
        let hi = active.min(n - count);
        let preferred = active
            .saturating_sub(count / 2)
            .min(n - count)
            .clamp(lo, hi);
        let starts =
            std::iter::once(preferred).chain((lo..=hi).filter(|start| *start != preferred));
        for start in starts {
            let end = start + count;
            if heights[start..end].iter().sum::<usize>() <= capacity {
                return (start, count);
            }
        }
    }
    (active, 1)
}

/// One track's segments as (duration, label, style) parts, plus a trailing
/// gap for any span short of the timeline end — a track shorter than the
/// timeline reads as gap rather than blank.
/// One row's parts: `(duration, label, style, permeable_left)`. The flag is
/// true when the boundary on this part's left is a blend — a transition is
/// part of both neighbours, so that divider is drawn permeable rather than
/// hard.
pub(crate) fn track_parts(
    project: &Project,
    track: &Track,
    total: f64,
) -> Vec<(f64, String, Style, bool)> {
    let gap_style = Style::default().bg(Color::DarkGray).fg(Color::Black);
    let is_trans = |s: &TimelineSegment| matches!(s, TimelineSegment::Transition(_));
    let mut parts: Vec<(f64, String, Style, bool)> = track
        .segments
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let soft = is_trans(s) || i > 0 && track.segments.get(i - 1).is_some_and(is_trans);
            match s {
                TimelineSegment::Clip(c) => {
                    let name = project
                        .asset(c.asset)
                        .and_then(|a| a.path.file_name().map(|n| n.to_string_lossy().into_owned()))
                        .unwrap_or_else(|| format!("#{}", c.id));
                    // `*` marks a clip with effects — a suffix would be cut
                    // off on a narrow cell, a prefix survives.
                    let name = if c.effects.is_empty() {
                        name
                    } else {
                        format!("*{name}")
                    };
                    (
                        secs(&c.duration()),
                        name,
                        Style::default().bg(Color::Cyan).fg(Color::Black),
                        soft,
                    )
                }
                // A transition gets its own band; the real dissolve is a
                // proxy-render thing (M5), so it's labelled, not blended.
                TimelineSegment::Transition(t) => (
                    secs(&t.dur),
                    "trans".to_string(),
                    Style::default().bg(Color::Magenta).fg(Color::Black),
                    soft,
                ),
                TimelineSegment::Text(t) => (
                    secs(&t.duration),
                    format!("\"{}\"", t.text.lines().next().unwrap_or("")),
                    Style::default().bg(Color::Green).fg(Color::Black),
                    soft,
                ),
                TimelineSegment::Adjustment(a) => (
                    secs(&a.duration),
                    format!(
                        "{}adj #{}",
                        if a.effects.is_empty() { "" } else { "*" },
                        a.id
                    ),
                    Style::default().bg(Color::Yellow).fg(Color::Black),
                    soft,
                ),
                TimelineSegment::Sequence(n) => (
                    secs(&n.duration()),
                    format!("nested #{}", n.id),
                    Style::default().bg(Color::Blue).fg(Color::Black),
                    soft,
                ),
                TimelineSegment::Gap(g) => (secs(&g.duration), "gap".to_string(), gap_style, soft),
            }
        })
        .collect();
    let tail = total - secs(&track.end());
    if tail > 1e-9 {
        let soft = track.segments.last().is_some_and(is_trans);
        parts.push((tail, "gap".to_string(), gap_style, soft));
    }
    parts
}

/// Draw one track's segment row. `notch` overlays the extend-mode playhead
/// marker (only the armed track gets it). Boundaries come from the SAME
/// quantizer as the marker row (`view`), so drawn clip edges and the
/// playhead/cut indicator can never disagree.
pub(crate) fn draw_track_row(
    f: &mut Frame,
    bar: Rect,
    app: &App,
    parts: &[(f64, String, Style, bool)],
    notch: bool,
    view: Viewport,
    ti: usize,
) {
    let view_end = view.start + view.span;
    let selected = match &app.mode {
        Mode::Visual(st) if st.track == ti => {
            Some((st.anchor.min(st.cursor), st.anchor.max(st.cursor)))
        }
        _ => None,
    };
    let mut cum: f64 = 0.0;
    let mut cells: Vec<(u16, String, Style)> = Vec::new();
    for (i, (dur, label, style, soft)) in parts.iter().enumerate() {
        let seg_start = cum;
        cum += dur;
        if seg_start >= view_end - 1e-9 {
            continue; // starts at or past the right edge
        }
        let start_x = if i == 0 {
            0
        } else {
            view.col(seg_start, bar.width)
        };
        let end_x = if cum >= view_end - 1e-9 {
            bar.width
        } else {
            view.col(cum, bar.width)
        };
        let width = end_x.saturating_sub(start_x);
        if width == 0 {
            continue; // rounds away — no cell, no divider
        }
        let text = if i == 0 || start_x == 0 {
            truncate_label(label, width)
        } else {
            // A blend is part of both neighbours: its boundary is a bare
            // colour change, not a bar. (A dotted box glyph would read as
            // permeable but sits mid-cell, so it never lines up with the
            // left-aligned `▏` dividers or the playhead marker.)
            let bar = if *soft { ' ' } else { '▏' };
            format!("{bar}{}", truncate_label(label, width.saturating_sub(1)))
        };
        let style = if selected.is_some_and(|(a, b)| i >= a && i <= b) {
            Style::default().fg(Color::Black).bg(Color::Yellow)
        } else {
            *style
        };
        cells.push((start_x, text, style));
    }

    let mut spans: Vec<Span> = Vec::new();
    // The marker row hides an off-screen playhead; the notch must agree or it
    // paints at the clamped edge column while the marker row shows nothing.
    let playhead_on_screen =
        app.playhead >= view.start - 1e-9 && app.playhead <= view.start + view.span + 1e-9;
    if notch && playhead_on_screen {
        // Split the containing part's text around the playhead marker.
        let ph = view.col(app.playhead, bar.width);
        let edge = match &app.mode {
            Mode::Extend(st) => st.edge_pos,
            _ => app.playhead,
        };
        let at_edge = (app.playhead - edge).abs() < 1e-9;
        let notch_style = Style::default().fg(if at_edge { Color::White } else { Color::Yellow });
        for (x0, text, style) in &cells {
            let off = (ph as usize).saturating_sub(*x0 as usize);
            if ph >= *x0 && off < display_width(text) {
                let (before, after) = split_at_col(text, off);
                if !before.is_empty() {
                    spans.push(Span::styled(before, *style));
                }
                spans.push(Span::styled("▏".to_string(), notch_style));
                if !after.is_empty() {
                    spans.push(Span::styled(after, *style));
                }
            } else {
                spans.push(Span::styled(text.clone(), *style));
            }
        }
    } else {
        for (_, text, style) in &cells {
            spans.push(Span::styled(text.clone(), *style));
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), bar);
}

mod markers;
mod waveform;

pub(crate) use markers::*;
use waveform::*;
