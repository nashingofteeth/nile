use super::*;
use std::time::{Duration, SystemTime};

fn set_modified(path: &Path, time: SystemTime) {
    let file = std::fs::File::open(path).expect("open for set_times");
    file.set_times(std::fs::FileTimes::new().set_modified(time))
        .expect("set modified time");
}

fn video_probe() -> nle_core::RawProbe {
    nle_core::RawProbe {
        streams: vec![nle_core::RawStream {
            codec_type: Some("video".into()),
            ..Default::default()
        }],
        format: nle_core::RawFormat {
            duration: Some("5".into()),
            ..Default::default()
        },
    }
}

#[test]
fn validate_transcribe_refuses_a_reversed_wire_range() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let audio = dir.path().join("mic.wav");
    std::fs::write(&audio, b"not decoded here").unwrap();
    let mut project = Project::new();
    project
        .add_asset("/media/red.mp4".into(), video_probe())
        .expect("asset");
    let args = TranscribeArgs {
        asset: 1,
        audio: Some(audio),
        audio_group: None,
        ranges: vec![TimeRange {
            start: Seconds::from_integer(2),
            end: Seconds::from_integer(1),
        }],
        model: DEFAULT_MODEL.to_string(),
        glossary: None,
        language: None,
        diarize: false,
        diarization_out: None,
        force: false,
    };
    let error = validate_transcribe(&project, &args).expect_err("a reversed range");
    assert!(error.to_string().contains("2:1"), "{error}");
}

#[test]
fn sidecar_says_and_words_are_exact_milliseconds() {
    assert_eq!(
        exact_seconds(1.0, "start").unwrap(),
        Seconds::from_integer(1)
    );
    assert_eq!(
        exact_seconds(1.2345, "end").unwrap(),
        Seconds::new(1235, 1000)
    );
    assert!(exact_seconds(f64::NAN, "end").is_err());
    assert!(exact_seconds(f64::INFINITY, "end").is_err());
}

#[test]
fn invalid_words_are_filtered_with_a_count() {
    let duration = Seconds::from_integer(5);
    let at = |start: i64, end: i64, text: &str| Word {
        text: text.to_string(),
        start: Seconds::new(start, 1),
        end: Seconds::new(end, 1),
    };
    let (kept, dropped) = filter_words(
        vec![
            at(1, 2, "good"),
            at(2, 2, "zero-width"),
            at(-2, -1, "negative"),
            at(4, 9, "past-the-end"),
        ],
        duration,
    );
    assert_eq!(kept.len(), 1, "only the valid word survives");
    assert_eq!(kept[0].text, "good");
    assert_eq!(dropped, 3);
}

#[test]
fn the_work_key_moves_with_the_decoder_options_and_sources() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let audio = dir.path().join("mic.m4a");
    let script = dir.path().join("transcribe.py");
    std::fs::write(&audio, b"audio").unwrap();
    std::fs::write(&script, b"script").unwrap();
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let t1 = t0 + Duration::from_secs(100);
    set_modified(&audio, t0);
    set_modified(&script, t0);

    let file = || AudioInput::File(audio.clone());
    let base = work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script);
    assert_eq!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script)
    );
    assert_ne!(
        base,
        work_key(&file(), "m2", Some("DMC"), Some("en"), &[], &script)
    );
    assert_ne!(base, work_key(&file(), "m", None, Some("en"), &[], &script));
    assert_ne!(
        base,
        work_key(&file(), "m", Some("DMC"), None, &[], &script)
    );
    assert_ne!(
        base,
        work_key(
            &file(),
            "m",
            Some("DMC"),
            Some("en"),
            &[TimeRange {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(2),
            }],
            &script
        ),
        "ranges are part of the sidecar's bytes"
    );

    // A different audio path with the same bytes and mtime.
    let other_audio = dir.path().join("mic2.m4a");
    std::fs::copy(&audio, &other_audio).unwrap();
    set_modified(&other_audio, t0);
    assert_ne!(
        base,
        work_key(
            &AudioInput::File(other_audio),
            "m",
            Some("DMC"),
            Some("en"),
            &[],
            &script
        )
    );

    // A changed audio size (mtime held equal).
    std::fs::write(&audio, b"audio!").unwrap();
    set_modified(&audio, t0);
    assert_ne!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script)
    );
    std::fs::write(&audio, b"audio").unwrap();
    set_modified(&audio, t0);

    // A changed audio mtime (size held equal).
    set_modified(&audio, t1);
    assert_ne!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script)
    );
    set_modified(&audio, t0);

    // A different script path with the same bytes and mtime.
    let other_script = dir.path().join("transcribe2.py");
    std::fs::copy(&script, &other_script).unwrap();
    set_modified(&other_script, t0);
    assert_ne!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &other_script)
    );

    // A changed script size (mtime held equal).
    std::fs::write(&script, b"script!").unwrap();
    set_modified(&script, t0);
    assert_ne!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script)
    );
    std::fs::write(&script, b"script").unwrap();
    set_modified(&script, t0);

    // A changed script mtime (size held equal).
    set_modified(&script, t1);
    assert_ne!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script)
    );
    set_modified(&script, t0);
    assert_eq!(
        base,
        work_key(&file(), "m", Some("DMC"), Some("en"), &[], &script)
    );
}

#[test]
fn crashed_sidecar_temps_age_out() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let project = dir.path().join("p.json");
    let cache = transcribe_cache_dir(&project);
    std::fs::create_dir_all(&cache).unwrap();

    let old_wav = cache.join(".wav-dead.tmp");
    std::fs::write(&old_wav, b"x").unwrap();
    let old_stage = cache.join(".transcribe-dead");
    std::fs::create_dir(&old_stage).unwrap();
    std::fs::write(old_stage.join("transcript.jsonl"), b"{}").unwrap();
    let young = cache.join(".wav-live.tmp");
    std::fs::write(&young, b"y").unwrap();

    let now = SystemTime::now();
    let old = now - Duration::from_secs(31 * 24 * 3600);
    set_modified(&old_wav, old);
    set_modified(&old_stage, old);

    let report = prune(&project, Duration::from_secs(30 * 24 * 3600), false).unwrap();
    assert!(!old_wav.exists(), "an old WAV temp is swept");
    assert!(!old_stage.exists(), "an old stage directory is swept");
    assert!(young.exists(), "a young temp is kept");
    assert!(report.removed >= 2, "{report:?}");
    assert!(report.bytes > 0, "{report:?}");
}
