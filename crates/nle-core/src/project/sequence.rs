//! Sequences: the editable scopes, which one is active, and its playhead.
//!
//! `Project` derefs to its active sequence, so the rest of the model reads
//! `project.fps`/`project.timeline`/`project.playhead` without caring which
//! sequence is active. Allocation and selection stay here; the timeline
//! itself lives in `crate::timeline`.

use super::id::{next_id, take_id};
use super::{PROJECT_VERSION, Project, ProjectError, Sequence, SequenceOrigin, VideoSettings};
use crate::annotation::{Annotation, AnnotationKind};
use crate::jobs::ExportPreset;
use crate::time::{Seconds, grid_time, secs_f64};

impl Project {
    /// An empty project at the current [`PROJECT_VERSION`], holding one
    /// active empty sequence ("Sequence 1") and no media.
    pub fn new() -> Self {
        Self {
            version: PROJECT_VERSION,
            revision: 0,
            media: Vec::new(),
            groups: Vec::new(),
            annotations: Vec::new(),
            sequences: vec![Sequence::new(1, "Sequence 1")],
            active: 1,
        }
    }

    /// The id of the active sequence.
    pub fn active_id(&self) -> u32 {
        self.active
    }

    /// The active sequence. Panics only if the model is corrupt (the active
    /// id always names a stored sequence).
    pub fn active_sequence(&self) -> &Sequence {
        self.sequences
            .iter()
            .find(|sequence| sequence.id == self.active)
            .expect("active sequence")
    }

    /// The active sequence, mutably.
    pub fn active_sequence_mut(&mut self) -> &mut Sequence {
        self.sequences
            .iter_mut()
            .find(|sequence| sequence.id == self.active)
            .expect("active sequence")
    }

    /// The sequence with `id`, if any.
    pub fn sequence(&self, id: u32) -> Option<&Sequence> {
        self.sequences.iter().find(|sequence| sequence.id == id)
    }

    /// The sequence with `id`, mutably.
    pub fn sequence_mut(&mut self, id: u32) -> Option<&mut Sequence> {
        self.sequences.iter_mut().find(|sequence| sequence.id == id)
    }

    /// Make `id` the active sequence. Callers that own a per-sequence undo
    /// history must switch that too.
    pub fn select_sequence(&mut self, id: u32) -> Result<(), ProjectError> {
        if self.sequence(id).is_none() {
            return Err(ProjectError::SequenceNotFound(id));
        }
        self.active = id;
        Ok(())
    }

    /// Add an empty sequence and return its id. It does not become active.
    pub fn add_sequence(
        &mut self,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<u32, ProjectError> {
        self.add_sequence_with_preset(name, fps, video, None)
    }

    /// Add an empty sequence with an explicit default export tier. The plain
    /// [`add_sequence`](Self::add_sequence) spells the common "no choice" case
    /// as `None`, which resolves to balanced; `Option` keeps "picked balanced"
    /// and "left it alone" a single value here because the default is the same.
    pub fn add_sequence_with_preset(
        &mut self,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
    ) -> Result<u32, ProjectError> {
        let id = self.next_sequence_id()?;
        let mut sequence = Sequence::new(id, name);
        sequence.fps = fps;
        sequence.video = video;
        sequence.export_preset = preset.unwrap_or_default();
        self.sequences.push(sequence);
        Ok(id)
    }

    /// Copy a sequence's editable snapshot into a new sequence.
    ///
    /// This is deliberately a **snapshot**, not a live derivation: the source
    /// and the copy share the media pool but not their timelines or histories.
    /// `origin` records where it came from and any fps/video overrides, and
    /// `manual_edits` starts at zero so a later regeneration command can tell
    /// whether the copy diverged. Expectations are copied with fresh ids;
    /// notes/markers stay on the source. Settings, audio post and the export
    /// preset are copied. The new sequence is not made active.
    pub fn derive_sequence(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
    ) -> Result<u32, ProjectError> {
        self.derive_sequence_with_preset(from, name, fps, video, None)
    }

    /// Like [`derive_sequence`](Self::derive_sequence), with an export-tier
    /// override. `None` copies the source's preset, the snapshot contract;
    /// `Some` records the caller's choice.
    pub fn derive_sequence_with_preset(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
    ) -> Result<u32, ProjectError> {
        let source = self
            .sequence(from)
            .cloned()
            .ok_or(ProjectError::SequenceNotFound(from))?;
        let id = self.next_sequence_id()?;
        if fps.is_some_and(|fps| fps <= Seconds::from_integer(0)) {
            return Err(ProjectError::NonPositiveFps(id));
        }
        if video
            .as_ref()
            .is_some_and(|video| video.width == 0 || video.height == 0)
        {
            return Err(ProjectError::ZeroCanvas(id));
        }
        let mut spec = serde_json::json!({ "kind": "copy" });
        if let Some(fps) = fps {
            spec["fps"] = serde_json::json!(format!("{}/{}", fps.numer(), fps.denom()));
        }
        if let Some(video) = &video {
            spec["video"] = serde_json::to_value(video).expect("a finite VideoSettings serialises");
        }
        // Fresh expectation ids must be known before the sequence is pushed:
        // an exhausted annotation id space refuses the whole derive instead
        // of leaving a half-added sequence behind.
        let sources: Vec<Annotation> = self
            .annotations
            .iter()
            .filter(|annotation| {
                annotation.sequence == from
                    && matches!(annotation.kind, AnnotationKind::Expectation { .. })
            })
            .cloned()
            .collect();
        let mut expectations = Vec::with_capacity(sources.len());
        if !sources.is_empty() {
            let mut next_annotation = Some(self.next_annotation_id()?);
            for mut annotation in sources {
                annotation.id = take_id("annotation", &mut next_annotation)?;
                annotation.sequence = id;
                expectations.push(annotation);
            }
        }
        let mut sequence = Sequence::new(id, name);
        sequence.origin = SequenceOrigin::Derived { from, spec };
        sequence.fps = fps.or(source.fps);
        sequence.video = video.or(source.video);
        sequence.timeline = source.timeline;
        sequence.audio = source.audio;
        sequence.export_preset = preset.unwrap_or(source.export_preset);
        // Sequence::new already has manual_edits = 0 and playhead = 0: a
        // derived sequence starts at its own head, not the source's cursor.
        self.sequences.push(sequence);

        // Expectations are verification, not notes: a derived deliverable
        // must not check green-on-nothing. They were copied above with fresh
        // ids (their clip anchors are valid because the timeline is
        // identical); notes and markers remain scoped to the source.
        self.annotations.extend(expectations);
        Ok(id)
    }

    /// Set a sequence's default export tier. Returns `false` when it already
    /// had that tier, so a no-op cannot bump the revision or manual-edit count.
    pub fn set_export_preset(
        &mut self,
        id: u32,
        preset: ExportPreset,
    ) -> Result<bool, ProjectError> {
        let sequence = self
            .sequence_mut(id)
            .ok_or(ProjectError::SequenceNotFound(id))?;
        let changed = sequence.export_preset != preset;
        sequence.export_preset = preset;
        Ok(changed)
    }

    pub(crate) fn next_sequence_id(&self) -> Result<u32, ProjectError> {
        next_id(
            "sequence",
            self.sequences.iter().map(|sequence| sequence.id),
        )
    }

    /// Count one manual edit on the active sequence.
    pub(crate) fn bump_manual_edits(&mut self) {
        self.bump_manual_edits_on(self.active);
    }

    /// Count one manual edit on a named sequence (a settings write from a
    /// command that does not switch the active one).
    pub(crate) fn bump_manual_edits_on(&mut self, id: u32) {
        if let Some(sequence) = self.sequence_mut(id) {
            sequence.manual_edits = sequence.manual_edits.saturating_add(1);
        }
    }

    /// Bump the monotonic model revision. Crate-private: the mutation paths
    /// (`History`, `Document::rebuild`, `Document::set_sequence` and
    /// `Document::save`) own the rule.
    pub(crate) fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// The last representable playhead position: a timeline of `dur` spans
    /// `[0, dur)`, so its final frame is `dur - 1/fps` (0 on an empty one).
    pub fn last_frame(&self) -> Seconds {
        let end = self.timeline.end();
        let zero = Seconds::from_integer(0);
        let Some(fps) = self.fps.filter(|fps| *fps > zero) else {
            return end;
        };
        // `end - 1/fps` = (end.num * fps.num - end.den * fps.den) /
        // (end.den * fps.num), computed in i128. `Rational64` would
        // cross-multiply two i64s here and overflow: a debug panic, a silent
        // wrap in release. When the exact one-frame inset is not representable
        // — the frame is below the `Rational64` grid this timeline can encode,
        // e.g. `end - 1/i64::MAX` on a multi-second timeline — fall back to
        // `end`, the closest safe finite bound (never 0 for a non-empty
        // timeline, never a panic, never an f64 approximation).
        let num = i128::from(*end.numer()) * i128::from(*fps.numer())
            - i128::from(*end.denom()) * i128::from(*fps.denom());
        let den = i128::from(*end.denom()) * i128::from(*fps.numer());
        if num <= 0 {
            return zero;
        }
        match (i64::try_from(num), i64::try_from(den)) {
            (Ok(num), Ok(den)) => Seconds::new(num, den).max(zero),
            _ => end,
        }
    }

    /// Move the stored playhead to `at`: snapped onto the frame grid and
    /// clamped into the timeline. Returns where it landed, in seconds.
    pub fn set_playhead(&mut self, at: f64) -> f64 {
        let grid = grid_time(self.fps.as_ref(), at);
        let landed = grid.clamp(Seconds::from_integer(0), self.last_frame());
        self.playhead = landed;
        secs_f64(&landed)
    }
}
