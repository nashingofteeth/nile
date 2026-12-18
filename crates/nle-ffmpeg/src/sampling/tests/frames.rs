//! Frame sampling: grids, exact source frames, argv and time math.

use super::*;

#[test]
fn frames_are_rgb24_at_the_requested_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path().join("cache"));
    let spec = frame_spec(&source);
    let sample = cache.frames(&spec).unwrap();

    assert_eq!((sample.width(), sample.height()), (32, 24));
    assert_eq!(sample.frame_count(), 5);
    assert_eq!(sample.rgb().len(), 5 * 32 * 24 * 3);
    assert_eq!(sample.frame(5), None, "no sixth frame");
    assert_eq!(sample.frame(usize::MAX), None, "an absurd index is None");
    assert_eq!(sample.pixel(0, 32, 0), None, "x is out of bounds");
    assert_eq!(sample.pixel(usize::MAX, 0, 0), None, "frame overflow");
    assert_eq!(sample.pixel(0, u32::MAX, u32::MAX), None, "pixel overflow");
    // A solid-color clip decodes to that color (yuv420p round-trip is
    // lossy by a couple of levels, hence the tolerance).
    let [r, g, b] = sample.pixel(0, 16, 12).unwrap();
    assert!(r > 200 && g < 60 && b < 60, "not red: {r},{g},{b}");
}

/// An index request must land on the source's own frames, not a resample
/// that happens to be close. The grid sample here is the reference: its
/// frame `n` is source frame `n` at the same rate.
#[test]
fn index_requests_return_the_exact_source_frames() {
    let dir = tempfile::tempdir().unwrap();
    let source = moving_video(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let grid = cache
        .frames(&FrameSpec {
            source: source.clone(),
            mode: FrameMode::Grid {
                start: Seconds::from_integer(0),
                duration: Seconds::from_integer(1),
                fps: Seconds::from_integer(30),
            },
            width: 16,
            height: 12,
        })
        .unwrap();
    assert_eq!(grid.frame_count(), 30);
    assert!(grid.indices().is_none(), "a grid has no source identity");
    assert_eq!(grid.time(7), Some(&Seconds::new(7, 30)));

    let sample = cache
        .frames(&FrameSpec {
            source,
            mode: FrameMode::Indices {
                rate: Seconds::from_integer(30),
                indices: vec![0, 7, 29],
            },
            width: 16,
            height: 12,
        })
        .unwrap();
    assert_eq!(sample.frame_count(), 3);
    assert_eq!(sample.indices(), Some([0, 7, 29].as_slice()));
    for (packed, source_frame) in [0usize, 7, 29].into_iter().enumerate() {
        assert_eq!(
            sample.frame(packed),
            grid.frame(source_frame),
            "packed frame {packed} is not source frame {source_frame}"
        );
        assert_eq!(
            sample.time(packed),
            Some(&Seconds::new(source_frame as i64, 30))
        );
    }
}

/// A non-zero first index must seek half a frame early and still select
/// the source's own frames; with `first == 0` the seek clamp hides an
/// off-by-one in `index_window`.
#[test]
fn index_requests_with_a_nonzero_first_frame_stay_frame_exact() {
    let dir = tempfile::tempdir().unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let cases = [
        (
            moving_video(dir.path()),
            Seconds::from_integer(30),
            vec![7_u64, 29],
        ),
        (
            moving_video_2997(dir.path()),
            Seconds::new(30000, 1001),
            vec![10, 29],
        ),
    ];
    for (source, rate, indices) in cases {
        let grid = cache
            .frames(&FrameSpec {
                source: source.clone(),
                mode: FrameMode::Grid {
                    start: Seconds::from_integer(0),
                    duration: Seconds::from_integer(2),
                    fps: rate,
                },
                width: 32,
                height: 24,
            })
            .unwrap();
        let sample = cache
            .frames(&index_spec(&source, rate, indices.clone()))
            .unwrap();
        assert_eq!(sample.indices(), Some(indices.as_slice()));
        for (packed, source_frame) in indices.iter().enumerate() {
            assert_eq!(
                sample.frame(packed),
                grid.frame(*source_frame as usize),
                "rate {rate:?}: packed frame {packed} is not source frame {source_frame}"
            );
            assert_eq!(
                sample.time(packed),
                Some(&(Seconds::from_integer(*source_frame as i64) / rate))
            );
        }
    }
}

/// `select=eq(n,…)+…` is one left-deep expression and ffmpeg's parser
/// stops at around 100 terms; refuse the request before spawning instead
/// of surfacing a raw ffmpeg parse error.
#[test]
fn an_exact_frame_request_over_the_select_limit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let missing = dir.path().join("missing.mp4");
    let indices: Vec<u64> = (0..=MAX_INDEX_FRAMES).collect();
    let error = cache
        .frames(&index_spec(&missing, Seconds::from_integer(30), indices))
        .unwrap_err();
    assert!(
        matches!(error, SampleError::TooManyIndices { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("limit"), "{error}");
    assert!(!cache.root().exists(), "the refusal created no cache");

    // Exactly the limit is a valid request; it fails later, on the
    // missing source, not in validation.
    let indices: Vec<u64> = (0..MAX_INDEX_FRAMES).collect();
    let error = cache
        .frames(&index_spec(&missing, Seconds::from_integer(30), indices))
        .unwrap_err();
    assert!(matches!(error, SampleError::MissingFile(_)), "{error:?}");
}

/// An index request names exact frames. If the media ends first, the
/// sampler refuses rather than caching a prefix the analyzer would read as
/// corruption, and a later valid request still works.
#[test]
fn an_index_request_past_the_media_end_is_refused_not_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let source = moving_video(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let error = cache
        .frames(&index_spec(
            &source,
            Seconds::from_integer(30),
            vec![0, 7, 40],
        ))
        .unwrap_err();
    assert!(
        matches!(
            error,
            SampleError::ShortIndex {
                requested: 3,
                packed: 2,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("media ends"), "{error}");
    assert_eq!(entries(&cache), 0, "a refused sample writes no entry");

    // Even a first index past the end names zero packed frames; it is the
    // same refusal, not a generic empty sample.
    let error = cache
        .frames(&index_spec(&source, Seconds::from_integer(30), vec![40]))
        .unwrap_err();
    assert!(
        matches!(
            error,
            SampleError::ShortIndex {
                requested: 1,
                packed: 0,
                ..
            }
        ),
        "{error:?}"
    );

    let sample = cache
        .frames(&index_spec(
            &source,
            Seconds::from_integer(30),
            vec![0, 7, 29],
        ))
        .unwrap();
    assert_eq!(sample.indices(), Some([0, 7, 29].as_slice()));
    assert_eq!(sample.frame_count(), 3);
}

/// A grid and an index list are different samples even when they describe
/// the same times: one resamples onto a request clock, the other keeps
/// source-frame identity.
#[test]
fn a_grid_and_an_index_request_never_share_a_cache_entry() {
    let dir = tempfile::tempdir().unwrap();
    let source = moving_video(dir.path());
    let cache = SampleCache::new(dir.path().join("cache"));
    let grid = frame_spec(&source);
    let (grid_sample, grid_entry) = cache.frames_entry(&grid).unwrap();
    let index = FrameSpec {
        source,
        mode: FrameMode::Indices {
            rate: Seconds::from_integer(5),
            indices: vec![0, 1, 2, 3, 4],
        },
        width: grid.width,
        height: grid.height,
    };
    let (index_sample, index_entry) = cache.frames_entry(&index).unwrap();

    assert_ne!(grid_entry.params(), index_entry.params());
    assert_ne!(grid_entry.key(), index_entry.key());
    assert_eq!(entries(&cache), 4, "two entries, not one shared one");
    assert!(grid_sample.indices().is_none());
    assert_eq!(index_sample.indices(), Some(&[0, 1, 2, 3, 4][..]));
    assert_eq!(
        index_sample.times(),
        &[0, 1, 2, 3, 4].map(|i| Seconds::new(i, 5))
    );
}

/// A request over the sampler's own budget is refused before it looks at
/// the source (so before any ffmpeg spawn): the missing path would
/// otherwise be `MissingFile`.
#[test]
fn caps_refuse_a_huge_request_before_ffmpeg_runs() {
    let dir = tempfile::tempdir().unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let missing = dir.path().join("missing.mp4");

    let error = cache
        .frames(&FrameSpec {
            source: missing.clone(),
            mode: FrameMode::Grid {
                start: Seconds::from_integer(0),
                duration: Seconds::from_integer(600),
                fps: Seconds::from_integer(30),
            },
            width: 4096,
            height: 4096,
        })
        .unwrap_err();
    assert!(matches!(error, SampleError::TooLarge { .. }), "{error:?}");
    assert!(error.to_string().contains("limit"), "{error}");

    let error = cache
        .frames(&FrameSpec {
            source: missing,
            mode: FrameMode::Grid {
                start: Seconds::from_integer(0),
                duration: Seconds::from_integer(4000),
                fps: Seconds::from_integer(30),
            },
            width: 4,
            height: 4,
        })
        .unwrap_err();
    assert!(
        matches!(error, SampleError::TooManyFrames { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("limit"), "{error}");
    assert!(!cache.root().exists(), "the refusal created no cache");
}

#[test]
fn a_corrupt_source_reports_the_ffmpeg_failure() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("broken.mp4");
    std::fs::write(&source, b"not media at all").unwrap();
    let cache = SampleCache::new(dir.path().join("cache"));
    let err = cache.frames(&frame_spec(&source)).unwrap_err();
    assert!(matches!(err, SampleError::Ffmpeg { .. }), "{err:?}");
    // The message must name a reason, not just an exit status.
    let SampleError::Ffmpeg { message, .. } = err else {
        unreachable!()
    };
    assert!(!message.is_empty(), "ffmpeg failure without a reason");
    assert_eq!(entries(&cache), 0, "a failed sample commits no cache entry");
}

/// A wrong-shaped payload is a typed refusal, not a truncated/empty cache hit.
#[test]
fn ragged_or_empty_frame_payloads_are_refused() {
    let spec = frame_spec(Path::new("/media/x.mp4"));
    let stride = 32 * 24 * 3;
    let ragged = frames_from_raw(vec![0; stride + 1], &spec).unwrap_err();
    assert!(
        matches!(ragged, SampleError::Ragged { bytes, unit } if bytes == stride + 1 && unit == stride),
        "{ragged:?}"
    );
    let empty = frames_from_raw(vec![], &spec).unwrap_err();
    assert!(
        matches!(empty, SampleError::Empty { what: "frames", .. }),
        "{empty:?}"
    );
    let three = frames_from_raw(vec![0; stride * 3], &spec).unwrap();
    assert_eq!(three.frame_count(), 3);
}

#[test]
fn invalid_specs_are_refused_before_spawning() {
    let dir = tempfile::tempdir().unwrap();
    let source = video(dir.path(), "red");
    let cache = SampleCache::new(dir.path());
    let mut spec = frame_spec(&source);
    spec.mode = FrameMode::Grid {
        start: Seconds::from_integer(0),
        duration: Seconds::from_integer(0),
        fps: Seconds::from_integer(5),
    };
    assert!(matches!(
        cache.frames(&spec),
        Err(SampleError::InvalidSpec(_))
    ));
    let mut spec = frame_spec(&source);
    spec.mode = FrameMode::Grid {
        start: Seconds::from_integer(0),
        duration: Seconds::from_integer(1),
        fps: Seconds::from_integer(0),
    };
    assert!(matches!(
        cache.frames(&spec),
        Err(SampleError::InvalidSpec(_))
    ));
    let mut spec = frame_spec(&source);
    spec.width = 0;
    assert!(matches!(
        cache.frames(&spec),
        Err(SampleError::InvalidSpec(_))
    ));
    // A range shorter than one frame would ask ffmpeg for 0 frames, which
    // ffmpeg reads as "unlimited" — refuse it instead.
    let mut spec = frame_spec(&source);
    spec.mode = FrameMode::Grid {
        start: Seconds::from_integer(0),
        duration: Seconds::new(1, 100),
        fps: Seconds::from_integer(5),
    };
    assert!(matches!(
        cache.frames(&spec),
        Err(SampleError::InvalidSpec(_))
    ));
    // An index list that is empty, out of order or names no frame at a
    // positive rate is not a sample.
    let cache = SampleCache::new(dir.path().join("indices"));
    for mode in [
        FrameMode::Indices {
            rate: Seconds::from_integer(30),
            indices: Vec::new(),
        },
        FrameMode::Indices {
            rate: Seconds::from_integer(30),
            indices: vec![2, 1],
        },
        FrameMode::Indices {
            rate: Seconds::from_integer(0),
            indices: vec![0],
        },
    ] {
        let spec = FrameSpec {
            source: source.clone(),
            mode,
            width: 4,
            height: 4,
        };
        assert!(matches!(
            cache.frames(&spec),
            Err(SampleError::InvalidSpec(_))
        ));
    }
}

#[test]
fn frame_args_are_shell_free_and_guard_the_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("a b.mp4");
    let spec = frame_spec(&source);
    let args = frame_args(&spec);
    let line = args_line(&args);
    assert!(line.contains("-ss 0 -i "), "{line}");
    assert!(line.contains("fps=5"), "{line}");
    assert!(line.contains("scale=32:24"), "{line}");
    assert!(line.contains("rawvideo"), "{line}");
    assert!(line.contains("rgb24"), "{line}");
    assert!(line.contains("-fps_mode passthrough"), "{line}");
    assert!(
        args.iter().any(|a| a.as_os_str() == source.as_os_str()),
        "a path with a space stays one argument: {args:?}"
    );
    // A relative name whose first component has `:` is an ffmpeg protocol
    // (`a:b.mp4` -> protocol `a`) unless the argv helper prefixes `./`.
    let colon_args = frame_args(&frame_spec(Path::new("a:b.mp4")));
    let colon_line = args_line(&colon_args);
    assert!(colon_line.contains("-i ./a:b.mp4"), "{colon_line}");
    assert!(
        !colon_args.iter().any(|a| a.as_os_str() == "a:b.mp4"),
        "a raw colon path reached -i: {colon_args:?}"
    );
    assert_eq!(args[args.len() - 2], "--");
    assert_eq!(args.last().map(|a| a.to_str()), Some(Some("-")));
    assert!(
        args.iter().all(|a| {
            let s = a.to_string_lossy();
            !s.contains(';') && !s.contains("&&")
        }),
        "never a shell string: {args:?}"
    );
}

#[cfg(unix)]
#[test]
fn frame_args_preserve_non_utf8_source_bytes() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    // `local_path_arg` would round-trip through `display()` and replace the
    // byte; the `_os` helper must keep it.
    let raw = std::ffi::OsString::from_vec(b"a\xff:b.mp4".to_vec());
    let args = frame_args(&frame_spec(Path::new(&raw)));
    let i = args.iter().position(|a| a == "-i").expect("-i present");
    assert_eq!(args[i + 1].as_os_str().as_bytes(), b"./a\xff:b.mp4");
}

#[test]
fn index_args_select_source_frames_and_seek_a_half_frame_early() {
    let spec = index_spec(
        Path::new("in.mp4"),
        Seconds::from_integer(30),
        vec![2, 5, 7],
    );
    let args = frame_args(&spec);
    let line = args_line(&args);
    assert!(
        line.contains("select=eq(n\\,0)+eq(n\\,3)+eq(n\\,5)"),
        "n is relative to the first requested frame: {line}"
    );
    assert!(line.contains("scale=32:24"), "{line}");
    assert!(line.contains("-fps_mode passthrough"), "{line}");
    // Frame 2 is 0.0666… s; half a frame earlier is exactly 0.05 s.
    assert!(line.contains("-ss 0.05 -i "), "{line}");
    assert!(line.contains("-t 0.216667"), "{line}");
    assert_eq!(args[args.len() - 2], "--");
    assert_eq!(args.last().map(|a| a.to_str()), Some(Some("-")));
}

#[test]
fn an_unrepresentable_index_window_is_built_not_panicked() {
    // Frame 2 at 1/i64::MAX fps has no representable seconds; the window
    // falls back to whole seconds instead of panicking in `Ratio`, so the
    // full argv still builds (ffmpeg will report a clean miss).
    let spec = index_spec(Path::new("in.mp4"), Seconds::new(1, i64::MAX), vec![2]);
    let args = frame_args(&spec);
    let line = args_line(&args);
    assert!(line.contains("select=eq(n\\,0)"), "{line}");
    assert!(line.contains("-ss "), "{line}");
    assert!(line.contains("-t "), "{line}");
    assert_eq!(args[args.len() - 2], "--");
}

#[test]
fn a_rational_fps_is_spelled_as_a_ratio() {
    assert_eq!(rate_arg(&Seconds::from_integer(30)), "30");
    assert_eq!(rate_arg(&Seconds::new(30_000, 1001)), "30000/1001");
    let mut spec = frame_spec(Path::new("in.mp4"));
    spec.mode = FrameMode::Grid {
        start: Seconds::from_integer(0),
        duration: Seconds::from_integer(1),
        fps: Seconds::new(30_000, 1001),
    };
    assert!(args_line(&frame_args(&spec)).contains("fps=30000/1001"));
    assert_eq!(spec.frame_count(), 29);
}

/// The sample API carries exact source seconds, not just a shape. At
/// 29.97 the frame spacing is 1001/30000 s — a float would drift.
#[test]
fn frame_times_are_exact_rational_source_seconds() {
    let spec = FrameSpec {
        source: PathBuf::from("in.mp4"),
        mode: FrameMode::Grid {
            start: Seconds::new(1, 1),
            duration: Seconds::new(10, 1),
            fps: Seconds::new(30_000, 1001),
        },
        width: 4,
        height: 4,
    };
    assert_eq!(spec.frame_count(), 299);
    assert_eq!(spec.time_of(0), Some(Seconds::from_integer(1)));
    assert_eq!(spec.time_of(1), Some(Seconds::new(31_001, 30_000)));
    assert_eq!(
        spec.time_of(29),
        Some(Seconds::new(29 * 1001 + 30_000, 30_000))
    );
    assert_eq!(spec.time_of(299), None, "one past the request");

    // Index requests derive the time from the source rate.
    let spec = FrameSpec {
        source: PathBuf::from("in.mp4"),
        mode: FrameMode::Indices {
            rate: Seconds::new(30_000, 1001),
            indices: vec![0, 7, 29],
        },
        width: 4,
        height: 4,
    };
    assert_eq!(spec.time_of(0), Some(Seconds::from_integer(0)));
    assert_eq!(spec.time_of(1), Some(Seconds::new(7 * 1001, 30_000)));
    assert_eq!(spec.time_of(2), Some(Seconds::new(29 * 1001, 30_000)));
}

#[test]
fn an_unrepresentable_frame_time_is_refused_not_panicked() {
    // A tiny rate makes `index / rate` overflow i64; `time` reports the
    // unrepresentable frame instead of panicking in the division.
    let indices = FrameMode::Indices {
        rate: Seconds::new(1, i64::MAX),
        indices: vec![2],
    };
    assert_eq!(indices.time(0), None);

    // One frame at the huge reciprocal rate is still exactly representable.
    let grid = FrameMode::Grid {
        start: Seconds::from_integer(0),
        duration: Seconds::from_integer(1),
        fps: Seconds::new(i64::MAX, 86400),
    };
    assert_eq!(grid.time(1), Some(Seconds::new(86400, i64::MAX)));
}

#[test]
fn counts_are_exact_rationals_not_floats() {
    let spec = FrameSpec {
        source: PathBuf::from("in.mp4"),
        mode: FrameMode::Grid {
            start: Seconds::from_integer(0),
            duration: Seconds::new(10, 1),
            fps: Seconds::new(30_000, 1001),
        },
        width: 4,
        height: 4,
    };
    // 10 s at 29.97 fps is 299.7 frames, floored — never 300 by rounding.
    assert_eq!(spec.frame_count(), 299);
    // A hostile spec clamps instead of overflowing the rational multiply.
    assert_eq!(
        product_floor(
            Seconds::from_integer(i64::MAX),
            Seconds::from_integer(i64::MAX)
        ),
        u64::MAX
    );
    assert_eq!(
        product_floor(Seconds::from_integer(-1), Seconds::from_integer(5)),
        0
    );
}
