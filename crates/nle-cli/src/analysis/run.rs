//! Reusable analysis runs: resolve one asset's window, sample it, and adopt an
//! analyzer product.
//!
//! These functions deliberately take a [`AnalysisSource`] (path, probe facts)
//! and a project *path* rather than a [`nle_core::Project`]. Both the local
//! CLI and `nile serve` call them: the server resolves the asset under its
//! handler lock, drops the lock, and runs the same code a shell command does.
//! Sampling and product state stay in one place, and the detector child is
//! never spawned while the server mutex is held.

use std::path::Path;

use anyhow::{Context, Result, bail};

use nle_core::analysis::AnalysisProduct;
use nle_core::time::checked_sub;
use nle_core::{Asset, Seconds};
use nle_ffmpeg::sampling::{AudioSpec, FrameMode, FrameSpec, SampleCache, SampleError, samples_in};
use nle_store::ProductStore;

use super::{
    Analyzer, ErrorCode, SampleRequest, SidecarError, StageDir, Task, check_sample_budget,
    run_sidecar, sample_cache_dir,
};

/// The message both a negative window and a start past the media end use. Kept
/// one string so the CLI and the wire agree on the refusal.
pub(crate) const BAD_WINDOW: &str =
    "--duration must be positive (the window ends at or before its start)";

/// The most level windows one product may contain. A one-sample window over a
/// long payload would build millions of entries before the product-byte cap
/// ever noticed; this refuses the shape up front, before sampling.
pub(crate) const MAX_AUDIO_WINDOWS: u64 = 250_000;

/// The facts an analysis run needs about one pooled asset.
///
/// A copy, not a borrow into `Project`: the server takes it under its lock and
/// lets the lock go before ffmpeg or the detector runs. `fps` already folds in
/// the project-level fallback, and the audio fields are the probe's own
/// defaults (the explicit `--sample-rate`/`--channels` arguments override
/// them).
#[derive(Debug, Clone)]
pub(crate) struct AnalysisSource {
    pub(crate) id: u32,
    pub(crate) path: std::path::PathBuf,
    pub(crate) duration: Option<Seconds>,
    pub(crate) fps: Option<Seconds>,
    pub(crate) has_video: bool,
    pub(crate) has_audio: bool,
    pub(crate) audio_sample_rate: Option<u32>,
    pub(crate) audio_channels: Option<u16>,
}

impl AnalysisSource {
    /// Probe an arbitrary file (a rendered clip, not a pooled asset).
    pub(crate) fn from_file(path: &Path, project_fps: Option<Seconds>) -> Result<Self> {
        let probe = nle_ffmpeg::probe::probe(path)
            .with_context(|| format!("probing {}", path.display()))?;
        let asset = Asset {
            id: 0,
            path: path.to_path_buf(),
            probe,
        };
        Ok(Self::from_asset(&asset, project_fps))
    }

    /// Snapshot one asset's probe for a run. `project_fps` is the sequence's
    /// fallback when the media probe does not report a rate.
    pub(crate) fn from_asset(asset: &Asset, project_fps: Option<Seconds>) -> Self {
        let audio = asset.probe.audio();
        Self {
            id: asset.id,
            path: asset.path.clone(),
            duration: asset.probe.duration(),
            fps: asset.fps().or(project_fps),
            has_video: asset.probe.has_video(),
            has_audio: asset.probe.has_audio(),
            audio_sample_rate: audio
                .and_then(|stream| stream.sample_rate.as_deref())
                .and_then(|rate| rate.parse::<u32>().ok())
                .filter(|rate| *rate > 0),
            audio_channels: audio
                .and_then(|stream| stream.channels)
                .and_then(|channels| u16::try_from(channels).ok())
                .filter(|channels| *channels > 0),
        }
    }
}

/// Resolve a frame window into the grid the sampler will pack.
pub(crate) fn frame_spec(
    source: &AnalysisSource,
    start: Option<Seconds>,
    duration: Option<Seconds>,
    fps: Option<Seconds>,
    width: Option<u32>,
    height: Option<u32>,
) -> Result<FrameSpec> {
    if !source.has_video {
        bail!("asset #{} has no video stream to sample", source.id);
    }
    let start = start.unwrap_or_else(|| Seconds::from_integer(0));
    let duration = resolve_duration(source, start, duration)?;
    let fps = fps
        .or(source.fps)
        .with_context(|| format!("asset #{} has no frame rate; pass --fps", source.id))?;
    let (width, height) = match (width, height) {
        (Some(width), Some(height)) => (width, height),
        (None, None) => (64, 36),
        _ => bail!("pass both --width and --height (or neither for the 64×36 default)"),
    };
    if width == 0 || height == 0 {
        // Before the budget: a zero dimension is a bad grid, not a window
        // shorter than one frame.
        bail!("width and height must be non-zero");
    }
    Ok(FrameSpec {
        source: source.path.clone(),
        mode: FrameMode::Grid {
            start,
            duration,
            fps,
        },
        width,
        height,
    })
}

/// Resolve an audio window and its window length in samples per channel.
///
/// Rate and channels default to the asset's own audio stream (48 kHz mono when
/// the probe does not say), so a caller gets a sample at the media's rate
/// without repeating the probe; an explicit value overrides.
pub(crate) fn audio_spec(
    source: &AnalysisSource,
    start: Option<Seconds>,
    duration: Option<Seconds>,
    window: Option<Seconds>,
    sample_rate: Option<u32>,
    channels: Option<u16>,
) -> Result<(AudioSpec, u64)> {
    if !source.has_audio {
        bail!("asset #{} has no audio stream to sample", source.id);
    }
    let start = start.unwrap_or_else(|| Seconds::from_integer(0));
    let duration = resolve_duration(source, start, duration)?;
    let sample_rate = sample_rate.or(source.audio_sample_rate).unwrap_or(48_000);
    if sample_rate == 0 {
        bail!("--sample-rate must be non-zero");
    }
    let channels = channels.or(source.audio_channels).unwrap_or(1);
    if channels == 0 {
        bail!("--channels must be non-zero");
    }
    let window = window.unwrap_or_else(|| Seconds::new(1, 10));
    if window <= Seconds::from_integer(0) {
        bail!("--window must be positive");
    }
    let window_samples = samples_in(window, sample_rate);
    if window_samples == 0 {
        bail!("--window is shorter than one sample at {sample_rate} Hz");
    }
    Ok((
        AudioSpec {
            source: source.path.clone(),
            start,
            duration,
            sample_rate,
            channels,
        },
        window_samples,
    ))
}

/// Normalize the requested labels: trim, drop empties, then sort and dedup so
/// the detector sees one canonical list and equal requests share a product.
pub(crate) fn normalize_labels(labels: &[String]) -> Result<Vec<String>> {
    let mut labels: Vec<String> = labels
        .iter()
        .map(|label| label.trim().to_string())
        .filter(|label| !label.is_empty())
        .collect();
    if labels.is_empty() {
        bail!("pass at least one --label NAME");
    }
    labels.sort();
    labels.dedup();
    Ok(labels)
}

/// `min_confidence` (0..=1) as the product's integer retention floor.
pub(crate) fn confidence_floor(min_confidence: Option<f64>) -> Result<u32> {
    let min_confidence = min_confidence.unwrap_or(0.0);
    if !min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence) {
        bail!("--min-confidence must be between 0 and 1");
    }
    Ok((min_confidence * 1000.0).round() as u32)
}

/// `ceil(samples / window_samples)`; zero samples or a zero window have no
/// windows rather than dividing by zero.
pub(crate) fn audio_window_count(samples: u64, window_samples: u64) -> u64 {
    if window_samples == 0 {
        return 0;
    }
    samples / window_samples + u64::from(!samples.is_multiple_of(window_samples))
}

/// Refuse a window shape that would build more than [`MAX_AUDIO_WINDOWS`]
/// entries before the product-byte cap bites.
pub(crate) fn check_audio_window_budget(samples: u64, window_samples: u64) -> Result<()> {
    let windows = audio_window_count(samples, window_samples);
    if windows > MAX_AUDIO_WINDOWS {
        bail!(
            "the window would make {windows} audio windows (limit {MAX_AUDIO_WINDOWS}); use a longer --window or a shorter --duration"
        );
    }
    Ok(())
}

/// Which packed sample an external task runs on. The variant owns the spec so
/// the server can resolve the window under its handler lock and drop the lock
/// before sampling.
#[derive(Debug, Clone)]
pub(crate) enum ExternalInput {
    Frames(FrameSpec),
    Audio(AudioSpec),
}

/// Sample a window and adopt an analyzer-defined product. Returns its `a1-…`
/// address. The task names the capability the child advertised; nile only
/// checks the product is an `external` payload.
pub(crate) fn run_external(
    project_path: &Path,
    input: &ExternalInput,
    task: &Task,
    analyzer: &Analyzer,
) -> Result<String, SidecarError> {
    match input {
        ExternalInput::Frames(spec) => {
            run_task(project_path, SampleRequest::Frames(spec), task, analyzer)
        }
        ExternalInput::Audio(spec) => {
            run_task(project_path, SampleRequest::Audio(spec), task, analyzer)
        }
    }
}

/// Sample a frame window and adopt the analyzer's product. Returns its `a1-…`
/// address.
pub(crate) fn run_frames(
    project_path: &Path,
    spec: &FrameSpec,
    task: &Task,
    analyzer: &Analyzer,
) -> Result<String, SidecarError> {
    run_task(project_path, SampleRequest::Frames(spec), task, analyzer)
}

/// Sample an audio window and adopt the analyzer's product. Returns its `a1-…`
/// address.
pub(crate) fn run_audio(
    project_path: &Path,
    spec: &AudioSpec,
    window_samples: u64,
    analyzer: &Analyzer,
) -> Result<String, SidecarError> {
    // The sampler has its own caps; the window count is a product-shape limit
    // this host owns, so refuse it before ffmpeg spawns.
    check_audio_window_budget(spec.sample_count(), window_samples)
        .map_err(|error| SidecarError::BadRequest(error.to_string()))?;
    run_task(
        project_path,
        SampleRequest::Audio(spec),
        &Task::AudioLevels { window_samples },
        analyzer,
    )
}

/// The one sample → stage → child → store path. Both typed runs and an
/// external task go through it, so the cache key, staging directory and
/// adoption checks cannot drift between them.
fn run_task(
    project_path: &Path,
    request: SampleRequest<'_>,
    task: &Task,
    analyzer: &Analyzer,
) -> Result<String, SidecarError> {
    let cache = SampleCache::new(sample_cache_dir(project_path));
    let entry = match request {
        SampleRequest::Frames(spec) => {
            check_sample_budget(spec)?;
            cache.frames_entry(spec).map_err(sample_error)?.1
        }
        SampleRequest::Audio(spec) => cache.audio_entry(spec).map_err(sample_error)?.1,
    };
    let stage = StageDir::create(cache.root())?;
    let store = ProductStore::at(project_path);
    let hash = run_sidecar(request, &entry, &stage, &store, task, analyzer)?;
    validate_stored(&store, &hash)?;
    Ok(hash)
}

/// Whether a sidecar failure is the request's fault (a bad label, an
/// unsupported task, an over-cap window) rather than the host's. The server
/// maps the first to invalid params and the rest to internal.
pub(crate) fn is_request_error(error: &SidecarError) -> bool {
    match error {
        SidecarError::BadRequest(_)
        | SidecarError::Unsupported(_)
        | SidecarError::RequestTooLarge(_) => true,
        SidecarError::Analyzer { code, .. } => {
            matches!(code, ErrorCode::BadRequest | ErrorCode::Unsupported)
        }
        _ => false,
    }
}

/// A request-side sampling error is the caller's; a process or cache failure
/// is the host's. The sidecar's own [`SidecarError`] already makes that split
/// for analyzer replies, so the sampler folds into the same two buckets.
fn sample_error(error: SampleError) -> SidecarError {
    match &error {
        SampleError::MissingFile(_)
        | SampleError::InvalidSpec(_)
        | SampleError::TooLarge { .. }
        | SampleError::TooManyFrames { .. }
        | SampleError::TooManyIndices { .. }
        | SampleError::ShortIndex { .. }
        | SampleError::Empty { .. } => SidecarError::BadRequest(error.to_string()),
        SampleError::Spawn(_)
        | SampleError::Ffmpeg { .. }
        | SampleError::Ragged { .. }
        | SampleError::CacheIo { .. }
        | SampleError::CacheEncode(_) => SidecarError::Io(std::io::Error::other(error.to_string())),
    }
}

/// Re-read the adopted address: an `a1-` name with a broken payload is a
/// corrupt store, not a successful analysis.
fn validate_stored(store: &ProductStore, hash: &str) -> Result<(), SidecarError> {
    let product: AnalysisProduct = store
        .load(hash)
        .map_err(|error| SidecarError::Product(error.to_string()))?;
    product
        .validate()
        .map_err(|error| SidecarError::Product(error.to_string()))
}

/// `asset_duration - start`, refusing overflow instead of panicking on a
/// hand-typed extreme start. A non-integer probe duration and a huge start can
/// exceed `i64` while the exact difference is still meaningful.
fn resolve_duration(
    source: &AnalysisSource,
    start: Seconds,
    duration: Option<Seconds>,
) -> Result<Seconds> {
    let duration = match duration {
        Some(value) => value,
        None => {
            let asset_duration = source.duration.with_context(|| {
                format!(
                    "asset #{} has no probed duration; pass --duration",
                    source.id
                )
            })?;
            checked_sub(&asset_duration, &start).ok_or_else(|| anyhow::anyhow!(BAD_WINDOW))?
        }
    };
    if duration <= Seconds::from_integer(0) {
        bail!(BAD_WINDOW);
    }
    Ok(duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_start_is_refused_not_panicked() {
        // A non-integer probe duration: the unchecked subtraction
        // `i64::MAX/3 - i64::MAX` overflows `i64` in debug before it can be
        // compared with zero.
        let source = AnalysisSource {
            id: 1,
            path: "red.mp4".into(),
            duration: Some(Seconds::new(i64::MAX, 3)),
            fps: None,
            has_video: true,
            has_audio: true,
            audio_sample_rate: None,
            audio_channels: None,
        };
        let start = Seconds::from_integer(i64::MAX);
        let error = frame_spec(&source, Some(start), None, None, None, None).unwrap_err();
        assert!(error.to_string().contains("window ends"), "{error}");

        // The ordinary non-integer case still subtracts exactly.
        let source = AnalysisSource {
            duration: Some(Seconds::new(10, 3)),
            ..source
        };
        let spec = frame_spec(
            &source,
            Some(Seconds::new(1, 3)),
            None,
            Some(Seconds::from_integer(1)),
            None,
            None,
        )
        .unwrap();
        let FrameMode::Grid { duration, .. } = spec.mode else {
            panic!("a grid");
        };
        assert_eq!(duration, Seconds::from_integer(3));
    }

    #[test]
    fn labels_and_confidence_normalize_to_one_canonical_floor() {
        let labels = vec![
            "face".to_string(),
            " face ".to_string(),
            String::new(),
            "person".to_string(),
        ];
        assert_eq!(
            normalize_labels(&labels).unwrap(),
            ["face".to_string(), "person".to_string()]
        );
        assert!(normalize_labels(&["  ".to_string()]).is_err());
        assert_eq!(confidence_floor(None).unwrap(), 0);
        assert_eq!(confidence_floor(Some(0.5)).unwrap(), 500);
        assert_eq!(confidence_floor(Some(0.3334)).unwrap(), 333);
        assert!(confidence_floor(Some(1.5)).is_err());
        assert!(confidence_floor(Some(f64::NAN)).is_err());
    }

    #[test]
    fn sample_errors_split_request_from_host_failures() {
        for error in [
            SampleError::MissingFile("x".into()),
            SampleError::InvalidSpec("x".into()),
            SampleError::TooLarge {
                what: "x".into(),
                bytes: 1,
                limit: 0,
            },
            SampleError::TooManyFrames {
                frames: 1,
                limit: 0,
            },
            SampleError::TooManyIndices {
                frames: 1,
                limit: 0,
            },
            SampleError::ShortIndex {
                requested: 1,
                packed: 0,
                path: "x".into(),
            },
            SampleError::Empty {
                what: "frames",
                path: "x".into(),
            },
        ] {
            assert!(
                matches!(sample_error(error), SidecarError::BadRequest(_)),
                "a request-side sample error maps to bad_request"
            );
        }
        let status = std::process::Command::new("false").status().unwrap();
        assert!(matches!(
            sample_error(SampleError::Ffmpeg {
                status,
                message: "x".into()
            }),
            SidecarError::Io(_)
        ));
        assert!(matches!(
            sample_error(SampleError::Ragged { bytes: 1, unit: 2 }),
            SidecarError::Io(_)
        ));
        assert!(is_request_error(&SidecarError::BadRequest("x".into())));
        assert!(is_request_error(&SidecarError::Unsupported("x".into())));
        assert!(is_request_error(&SidecarError::RequestTooLarge("x".into())));
        assert!(is_request_error(&SidecarError::Analyzer {
            code: ErrorCode::BadRequest,
            message: "x".into()
        }));
        assert!(!is_request_error(&SidecarError::Io(std::io::Error::other(
            "x"
        ))));
        assert!(!is_request_error(&SidecarError::Analyzer {
            code: ErrorCode::Internal,
            message: "x".into()
        }));
    }

    #[test]
    fn audio_window_count_rounds_up_and_the_cap_names_the_shape() {
        assert_eq!(audio_window_count(0, 10), 0);
        assert_eq!(
            audio_window_count(9, 10),
            1,
            "a partial window still counts"
        );
        assert_eq!(audio_window_count(10, 10), 1);
        assert_eq!(audio_window_count(11, 10), 2);
        assert_eq!(audio_window_count(1, 0), 0, "no zero-sample window");

        assert!(check_audio_window_budget(MAX_AUDIO_WINDOWS, 1).is_ok());
        let error = check_audio_window_budget(MAX_AUDIO_WINDOWS + 1, 1)
            .unwrap_err()
            .to_string();
        assert!(error.contains("250001"), "{error}");
        assert!(error.contains("250000"), "{error}");
        assert!(error.contains("--window"), "{error}");
        assert!(error.contains("--duration"), "{error}");
    }
}
