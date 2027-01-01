//! Structural validation: the model's own load/save gate.
//!
//! Every id, reference, setting and segment is checked here, so a save
//! cannot produce a file that `load` would reject. Annotation checks live
//! alongside their model because a hand-edited file and a stale CLI argument
//! must fail the same way.

use std::collections::{BTreeMap, HashSet};

use super::id::id_has_room;
use super::invariants::check_transition_owner;
use super::{Asset, Project, ProjectError, SequenceOrigin, check_sequence_fps};
use crate::annotation::{Anchor, Annotation, AnnotationKind, SourceRef};
use crate::expect::Expectation;
use crate::time::{Seconds, format_seconds};
use crate::timeline::{
    AdjustmentSegment, Segment, TextSegment, TimelineError, TrackKind, Transition, TransitionSource,
};

fn validate_link_groups(
    sequence_id: u32,
    links: BTreeMap<u32, Vec<usize>>,
) -> Result<(), ProjectError> {
    for (link, tracks) in links {
        if tracks.len() < 2 {
            return Err(ProjectError::LinkGroup(
                sequence_id,
                link,
                "dangling link id — a link group needs at least two clips on distinct tracks"
                    .to_string(),
            ));
        }
        let mut seen = HashSet::new();
        if tracks.iter().any(|ti| !seen.insert(*ti)) {
            return Err(ProjectError::LinkGroup(
                sequence_id,
                link,
                "two linked clips sit on the same track".to_string(),
            ));
        }
    }
    Ok(())
}

impl Project {
    /// Structural sanity of the whole project.
    pub fn validate(&self) -> Result<(), ProjectError> {
        self.validate_impl(true)
    }

    /// Structural validation without the annotation pass, for an in-flight
    /// action batch: track edits may temporarily dangle an anchor that a
    /// later `AnnotationRetarget` in the same batch repairs, and the batch
    /// validates annotations once at the end.
    pub(crate) fn validate_without_annotations(&self) -> Result<(), ProjectError> {
        self.validate_impl(false)
    }

    fn validate_impl(&self, annotations: bool) -> Result<(), ProjectError> {
        if self.sequences.is_empty() {
            return Err(ProjectError::NoSequences);
        }
        for (i, sequence) in self.sequences.iter().enumerate() {
            id_has_room("sequence", sequence.id)?;
            if self.sequences[..i]
                .iter()
                .any(|other| other.id == sequence.id)
            {
                return Err(ProjectError::SequenceDuplicate(sequence.id));
            }
        }
        if self.sequence(self.active).is_none() {
            return Err(ProjectError::SequenceNotFound(self.active));
        }
        let mut asset_ids = HashSet::new();
        for asset in &self.media {
            id_has_room("asset", asset.id)?;
            if !asset_ids.insert(asset.id) {
                return Err(ProjectError::AssetDuplicate(asset.id));
            }
        }
        for (i, group) in self.groups.iter().enumerate() {
            id_has_room("group", group.id)?;
            if self.groups[..i].iter().any(|other| other.id == group.id) {
                return Err(ProjectError::Group(group.id, "duplicated id".to_string()));
            }
            self.validate_group(group)?;
        }
        for sequence in &self.sequences {
            if let SequenceOrigin::Derived { from, .. } = sequence.origin
                && self.sequence(from).is_none()
            {
                return Err(ProjectError::SequenceNotFound(from));
            }
            if sequence.playhead < Seconds::from_integer(0) {
                return Err(ProjectError::NegativePlayhead(sequence.id));
            }
            if let Some(fps) = sequence.fps {
                check_sequence_fps(sequence.id, fps)?;
            }
            if sequence
                .video
                .as_ref()
                .is_some_and(|video| video.width == 0 || video.height == 0)
            {
                return Err(ProjectError::ZeroCanvas(sequence.id));
            }
            sequence
                .audio
                .validate()
                .map_err(|why| ProjectError::SequenceAudio(sequence.id, why))?;
            if sequence
                .timeline
                .tracks
                .iter()
                .find(|track| track.kind == TrackKind::Video)
                .is_some_and(|track| !track.sync)
            {
                return Err(ProjectError::BaseTrackSync(sequence.id));
            }
            sequence.timeline.validate()?;
            // Clip and transition ids share one space per sequence
            // (`next_clip_id`); a duplicate would make `--clip` and every
            // id-addressed action ambiguous. One inserting pass keeps
            // validation O(segments) on load, save and every history apply.
            let mut segment_ids = HashSet::new();
            let mut link_tracks: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
            for (ti, track) in sequence.timeline.tracks.iter().enumerate() {
                for (si, seg) in track.segments.iter().enumerate() {
                    match seg {
                        Segment::Gap(_) => {}
                        Segment::Clip(clip) => {
                            id_has_room("clip", clip.id)?;
                            if !segment_ids.insert(clip.id) {
                                return Err(ProjectError::SegmentDuplicate(sequence.id, clip.id));
                            }
                            let asset = self.pooled(clip.asset)?;
                            // A clip must carry the track's kind of stream, or
                            // export can't build the graph (an audio-only asset on
                            // a video track failed deep inside ffmpeg; a video-only
                            // asset on an audio track exported silence).
                            if let Some(reason) = asset.wrong_kind(track.kind) {
                                return Err(ProjectError::Asset(clip.asset, reason));
                            }
                            if let Some(link) = clip.link {
                                id_has_room("link", link.get())?;
                                link_tracks.entry(link.get()).or_default().push(ti);
                            }
                        }
                        Segment::Text(text) => {
                            check_text_segment(sequence, text, &mut segment_ids)?;
                        }
                        Segment::Adjustment(adjustment) => {
                            check_adjustment_segment(sequence, adjustment, &mut segment_ids)?;
                        }
                        Segment::Sequence(nested) => {
                            check_nested_segment(self, sequence, nested, &mut segment_ids)?;
                        }
                        // A transition owns its source spans too, so its assets
                        // must be pooled exactly like a clip's (`remove_asset`
                        // already refuses to strand one) — and carry picture: the
                        // export's xfade reads `[input:v]`, so an audio-only side
                        // would only fail inside ffmpeg.
                        Segment::Transition(tr) => {
                            let prev = si.checked_sub(1).and_then(|i| track.segments.get(i));
                            let next = track.segments.get(si + 1);
                            self.validate_transition_segment(
                                sequence.id,
                                tr,
                                prev,
                                next,
                                &mut segment_ids,
                            )?;
                        }
                    }
                }
            }
            validate_link_groups(sequence.id, link_tracks)?;
        }
        self.validate_nested_cycles()?;
        if annotations {
            self.validate_annotations()?;
        }
        Ok(())
    }

    fn validate_transition_segment(
        &self,
        sequence_id: u32,
        tr: &Transition,
        prev: Option<&Segment>,
        next: Option<&Segment>,
        segment_ids: &mut HashSet<u32>,
    ) -> Result<(), ProjectError> {
        // Clips and transitions share one segment id space (`next_clip_id`),
        // so both report `clip`.
        id_has_room("clip", tr.id)?;
        if !segment_ids.insert(tr.id) {
            return Err(ProjectError::SegmentDuplicate(sequence_id, tr.id));
        }
        check_transition_owner(tr, prev, next)
            .map_err(|message| ProjectError::Timeline(TimelineError::Corrupt(message)))?;
        for side in [&tr.a, &tr.b] {
            let TransitionSource::Clip {
                asset: asset_id,
                owner,
                ..
            } = side
            else {
                continue;
            };
            if let Some(owner) = owner {
                id_has_room("clip", *owner)?;
                if !segment_ids.insert(*owner) {
                    return Err(ProjectError::SegmentDuplicate(sequence_id, *owner));
                }
            }
            let asset = self.pooled(*asset_id)?;
            if asset.wrong_kind(TrackKind::Video).is_some() {
                return Err(ProjectError::Asset(
                    *asset_id,
                    format!(
                        "{} has no video stream — a transition side needs picture",
                        asset.path.display()
                    ),
                ));
            }
        }
        Ok(())
    }

    fn validate_annotations(&self) -> Result<(), ProjectError> {
        // Annotations resolve through clips, so validate the timelines first:
        // a zero-speed clip must be a typed error, not a panic in clip_position.
        for (i, annotation) in self.annotations.iter().enumerate() {
            id_has_room("annotation", annotation.id)?;
            if self.annotations[..i]
                .iter()
                .any(|other| other.id == annotation.id)
            {
                return Err(ProjectError::Annotation(
                    annotation.id,
                    "duplicated id".to_string(),
                ));
            }
            self.validate_annotation(annotation)?;
        }
        Ok(())
    }

    /// Refuse a clip or transition side whose source span falls outside its
    /// pooled asset. Not part of [`Project::validate`] (history may hold a
    /// pre-edit span that a later clamp repairs), but every load, raw save and
    /// [`Project::invariants`] run it. `Document` clamps clips and transition
    /// sides to media before saving (`edit::clamp_to_media` and
    /// `clamp_sources_to_media`, with `align_transition_sources` keeping
    /// ordinary sides contiguous to a snapped neighbour), so on a normal save
    /// both arms only catch hand-edited or malformed files; this remains the
    /// final guard for every stored clip and transition span.
    pub fn check_source_bounds(&self) -> Result<(), ProjectError> {
        for sequence in &self.sequences {
            for track in &sequence.timeline.tracks {
                for segment in &track.segments {
                    match segment {
                        Segment::Clip(clip) => {
                            self.check_source_span(
                                clip.asset,
                                clip.asset_in,
                                clip.asset_out,
                                format!("clip #{}", clip.id),
                            )?;
                        }
                        Segment::Transition(tr) => {
                            for side in [&tr.a, &tr.b] {
                                if let TransitionSource::Clip {
                                    asset,
                                    src_in,
                                    src_out,
                                    ..
                                } = side
                                {
                                    self.check_source_span(
                                        *asset,
                                        *src_in,
                                        *src_out,
                                        format!("transition #{} side", tr.id),
                                    )?;
                                }
                            }
                        }
                        Segment::Gap(_)
                        | Segment::Text(_)
                        | Segment::Adjustment(_)
                        | Segment::Sequence(_) => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn check_source_span(
        &self,
        asset_id: u32,
        src_in: Seconds,
        src_out: Seconds,
        label: String,
    ) -> Result<(), ProjectError> {
        let asset = self.pooled(asset_id)?;
        let negative = src_in < Seconds::from_integer(0);
        let past_eof = asset.duration().is_some_and(|end| src_out > end);
        if negative || past_eof {
            return Err(ProjectError::Asset(
                asset_id,
                format!(
                    "{label} reads {}–{} s, outside the asset's {}",
                    format_seconds(&src_in),
                    format_seconds(&src_out),
                    asset
                        .duration()
                        .map(|d| format!("{} s", format_seconds(&d)))
                        .unwrap_or_else(|| "unknown length".to_string())
                ),
            ));
        }
        Ok(())
    }

    /// The pooled asset with `id`, or the error `validate` reports.
    fn pooled(&self, id: u32) -> Result<&Asset, ProjectError> {
        self.media
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| ProjectError::Asset(id, "not in the media pool".into()))
    }

    pub(super) fn validate_annotation(&self, annotation: &Annotation) -> Result<(), ProjectError> {
        if self.sequence(annotation.sequence).is_none() {
            return Err(ProjectError::Annotation(
                annotation.id,
                format!("sequence #{} not found", annotation.sequence),
            ));
        }
        if let AnnotationKind::Note { text } = &annotation.kind
            && text.trim().is_empty()
        {
            return Err(ProjectError::Annotation(
                annotation.id,
                "a note needs text".to_string(),
            ));
        }
        if let AnnotationKind::Marker { text: Some(text) } = &annotation.kind
            && text.trim().is_empty()
        {
            return Err(ProjectError::Annotation(
                annotation.id,
                "a marker title needs text".to_string(),
            ));
        }
        if let AnnotationKind::Expectation { expect } = &annotation.kind {
            // An expectation is checked against output frames, which only a
            // timeline anchor resolves to; a source anchor would have no
            // render range to judge.
            if !matches!(annotation.anchor, Anchor::Timeline { .. }) {
                return Err(ProjectError::Annotation(
                    annotation.id,
                    "an expectation must be anchored to a timeline range, not a source or sequence point"
                        .to_string(),
                ));
            }
            if let Some(reason) = expect.validation_error() {
                return Err(ProjectError::Annotation(annotation.id, reason.to_string()));
            }
            // A selector names a project object by id; a hand-edited file (or
            // a stale CLI argument) must not leave a check pointing at an
            // asset/group that no longer exists. Runs on add and on load.
            let check_asset = |asset: u32| {
                if self.asset(asset).is_none() {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("asset #{asset} not found"),
                    ));
                }
                Ok(())
            };
            let check_group = |group: u32| {
                if self.group(group).is_none() {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("media group #{group} not found"),
                    ));
                }
                Ok(())
            };
            match expect {
                Expectation::Cam { asset, group, .. }
                | Expectation::Absent { asset, group, .. } => {
                    if let Some(asset) = asset {
                        check_asset(*asset)?;
                    }
                    if let Some(group) = group {
                        check_group(*group)?;
                    }
                }
                Expectation::NoSliver { asset, .. } => {
                    if let Some(asset) = asset {
                        check_asset(*asset)?;
                    }
                }
                Expectation::SubjectInFrame { asset, .. } => check_asset(*asset)?,
                Expectation::CropStable { .. }
                | Expectation::WorkInFrame { .. }
                | Expectation::WordsComplete { .. } => {}
            }
        }
        self.validate_anchor(annotation)
    }

    fn validate_anchor(&self, annotation: &Annotation) -> Result<(), ProjectError> {
        match &annotation.anchor {
            Anchor::Sequence { time } => {
                if *time < Seconds::from_integer(0) {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("negative sequence time {}", format_seconds(time)),
                    ));
                }
                // No upper bound: a sequence marker is an absolute timeline
                // point, so shortening the timeline leaves it in place for a
                // later grow rather than silently dropping it.
            }
            Anchor::Timeline { start, end } => {
                let points = [(start, false), (end, start != end)];
                for (point, closed) in points {
                    let (_, asset_in, asset_out) = self
                        .sequence_clip_span(annotation.sequence, point.clip)
                        .ok_or_else(|| {
                            ProjectError::Annotation(
                                annotation.id,
                                format!(
                                    "clip #{} not found in sequence #{} (source {})",
                                    point.clip,
                                    annotation.sequence,
                                    format_seconds(&point.source)
                                ),
                            )
                        })?;
                    let inside = if closed {
                        point.source <= asset_out
                    } else {
                        point.source < asset_out
                    };
                    if point.source < asset_in || !inside {
                        return Err(ProjectError::Annotation(
                            annotation.id,
                            format!(
                                "clip #{} has no media at {}",
                                point.clip,
                                format_seconds(&point.source)
                            ),
                        ));
                    }
                }
                if self.annotation_span(annotation).is_none() {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        "timeline range ends before it starts".to_string(),
                    ));
                }
            }
            Anchor::Source { source, time } => {
                if *time < Seconds::from_integer(0) {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!("negative source time {}", format_seconds(time)),
                    ));
                }
                let (asset, file_time) = match source {
                    SourceRef::Asset { id } => (*id, *time),
                    SourceRef::Group { id } => {
                        let group = self.group(*id).ok_or(ProjectError::GroupNotFound(*id))?;
                        group.group_time(time).ok_or_else(|| {
                            ProjectError::Annotation(
                                annotation.id,
                                format!("group #{} has no media at {}", id, format_seconds(time)),
                            )
                        })?
                    }
                };
                let asset = self.pooled(asset)?;
                if !asset.duration().is_some_and(|end| file_time < end) {
                    return Err(ProjectError::Annotation(
                        annotation.id,
                        format!(
                            "asset #{} has no media at {}",
                            asset.id,
                            format_seconds(&file_time)
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Validate one nested-sequence segment: shared id space, valid target and a
/// non-empty window that stays inside the referenced sequence's timeline.
fn check_nested_segment(
    project: &Project,
    sequence: &super::Sequence,
    nested: &crate::timeline::NestedSequence,
    segment_ids: &mut HashSet<u32>,
) -> Result<(), ProjectError> {
    id_has_room("clip", nested.id)?;
    if !segment_ids.insert(nested.id) {
        return Err(ProjectError::SegmentDuplicate(sequence.id, nested.id));
    }
    if let Some(why) = nested.validation_error() {
        return Err(ProjectError::Timeline(TimelineError::Corrupt(format!(
            "nested segment #{}: {why}",
            nested.id
        ))));
    }
    if nested.sequence == sequence.id {
        return Err(ProjectError::NestedSelf(sequence.id, nested.id));
    }
    let target = project
        .sequence(nested.sequence)
        .ok_or(ProjectError::NestedTarget(
            sequence.id,
            nested.id,
            nested.sequence,
        ))?;
    let end = target
        .timeline
        .tracks
        .iter()
        .try_fold(Seconds::from_integer(0), |acc, track| {
            let len = track.checked_end()?;
            checked_max(acc, len)
        })
        .ok_or_else(|| {
            ProjectError::NestedWindow(
                sequence.id,
                nested.id,
                format!("sequence #{} timeline overflows", target.id),
            )
        })?;
    if nested.sequence_out > end {
        return Err(ProjectError::NestedWindow(
            sequence.id,
            nested.id,
            format!(
                "window {}–{} exceeds sequence #{} length {}",
                format_seconds(&nested.sequence_in),
                format_seconds(&nested.sequence_out),
                target.id,
                format_seconds(&end)
            ),
        ));
    }
    Ok(())
}

fn checked_max(a: Seconds, b: Seconds) -> Option<Seconds> {
    Some(if b > a { b } else { a })
}

impl Project {
    /// Reject a nested-sequence reference cycle (including through several
    /// sequences) with a typed error naming the first offending segment.
    fn validate_nested_cycles(&self) -> Result<(), ProjectError> {
        fn visit(
            project: &Project,
            id: u32,
            state: &mut BTreeMap<u32, u8>,
        ) -> Result<(), ProjectError> {
            match state.get(&id).copied().unwrap_or(0) {
                1 => return Ok(()),
                2 => return Ok(()),
                _ => {}
            }
            state.insert(id, 1);
            if let Some(sequence) = project.sequence(id) {
                for track in &sequence.timeline.tracks {
                    for segment in &track.segments {
                        if let Segment::Sequence(nested) = segment {
                            match state.get(&nested.sequence).copied().unwrap_or(0) {
                                1 => {
                                    return Err(ProjectError::NestedCycle(
                                        id,
                                        nested.id,
                                        nested.sequence,
                                    ));
                                }
                                0 => visit(project, nested.sequence, state)?,
                                _ => {}
                            }
                        }
                    }
                }
            }
            state.insert(id, 2);
            Ok(())
        }
        let mut state = BTreeMap::new();
        for sequence in &self.sequences {
            visit(self, sequence.id, &mut state)?;
        }
        Ok(())
    }
}

/// Validate one text segment: its id joins the shared clip/transition id
/// space, and with a sequence frame rate it must run at least one frame.
fn check_text_segment(
    sequence: &super::Sequence,
    text: &TextSegment,
    segment_ids: &mut HashSet<u32>,
) -> Result<(), ProjectError> {
    id_has_room("clip", text.id)?;
    if !segment_ids.insert(text.id) {
        return Err(ProjectError::SegmentDuplicate(sequence.id, text.id));
    }
    if let Some(fps) = sequence.fps {
        let frame = Seconds::from_integer(1) / fps;
        if text.duration < frame {
            return Err(ProjectError::Timeline(TimelineError::Corrupt(format!(
                "text #{}: shorter than one frame",
                text.id
            ))));
        }
    }
    Ok(())
}

/// Validate one adjustment segment: its id joins the shared segment id space,
/// its duration/effects are valid, and it runs at least one frame.
fn check_adjustment_segment(
    sequence: &super::Sequence,
    adjustment: &AdjustmentSegment,
    segment_ids: &mut HashSet<u32>,
) -> Result<(), ProjectError> {
    id_has_room("clip", adjustment.id)?;
    if !segment_ids.insert(adjustment.id) {
        return Err(ProjectError::SegmentDuplicate(sequence.id, adjustment.id));
    }
    if let Some(why) = adjustment.validation_error() {
        return Err(ProjectError::Timeline(TimelineError::Corrupt(format!(
            "adjustment #{}: {why}",
            adjustment.id
        ))));
    }
    if let Some(fps) = sequence.fps {
        let frame = Seconds::from_integer(1) / fps;
        if adjustment.duration < frame {
            return Err(ProjectError::Timeline(TimelineError::Corrupt(format!(
                "adjustment #{}: shorter than one frame",
                adjustment.id
            ))));
        }
    }
    Ok(())
}
