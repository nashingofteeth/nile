//! Media-frame playhead anchoring, shared by the TUI, `nile serve` and the
//! one-shot CLI.
//!
//! An edit can move material under the playhead. This module keeps the same
//! source frame where it can, falls back to the seam when a clip disappears,
//! and clamps the result into the new timeline. The front-ends only decide
//! which track is active (TUI: active track; serve/one-shot CLI: base video)
//! and when to apply the policy; the rule itself lives here so the TUI, the
//! protocol server and the CLI cannot drift.

use std::collections::HashSet;

use nle_core::timeline::{Segment, Track};
use nle_core::{Action, Outcome, Project, Seconds, frame_to_secs, secs_f64};

/// The clip and source frame under the playhead — the media anchor an edit
/// should preserve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaAnchor {
    pub id: u32,
    pub source: Seconds,
    /// The clip's timeline start before the edit — where a ripple delete
    /// leaves the seam between its neighbours.
    pub start: f64,
    /// The playhead before the edit — the offset a plain delete keeps inside
    /// the gap it leaves.
    pub at: f64,
}

/// A non-media segment that keeps an id across ripples. A gap has no id and
/// is identified by its length and clip neighbours instead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnchoredSegment {
    Text(u32),
    Adjustment(u32),
    Sequence(u32),
    Transition(u32),
}

/// A position anchor for a gap, text, adjustment or transition — none is
/// media, so the playhead cannot be re-found by frame. It stays put while the
/// segment survives; a removal leaves the seam (`start`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GapAnchor {
    /// The seam a removal leaves: a gap/text/adjustment's start, a
    /// transition's end.
    pub start: f64,
    /// The playhead before the edit.
    pub at: f64,
    /// The anchored non-gap segment's identity. Ids survive a ripple and a
    /// removal leaves none; `None` means the anchor is a gap.
    pub anchored: Option<AnchoredSegment>,
    /// For a gap, the nearest clip id on each side (past gaps/transitions).
    /// Clips keep their ids across ripples, so the pair identifies a moved
    /// surviving gap without needing a gap id.
    pub left: Option<u32>,
    pub right: Option<u32>,
    /// The anchored segment's length: a tiebreaker only. A ripple keeps it,
    /// but a same-length gap alone never proves survival.
    pub dur: Seconds,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    Media(MediaAnchor),
    Gap(GapAnchor),
}

/// The nearest clip id before segment `idx`, scanning past gaps and
/// transitions. `None` at the head of the track.
fn clip_before(track: &Track, idx: usize) -> Option<u32> {
    track.segments[..idx].iter().rev().find_map(|s| match s {
        Segment::Clip(c) => Some(c.id),
        _ => None,
    })
}

/// The nearest clip id after segment `idx`, scanning past gaps and
/// transitions. `None` at the tail of the track.
fn clip_after(track: &Track, idx: usize) -> Option<u32> {
    track.segments[idx + 1..].iter().find_map(|s| match s {
        Segment::Clip(c) => Some(c.id),
        _ => None,
    })
}

/// The non-media segment whose span *ends* exactly at `t`.
fn segment_ending_at(track: &Track, t: Seconds) -> Option<usize> {
    let mut acc = Seconds::from_integer(0);
    for (i, s) in track.segments.iter().enumerate() {
        acc += s.duration();
        if acc == t {
            match s {
                Segment::Clip(_) => {}
                Segment::Gap(_)
                | Segment::Transition(_)
                | Segment::Text(_)
                | Segment::Adjustment(_)
                | Segment::Sequence(_) => return Some(i),
            }
        }
    }
    None
}

/// Anchor the playhead's position before an edit: the clip + source frame
/// over a clip, or the gap/transition seam over other segments.
pub fn edit_anchor(project: &Project, playhead: f64, ti: usize) -> Option<Anchor> {
    let track = project.timeline.track(ti)?;
    let t = nle_core::grid_time(project.fps.as_ref(), playhead);
    // Usually `index_at` owns the frame. At a segment boundary the segment
    // *starting* at `t` wins, with one exception: a transition's far edge
    // stays the blend, because removing it hands its spans back and lands on
    // that cut. A clip's first frame after a *gap* is therefore media (a
    // ripple edit follows its source) instead of the gap that ends there.
    let idx = match track.index_at(t) {
        Some(i)
            if i > 0
                && track.start_of(i) == t
                && matches!(track.segments[i - 1], Segment::Transition(_)) =>
        {
            i - 1
        }
        Some(i) => i,
        // Only the timeline end has no containing segment; the non-media
        // segment that ends there is the anchor.
        None => segment_ending_at(track, t)?,
    };
    let at = secs_f64(&t);
    match &track.segments[idx] {
        Segment::Clip(c) => Some(Anchor::Media(MediaAnchor {
            id: c.id,
            // Timeline → source scales by the clip's speed.
            source: c.source_at(t - track.start_of(idx)),
            start: secs_f64(&track.start_of(idx)),
            at,
        })),
        Segment::Text(t) => Some(Anchor::Gap(GapAnchor {
            start: secs_f64(&track.start_of(idx)),
            at,
            anchored: Some(AnchoredSegment::Text(t.id)),
            left: clip_before(track, idx),
            right: clip_after(track, idx),
            dur: t.duration,
        })),
        Segment::Adjustment(a) => Some(Anchor::Gap(GapAnchor {
            start: secs_f64(&track.start_of(idx)),
            at,
            anchored: Some(AnchoredSegment::Adjustment(a.id)),
            left: clip_before(track, idx),
            right: clip_after(track, idx),
            dur: a.duration,
        })),
        Segment::Sequence(n) => Some(Anchor::Gap(GapAnchor {
            start: secs_f64(&track.start_of(idx)),
            at,
            anchored: Some(AnchoredSegment::Sequence(n.id)),
            left: clip_before(track, idx),
            right: clip_after(track, idx),
            dur: n.duration(),
        })),
        Segment::Gap(g) => Some(Anchor::Gap(GapAnchor {
            start: secs_f64(&track.start_of(idx)),
            at,
            anchored: None,
            left: clip_before(track, idx),
            right: clip_after(track, idx),
            dur: g.duration,
        })),
        // A transition is removed by handing its trimmed spans back, so the
        // neighbours meet at its *end*.
        Segment::Transition(tr) => Some(Anchor::Gap(GapAnchor {
            start: secs_f64(&(track.start_of(idx) + tr.dur)),
            at,
            anchored: Some(AnchoredSegment::Transition(tr.id)),
            left: None,
            right: None,
            dur: tr.dur,
        })),
    }
}

/// The timeline position of `source` in clip `id`, clamped to the clip's
/// current extent. `None` when the clip is gone.
fn resolve_anchor(project: &Project, id: u32, source: Seconds, ti: usize) -> Option<f64> {
    let track = project.timeline.track(ti)?;
    let mut acc = Seconds::from_integer(0);
    for seg in &track.segments {
        if let Segment::Clip(c) = seg
            && c.id == id
        {
            let pos = if source < c.asset_in {
                acc
            } else if source >= c.asset_out {
                acc + c.duration()
            } else {
                acc + c.timeline_offset_of(source)
            };
            return Some(secs_f64(&pos));
        }
        acc += seg.duration();
    }
    None
}

/// Where the playhead lands when the anchored clip is gone. A plain delete
/// replaces it with a gap of the same length, so keep the same offset; a
/// ripple delete removes it and closes the gap, so land on the seam. The
/// delete kind is carried in from the action: a surviving gap sliding under
/// the offset is not proof of a plain delete (a ripple can move one there).
fn fallback_position(
    project: &Project,
    a: &MediaAnchor,
    ti: usize,
    delete_ripples: Option<bool>,
) -> f64 {
    if let Some(ripple) = delete_ripples {
        return if ripple { a.start } else { a.at };
    }
    // A non-delete removal (e.g. a trim consuming its target): keep the old
    // gap heuristic.
    if let Some(track) = project.timeline.track(ti)
        && let Some(idx) = track.index_at(nle_core::grid_time(project.fps.as_ref(), a.at))
        && matches!(track.segments[idx], Segment::Gap(_))
    {
        return a.at;
    }
    a.start
}

/// Does the anchored segment still exist? A text, adjustment or transition
/// carries its id. A gap has none, so it matches on length plus its clip
/// neighbours. A neighbour that is no longer in the track was deleted (the gap
/// survives without it); a stored `None` means the gap was at the track edge
/// and must stay there.
fn anchor_survives(track: &Track, g: &GapAnchor) -> bool {
    if let Some(anchored) = g.anchored {
        return track.segments.iter().any(|s| match (anchored, s) {
            (AnchoredSegment::Text(id), Segment::Text(t)) => t.id == id,
            (AnchoredSegment::Adjustment(id), Segment::Adjustment(a)) => a.id == id,
            (AnchoredSegment::Sequence(id), Segment::Sequence(n)) => n.id == id,
            (AnchoredSegment::Transition(id), Segment::Transition(t)) => t.id == id,
            _ => false,
        });
    }
    let present: HashSet<u32> = track
        .segments
        .iter()
        .filter_map(|s| match s {
            Segment::Clip(c) => Some(c.id),
            _ => None,
        })
        .collect();
    let side_matches = |stored: Option<u32>, candidate: Option<u32>| match stored {
        Some(id) if present.contains(&id) => candidate == Some(id),
        Some(_) => true,
        None => candidate.is_none(),
    };
    track.segments.iter().enumerate().any(|(idx, s)| match s {
        Segment::Gap(gap) => {
            gap.duration == g.dur
                && side_matches(g.left, clip_before(track, idx))
                && side_matches(g.right, clip_after(track, idx))
        }
        _ => false,
    })
}

/// Apply an anchor to the post-edit project, returning the playhead position
/// clamped into the current timeline. `playhead` is used (and clamped) when
/// there is no anchor.
pub fn reanchor(
    project: &Project,
    playhead: f64,
    ti: usize,
    anchor: Option<Anchor>,
    delete_ripples: Option<bool>,
) -> f64 {
    let Some(anchor) = anchor else {
        return playhead.clamp(0.0, secs_f64(&project.last_frame()));
    };
    let pos = match anchor {
        Anchor::Media(a) => resolve_anchor(project, a.id, a.source, ti)
            .unwrap_or_else(|| fallback_position(project, &a, ti, delete_ripples)),
        Anchor::Gap(g) => {
            let track = project.timeline.track(ti);
            let idx = track.and_then(|track| {
                let t = nle_core::grid_time(project.fps.as_ref(), g.at);
                segment_ending_at(track, t).or_else(|| track.index_at(t))
            });
            match idx {
                // The segment is no longer under the playhead. If its identity
                // survives, a ripple moved it: stay put rather than jump to
                // the old start, which now sits inside unrelated material.
                // Only a removal (a gap or transition delete) leaves the seam.
                _ if track.is_some_and(|track| anchor_survives(track, &g)) => playhead,
                // A gap has no id: any non-media segment under the old time
                // still keeps the playhead put. Identified anchors fall through
                // to the seam when their segment vanished, even if another
                // text/adjustment/gap/transition moved under the old time.
                Some(i)
                    if g.anchored.is_none()
                        && !matches!(project.timeline.tracks[ti].segments[i], Segment::Clip(_)) =>
                {
                    g.at
                }
                _ => g.start,
            }
        }
    };
    pos.clamp(0.0, secs_f64(&project.last_frame()))
}

/// Where the playhead lands after one action — the single policy the TUI,
/// `nile serve` and the CLI all apply. `None` means "leave it alone": a no-op
/// edit must not move it.
///
/// `current` and `anchor` describe the pre-edit state; `ti` is the track the
/// edit ran on. The result is clamped into the post-edit timeline, so a caller
/// may persist it directly.
pub fn land(
    project: &Project,
    current: f64,
    ti: usize,
    anchor: Option<Anchor>,
    action: &Action,
    outcome: &Outcome,
) -> Option<f64> {
    if let Some(frame) = outcome.playhead {
        let at = frame_to_secs(project.fps.as_ref(), frame);
        return Some(at.clamp(0.0, secs_f64(&project.last_frame())));
    }
    if !outcome.changed {
        return None;
    }
    // A track or pool change doesn't move the active track's media, so leave
    // the playhead where it is (just clamped).
    if reanchors(action) {
        // A delete's kind decides the fallback when its clip is gone: a plain
        // delete leaves a gap at the offset, a ripple closes to the seam.
        let delete_ripples = match action {
            Action::Delete { ripple, .. } => Some(*ripple),
            _ => None,
        };
        Some(reanchor(project, current, ti, anchor, delete_ripples))
    } else {
        Some(current.clamp(0.0, secs_f64(&project.last_frame())))
    }
}

/// Landing for an intent/action batch. One action keeps the media-frame
/// reanchor rule; a batch lands on its last explicit frame or clamps.
pub fn land_batch(
    project: &Project,
    current: f64,
    ti: usize,
    anchor: Option<Anchor>,
    actions: &[Action],
    outcome: &Outcome,
) -> Option<f64> {
    if let [action] = actions {
        return land(project, current, ti, anchor, action, outcome);
    }
    if let Some(frame) = outcome.playhead {
        return Some(
            frame_to_secs(project.fps.as_ref(), frame).clamp(0.0, secs_f64(&project.last_frame())),
        );
    }
    outcome
        .changed
        .then(|| current.clamp(0.0, secs_f64(&project.last_frame())))
}

/// Does this action move the active track's media? If not, the playhead stays
/// where it is — an anchor taken against the old active track would otherwise
/// resolve against the wrong one (`track rm` re-indexes).
pub fn reanchors(action: &Action) -> bool {
    // Exhaustive on purpose: a new action must be classified as media-moving
    // or keeping, not silently default to reanchoring (which would resolve an
    // anchor against the wrong track after a re-index).
    match action {
        Action::TrackAdd { .. }
        | Action::TrackMute { .. }
        | Action::TrackSync { .. }
        | Action::TrackRm { .. }
        | Action::AssetRm { .. }
        | Action::AnnotationAdd { .. }
        | Action::AnnotationAddAt { .. }
        | Action::AnnotationAddSequence { .. }
        | Action::AnnotationRetitle { .. }
        | Action::AnnotationRetarget { .. }
        | Action::AnnotationRemove { .. }
        | Action::AnnotationResolve { .. }
        | Action::EffectKey { .. }
        | Action::SetText { .. }
        | Action::Yank { .. }
        | Action::YankRange { .. }
        | Action::Link { .. }
        | Action::Unlink { .. }
        | Action::Undo
        | Action::Redo => false,
        Action::TrimIn { .. }
        | Action::TrimOut { .. }
        | Action::Split { .. }
        | Action::SplitAll { .. }
        | Action::InsertGap { .. }
        | Action::Delete { .. }
        | Action::Paste { .. }
        | Action::DeleteRange { .. }
        | Action::PasteRange { .. }
        | Action::ReplaceRange { .. }
        | Action::AddText { .. }
        | Action::AddAdjustment { .. }
        | Action::AddLinked { .. }
        | Action::SetSpeed { .. }
        | Action::Extend { .. }
        | Action::Transition { .. }
        | Action::AddEffect { .. }
        | Action::RemoveEffect { .. }
        | Action::ClearEffects { .. }
        | Action::PurgeStumps { .. } => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::annotation::{Anchor as AnnotationAnchor, AnnotationKind, SourceRef};
    use nle_core::timeline::{
        AdjustmentSegment, Clip, Ease, Gap, TextSegment, TextStyle, Timeline, TrackKind,
    };
    use nle_core::{Edge, Target};

    /// The keep list in `reanchors` is the contract, so every excluded
    /// variant must classify as "leave it put". `TrackRm` is the
    /// discriminating case: it re-indexes the track list, so an anchor taken
    /// against the old active track would resolve against the wrong one.
    /// The positive control keeps the test from passing if `reanchors` were
    /// reduced to `false`.
    #[test]
    fn non_media_actions_do_not_reanchor() {
        let excluded = [
            Action::TrackAdd {
                kind: TrackKind::Video,
            },
            Action::TrackMute { track: 0 },
            Action::TrackSync {
                track: 0,
                sync: false,
            },
            Action::TrackRm { track: 1 },
            Action::AssetRm { id: 1 },
            Action::AnnotationAdd {
                anchor: AnnotationAnchor::Source {
                    source: SourceRef::Asset { id: 1 },
                    time: Seconds::from_integer(0),
                },
                kind: AnnotationKind::Marker { text: None },
            },
            Action::AnnotationAddAt {
                track: 0,
                at: 1.0,
                to: None,
                kind: AnnotationKind::Marker { text: None },
            },
            Action::AnnotationAddSequence {
                at: 1.0,
                kind: AnnotationKind::Marker { text: None },
            },
            Action::AnnotationRetitle {
                id: 1,
                text: "renamed".into(),
            },
            Action::AnnotationRetarget {
                id: 1,
                anchor: AnnotationAnchor::Sequence {
                    time: Seconds::from_integer(0),
                },
            },
            Action::AnnotationRemove { id: 1 },
            Action::AnnotationResolve { id: 1 },
            Action::EffectKey {
                track: 0,
                clip: 1,
                at: 1.0,
                params: nle_core::action::EffectKeyParams::Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 50.0,
                    h: 50.0,
                },
                ease: Ease::Linear,
            },
            Action::Yank {
                track: 0,
                target: Target::Clip(1),
            },
            Action::YankRange {
                track: 0,
                start: 0,
                end: 1,
            },
            Action::SetText {
                track: 0,
                target: Target::Clip(1),
                text: "new".into(),
                style: nle_core::timeline::TextStyle::default(),
            },
            Action::Link { clips: vec![1, 2] },
            Action::Unlink { clip: 1 },
            Action::Undo,
            Action::Redo,
        ];
        for action in &excluded {
            assert!(!reanchors(action), "{action:?} leaves the playhead put");
        }
        // A media edit still takes the anchor branch; adding a text ripples
        // the track like any insert.
        assert!(reanchors(&Action::Delete {
            track: 0,
            target: Target::At(4.0),
            ripple: true,
        }));
        assert!(reanchors(&Action::AddText {
            track: 0,
            at: 1.0,
            len: nle_core::TextLen::Frames(30),
            text: "title".into(),
            style: nle_core::timeline::TextStyle::default(),
        }));
        // Every catalog slot must be classified: a new track-list action that
        // forgets the exclude table would otherwise default to reanchoring.
        let excluded_slots: HashSet<usize> = excluded.iter().map(Action::slot).collect();
        for action in nle_core::action::sample_actions() {
            let slot = action.slot();
            assert_eq!(
                reanchors(&action),
                !excluded_slots.contains(&slot),
                "slot {slot} is missing from the reanchor table: {action:?}"
            );
        }
    }

    fn shortened_project() -> Project {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        p.timeline = Timeline {
            tracks: vec![Track {
                kind: TrackKind::Video,
                muted: false,
                sync: true,
                segments: vec![Segment::Gap(Gap {
                    duration: Seconds::from_integer(2),
                })],
            }],
        };
        p
    }

    /// A read (`Yank`/`YankRange`, an unchanged retime) reports `changed:
    /// false`, and `land` must return `None` rather than running the anchor
    /// policy. The anchor below would move 1.5 → 1.0 if it leaked through.
    #[test]
    fn an_unchanged_outcome_does_not_reanchor() {
        let project = shortened_project();
        let anchor = Some(Anchor::Gap(GapAnchor {
            start: 0.0,
            at: 1.0,
            anchored: None,
            left: None,
            right: None,
            dur: Seconds::from_integer(2),
        }));
        let landed = land(
            &project,
            1.5,
            0,
            anchor,
            &Action::Yank {
                track: 0,
                target: Target::At(1.0),
            },
            &Outcome {
                desc: "yank".into(),
                changed: false,
                playhead: None,
            },
        );
        assert_eq!(landed, None, "a no-op leaves the playhead to its caller");
    }

    #[test]
    fn a_batch_clamps_instead_of_reanchoring() {
        let project = shortened_project(); // 2 s
        let last = secs_f64(&project.last_frame());
        let anchor = Some(Anchor::Gap(GapAnchor {
            start: 0.0,
            at: 1.0,
            anchored: None,
            left: None,
            right: None,
            dur: Seconds::from_integer(2),
        }));
        let actions = [
            Action::Delete {
                track: 0,
                target: Target::At(1.0),
                ripple: true,
            },
            Action::Delete {
                track: 0,
                target: Target::At(1.0),
                ripple: true,
            },
        ];
        let landed = land_batch(
            &project,
            6.0,
            0,
            anchor,
            &actions,
            &Outcome {
                desc: "batch".into(),
                changed: true,
                playhead: None,
            },
        );
        assert_eq!(
            landed,
            Some(last),
            "a multi-action batch clamps the cursor, never reanchoring the old media"
        );
    }

    #[test]
    fn non_media_anchors_identify_moved_segments_and_trailing_ends() {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let clip = |id, out: i64| {
            Segment::Clip(Clip::new(
                id,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(out),
            ))
        };
        let text = |id, dur: i64| {
            Segment::Text(TextSegment {
                id,
                duration: Seconds::from_integer(dur),
                text: "T".into(),
                style: TextStyle::default(),
            })
        };
        let adjustment = |id, dur: i64| {
            Segment::Adjustment(AdjustmentSegment {
                id,
                duration: Seconds::from_integer(dur),
                effects: Vec::new(),
            })
        };

        // A surviving text moved left by a ripple keeps the playhead put; a
        // removed text falls back to its seam.
        p.timeline.tracks[0].segments = vec![clip(1, 2), text(3, 2), clip(2, 2)];
        let anchor = edit_anchor(&p, 3.5, 0);
        assert!(
            matches!(
                anchor,
                Some(Anchor::Gap(GapAnchor {
                    anchored: Some(AnchoredSegment::Text(3)),
                    ..
                }))
            ),
            "{anchor:?}"
        );
        let mut moved = p.clone();
        moved.timeline.tracks[0].segments = vec![text(3, 2), clip(2, 2)];
        assert_eq!(reanchor(&moved, 3.5, 0, anchor, None), 3.5);
        let mut removed = p.clone();
        removed.timeline.tracks[0].segments = vec![clip(1, 2), clip(2, 2)];
        assert_eq!(
            reanchor(&removed, 3.5, 0, anchor, None),
            2.0,
            "a removed text leaves its seam"
        );

        // The same identity rule covers adjustment layers.
        let mut a = p.clone();
        a.timeline.tracks[0].segments = vec![clip(1, 2), adjustment(4, 2), clip(2, 2)];
        let anchor_a = edit_anchor(&a, 3.5, 0);
        assert!(
            matches!(
                anchor_a,
                Some(Anchor::Gap(GapAnchor {
                    anchored: Some(AnchoredSegment::Adjustment(4)),
                    ..
                }))
            ),
            "{anchor_a:?}"
        );
        let mut a_moved = a.clone();
        a_moved.timeline.tracks[0].segments = vec![adjustment(4, 2), clip(2, 2)];
        assert_eq!(reanchor(&a_moved, 3.5, 0, anchor_a, None), 3.5);

        // Text/adjustment ending at the timeline end still anchor there.
        let mut t = p.clone();
        t.timeline.tracks[0].segments = vec![clip(1, 2), text(3, 2)];
        assert!(matches!(
            edit_anchor(&t, 4.0, 0),
            Some(Anchor::Gap(GapAnchor {
                anchored: Some(AnchoredSegment::Text(3)),
                ..
            }))
        ));
        t.timeline.tracks[0].segments = vec![clip(1, 2), adjustment(5, 2)];
        assert!(matches!(
            edit_anchor(&t, 4.0, 0),
            Some(Anchor::Gap(GapAnchor {
                anchored: Some(AnchoredSegment::Adjustment(5)),
                ..
            }))
        ));
    }

    #[test]
    fn a_deleted_text_with_another_non_media_segment_under_t_leaves_its_seam() {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let clip = |id, out: i64| {
            Segment::Clip(Clip::new(
                id,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(out),
            ))
        };
        let text = |id, dur: i64| {
            Segment::Text(TextSegment {
                id,
                duration: Seconds::from_integer(dur),
                text: "T".into(),
                style: TextStyle::default(),
            })
        };
        let adjustment = |id, dur: i64| {
            Segment::Adjustment(AdjustmentSegment {
                id,
                duration: Seconds::from_integer(dur),
                effects: Vec::new(),
            })
        };

        // Text #3 is removed by a ripple delete while Text #4 moves under the
        // old playhead time; that unrelated text must not hide the removal.
        p.timeline.tracks[0].segments = vec![clip(1, 2), text(3, 2), text(4, 2)];
        let anchor = edit_anchor(&p, 3.0, 0);
        assert!(matches!(
            anchor,
            Some(Anchor::Gap(GapAnchor {
                anchored: Some(AnchoredSegment::Text(3)),
                ..
            }))
        ));
        let mut removed = p.clone();
        removed.timeline.tracks[0].segments = vec![clip(1, 2), text(4, 2)];
        assert_eq!(
            reanchor(&removed, 3.0, 0, anchor, None),
            2.0,
            "the deleted text leaves its seam even under another text"
        );

        // The same applies to an adjustment anchor over a replacement text.
        let mut a = p.clone();
        a.timeline.tracks[0].segments = vec![clip(1, 2), adjustment(5, 2), clip(2, 2)];
        let anchor_a = edit_anchor(&a, 3.0, 0);
        assert!(matches!(
            anchor_a,
            Some(Anchor::Gap(GapAnchor {
                anchored: Some(AnchoredSegment::Adjustment(5)),
                ..
            }))
        ));
        let mut a_removed = a.clone();
        a_removed.timeline.tracks[0].segments = vec![clip(1, 2), text(4, 2), clip(2, 2)];
        assert_eq!(
            reanchor(&a_removed, 3.0, 0, anchor_a, None),
            2.0,
            "the deleted adjustment leaves its seam even under another text"
        );
    }

    /// A media edit with no anchor (the extend-mode commit path) still
    /// clamps its landing: `reanchor`'s no-anchor return cannot bypass the
    /// `last_frame` bound.
    #[test]
    fn a_no_anchor_edit_clamps_to_last_frame() {
        let project = shortened_project(); // 2 s
        let last = secs_f64(&project.last_frame());
        assert!(last < 6.0, "the pre-edit cursor is past the end");
        let landed = land(
            &project,
            6.0,
            0,
            None,
            &Action::Extend {
                track: 0,
                target: Target::Clip(1),
                edge: Edge::Out,
                to: 7.0,
                ripple: false,
            },
            &Outcome {
                desc: "extend".into(),
                changed: true,
                playhead: None,
            },
        );
        assert_eq!(landed, Some(last), "clamped to the final frame");
    }

    /// `land`'s own clamp: a recorded undo/redo frame past the shortened
    /// timeline's final frame lands on `last_frame`, never `end`. The
    /// end-to-end counterpart is
    /// `tui::tests::playhead::redo_restores_the_clamped_pre_edit_position`,
    /// which also sees `persist_playhead`'s `set_playhead` clamp.
    #[test]
    fn a_restored_frame_past_the_end_clamps_to_last_frame() {
        let project = shortened_project(); // 2 s
        let last = secs_f64(&project.last_frame());
        assert!(last < 6.0, "the recorded frame is past the end");
        let landed = land(
            &project,
            6.0,
            0,
            None,
            &Action::Undo,
            &Outcome {
                desc: "undo".into(),
                changed: true,
                playhead: Some(180), // 6 s at 30 fps
            },
        );
        assert_eq!(landed, Some(last), "clamped to the final frame");
    }
}
