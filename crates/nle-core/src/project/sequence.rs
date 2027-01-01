//! Sequences: the editable scopes, which one is active, and its playhead.
//!
//! `Project` derefs to its active sequence, so the rest of the model reads
//! `project.fps`/`project.timeline`/`project.playhead` without caring which
//! sequence is active. Allocation and selection stay here; the timeline
//! itself lives in `crate::timeline`.

use super::id::{next_id, take_id};
use super::{
    AudioSource, Fit, PROJECT_VERSION, Project, ProjectError, Sequence, SequenceOrigin,
    VideoSettings, check_sequence_fps,
};
use crate::annotation::{Annotation, AnnotationKind};
use crate::jobs::ExportPreset;
use crate::time::{Seconds, grid_time, parse_rate, secs_f64};
use crate::timeline::{Segment, Timeline, TrackKind};

/// A caller's explicit choice for a derived sequence's export tier.
///
/// The derive spec records only a pinned tier; [`PresetChoice::Inherit`] is
/// the absence of the `preset` key, so the next regeneration follows the
/// source's current tier. Keeping the choice typed (instead of a bare
/// `Option`) makes "leave the recorded choice alone" a separate `None` at
/// the call site and stops `--inherit` from collapsing into "no change".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetChoice {
    /// Record this tier in the derive spec.
    Pin(ExportPreset),
    /// Remove the pin and follow the source's tier.
    Inherit,
}

/// A sequence's stored playhead, clamped to its own `[0, last_frame]` range.
///
/// The project JSON keeps the field as `Seconds` (v29 compatibility), but all
/// new writes go through this type so a cursor can never escape the sequence
/// it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceCursor(Seconds);

impl SequenceCursor {
    /// Clamp `at` into `[0, last_frame]` for this sequence.
    pub fn clamped(at: Seconds, last_frame: Seconds) -> Self {
        Self(at.clamp(Seconds::from_integer(0), last_frame))
    }

    /// The stored exact position.
    pub fn get(self) -> Seconds {
        self.0
    }

    /// Whether this cursor lies in `[0, last_frame]`.
    pub fn in_bounds(self, last_frame: Seconds) -> bool {
        self.0 >= Seconds::from_integer(0) && self.0 <= last_frame
    }
}

impl Sequence {
    /// The last representable playhead position on this sequence: a timeline
    /// of `dur` spans `[0, dur)`, so its final frame is `dur - 1/fps` (0 on an
    /// empty one). The sequence-scoped twin of [`Project::last_frame`], used
    /// when a write targets a sequence that is not active.
    pub fn last_frame(&self) -> Seconds {
        last_frame_of(&self.timeline, self.fps)
    }

    /// Read this sequence's typed cursor, clamped to `[0, last_frame]`.
    pub fn cursor(&self) -> SequenceCursor {
        SequenceCursor::clamped(self.playhead, self.last_frame())
    }

    /// Clamp and write this sequence's cursor, returning where it landed.
    pub fn set_cursor(&mut self, at: Seconds) -> SequenceCursor {
        let cursor = SequenceCursor::clamped(at, self.last_frame());
        self.playhead = cursor.get();
        cursor
    }
}

/// `dur - 1/fps`, with the exact-rational edge cases documented on
/// [`Project::last_frame`]. A rate-less timeline has a whole-second grid, so
/// its bound is the last whole second strictly before `dur` (never `dur`).
fn last_frame_of(timeline: &Timeline, fps: Option<Seconds>) -> Seconds {
    let end = timeline.end();
    let zero = Seconds::from_integer(0);
    let Some(fps) = fps.filter(|fps| *fps > zero) else {
        let whole = end.to_integer();
        let below = if end == Seconds::from_integer(whole) {
            whole - 1
        } else {
            whole
        };
        return Seconds::from_integer(below.max(0));
    };
    // `end - 1/fps` = (end.num * fps.num - end.den * fps.den) /
    // (end.den * fps.num), computed in i128. `Rational64` would
    // cross-multiply two i64s here and overflow: a debug panic, a silent
    // wrap in release. Reduce in i128 first so a representable result that
    // only overflowed its unreduced cross-products still lands exactly.
    let mut num = i128::from(*end.numer()) * i128::from(*fps.numer())
        - i128::from(*end.denom()) * i128::from(*fps.denom());
    let mut den = i128::from(*end.denom()) * i128::from(*fps.numer());
    if num <= 0 {
        return zero;
    }
    let gcd = {
        let (mut a, mut b) = (num, den);
        while b != 0 {
            let r = a % b;
            a = b;
            b = r;
        }
        a
    };
    num /= gcd;
    den /= gcd;
    if let (Ok(num), Ok(den)) = (i64::try_from(num), i64::try_from(den)) {
        return Seconds::new(num, den).max(zero);
    }
    // A frame below the `Rational64` grid (e.g. `end - 1/i64::MAX` on a
    // multi-second timeline) has no exact representation. Pick the greatest
    // representable rational strictly below `end` (both numerator and
    // denominator <= i64::MAX) instead of falling back to the exclusive
    // `end`. Stern-Brocot neighbours L=a/b < end < R=c/d with determinant 1:
    // any fraction between them has numerator >= a+c and denominator >= b+d,
    // so when the mediant exceeds either bound, L is the best lower bound.
    let limit = i128::from(i64::MAX);
    let n = i128::from(*end.numer());
    let d = i128::from(*end.denom());
    let (mut a, mut b, mut c, mut delta) = (0i128, 1i128, 1i128, 0i128);
    loop {
        let (np, nq) = (a + c, b + delta);
        if np > limit || nq > limit {
            break;
        }
        let lhs = np * d;
        let rhs = n * nq;
        if lhs == rhs {
            // Exact hit: move the upper bound onto end, then approach from
            // below for the strict predecessor.
            c = np;
            delta = nq;
        } else if lhs < rhs {
            let num = n * b - a * d;
            let den = c * d - n * delta;
            let mut k = if den == 0 {
                // The upper bound is exactly `end`; keep approaching it from
                // below while both coordinates stay inside the grid.
                limit
            } else {
                (num - 1) / den
            };
            if c > 0 {
                k = k.min((limit - a) / c);
            }
            if delta > 0 {
                k = k.min((limit - b) / delta);
            }
            if k == 0 {
                break;
            }
            a += k * c;
            b += k * delta;
        } else {
            let num = c * d - n * delta;
            let den = n * b - a * d;
            let mut k = num / den;
            if a > 0 {
                k = k.min((limit - c) / a);
            }
            if b > 0 {
                k = k.min((limit - delta) / b);
            }
            if k == 0 {
                break;
            }
            c += k * a;
            delta += k * b;
        }
    }
    match (i64::try_from(a), i64::try_from(b)) {
        (Ok(num), Ok(den)) if b > 0 => Seconds::new(num, den).max(zero),
        _ => zero,
    }
}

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

    /// Sequences sorted by display name (case-insensitive, id tie-break).
    /// Sorting is presentation only: ids remain the stable identity.
    pub fn sequences_by_name(&self) -> Vec<&Sequence> {
        let mut sequences: Vec<&Sequence> = self.sequences.iter().collect();
        sequences.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        sequences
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

    /// Adopt the rate and canvas of material inserted into the active
    /// sequence when it has none. Only a clip on a video track whose pooled
    /// asset reports a video rate/size can define them; an existing setting
    /// is never overwritten, and a gap, an audio-track insert, or an asset
    /// without a probed value leaves it `None` (or its old value). The rate
    /// stays the exact rational from the probe.
    ///
    /// Called by the paste action **before** planning the insert, so the
    /// batch, `History::apply`'s clamp and the recorded snapshot all share the
    /// adopted grid; a failed edit restores the old settings. A probed rate
    /// that fails `check_sequence_fps` is refused before any field changes.
    pub(crate) fn adopt_inserted_format(
        &mut self,
        track: usize,
        segments: &[Segment],
    ) -> Result<bool, ProjectError> {
        if self.timeline.track(track).map(|track| track.kind) != Some(TrackKind::Video) {
            return Ok(false);
        }
        let mut changed = false;
        if self.fps.is_none() {
            let fps = segments.iter().find_map(|segment| match segment {
                Segment::Clip(clip) => self.asset(clip.asset).and_then(|asset| asset.fps()),
                Segment::Gap(_)
                | Segment::Transition(_)
                | Segment::Text(_)
                | Segment::Adjustment(_)
                | Segment::Sequence(_) => None,
            });
            if let Some(fps) = fps {
                check_sequence_fps(self.active_id(), fps)?;
                self.fps = Some(fps);
                changed = true;
            }
        }
        if self.video.is_none() {
            let size = segments.iter().find_map(|segment| match segment {
                Segment::Clip(clip) => self.asset(clip.asset).and_then(|asset| asset.video_size()),
                Segment::Gap(_)
                | Segment::Transition(_)
                | Segment::Text(_)
                | Segment::Adjustment(_)
                | Segment::Sequence(_) => None,
            });
            if let Some((width, height)) = size {
                self.video = Some(VideoSettings { width, height });
                changed = true;
            }
        }
        Ok(changed)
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
        self.add_sequence_with_fit(name, fps, video, preset, None)
    }

    /// Add an empty sequence with an explicit default export tier and fit.
    pub fn add_sequence_with_fit(
        &mut self,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<u32, ProjectError> {
        let id = self.next_sequence_id()?;
        if let Some(fps) = fps {
            check_sequence_fps(id, fps)?;
        }
        let mut sequence = Sequence::new(id, name);
        sequence.fps = fps;
        sequence.video = video;
        sequence.export_preset = preset.unwrap_or_default();
        sequence.fit = fit.unwrap_or_default();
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
        self.derive_sequence_with_fit(from, name, fps, video, preset, None)
    }

    /// Like [`derive_sequence_with_preset`](Self::derive_sequence_with_preset),
    /// with a fit override. `None` copies the source's fit; `Some` records the
    /// caller's choice in the derive spec so regeneration keeps it.
    pub fn derive_sequence_with_fit(
        &mut self,
        from: u32,
        name: impl Into<String>,
        fps: Option<Seconds>,
        video: Option<VideoSettings>,
        preset: Option<ExportPreset>,
        fit: Option<Fit>,
    ) -> Result<u32, ProjectError> {
        let source = self
            .sequence(from)
            .cloned()
            .ok_or(ProjectError::SequenceNotFound(from))?;
        let id = self.next_sequence_id()?;
        if let Some(fps) = fps {
            check_sequence_fps(id, fps)?;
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
        if let Some(preset) = preset {
            spec["preset"] = serde_json::to_value(preset).expect("an ExportPreset serialises");
        }
        if let Some(fit) = fit {
            spec["fit"] = serde_json::to_value(fit).expect("a Fit serialises");
        }
        // Fresh expectation ids must be known before the sequence is pushed:
        // an exhausted annotation id space refuses the whole derive instead
        // of leaving a half-added sequence behind.
        let expectations = self.copied_expectations(from, id)?;
        let mut sequence = Sequence::new(id, name);
        sequence.origin = SequenceOrigin::Derived { from, spec };
        sequence.fps = fps.or(source.fps);
        sequence.video = video.or(source.video);
        sequence.timeline = source.timeline;
        sequence.audio = source.audio;
        sequence.audio_source = source.audio_source;
        sequence.export_preset = preset.unwrap_or(source.export_preset);
        sequence.fit = fit.unwrap_or(source.fit);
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

    /// Regenerate a derived sequence from its **current** source.
    ///
    /// The target must be [`SequenceOrigin::Derived`]; the source's timeline,
    /// fps, canvas, audio post and default preset are copied over it, then the
    /// derive spec's explicit `fps`/`video`/`preset` overrides are reapplied
    /// (an absent override means "copy the source as it is now"). The target
    /// keeps its id, name and active flag; its playhead is kept but clamped
    /// into the new timeline.
    ///
    /// A derived sequence with manual edits refuses unless `force` is set,
    /// so the caller must opt into discarding them. Regeneration is a
    /// whole-sequence write, never an undo entry: the caller resets the
    /// target's stack.
    ///
    /// **Annotations:** regeneration replaces every target annotation with a
    /// fresh copy of the source's expectations. Target notes and markers are
    /// dropped — a timeline-anchored one can name a clip the source no longer
    /// has — so a caller that wants them keeps them on the source. (The
    /// simpler contract beats a partial, anchor-dependent keep rule.)
    pub fn regenerate_sequence(&mut self, id: u32, force: bool) -> Result<String, ProjectError> {
        self.regenerate_sequence_with_preset(id, force, None)
    }

    /// Like [`regenerate_sequence`](Self::regenerate_sequence), with a
    /// one-time choice that re-pins or clears the spec's `preset` key in the
    /// same write. `None` keeps whatever the spec already records, so a plain
    /// regeneration still follows an inherited tier and honours a pin.
    pub fn regenerate_sequence_with_preset(
        &mut self,
        id: u32,
        force: bool,
        preset: Option<PresetChoice>,
    ) -> Result<String, ProjectError> {
        let (project, desc) = self.regenerated(id, force, preset)?;
        *self = project;
        Ok(desc)
    }

    /// Build the regenerated project separately so every refusal happens
    /// before `self` changes. `regenerate_sequence` swaps it in only on
    /// success; a failed spec parse, id exhaustion or validation leaves the
    /// original byte-for-byte intact in memory.
    fn regenerated(
        &self,
        id: u32,
        force: bool,
        preset_choice: Option<PresetChoice>,
    ) -> Result<(Project, String), ProjectError> {
        let target = self
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?;
        let SequenceOrigin::Derived { from, spec } = target.origin.clone() else {
            return Err(ProjectError::SequenceNotDerived(id));
        };
        let manual_edits = target.manual_edits;
        if manual_edits > 0 && !force {
            return Err(ProjectError::SequenceHasManualEdits(id, manual_edits));
        }
        let source = self
            .sequence(from)
            .cloned()
            .ok_or(ProjectError::SequenceNotFound(from))?;
        let DeriveOverrides {
            fps,
            video,
            preset,
            fit,
            audio_source,
        } = derive_overrides(id, &spec)?;
        // Apply the caller's one-time choice to the spec that the candidate
        // project will carry. `None` leaves the recorded choice alone; a pin
        // or a clear is persisted by this same write, which is how a legacy
        // copy is repaired once.
        let mut spec = spec;
        let preset = match preset_choice {
            Some(PresetChoice::Pin(tier)) => {
                spec.as_object_mut()
                    .ok_or_else(|| {
                        ProjectError::SequenceSpec(id, "the spec is not a JSON object".to_string())
                    })?
                    .insert(
                        "preset".to_string(),
                        serde_json::to_value(tier).expect("an ExportPreset serialises"),
                    );
                Some(tier)
            }
            Some(PresetChoice::Inherit) => {
                spec.as_object_mut()
                    .ok_or_else(|| {
                        ProjectError::SequenceSpec(id, "the spec is not a JSON object".to_string())
                    })?
                    .remove("preset");
                None
            }
            None => preset,
        };
        if let Some(fps) = fps {
            check_sequence_fps(id, fps)?;
        }
        if video
            .as_ref()
            .is_some_and(|video| video.width == 0 || video.height == 0)
        {
            return Err(ProjectError::ZeroCanvas(id));
        }
        // Fresh ids first: an exhausted annotation space refuses before the
        // candidate project is touched.
        let expectations = self.copied_expectations(from, id)?;
        let refreshed = expectations.len();

        let mut next = self.clone();
        let target = next.sequence_mut(id).expect("the target was checked above");
        target.origin = SequenceOrigin::Derived { from, spec };
        target.timeline = source.timeline;
        target.fps = fps.or(source.fps);
        target.video = video.or(source.video);
        target.audio = source.audio;
        target.export_preset = preset.unwrap_or(source.export_preset);
        target.fit = fit.unwrap_or(source.fit);
        target.audio_source = audio_source.unwrap_or(source.audio_source);
        target.manual_edits = 0;
        target.playhead = target.playhead.min(target.last_frame());
        let name = target.name.clone();
        next.replace_annotations(id, expectations);
        next.validate()?;

        let mut desc = format!("sequence #{id} {name} regenerated from #{from}");
        if force && manual_edits > 0 {
            desc.push_str(&format!(
                " (forced: {manual_edits} manual edit(s) discarded)"
            ));
        }
        desc.push_str(&format!(" · {refreshed} expectation(s) refreshed"));
        Ok((next, desc))
    }

    /// Clone `from`'s expectation annotations onto `sequence`, with fresh ids.
    ///
    /// Every id is allocated before the caller mutates anything, so an
    /// exhausted annotation id space refuses the whole operation instead of
    /// leaving a partial copy behind.
    fn copied_expectations(
        &self,
        from: u32,
        sequence: u32,
    ) -> Result<Vec<Annotation>, ProjectError> {
        let sources: Vec<Annotation> = self
            .annotations
            .iter()
            .filter(|annotation| {
                annotation.sequence == from
                    && matches!(annotation.kind, AnnotationKind::Expectation { .. })
            })
            .cloned()
            .collect();
        let mut next_annotation = if sources.is_empty() {
            None
        } else {
            Some(self.next_annotation_id()?)
        };
        let mut copied = Vec::with_capacity(sources.len());
        for mut annotation in sources {
            annotation.id = take_id("annotation", &mut next_annotation)?;
            annotation.sequence = sequence;
            copied.push(annotation);
        }
        Ok(copied)
    }

    /// Set a sequence's fit. Returns `false` when it already had it, so a
    /// no-op cannot bump the revision or manual-edit count. On a derived
    /// sequence the fit is pinned in the origin spec, so regeneration keeps
    /// it instead of following the source; a same-value set still pins it.
    pub fn set_fit(&mut self, id: u32, fit: Fit) -> Result<bool, ProjectError> {
        let sequence = self
            .sequence_mut(id)
            .ok_or(ProjectError::SequenceNotFound(id))?;
        let changed = sequence.fit != fit;
        if let SequenceOrigin::Derived { spec, .. } = &mut sequence.origin {
            let object = spec.as_object_mut().ok_or_else(|| {
                ProjectError::SequenceSpec(id, "the spec is not a JSON object".to_string())
            })?;
            object.insert(
                "fit".to_string(),
                serde_json::to_value(fit).expect("a Fit serialises"),
            );
        }
        sequence.fit = fit;
        Ok(changed)
    }

    /// Set where a sequence's sound comes from. Returns `false` when it
    /// already had that source, so a no-op cannot bump the revision; a
    /// derived sequence still pins the value in its origin spec.
    pub fn set_audio_source(&mut self, id: u32, source: AudioSource) -> Result<bool, ProjectError> {
        let sequence = self
            .sequence_mut(id)
            .ok_or(ProjectError::SequenceNotFound(id))?;
        let changed = sequence.audio_source != source;
        if let SequenceOrigin::Derived { spec, .. } = &mut sequence.origin {
            // Regeneration reads the spec, so a front-end edit must be
            // recorded there too, not just in the live field. Record it even
            // when the value is unchanged: setting the inherited value is how
            // a caller pins it against a later source change.
            if !spec.is_object() {
                return Err(ProjectError::SequenceSpec(
                    id,
                    "the spec is not a JSON object".to_string(),
                ));
            }
            spec["audio_source"] = serde_json::json!(source.label());
        }
        sequence.audio_source = source;
        Ok(changed)
    }

    /// Set a sequence's default export tier. Returns `false` when it already
    /// had that tier, so a no-op cannot bump the revision or manual-edit
    /// count. On a derived sequence the tier is also pinned in the origin
    /// spec, so the next regeneration keeps it instead of following the
    /// source; a same-value set still writes that pin (like
    /// [`set_audio_source`](Self::set_audio_source)).
    pub fn set_export_preset(
        &mut self,
        id: u32,
        preset: ExportPreset,
    ) -> Result<bool, ProjectError> {
        let sequence = self
            .sequence_mut(id)
            .ok_or(ProjectError::SequenceNotFound(id))?;
        let changed = sequence.export_preset != preset;
        if let SequenceOrigin::Derived { spec, .. } = &mut sequence.origin {
            let object = spec.as_object_mut().ok_or_else(|| {
                ProjectError::SequenceSpec(id, "the spec is not a JSON object".to_string())
            })?;
            object.insert(
                "preset".to_string(),
                serde_json::to_value(preset).expect("an ExportPreset serialises"),
            );
        }
        sequence.export_preset = preset;
        Ok(changed)
    }

    /// Drop a derived sequence's explicit export tier and follow its
    /// source's current one. A root sequence has no source to inherit from,
    /// so it refuses; a repeat on a derived sequence is a no-op. The live
    /// tier moves to the source's tier in the same write, so the next export
    /// and regeneration agree.
    pub fn inherit_export_preset(&mut self, id: u32) -> Result<bool, ProjectError> {
        let target = self
            .sequence(id)
            .ok_or(ProjectError::SequenceNotFound(id))?;
        let from = match &target.origin {
            SequenceOrigin::Derived { from, .. } => *from,
            SequenceOrigin::Root => return Err(ProjectError::SequenceNotDerived(id)),
        };
        let source_tier = self
            .sequence(from)
            .ok_or(ProjectError::SequenceNotFound(from))?
            .export_preset;
        let sequence = self
            .sequence_mut(id)
            .expect("the sequence was looked up above");
        let had_pin = match &mut sequence.origin {
            SequenceOrigin::Derived { spec, .. } => spec
                .as_object_mut()
                .ok_or_else(|| {
                    ProjectError::SequenceSpec(id, "the spec is not a JSON object".to_string())
                })?
                .remove("preset")
                .is_some(),
            SequenceOrigin::Root => unreachable!("checked as derived above"),
        };
        let changed = had_pin || sequence.export_preset != source_tier;
        sequence.export_preset = source_tier;
        Ok(changed)
    }

    pub(crate) fn next_sequence_id(&self) -> Result<u32, ProjectError> {
        next_id(
            "sequence",
            self.sequences.iter().map(|sequence| sequence.id),
        )
    }

    /// Count one manual edit on a named sequence. Every sequence-scoped
    /// `Change` goes through `History::push_change`, which calls this with the
    /// change's own id; the settings write (`set_export_preset`) calls it
    /// directly because it records no undo entry.
    pub(crate) fn bump_manual_edits_on(&mut self, id: u32) {
        if let Some(sequence) = self.sequence_mut(id) {
            sequence.manual_edits = sequence.manual_edits.saturating_add(1);
        }
    }

    /// Bump the monotonic model revision. The mutation paths (`History`,
    /// `Document::rebuild`, `Document::set_sequence` and the store's
    /// `Document::save`) own the rule.
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// The last representable playhead position: a timeline of `dur` spans
    /// `[0, dur)`, so its final frame is `dur - 1/fps` (0 on an empty one).
    /// Without a frame rate the grid is whole seconds, so the bound is the
    /// last whole second before `dur` — never `dur` itself.
    pub fn last_frame(&self) -> Seconds {
        self.active_sequence().last_frame()
    }

    /// Move the stored playhead to `at`: snapped onto the frame grid and
    /// clamped into the timeline. Returns where it landed, in seconds.
    pub fn set_playhead(&mut self, at: f64) -> f64 {
        let grid = grid_time(self.fps.as_ref(), at);
        let landed = SequenceCursor::clamped(grid, self.last_frame());
        self.active_sequence_mut().set_cursor(landed.get());
        secs_f64(&landed.get())
    }
}

/// Typed overrides read from a `SequenceOrigin::Derived` spec. A named struct
/// keeps `derive_overrides`'s signature readable and clippy-quiet; the tuple
/// it replaces was three bare `Option`s with no field names.
struct DeriveOverrides {
    fps: Option<Seconds>,
    video: Option<VideoSettings>,
    preset: Option<ExportPreset>,
    fit: Option<Fit>,
    audio_source: Option<AudioSource>,
}

/// Read a derive spec's explicit overrides.
///
/// The spec is a JSON value (project v20 keeps its shape compatible), so a
/// hand-edited `nile.json` can put anything there. Parse it into the typed
/// model here instead of downcasting at each use: an unreadable spec is a
/// typed [`ProjectError::SequenceSpec`], never a panic or a silently ignored
/// override.
fn derive_overrides(id: u32, spec: &serde_json::Value) -> Result<DeriveOverrides, ProjectError> {
    let spec = spec.as_object().ok_or_else(|| {
        ProjectError::SequenceSpec(id, "the spec is not a JSON object".to_string())
    })?;
    // A key this code does not read is a typo or a newer file, not something
    // to ignore: ignoring `"presett"` would silently drop the caller's choice.
    const KNOWN: [&str; 6] = ["kind", "fps", "video", "preset", "fit", "audio_source"];
    if let Some(key) = spec.keys().find(|key| !KNOWN.contains(&key.as_str())) {
        return Err(ProjectError::SequenceSpec(
            id,
            format!("unknown derive key {key:?}"),
        ));
    }
    if let Some(kind) = spec.get("kind") {
        let kind = kind
            .as_str()
            .ok_or_else(|| ProjectError::SequenceSpec(id, "kind is not a string".to_string()))?;
        if kind != "copy" {
            return Err(ProjectError::SequenceSpec(
                id,
                format!("unknown derive kind {kind:?}"),
            ));
        }
    }
    let fps = spec
        .get("fps")
        .map(|value| {
            let text = value
                .as_str()
                .ok_or_else(|| ProjectError::SequenceSpec(id, "fps is not a string".to_string()))?;
            parse_rate(text)
                .ok_or_else(|| ProjectError::SequenceSpec(id, format!("invalid fps {text:?}")))
        })
        .transpose()?;
    let video: Option<VideoSettings> = spec
        .get("video")
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|e| ProjectError::SequenceSpec(id, format!("invalid video: {e}")))
        })
        .transpose()?;
    let preset: Option<ExportPreset> = spec
        .get("preset")
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|e| ProjectError::SequenceSpec(id, format!("invalid preset: {e}")))
        })
        .transpose()?;
    let fit: Option<Fit> = spec
        .get("fit")
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|e| ProjectError::SequenceSpec(id, format!("invalid fit: {e}")))
        })
        .transpose()?;
    let audio_source: Option<AudioSource> = spec
        .get("audio_source")
        .map(|value| {
            serde_json::from_value(value.clone())
                .map_err(|e| ProjectError::SequenceSpec(id, format!("invalid audio source: {e}")))
        })
        .transpose()?;
    Ok(DeriveOverrides {
        fps,
        video,
        preset,
        fit,
        audio_source,
    })
}
