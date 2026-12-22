use super::*;

/// Draw the playhead marker row: red ▏ normally, WHITE exactly on a cut
/// frame, ▕ at EOF. In extend mode it also carries the workable span
/// (yellow) and the material extent (dim), with a yellow playhead.
///
/// Chapter markers and `:annotation check` verdicts share the row: a ◆ sits
/// where a marker starts, and a ✓/✗/? where a checked expectation's span
/// starts. Both come from the same quantizer (`Viewport::col`) and visibility
/// rule as the playhead, which is painted after and keeps the cell when both
/// land on it. A real verdict outranks a marker; a pass does not hide one.
pub(crate) fn draw_marker_row(
    f: &mut Frame,
    bar: Rect,
    app: &App,
    view: Viewport,
    in_extend: bool,
) {
    if bar.width == 0 {
        return;
    }
    let ph = view.col(app.playhead, bar.width);
    let visible =
        app.playhead >= view.start - 1e-9 && app.playhead <= view.start + view.span + 1e-9;
    let at_end = app.eof;
    let mut marker_cells: Vec<(char, Style)> = vec![(' ', Style::default()); bar.width as usize];
    let active = app.project.active_id();
    // Markers and verdicts share columns. A marker (a chapter start) outranks
    // a passing check so a pass does not hide it, but a real verdict —
    // unverifiable or failing — still wins. The playhead is painted last.
    // One pass over the annotations: both joins are by id on this sequence,
    // and two scans per frame bought nothing.
    struct Mark {
        rank: u8,
        glyph: (char, Style),
    }
    let mut marks: Vec<Option<Mark>> = (0..bar.width).map(|_| None).collect();
    let mut offer = |col: u16, rank: u8, glyph: (char, Style)| {
        let col = col as usize;
        if marks[col].as_ref().is_none_or(|seen| rank > seen.rank) {
            marks[col] = Some(Mark { rank, glyph });
        }
    };
    // The join is by id against the *active* sequence's annotations and its
    // own verdict map: a result from another sequence, or one whose
    // annotation has since vanished, has no annotation here and so no cell. A
    // start off the viewport hides like the playhead instead of piling up on
    // the edge, and two marks on one column keep the higher rank — a pass
    // must never hide a fail.
    let known = app.checks.get(&active);
    for annotation in app.project.annotations_for(active) {
        if let Some(mark) = known.and_then(|marks| marks.get(&annotation.id))
            && mark.start >= view.start - 1e-9
            && mark.start <= view.start + view.span + 1e-9
        {
            offer(
                view.col(mark.start, bar.width),
                rank(mark.result),
                check_glyph(mark.result),
            );
        }
        if matches!(annotation.kind, nle_core::AnnotationKind::Marker { .. })
            && let Some((start, _)) = app.project.annotation_span(annotation)
        {
            let start = secs(&start);
            if (view.start - 1e-9..=view.start + view.span + 1e-9).contains(&start) {
                offer(view.col(start, bar.width), MARKER_RANK, marker_glyph());
            }
        }
    }
    // The crop-key editor marks its keyframes on the same row: the chapter
    // diamond in magenta, at each key's sequence time (clip-relative key time
    // plus the clip's timeline start). It outranks a marker/pass but never a
    // real check verdict.
    for (col, rank, glyph) in effect_key_marks(app, view, bar.width) {
        offer(col, rank, glyph);
    }
    for (col, mark) in marks.into_iter().enumerate() {
        if let Some(mark) = mark {
            marker_cells[col] = mark.glyph;
        }
    }
    if let Mode::Extend(st) = &app.mode {
        let white_here = (app.playhead - st.edge_pos).abs() < 1e-9;
        let color = if white_here {
            Color::White
        } else {
            Color::Yellow
        };
        if let Some((m0, m1)) = st.mat {
            paint_run(
                &mut marker_cells,
                view,
                bar.width,
                m0,
                m1,
                '·',
                Style::default().fg(Color::DarkGray),
            );
        }
        let hi_edge = st.hi.unwrap_or(f64::INFINITY);
        paint_run(
            &mut marker_cells,
            view,
            bar.width,
            st.lo,
            hi_edge,
            '─',
            Style::default().fg(Color::Yellow),
        );
        if visible {
            marker_cells[ph as usize] =
                (if at_end { '▕' } else { '▏' }, Style::default().fg(color));
        }
    } else {
        let _ = in_extend;
        let color = if on_boundary(&app.project, app.playhead, app.active()) {
            Color::White
        } else {
            Color::Red
        };
        if visible {
            marker_cells[ph as usize] =
                (if at_end { '▕' } else { '▏' }, Style::default().fg(color));
        }
    }
    let mut marker: Vec<Span> = Vec::new();
    let mut run = String::new();
    let mut run_style: Option<Style> = None;
    for (ch, style) in marker_cells {
        if run_style.as_ref() != Some(&style) {
            if let Some(s) = run_style {
                marker.push(Span::styled(std::mem::take(&mut run), s));
            }
            run_style = Some(style);
        }
        run.push(ch);
    }
    if let Some(s) = run_style {
        marker.push(Span::styled(run, s));
    }
    f.render_widget(Paragraph::new(Line::from(marker)), bar);
}

/// The marker-row glyph for a chapter marker: distinct from the check
/// vocabulary (✓/✗/?) so a marker never reads as a verdict.
fn marker_glyph() -> (char, Style) {
    ('◆', Style::default().fg(Color::Cyan))
}

/// A marker outranks a passing check on a shared column, but not a real
/// verdict.
const MARKER_RANK: u8 = 1;

/// An effect keyframe (only while its editor is open) outranks a marker/pass,
/// but not a real check verdict.
const KEYFRAME_RANK: u8 = 2;

/// The effect-key editor's keyframes: one `(col, rank, glyph)` per visible
/// key of the selected effect, at each key's sequence time (clip-relative key
/// time plus the clip's timeline start) through the same quantizer as the
/// playhead.
fn effect_key_marks(app: &App, view: Viewport, width: u16) -> Vec<(u16, u8, (char, Style))> {
    let Mode::EffectKeys(state) = &app.mode else {
        return Vec::new();
    };
    let Some(target) = super::super::super::helpers::fx_target_by_id(&app.project, state.clip)
    else {
        return Vec::new();
    };
    let Some((_, _, start)) = clip_location(&app.project, state.clip) else {
        return Vec::new();
    };
    let Some(effect) = target.effects.get(state.effect) else {
        return Vec::new();
    };
    let origin = effect.origin();
    let rows = crate::tui::keys::crop_keys::effect_key_rows(effect);
    let span = view.start - 1e-9..=view.start + view.span + 1e-9;
    rows.iter()
        .map(|key| secs(&(start + (key.at - origin))))
        .filter(|at| span.contains(at))
        .map(|at| (view.col(at, width), KEYFRAME_RANK, keyframe_glyph()))
        .collect()
}

/// The effect-key editor's timeline glyph: the chapter diamond in magenta, so
/// the same shape reads as a keyframe and never as a cyan chapter marker.
fn keyframe_glyph() -> (char, Style) {
    ('◆', Style::default().fg(Color::Magenta))
}

/// The marker-row glyph and colour for one verdict: the same ✓/✗/? vocabulary
/// `format_human` prints, so the row and the log never disagree.
fn check_glyph(result: CheckResult) -> (char, Style) {
    match result {
        CheckResult::Pass => ('✓', Style::default().fg(Color::Green)),
        CheckResult::Fail => ('✗', Style::default().fg(Color::Red)),
        CheckResult::Unverifiable => ('?', Style::default().fg(Color::Yellow)),
    }
}

/// Severity of a verdict when two land on the same column: `Fail` outranks
/// `Unverifiable`, which outranks an effect keyframe (`KEYFRAME_RANK`), a marker
/// (`MARKER_RANK`), and `Pass`.
fn rank(result: CheckResult) -> u8 {
    match result {
        CheckResult::Pass => 0,
        CheckResult::Unverifiable => 3,
        CheckResult::Fail => 4,
    }
}

/// Paint `glyph` with `style` over the cells spanning `[a, b)` in
/// timeline seconds (`b` may exceed the row — it clamps).
pub(crate) fn paint_run(
    cells: &mut [(char, Style)],
    view: Viewport,
    width: u16,
    a: f64,
    b: f64,
    glyph: char,
    style: Style,
) {
    let view_end = view.start + view.span;
    if width == 0 || b <= a || b <= view.start || a >= view_end {
        return;
    }
    let col_a = view.col(a.max(view.start), width) as usize;
    let mut col_b = view.col(b.min(view_end), width) as usize;
    if b >= view_end - 1e-9 {
        col_b = cells.len();
    }
    for cell in cells.iter_mut().take(col_b).skip(col_a) {
        *cell = (glyph, style);
    }
}
