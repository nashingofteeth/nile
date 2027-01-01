//! Audio-member compensation for linked transitions: non-video members hold
//! the blend span as a gap and trim their source spans in step. Also restores
//! those trims/gaps when a linked delete/range removes a blend and restores a
//! surviving neighbour's borrowed handle.

use std::collections::{BTreeMap, HashSet};

use crate::edit::EditError;
use crate::project::{LinkId, Project};
use crate::time::{Seconds, checked_add, checked_sub, product_at_least_one};
use crate::timeline::{
    Clip, Gap, Segment, TrackKind, Transition, TransitionSource, checked_source_span,
};

use super::transitions::{clip_index, layout};
use super::{Member, members_of};

fn has_frame(project: &Project, span: Seconds) -> bool {
    project
        .fps
        .is_some_and(|fps| product_at_least_one(&span, &fps))
}

fn side_span(
    project: &Project,
    link: LinkId,
    clip: &Clip,
    dur: Seconds,
) -> Result<Seconds, EditError> {
    let total = clip
        .checked_duration()
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if dur >= total {
        return Err(layout(
            link,
            format!("a transition can't consume linked clip #{} whole", clip.id),
        ));
    }
    let rem = checked_sub(&total, &dur)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if !has_frame(project, rem) {
        return Err(EditError::TooShort);
    }
    checked_source_span(dur, clip.speed)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))
}

pub(super) fn add_audio_track(
    project: &Project,
    track: usize,
    left: Option<&Member>,
    right: Option<&Member>,
    t: Seconds,
    dur: Seconds,
    left_black: bool,
) -> Result<Option<(Vec<Segment>, usize)>, EditError> {
    if left.is_none() && right.is_none() {
        return Ok(None);
    }
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let before = &tr.segments;
    let link = left
        .or(right)
        .and_then(|m| m.clip.link)
        .expect("audio member is linked");
    let mut after = before.clone();
    let mut changed_clips = 0usize;
    let (mut li, mut ri) = (None, None);
    if let Some(member) = left {
        let idx = clip_index(tr, &member.clip, link)?;
        let Segment::Clip(clip) = &before[idx] else {
            return Err(layout(
                link,
                format!("linked clip #{} vanished", member.clip.id),
            ));
        };
        let start = tr.start_of(idx);
        let end = checked_add(&start, &clip.duration())
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if end != t {
            return Err(layout(
                link,
                format!("linked clip #{} does not end at the seam", clip.id),
            ));
        }
        let span = side_span(project, link, clip, dur)?;
        let asset_out = checked_sub(&clip.asset_out, &span)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        after[idx] = Segment::Clip(Clip {
            asset_out,
            ..clip.clone()
        });
        li = Some(idx);
        changed_clips += 1;
    }
    if let Some(member) = right {
        let idx = clip_index(tr, &member.clip, link)?;
        let Segment::Clip(clip) = &before[idx] else {
            return Err(layout(
                link,
                format!("linked clip #{} vanished", member.clip.id),
            ));
        };
        if tr.start_of(idx) != t {
            return Err(layout(
                link,
                format!("linked clip #{} does not start at the seam", clip.id),
            ));
        }
        let span = side_span(project, link, clip, dur)?;
        let asset_in = checked_add(&clip.asset_in, &span)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        after[idx] = Segment::Clip(Clip {
            asset_in,
            ..clip.clone()
        });
        ri = Some(idx);
        changed_clips += 1;
    }
    match (li, ri) {
        (Some(l), Some(r)) => {
            if r != l + 1 {
                return Err(layout(
                    link,
                    "linked audio clips are not adjacent at the seam",
                ));
            }
            after.insert(r, Segment::Gap(Gap { duration: dur }));
        }
        (Some(l), None) => {
            if let Some(Segment::Gap(g)) = after.get_mut(l + 1) {
                g.duration = checked_add(&g.duration, &dur)
                    .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
            } else {
                after.insert(l + 1, Segment::Gap(Gap { duration: dur }));
            }
        }
        (None, Some(r)) => {
            if left_black {
                // A black-left fade inserts its transition before the clip, so
                // the audio gap grows by the blend span and the clip shifts
                // right with the video peer.
                if r > 0
                    && let Some(Segment::Gap(g)) = after.get_mut(r - 1)
                {
                    g.duration = checked_add(&g.duration, &dur)
                        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
                } else {
                    after.insert(r, Segment::Gap(Gap { duration: dur }));
                }
            } else {
                // A clip-left seam keeps the right clip at the seam. Its
                // pre-existing gap must already cover the blend span; do not
                // grow or insert one, which would shift the clip off the video
                // peer.
                let Some(Segment::Gap(g)) = r.checked_sub(1).and_then(|i| before.get(i)) else {
                    return Err(layout(link, "linked audio blend gap is missing"));
                };
                if g.duration < dur {
                    return Err(layout(
                        link,
                        "linked audio blend gap is shorter than the transition",
                    ));
                }
            }
        }
        (None, None) => unreachable!("checked at least one member"),
    }
    Ok(Some((after, changed_clips)))
}

pub(super) struct BlendTimes {
    pub(super) old_dur: Seconds,
    pub(super) new_dur: Seconds,
    pub(super) trans_start: Seconds,
    pub(super) trans_end: Seconds,
    pub(super) left_black: bool,
}

fn check_side_frame(project: &Project, clip: &Clip) -> Result<(), EditError> {
    let rem = clip
        .checked_duration()
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if has_frame(project, rem) {
        Ok(())
    } else {
        Err(EditError::TooShort)
    }
}

fn edit_side_clip(
    project: &Project,
    link: LinkId,
    clip: &Clip,
    delta: Seconds,
    outgoing: bool,
) -> Result<Clip, EditError> {
    let src_delta = checked_source_span(delta, clip.speed)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    let after = if outgoing {
        let asset_out = checked_sub(&clip.asset_out, &src_delta)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if asset_out <= clip.asset_in {
            return Err(layout(
                link,
                format!("linked clip #{} has no more tail", clip.id),
            ));
        }
        if src_delta < Seconds::from_integer(0)
            && let Some(asset) = project.asset(clip.asset)
            && let Some(duration) = asset.duration()
            && asset_out > duration
        {
            return Err(layout(
                link,
                format!("linked clip #{} has no more tail", clip.id),
            ));
        }
        Clip {
            asset_out,
            ..clip.clone()
        }
    } else {
        let asset_in = checked_add(&clip.asset_in, &src_delta)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if asset_in < Seconds::from_integer(0) || asset_in >= clip.asset_out {
            return Err(layout(
                link,
                format!("linked clip #{} has no more head", clip.id),
            ));
        }
        Clip {
            asset_in,
            ..clip.clone()
        }
    };
    check_side_frame(project, &after)?;
    Ok(after)
}

pub(super) fn edit_audio_track(
    project: &Project,
    track: usize,
    left: Option<&Member>,
    right: Option<&Member>,
    times: BlendTimes,
) -> Result<Option<(Vec<Segment>, usize)>, EditError> {
    let BlendTimes {
        old_dur,
        new_dur,
        trans_start,
        trans_end,
        left_black,
    } = times;
    if left.is_none() && right.is_none() {
        return Ok(None);
    }
    let delta = checked_sub(&new_dur, &old_dur)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if delta == Seconds::from_integer(0) {
        return Ok(None);
    }
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let before = &tr.segments;
    let link = left
        .or(right)
        .and_then(|m| m.clip.link)
        .expect("audio member is linked");
    let mut after = before.clone();
    let mut changed = 0usize;
    let (mut li, mut ri) = (None, None);
    if let Some(member) = left {
        let idx = clip_index(tr, &member.clip, link)?;
        let Segment::Clip(clip) = &before[idx] else {
            return Err(layout(
                link,
                format!("linked clip #{} vanished", member.clip.id),
            ));
        };
        let end = tr.start_of(idx) + clip.duration();
        if end != trans_start {
            return Err(layout(
                link,
                format!("linked clip #{} is not beside the blend", clip.id),
            ));
        }
        after[idx] = Segment::Clip(edit_side_clip(project, link, clip, delta, true)?);
        li = Some(idx);
        changed += 1;
    }
    if let Some(member) = right {
        let idx = clip_index(tr, &member.clip, link)?;
        let Segment::Clip(clip) = &before[idx] else {
            return Err(layout(
                link,
                format!("linked clip #{} vanished", member.clip.id),
            ));
        };
        if tr.start_of(idx) != trans_end {
            return Err(layout(
                link,
                format!("linked clip #{} is not beside the blend", clip.id),
            ));
        }
        after[idx] = Segment::Clip(edit_side_clip(project, link, clip, delta, false)?);
        ri = Some(idx);
        changed += 1;
    }
    let gap_index = if let Some(l) = li {
        let gi = l + 1;
        if let Some(r) = ri
            && r != gi + 1
        {
            return Err(layout(link, "linked audio blend gap is missing"));
        }
        gi
    } else if let Some(r) = ri {
        r.checked_sub(1)
            .ok_or_else(|| layout(link, "linked audio blend gap is missing"))?
    } else {
        unreachable!("checked at least one member");
    };
    if li.is_none() && !left_black {
        // Clip-left right-only audio keeps the right clip on the seam, so its
        // pre-existing gap must cover both old and new blend spans and stays
        // unchanged.
        let Some(Segment::Gap(gap)) = before.get(gap_index) else {
            return Err(layout(link, "linked audio blend gap is missing"));
        };
        if gap.duration < old_dur || gap.duration < new_dur {
            return Err(layout(
                link,
                "linked audio blend gap is shorter than the transition",
            ));
        }
        return Ok(Some((after, changed)));
    }
    let Some(Segment::Gap(gap)) = after.get_mut(gap_index) else {
        return Err(layout(link, "linked audio blend gap is missing"));
    };
    gap.duration = checked_add(&gap.duration, &delta)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if gap.duration <= Seconds::from_integer(0) {
        return Err(layout(link, "linked audio blend gap collapsed"));
    }
    Ok(Some((after, changed)))
}

fn find_clip_on_track(track: &crate::timeline::Track, id: u32) -> Option<Clip> {
    let index = track.clip_index(id)?;
    match track.segments.get(index) {
        Some(Segment::Clip(c)) => Some(c.clone()),
        _ => None,
    }
}

fn clip_index_in(segments: &[Segment], id: u32) -> Option<usize> {
    segments
        .iter()
        .position(|seg| matches!(seg, Segment::Clip(c) if c.id == id))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum RestoreSide {
    LeftTail,
    RightHead,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TransitionKey {
    left: Option<u32>,
    right: Option<u32>,
    num: i64,
    den: i64,
}

struct SemanticRestore {
    key: TransitionKey,
    left: Option<(LinkId, RestoreSide)>,
    right: Option<(LinkId, RestoreSide)>,
    dur: Seconds,
    left_black: bool,
    left_clip_link: Option<LinkId>,
    mixed_left: bool,
}

struct RestoreRequest {
    clip_id: u32,
    side: RestoreSide,
    dur: Seconds,
    key: TransitionKey,
    link: LinkId,
    gap_adjust: bool,
}

struct OriginalTransition {
    trans: Transition,
    left: Option<Clip>,
    right: Option<Clip>,
}

fn original_transitions(project: &Project) -> Vec<OriginalTransition> {
    let mut originals = Vec::new();
    for tr in &project.timeline.tracks {
        for (i, seg) in tr.segments.iter().enumerate() {
            let Segment::Transition(t) = seg else {
                continue;
            };
            let clip_before = |j: Option<usize>| {
                j.and_then(|j| tr.segments.get(j)).and_then(|s| match s {
                    Segment::Clip(c) => Some(c.clone()),
                    _ => None,
                })
            };
            originals.push(OriginalTransition {
                trans: t.clone(),
                left: clip_before(i.checked_sub(1)),
                right: clip_before(Some(i + 1)),
            });
        }
    }
    originals
}

fn restored_left(orig: &OriginalTransition, post: &Project) -> Option<LinkId> {
    let left = orig.left.as_ref()?;
    let TransitionSource::Clip {
        asset,
        src_in,
        src_out,
        ..
    } = &orig.trans.a
    else {
        return None;
    };
    if *asset != left.asset || left.asset_out != *src_in {
        return None;
    }
    let link = left.link?;
    let found = post
        .timeline
        .tracks
        .iter()
        .find_map(|tr| find_clip_on_track(tr, left.id).map(|c| (tr.kind, c)))?;
    (found.0 == TrackKind::Video
        && found.1.asset_out == *src_out
        && found.1.asset_out != left.asset_out)
        .then_some(link)
}

fn restored_right(orig: &OriginalTransition, post: &Project) -> Option<LinkId> {
    let right = orig.right.as_ref()?;
    let TransitionSource::Clip {
        asset,
        src_in,
        src_out,
        ..
    } = &orig.trans.b
    else {
        return None;
    };
    if *asset != right.asset || right.asset_in != *src_out {
        return None;
    }
    let link = right.link?;
    let found = post
        .timeline
        .tracks
        .iter()
        .find_map(|tr| find_clip_on_track(tr, right.id).map(|c| (tr.kind, c)))?;
    (found.0 == TrackKind::Video
        && found.1.asset_in == *src_in
        && found.1.asset_in != right.asset_in)
        .then_some(link)
}

fn collect_restorations(project: &Project, post: &Project) -> Vec<SemanticRestore> {
    let originals = original_transitions(project);
    if originals.is_empty() {
        return Vec::new();
    }
    let live: HashSet<u32> = post
        .timeline
        .tracks
        .iter()
        .flat_map(|tr| tr.segments.iter())
        .filter_map(|seg| match seg {
            Segment::Transition(t) => Some(t.id),
            _ => None,
        })
        .collect();
    let mut merged: std::collections::BTreeMap<TransitionKey, SemanticRestore> =
        std::collections::BTreeMap::new();
    for orig in &originals {
        if live.contains(&orig.trans.id) {
            continue;
        }
        let left = restored_left(orig, post).map(|l| (l, RestoreSide::LeftTail));
        let right = restored_right(orig, post).map(|l| (l, RestoreSide::RightHead));
        if left.is_none() && right.is_none() {
            continue;
        }
        let dur = orig.trans.dur;
        let left_black = matches!(orig.trans.a, TransitionSource::Black);
        let left_clip_link = orig.left.as_ref().and_then(|c| c.link);
        let key = TransitionKey {
            left: left.map(|(l, _)| l.get()),
            right: right.map(|(l, _)| l.get()),
            num: *dur.numer(),
            den: *dur.denom(),
        };
        match merged.entry(key.clone()) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let existing = entry.get_mut();
                if existing.left_black != left_black || existing.left_clip_link != left_clip_link {
                    existing.mixed_left = true;
                }
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(SemanticRestore {
                    key,
                    left,
                    right,
                    dur,
                    left_black,
                    left_clip_link,
                    mixed_left: false,
                });
            }
        }
    }
    merged.into_values().collect()
}

fn restore_edge_clip(
    project: &Project,
    link: LinkId,
    clip: &Clip,
    side: RestoreSide,
    dur: Seconds,
) -> Result<Clip, EditError> {
    let src_delta = checked_source_span(dur, clip.speed)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    match side {
        RestoreSide::LeftTail => {
            let asset_out = checked_add(&clip.asset_out, &src_delta)
                .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
            if let Some(asset) = project.asset(clip.asset)
                && let Some(duration) = asset.duration()
                && asset_out > duration
            {
                return Err(layout(
                    link,
                    format!("linked clip #{} cannot restore its blend tail", clip.id),
                ));
            }
            Ok(Clip {
                asset_out,
                ..clip.clone()
            })
        }
        RestoreSide::RightHead => {
            let asset_in = checked_sub(&clip.asset_in, &src_delta)
                .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
            if asset_in < Seconds::from_integer(0) || asset_in >= clip.asset_out {
                return Err(layout(
                    link,
                    format!("linked clip #{} cannot restore its blend head", clip.id),
                ));
            }
            Ok(Clip {
                asset_in,
                ..clip.clone()
            })
        }
    }
}

fn apply_track_restores(
    project: &mut Project,
    track: usize,
    requests: Vec<RestoreRequest>,
) -> Result<(), EditError> {
    let before = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .segments
        .clone();
    let mut segments = before.clone();
    let mut gap_keys: BTreeMap<usize, BTreeMap<TransitionKey, Seconds>> = BTreeMap::new();
    for req in &requests {
        let idx = clip_index_in(&before, req.clip_id).ok_or_else(|| {
            layout(
                req.link,
                format!("linked audio clip #{} is missing", req.clip_id),
            )
        })?;
        if req.gap_adjust {
            let gap_index = match req.side {
                RestoreSide::LeftTail => idx + 1,
                RestoreSide::RightHead => idx.checked_sub(1).ok_or_else(|| {
                    layout(req.link, "linked audio blend gap is missing its neighbour")
                })?,
            };
            if !matches!(before.get(gap_index), Some(Segment::Gap(_))) {
                return Err(layout(req.link, "linked audio blend gap is missing"));
            }
            gap_keys
                .entry(gap_index)
                .or_default()
                .entry(req.key.clone())
                .or_insert(req.dur);
        }
        let current_idx = clip_index_in(&segments, req.clip_id)
            .ok_or_else(|| layout(req.link, "linked audio clip vanished during restoration"))?;
        let Segment::Clip(clip) = &segments[current_idx] else {
            return Err(layout(req.link, "linked audio clip vanished"));
        };
        let restored = restore_edge_clip(project, req.link, clip, req.side, req.dur)?;
        segments[current_idx] = Segment::Clip(restored);
    }
    let mut reductions: BTreeMap<usize, Seconds> = BTreeMap::new();
    for (gap_index, keys) in gap_keys {
        let mut total = Seconds::from_integer(0);
        for dur in keys.values() {
            total = checked_add(&total, dur)
                .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        }
        reductions.insert(gap_index, total);
    }
    for (gap_index, reduction) in reductions.into_iter().rev() {
        let Some(Segment::Gap(gap)) = segments.get(gap_index) else {
            return Err(EditError::InvalidSegment(
                "linked audio blend gap vanished".to_string(),
            ));
        };
        let remaining = checked_sub(&gap.duration, &reduction)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if remaining < Seconds::from_integer(0) {
            return Err(EditError::InvalidSegment(
                "linked audio blend gap is shorter than the blend".to_string(),
            ));
        }
        if remaining == Seconds::from_integer(0) {
            segments.remove(gap_index);
        } else if let Some(Segment::Gap(gap)) = segments.get_mut(gap_index) {
            gap.duration = remaining;
        }
    }
    if let Some(tr) = project.timeline.track_mut(track) {
        tr.segments = segments;
    }
    Ok(())
}

/// Undo gap compensation on linked audio survivors when a transition is
/// removed and a linked neighbour got its borrowed handle back (delete/range).
/// A shared compensation gap is reduced once per removed transition even when
/// both its clip sides survive and are restored.
pub(crate) fn restore_removed_transitions(
    project: &Project,
    post: &mut Project,
) -> Result<HashSet<usize>, EditError> {
    let mut requests: BTreeMap<usize, Vec<RestoreRequest>> = BTreeMap::new();
    for record in collect_restorations(project, post) {
        if record.mixed_left {
            let link = record
                .left
                .map(|(l, _)| l)
                .or_else(|| record.right.map(|(l, _)| l))
                .or(record.left_clip_link)
                .expect("semantic restore has a link");
            return Err(layout(link, "linked transition left sides disagree"));
        }
        let mut left_audio_tracks = HashSet::new();
        if let Some(link) = record.left.map(|(l, _)| l).or(record.left_clip_link) {
            for member in members_of(project, link)? {
                if project
                    .timeline
                    .track(member.track)
                    .is_some_and(|tr| tr.kind == TrackKind::Audio)
                {
                    left_audio_tracks.insert(member.track);
                }
            }
        }
        for (link, side) in [record.left, record.right].into_iter().flatten() {
            for member in members_of(project, link)? {
                let is_audio = project
                    .timeline
                    .track(member.track)
                    .is_some_and(|tr| tr.kind == TrackKind::Audio);
                if !is_audio {
                    continue;
                }
                let gap_adjust = side == RestoreSide::LeftTail
                    || record.left_black
                    || left_audio_tracks.contains(&member.track);
                let track_requests = requests.entry(member.track).or_default();
                if let Some(prev) = track_requests
                    .iter()
                    .find(|r| r.clip_id == member.clip.id && r.side == side)
                {
                    if prev.gap_adjust != gap_adjust || prev.dur != record.dur {
                        return Err(layout(link, "linked transition layouts disagree"));
                    }
                    continue;
                }
                track_requests.push(RestoreRequest {
                    clip_id: member.clip.id,
                    side,
                    dur: record.dur,
                    key: record.key.clone(),
                    link,
                    gap_adjust,
                });
            }
        }
    }
    let mut touched = HashSet::new();
    for (track, track_requests) in requests {
        apply_track_restores(post, track, track_requests)?;
        touched.insert(track);
    }
    Ok(touched)
}
