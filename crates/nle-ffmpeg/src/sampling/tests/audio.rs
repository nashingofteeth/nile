//! Audio sampling: payload shape, argv and cache invalidation.

use super::*;

#[test]
fn an_audio_request_over_the_cap_is_refused_before_ffmpeg_runs() {
    let dir = tempfile::tempdir().unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let error = cache
        .audio(&AudioSpec {
            source: dir.path().join("missing.wav"),
            start: Seconds::from_integer(0),
            duration: Seconds::from_integer(3600),
            sample_rate: 192_000,
            channels: 8,
        })
        .unwrap_err();
    assert!(matches!(error, SampleError::TooLarge { .. }), "{error:?}");
    assert!(error.to_string().contains("limit"), "{error}");
    assert!(!cache.root().exists());
}

/// The cap is a ceiling, not a strict bound: a request whose packed payload
/// lands exactly on `MAX_SAMPLE_BYTES` stays legal; one sample more is refused.
#[test]
fn audio_request_at_exactly_the_cap_is_not_too_large() {
    let samples = MAX_SAMPLE_BYTES / 4; // interleaved s16 stereo
    let spec = AudioSpec {
        source: PathBuf::from("exact.wav"),
        start: Seconds::from_integer(0),
        duration: Seconds::new(samples as i64, 48_000),
        sample_rate: 48_000,
        channels: 2,
    };
    assert_eq!(spec.sample_count() * 4, MAX_SAMPLE_BYTES);
    assert!(spec.validate().is_ok(), "the cap itself is legal");

    let over = AudioSpec {
        duration: Seconds::new(samples as i64 + 1, 48_000),
        ..spec
    };
    let error = over.validate().unwrap_err();
    assert!(matches!(error, SampleError::TooLarge { .. }), "{error:?}");
}

#[test]
fn audio_is_sampled_and_cached_without_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let source = tone(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = audio_spec(&source);
    let first = cache.audio(&spec).unwrap();

    assert_eq!((first.sample_rate(), first.channels()), (48_000, 2));
    assert_eq!(first.samples(), 48_000);
    assert_eq!(first.pcm().len(), 48_000 * 2 * 2);
    assert!(first.pcm().iter().any(|b| *b != 0), "silent tone");

    std::fs::remove_file(&source).unwrap();
    assert_eq!(cache.audio(&spec).unwrap(), first);
    assert_eq!(entries(&cache), 2);
}

#[test]
fn an_audio_spec_change_misses_the_audio_cache() {
    let dir = tempfile::tempdir().unwrap();
    let source = tone(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let mut spec = audio_spec(&source);
    let first = cache.audio(&spec).unwrap();
    assert_eq!(first.samples(), 48_000);

    spec.sample_rate = 24_000;
    let second = cache.audio(&spec).unwrap();
    assert_eq!(second.sample_rate(), 24_000);
    assert_eq!(second.samples(), 24_000);
    assert_eq!(entries(&cache), 4, "sample rate is part of the key");
}

#[test]
fn audio_args_name_the_resampler_and_guard_the_output() {
    let dir = tempfile::tempdir().unwrap();
    let spec = audio_spec(&dir.path().join("tone.wav"));
    let args = audio_args(&spec);
    let line = args_line(&args);
    assert!(
        line.contains("aresample=48000,atrim=end_sample=48000"),
        "{line}"
    );
    assert!(line.contains("-ac 2 -ar 48000"), "{line}");
    assert!(line.contains("s16le"), "{line}");
    assert_eq!(args[args.len() - 2], "--");
    assert_eq!(args.last().map(|a| a.to_str()), Some(Some("-")));
}

/// A wrong-shaped audio payload is a typed refusal, not an empty cache hit.
#[test]
fn ragged_or_empty_audio_payloads_are_refused() {
    let spec = audio_spec(Path::new("/media/tone.wav"));
    let ragged = audio_from_raw(vec![0; 3], &spec).unwrap_err();
    assert!(
        matches!(ragged, SampleError::Ragged { bytes: 3, unit: 4 }),
        "{ragged:?}"
    );
    let empty = audio_from_raw(vec![], &spec).unwrap_err();
    assert!(
        matches!(
            empty,
            SampleError::Empty {
                what: "audio samples",
                ..
            }
        ),
        "{empty:?}"
    );
}

#[cfg(unix)]
#[test]
fn audio_args_preserve_non_utf8_source_bytes() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let raw = std::ffi::OsString::from_vec(b"a\xff:b.wav".to_vec());
    let spec = AudioSpec {
        source: PathBuf::from(raw),
        start: Seconds::from_integer(0),
        duration: Seconds::from_integer(1),
        sample_rate: 48_000,
        channels: 2,
    };
    let args = audio_args(&spec);
    let i = args.iter().position(|a| a == "-i").expect("-i");
    assert_eq!(args[i + 1].as_os_str().as_bytes(), b"./a\xff:b.wav");
}
