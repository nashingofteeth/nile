use super::*;

// The active audio track gets a waveform row; cached peaks render as blocks.
#[test]
fn the_active_audio_track_shows_a_waveform_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    p.media[0].probe.streams.push(nle_core::media::RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        sample_rate: Some("48000".into()),
        channels: Some(2),
        ..Default::default()
    });
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Clip(nle_core::Clip {
        id: 2,
        asset: 1,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(3),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    let mut app = App::new(p, temp_project_path("wave-render"));
    app.active_track = ti;
    app.waveforms.insert(
        1,
        Waveform {
            peaks: vec![1.0; 8],
            duration: 3.0,
        },
    );
    let mut term = Terminal::new(TestBackend::new(40, 9)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 9,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let text: String = (0..9)
        .flat_map(|y| (0..40).map(move |x| buf[(x, y)].symbol().chars().next().unwrap_or(' ')))
        .collect();
    assert!(text.contains('█'), "waveform blocks should render:\n{text}");
}

// Embedded audio in a video track is still audio: the active video track
// gets the same waveform row as an audio track.
#[test]
fn a_video_tracks_embedded_audio_shows_a_waveform_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    p.media[0].probe.streams.push(nle_core::media::RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        sample_rate: Some("48000".into()),
        channels: Some(2),
        ..Default::default()
    });
    let mut app = App::new(p, temp_project_path("wave-video"));
    app.active_track = 0;
    app.waveforms.insert(
        1,
        Waveform {
            peaks: vec![1.0; 8],
            duration: 10.0,
        },
    );
    let mut term = Terminal::new(TestBackend::new(40, 8)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 8,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let text: String = (0..8)
        .flat_map(|y| (0..40).map(move |x| buf[(x, y)].symbol().chars().next().unwrap_or(' ')))
        .collect();
    assert!(
        text.contains('█'),
        "video audio should render a waveform:\n{text}"
    );
}

// Every unmuted audio-bearing track gets its own waveform row; a muted
// track keeps its segment row but drops the waveform.
#[test]
fn every_audio_bearing_track_gets_a_waveform_row() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    p.media[0].probe.streams.push(nle_core::media::RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        sample_rate: Some("48000".into()),
        channels: Some(2),
        ..Default::default()
    });
    let audio = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[audio].segments = vec![seg_clip(2, 3)];
    let muted = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[muted].segments = vec![seg_clip(3, 3)];
    p.timeline.tracks[muted].muted = true;

    let mut app = App::new(p, temp_project_path("wave-all-tracks"));
    app.active_track = audio;
    app.waveforms.insert(
        1,
        Waveform {
            peaks: vec![1.0; 8],
            duration: 10.0,
        },
    );
    let mut term = Terminal::new(TestBackend::new(40, 10)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 10,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let rows: Vec<String> = (0..10)
        .map(|y| {
            (0..40)
                .map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' '))
                .collect()
        })
        .collect();
    assert_eq!(
        rows.iter().filter(|row| row.contains('█')).count(),
        2,
        "embedded video audio + the audio track; the muted track has none:\n{}",
        rows.join("\n")
    );
    assert_eq!(
        rows.iter().filter(|row| row.contains('~')).count(),
        2,
        "one waveform gutter per unmuted audio-bearing track"
    );
}

// A two-clip track must map each clip's peaks from its own timeline start,
// not from the whole-track x coordinate (the old bug truncated the row).
#[test]
fn a_second_clip_gets_its_own_waveform_region() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    let mut p = asset_project();
    p.media[0].probe.streams.push(nle_core::media::RawStream {
        index: 1,
        codec_type: Some("audio".into()),
        codec_name: Some("aac".into()),
        sample_rate: Some("48000".into()),
        channels: Some(2),
        ..Default::default()
    });
    let mut app = App::new(p, temp_project_path("wave-second"));
    app.active_track = 0;
    app.waveforms.insert(
        1,
        Waveform {
            // Only the first half of a source has signal. If the second
            // clip is mapped from its own start, it has blocks; the old
            // global-x mapping lands in the silent half.
            peaks: vec![1.0; 4].into_iter().chain(vec![0.0; 4]).collect(),
            duration: 10.0,
        },
    );
    let mut term = Terminal::new(TestBackend::new(40, 8)).unwrap();
    term.draw(|f| {
        render_timeline(
            f,
            Rect {
                x: 0,
                y: 0,
                width: 40,
                height: 8,
            },
            &app,
        )
    })
    .unwrap();
    let buf = term.backend().buffer();
    let row: String = (0..40)
        .map(|x| buf[(x, 2)].symbol().chars().next().unwrap_or(' '))
        .collect();
    assert!(
        row.chars().filter(|c| "▁▂▃▄▅▆▇█".contains(*c)).count() > 8,
        "both clips need waveform blocks:\n{row}"
    );
    assert!(row.contains('▏'), "audio cuts need dividers:\n{row}");
}
