use std::path::PathBuf;

use nle_core::{AudioSettings, ExportPreset, Fit, VideoSettings, frame_of, secs_f64};

use super::{Backend, Session, SessionError};

impl Session {
    /// Add a batch of files as one undo step.
    pub fn add_assets(
        &mut self,
        assets: Vec<(PathBuf, nle_core::media::RawProbe)>,
        playhead: i64,
    ) -> Result<Vec<u32>, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => Ok(document.add_assets(assets, playhead)?),
            Backend::Remote(remote) => {
                let paths: Vec<PathBuf> = assets.iter().map(|(path, _)| path.clone()).collect();
                let _ = playhead;
                let revision = remote.revision;
                let media = remote
                    .call(|client| client.add_media(revision, paths))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote.revision = media.revision;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(media.assets.iter().map(|asset| asset.id).collect())
            }
        }
    }

    /// Add an empty sequence with an explicit fit.
    pub fn add_sequence_with_fit(
        &mut self,
        name: impl Into<String>,
        fps: Option<nle_core::Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<u32, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document
                .add_sequence_with_fit(name, fps, video, preset, fit)
                .map_err(Into::into),
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| {
                        client.add_sequence_with_settings(
                            revision,
                            name,
                            nle_protocol::SequenceSettings {
                                fps,
                                video,
                                canvas: None,
                                preset,
                                fit,
                            },
                        )
                    })
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(reply.sequence.id)
            }
        }
    }

    /// Copy a sequence snapshot with an explicit fit.
    pub fn derive_sequence_with_fit(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<nle_core::Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<u32, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document
                .derive_sequence_with_fit(from, name, fps, video, preset, fit)
                .map_err(Into::into),
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| {
                        client.derive_sequence_with_settings(
                            revision,
                            from,
                            name,
                            nle_protocol::SequenceSettings {
                                fps,
                                video,
                                canvas: None,
                                preset,
                                fit,
                            },
                        )
                    })
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(reply.sequence.id)
            }
        }
    }

    /// Regenerate a derived sequence from its current source. Direct sessions
    /// change the in-memory document and reset the target's stack; the caller
    /// saves through its usual guarded path. Remote sessions use the
    /// `sequence.regenerate` CAS write.
    pub fn regenerate_sequence(&mut self, id: u32, force: bool) -> Result<String, SessionError> {
        self.regenerate_sequence_with_preset(id, force, None)
    }

    /// Like [`regenerate_sequence`](Self::regenerate_sequence), with the
    /// one-time pin/inherit choice carried to the server.
    pub fn regenerate_sequence_with_preset(
        &mut self,
        id: u32,
        force: bool,
        preset: Option<nle_core::PresetChoice>,
    ) -> Result<String, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document
                .regenerate_sequence_with_preset(id, force, preset)
                .map_err(Into::into),
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| {
                        client.regenerate_sequence_with_preset(revision, id, force, preset)
                    })
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(format!(
                    "sequence #{} {} regenerated from its source",
                    reply.sequence.id, reply.sequence.name
                ))
            }
        }
    }

    /// Set the active sequence's audio-post settings. Direct sessions record
    /// the change in the document/history and save both sidecars; remote
    /// sessions send the typed call and re-fetch the server's state. The
    /// shared playhead is the undo anchor, so undo/redo land where they were.
    pub fn set_audio(&mut self, audio: AudioSettings) -> Result<String, SessionError> {
        let (desc, before_project, before_histories, before_stamps) = match &mut self.backend {
            Backend::Direct { document, .. } => {
                let before_project = document.project().clone();
                let before_histories = document.histories().clone();
                let playhead = frame_of(document.fps.as_ref(), secs_f64(&document.playhead));
                let desc = match document.set_audio(audio, playhead) {
                    Ok(desc) => desc,
                    Err(error) => {
                        *document =
                            nle_core::Document::with_histories(before_project, before_histories);
                        return Err(error.into());
                    }
                };
                (
                    desc,
                    before_project,
                    before_histories,
                    (self.project_stamp, self.history_stamp),
                )
            }
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| client.set_audio(revision, audio))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                return Ok(format!("sequence audio {}", reply.sequence.audio.summary()));
            }
        };
        // Through the checked save so the stamps re-baseline and a later
        // `save_if` does not read our own write as foreign. A save failure
        // restores the in-memory document/stack and stamps, like
        // `Document::save`'s clone-then-adopt rollback.
        if let Err(error) = self.save_if(true, false) {
            if let Backend::Direct { document, .. } = &mut self.backend {
                *document = nle_core::Document::with_histories(before_project, before_histories);
            }
            (self.project_stamp, self.history_stamp) = before_stamps;
            return Err(error);
        }
        Ok(desc)
    }
    /// Set one sequence's default export tier. Direct sessions only update
    /// the in-memory document: the caller saves through its own guarded path,
    /// so a foreign write is still detected before this change is persisted.
    /// Remote sessions use the `sequence.preset` CAS write. Not an undo entry.
    pub fn set_export_preset(
        &mut self,
        id: u32,
        preset: ExportPreset,
    ) -> Result<String, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => {
                document.set_export_preset(id, preset).map_err(Into::into)
            }
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| client.set_preset(revision, id, preset))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(format!(
                    "sequence #{} {} export preset {}",
                    reply.sequence.id,
                    reply.sequence.name,
                    reply.sequence.preset.label()
                ))
            }
        }
    }

    /// Drop a derived sequence's explicit tier and inherit the source's.
    /// Direct sessions only update the in-memory document (the caller saves
    /// through its guarded path); remote sessions use `sequence.preset` with
    /// `inherit`.
    pub fn inherit_export_preset(&mut self, id: u32) -> Result<String, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => {
                document.inherit_export_preset(id).map_err(Into::into)
            }
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| client.inherit_preset(revision, id))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(format!(
                    "sequence #{} {} export preset inherited ({})",
                    reply.sequence.id,
                    reply.sequence.name,
                    reply.sequence.preset.label()
                ))
            }
        }
    }

    /// Set where one sequence's sound comes from.
    pub fn set_audio_source(
        &mut self,
        id: u32,
        source: nle_core::AudioSource,
    ) -> Result<String, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => {
                document.set_audio_source(id, source).map_err(Into::into)
            }
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| client.set_audio_source(revision, id, source))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(format!(
                    "sequence #{} {} audio source {}",
                    reply.sequence.id,
                    reply.sequence.name,
                    reply.sequence.audio_source.label()
                ))
            }
        }
    }

    /// Set one sequence's fit.
    pub fn set_fit(&mut self, id: u32, fit: Fit) -> Result<String, SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.set_fit(id, fit).map_err(Into::into),
            Backend::Remote(remote) => {
                let revision = remote.revision;
                let reply = remote
                    .call(|client| client.set_fit(revision, id, fit))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                Ok(format!(
                    "sequence #{} {} fit {}",
                    reply.sequence.id,
                    reply.sequence.name,
                    reply.sequence.fit.label()
                ))
            }
        }
    }

    pub fn select_sequence(&mut self, id: u32) -> Result<(), SessionError> {
        match &mut self.backend {
            Backend::Direct { document, .. } => document.select_sequence(id).map_err(Into::into),
            Backend::Remote(remote) => {
                remote
                    .call(|client| client.use_sequence(id))
                    .map_err(|e| SessionError::Remote(e.to_string()))?;
                remote
                    .refresh()
                    .map_err(|e| SessionError::Remote(e.to_string()))
            }
        }
    }
}
