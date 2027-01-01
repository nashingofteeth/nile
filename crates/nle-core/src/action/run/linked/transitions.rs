//! Linked transition add/edit: every linked video member gets a blend at the
//! same seam, and non-video members hold the blend's timeline span as a gap
//! while keeping their source trims in step. Everything is planned on a clone
//! before one history entry, so a mismatched layout refuses without a partial
//! edit.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::edit::{self, EditError, EditOp};
use crate::project::{LinkId, Project};
use crate::time::{Seconds, checked_add, checked_sub, secs_f64};
use crate::timeline::{Clip, Segment, TrackKind, Transition, TransitionKind, TransitionSource};

use super::blend_audio::{BlendTimes, add_audio_track, edit_audio_track};
use super::{LinkedPlan, Member, members_of, replace_track_ops};

/// One link side split into video members (which carry blends) and audio
/// members (which carry the gap-compensated trims).
struct SideMembers {
    video: BTreeMap<usize, Member>,
    audio: BTreeMap<usize, Member>,
}

fn split_members(project: &Project, link: Option<LinkId>) -> Result<SideMembers, EditError> {
    let mut out = SideMembers {
        video: BTreeMap::new(),
        audio: BTreeMap::new(),
    };
    let Some(link) = link else {
        return Ok(out);
    };
    for member in members_of(project, link)? {
        let track = project
            .timeline
            .track(member.track)
            .ok_or(EditError::TrackNotFound(member.track))?;
        match track.kind {
            TrackKind::Video => {
                out.video.insert(member.track, member);
            }
            TrackKind::Audio => {
                out.audio.insert(member.track, member);
            }
        }
    }
    Ok(out)
}

type SeamIndices = (Option<usize>, Option<usize>);

struct Seam {
    t: Seconds,
    left: Option<LinkId>,
    right: Option<LinkId>,
    left_black: bool,
}

fn seam_neighbors(
    project: &Project,
    track: usize,
    t: Seconds,
) -> Result<Option<SeamIndices>, EditError> {
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let right = match tr.index_at(t) {
        Some(si) if tr.start_of(si) != t => return Ok(None),
        None if t != tr.end() => return Ok(None),
        other => other,
    };
    let left = match right {
        Some(si) => si.checked_sub(1),
        None => tr.segments.len().checked_sub(1),
    };
    Ok(Some((left, right)))
}

fn seam_left_black(project: &Project, track: usize, t: Seconds) -> Result<bool, EditError> {
    let Some((left_i, _)) = seam_neighbors(project, track, t)? else {
        return Ok(true);
    };
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    Ok(!matches!(
        left_i.and_then(|i| tr.segments.get(i)),
        Some(Segment::Clip(_))
    ))
}

fn adjacent_link(project: &Project, track: usize, index: Option<usize>) -> Option<LinkId> {
    let tr = project.timeline.track(track)?;
    let seg = index.and_then(|i| tr.segments.get(i))?;
    match seg {
        Segment::Clip(c) => c.link,
        _ => None,
    }
}

fn linked_seam(project: &Project, track: usize, at: f64) -> Result<Option<Seam>, EditError> {
    let Some(tr) = project.timeline.track(track) else {
        return Ok(None);
    };
    if tr.kind != TrackKind::Video {
        return Ok(None);
    }
    let t = edit::snap_time(project, at)?;
    let Some((left_i, right_i)) = seam_neighbors(project, track, t)? else {
        return Ok(None);
    };
    let left = adjacent_link(project, track, left_i);
    let right = adjacent_link(project, track, right_i);
    if left.is_none() && right.is_none() {
        return Ok(None);
    }
    let left_black = seam_left_black(project, track, t)?;
    Ok(Some(Seam {
        t,
        left,
        right,
        left_black,
    }))
}

pub(super) fn layout(link: LinkId, detail: impl Into<String>) -> EditError {
    EditError::LinkGroup(link.get(), detail.into())
}

pub(super) fn clip_index(
    tr: &crate::timeline::Track,
    clip: &Clip,
    link: LinkId,
) -> Result<usize, EditError> {
    tr.clip_index(clip.id).ok_or_else(|| {
        layout(
            link,
            format!("linked clip #{} is not on its track", clip.id),
        )
    })
}

/// Validate that `target_track` has the same seam sides as the linked groups
/// require: a member that exists on this track must sit at that edge, and an
/// absent member must leave a non-clip side (addressed unlinked sides and
/// black fade sides stay allowed).
fn validate_target(
    project: &Project,
    target_track: usize,
    t: Seconds,
    left: &SideMembers,
    right: &SideMembers,
    addressed: bool,
    link: LinkId,
) -> Result<(), EditError> {
    let tr = project
        .timeline
        .track(target_track)
        .ok_or(EditError::TrackNotFound(target_track))?;
    if tr.kind != TrackKind::Video {
        return Err(layout(
            link,
            format!("linked member on track {} is not video", target_track + 1),
        ));
    }
    let Some((left_i, right_i)) = seam_neighbors(project, target_track, t)? else {
        return Err(layout(
            link,
            format!(
                "linked video track {} has no seam at the transition",
                target_track + 1
            ),
        ));
    };
    let actual = |index: Option<usize>| {
        index
            .and_then(|i| tr.segments.get(i))
            .and_then(|seg| match seg {
                Segment::Clip(c) => Some(c.id),
                _ => None,
            })
    };
    let actual_left = actual(left_i);
    let actual_right = actual(right_i);
    if let Some(member) = left.video.get(&target_track) {
        if actual_left != Some(member.clip.id) {
            return Err(layout(
                link,
                format!(
                    "linked clip #{} has no matching left seam on track {}",
                    member.clip.id,
                    target_track + 1
                ),
            ));
        }
    } else if !addressed && actual_left.is_some() {
        return Err(layout(
            link,
            format!(
                "linked transition layout differs on track {} (unrelated left clip)",
                target_track + 1
            ),
        ));
    }
    if let Some(member) = right.video.get(&target_track) {
        if actual_right != Some(member.clip.id) {
            return Err(layout(
                link,
                format!(
                    "linked clip #{} has no matching right seam on track {}",
                    member.clip.id,
                    target_track + 1
                ),
            ));
        }
    } else if !addressed && actual_right.is_some() {
        return Err(layout(
            link,
            format!(
                "linked transition layout differs on track {} (unrelated right clip)",
                target_track + 1
            ),
        ));
    }
    Ok(())
}

/// Plan a transition add on a linked seam. Returns `None` when neither clip
/// beside the seam is linked, so ordinary single-track behaviour stays exact.
pub(crate) fn add_transition_plan(
    project: &Project,
    track: usize,
    at: f64,
    kind: TransitionKind,
    dur: Seconds,
    blend_id: u32,
) -> Result<Option<LinkedPlan>, EditError> {
    let Some(seam) = linked_seam(project, track, at)? else {
        return Ok(None);
    };
    let left_side = split_members(project, seam.left)?;
    let right_side = split_members(project, seam.right)?;
    let link = seam.left.or(seam.right).expect("linked seam has a link");

    let mut audio_tracks: BTreeSet<usize> = left_side
        .audio
        .keys()
        .chain(right_side.audio.keys())
        .copied()
        .collect();
    let mut audio_ops = Vec::new();
    let mut touched = HashSet::new();
    let mut audio_clips = 0usize;
    while let Some(ti) = audio_tracks.pop_first() {
        let before = &project.timeline.tracks[ti].segments;
        if let Some((after, count)) = add_audio_track(
            project,
            ti,
            left_side.audio.get(&ti),
            right_side.audio.get(&ti),
            seam.t,
            dur,
            seam.left_black,
        )? {
            audio_ops.extend(replace_track_ops(ti, before, &after));
            touched.insert(ti);
            audio_clips += count;
        }
    }

    let mut target_tracks: BTreeSet<usize> = left_side
        .video
        .keys()
        .chain(right_side.video.keys())
        .copied()
        .collect();
    if !target_tracks.remove(&track) {
        return Ok(None);
    }
    let mut ordered = vec![track];
    ordered.extend(target_tracks);
    for &tt in &ordered {
        if seam_left_black(project, tt, seam.t)? != seam.left_black {
            return Err(layout(link, "linked transition left sides disagree"));
        }
    }

    let mut working = project.clone();
    let mut ops = Vec::new();
    let mut desc = String::new();
    let mut video_clips = 0usize;
    for (i, tt) in ordered.iter().enumerate() {
        let member_link = left_side
            .video
            .get(tt)
            .or_else(|| right_side.video.get(tt))
            .and_then(|m| m.clip.link)
            .unwrap_or(link);
        validate_target(
            project,
            *tt,
            seam.t,
            &left_side,
            &right_side,
            *tt == track,
            member_link,
        )?;
        let batch = edit::add_transition_on(&working, *tt, secs_f64(&seam.t), kind, dur)?;
        if i == 0 {
            desc = batch.desc.clone();
            let inserted = batch.ops.iter().any(|op| {
                matches!(
                    op,
                    EditOp::Insert {
                        segment: Segment::Transition(t),
                        ..
                    } | EditOp::Replace {
                        after: Segment::Transition(t),
                        ..
                    } if t.id == blend_id
                )
            });
            debug_assert!(inserted, "addressed transition must get the reserved id");
        }
        for op in &batch.ops {
            op.apply(&mut working)?;
        }
        ops.extend(batch.ops);
        touched.insert(*tt);
        video_clips += 1;
    }
    if ops.is_empty() {
        return Ok(None);
    }
    ops.extend(audio_ops);
    desc = format!("{} (linked {} clips)", desc, video_clips + audio_clips);
    Ok(Some(LinkedPlan {
        ops,
        skip_sync: touched.clone(),
        touched,
        desc,
    }))
}

fn check_side_clip(side: &TransitionSource, clip: &Clip, outgoing: bool) -> bool {
    match side {
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } => {
            *asset == clip.asset
                && if outgoing {
                    *src_in == clip.asset_out
                } else {
                    *src_out == clip.asset_in
                }
        }
        TransitionSource::Black => false,
    }
}

fn assert_side(
    side: &TransitionSource,
    clip: &Clip,
    outgoing: bool,
    link: LinkId,
    track: usize,
) -> Result<(), EditError> {
    if check_side_clip(side, clip, outgoing) {
        Ok(())
    } else {
        Err(layout(
            link,
            format!(
                "linked clip #{} has no matching transition side on track {}",
                clip.id,
                track + 1
            ),
        ))
    }
}

fn matched_transitions(
    project: &Project,
    track: usize,
    si: usize,
    trans: &Transition,
    left: &SideMembers,
    right: &SideMembers,
    link: LinkId,
) -> Result<Vec<(usize, usize)>, EditError> {
    let mut tracks: BTreeSet<usize> = left
        .video
        .keys()
        .chain(right.video.keys())
        .copied()
        .collect();
    if !tracks.remove(&track) {
        return Err(layout(link, "addressed transition is not a linked member"));
    }
    let mut ordered = vec![track];
    ordered.extend(tracks);
    let mut out = Vec::new();
    for tt in ordered {
        let tr = project
            .timeline
            .track(tt)
            .ok_or(EditError::TrackNotFound(tt))?;
        let mut found: Option<usize> = None;
        if let Some(member) = left.video.get(&tt) {
            let ci = clip_index(tr, &member.clip, link)?;
            let ti = ci
                .checked_add(1)
                .ok_or_else(|| layout(link, "linked clip has no following transition"))?;
            let Some(Segment::Transition(t)) = tr.segments.get(ti) else {
                return Err(layout(
                    link,
                    format!(
                        "linked clip #{} has no matching transition after it on track {}",
                        member.clip.id,
                        tt + 1
                    ),
                ));
            };
            assert_side(&t.a, &member.clip, true, link, tt)?;
            found = Some(ti);
        }
        if let Some(member) = right.video.get(&tt) {
            let ci = clip_index(tr, &member.clip, link)?;
            let ti = ci
                .checked_sub(1)
                .ok_or_else(|| layout(link, "linked clip has no preceding transition"))?;
            let Some(Segment::Transition(t)) = tr.segments.get(ti) else {
                return Err(layout(
                    link,
                    format!(
                        "linked clip #{} has no matching transition before it on track {}",
                        member.clip.id,
                        tt + 1
                    ),
                ));
            };
            assert_side(&t.b, &member.clip, false, link, tt)?;
            if found.is_some_and(|prev| prev != ti) {
                return Err(layout(
                    link,
                    format!(
                        "linked sides point at different transitions on track {}",
                        tt + 1
                    ),
                ));
            }
            found = Some(ti);
        }
        let ti = found.ok_or_else(|| layout(link, "linked transition has no member side"))?;
        if tt == track && ti != si {
            return Err(layout(
                link,
                "addressed transition does not match linked sides",
            ));
        }
        let Segment::Transition(t) = &tr.segments[ti] else {
            unreachable!("checked above");
        };
        if t.dur != trans.dur {
            return Err(layout(
                link,
                format!(
                    "linked transition on track {} has a different length",
                    tt + 1
                ),
            ));
        }
        out.push((tt, ti));
    }
    Ok(out)
}

/// Plan a transition kind/length edit on a linked blend. Returns `None` for
/// unlinked transitions or a no-op, leaving the ordinary path in charge.
pub(crate) fn edit_transition_plan(
    project: &Project,
    track: usize,
    at: f64,
    kind: Option<TransitionKind>,
    dur: Option<Seconds>,
) -> Result<Option<LinkedPlan>, EditError> {
    let Some((si, trans, start)) = edit::transition_at_on(project, track, at)? else {
        return Ok(None);
    };
    let tr = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?;
    let left_link = si.checked_sub(1).and_then(|i| match &tr.segments[i] {
        Segment::Clip(c) => c.link,
        _ => None,
    });
    let right_link = tr.segments.get(si + 1).and_then(|seg| match seg {
        Segment::Clip(c) => c.link,
        _ => None,
    });
    let Some(link) = left_link.or(right_link) else {
        return Ok(None);
    };
    let left_side = split_members(project, left_link)?;
    let right_side = split_members(project, right_link)?;
    let left_black = matches!(trans.a, TransitionSource::Black);
    let targets = matched_transitions(project, track, si, &trans, &left_side, &right_side, link)?;
    for (tt, ti) in &targets {
        let tr = project
            .timeline
            .track(*tt)
            .ok_or(EditError::TrackNotFound(*tt))?;
        let Some(Segment::Transition(t)) = tr.segments.get(*ti) else {
            return Err(layout(link, "linked transition vanished"));
        };
        if matches!(t.a, TransitionSource::Black) != left_black {
            return Err(layout(link, "linked transition left sides disagree"));
        }
    }

    let mut working = project.clone();
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for (tt, ti) in &targets {
        let tstart = project
            .timeline
            .track(*tt)
            .ok_or(EditError::TrackNotFound(*tt))?
            .start_of(*ti);
        let batch = edit::edit_transition_on(&working, *tt, secs_f64(&tstart), kind, dur)?;
        if *tt == track && batch.is_none() {
            return Ok(None);
        }
        touched.insert(*tt);
        let Some(batch) = batch else {
            continue;
        };
        if desc.is_empty() {
            desc = batch.desc.clone();
        }
        for op in &batch.ops {
            op.apply(&mut working)?;
        }
        ops.extend(batch.ops);
    }
    if ops.is_empty() {
        return Ok(None);
    }
    let new_dur = match working
        .timeline
        .track(track)
        .and_then(|t| t.segments.get(si))
    {
        Some(Segment::Transition(t)) => t.dur,
        _ => return Err(layout(link, "edited transition vanished")),
    };
    let delta = checked_sub(&new_dur, &trans.dur)
        .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
    let mut audio_clips = 0usize;
    if delta != Seconds::from_integer(0) {
        let trans_end = checked_add(&start, &trans.dur)
            .ok_or(EditError::TooLong(crate::timeline::MAX_TIMELINE_SECONDS))?;
        let audio_tracks: BTreeSet<usize> = left_side
            .audio
            .keys()
            .chain(right_side.audio.keys())
            .copied()
            .collect();
        for ti in audio_tracks {
            let before = &project.timeline.tracks[ti].segments;
            if let Some((after, count)) = edit_audio_track(
                project,
                ti,
                left_side.audio.get(&ti),
                right_side.audio.get(&ti),
                BlendTimes {
                    old_dur: trans.dur,
                    new_dur,
                    trans_start: start,
                    trans_end,
                    left_black,
                },
            )? {
                ops.extend(replace_track_ops(ti, before, &after));
                touched.insert(ti);
                audio_clips += count;
            }
        }
    }
    let video_clips = targets.len();
    desc = format!("{} (linked {} clips)", desc, video_clips + audio_clips);
    Ok(Some(LinkedPlan {
        ops,
        skip_sync: touched.clone(),
        touched,
        desc,
    }))
}

/// Does transition `si` on `track` touch a linked clip on either side?
pub(crate) fn transition_touches_link(project: &Project, track: usize, si: usize) -> bool {
    let Some(tr) = project.timeline.track(track) else {
        return false;
    };
    let side_link = |index: Option<usize>| {
        index
            .and_then(|i| tr.segments.get(i))
            .is_some_and(|seg| matches!(seg, Segment::Clip(c) if c.link.is_some()))
    };
    side_link(si.checked_sub(1)) || side_link(Some(si + 1))
}

/// The matching transition ids on the other linked video-member tracks for
/// transition `si` on `track` (addressed track excluded).
pub(crate) fn peer_transitions(
    project: &Project,
    track: usize,
    si: usize,
) -> Result<Vec<(usize, u32)>, EditError> {
    let Some(tr) = project.timeline.track(track) else {
        return Ok(Vec::new());
    };
    let Some(Segment::Transition(trans)) = tr.segments.get(si) else {
        return Ok(Vec::new());
    };
    let left_link = si.checked_sub(1).and_then(|i| match &tr.segments[i] {
        Segment::Clip(c) => c.link,
        _ => None,
    });
    let right_link = tr.segments.get(si + 1).and_then(|seg| match seg {
        Segment::Clip(c) => c.link,
        _ => None,
    });
    let Some(link) = left_link.or(right_link) else {
        return Ok(Vec::new());
    };
    let left_side = split_members(project, left_link)?;
    let right_side = split_members(project, right_link)?;
    let targets = matched_transitions(project, track, si, trans, &left_side, &right_side, link)?;
    let mut out = Vec::new();
    for (tt, ti) in targets {
        if tt == track {
            continue;
        }
        let id = project
            .timeline
            .track(tt)
            .and_then(|t| t.segments.get(ti))
            .and_then(|seg| match seg {
                Segment::Transition(t) => Some(t.id),
                _ => None,
            });
        if let Some(id) = id {
            out.push((tt, id));
        }
    }
    Ok(out)
}
