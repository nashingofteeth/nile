//! Linked range edits: split every group member at the selected range
//! boundaries and lift/extract only the inside, preserving the outside.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::edit::{self, EditError, EditOp};
use crate::project::{LinkId, Project};
use crate::time::Seconds;
use crate::timeline::{Gap, Segment};

use super::{LinkedPlan, members_of, segment_link};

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
    if triggered.is_empty() {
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
    let mut cuts_by_track: BTreeMap<usize, Vec<(Seconds, Seconds, LinkId)>> = BTreeMap::new();
    for link in &triggered {
        for m in members_of(project, *link)? {
            if m.track == track {
                continue;
            }
            let mtr = project
                .timeline
                .track(m.track)
                .ok_or(EditError::TrackNotFound(m.track))?;
            let idx = mtr
                .clip_index(m.clip.id)
                .ok_or(EditError::ClipNotFound(m.clip.id))?;
            let a = mtr.start_of(idx);
            let b = a + mtr.segments[idx].duration();
            let lo = if a > span_start { a } else { span_start };
            let hi = if b < span_end { b } else { span_end };
            if lo < hi {
                cuts_by_track
                    .entry(m.track)
                    .or_default()
                    .push((lo, hi, *link));
            }
        }
    }
    for (ti, cuts) in &cuts_by_track {
        let before = &project.timeline.tracks[*ti].segments;
        let after = transform_track(before, cuts, ripple, &right_links, &mut next_id, project)?;
        if after != *before
            && let Some(target) = post.timeline.track_mut(*ti)
        {
            target.segments = after;
        }
    }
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
    Ok(Some(LinkedPlan {
        ops,
        touched,
        skip_sync,
        desc,
    }))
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

fn transform_track(
    before: &[Segment],
    cuts: &[(Seconds, Seconds, LinkId)],
    ripple: bool,
    right_links: &BTreeMap<LinkId, LinkId>,
    next_id: &mut Option<u32>,
    _project: &Project,
) -> Result<Vec<Segment>, EditError> {
    let mut after = Vec::with_capacity(before.len());
    let mut cursor = Seconds::from_integer(0);
    for seg in before {
        let dur = seg.duration();
        let seg_end = cursor + dur;
        let overlaps: Vec<(Seconds, Seconds, LinkId)> = cuts
            .iter()
            .filter(|(lo, hi, _)| *lo < seg_end && *hi > cursor)
            .map(|(lo, hi, link)| {
                let lo = if *lo > cursor { *lo } else { cursor };
                let hi = if *hi < seg_end { *hi } else { seg_end };
                (lo - cursor, hi - cursor, *link)
            })
            .collect();
        if overlaps.is_empty() {
            after.push(seg.clone());
            cursor = seg_end;
            continue;
        }
        match seg {
            Segment::Clip(c) => {
                let mut at = Seconds::from_integer(0);
                for (lo, hi, link) in overlaps {
                    if lo > at {
                        let left = c.split_left_at(lo);
                        after.push(Segment::Clip(left));
                    }
                    if !ripple {
                        let gap = hi - lo;
                        if gap > Seconds::from_integer(0) {
                            push_gap(&mut after, gap);
                        }
                    }
                    if hi < dur {
                        let mut right = c.split_right_at(hi);
                        right.id = Project::take_clip_id(next_id)?;
                        right.link = right_links.get(&link).copied();
                        after.push(Segment::Clip(right));
                    }
                    at = hi;
                }
                if at < dur && at == Seconds::from_integer(0) {
                    after.push(seg.clone());
                }
            }
            _ => {
                after.push(seg.clone());
            }
        }
        cursor = seg_end;
    }
    let mut merged: Vec<Segment> = Vec::with_capacity(after.len());
    for seg in after {
        if let (Some(Segment::Gap(prev)), Segment::Gap(next)) = (merged.last_mut(), &seg) {
            prev.duration += next.duration;
        } else {
            merged.push(seg);
        }
    }
    Ok(merged)
}

fn push_gap(after: &mut Vec<Segment>, gap: Seconds) {
    if let Some(Segment::Gap(prev)) = after.last_mut() {
        prev.duration += gap;
    } else {
        after.push(Segment::Gap(Gap { duration: gap }));
    }
}

fn replace_track_ops(track: usize, before: &[Segment], after: &[Segment]) -> Vec<EditOp> {
    let mut ops = Vec::with_capacity(before.len() + after.len());
    for index in (0..before.len()).rev() {
        ops.push(EditOp::Remove {
            track,
            index,
            segment: before[index].clone(),
        });
    }
    for (index, segment) in after.iter().enumerate() {
        ops.push(EditOp::Insert {
            track,
            index,
            segment: segment.clone(),
        });
    }
    ops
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
