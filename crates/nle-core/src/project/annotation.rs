//! Annotations: notes, markers and typed render expectations, scoped to a
//! sequence.
//!
//! A source anchor names an asset or media group and a file time; a timeline
//! anchor names a clip and source time, resolved through the live timeline.
//! Expectation selectors are validated against the pool so a check cannot
//! point at media that is gone.

use super::id::next_id;
use super::{Project, ProjectError};
use crate::annotation::{Anchor, Annotation, AnnotationKind, SourceRef};
use crate::expect::Expectation;
use crate::provenance::Provenance;
use crate::time::Seconds;

/// Does `expect` name asset `id` among its selectors? The `cam`, `absent`
/// and `no_sliver` payloads are the ones with an asset subject; a group
/// selector reaches its assets through [`expectation_names_group`], not here.
fn expectation_names_asset(expect: &Expectation, id: u32) -> bool {
    match expect {
        Expectation::Cam { asset, .. }
        | Expectation::Absent { asset, .. }
        | Expectation::NoSliver { asset, .. } => *asset == Some(id),
        Expectation::SubjectInFrame { asset, .. } => *asset == id,
        _ => false,
    }
}

/// Does `expect` name media group `id` among its selectors? Only `cam` and
/// `absent` take a group; `no_sliver` filters by asset alone.
fn expectation_names_group(expect: &Expectation, id: u32) -> bool {
    match expect {
        Expectation::Cam { group, .. } | Expectation::Absent { group, .. } => *group == Some(id),
        _ => false,
    }
}

impl Project {
    /// The annotation with `id`.
    pub fn annotation(&self, id: u32) -> Option<&Annotation> {
        self.annotations.iter().find(|a| a.id == id)
    }

    /// The clip with `id` in `sequence`, across every track.
    pub(super) fn sequence_clip(&self, sequence: u32, id: u32) -> Option<&crate::timeline::Clip> {
        self.sequence(sequence)?
            .timeline
            .tracks
            .iter()
            .flat_map(|track| &track.segments)
            .find_map(|segment| match segment {
                crate::timeline::Segment::Clip(clip) if clip.id == id => Some(clip),
                _ => None,
            })
    }

    /// A timeline anchor's absolute span in `sequence`, or `None` for a
    /// source anchor or a range whose endpoints no longer resolve. A sequence
    /// anchor resolves to its absolute point even past the current end: a
    /// shortened timeline must not discard the marker.
    pub fn annotation_span(&self, annotation: &Annotation) -> Option<(Seconds, Seconds)> {
        self.sequence(annotation.sequence)?;
        match &annotation.anchor {
            Anchor::Sequence { time } => Some((*time, *time)),
            Anchor::Timeline { start, end } => {
                let sequence = self.sequence(annotation.sequence)?;
                let start = crate::timeline::clip_position(
                    &sequence.timeline.tracks,
                    start.clip,
                    start.source,
                )?;
                let end = crate::timeline::clip_position(
                    &sequence.timeline.tracks,
                    end.clip,
                    end.source,
                )?;
                (start <= end).then_some((start, end))
            }
            Anchor::Source { .. } => None,
        }
    }

    /// Annotations scoped to `sequence`, in project order.
    pub fn annotations_for(&self, sequence: u32) -> impl Iterator<Item = &Annotation> + '_ {
        self.annotations
            .iter()
            .filter(move |annotation| annotation.sequence == sequence)
    }

    /// Replace one sequence's annotations, leaving every other sequence (and
    /// its relative order) in place. Undo snapshots are sequence-scoped, so a
    /// write on one sequence can never invalidate another stack's entry.
    pub(crate) fn replace_annotations(&mut self, sequence: u32, annotations: Vec<Annotation>) {
        let Some(first) = self
            .annotations
            .iter()
            .position(|annotation| annotation.sequence == sequence)
        else {
            // The common case on every timeline edit: this sequence has no
            // annotations, so there is nothing to remove or splice around.
            self.annotations.extend(annotations);
            return;
        };
        self.annotations
            .retain(|annotation| annotation.sequence != sequence);
        let at = first.min(self.annotations.len());
        self.annotations.splice(at..at, annotations);
    }

    /// Annotation ids that anchor directly to asset `id`, or whose expectation
    /// names it as a check selector.
    pub fn asset_annotation_usage(&self, id: u32) -> Vec<u32> {
        self.annotations
            .iter()
            .filter(|a| {
                matches!(
                    &a.anchor,
                    Anchor::Source {
                        source: SourceRef::Asset { id: asset },
                        ..
                    } if *asset == id
                ) || matches!(
                    &a.kind,
                    AnnotationKind::Expectation { expect } if expectation_names_asset(expect, id)
                )
            })
            .map(|a| a.id)
            .collect()
    }

    /// Annotation ids that anchor to media group `id`, or whose expectation
    /// names it as a check selector.
    pub fn group_annotation_usage(&self, id: u32) -> Vec<u32> {
        self.annotations
            .iter()
            .filter(|a| {
                matches!(
                    &a.anchor,
                    Anchor::Source {
                        source: SourceRef::Group { id: group },
                        ..
                    } if *group == id
                ) || matches!(
                    &a.kind,
                    AnnotationKind::Expectation { expect } if expectation_names_group(expect, id)
                )
            })
            .map(|a| a.id)
            .collect()
    }

    /// Add an annotation to `sequence`, returning its project-wide id.
    pub fn add_annotation(
        &mut self,
        sequence: u32,
        kind: AnnotationKind,
        anchor: Anchor,
        provenance: Provenance,
    ) -> Result<u32, ProjectError> {
        let id = self.next_annotation_id()?;
        let annotation = Annotation {
            id,
            sequence,
            kind,
            anchor,
            provenance,
            status: crate::annotation::AnnotationStatus::Open,
        };
        self.validate_annotation(&annotation)?;
        self.annotations.push(annotation);
        Ok(id)
    }

    /// Remove an annotation, returning it.
    pub fn remove_annotation(&mut self, id: u32) -> Result<Annotation, ProjectError> {
        let pos = self
            .annotations
            .iter()
            .position(|a| a.id == id)
            .ok_or(ProjectError::AnnotationNotFound(id))?;
        Ok(self.annotations.remove(pos))
    }

    /// Mark an annotation resolved. Returns whether anything changed.
    pub fn resolve_annotation(&mut self, id: u32) -> Result<bool, ProjectError> {
        let annotation = self
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(ProjectError::AnnotationNotFound(id))?;
        if annotation.status == crate::annotation::AnnotationStatus::Resolved {
            return Ok(false);
        }
        annotation.status = crate::annotation::AnnotationStatus::Resolved;
        Ok(true)
    }

    /// Replace an annotation's anchor after validation. Returns whether
    /// anything changed; an unchanged anchor records nothing.
    pub fn retarget_annotation(
        &mut self,
        id: u32,
        anchor: Anchor,
    ) -> Result<bool, ProjectError> {
        let index = self
            .annotations
            .iter()
            .position(|a| a.id == id)
            .ok_or(ProjectError::AnnotationNotFound(id))?;
        if self.annotations[index].anchor == anchor {
            return Ok(false);
        }
        let mut next = self.annotations[index].clone();
        next.anchor = anchor;
        self.validate_annotation(&next)?;
        self.annotations[index] = next;
        Ok(true)
    }

    /// Replace a note or marker's text. A blank marker clears its title (a
    /// bare marker); a note needs text and an expectation has no editable
    /// text. Returns whether anything changed.
    pub fn retitle_annotation(&mut self, id: u32, text: &str) -> Result<bool, ProjectError> {
        let index = self
            .annotations
            .iter()
            .position(|a| a.id == id)
            .ok_or(ProjectError::AnnotationNotFound(id))?;
        let text = text.trim();
        let kind = match &self.annotations[index].kind {
            AnnotationKind::Note { text: old } => {
                if text.is_empty() {
                    return Err(ProjectError::Annotation(
                        id,
                        "a note needs text".to_string(),
                    ));
                }
                if old == text {
                    return Ok(false);
                }
                AnnotationKind::Note {
                    text: text.to_string(),
                }
            }
            AnnotationKind::Marker { text: old } => {
                let new = (!text.is_empty()).then(|| text.to_string());
                if *old == new {
                    return Ok(false);
                }
                AnnotationKind::Marker { text: new }
            }
            AnnotationKind::Expectation { .. } => {
                return Err(ProjectError::Annotation(
                    id,
                    "an expectation has no editable text".to_string(),
                ));
            }
        };
        let mut next = self.annotations[index].clone();
        next.kind = kind;
        self.validate_annotation(&next)?;
        self.annotations[index] = next;
        Ok(true)
    }

    pub(super) fn next_annotation_id(&self) -> Result<u32, ProjectError> {
        next_id("annotation", self.annotations.iter().map(|a| a.id))
    }
}
