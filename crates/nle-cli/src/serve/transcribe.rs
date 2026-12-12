//! `transcribe` over the wire: resolve the project-side inputs under the
//! handler lock, then run the ASR/diarization sidecars outside it.
//!
//! The command body is shared with `nile transcribe`, so a wire request and
//! the CLI store the same words in the same content-addressed store. Like
//! `analysis.detect`/`analysis.run`, the Python child can take minutes; the
//! connection handler drops the shared lock before [`TranscribeJob::run`].

use std::path::{Path, PathBuf};

use nle_protocol::{Call, Reply, RpcError, TranscribeReply};

use crate::cmd::transcribe::{DEFAULT_MODEL, TranscribeArgs};

use super::ServeHandler;

/// One transcribe run resolved under the handler lock, ready to execute
/// without it. Everything it needs is owned.
pub(super) struct TranscribeJob {
    project_path: PathBuf,
    args: TranscribeArgs,
}

impl TranscribeJob {
    /// Run the sidecars and return the transcript address (and turns path).
    /// The request shape was validated under the lock; a child/cache failure
    /// here is the server's, not the caller's, so it maps to internal.
    pub(super) fn run(self) -> Result<Reply, RpcError> {
        let outcome = crate::cmd::transcribe::run_transcribe(&self.project_path, self.args)
            .map_err(|error| RpcError::internal(format!("transcribe: {error}")))?;
        Ok(Reply::Transcribe(TranscribeReply {
            transcript: outcome.transcript,
            turns: outcome.turns,
        }))
    }
}

impl ServeHandler {
    /// Turn a `transcribe` call into an owned job, or `None` for every other
    /// method. Asset/group/audio validation happens here, under the lock; the
    /// cache writes and child processes do not.
    pub(super) fn prepare_transcribe(
        &self,
        call: &Call,
    ) -> Result<Option<TranscribeJob>, RpcError> {
        let Call::Transcribe {
            asset,
            audio,
            audio_group,
            ranges,
            model,
            glossary,
            language,
            diarize,
            diarization_out,
            force,
        } = call
        else {
            return Ok(None);
        };
        let audio = audio.clone();
        let diarization_out = diarization_out.clone();
        if let Some(path) = &audio {
            require_absolute(path, "audio")?;
        }
        if let Some(path) = &diarization_out {
            require_absolute(path, "diarization_out")?;
        }
        let args = TranscribeArgs {
            asset: *asset,
            audio,
            audio_group: *audio_group,
            ranges: ranges.clone(),
            model: model.clone().unwrap_or_else(|| DEFAULT_MODEL.to_string()),
            glossary: glossary.clone(),
            language: language.clone(),
            diarize: *diarize,
            diarization_out,
            force: *force,
        };
        crate::cmd::transcribe::validate_transcribe(self.session.project(), &args)
            .map_err(|error| RpcError::invalid_params(error.to_string()))?;
        Ok(Some(TranscribeJob {
            project_path: self.session.path().to_path_buf(),
            args,
        }))
    }
}

fn require_absolute(path: &Path, field: &str) -> Result<(), RpcError> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err(RpcError::invalid_params(format!(
            "transcribe {field} must be absolute (the server's cwd may differ from the client's)"
        )))
    }
}
