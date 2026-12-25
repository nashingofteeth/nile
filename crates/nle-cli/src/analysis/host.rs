//! The sidecar host: sample budget, staging, process conversation,
//! product validation/adoption, and the analysis cache.

use super::wire::{
    Analyze, AnalyzeOk, Hello, HelloOk, InputRef, Limits, Shutdown, ShutdownOk, expect_ok,
    read_response, wire_request, wire_task, write_control,
};
use super::*;

// ------------------------------------------------------------ host: the CLI

/// The analysis sample cache inside a project's state folder, mirroring
/// `proxy::proxy_cache_dir`: `.nile/<project-id>/cache/analysis`.
pub(crate) fn sample_cache_dir(project_path: &Path) -> PathBuf {
    nle_store::state::cache_dir(project_path).join("analysis")
}

/// Prune this project's packed samples and stale per-run staging directories.
///
/// A staging directory is named `<pid>-<seq>` and only ever holds a child's
/// throwaway output. [`StageDir`] removes its own run, but a killed host leaves
/// one behind; this sweep is the only other remover. `analysis/products/` is
/// state, not cache (`cache/analysis` and `analysis/` are siblings), so it is
/// never reached from here.
pub(crate) fn prune(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<crate::proxy::PruneReport, crate::proxy::ProxyError> {
    let dir = sample_cache_dir(project_path);
    let now = SystemTime::now();
    let mut report = crate::proxy::prune_at(&dir, max_age, now, dry_run)?;
    prune_staging(&dir.join("staging"), max_age, now, dry_run, &mut report)?;
    Ok(report)
}

/// Sweep `staging/<pid>-<seq>/` directories older than `max_age`. Only that
/// exact shape is a candidate: a name a future caller puts there is not ours.
fn prune_staging(
    staging: &Path,
    max_age: Duration,
    now: SystemTime,
    dry_run: bool,
    report: &mut crate::proxy::PruneReport,
) -> Result<(), crate::proxy::ProxyError> {
    let entries = match std::fs::read_dir(staging) {
        Ok(entries) => entries,
        // No staging directory yet is not an error: nothing to prune.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_stage_name(name) {
            continue;
        }
        // `symlink_metadata`: a link named like a stage must not be followed.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.file_type().is_dir() {
            continue;
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        let bytes = dir_size(&entry.path());
        if age <= max_age {
            report.kept += 1;
            report.kept_bytes += bytes;
            continue;
        }
        if !dry_run && std::fs::remove_dir_all(entry.path()).is_err() {
            report.failed += 1;
            continue;
        }
        report.removed += 1;
        report.bytes += bytes;
    }
    Ok(())
}

/// `<pid>-<seq>`, exactly what [`StageDir::create`] makes: two non-empty
/// decimal numbers and one hyphen.
pub(super) fn is_stage_name(name: &str) -> bool {
    let Some((pid, seq)) = name.split_once('-') else {
        return false;
    };
    !pid.is_empty()
        && !seq.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && seq.bytes().all(|b| b.is_ascii_digit())
}

/// Bytes a staging directory occupies. Plain files only, and never through a
/// symlink: a link is not this run's output.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            meta.file_type().is_file().then_some(meta.len())
        })
        .sum()
}

/// Refuse a sample whose packed payload cannot fit the host's memory budget.
///
/// This is deliberately checked before
/// [`nle_ffmpeg::sampling::SampleCache::frames`]: the sampler
/// should not spawn ffmpeg for a request we are about to refuse.
pub(crate) fn check_sample_budget(spec: &FrameSpec) -> Result<(), SidecarError> {
    let stride = (spec.width as u64)
        .checked_mul(spec.height as u64)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| SidecarError::RequestTooLarge("geometry overflows".to_string()))?;
    let frames = spec.frame_count();
    let bytes = frames
        .checked_mul(stride)
        .ok_or_else(|| SidecarError::RequestTooLarge("the sample length overflows".to_string()))?;
    if frames == 0 || bytes == 0 {
        return Err(SidecarError::BadRequest(
            "the window is shorter than one frame at this fps".to_string(),
        ));
    }
    if bytes > MAX_SAMPLE_BUDGET {
        return Err(SidecarError::RequestTooLarge(format!(
            "{frames} frames at {}×{} need {bytes} bytes (limit {MAX_SAMPLE_BUDGET})",
            spec.width, spec.height
        )));
    }
    Ok(())
}

/// A staging directory for one run, removed when it goes out of scope.
///
/// The `Drop` guard is what makes failure paths leave nothing behind: the
/// child only ever writes here and the host moves the one validated product
/// out before the directory disappears.
pub(crate) struct StageDir {
    path: PathBuf,
}

/// Separates staging directories created by this process.
static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

impl StageDir {
    /// Create `cache/analysis/staging/<pid>-<seq>/`.
    pub(crate) fn create(cache_root: &Path) -> Result<Self, SidecarError> {
        let cache_root = std::path::absolute(cache_root)?;
        let staging = cache_root.join("staging");
        std::fs::create_dir_all(&staging)?;
        let pid = std::process::id();
        for _ in 0..16 {
            let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = staging.join(format!("{pid}-{seq}"));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(SidecarError::Protocol(
            "could not create a fresh staging directory".to_string(),
        ))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Sample the window, run the analyzer on the packed sample, and adopt the
/// resulting product. Returns the `a1-…` address.
pub(crate) fn run_sidecar(
    request: SampleRequest<'_>,
    entry: &SampleEntry,
    stage: &StageDir,
    store: &ProductStore,
    task: &Task,
    analyzer: &Analyzer,
) -> Result<String, SidecarError> {
    let mut command = match analyzer {
        Analyzer::Bundled => {
            let exe = std::path::absolute(std::env::current_exe()?)?;
            let mut command = Command::new(exe);
            command.arg("analysis-analyzer");
            command
        }
        Analyzer::External(path) => {
            if !path.is_absolute() {
                return Err(SidecarError::BadRequest(format!(
                    "analyzer path is relative: {}",
                    path.display()
                )));
            }
            Command::new(path)
        }
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let outcome = converse(&mut child, request, entry, stage.path(), store, task);
    if outcome.is_err() {
        // A protocol failure can leave the child waiting for another line.
        let _ = child.kill();
    }
    let status = child.wait()?;
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    match outcome {
        Ok(hash) if status.success() => Ok(hash),
        Ok(_) => Err(SidecarError::Protocol(format!(
            "analyzer exited with {status}{}",
            if stderr.is_empty() {
                String::new()
            } else {
                format!(": {}", stderr.trim())
            }
        ))),
        Err(error) => Err(error),
    }
}

fn converse(
    child: &mut Child,
    request: SampleRequest<'_>,
    entry: &SampleEntry,
    stage: &Path,
    store: &ProductStore,
    task: &Task,
) -> Result<String, SidecarError> {
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| SidecarError::Protocol("analyzer has no stdin".to_string()))?;
    let mut stdout = BufReader::new(
        child
            .stdout
            .take()
            .ok_or_else(|| SidecarError::Protocol("analyzer has no stdout".to_string()))?,
    );

    write_control(
        &mut stdin,
        &Hello {
            id: 1,
            method: "hello",
            protocol: PROTOCOL,
        },
    )?;
    let hello: HelloOk = expect_ok(read_response(&mut stdout)?, 1)?;
    if hello.protocol != PROTOCOL {
        return Err(SidecarError::Protocol(format!(
            "analyzer speaks protocol {} (host speaks {PROTOCOL})",
            hello.protocol
        )));
    }
    if hello.analyzer.name.is_empty() || hello.analyzer.version == 0 {
        return Err(SidecarError::Protocol(
            "analyzer hello has no identity".to_string(),
        ));
    }
    if !hello
        .tasks
        .iter()
        .any(|name| name.as_str() == task.wire_name())
    {
        return Err(SidecarError::Unsupported(format!(
            "analyzer does not advertise {} (tasks: {})",
            task.wire_name(),
            hello.tasks.join(", ")
        )));
    }

    let data = wire_path(entry.data_path())?;
    let meta = wire_path(entry.meta_path())?;
    let stage_wire = wire_path(stage)?;
    let request_wire = wire_request(request);
    write_control(
        &mut stdin,
        &Analyze {
            id: 2,
            method: "analyze",
            input: InputRef {
                kind: request.kind(),
                sample: entry.key(),
                data: &data,
                meta: &meta,
            },
            request: request_wire,
            task: wire_task(task),
            stage: &stage_wire,
            limits: Limits {
                max_product_bytes: DEFAULT_MAX_PRODUCT_BYTES,
            },
        },
    )?;
    let ok: AnalyzeOk = expect_ok(read_response(&mut stdout)?, 2)?;
    let hash = adopt_product(store, entry, stage, &ok, request, task)?;

    write_control(
        &mut stdin,
        &Shutdown {
            id: 3,
            method: "shutdown",
        },
    )?;
    let bye: ShutdownOk = expect_ok(read_response(&mut stdout)?, 3)?;
    if !bye.shutdown {
        return Err(SidecarError::Protocol(
            "analyzer did not acknowledge shutdown".to_string(),
        ));
    }
    Ok(hash)
}

/// Validate the one staged product, then move it into the store.
fn adopt_product(
    store: &ProductStore,
    entry: &SampleEntry,
    stage: &Path,
    ok: &AnalyzeOk,
    request: SampleRequest<'_>,
    task: &Task,
) -> Result<String, SidecarError> {
    if !is_product_hash(&ok.hash) {
        return Err(SidecarError::Product(format!(
            "not a product hash: {:?}",
            ok.hash
        )));
    }
    if !plain_file_name(&ok.stage) {
        return Err(SidecarError::Product(format!(
            "the analyzer named more than one plain file: {:?}",
            ok.stage
        )));
    }
    let staged = stage.join(&ok.stage);
    if staged.parent() != Some(stage) {
        return Err(SidecarError::Product(
            "the staged product escapes its staging directory".to_string(),
        ));
    }
    let meta = std::fs::symlink_metadata(&staged)?;
    if !meta.file_type().is_file() {
        return Err(SidecarError::Product(
            "the staged product is not a regular file".to_string(),
        ));
    }
    if meta.len() > DEFAULT_MAX_PRODUCT_BYTES {
        return Err(SidecarError::Product(format!(
            "the staged product is {} bytes (limit {DEFAULT_MAX_PRODUCT_BYTES})",
            meta.len()
        )));
    }
    let raw = std::fs::read(&staged)?;
    let product: AnalysisProduct = serde_json::from_slice(&raw)
        .map_err(|error| SidecarError::Product(format!("product json: {error}")))?;
    product
        .validate()
        .map_err(|error| SidecarError::Product(error.to_string()))?;

    // The address is content, not a name: check the analyzer's report against
    // the bytes it actually wrote.
    let actual = product.hash();
    if actual != ok.hash {
        return Err(SidecarError::Product(format!(
            "the analyzer reported {} but its bytes hash to {actual}",
            ok.hash
        )));
    }
    let mut canonical = product.canonical_bytes();
    canonical.push(b'\n');
    if raw != canonical && raw != product.canonical_bytes() {
        return Err(SidecarError::Product(
            "the staged product is not canonical JSON".to_string(),
        ));
    }

    // The product must describe the sample the host asked for, not another
    // cache entry the child happened to find.
    if product.sample.version != entry.version()
        || product.sample.key != entry.key()
        || product.sample.params != entry.params()
    {
        return Err(SidecarError::Product(
            "the product names a different sample".to_string(),
        ));
    }
    let meta_bytes = std::fs::read(entry.meta_path())?;
    let sample_meta: SampleMeta = serde_json::from_slice(&meta_bytes)
        .map_err(|error| SidecarError::Product(format!("sample metadata: {error}")))?;
    require_result_shape(&product, &sample_meta.data, request, task)?;
    let recorded = &product.sample.source;
    if recorded.source != sample_meta.source
        || recorded.source_arg != sample_meta.source_arg
        || recorded.source_size != sample_meta.source_size
        || recorded.source_mtime_secs != sample_meta.source_mtime_secs
        || recorded.source_mtime_nanos != sample_meta.source_mtime_nanos
    {
        return Err(SidecarError::Product(
            "the product records a different source signature".to_string(),
        ));
    }

    store
        .adopt(&product, &staged, &ok.hash)
        .map_err(|error| SidecarError::Product(error.to_string()))
}

/// Metadata, not the product, says how many frames/samples were packed. A
/// result with a different length, a grid that disagrees with the request, or
/// audio windows that do not cover the packed payload is a truncated/padded
/// analysis, never a "shorter sample": refuse it before the store sees it.
pub(super) fn require_result_shape(
    product: &AnalysisProduct,
    data: &SampleData,
    request: SampleRequest<'_>,
    task: &Task,
) -> Result<(), SidecarError> {
    match request {
        SampleRequest::Frames(spec) => require_frame_result(product, data, spec, task),
        SampleRequest::Audio(spec) => require_audio_result(product, data, spec, task),
    }
}

fn require_frame_result(
    product: &AnalysisProduct,
    data: &SampleData,
    spec: &FrameSpec,
    task: &Task,
) -> Result<(), SidecarError> {
    let SampleData::Frames {
        width,
        height,
        frames,
        ..
    } = data
    else {
        return Err(SidecarError::Product(
            "the analyzer needs a frame sample".to_string(),
        ));
    };
    match (task, &product.result) {
        (Task::MeanLuma, ProductResult::MeanLuma { luma_milli }) => {
            if luma_milli.len() as u64 != *frames {
                return Err(SidecarError::Product(format!(
                    "the product has {} frame results but the sample packed {frames}",
                    luma_milli.len()
                )));
            }
        }
        (
            Task::SubjectBoxes {
                labels,
                floor_milli,
            },
            ProductResult::SubjectBoxes {
                grid,
                labels: declared,
                floor_milli: product_floor,
                frames: boxes,
            },
        ) => {
            let FrameMode::Grid { start, fps, .. } = &spec.mode else {
                return Err(SidecarError::Unsupported(
                    "subject boxes need a grid sample".to_string(),
                ));
            };
            if grid.start != *start
                || grid.fps != *fps
                || grid.width != *width
                || grid.height != *height
            {
                return Err(SidecarError::Product(
                    "the product's grid disagrees with the sample".to_string(),
                ));
            }
            if declared != labels {
                return Err(SidecarError::Product(format!(
                    "the product declares labels {declared:?}, request names {labels:?}"
                )));
            }
            if product_floor != floor_milli {
                return Err(SidecarError::Product(format!(
                    "the product retains confidence {product_floor}, request names {floor_milli}"
                )));
            }
            if boxes.len() as u64 != *frames {
                return Err(SidecarError::Product(format!(
                    "the product has {} frame boxes but the sample packed {frames}",
                    boxes.len()
                )));
            }
            for (position, frame) in boxes.iter().enumerate() {
                if frame.index != position as u64 {
                    return Err(SidecarError::Product(format!(
                        "frame {position} records index {}",
                        frame.index
                    )));
                }
            }
        }
        // An external payload is opaque: the host checks only that the child
        // answered the task it was asked (never that a typed result arrived),
        // and the product schema/payload bounds do the rest.
        (Task::External { .. }, ProductResult::External { .. }) => {}
        (_, other) => {
            return Err(SidecarError::Product(format!(
                "the analyzer returned {} for {}",
                product_kind(other),
                task.wire_name()
            )));
        }
    }
    Ok(())
}

/// Cross-check the audio product against the packed sample metadata: rate,
/// channels, window length, and that its windows tile the whole payload. The
/// sample's own count is authoritative, never the product's claim.
pub(super) fn require_audio_result(
    product: &AnalysisProduct,
    data: &SampleData,
    spec: &AudioSpec,
    task: &Task,
) -> Result<(), SidecarError> {
    let SampleData::Audio {
        sample_rate,
        channels,
        samples,
    } = data
    else {
        return Err(SidecarError::Product(
            "the analyzer needs an audio sample".to_string(),
        ));
    };
    // An external payload is opaque: only the task family is checked.
    if matches!(task, Task::External { .. }) {
        return match &product.result {
            ProductResult::External { .. } => Ok(()),
            other => Err(SidecarError::Product(format!(
                "the analyzer returned {} for {}",
                product_kind(other),
                task.wire_name()
            ))),
        };
    }
    let (
        Task::AudioLevels {
            window_samples: requested_window,
        },
        ProductResult::AudioLevels {
            start,
            sample_rate: product_rate,
            channels: product_channels,
            window_samples: product_window,
            windows,
        },
    ) = (task, &product.result)
    else {
        return Err(SidecarError::Product(format!(
            "the analyzer returned {} for {}",
            product_kind(&product.result),
            task.wire_name()
        )));
    };
    if *product_rate != *sample_rate || *product_channels != *channels {
        return Err(SidecarError::Product(format!(
            "the product is {product_rate} Hz × {product_channels} ch, the sample is {sample_rate} Hz × {channels} ch"
        )));
    }
    if *start != spec.start {
        return Err(SidecarError::Product(
            "the product's window starts at a different source time".to_string(),
        ));
    }
    if *product_window != *requested_window {
        return Err(SidecarError::Product(format!(
            "the product uses {product_window}-sample windows, the request names {requested_window}"
        )));
    }
    if windows.is_empty() {
        return Err(SidecarError::Product(
            "the product has no audio windows".to_string(),
        ));
    }
    let mut covered = 0_u64;
    for (position, window) in windows.iter().enumerate() {
        if window.start != covered {
            return Err(SidecarError::Product(format!(
                "audio window {position} starts at sample {} but the previous one ended at {covered}",
                window.start
            )));
        }
        if window.samples == 0 || window.samples > *product_window {
            return Err(SidecarError::Product(format!(
                "audio window {position} covers {} samples (window length {product_window})",
                window.samples
            )));
        }
        if position + 1 != windows.len() && window.samples != *product_window {
            return Err(SidecarError::Product(format!(
                "audio window {position} is short but not last"
            )));
        }
        covered = covered.checked_add(window.samples).ok_or_else(|| {
            SidecarError::Product("the audio window coverage overflows".to_string())
        })?;
    }
    if covered != *samples {
        return Err(SidecarError::Product(format!(
            "the product covers {covered} samples but the sample packed {samples}"
        )));
    }
    Ok(())
}

fn product_kind(result: &ProductResult) -> &'static str {
    match result {
        ProductResult::MeanLuma { .. } => "mean_luma",
        ProductResult::SubjectBoxes { .. } => "subject_boxes",
        ProductResult::AudioLevels { .. } => "audio_levels",
        ProductResult::External { .. } => "external",
    }
}

fn is_product_hash(hash: &str) -> bool {
    nle_core::analysis::is_product_hash(hash)
}

/// One plain path component: no separator, no absolute path, no `.`/`..`.
pub(super) fn plain_file_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
}

/// Make a cache path absolute before it goes on the wire: the child's cwd is
/// not necessarily the client's, and the analyzer refuses relative paths.
fn wire_path(path: &Path) -> Result<String, SidecarError> {
    let absolute = std::path::absolute(path)?;
    absolute
        .into_os_string()
        .into_string()
        .map_err(|_| SidecarError::BadRequest(format!("path is not UTF-8: {}", path.display())))
}

pub(super) fn rational(value: &Seconds) -> String {
    format!("{}/{}", value.numer(), value.denom())
}
