//! Typed `analysis.*` calls on [`Client`].
//!
//! These methods are ordinary inherent methods on the same client; they live
//! in their own module so the core transport stays under its line budget.
//! Each one sends the catalog call and insists on the reply shape the method
//! promises, exactly like the helpers beside `add_transcript`.

use std::io::{BufRead, Write};

use nle_core::Seconds;

use crate::call::{AnalysisKind, AnalysisListReply, AnalysisRecord, Call, Reply};
use crate::error::ClientError;
use crate::replies::AnalysisHash;
use crate::transport::Client;

impl<R: BufRead, W: Write> Client<R, W> {
    /// Run an allowlisted analyzer's own task over one asset window
    /// (`analysis.run`).
    ///
    /// `input` is `frames` or `audio`; the other input's fields are refused by
    /// the server. `task` must be a name the analyzer advertises in its
    /// handshake, and `analyzer` is an allowlist key (never a path).
    #[allow(clippy::too_many_arguments)]
    pub fn analysis_run(
        &mut self,
        asset: u32,
        input: &str,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        fps: Option<Seconds>,
        width: Option<u32>,
        height: Option<u32>,
        sample_rate: Option<u32>,
        channels: Option<u16>,
        window: Option<Seconds>,
        task: &str,
        params: Option<serde_json::Value>,
        analyzer: &str,
    ) -> Result<AnalysisHash, ClientError> {
        match self.call(Call::AnalysisRun {
            asset,
            input: input.to_string(),
            start,
            duration,
            fps,
            width,
            height,
            sample_rate,
            channels,
            window,
            task: task.to_string(),
            params,
            analyzer: Some(analyzer.to_string()),
        })? {
            Reply::Analysis(hash) => Ok(hash),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Detect subjects in one asset window (`analysis.detect`).
    ///
    /// `analyzer` names a key from the server's `NILE_ANALYZER_ALLOW` (or
    /// `bundled`); a path is refused by the server.
    #[allow(clippy::too_many_arguments)]
    pub fn detect_subjects(
        &mut self,
        asset: u32,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        fps: Option<Seconds>,
        width: Option<u32>,
        height: Option<u32>,
        labels: Vec<String>,
        min_confidence: Option<f64>,
        analyzer: Option<String>,
    ) -> Result<AnalysisHash, ClientError> {
        match self.call(Call::AnalysisDetect {
            asset,
            start,
            duration,
            fps,
            width,
            height,
            labels,
            min_confidence,
            analyzer,
        })? {
            Reply::Analysis(hash) => Ok(hash),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Analyze one asset audio window (`analysis.audio`).
    #[allow(clippy::too_many_arguments)]
    pub fn analyze_audio(
        &mut self,
        asset: u32,
        start: Option<Seconds>,
        duration: Option<Seconds>,
        window: Option<Seconds>,
        sample_rate: Option<u32>,
        channels: Option<u16>,
        analyzer: Option<String>,
    ) -> Result<AnalysisHash, ClientError> {
        match self.call(Call::AnalysisAudio {
            asset,
            start,
            duration,
            window,
            sample_rate,
            channels,
            analyzer,
        })? {
            Reply::Analysis(hash) => Ok(hash),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// List stored transcripts and/or products (`analysis.list`).
    pub fn analysis_list(
        &mut self,
        kind: Option<AnalysisKind>,
    ) -> Result<AnalysisListReply, ClientError> {
        match self.call(Call::AnalysisList { kind })? {
            Reply::AnalysisList(list) => Ok(list),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }

    /// Read one stored transcript or product (`analysis.get`).
    pub fn analysis_get(&mut self, hash: impl Into<String>) -> Result<AnalysisRecord, ClientError> {
        match self.call(Call::AnalysisGet { hash: hash.into() })? {
            Reply::AnalysisRecord(record) => Ok(record),
            other => Err(ClientError::UnexpectedReply(other.kind())),
        }
    }
}
