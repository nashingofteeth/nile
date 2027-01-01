//! Audio compensation reconciliation after a linked speed change retimes a
//! transition. The transition's old/new duration and each audio member's
//! post-speed rate derive the exact source trims and gap delta, so linked
//! audio stays aligned with the retimed video blend and neighbour clips.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::edit::EditError;
use crate::project::{LinkId, Project};
use crate::time::{Seconds, checked_add, checked_sub, product_at_least_one};
use crate::timeline::{Clip, Segment, TrackKind, TransitionSource, checked_source_span};

use super::{Member, members_of};

type SemanticKey = (Option<u32>, Option<u32>, i64, i64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GapSide {
    After,
    Before,
}

#[derive(Default)]
struct ClipUpdate {
    new_in: Option<Seconds>,
    new_out: Option<Seconds>,
}

struct OrigTransition {
    start: Seconds,
    dur: Seconds,
    left: Option<LinkId>,
    right: Option<LinkId>,
    left_black: bool,
}

fn layout(link: LinkId, detail: impl Into<String>) -> EditError {
    EditError::LinkGroup(link.get(), detail.into())
}

fn audio_members(
    project: &Project,
    link: Option<LinkId>,
) -> Result<BTreeMap<usize, Member>, EditError> {
    let mut out = BTreeMap::new();
    let Some(link) = link else {
        return Ok(out);
    };
    for member in members_of(project, link)? {
        if project
            .timeline
            .track(member.track)
            .is_some_and(|tr| tr.kind == TrackKind::Audio)
        {
            out.insert(member.track, member);
        }
    }
    Ok(out)
}

fn post_clip(post: &Project, track: usize, clip_id: u32, link: LinkId) -> Result<Clip, EditError> {
    let tr = post
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let index = tr
        .clip_index(clip_id)
        .ok_or_else(|| layout(link, format!("linked audio clip #{clip_id} vanished")))?;
    match tr.segments.get(index) {
        Some(Segment::Clip(c)) => Ok(c.clone()),
        _ => Err(layout(
            link,
            format!("linked audio clip #{clip_id} vanished"),
        )),
    }
}

fn valid_update(
    project: &Project,
    clip: &Clip,
    new_in: Option<Seconds>,
    new_out: Option<Seconds>,
    link: LinkId,
) -> Result<(), EditError> {
    let mut after = clip.clone();
    if let Some(value) = new_in {
        if value < Seconds::from_integer(0) || value >= after.asset_out {
            return Err(layout(
                link,
                format!("linked clip #{} has no more head", clip.id),
            ));
        }
        after.asset_in = value;
    }
    if let Some(value) = new_out {
        if value <= after.asset_in {
            return Err(layout(
                link,
                format!("linked clip #{} has no more tail", clip.id),
            ));
        }
        if let Some(asset) = project.asset(clip.asset)
            && let Some(duration) = asset.duration()
            && value > duration
        {
            return Err(layout(
                link,
                format!("linked clip #{} has no more tail", clip.id),
            ));
        }
        after.asset_out = value;
    }
    let dur = after
        .checked_duration()
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    if dur <= Seconds::from_integer(0)
        || project
            .fps
            .is_some_and(|fps| !product_at_least_one(&dur, &fps))
    {
        return Err(EditError::TooShort);
    }
    Ok(())
}

fn merge_edge(
    map: &mut BTreeMap<(usize, u32), ClipUpdate>,
    key: (usize, u32),
    new_in: Option<Seconds>,
    new_out: Option<Seconds>,
    link: LinkId,
) -> Result<(), EditError> {
    let entry = map.entry(key).or_default();
    if let Some(value) = new_in {
        if entry.new_in.is_some_and(|prev| prev != value) {
            return Err(layout(link, "linked audio speed trims disagree"));
        }
        entry.new_in = Some(value);
    }
    if let Some(value) = new_out {
        if entry.new_out.is_some_and(|prev| prev != value) {
            return Err(layout(link, "linked audio speed trims disagree"));
        }
        entry.new_out = Some(value);
    }
    Ok(())
}

struct Updates {
    clips: BTreeMap<(usize, u32), ClipUpdate>,
    gaps: BTreeMap<(usize, u32, GapSide), (Seconds, LinkId)>,
}

struct SemanticTransition {
    new_start: Seconds,
    new_dur: Seconds,
    orig: OrigTransition,
}

fn semantic_transitions(
    project: &Project,
    post: &Project,
    affected: &BTreeSet<u32>,
) -> Result<Vec<SemanticTransition>, EditError> {
    let mut originals: BTreeMap<u32, OrigTransition> = BTreeMap::new();
    for tr in &project.timeline.tracks {
        for (i, seg) in tr.segments.iter().enumerate() {
            let Segment::Transition(t) = seg else {
                continue;
            };
            if !affected.contains(&t.id) {
                continue;
            }
            let left =
                i.checked_sub(1)
                    .and_then(|j| tr.segments.get(j))
                    .and_then(|seg| match seg {
                        Segment::Clip(c) => c.link,
                        _ => None,
                    });
            let right = tr.segments.get(i + 1).and_then(|seg| match seg {
                Segment::Clip(c) => c.link,
                _ => None,
            });
            originals.insert(
                t.id,
                OrigTransition {
                    start: tr.start_of(i),
                    dur: t.dur,
                    left,
                    right,
                    left_black: matches!(t.a, TransitionSource::Black),
                },
            );
        }
    }
    let mut post_geom: BTreeMap<u32, (Seconds, Seconds)> = BTreeMap::new();
    for tr in &post.timeline.tracks {
        for (i, seg) in tr.segments.iter().enumerate() {
            if let Segment::Transition(t) = seg
                && affected.contains(&t.id)
            {
                post_geom.insert(t.id, (tr.start_of(i), t.dur));
            }
        }
    }
    // Multi-cam peer transitions represent the same semantic transition;
    // deduplicate by link sides + old duration and require one new span.
    let mut semantic: BTreeMap<SemanticKey, (Seconds, Seconds, OrigTransition)> = BTreeMap::new();
    for (id, orig) in originals {
        let Some(&(new_start, new_dur)) = post_geom.get(&id) else {
            continue;
        };
        let key = (
            orig.left.map(LinkId::get),
            orig.right.map(LinkId::get),
            *orig.dur.numer(),
            *orig.dur.denom(),
        );
        if let Some((prev_start, prev_dur, prev_orig)) = semantic.get(&key) {
            if *prev_dur != new_dur
                || *prev_start != new_start
                || prev_orig.start != orig.start
                || prev_orig.left_black != orig.left_black
            {
                let link = prev_orig
                    .left
                    .or(prev_orig.right)
                    .expect("semantic transition has a link side");
                return Err(layout(
                    link,
                    "linked transition layouts disagree after speed change",
                ));
            }
        } else {
            semantic.insert(key, (new_start, new_dur, orig));
        }
    }
    Ok(semantic
        .into_values()
        .map(|(new_start, new_dur, orig)| SemanticTransition {
            new_start,
            new_dur,
            orig,
        })
        .collect())
}

fn validate_layout(
    project: &Project,
    orig: &OrigTransition,
    left_audio: &BTreeMap<usize, Member>,
    right_audio: &BTreeMap<usize, Member>,
    link: LinkId,
) -> Result<(), EditError> {
    let end = checked_add(&orig.start, &orig.dur)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    for (track, member) in left_audio {
        let tr = project
            .timeline
            .track(*track)
            .ok_or(EditError::TrackNotFound(*track))?;
        let idx = tr.clip_index(member.clip.id).ok_or_else(|| {
            layout(
                link,
                format!("linked audio clip #{} vanished", member.clip.id),
            )
        })?;
        let dur = member
            .clip
            .checked_duration()
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        let clip_end = checked_add(&tr.start_of(idx), &dur)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if clip_end != orig.start {
            return Err(layout(link, "linked audio clip is not beside the blend"));
        }
        let Some(Segment::Gap(gap)) = tr.segments.get(idx + 1) else {
            return Err(layout(link, "linked audio blend gap is missing"));
        };
        if gap.duration < orig.dur {
            return Err(layout(
                link,
                "linked audio blend gap is shorter than the transition",
            ));
        }
    }
    for (track, member) in right_audio {
        let tr = project
            .timeline
            .track(*track)
            .ok_or(EditError::TrackNotFound(*track))?;
        let idx = tr.clip_index(member.clip.id).ok_or_else(|| {
            layout(
                link,
                format!("linked audio clip #{} vanished", member.clip.id),
            )
        })?;
        if tr.start_of(idx) != end {
            return Err(layout(link, "linked audio clip is not beside the blend"));
        }
        let gap_index = idx
            .checked_sub(1)
            .ok_or_else(|| layout(link, "linked audio blend gap is missing"))?;
        let Some(Segment::Gap(gap)) = tr.segments.get(gap_index) else {
            return Err(layout(link, "linked audio blend gap is missing"));
        };
        if gap.duration < orig.dur {
            return Err(layout(
                link,
                "linked audio blend gap is shorter than the transition",
            ));
        }
    }
    Ok(())
}

fn collect_updates(
    project: &Project,
    post: &Project,
    semantic: &[SemanticTransition],
) -> Result<Updates, EditError> {
    let mut updates = Updates {
        clips: BTreeMap::new(),
        gaps: BTreeMap::new(),
    };
    let too_long = || EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS);
    for SemanticTransition {
        new_start,
        new_dur,
        orig,
    } in semantic
    {
        let old_dur = orig.dur;
        let delta_dur = checked_sub(new_dur, &old_dur).ok_or_else(too_long)?;
        let old_end = checked_add(&orig.start, &old_dur).ok_or_else(too_long)?;
        let new_end = checked_add(new_start, new_dur).ok_or_else(too_long)?;
        let delta_end = checked_sub(&new_end, &old_end).ok_or_else(too_long)?;
        let left_audio = audio_members(project, orig.left)?;
        let right_audio = audio_members(project, orig.right)?;
        let link = orig.left.or(orig.right).expect("linked transition side");
        validate_layout(project, orig, &left_audio, &right_audio, link)?;
        for (track, member) in &left_audio {
            let old = &member.clip;
            let current = post_clip(post, *track, old.id, link)?;
            let old_trim = checked_source_span(old_dur, old.speed).ok_or_else(too_long)?;
            let full_out = checked_add(&old.asset_out, &old_trim).ok_or_else(too_long)?;
            let new_trim = checked_source_span(*new_dur, current.speed).ok_or_else(too_long)?;
            let new_out = checked_sub(&full_out, &new_trim).ok_or_else(too_long)?;
            valid_update(project, &current, None, Some(new_out), link)?;
            merge_edge(
                &mut updates.clips,
                (*track, old.id),
                None,
                Some(new_out),
                link,
            )?;
        }
        for (track, member) in &right_audio {
            let old = &member.clip;
            let current = post_clip(post, *track, old.id, link)?;
            let old_trim = checked_source_span(old_dur, old.speed).ok_or_else(too_long)?;
            let full_in = checked_sub(&old.asset_in, &old_trim).ok_or_else(too_long)?;
            let new_trim = checked_source_span(*new_dur, current.speed).ok_or_else(too_long)?;
            let new_in = checked_add(&full_in, &new_trim).ok_or_else(too_long)?;
            valid_update(project, &current, Some(new_in), None, link)?;
            merge_edge(
                &mut updates.clips,
                (*track, old.id),
                Some(new_in),
                None,
                link,
            )?;
        }
        let tracks: BTreeSet<usize> = left_audio
            .keys()
            .chain(right_audio.keys())
            .copied()
            .collect();
        for track in tracks {
            // Left/shared audio gaps move with the blend duration; right-only
            // gaps before the clip follow the transition end so an unlinked
            // left clip retime (which moves the end) keeps the clip on it.
            let slot = if let Some(member) = left_audio.get(&track) {
                Some((track, member.clip.id, GapSide::After, delta_dur))
            } else {
                right_audio
                    .get(&track)
                    .map(|member| (track, member.clip.id, GapSide::Before, delta_end))
            };
            let Some((track, clip_id, side, delta)) = slot else {
                continue;
            };
            let entry = updates
                .gaps
                .entry((track, clip_id, side))
                .or_insert((Seconds::from_integer(0), link));
            entry.0 = checked_add(&entry.0, &delta).ok_or_else(too_long)?;
        }
    }
    Ok(updates)
}

fn apply_updates(
    project: &Project,
    post: &mut Project,
    updates: Updates,
) -> Result<HashSet<usize>, EditError> {
    let mut touched = HashSet::new();
    for ((track, clip_id), update) in updates.clips {
        let tr = post
            .timeline
            .track_mut(track)
            .ok_or(EditError::TrackNotFound(track))?;
        let index = tr
            .clip_index(clip_id)
            .ok_or(EditError::ClipNotFound(clip_id))?;
        let Segment::Clip(clip) = &mut tr.segments[index] else {
            return Err(EditError::ClipNotFound(clip_id));
        };
        let link = clip.link.ok_or(EditError::ClipNotFound(clip_id))?;
        valid_update(project, clip, update.new_in, update.new_out, link)?;
        if let Some(value) = update.new_in {
            clip.asset_in = value;
        }
        if let Some(value) = update.new_out {
            clip.asset_out = value;
        }
        touched.insert(track);
    }
    for ((track, clip_id, side), (delta, link)) in updates.gaps {
        let tr = post
            .timeline
            .track_mut(track)
            .ok_or(EditError::TrackNotFound(track))?;
        let index = tr
            .clip_index(clip_id)
            .ok_or_else(|| layout(link, format!("linked audio clip #{clip_id} vanished")))?;
        let gap_index = match side {
            GapSide::After => index + 1,
            GapSide::Before => index
                .checked_sub(1)
                .ok_or_else(|| layout(link, "linked audio blend gap is missing"))?,
        };
        let Some(Segment::Gap(gap)) = tr.segments.get_mut(gap_index) else {
            return Err(layout(link, "linked audio blend gap is missing"));
        };
        gap.duration = checked_add(&gap.duration, &delta)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        if gap.duration <= Seconds::from_integer(0) {
            return Err(layout(link, "linked audio blend gap collapsed"));
        }
        touched.insert(track);
    }
    Ok(touched)
}

/// Reconcile audio compensation for every affected linked transition after
/// per-member speed batches were applied to `post`.
pub(super) fn reconcile_after_speed(
    project: &Project,
    post: &mut Project,
    affected: &BTreeSet<u32>,
) -> Result<HashSet<usize>, EditError> {
    if affected.is_empty() {
        return Ok(HashSet::new());
    }
    let semantic = semantic_transitions(project, post, affected)?;
    let updates = collect_updates(project, post, &semantic)?;
    apply_updates(project, post, updates)
}
