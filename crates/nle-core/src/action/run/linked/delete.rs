//! Linked and blend-side clip deletes: one post-edit diff keeps linked
//! video/audio members and surviving handles/gaps in step, including an
//! unlinked clip beside a transition whose other side belongs to a link group.

use std::collections::{BTreeSet, HashSet};

use crate::edit::{self, EditError};
use crate::project::Project;
use crate::timeline::Segment;

use super::super::Target;
use super::super::ops::segment_index_at;
use super::{LinkedPlan, Member, find_clip, members_of, peer_transitions, replace_track_ops};

// ------------------------------------------------------------------- deletes

fn adjacent_peer_transitions(
    project: &Project,
    member: &Member,
) -> Result<BTreeSet<(usize, u32)>, EditError> {
    let Some(tr) = project.timeline.track(member.track) else {
        return Ok(BTreeSet::new());
    };
    let mut peers = BTreeSet::new();
    let index = tr.clip_index(member.clip.id).unwrap_or(member.index);
    for ti in [index.checked_sub(1), Some(index + 1)]
        .into_iter()
        .flatten()
    {
        if matches!(tr.segments.get(ti), Some(Segment::Transition(_))) {
            peers.extend(peer_transitions(project, member.track, ti)?);
        }
    }
    Ok(peers)
}

fn remove_peer_transitions(
    post: &mut Project,
    peers: &BTreeSet<(usize, u32)>,
) -> Result<HashSet<usize>, EditError> {
    let mut touched = HashSet::new();
    for &(track, id) in peers {
        let Some(tr) = post.timeline.track(track) else {
            continue;
        };
        let Some(index) = tr
            .segments
            .iter()
            .position(|seg| matches!(seg, Segment::Transition(t) if t.id == id))
        else {
            continue;
        };
        let batch = edit::delete_range_on(post, track, index, index, true)?;
        for op in &batch.ops {
            op.apply(post)?;
        }
        touched.insert(track);
    }
    Ok(touched)
}

pub(super) fn plan_from_post(
    project: &Project,
    post: &Project,
    mut skip_sync: HashSet<usize>,
    desc: String,
) -> LinkedPlan {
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
    skip_sync.extend(touched.iter().copied());
    LinkedPlan {
        ops,
        touched,
        skip_sync,
        desc,
    }
}

/// Plan `Delete` when the addressed segment is a linked clip or an unlinked
/// clip whose adjacent blend has a linked surviving side.
pub(crate) fn delete_plan(
    project: &Project,
    track: usize,
    target: Target,
    ripple: bool,
) -> Result<Option<LinkedPlan>, EditError> {
    let member = match target {
        Target::Clip(id) => match find_clip(project, id) {
            Ok(member) => member,
            Err(EditError::ClipNotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        },
        Target::At(_) | Target::Segment(_) => {
            let (index, seg) = segment_index_at(project, track, target)?;
            match seg {
                Segment::Clip(c) => Member {
                    track,
                    index,
                    clip: c.clone(),
                },
                _ => return Ok(None),
            }
        }
    };
    let Some(link) = member.clip.link else {
        let peers = adjacent_peer_transitions(project, &member)?;
        if peers.is_empty() {
            return Ok(None);
        }
        let mut post = project.clone();
        let batch = if ripple {
            edit::delete_clip_ripple_by_id_on(&post, member.track, member.clip.id)?
        } else {
            edit::delete_clip_by_id_on(&post, member.track, member.clip.id)?
        };
        let desc = batch.desc;
        for op in &batch.ops {
            op.apply(&mut post)?;
        }
        let peer_tracks = remove_peer_transitions(&mut post, &peers)?;
        let restored = super::blend_audio::restore_removed_transitions(project, &mut post)?;
        let mut skip_sync = peer_tracks;
        skip_sync.extend(restored);
        skip_sync.insert(member.track);
        let desc = format!("{desc} (linked transition)");
        return Ok(Some(plan_from_post(project, &post, skip_sync, desc)));
    };
    let members = members_of(project, link)?;
    let mut peers = BTreeSet::new();
    for m in &members {
        peers.extend(adjacent_peer_transitions(project, m)?);
    }
    let mut post = project.clone();
    let mut desc = String::new();
    for (i, m) in members.iter().enumerate() {
        let batch = if ripple {
            edit::delete_clip_ripple_by_id_on(&post, m.track, m.clip.id)?
        } else {
            edit::delete_clip_by_id_on(&post, m.track, m.clip.id)?
        };
        if i == 0 {
            desc = batch.desc;
        }
        for op in &batch.ops {
            op.apply(&mut post)?;
        }
    }
    let peer_tracks = remove_peer_transitions(&mut post, &peers)?;
    let restored = super::blend_audio::restore_removed_transitions(project, &mut post)?;
    let mut skip_sync: HashSet<usize> = members.iter().map(|m| m.track).collect();
    skip_sync.extend(peer_tracks);
    skip_sync.extend(restored);
    desc = format!("{} (linked {} clips)", desc, members.len());
    Ok(Some(plan_from_post(project, &post, skip_sync, desc)))
}
