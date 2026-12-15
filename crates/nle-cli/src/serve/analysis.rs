//! Analysis over the wire: the detector allowlist, non-blocking runs, and the
//! read-only store listing.
//!
//! Two rules shape this module:
//!
//! - **A request names an allowlist key, never a path.** The server reads
//!   `NILE_ANALYZER_ALLOW` once at startup; the local CLI's `--analyzer
//!   /abs/path` spelling stays local. This keeps a remote client from pointing
//!   the server at an arbitrary executable.
//! - **The detector child runs outside the handler lock.** [`ServeHandler`]
//!   is shared behind one `Arc<Mutex<…>>`; `prepare_analysis` resolves the
//!   asset and request into an owned [`AnalysisJob`], the caller drops the
//!   lock, and only then does sampling/the child run. A second connection's
//!   `project.show` is not stuck behind a slow detector.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use nle_core::analysis::{
    AnalysisError, ProductError, ProductStore, TranscriptStore, is_product_hash, is_transcript_hash,
};
use nle_ffmpeg::sampling::{AudioSpec, FrameSpec};
use nle_protocol::{
    AnalysisHash, AnalysisKind, AnalysisListReply, AnalysisRecord, AnalysisSummary, Call, Reply,
    RpcError,
};

use crate::analysis::{
    AnalysisSource, Analyzer, ExternalInput, SidecarError, Task, audio_spec, confidence_floor,
    frame_spec, is_request_error, normalize_labels, run_audio, run_external, run_frames,
};

use super::ServeHandler;

/// The env var that names the external analyzers a remote client may select.
/// A JSON object: `{ "face": "/abs/path/detector" }`.
pub(crate) const ANALYZER_ALLOW_ENV: &str = "NILE_ANALYZER_ALLOW";

/// The one always-allowed key: the analyzer compiled into this binary.
pub(crate) const BUNDLED_ANALYZER: &str = "bundled";

/// The server's startup-frozen analyzer allowlist.
#[derive(Debug, Clone, Default)]
pub(crate) struct AnalyzerAllowlist {
    entries: BTreeMap<String, PathBuf>,
}

impl AnalyzerAllowlist {
    /// Read [`ANALYZER_ALLOW_ENV`]. An absent variable is an empty list (the
    /// bundled analyzer is still allowed); malformed JSON or a relative
    /// executable path refuses server startup rather than silently disabling
    /// a configured detector.
    pub(crate) fn from_env() -> Result<Self> {
        match std::env::var_os(ANALYZER_ALLOW_ENV) {
            Some(raw) => {
                let raw = raw
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("{ANALYZER_ALLOW_ENV} is not valid UTF-8"))?;
                Self::parse(&raw)
            }
            None => Ok(Self::default()),
        }
    }

    /// Parse the JSON map. Split from [`Self::from_env`] so the refusal rules
    /// are unit-testable without mutating the process environment.
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        let entries: BTreeMap<String, PathBuf> = serde_json::from_str(raw).with_context(|| {
            format!("{ANALYZER_ALLOW_ENV} must be a JSON object of name → absolute path")
        })?;
        for (name, path) in &entries {
            if name.is_empty() {
                bail!("{ANALYZER_ALLOW_ENV} has an empty analyzer name");
            }
            if !path.is_absolute() {
                bail!(
                    "{ANALYZER_ALLOW_ENV} analyzer {name:?} must be an absolute path: {}",
                    path.display()
                );
            }
        }
        Ok(Self { entries })
    }

    /// Resolve a request's `analyzer` key. Absent and [`BUNDLED_ANALYZER`]
    /// mean the bundled child. A path-like value is refused even if it names a
    /// configured executable: the value is a key, not a path.
    pub(crate) fn resolve(&self, key: Option<&str>) -> Result<Analyzer, RpcError> {
        match key {
            None | Some(BUNDLED_ANALYZER) => Ok(Analyzer::Bundled),
            Some(key) if analyzer_key_is_path_like(key) => Err(RpcError::invalid_params(format!(
                "analyzer must name a key from {ANALYZER_ALLOW_ENV}, not a path: {key:?}"
            ))),
            Some(key) => self
                .entries
                .get(key)
                .cloned()
                .map(Analyzer::External)
                .ok_or_else(|| {
                    RpcError::invalid_params(format!(
                        "analyzer {key:?} is not in {ANALYZER_ALLOW_ENV}"
                    ))
                }),
        }
    }
}

/// A value with a path shape is a configuration leak attempt, not an unknown
/// key: say so explicitly.
fn analyzer_key_is_path_like(key: &str) -> bool {
    key.contains('/')
        || key.contains('\\')
        || key.starts_with('~')
        || key == "."
        || key == ".."
        || Path::new(key).is_absolute()
}

/// An analysis run resolved under the handler lock, ready to execute without
/// it. Everything needed is owned; the session/project is not borrowed.
pub(super) enum AnalysisJob {
    Detect {
        project_path: PathBuf,
        spec: FrameSpec,
        task: Task,
        analyzer: Analyzer,
    },
    Audio {
        project_path: PathBuf,
        spec: AudioSpec,
        window_samples: u64,
        analyzer: Analyzer,
    },
    /// An analyzer-defined task. `task` names the capability the child must
    /// advertise; nile stores the product without interpreting it.
    External {
        project_path: PathBuf,
        input: ExternalInput,
        task: Task,
        analyzer: Analyzer,
    },
}

impl AnalysisJob {
    /// Run sampling/detection and return the stored `a1-…` address. Called
    /// after the handler lock is released (socket mode) or directly (stdio,
    /// which has one connection by construction).
    pub(super) fn run(self) -> Result<Reply, RpcError> {
        let hash = match self {
            AnalysisJob::Detect {
                project_path,
                spec,
                task,
                analyzer,
            } => run_frames(&project_path, &spec, &task, &analyzer),
            AnalysisJob::Audio {
                project_path,
                spec,
                window_samples,
                analyzer,
            } => run_audio(&project_path, &spec, window_samples, &analyzer),
            AnalysisJob::External {
                project_path,
                input,
                task,
                analyzer,
            } => run_external(&project_path, &input, &task, &analyzer),
        }
        .map_err(analysis_run_error)?;
        Ok(Reply::Analysis(AnalysisHash { hash }))
    }
}

impl ServeHandler {
    /// Turn an `analysis.detect`/`analysis.audio` call into an owned job, or
    /// `None` for every other method. This is the only part that needs the
    /// handler lock: asset lookup, probe facts, allowlist resolution and the
    /// cheap request validation.
    pub(super) fn prepare_analysis(&self, call: &Call) -> Result<Option<AnalysisJob>, RpcError> {
        match call {
            Call::AnalysisDetect {
                asset,
                start,
                duration,
                fps,
                width,
                height,
                labels,
                min_confidence,
                analyzer,
            } => {
                let project = self.session.project();
                let media = project.asset(*asset).ok_or_else(|| {
                    RpcError::invalid_params(format!("asset #{asset} is not in the media pool"))
                })?;
                let source = AnalysisSource::from_asset(media, project.fps);
                let labels = normalize_labels(labels).map_err(params_error)?;
                let floor_milli = confidence_floor(*min_confidence).map_err(params_error)?;
                let spec = frame_spec(&source, *start, *duration, *fps, *width, *height)
                    .map_err(params_error)?;
                let analyzer = self.analyzers.resolve(analyzer.as_deref())?;
                Ok(Some(AnalysisJob::Detect {
                    project_path: self.session.path().to_path_buf(),
                    spec,
                    task: Task::SubjectBoxes {
                        labels,
                        floor_milli,
                    },
                    analyzer,
                }))
            }
            Call::AnalysisAudio {
                asset,
                start,
                duration,
                window,
                sample_rate,
                channels,
                analyzer,
            } => {
                let project = self.session.project();
                let media = project.asset(*asset).ok_or_else(|| {
                    RpcError::invalid_params(format!("asset #{asset} is not in the media pool"))
                })?;
                let source = AnalysisSource::from_asset(media, project.fps);
                let (spec, window_samples) =
                    audio_spec(&source, *start, *duration, *window, *sample_rate, *channels)
                        .map_err(params_error)?;
                let analyzer = self.analyzers.resolve(analyzer.as_deref())?;
                Ok(Some(AnalysisJob::Audio {
                    project_path: self.session.path().to_path_buf(),
                    spec,
                    window_samples,
                    analyzer,
                }))
            }
            Call::AnalysisRun {
                asset,
                input,
                start,
                duration,
                fps,
                width,
                height,
                sample_rate,
                channels,
                window,
                task,
                params,
                analyzer,
            } => {
                let project = self.session.project();
                let media = project.asset(*asset).ok_or_else(|| {
                    RpcError::invalid_params(format!("asset #{asset} is not in the media pool"))
                })?;
                let source = AnalysisSource::from_asset(media, project.fps);
                // The task is the analyzer's own capability, so no path and no
                // bundled child: a key in the startup allowlist names the
                // executable, and that child must advertise `task`.
                let key = analyzer.as_deref().ok_or_else(|| {
                    RpcError::invalid_params(format!(
                        "analysis.run needs an analyzer key from {ANALYZER_ALLOW_ENV}"
                    ))
                })?;
                if key == BUNDLED_ANALYZER {
                    return Err(RpcError::invalid_params(
                        "analysis.run needs an allowlisted external analyzer; the bundled child has no expert tasks",
                    ));
                }
                let analyzer = self.analyzers.resolve(Some(key))?;
                let name = task.trim();
                if name.is_empty() {
                    return Err(RpcError::invalid_params(
                        "analysis.run needs a task name the analyzer advertises",
                    ));
                }
                let (input, window_samples) = match input.as_str() {
                    "frames" => {
                        if sample_rate.is_some() || channels.is_some() || window.is_some() {
                            return Err(RpcError::invalid_params(
                                "a frames run takes start/duration/fps/width/height, not sample_rate/channels/window",
                            ));
                        }
                        let spec = frame_spec(&source, *start, *duration, *fps, *width, *height)
                            .map_err(params_error)?;
                        (ExternalInput::Frames(spec), None)
                    }
                    "audio" => {
                        if fps.is_some() || width.is_some() || height.is_some() {
                            return Err(RpcError::invalid_params(
                                "an audio run takes start/duration/sample_rate/channels/window, not fps/width/height",
                            ));
                        }
                        let (spec, window_samples) = audio_spec(
                            &source,
                            *start,
                            *duration,
                            *window,
                            *sample_rate,
                            *channels,
                        )
                        .map_err(params_error)?;
                        // An absent `window` means the caller has no normalized
                        // window in mind; sending the default would invent one.
                        (
                            ExternalInput::Audio(spec),
                            window.is_some().then_some(window_samples),
                        )
                    }
                    other => {
                        return Err(RpcError::invalid_params(format!(
                            "input must be \"frames\" or \"audio\", got {other:?}"
                        )));
                    }
                };
                let params = params.clone().unwrap_or_else(|| serde_json::json!({}));
                // The child control line is capped at 1 MiB; refuse an
                // oversized request as params instead of after sampling.
                if serde_json::to_vec(&params).is_ok_and(|bytes| bytes.len() > 1024 * 1024) {
                    return Err(RpcError::invalid_params(
                        "analysis.run params exceed the 1 MiB analyzer control-line limit",
                    ));
                }
                Ok(Some(AnalysisJob::External {
                    project_path: self.session.path().to_path_buf(),
                    input,
                    task: Task::External {
                        name: name.to_string(),
                        params,
                        window_samples,
                    },
                    analyzer,
                }))
            }
            _ => Ok(None),
        }
    }

    /// List stored transcripts and/or products. A read: no revision bump,
    /// save, history entry or event.
    pub(super) fn analysis_list(&self, kind: Option<AnalysisKind>) -> Result<Reply, RpcError> {
        let project_path = self.session.path();
        let mut items = Vec::new();
        if kind != Some(AnalysisKind::Product) {
            items.extend(
                TranscriptStore::at(project_path)
                    .list()
                    .map_err(transcript_read_error)?
                    .into_iter()
                    .map(AnalysisSummary::from),
            );
        }
        if kind != Some(AnalysisKind::Transcript) {
            items.extend(
                ProductStore::at(project_path)
                    .list()
                    .map_err(product_read_error)?
                    .into_iter()
                    .map(AnalysisSummary::from),
            );
        }
        Ok(Reply::AnalysisList(AnalysisListReply { items }))
    }

    /// Read one record by address. The prefix chooses the store, so a
    /// `t1-…`/`a1-…` typo is invalid params; an absent address is invalid
    /// params too (it is the request's address that is wrong), while a corrupt
    /// file is internal.
    pub(super) fn analysis_get(&self, hash: &str) -> Result<Reply, RpcError> {
        let project_path = self.session.path();
        let record = if is_transcript_hash(hash) {
            let transcript = TranscriptStore::at(project_path)
                .get(hash)
                .map_err(transcript_read_error)?;
            AnalysisRecord::Transcript {
                hash: hash.to_string(),
                transcript,
            }
        } else if is_product_hash(hash) {
            refuse_oversized_product(project_path, hash)?;
            let product = ProductStore::at(project_path)
                .get(hash)
                .map_err(product_read_error)?;
            AnalysisRecord::Product {
                hash: hash.to_string(),
                product: Box::new(product),
            }
        } else {
            return Err(RpcError::invalid_params(format!(
                "not a transcript or product hash: {hash:?}"
            )));
        };
        // One record travels in one JSON-RPC line; the client abandons a line
        // over 64 MiB. A product can be stored up to 256 MiB, so refuse an
        // unrepresentable read explicitly instead of killing the connection.
        let bytes = serde_json::to_vec(&record)
            .map_err(|error| RpcError::internal(format!("analysis record {hash}: {error}")))?;
        if !record_fits_one_line(bytes.len()) {
            return Err(too_large_for_wire(hash));
        }
        Ok(Reply::AnalysisRecord(record))
    }
}

/// The file is canonical JSON plus a newline, and the wire record adds a
/// wrapper around it, so a file over the wire cap can never fit. Checking
/// its size first keeps a single read from allocating hundreds of MiB before
/// the documented refusal.
fn refuse_oversized_product(project_path: &Path, hash: &str) -> Result<(), RpcError> {
    let Some(dir) = ProductStore::at(project_path).dir().map(Path::to_path_buf) else {
        return Ok(());
    };
    let Ok(meta) = std::fs::metadata(dir.join(hash)) else {
        return Ok(());
    };
    if meta.len() > MAX_ANALYSIS_RECORD_BYTES as u64 {
        return Err(too_large_for_wire(hash));
    }
    Ok(())
}

fn too_large_for_wire(hash: &str) -> RpcError {
    RpcError::internal(format!(
        "analysis record {hash} is too large for one wire line (limit {MAX_ANALYSIS_RECORD_BYTES} bytes); add a paginated read"
    ))
}

/// Leave room for the JSON-RPC envelope inside [`nle_protocol::MAX_LINE`].
const MAX_ANALYSIS_RECORD_BYTES: usize = 48 * 1024 * 1024;

/// The `analysis.get` payload cap, shared by the handler and its test.
fn record_fits_one_line(bytes: usize) -> bool {
    bytes <= MAX_ANALYSIS_RECORD_BYTES
}

fn params_error(error: anyhow::Error) -> RpcError {
    RpcError::invalid_params(error.to_string())
}

fn analysis_run_error(error: SidecarError) -> RpcError {
    if is_request_error(&error) {
        RpcError::invalid_params(error.to_string())
    } else {
        RpcError::internal(error.to_string())
    }
}

fn transcript_read_error(error: AnalysisError) -> RpcError {
    match error {
        // The address was valid but names nothing: the request is wrong.
        AnalysisError::NotFound(_) => RpcError::invalid_params(error.to_string()),
        // A stored record that no longer validates is the server's state,
        // not the caller's params.
        _ => RpcError::internal(error.to_string()),
    }
}

fn product_read_error(error: ProductError) -> RpcError {
    match error {
        ProductError::NotFound(_) => RpcError::invalid_params(error.to_string()),
        _ => RpcError::internal(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_parses_and_resolves_only_keys() {
        let dir = tempfile::tempdir().unwrap();
        let detector = dir.path().join("detector");
        let raw = serde_json::json!({ "face": detector }).to_string();
        let allow = AnalyzerAllowlist::parse(&raw).expect("parse");
        assert_eq!(allow.resolve(None).unwrap(), Analyzer::Bundled);
        assert_eq!(
            allow.resolve(Some(BUNDLED_ANALYZER)).unwrap(),
            Analyzer::Bundled
        );
        assert_eq!(
            allow.resolve(Some("face")).unwrap(),
            Analyzer::External(detector)
        );
        assert!(allow.resolve(Some("missing")).is_err());
        // A path is refused even though it names the same executable.
        assert!(allow.resolve(Some("/abs/detector")).is_err());
        assert!(allow.resolve(Some("./detector")).is_err());
    }

    #[test]
    fn a_bad_allowlist_refuses_startup() {
        for raw in [
            "not json",
            r#"["face"]"#,
            r#"{"": "/abs/detector"}"#,
            r#"{"face": "relative/detector"}"#,
        ] {
            assert!(AnalyzerAllowlist::parse(raw).is_err(), "{raw}");
        }
        assert!(AnalyzerAllowlist::parse("{}").is_ok());
    }
}

#[test]
#[allow(clippy::assertions_on_constants)]
fn an_analysis_record_leaves_wire_headroom() {
    assert!(record_fits_one_line(MAX_ANALYSIS_RECORD_BYTES));
    assert!(!record_fits_one_line(MAX_ANALYSIS_RECORD_BYTES + 1));
    assert!(
        MAX_ANALYSIS_RECORD_BYTES + 1024 <= nle_protocol::MAX_LINE,
        "the record cap plus the envelope must fit one wire line"
    );
}
