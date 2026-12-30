use std::path::Path;

use nle_core::analysis::{AnalysisError, Transcript, Word};
use nle_core::{AudioSettings, AudioSource, ExportPreset, Fit, Seconds};
use nle_protocol::{
    AnalysisHash, AnnotationList, Event, Reply, RpcError, SequenceList, SequenceReply,
    SequenceSummary,
};
use nle_store::TranscriptStore;

use super::ServeHandler;

impl ServeHandler {
    pub(super) fn annotation_list(&self, sequence: Option<u32>) -> Result<Reply, RpcError> {
        let project = self.session.project();
        let sequence = sequence.unwrap_or_else(|| project.active_id());
        if project.sequence(sequence).is_none() {
            return Err(RpcError::invalid_params(format!(
                "sequence #{sequence} not found"
            )));
        }
        Ok(Reply::Annotations(AnnotationList::of(project, sequence)))
    }

    /// Evaluate a render report against the sequence's expectations. A read:
    /// no save, no revision bump, no history entry and no event. The seam's
    /// errors (missing/corrupt report, a sequence the report did not render,
    /// an unknown sequence) are the request's fault, not the server's.
    ///
    /// The path must be absolute (after `~` expansion): the server's cwd is
    /// its own, so a relative path would silently name a different file than
    /// the client meant.
    pub(super) fn annotation_check(
        &self,
        report: &Path,
        sequence: Option<u32>,
        ids: &[u32],
    ) -> Result<Reply, RpcError> {
        let report = crate::cmd::import::expand_tilde(report);
        if !report.is_absolute() {
            return Err(RpcError::invalid_params(
                "report path must be absolute (the server's cwd may differ from the client's)",
            ));
        }
        let checks = crate::cmd::check::check_with(
            self.session.project(),
            self.session.path(),
            &report,
            sequence,
            ids,
        )
        .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        Ok(Reply::Checks(checks))
    }

    /// Store a transcript in the project's analysis state and return its
    /// content address. Analysis state is beside the project, not in it: no
    /// save, revision bump, history entry or event.
    pub(super) fn analysis_add(&self, asset: u32, words: Vec<Word>) -> Result<Reply, RpcError> {
        let media = self.session.project().asset(asset).ok_or_else(|| {
            RpcError::invalid_params(format!("asset #{asset} is not in the media pool"))
        })?;
        let transcript = Transcript::new(asset, words);
        transcript
            .validate(media.probe.duration())
            .map_err(analysis_error)?;
        let hash = TranscriptStore::at(self.session.path())
            .import(&transcript)
            .map_err(analysis_error)?;
        Ok(Reply::Analysis(AnalysisHash { hash }))
    }

    pub(super) fn sequence_list(&self) -> Result<Reply, RpcError> {
        Ok(Reply::Sequences(SequenceList::of(self.session.project())))
    }

    /// Switch the edit scope. `active` is session state: the revision does
    /// not move, but the project file is written so a later CLI/TUI session
    /// opens on the same sequence. The adopted playhead is reported.
    pub(super) fn sequence_use(&mut self, id: u32) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        let before_id = self.session.project().active_id();
        let before = self.session.project().playhead;
        if let Err(e) = self.session.select_sequence(id) {
            return Err(RpcError::invalid_params(e.to_string()));
        }
        let after = self.session.project().playhead;
        if let Err(error) = self.save_project_or_poison() {
            // The call failed, so reads must keep reporting the sequence the
            // client was already editing. The server remains poisoned.
            let _ = self.session.select_sequence(before_id);
            return Err(error);
        }
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(self.session.project().active_sequence());
        self.events
            .push(Event::SequenceChanged { active, revision });
        if after != before {
            self.ownership.anchor_owner = self.ownership.client;
            self.events.push(Event::Playhead { at: after });
        }
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    /// Add an empty sequence. A model write: CAS, revision bump, save.
    pub(super) fn sequence_add(
        &mut self,
        base_revision: u64,
        name: &str,
        fps: Option<Seconds>,
        video: Option<nle_core::VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        let id = self
            .session
            .add_sequence_with_fit(name, fps, video, preset, fit)
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        self.save_or_poison(true, false)?;
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(
            self.session
                .project()
                .sequence(id)
                .expect("the sequence was just added"),
        );
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    // Mirrors the wire fields one-for-one; the dispatch is the boundary.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sequence_derive(
        &mut self,
        base_revision: u64,
        from: u32,
        name: &str,
        fps: Option<Seconds>,
        video: Option<nle_core::VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        let id = self
            .session
            .derive_sequence_with_fit(from, name, fps, video, preset, fit)
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        self.save_or_poison(true, false)?;
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(
            self.session
                .project()
                .sequence(id)
                .expect("the sequence was just derived"),
        );
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    /// Regenerate a derived sequence from its current source. A model write
    /// like `sequence.derive`: CAS, revision bump, save (`--force` discards
    /// the target's manual edits and resets its stack). Because the target's
    /// playhead may clamp into a shorter timeline, an active target reports a
    /// moved cursor too.
    pub(super) fn sequence_regenerate(
        &mut self,
        base_revision: u64,
        id: u32,
        force: bool,
        preset: Option<ExportPreset>,
        inherit: bool,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        let choice = match (preset, inherit) {
            (Some(_), true) => {
                return Err(RpcError::invalid_params(
                    "sequence.regenerate cannot set preset and inherit together",
                ));
            }
            (Some(preset), false) => Some(nle_core::PresetChoice::Pin(preset)),
            (None, true) => Some(nle_core::PresetChoice::Inherit),
            (None, false) => None,
        };
        let active = self.session.project().active_id();
        let before = self.session.project().playhead;
        let outcome = match choice {
            Some(choice) => self
                .session
                .regenerate_sequence_with_preset(id, force, Some(choice)),
            None => self.session.regenerate_sequence(id, force),
        };
        outcome.map_err(|e| RpcError::invalid_params(e.to_string()))?;
        self.save_or_poison(true, false)?;
        let revision = self.session.revision();
        let sequence = SequenceSummary::of(
            self.session
                .project()
                .sequence(id)
                .expect("the sequence was just regenerated"),
        );
        let after = self.session.project().playhead;
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        if id == active && after != before {
            self.ownership.anchor_owner = self.ownership.client;
            self.events.push(Event::Playhead { at: after });
        }
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    /// Set the active sequence's audio post. A model write: CAS, revision
    /// bump, save, and the same `sequence.changed` event as use/add.
    pub(super) fn sequence_audio(
        &mut self,
        base_revision: u64,
        audio: AudioSettings,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        match self.session.set_audio(audio) {
            Ok(_) => {}
            Err(error @ crate::session::SessionError::Edit(_)) => {
                return Err(RpcError::invalid_params(error.to_string()));
            }
            Err(error) => return Err(self.poison(error)),
        }
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(self.session.project().active_sequence());
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    /// Set one sequence's default export tier. A model write like
    /// `sequence.audio`, but the id is explicit, so a client can configure a
    /// deliverable without switching the edit scope.
    pub(super) fn sequence_preset(
        &mut self,
        base_revision: u64,
        id: u32,
        preset: Option<ExportPreset>,
        inherit: bool,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        match (preset, inherit) {
            (Some(_), true) => {
                return Err(RpcError::invalid_params(
                    "sequence.preset cannot set a preset and inherit together",
                ));
            }
            (None, false) => {
                return Err(RpcError::invalid_params(
                    "sequence.preset needs a preset or inherit",
                ));
            }
            (Some(preset), false) => self
                .session
                .set_export_preset(id, preset)
                .map_err(|e| RpcError::invalid_params(e.to_string()))?,
            (None, true) => self
                .session
                .inherit_export_preset(id)
                .map_err(|e| RpcError::invalid_params(e.to_string()))?,
        };
        self.save_or_poison(true, false)?;
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(
            self.session
                .project()
                .sequence(id)
                .expect("the sequence was just configured"),
        );
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    /// Set where a sequence's sound comes from. A model write like
    /// `sequence.fit`: CAS, revision bump, save.
    pub(super) fn sequence_audio_source(
        &mut self,
        base_revision: u64,
        id: u32,
        source: AudioSource,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        self.session
            .set_audio_source(id, source)
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        self.save_or_poison(true, false)?;
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(
            self.session
                .project()
                .sequence(id)
                .expect("the sequence was just configured"),
        );
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }

    /// Set a sequence's fit. A model write like `sequence.preset`: CAS,
    /// revision bump, save, both events.
    pub(super) fn sequence_fit(
        &mut self,
        base_revision: u64,
        id: u32,
        fit: Fit,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;
        self.session
            .set_fit(id, fit)
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        self.save_or_poison(true, false)?;
        let revision = self.session.revision();
        let active = self.session.project().active_id();
        let sequence = SequenceSummary::of(
            self.session
                .project()
                .sequence(id)
                .expect("the sequence was just configured"),
        );
        self.events.push(Event::ProjectChanged { revision });
        self.events
            .push(Event::SequenceChanged { active, revision });
        Ok(Reply::Sequence(SequenceReply {
            revision,
            active,
            sequence,
        }))
    }
}

/// Analysis input errors are the caller's; store failures are the server's.
/// The split matches `media.add`: a bad word is invalid params, a read-only or
/// corrupt analysis store is internal, not a request to rewrite the words.
pub(super) fn analysis_error(error: AnalysisError) -> RpcError {
    let message = error.to_string();
    match error {
        AnalysisError::Invalid(_) => RpcError::invalid_params(message),
        _ => RpcError::internal(message),
    }
}
