//! Audio-member compensation for linked transitions: non-video members hold
//! the blend span as a gap and trim their source spans in step. Also restores
//! those trims/gaps when a linked delete/range removes a blend and restores a
//! surviving neighbour's borrowed handle.

use std::collections::HashSet;

use crate::edit::EditError;
use crate::project::{LinkId, Project};
use crate::time::{Seconds, checked_add, checked_mul, checked_sub, product_at_least_one};
use crate::timeline::{Clip, Gap, Segment, TrackKind, Transition, TransitionSource};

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
    checked_mul(&dur, &clip.speed).ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))
}

pub(super) fn add_audio_track(
    project: &Project,
    track: usize,
    left: Option<&Member>,
    right: Option<&Member>,
    t: Seconds,
    dur: Seconds,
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
            if r > 0
                && let Some(Segment::Gap(g)) = after.get_mut(r - 1)
            {
                g.duration = checked_add(&g.duration, &dur)
                    .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
            } else {
                after.insert(r, Segment::Gap(Gap { duration: dur }));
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
    let src_delta = checked_mul(&delta, &clip.speed)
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum RestoreSide {
    LeftTail,
    RightHead,
}

fn restore_audio_side(
    project: &mut Project,
    track: usize,
    clip_id: u32,
    side: RestoreSide,
    dur: Seconds,
    link: LinkId,
) -> Result<(), EditError> {
    let tr = project
        .timeline
        .tracks
        .get(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let clip = find_clip_on_track(tr, clip_id).ok_or_else(|| {
        layout(
            link,
            format!("linked audio clip #{clip_id} is missing its blend restoration"),
        )
    })?;
    let index = clip_index(tr, &clip, link)?;
    let src_delta = checked_mul(&dur, &clip.speed)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    let restored = match side {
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
            Clip {
                asset_out,
                ..clip.clone()
            }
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
            Clip {
                asset_in,
                ..clip.clone()
            }
        }
    };
    let gap_index = match side {
        RestoreSide::LeftTail => index + 1,
        RestoreSide::RightHead => index
            .checked_sub(1)
            .ok_or_else(|| layout(link, "linked audio blend gap is missing its neighbour"))?,
    };
    let Some(Segment::Gap(gap)) = tr.segments.get(gap_index) else {
        return Err(layout(link, "linked audio blend gap is missing"));
    };
    let remaining = checked_sub(&gap.duration, &dur)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if remaining < Seconds::from_integer(0) {
        return Err(layout(
            link,
            "linked audio blend gap is shorter than the blend",
        ));
    }
    let gap_removed = remaining == Seconds::from_integer(0);
    let tr = project
        .timeline
        .tracks
        .get_mut(track)
        .ok_or(EditError::TrackNotFound(track))?;
    if gap_removed {
        tr.segments.remove(gap_index);
        let shifted = if gap_index < index { index - 1 } else { index };
        tr.segments[shifted] = Segment::Clip(restored);
    } else {
        tr.segments[index] = Segment::Clip(restored);
        if let Some(Segment::Gap(gap)) = tr.segments.get_mut(gap_index) {
            gap.duration = remaining;
        }
    }
    Ok(())
}

/// Undo gap compensation on linked audio survivors when a transition is
/// removed and a linked neighbour got its borrowed handle back (delete/range).
/// Compares the pre-edit project's transitions with the post-edit clone: a
/// clip edge exactly restored to the transition's outer source edge triggers
/// one restoration per linked group/side.
struct OriginalTransition {
    trans: Transition,
    left: Option<Clip>,
    right: Option<Clip>,
}

fn collect_restorations(
    project: &Project,
    post: &Project,
) -> HashSet<(u32, RestoreSide, i64, i64)> {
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
    if originals.is_empty() {
        return HashSet::new();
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
    let find = |id: u32| {
        post.timeline
            .tracks
            .iter()
            .find_map(|tr| find_clip_on_track(tr, id).map(|c| (tr.kind, c)))
    };
    let mut restorations = HashSet::new();
    for orig in &originals {
        if live.contains(&orig.trans.id) {
            continue;
        }
        let t = &orig.trans;
        if let Some(left) = &orig.left
            && let TransitionSource::Clip {
                asset,
                src_in,
                src_out,
                ..
            } = &t.a
            && *asset == left.asset
            && left.asset_out == *src_in
            && let Some(link) = left.link
            && let Some((TrackKind::Video, now)) = find(left.id)
            && now.asset_out == *src_out
            && now.asset_out != left.asset_out
        {
            restorations.insert((
                link.get(),
                RestoreSide::LeftTail,
                *t.dur.numer(),
                *t.dur.denom(),
            ));
        }
        if let Some(right) = &orig.right
            && let TransitionSource::Clip {
                asset,
                src_in,
                src_out,
                ..
            } = &t.b
            && *asset == right.asset
            && right.asset_in == *src_out
            && let Some(link) = right.link
            && let Some((TrackKind::Video, now)) = find(right.id)
            && now.asset_in == *src_in
            && now.asset_in != right.asset_in
        {
            restorations.insert((
                link.get(),
                RestoreSide::RightHead,
                *t.dur.numer(),
                *t.dur.denom(),
            ));
        }
    }
    restorations
}

pub(super) fn restore_removed_transitions(
    project: &Project,
    post: &mut Project,
) -> Result<HashSet<usize>, EditError> {
    let mut ordered: Vec<_> = collect_restorations(project, post).into_iter().collect();
    ordered.sort();
    let mut touched = HashSet::new();
    for (link_id, side, num, den) in ordered {
        let link = LinkId::new(link_id).ok_or_else(|| {
            EditError::InvalidSegment(format!("invalid link id {link_id} in restoration"))
        })?;
        let dur = Seconds::new(num, den);
        for member in members_of(project, link)? {
            let is_audio = project
                .timeline
                .track(member.track)
                .is_some_and(|tr| tr.kind == TrackKind::Audio);
            if !is_audio {
                continue;
            }
            let present = post
                .timeline
                .tracks
                .get(member.track)
                .and_then(|tr| find_clip_on_track(tr, member.clip.id))
                .is_some();
            if !present {
                return Err(layout(
                    link,
                    format!("linked audio clip #{} is missing", member.clip.id),
                ));
            }
            restore_audio_side(post, member.track, member.clip.id, side, dur, link)?;
            touched.insert(member.track);
        }
    }
    Ok(touched)
}
