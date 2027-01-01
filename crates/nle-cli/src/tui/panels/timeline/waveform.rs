use super::*;

const WAVE_BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Draw one row of audio peaks for an audio-bearing track. The band uses the
/// same visual grammar as the video row: green clips, dark-gray gaps, and
/// black cut dividers. The active track keeps the brighter peaks; the others
/// are dimmer so the focus still reads.
pub(super) fn draw_waveform_row(
    f: &mut Frame,
    bar: Rect,
    app: &App,
    track: &Track,
    view: Viewport,
    active: bool,
) {
    if bar.width == 0 {
        return;
    }
    let cell = view.span / f64::from(bar.width);
    let gap_style = Style::default().fg(Color::Black).bg(Color::DarkGray);
    // A dark green band under bright green peaks keeps the row green while
    // making the waveform readable; plain Green on LightGreen was too close.
    let (band, peaks) = if active {
        (Color::Rgb(0, 72, 0), Color::LightGreen)
    } else {
        (Color::Rgb(0, 48, 0), Color::Rgb(112, 176, 112))
    };
    let band_style = Style::default().bg(band);
    let wave_style = Style::default().fg(peaks).bg(band);
    let divider_style = Style::default().fg(Color::Black).bg(band);
    let trans_style = Style::default().fg(Color::Black).bg(Color::Magenta);
    let mut cells: Vec<(char, Style)> = vec![(' ', gap_style); bar.width as usize];
    let view_end = view.start + view.span;
    let mut cum = 0.0f64;
    for seg in &track.segments {
        let len = secs(&seg.duration());
        let start = cum;
        cum += len;
        if start >= view_end - 1e-9 {
            continue; // starts at or past the right edge
        }
        let x0 = view.col(start, bar.width);
        let x1 = if cum >= view_end - 1e-9 {
            bar.width
        } else {
            view.col(cum, bar.width)
        };
        match seg {
            TimelineSegment::Gap(_) => {
                for cell in cells.iter_mut().take(x1 as usize).skip(x0 as usize) {
                    *cell = (' ', gap_style);
                }
            }
            TimelineSegment::Transition(_) => {
                for cell in cells.iter_mut().take(x1 as usize).skip(x0 as usize) {
                    *cell = ('~', trans_style);
                }
            }
            TimelineSegment::Text(_)
            | TimelineSegment::Adjustment(_)
            | TimelineSegment::Sequence(_) => {
                // Text and adjustment layers are silent: quiet band, not peaks.
                for cell in cells.iter_mut().take(x1 as usize).skip(x0 as usize) {
                    *cell = (' ', gap_style);
                }
            }
            TimelineSegment::Clip(c) => {
                let wave = app.waveforms.get(&c.asset);
                for x in x0..x1 {
                    let mut ch = ' ';
                    if let Some(wave) = wave
                        && wave.duration > 0.0
                        && !wave.peaks.is_empty()
                    {
                        // Sample the column's centre — the instant
                        // `Viewport::col` assigns to it — so a peak aligns
                        // with the cut dividers drawn from the same view.
                        let t = view.start + f64::from(x) * cell;
                        let offset = (t - start).max(0.0);
                        let source =
                            c.source_at(Seconds::new((offset * 1_000_000.0) as i64, 1_000_000));
                        let pos = secs_f64(&source) / wave.duration;
                        let idx = (pos * wave.peaks.len() as f64).floor() as usize;
                        let peak = wave
                            .peaks
                            .get(idx.min(wave.peaks.len() - 1))
                            .copied()
                            .unwrap_or(0.0);
                        let level = (peak.sqrt() * 8.0).round() as usize;
                        ch = WAVE_BLOCKS[level.min(WAVE_BLOCKS.len() - 1)];
                    }
                    cells[x as usize] = (ch, if ch == ' ' { band_style } else { wave_style });
                }
            }
        }
    }

    // Mirror the label row's cut dividers. A transition boundary is soft;
    // everything else gets the target segment's background plus a black
    // `▏`, exactly like the video track.
    cum = 0.0;
    for (i, seg) in track.segments.iter().enumerate() {
        let start = cum;
        cum += secs(&seg.duration());
        if i > 0 && start >= view.start - 1e-9 && start < view_end - 1e-9 {
            let soft = matches!(seg, TimelineSegment::Transition(_))
                || track
                    .segments
                    .get(i - 1)
                    .is_some_and(|s| matches!(s, TimelineSegment::Transition(_)));
            if !soft {
                let x = view.col(start, bar.width);
                let style = match seg {
                    TimelineSegment::Gap(_) => gap_style,
                    TimelineSegment::Transition(_) => trans_style,
                    TimelineSegment::Clip(_)
                    | TimelineSegment::Text(_)
                    | TimelineSegment::Adjustment(_)
                    | TimelineSegment::Sequence(_) => divider_style,
                };
                cells[x as usize] = ('▏', style);
            }
        }
    }

    let mut spans: Vec<Span> = Vec::new();
    let mut i = 0usize;
    while i < cells.len() {
        let style = cells[i].1;
        let mut text = String::new();
        while i < cells.len() && cells[i].1 == style {
            text.push(cells[i].0);
            i += 1;
        }
        spans.push(Span::styled(text, style));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), bar);
}
