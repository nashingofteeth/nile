//! Linked range edits: split every group member at the selected range
//! boundaries and lift/extract only the inside, preserving the outside.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::edit::{self, EditError};
use crate::project::{LinkId, Project};
use crate::time::Seconds;
use crate::timeline::{Clip, Segment};

use super::{
    LinkedPlan, members_of, peer_transitions, replace_track_ops, segment_link,
    transition_touches_link,
};

type TrackCuts = BTreeMap<usize, Vec<(Seconds, Seconds, LinkId)>>;

// -------------------------------------------------------------------- range

/// Plan `DeleteRange` when the selected range includes linked clips. The
/// selected track keeps its range-delete result; every other member is cut at
/// the range boundaries and only the overlap with the range is lifted or
/// extracted. Left remainders keep the group; right remainders get one fresh
/// link id per group.
pub(crate) fn delete_range_plan(
    project: &Project,
    track: usize,
    start: usize,
    end: usize,
    ripple: bool,
) -> Result<Option<LinkedPlan>, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    if let Some(index) = [end, start]
        .into_iter()
        .find(|index| *index >= tr.segments.len())
    {
        return Err(EditError::SegmentNotFound(index));
    }
    if start > end {
        return Err(EditError::SegmentNotFound(start));
    }
    let mut first = start;
    let mut last = end;
    if first > 0 && matches!(tr.segments[first - 1], Segment::Transition(_)) {
        first -= 1;
    }
    if last + 1 < tr.segments.len() && matches!(tr.segments[last + 1], Segment::Transition(_)) {
        last += 1;
    }
    let mut triggered = BTreeSet::new();
    for seg in &tr.segments[first..=last] {
        if let Some(link) = segment_link(seg) {
            triggered.insert(link);
        }
    }
    let mut peer_ids = BTreeSet::new();
    for (i, seg) in tr.segments.iter().enumerate().take(last + 1).skip(first) {
        if matches!(seg, Segment::Transition(_)) && transition_touches_link(project, track, i) {
            peer_ids.extend(peer_transitions(project, track, i)?);
        }
    }
    if triggered.is_empty() && peer_ids.is_empty() {
        return Ok(None);
    }
    let span_start = tr.start_of(first);
    let span_end = tr.start_of(last) + tr.segments[last].duration();
    let selected = edit::delete_range_on(project, track, start, end, ripple)?;
    let mut post = project.clone();
    for op in &selected.ops {
        op.apply(&mut post)?;
    }
    let mut next_id = project.next_clip_id().ok();
    let mut next_link = project.next_link_id().ok().map(LinkId::get);
    let mut right_links: BTreeMap<LinkId, LinkId> = BTreeMap::new();
    for link in &triggered {
        right_links.insert(*link, Project::take_link_id(&mut next_link)?);
    }
    let cuts_by_track: TrackCuts = overlap_cuts(project, &triggered, track, span_start, span_end)?;
    for (ti, cuts) in &cuts_by_track {
        let before = &project.timeline.tracks[*ti].segments;
        let after = transform_track(TransformArgs {
            project,
            track: *ti,
            cuts,
            ripple,
            right_links: &right_links,
            next_id: &mut next_id,
        })?;
        if after != *before
            && let Some(target) = post.timeline.track_mut(*ti)
        {
            target.segments = after;
        }
    }
    let mut peer_tracks = HashSet::new();
    for (pt, id) in peer_ids {
        if let Some(idx) = find_transition_index(&post, pt, id) {
            let batch = edit::delete_range_on(&post, pt, idx, idx, ripple)?;
            for op in &batch.ops {
                op.apply(&mut post)?;
            }
            peer_tracks.insert(pt);
        }
    }
    let restored = super::blend_audio::restore_removed_transitions(project, &mut post)?;
    // Clear links left with no distinct-track partner after splits/removals.
    for link in triggered {
        normalize_link(&mut post, link);
        if let Some(new) = right_links.get(&link) {
            normalize_link(&mut post, *new);
        }
    }
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    for ti in 0..project.timeline.tracks.len() {
        let before = &project.timeline.tracks[ti].segments;
        let after = &post.timeline.tracks[ti].segments;
        if before != after {
            ops.extend(replace_track_ops(ti, before, after));
            touched.insert(ti);
        }
    }
    let desc = format!(
        "{} (linked {} clips affected)",
        selected.desc,
        triggered_count(project, start, end, track)
    );
    let mut skip_sync: HashSet<usize> = cuts_by_track.keys().copied().collect();
    skip_sync.insert(track);
    skip_sync.extend(restored);
    skip_sync.extend(peer_tracks);
    Ok(Some(LinkedPlan {
        ops,
        touched,
        skip_sync,
        desc,
    }))
}

fn find_transition_index(project: &Project, track: usize, id: u32) -> Option<usize> {
    let tr = project.timeline.track(track)?;
    tr.segments
        .iter()
        .position(|seg| matches!(seg, Segment::Transition(t) if t.id == id))
}

fn overlap_cuts(
    project: &Project,
    triggered: &BTreeSet<LinkId>,
    skip_track: usize,
    span_start: Seconds,
    span_end: Seconds,
) -> Result<TrackCuts, EditError> {
    let mut cuts: TrackCuts = BTreeMap::new();
    for link in triggered {
        for m in members_of(project, *link)? {
            if m.track == skip_track {
                continue;
            }
            let tr = project
                .timeline
                .track(m.track)
                .ok_or(EditError::TrackNotFound(m.track))?;
            let idx = tr
                .clip_index(m.clip.id)
                .ok_or(EditError::ClipNotFound(m.clip.id))?;
            let a = tr.start_of(idx);
            let b = a + tr.segments[idx].duration();
            if a < span_end && b > span_start {
                cuts.entry(m.track)
                    .or_default()
                    .push((a.max(span_start), b.min(span_end), *link));
            }
        }
    }
    Ok(cuts)
}

fn triggered_count(project: &Project, start: usize, end: usize, track: usize) -> usize {
    project
        .timeline
        .track(track)
        .map(|tr| {
            tr.segments[start.min(tr.segments.len().saturating_sub(1))
                ..=end.min(tr.segments.len().saturating_sub(1))]
                .iter()
                .filter(|s| segment_link(s).is_some())
                .count()
        })
        .unwrap_or(0)
}

fn slice_clip(c: &Clip, from: Seconds, to: Seconds, id: u32) -> Result<Clip, EditError> {
    let mut piece = c.split_right_at(from)?;
    piece.asset_out = c.split_left_at(to)?.asset_out;
    piece.id = id;
    Ok(piece)
}

fn split_clip_pieces(
    clip: &Clip,
    dur: Seconds,
    overlaps: &[(Seconds, Seconds, LinkId)],
    right_links: &BTreeMap<LinkId, LinkId>,
    next_id: &mut Option<u32>,
) -> Result<Vec<(Segment, bool)>, EditError> {
    let mut pieces = Vec::new();
    let mut pos = Seconds::from_integer(0);
    let mut last_link = None;
    for &(lo, hi, link) in overlaps {
        if lo > pos {
            let keep = pieces.is_empty();
            let id = if keep {
                clip.id
            } else {
                Project::take_clip_id(next_id)?
            };
            pieces.push((Segment::Clip(slice_clip(clip, pos, lo, id)?), false));
        }
        let id = Project::take_clip_id(next_id)?;
        pieces.push((Segment::Clip(slice_clip(clip, lo, hi, id)?), true));
        pos = hi;
        last_link = Some(link);
    }
    if pos < dur {
        let id = Project::take_clip_id(next_id)?;
        let mut right = slice_clip(clip, pos, dur, id)?;
        if let Some(link) = last_link {
            right.link = right_links.get(&link).copied();
        }
        pieces.push((Segment::Clip(right), false));
    }
    Ok(pieces)
}

struct TransformArgs<'a> {
    project: &'a Project,
    track: usize,
    cuts: &'a [(Seconds, Seconds, LinkId)],
    ripple: bool,
    right_links: &'a BTreeMap<LinkId, LinkId>,
    next_id: &'a mut Option<u32>,
}

fn transform_track(args: TransformArgs<'_>) -> Result<Vec<Segment>, EditError> {
    let TransformArgs {
        project,
        track: ti,
        cuts,
        ripple,
        right_links,
        next_id,
    } = args;
    let before = &project.timeline.tracks[ti].segments;
    let mut split = Vec::new();
    let mut selected = Vec::new();
    let mut cursor = Seconds::from_integer(0);
    for seg in before {
        let dur = seg.duration();
        let seg_end = cursor + dur;
        if let Segment::Clip(c) = seg {
            let mut overlaps: Vec<(Seconds, Seconds, LinkId)> = cuts
                .iter()
                .filter(|(lo, hi, _)| *lo < seg_end && *hi > cursor)
                .map(|(lo, hi, link)| {
                    let lo = if *lo > cursor { *lo } else { cursor };
                    let hi = if *hi < seg_end { *hi } else { seg_end };
                    (lo - cursor, hi - cursor, *link)
                })
                .collect();
            overlaps.sort_by_key(|o| o.0);
            if !overlaps.is_empty() {
                for (piece, in_range) in split_clip_pieces(c, dur, &overlaps, right_links, next_id)?
                {
                    split.push(piece);
                    selected.push(in_range);
                }
                cursor = seg_end;
                continue;
            }
        }
        split.push(seg.clone());
        selected.push(false);
        cursor = seg_end;
    }
    for i in 0..split.len() {
        if !matches!(split[i], Segment::Transition(_)) {
            continue;
        }
        let next_to = (i > 0 && selected[i - 1]) || (i + 1 < split.len() && selected[i + 1]);
        if next_to {
            selected[i] = true;
        }
    }
    for i in 1..split.len().saturating_sub(1) {
        if matches!(split[i], Segment::Gap(_)) && selected[i - 1] && selected[i + 1] {
            selected[i] = true;
        }
    }
    let mut groups = Vec::new();
    let mut i = 0;
    while i < split.len() {
        if selected[i] {
            let start = i;
            while i + 1 < split.len() && selected[i + 1] {
                i += 1;
            }
            groups.push((start, i));
        }
        i += 1;
    }
    if groups.is_empty() {
        return Ok(before.clone());
    }
    let mut temp = project.clone();
    temp.timeline.tracks[ti].segments = split;
    for (start, end) in groups.into_iter().rev() {
        let batch = edit::delete_range_on(&temp, ti, start, end, ripple)?;
        for op in &batch.ops {
            op.apply(&mut temp)?;
        }
    }
    Ok(temp.timeline.tracks[ti].segments.clone())
}

fn normalize_link(project: &mut Project, link: LinkId) {
    let mut tracks = Vec::new();
    for (ti, tr) in project.timeline.tracks.iter().enumerate() {
        for seg in &tr.segments {
            if let Segment::Clip(c) = seg
                && c.link == Some(link)
            {
                tracks.push((ti, c.id));
            }
        }
    }
    let distinct: HashSet<usize> = tracks.iter().map(|(ti, _)| *ti).collect();
    if tracks.len() < 2 || distinct.len() != tracks.len() {
        for (ti, id) in tracks {
            if let Some(tr) = project.timeline.track_mut(ti)
                && let Some(index) = tr.clip_index(id)
                && let Segment::Clip(c) = &mut tr.segments[index]
            {
                c.link = None;
            }
        }
    }
}
